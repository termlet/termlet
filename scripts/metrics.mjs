// 发版体积、依赖规模与终端性能基线对比脚本（零外部依赖，仅用 Node >= 22 内置模块）。
//
// 用法：
//   node scripts/metrics.mjs deps [--base <git-ref>] [--target <git-ref>] [--repo <owner/repo>]
//                                 [--max-deps-add <N>] [--max-deps-pct <P>] [--max-dups-add <N>]
//                                 [--markdown <文件>] [--summary] [--json] [--strict]
//       对比 Cargo.lock 的外部依赖条目数、唯一 crate 数与重复多版本数；--base 默认取早于当前版本的最新 v* 标签，
//       --target 默认读工作区 Cargo.lock（给 git ref 时读对应提交）。
//
//   node scripts/metrics.mjs size (--dir <产物目录> | --tag <vX.Y.Z> | --bins [--release-dir <目录>])
//                                 [--base <vX.Y.Z> | --base-dir <目录> | --baseline <JSON>]
//                                 [--save <JSON>] [--repo <owner/repo>] [--no-deps]
//                                 [--max-size-pct <P>] [--min-size-delta-kb <K>] [--max-size-mb <M>]
//                                 [--markdown <文件>] [--summary] [--json] [--strict]
//       对比各平台安装包或本机发布二进制体积（并默认附带 Cargo.lock 依赖对比）：
//       - --dir <目录>：读 collect / fetch 合并后的发版目录（含 14 个安装包与可选 stage/ 二进制），与上一个 GitHub Release 对比；
//       - --tag <vX.Y.Z>：直接经 gh 对比两个已发布 GitHub Release 的全部安装包体积；
//       - --bins：测量本机 release 二进制（默认 <target>/release，可用 --release-dir 指定），与 --baseline JSON 对比或 --save 记录基线。
//
//   node scripts/metrics.mjs perf [--only <逗号列表>] [--all] [--baseline <JSON>] [--no-baseline]
//                                 [--save <JSON> | --save-baseline] [--max-drop-pct <P>] [--max-slow-pct <P>]
//                                 [--markdown <文件>] [--summary] [--json] [--strict]
//       运行 termlet-terminal 的发布构建性能基准并对比本机基线（默认基线在 <target>/metrics/perf-baseline.json）：
//       默认运行 throughput,latency,snapshot_time,highlight_frame,search_throughput；加 --all 另含 render_frame_time。
//
//   node scripts/metrics.mjs selftest
//       纯离线自检（版本排序、Cargo.lock 解析、包名归一化、阈值告警、全部基准输出解析与 Markdown 渲染）。
//
// 默认超阈值只打印警告（在 GitHub Actions 中额外输出 ::warning::）并返回 0；传 --strict 时超阈值返回 1。

import { execFileSync } from 'node:child_process'
import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const DEFAULT_REPO = process.env.GITHUB_REPOSITORY || 'termlet/termlet'

// 默认提醒阈值（可通过命令行覆盖）
const DEFAULTS = {
  maxSizePct: 5, // 体积涨幅超过 5%
  minSizeDeltaKb: 512, // 且增幅超过 512 KiB（避免小文件抖动误报）
  maxSizeMb: 2, // 或单包绝对增幅超过 2 MiB
  maxDepsAdd: 15, // 外部依赖条目净增超过 15
  maxDepsPct: 3, // 或净增比例超过 3%
  maxDupsAdd: 5, // 重复多版本 crate 数净增超过 5
  maxDropPct: 10, // 吞吐（越高越好）下降超过 10%
  maxSlowPct: 20, // 耗时（越低越好）变慢超过 20%（且超过该指标底噪阈值）
}

// 各平台发版包展示顺序（剥离 termlet-<版本>- 前缀后的归一化键）
const PACKAGE_ORDER = [
  'win-x64.exe',
  'win-x64-portable.zip',
  'win-arm64.exe',
  'win-arm64-portable.zip',
  'mac-arm64.zip',
  'mac-x64.zip',
  'linux-x64.AppImage',
  'linux-x64.deb',
  'linux-x64.rpm',
  'linux-x64.tar.gz',
  'linux-arm64.AppImage',
  'linux-arm64.deb',
  'linux-arm64.rpm',
  'linux-arm64.tar.gz',
]

const STAGE_BINARIES = [
  { key: 'bin:win-x64/Termlet.exe', rel: ['stage', 'Termlet.exe'] },
  { key: 'bin:win-x64/termlet.exe', rel: ['stage', 'bin', 'termlet.exe'] },
  { key: 'bin:win-arm64/Termlet.exe', rel: ['stage-arm64', 'Termlet.exe'] },
  { key: 'bin:win-arm64/termlet.exe', rel: ['stage-arm64', 'bin', 'termlet.exe'] },
]

// 终端性能基准定义：复用 crates/termlet-terminal 中已有的 #[ignore] 发布基准
const PERF_BENCHES = {
  throughput: {
    args: ['test', '-p', 'termlet-terminal', '--release', '--lib', 'throughput', '--', '--ignored', '--nocapture'],
    parse: parseThroughput,
  },
  latency: {
    args: ['test', '-p', 'termlet-terminal', '--release', '--lib', 'latency', '--', '--ignored', '--nocapture'],
    parse: parseLatency,
  },
  snapshot_time: {
    args: ['test', '-p', 'termlet-terminal', '--release', '--lib', 'snapshot_time', '--', '--ignored', '--nocapture'],
    parse: parseSnapshotTime,
  },
  highlight_frame: {
    args: ['test', '-p', 'termlet-terminal', '--release', '--lib', 'highlight_frame', '--', '--ignored', '--nocapture'],
    parse: parseHighlightFrame,
  },
  search_throughput: {
    args: [
      'test',
      '-p',
      'termlet-terminal',
      '--release',
      '--lib',
      'search_throughput',
      '--',
      '--ignored',
      '--nocapture',
    ],
    parse: parseSearchThroughput,
  },
  render_frame_time: {
    args: [
      'test',
      '-p',
      'termlet-terminal',
      '--release',
      '--test',
      'view',
      'render_frame_time',
      '--',
      '--ignored',
      '--nocapture',
    ],
    parse: parseRenderFrameTime,
  },
}

const DEFAULT_PERF_LIST = ['throughput', 'latency', 'snapshot_time', 'highlight_frame', 'search_throughput']

/** @type {Record<string, { label: string, unit: string, higherBetter: boolean, noiseFloor: number }>} */
const PERF_METRICS = {
  throughput_mb_s: { label: '解析吞吐 (200 MB)', unit: 'MB/s', higherBetter: true, noiseFloor: 5 },
  latency_output_p50_us: { label: '输出到画面 p50', unit: 'µs', higherBetter: false, noiseFloor: 5 },
  latency_output_p90_us: { label: '输出到画面 p90', unit: 'µs', higherBetter: false, noiseFloor: 10 },
  latency_key_p50_us: { label: '按键界面处理 p50', unit: 'µs', higherBetter: false, noiseFloor: 2 },
  latency_echo_p50_us: { label: '按键到回显快照 p50', unit: 'µs', higherBetter: false, noiseFloor: 5 },
  latency_own_read_p50_us: { label: '改状态马上读 p50', unit: 'µs', higherBetter: false, noiseFloor: 5 },
  snapshot_0_us: { label: '200×50 快照 (+0 行)', unit: 'µs', higherBetter: false, noiseFloor: 3 },
  snapshot_50_us: { label: '200×50 快照 (+50 行)', unit: 'µs', higherBetter: false, noiseFloor: 4 },
  highlight_5_uncached_ms: { label: '高亮 5 规则无缓存', unit: 'ms', higherBetter: false, noiseFloor: 0.05 },
  highlight_5_scroll_ms: { label: '高亮 5 规则滚动', unit: 'ms', higherBetter: false, noiseFloor: 0.03 },
  highlight_50_uncached_ms: { label: '高亮 50 规则无缓存', unit: 'ms', higherBetter: false, noiseFloor: 0.1 },
  highlight_50_scroll_ms: { label: '高亮 50 规则滚动', unit: 'ms', higherBetter: false, noiseFloor: 0.05 },
  search_extract_ms: { label: '10 万行取文字', unit: 'ms', higherBetter: false, noiseFloor: 1 },
  search_find_ms: { label: '10 万行查找 status=200', unit: 'ms', higherBetter: false, noiseFloor: 1 },
  search_refresh_ms: { label: '增量 500 行刷新查找', unit: 'ms', higherBetter: false, noiseFloor: 0.1 },
  render_log_hl_ms: { label: '每帧渲染（日志+高亮）', unit: 'ms', higherBetter: false, noiseFloor: 0.05 },
  render_emoji_hl_ms: { label: '每帧渲染（宽字符+高亮）', unit: 'ms', higherBetter: false, noiseFloor: 0.05 },
}

function fail(message) {
  console.error(`错误：${message}`)
  process.exit(2)
}

function numberOption(raw, fallback, name) {
  if (raw === undefined) return fallback
  const n = Number(raw)
  if (!Number.isFinite(n) || n < 0) fail(`--${name} 必须是非负数字，收到：${raw}`)
  return n
}

function runCommand(cmd, args, opts = {}) {
  return execFileSync(cmd, args, {
    cwd: ROOT,
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
    stdio: ['ignore', 'pipe', 'pipe'],
    ...opts,
  })
}

function tryCommand(cmd, args, opts = {}) {
  try {
    return runCommand(cmd, args, opts)
  } catch {
    return null
  }
}

function cargoTargetDir() {
  if (process.env.CARGO_TARGET_DIR) return resolve(process.env.CARGO_TARGET_DIR)
  const raw = tryCommand('cargo', ['metadata', '--format-version', '1', '--no-deps'])
  if (raw) {
    try {
      const parsed = JSON.parse(raw)
      if (parsed.target_directory) return parsed.target_directory
    } catch {}
  }
  return join(ROOT, 'target')
}

function workspaceVersion() {
  const toml = readFileSync(join(ROOT, 'Cargo.toml'), 'utf8')
  const m = toml.match(/^\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m)
  return m ? m[1] : null
}

/** 语义化版本解析（忽略前导 v），支持预发布段比较。 */
function parseVersion(raw) {
  const s = String(raw).trim().replace(/^v/, '')
  const m = s.match(/^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/)
  if (!m) return null
  return {
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: Number(m[3]),
    pre: m[4] ? m[4].split('.').map((p) => (/^\d+$/.test(p) ? Number(p) : p)) : [],
  }
}

function compareVersions(a, b) {
  const va = parseVersion(a)
  const vb = parseVersion(b)
  if (!va || !vb) return String(a).localeCompare(String(b))
  for (const k of ['major', 'minor', 'patch']) {
    if (va[k] !== vb[k]) return va[k] - vb[k]
  }
  if (va.pre.length === 0 && vb.pre.length === 0) return 0
  if (va.pre.length === 0) return 1
  if (vb.pre.length === 0) return -1
  const len = Math.max(va.pre.length, vb.pre.length)
  for (let i = 0; i < len; i++) {
    if (i >= va.pre.length) return -1
    if (i >= vb.pre.length) return 1
    const pa = va.pre[i]
    const pb = vb.pre[i]
    if (pa === pb) continue
    if (typeof pa === 'number' && typeof pb === 'number') return pa - pb
    if (typeof pa === 'number') return -1
    if (typeof pb === 'number') return 1
    return pa < pb ? -1 : 1
  }
  return 0
}

/** 把 termlet-<版本>-<后缀> 归一化为 <后缀>，非安装包（清单、签名等）返回 null。 */
function normalizePackageName(filename) {
  const m = filename.match(/^termlet-(.+?)-((?:win|mac|linux)-.+)$/)
  if (!m) return null
  return { version: m[1], key: m[2] }
}

/** 从本地 git 标签或 GitHub Releases 选出早于 currentVersion（若提供）的最新正式版本标签。 */
function resolvePreviousTag(currentVersion, repo) {
  const excludeTag = currentVersion ? `v${String(currentVersion).replace(/^v/, '')}` : null
  const currentNorm = currentVersion ? String(currentVersion).replace(/^v/, '') : null

  const rawTags = tryCommand('git', ['tag', '-l', 'v*'])
  if (rawTags) {
    const tags = rawTags
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter((t) => parseVersion(t)?.pre.length === 0)
      .sort((a, b) => compareVersions(b, a))
    const picked = tags.find((t) => (currentNorm ? compareVersions(t, currentNorm) < 0 : true))
    if (picked) return picked
  }

  const ghOut = tryCommand('gh', ['release', 'list', '--repo', repo, '--limit', '20', '--json', 'tagName,isDraft,isPrerelease'])
  if (ghOut) {
    try {
      const releases = JSON.parse(ghOut)
        .filter((r) => !r.isDraft && !r.isPrerelease && parseVersion(r.tagName))
        .map((r) => r.tagName)
        .sort((a, b) => compareVersions(b, a))
      const picked = releases.find((t) => (currentNorm ? compareVersions(t, currentNorm) < 0 : t !== excludeTag))
      if (picked) return picked
    } catch {}
  }
  return null
}

/** 解析 Cargo.lock 文本，统计工作区包、外部依赖总数、唯一 crate 数与多版本重复 crate。 */
function parseCargoLock(text) {
  const blocks = text.split(/(?:^|\r?\n)\[\[package\]\]\r?\n/).slice(1)
  let total = 0
  let workspace = 0
  /** @type {Map<string, Set<string>>} */
  const externalMap = new Map()
  for (const block of blocks) {
    const nameMatch = block.match(/^name\s*=\s*"([^"]+)"/m)
    const verMatch = block.match(/^version\s*=\s*"([^"]+)"/m)
    if (!nameMatch || !verMatch) continue
    total += 1
    const hasSource = /^source\s*=\s*"/m.test(block)
    if (!hasSource) {
      workspace += 1
      continue
    }
    const name = nameMatch[1]
    const ver = verMatch[1]
    let set = externalMap.get(name)
    if (!set) {
      set = new Set()
      externalMap.set(name, set)
    }
    set.add(ver)
  }
  let external = 0
  /** @type {Record<string, string[]>} */
  const duplicateMap = {}
  for (const [name, versions] of externalMap) {
    external += versions.size
    if (versions.size > 1) {
      duplicateMap[name] = [...versions].sort(compareVersions)
    }
  }
  const unique = externalMap.size
  const duplicates = external - unique
  return {
    total,
    workspace,
    external,
    unique,
    duplicates,
    externalCrates: [...externalMap.keys()].sort(),
    duplicateMap,
  }
}

function compareDeps(baseLock, currLock, limits) {
  const baseSet = new Set(baseLock.externalCrates)
  const currSet = new Set(currLock.externalCrates)
  const addedCrates = currLock.externalCrates.filter((c) => !baseSet.has(c))
  const removedCrates = baseLock.externalCrates.filter((c) => !currSet.has(c))

  const newDuplicates = []
  const resolvedDuplicates = []
  const allDupNames = new Set([...Object.keys(baseLock.duplicateMap), ...Object.keys(currLock.duplicateMap)])
  for (const name of [...allDupNames].sort()) {
    const before = baseLock.duplicateMap[name]?.length ?? 1
    const after = currLock.duplicateMap[name]?.length ?? 1
    if (after > before) {
      newDuplicates.push({ name, before, after, versions: currLock.duplicateMap[name] })
    } else if (after < before) {
      resolvedDuplicates.push({ name, before, after, versions: currLock.duplicateMap[name] ?? [] })
    }
  }

  const externalDelta = currLock.external - baseLock.external
  const externalPct = baseLock.external > 0 ? (externalDelta / baseLock.external) * 100 : 0
  const uniqueDelta = currLock.unique - baseLock.unique
  const duplicatesDelta = currLock.duplicates - baseLock.duplicates

  const warnings = []
  if (externalDelta > limits.maxDepsAdd || externalPct > limits.maxDepsPct) {
    warnings.push(
      `外部依赖条目净增 ${fmtSignedInt(externalDelta)}（${fmtSignedPct(externalPct)}），超过阈值（+${limits.maxDepsAdd} 或 +${limits.maxDepsPct}%）`,
    )
  }
  if (duplicatesDelta > limits.maxDupsAdd) {
    warnings.push(`多版本重复依赖净增 ${fmtSignedInt(duplicatesDelta)}，超过阈值（+${limits.maxDupsAdd}）`)
  }

  return {
    base: {
      total: baseLock.total,
      workspace: baseLock.workspace,
      external: baseLock.external,
      unique: baseLock.unique,
      duplicates: baseLock.duplicates,
    },
    current: {
      total: currLock.total,
      workspace: currLock.workspace,
      external: currLock.external,
      unique: currLock.unique,
      duplicates: currLock.duplicates,
    },
    delta: {
      total: currLock.total - baseLock.total,
      external: externalDelta,
      externalPct,
      unique: uniqueDelta,
      duplicates: duplicatesDelta,
    },
    addedCrates,
    removedCrates,
    newDuplicates,
    resolvedDuplicates,
    warnings,
  }
}

function readLockFromRef(ref, repo) {
  if (!ref || ref === 'WORKTREE') {
    return readFileSync(join(ROOT, 'Cargo.lock'), 'utf8')
  }
  const local = tryCommand('git', ['show', `${ref}:Cargo.lock`])
  if (local !== null) return local
  // CI 浅克隆时回退用 gh API 读取历史标签的 Cargo.lock
  const raw = tryCommand('gh', ['api', `repos/${repo}/contents/Cargo.lock?ref=${encodeURIComponent(ref)}`, '--jq', '.content'])
  if (raw) {
    return Buffer.from(raw.replace(/\s+/g, ''), 'base64').toString('utf8')
  }
  return null
}

/** 从目录采集安装包（以及可选的 stage 二进制）体积。 */
function collectSizesFromDir(dir) {
  const abs = resolve(dir)
  if (!existsSync(abs)) fail(`目录不存在：${abs}`)
  /** @type {Record<string, number>} */
  const items = {}
  let detectedVersion = null
  for (const name of readdirSync(abs)) {
    const full = join(abs, name)
    if (!statSync(full).isFile()) continue
    const norm = normalizePackageName(name)
    if (!norm) continue
    detectedVersion ??= norm.version
    items[norm.key] = statSync(full).size
  }
  for (const bin of STAGE_BINARIES) {
    const full = join(abs, ...bin.rel)
    if (existsSync(full) && statSync(full).isFile()) {
      items[bin.key] = statSync(full).size
    }
  }
  return { version: detectedVersion, items }
}

/** 从本机 cargo release 目录采集二进制体积。 */
function collectLocalBinaries(releaseDir) {
  const dir = resolve(releaseDir ?? join(cargoTargetDir(), 'release'))
  if (!existsSync(dir)) fail(`发布构建目录不存在：${dir}（先运行 cargo build --release -p termlet-desktop -p termlet-cli）`)
  const ext = process.platform === 'win32' ? '.exe' : ''
  const candidates = [
    { key: `bin:${process.platform}-${process.arch}/termlet-desktop${ext}`, name: `termlet-desktop${ext}` },
    { key: `bin:${process.platform}-${process.arch}/termlet${ext}`, name: `termlet${ext}` },
  ]
  /** @type {Record<string, number>} */
  const items = {}
  for (const c of candidates) {
    const full = join(dir, c.name)
    if (existsSync(full) && statSync(full).isFile()) {
      items[c.key] = statSync(full).size
    }
  }
  if (Object.keys(items).length === 0) {
    fail(`在 ${dir} 中未找到 termlet-desktop${ext} 或 termlet${ext}`)
  }
  return { version: workspaceVersion() ?? 'local', items }
}

/** 通过 gh 读取 GitHub Release 中全部安装包的体积（无需下载安装包）。 */
function collectSizesFromRelease(tag, repo) {
  const out = tryCommand('gh', ['release', 'view', tag, '--repo', repo, '--json', 'tagName,assets'])
  if (!out) fail(`无法从 GitHub Releases 读取 ${tag}（仓库 ${repo}），请确认已登录 gh 或传入 --base-dir`)
  const parsed = JSON.parse(out)
  /** @type {Record<string, number>} */
  const items = {}
  for (const asset of parsed.assets ?? []) {
    const norm = normalizePackageName(asset.name)
    if (!norm) continue
    items[norm.key] = Number(asset.size)
  }
  if (Object.keys(items).length === 0) fail(`Release ${tag} 中没有可识别的 termlet-* 安装包`)
  return { version: String(parsed.tagName ?? tag).replace(/^v/, ''), items }
}

function sortSizeKeys(keys) {
  const order = new Map(PACKAGE_ORDER.map((k, i) => [k, i]))
  return [...keys].sort((a, b) => {
    const ia = order.has(a) ? order.get(a) : 1000
    const ib = order.has(b) ? order.get(b) : 1000
    if (ia !== ib) return ia - ib
    return a.localeCompare(b)
  })
}

function compareSizes(baseItems, currItems, limits) {
  const keys = sortSizeKeys(new Set([...Object.keys(baseItems), ...Object.keys(currItems)]))
  const rows = []
  const warnings = []
  const minDeltaBytes = limits.minSizeDeltaKb * 1024
  const maxAbsBytes = limits.maxSizeMb * 1024 * 1024

  for (const key of keys) {
    const base = baseItems[key] ?? null
    const curr = currItems[key] ?? null
    const delta = base !== null && curr !== null ? curr - base : null
    const pct = base !== null && curr !== null && base > 0 ? (delta / base) * 100 : null
    let status = 'OK'
    if (curr === null) {
      status = '缺失'
    } else if (base === null) {
      status = key.startsWith('bin:') ? '参考' : '新增'
    } else if ((pct > limits.maxSizePct && delta > minDeltaBytes) || delta > maxAbsBytes) {
      status = '超阈值'
      warnings.push(
        `${key} 体积增长 ${fmtBytesDelta(delta)}（${fmtSignedPct(pct)}），从 ${fmtMiB(base)} 增至 ${fmtMiB(curr)}`,
      )
    }
    rows.push({ key, base, curr, delta, pct, status })
  }
  return { rows, warnings }
}

// --- 性能基准输出解析 ---

function parseThroughput(stdout) {
  const m = stdout.match(/解析\s+[\d.]+\s+MB\s+用时\s+[\d.]+\s+秒[，,]\s*([\d.]+)\s+MB\/s/)
  if (!m) throw new Error('未能从 throughput 输出中解析吞吐量')
  return { throughput_mb_s: Number(m[1]) }
}

function parseLatency(stdout) {
  const extract = (label) => {
    const re = new RegExp(`${label}[：:]中位数\\s+([\\d.]+)\\s+µs[，,]p90\\s+([\\d.]+)\\s+µs`)
    const m = stdout.match(re)
    if (!m) throw new Error(`未能从 latency 输出中解析「${label}」`)
    return { p50: Number(m[1]), p90: Number(m[2]) }
  }
  const output = extract('输出到画面')
  const key = extract('按键（界面线程上）')
  const echo = extract('按键到回显出现在快照中')
  const own = extract('改了状态马上读')
  return {
    latency_output_p50_us: output.p50,
    latency_output_p90_us: output.p90,
    latency_key_p50_us: key.p50,
    latency_echo_p50_us: echo.p50,
    latency_own_read_p50_us: own.p50,
  }
}

function parseSnapshotTime(stdout) {
  const m0 = stdout.match(/200×50 的快照（多取 0 行）[：:]每次\s+([\d.]+)\s+µs/)
  const m50 = stdout.match(/200×50 的快照（多取 50 行）[：:]每次\s+([\d.]+)\s+µs/)
  if (!m0 || !m50) throw new Error('未能从 snapshot_time 输出中解析快照耗时')
  return { snapshot_0_us: Number(m0[1]), snapshot_50_us: Number(m50[1]) }
}

function parseHighlightFrame(stdout) {
  const parseLine = (count) => {
    const re = new RegExp(
      `${count}\\s+条规则[，,]每帧（200×50）[：:]不缓存\\s+([\\d.]+)\\s+ms[^\\r\\n]*输出滚动\\s+([\\d.]+)\\s+ms`,
    )
    const m = stdout.match(re)
    if (!m) throw new Error(`未能从 highlight_frame 输出中解析 ${count} 条规则`)
    return { uncached: Number(m[1]), scroll: Number(m[2]) }
  }
  const r5 = parseLine(5)
  const r50 = parseLine(50)
  return {
    highlight_5_uncached_ms: r5.uncached,
    highlight_5_scroll_ms: r5.scroll,
    highlight_50_uncached_ms: r50.uncached,
    highlight_50_scroll_ms: r50.scroll,
  }
}

function parseSearchThroughput(stdout) {
  const mText = stdout.match(/只取文字[：:]\d+\s+字节[，,]\s*([\d.]+)\s+毫秒/)
  const mFind = stdout.match(
    /全量查找\s+"status=200"[：:]\d+\s+处[，,]\s*([\d.]+)\s+毫秒\r?\n\s*新输出\s+\d+\s+行后刷新[：:]\d+\s+处[，,]\s*([\d.]+)\s+毫秒/,
  )
  if (!mText || !mFind) throw new Error('未能从 search_throughput 输出中解析查找耗时')
  return {
    search_extract_ms: Number(mText[1]),
    search_find_ms: Number(mFind[1]),
    search_refresh_ms: Number(mFind[2]),
  }
}

function parseRenderFrameTime(stdout) {
  const mLog = stdout.match(/日志[，,]关键词高亮开[：:]每帧\s+([\d.]+)\s+ms/)
  const mEmoji = stdout.match(/彩色宽字符 emoji[，,]关键词高亮开[：:]每帧\s+([\d.]+)\s+ms/)
  if (!mLog || !mEmoji) throw new Error('未能从 render_frame_time 输出中解析每帧渲染耗时')
  return {
    render_log_hl_ms: Number(mLog[1]),
    render_emoji_hl_ms: Number(mEmoji[1]),
  }
}

function comparePerf(baseMetrics, currMetrics, limits) {
  const rows = []
  const warnings = []
  for (const [key, value] of Object.entries(currMetrics)) {
    const spec = PERF_METRICS[key] ?? { label: key, unit: '', higherBetter: false, noiseFloor: 0 }
    const base = baseMetrics?.[key] ?? null
    const delta = base !== null ? value - base : null
    const pct = base !== null && base > 0 ? (delta / base) * 100 : null
    let status = base === null ? '基线无' : 'OK'
    if (base !== null && pct !== null) {
      if (spec.higherBetter) {
        if (-pct > limits.maxDropPct && -delta > spec.noiseFloor) {
          status = '回退'
          warnings.push(
            `${spec.label} 下降 ${Math.abs(pct).toFixed(1)}%（${fmtNum(base)} → ${fmtNum(value)} ${spec.unit}，阈值 -${limits.maxDropPct}%）`,
          )
        }
      } else if (pct > limits.maxSlowPct && delta > spec.noiseFloor) {
        status = '回退'
        warnings.push(
          `${spec.label} 变慢 +${pct.toFixed(1)}%（${fmtNum(base)} → ${fmtNum(value)} ${spec.unit}，阈值 +${limits.maxSlowPct}%）`,
        )
      }
    }
    rows.push({
      key,
      label: spec.label,
      unit: spec.unit,
      base,
      curr: value,
      delta,
      pct,
      status,
    })
  }
  return { rows, warnings }
}

// --- 格式化与报告输出 ---

function fmtMiB(bytes) {
  if (bytes === null) return '-'
  if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(2)} MiB`
  return `${(bytes / 1024).toFixed(1)} KiB`
}

function fmtBytesDelta(delta) {
  if (delta === null) return '-'
  const sign = delta > 0 ? '+' : delta < 0 ? '-' : ''
  const abs = Math.abs(delta)
  if (abs >= 1024 * 1024) return `${sign}${(abs / 1024 / 1024).toFixed(2)} MiB`
  return `${sign}${(abs / 1024).toFixed(1)} KiB`
}

function fmtSignedInt(n) {
  return n > 0 ? `+${n}` : `${n}`
}

function fmtSignedPct(pct) {
  if (pct === null) return '-'
  return `${pct > 0 ? '+' : ''}${pct.toFixed(2)}%`
}

function fmtNum(v) {
  if (v === null) return '-'
  if (Math.abs(v) >= 100) return v.toFixed(1)
  if (Math.abs(v) >= 10) return v.toFixed(2)
  return v.toFixed(3)
}

function renderDepsMarkdown(baseLabel, targetLabel, diff) {
  const lines = [
    `### 依赖规模对比（${baseLabel} → ${targetLabel}）`,
    '',
    '| 指标 | 基线 | 当前 | 变化 |',
    '|---|---:|---:|---:|',
    `| 锁文件总条目 | ${diff.base.total} | ${diff.current.total} | ${fmtSignedInt(diff.delta.total)} |`,
    `| 外部依赖条目 | ${diff.base.external} | ${diff.current.external} | ${fmtSignedInt(diff.delta.external)} (${fmtSignedPct(diff.delta.externalPct)}) |`,
    `| 唯一外部 crate | ${diff.base.unique} | ${diff.current.unique} | ${fmtSignedInt(diff.delta.unique)} |`,
    `| 重复多版本条目 | ${diff.base.duplicates} | ${diff.current.duplicates} | ${fmtSignedInt(diff.delta.duplicates)} |`,
    '',
  ]
  if (diff.addedCrates.length > 0) {
    const preview = diff.addedCrates.slice(0, 15).join(', ')
    const extra = diff.addedCrates.length > 15 ? ` 等共 ${diff.addedCrates.length} 个` : ''
    lines.push(`- 新增外部 crate（${diff.addedCrates.length}）：\`${preview}\`${extra}`)
  }
  if (diff.removedCrates.length > 0) {
    const preview = diff.removedCrates.slice(0, 15).join(', ')
    const extra = diff.removedCrates.length > 15 ? ` 等共 ${diff.removedCrates.length} 个` : ''
    lines.push(`- 移除外部 crate（${diff.removedCrates.length}）：\`${preview}\`${extra}`)
  }
  if (diff.newDuplicates.length > 0) {
    lines.push(
      `- 新增多版本重复（${diff.newDuplicates.length}）：${diff.newDuplicates.map((d) => `\`${d.name}\` (${d.versions.join(', ')})`).join('、')}`,
    )
  }
  if (diff.resolvedDuplicates.length > 0) {
    lines.push(
      `- 减少多版本重复（${diff.resolvedDuplicates.length}）：${diff.resolvedDuplicates.map((d) => `\`${d.name}\``).join('、')}`,
    )
  }
  if (diff.warnings.length > 0) {
    lines.push('', ...diff.warnings.map((w) => `> ⚠️ ${w}`))
  }
  return lines.join('\n')
}

function renderSizeMarkdown(baseLabel, currLabel, sizeDiff) {
  const lines = [
    `### 安装包与二进制体积对比（${baseLabel} → ${currLabel}）`,
    '',
    '| 产物 | 基线 | 当前 | 变化 | 比例 | 状态 |',
    '|---|---:|---:|---:|---:|---|',
  ]
  for (const r of sizeDiff.rows) {
    const badge = r.status === '超阈值' ? '⚠️ 超阈值' : r.status
    lines.push(
      `| \`${r.key}\` | ${fmtMiB(r.base)} | ${fmtMiB(r.curr)} | ${fmtBytesDelta(r.delta)} | ${fmtSignedPct(r.pct)} | ${badge} |`,
    )
  }
  if (sizeDiff.warnings.length > 0) {
    lines.push('', ...sizeDiff.warnings.map((w) => `> ⚠️ ${w}`))
  }
  return lines.join('\n')
}

function renderPerfMarkdown(baseMeta, currMeta, perfDiff) {
  const lines = [
    `### 终端性能基线对比（${baseMeta ? baseMeta.gitSha || 'baseline' : '无基线'} → ${currMeta.gitSha || 'HEAD'}）`,
    '',
    '| 指标 | 基线 | 当前 | 变化 | 状态 |',
    '|---|---:|---:|---:|---|',
  ]
  for (const r of perfDiff.rows) {
    const baseStr = r.base !== null ? `${fmtNum(r.base)} ${r.unit}` : '-'
    const currStr = `${fmtNum(r.curr)} ${r.unit}`
    const badge = r.status === '回退' ? '⚠️ 回退' : r.status
    lines.push(`| ${r.label} | ${baseStr} | ${currStr} | ${fmtSignedPct(r.pct)} | ${badge} |`)
  }
  if (perfDiff.warnings.length > 0) {
    lines.push('', ...perfDiff.warnings.map((w) => `> ⚠️ ${w}`))
  }
  return lines.join('\n')
}

function emitWarningsAndOutput({ markdown, jsonObj, warnings, values }) {
  if (values.markdown) {
    const out = resolve(values.markdown)
    mkdirSync(dirname(out), { recursive: true })
    writeFileSync(out, `${markdown}\n`)
  }
  if (values.summary && process.env.GITHUB_STEP_SUMMARY) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${markdown}\n\n`)
  }
  if (process.env.GITHUB_ACTIONS === 'true') {
    for (const w of warnings) {
      console.log(`::warning::${w}`)
    }
  }
  if (values.json) {
    console.log(JSON.stringify(jsonObj, null, 2))
  } else {
    console.log(markdown)
  }
  if (warnings.length > 0 && values.strict) {
    process.exit(1)
  }
}

// --- 子命令实现 ---

function depsCommand(values) {
  const repo = values.repo ?? DEFAULT_REPO
  const targetRef = values.target ?? 'WORKTREE'
  const currentVer = targetRef === 'WORKTREE' ? workspaceVersion() : targetRef
  const baseRef = values.base ?? resolvePreviousTag(targetRef === 'WORKTREE' ? null : currentVer, repo)
  if (!baseRef) fail('找不到可用于对比的上一个版本标签，请显式传入 --base <git-ref>')

  const baseRaw = readLockFromRef(baseRef, repo)
  if (baseRaw === null) fail(`无法读取 ${baseRef} 的 Cargo.lock`)
  const currRaw = readLockFromRef(targetRef, repo)
  if (currRaw === null) fail(`无法读取 ${targetRef} 的 Cargo.lock`)

  const limits = {
    maxDepsAdd: numberOption(values['max-deps-add'], DEFAULTS.maxDepsAdd, 'max-deps-add'),
    maxDepsPct: numberOption(values['max-deps-pct'], DEFAULTS.maxDepsPct, 'max-deps-pct'),
    maxDupsAdd: numberOption(values['max-dups-add'], DEFAULTS.maxDupsAdd, 'max-dups-add'),
  }
  const diff = compareDeps(parseCargoLock(baseRaw), parseCargoLock(currRaw), limits)
  const targetLabel = targetRef === 'WORKTREE' ? '工作区' : targetRef
  const markdown = renderDepsMarkdown(baseRef, targetLabel, diff)
  emitWarningsAndOutput({
    markdown,
    jsonObj: { base: baseRef, target: targetRef, deps: diff },
    warnings: diff.warnings,
    values,
  })
}

function sizeCommand(values) {
  const repo = values.repo ?? DEFAULT_REPO
  const modeCount = [Boolean(values.dir), Boolean(values.tag), Boolean(values.bins)].filter(Boolean).length
  if (modeCount !== 1) {
    fail('size 必须在 --dir <产物目录>、--tag <vX.Y.Z>、--bins 三者中正好选一种')
  }

  let curr
  let currLabel
  let targetRef = 'WORKTREE'
  if (values.dir) {
    curr = collectSizesFromDir(values.dir)
    currLabel = curr.version ? `v${curr.version}` : resolve(values.dir)
    targetRef = curr.version && tryCommand('git', ['rev-parse', '--verify', `v${curr.version}`]) ? `v${curr.version}` : 'WORKTREE'
  } else if (values.tag) {
    curr = collectSizesFromRelease(values.tag, repo)
    currLabel = values.tag
    targetRef = values.tag
  } else {
    curr = collectLocalBinaries(values['release-dir'])
    currLabel = `${curr.version} (${process.platform}-${process.arch})`
  }

  if (values.save) {
    const out = resolve(values.save)
    mkdirSync(dirname(out), { recursive: true })
    writeFileSync(
      out,
      `${JSON.stringify({ version: curr.version, recordedAt: new Date().toISOString(), items: curr.items }, null, 2)}\n`,
    )
    console.error(`已保存体积基线到 ${out}`)
  }

  let baseItems = {}
  let baseLabel = '无基线'
  let baseTagForDeps = null

  if (values['base-dir']) {
    const b = collectSizesFromDir(values['base-dir'])
    baseItems = b.items
    baseLabel = b.version ? `v${b.version}` : resolve(values['base-dir'])
  } else if (values.baseline) {
    const abs = resolve(values.baseline)
    if (!existsSync(abs)) fail(`体积基线文件不存在：${abs}`)
    const parsed = JSON.parse(readFileSync(abs, 'utf8'))
    baseItems = parsed.items ?? {}
    baseLabel = parsed.version ? `基线 ${parsed.version}` : abs
  } else if (!values.bins) {
    const prevTag = values.base ?? resolvePreviousTag(curr.version, repo)
    if (!prevTag) fail('找不到上一个正式版本标签，请传入 --base <vX.Y.Z> 或 --base-dir <目录>')
    const b = collectSizesFromRelease(prevTag, repo)
    baseItems = b.items
    baseLabel = prevTag
    baseTagForDeps = prevTag
  } else {
    baseTagForDeps = values.base ?? resolvePreviousTag(null, repo)
  }

  const limits = {
    maxSizePct: numberOption(values['max-size-pct'], DEFAULTS.maxSizePct, 'max-size-pct'),
    minSizeDeltaKb: numberOption(values['min-size-delta-kb'], DEFAULTS.minSizeDeltaKb, 'min-size-delta-kb'),
    maxSizeMb: numberOption(values['max-size-mb'], DEFAULTS.maxSizeMb, 'max-size-mb'),
    maxDepsAdd: numberOption(values['max-deps-add'], DEFAULTS.maxDepsAdd, 'max-deps-add'),
    maxDepsPct: numberOption(values['max-deps-pct'], DEFAULTS.maxDepsPct, 'max-deps-pct'),
    maxDupsAdd: numberOption(values['max-dups-add'], DEFAULTS.maxDupsAdd, 'max-dups-add'),
  }

  const sizeDiff = compareSizes(baseItems, curr.items, limits)
  const sections = [renderSizeMarkdown(baseLabel, currLabel, sizeDiff)]
  const warnings = [...sizeDiff.warnings]
  let depsDiff = null

  if (!values['no-deps'] && baseTagForDeps) {
    const baseLockRaw = readLockFromRef(baseTagForDeps, repo)
    const currLockRaw = readLockFromRef(targetRef, repo)
    if (baseLockRaw && currLockRaw) {
      depsDiff = compareDeps(parseCargoLock(baseLockRaw), parseCargoLock(currLockRaw), limits)
      sections.push(renderDepsMarkdown(baseTagForDeps, currLabel, depsDiff))
      warnings.push(...depsDiff.warnings)
    }
  }

  emitWarningsAndOutput({
    markdown: sections.join('\n\n'),
    jsonObj: { base: baseLabel, current: currLabel, size: sizeDiff, deps: depsDiff },
    warnings,
    values,
  })
}

function perfCommand(values) {
  const selected = values.all
    ? Object.keys(PERF_BENCHES)
    : values.only
      ? values.only
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean)
      : DEFAULT_PERF_LIST
  for (const name of selected) {
    if (!PERF_BENCHES[name]) {
      fail(`未知基准名：${name}（可选：${Object.keys(PERF_BENCHES).join(', ')}）`)
    }
  }

  const defaultBaseline = join(cargoTargetDir(), 'metrics', 'perf-baseline.json')
  const baselinePath = values['no-baseline']
    ? null
    : values.baseline
      ? resolve(values.baseline)
      : existsSync(defaultBaseline)
        ? defaultBaseline
        : null
  let baseline = null
  if (baselinePath) {
    if (!existsSync(baselinePath)) fail(`性能基线文件不存在：${baselinePath}`)
    baseline = JSON.parse(readFileSync(baselinePath, 'utf8'))
  }

  /** @type {Record<string, number>} */
  const metrics = {}
  for (const name of selected) {
    console.error(`正在运行基准 ${name}（release 构建）...`)
    const stdout = runCommand('cargo', PERF_BENCHES[name].args)
    Object.assign(metrics, PERF_BENCHES[name].parse(stdout))
  }

  const currMeta = {
    version: workspaceVersion(),
    gitSha: tryCommand('git', ['rev-parse', '--short', 'HEAD'])?.trim() ?? null,
    recordedAt: new Date().toISOString(),
    host: {
      platform: process.platform,
      arch: process.arch,
      cpu: os.cpus()[0]?.model?.trim() ?? 'unknown',
      rustc: tryCommand('rustc', ['--version'])?.trim() ?? 'unknown',
    },
    metrics,
  }

  if (values.save || values['save-baseline']) {
    const savePath = values.save ? resolve(values.save) : defaultBaseline
    mkdirSync(dirname(savePath), { recursive: true })
    writeFileSync(savePath, `${JSON.stringify(currMeta, null, 2)}\n`)
    console.error(`已保存性能基线到 ${savePath}`)
  }

  const limits = {
    maxDropPct: numberOption(values['max-drop-pct'], DEFAULTS.maxDropPct, 'max-drop-pct'),
    maxSlowPct: numberOption(values['max-slow-pct'], DEFAULTS.maxSlowPct, 'max-slow-pct'),
  }
  const perfDiff = comparePerf(baseline?.metrics ?? null, metrics, limits)
  const notes = []
  if (baseline?.host && (baseline.host.cpu !== currMeta.host.cpu || baseline.host.platform !== currMeta.host.platform)) {
    notes.push(
      `> 注意：基线环境（${baseline.host.platform} / ${baseline.host.cpu}）与本机（${currMeta.host.platform} / ${currMeta.host.cpu}）不同，结果仅供参考。`,
    )
  }
  const markdown = [renderPerfMarkdown(baseline, currMeta, perfDiff), ...notes].join('\n\n')
  emitWarningsAndOutput({
    markdown,
    jsonObj: { baseline: baseline ? { gitSha: baseline.gitSha, host: baseline.host } : null, current: currMeta, perf: perfDiff },
    warnings: perfDiff.warnings,
    values,
  })
}

function assertEq(actual, expected, msg) {
  if (actual !== expected) throw new Error(`${msg}: 期望 ${JSON.stringify(expected)}，实际 ${JSON.stringify(actual)}`)
}

function selftest() {
  // 1. 版本比较
  const versions = ['0.3.9', '0.3.10', '0.3.11', '0.3.12', '0.3.13-rc.1', '0.3.13', '0.4.0']
  for (let i = 1; i < versions.length; i++) {
    if (!(compareVersions(versions[i], versions[i - 1]) > 0 && compareVersions(versions[i - 1], versions[i]) < 0)) {
      fail(`版本排序错误：${versions[i - 1]} vs ${versions[i]}`)
    }
  }

  // 2. 包名归一化
  assertEq(normalizePackageName('termlet-0.3.12-win-x64.exe')?.key, 'win-x64.exe', 'win installer')
  assertEq(normalizePackageName('termlet-0.3.12-rc.1-mac-arm64.zip')?.key, 'mac-arm64.zip', 'prerelease mac zip')
  assertEq(normalizePackageName('latest.yml'), null, 'manifest ignored')
  assertEq(normalizePackageName('SHA256SUMS.minisig'), null, 'signature ignored')

  // 3. Cargo.lock 解析与阈值告警
  const lockA = `
version = 4

[[package]]
name = "termlet-core"
version = "0.3.11"

[[package]]
name = "serde"
version = "1.0.210"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
`
  const lockB = `${lockA}
[[package]]
name = "foo"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "bar"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
`
  const parsedA = parseCargoLock(lockA)
  const parsedB = parseCargoLock(lockB)
  assertEq(parsedA.workspace, 1, 'workspace count')
  assertEq(parsedA.external, 2, 'base external')
  assertEq(parsedB.external, 4, 'curr external')
  assertEq(parsedB.unique, 3, 'curr unique')
  assertEq(parsedB.duplicates, 1, 'curr duplicates')
  const depsDiff = compareDeps(parsedA, parsedB, { maxDepsAdd: 1, maxDepsPct: 50, maxDupsAdd: 0 })
  assertEq(depsDiff.addedCrates.join(','), 'bar', 'added crate')
  assertEq(depsDiff.newDuplicates.length, 1, 'new duplicate detected')
  assertEq(depsDiff.warnings.length, 2, 'deps warnings triggered')

  // 4. 体积对比与阈值
  const sizeDiff = compareSizes(
    { 'win-x64.exe': 20 * 1024 * 1024, 'mac-arm64.zip': 30 * 1024 * 1024 },
    { 'win-x64.exe': 20.4 * 1024 * 1024, 'mac-arm64.zip': 32.5 * 1024 * 1024 },
    DEFAULTS,
  )
  assertEq(sizeDiff.rows[0].status, 'OK', 'small growth ok')
  assertEq(sizeDiff.rows[1].status, '超阈值', 'large growth alerts')
  assertEq(sizeDiff.warnings.length, 1, 'size warning count')

  // 5. 全部终端基准输出解析与回退检测
  const parsedPerf = {
    ...parseThroughput('解析 200 MB 用时 1.90 秒，105 MB/s\n'),
    ...parseLatency(
      [
        '输出到画面：中位数 38.2 µs，p90 52.1 µs，p99 90.0 µs',
        '按键（界面线程上）：中位数 1.8 µs，p90 2.5 µs，p99 4.1 µs',
        '按键到回显出现在快照中：中位数 35.0 µs，p90 48.0 µs，p99 81.2 µs',
        '改了状态马上读：中位数 26.5 µs，p90 50.0 µs，p99 77.0 µs',
      ].join('\n'),
    ),
    ...parseSnapshotTime(
      '200×50 的快照（多取 0 行）：每次 22.4 µs\n200×50 的快照（多取 50 行）：每次 31.2 µs\n',
    ),
    ...parseHighlightFrame(
      [
        '4 条规则，每帧（200×50）：不缓存 0.400 ms（不合并成 RegexSet 0.600 ms），输出滚动 0.030 ms，内容不变 0.002 ms',
        '5 条规则，每帧（200×50）：不缓存 0.450 ms（不合并成 RegexSet 0.700 ms），输出滚动 0.042 ms，内容不变 0.002 ms',
        '50 条规则，每帧（200×50）：不缓存 1.900 ms（不合并成 RegexSet 5.100 ms），输出滚动 0.120 ms，内容不变 0.003 ms',
      ].join('\n'),
    ),
    ...parseSearchThroughput(
      [
        '只取文字：15000000 字节，12.3 毫秒',
        '全量查找 "no-such-text"：0 处，11.0 毫秒',
        '  新输出 500 行后刷新：0 处，0.20 毫秒',
        '全量查找 "status=200"：100000 处，18.5 毫秒',
        '  新输出 500 行后刷新：100000 处，0.45 毫秒',
      ].join('\n'),
    ),
    ...parseRenderFrameTime(
      '日志，关键词高亮关：每帧 0.180 ms\n日志，关键词高亮开：每帧 0.215 ms\n彩色宽字符 emoji，关键词高亮开：每帧 0.410 ms\n',
    ),
  }
  assertEq(parsedPerf.throughput_mb_s, 105, 'throughput parsed')
  assertEq(parsedPerf.latency_output_p50_us, 38.2, 'latency output parsed')
  assertEq(parsedPerf.snapshot_50_us, 31.2, 'snapshot 50 parsed')
  assertEq(parsedPerf.highlight_50_scroll_ms, 0.12, 'highlight 50 parsed')
  assertEq(parsedPerf.search_refresh_ms, 0.45, 'search refresh parsed')
  assertEq(parsedPerf.render_emoji_hl_ms, 0.41, 'render emoji parsed')

  // 底噪保护：按键 p50 1.8 -> 2.3 (+27.8% 但仅 +0.5 µs < 2 µs 底噪) 不误报；吞吐 105 -> 88 (-16.2%) 必报
  const perfDiff = comparePerf(
    parsedPerf,
    { ...parsedPerf, latency_key_p50_us: 2.3, throughput_mb_s: 88, search_find_ms: 25.0 },
    DEFAULTS,
  )
  assertEq(perfDiff.warnings.length, 2, 'perf regressions caught with noise floor')

  // 6. Markdown 渲染不为空
  const md = [
    renderSizeMarkdown('v0.3.11', 'v0.3.12', sizeDiff),
    renderDepsMarkdown('v0.3.11', 'v0.3.12', depsDiff),
    renderPerfMarkdown({ gitSha: 'base' }, { gitSha: 'curr' }, perfDiff),
  ].join('\n\n')
  if (!md.includes('⚠️ 超阈值') || !md.includes('⚠️ 回退')) fail('Markdown 告警标记缺失')

  console.log(
    `metrics selftest 通过：版本排序、${PACKAGE_ORDER.length} 类包名归一化、Cargo.lock 依赖对比、` +
      `${Object.keys(PERF_METRICS).length} 项终端基准解析与阈值告警全部正常`,
  )
}

const [command, ...rest] = process.argv.slice(2)
const { values } = parseArgs({
  args: rest,
  options: {
    base: { type: 'string' },
    'base-dir': { type: 'string' },
    baseline: { type: 'string' },
    target: { type: 'string' },
    dir: { type: 'string' },
    tag: { type: 'string' },
    bins: { type: 'boolean' },
    'release-dir': { type: 'string' },
    repo: { type: 'string' },
    only: { type: 'string' },
    save: { type: 'string' },
    'save-baseline': { type: 'boolean' },
    markdown: { type: 'string' },
    'max-size-pct': { type: 'string' },
    'min-size-delta-kb': { type: 'string' },
    'max-size-mb': { type: 'string' },
    'max-deps-add': { type: 'string' },
    'max-deps-pct': { type: 'string' },
    'max-dups-add': { type: 'string' },
    'max-drop-pct': { type: 'string' },
    'max-slow-pct': { type: 'string' },
    'no-deps': { type: 'boolean' },
    'no-baseline': { type: 'boolean' },
    all: { type: 'boolean' },
    summary: { type: 'boolean' },
    json: { type: 'boolean' },
    strict: { type: 'boolean' },
  },
  allowPositionals: true,
})

if (command === 'deps') depsCommand(values)
else if (command === 'size') sizeCommand(values)
else if (command === 'perf') perfCommand(values)
else if (command === 'selftest') selftest()
else fail('用法：node scripts/metrics.mjs <deps|size|perf|selftest> [选项]（详见脚本头部注释）')
