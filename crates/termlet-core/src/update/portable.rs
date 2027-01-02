//! Windows 便携版应用内更新：把已校验签名的 `termlet-<版本>-win-<架构>-portable.zip`
//! 解压到目标便携目录下的暂存目录，核对布局与 PE 架构（禁止包含 `data/`、必须含 `Termlet.exe`、
//! `bin\termlet.exe` 与 `portable.txt`）后，启动脱离父进程的隐藏 PowerShell 辅助脚本：
//! 等当前 `Termlet.exe` 退出并释放可能残留的便携版 `OpenConsole.exe` / `bin\termlet.exe` 后，
//! 将受管程序文件原子替换到位（任一步失败自动回滚、绝不触碰 `data/` 与用户自有文件、原位保留
//! `portable.txt`），清理临时目录并按需重新启动 `Termlet.exe`。
//! 目标目录缺少写入权限时提前降级为 [`InstallOutcome::HandedToOs`]，由调用方在资源管理器中定位已校验的 zip。

#[cfg(any(test, windows))]
use std::fs::File;
#[cfg(windows)]
use std::io;
#[cfg(any(test, windows))]
use std::io::{Read as _, Seek as _, SeekFrom};
#[cfg(any(test, windows))]
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
use super::InstallOutcome;
#[cfg(windows)]
use super::{BACKUP_PREFIX, STAGE_PREFIX};

/// 便携版 zip 内的顶层文件夹名（与 `scripts/release.mjs` 的 `PORTABLE_FOLDER` 一致）。
#[cfg(any(test, windows))]
pub(super) const PORTABLE_FOLDER: &str = "Termlet";

/// 便携版标记文件名（与 `termlet_proto::endpoint::PORTABLE_MARKER` 一致）。
#[cfg(any(test, windows))]
const PORTABLE_MARKER: &str = termlet_proto::endpoint::PORTABLE_MARKER;

/// PE COFF `Machine` 字段（与 `scripts/release.mjs` 的 `checkWindowsArch` 一致）。
#[cfg(any(test, windows))]
const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
#[cfg(any(test, windows))]
const IMAGE_FILE_MACHINE_ARM64: u16 = 0xAA64;

/// 校验文件是否为合法的 Windows PE 可执行文件，且 COFF 机器类型与 `expected_arch` 一致。
#[cfg(any(test, windows))]
pub(super) fn validate_pe_arch(path: &Path, expected_arch: &str) -> Result<(), String> {
    let want_machine = match expected_arch {
        "x86_64" => IMAGE_FILE_MACHINE_AMD64,
        "aarch64" => IMAGE_FILE_MACHINE_ARM64,
        other => return Err(format!("不支持的 Windows 架构：{other}")),
    };
    let mut file = File::open(path).map_err(|e| format!("无法打开 {}：{e}", path.display()))?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).map_err(|_| {
        format!(
            "{} 不是有效的 Windows 可执行文件（DOS 头不完整）",
            path.display()
        )
    })?;
    if &dos[0..2] != b"MZ" {
        return Err(format!("{} 缺少 PE 魔数 MZ", path.display()));
    }
    let pe_offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]) as u64;
    if !(64..=64 * 1024).contains(&pe_offset) {
        return Err(format!(
            "{} 的 PE 头偏移异常（{pe_offset}）",
            path.display()
        ));
    }
    file.seek(SeekFrom::Start(pe_offset))
        .map_err(|e| format!("读取 {} 的 PE 头失败：{e}", path.display()))?;
    let mut pe = [0u8; 6];
    file.read_exact(&mut pe)
        .map_err(|_| format!("{} 的 PE 头不完整", path.display()))?;
    if &pe[0..4] != b"PE\0\0" {
        return Err(format!("{} 缺少 PE 签名", path.display()));
    }
    let machine = u16::from_le_bytes([pe[4], pe[5]]);
    if machine != want_machine {
        return Err(format!(
            "{} 的架构不匹配（期望 {expected_arch} / 0x{want_machine:04X}，实际 0x{machine:04X}）",
            path.display()
        ));
    }
    Ok(())
}

/// 核对解压出来的便携版目录布局是否完整、架构是否匹配，并拒绝夹带 `data` 目录的异常包。
#[cfg(any(test, windows))]
pub(super) fn validate_extracted_portable(
    fresh_dir: &Path,
    expected_arch: &str,
) -> Result<(), String> {
    if !fresh_dir.is_dir() {
        return Err(format!("便携包中缺少 {PORTABLE_FOLDER} 目录"));
    }
    let entries = std::fs::read_dir(fresh_dir)
        .map_err(|e| format!("无法读取解压目录 {}：{e}", fresh_dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case(termlet_proto::endpoint::PORTABLE_DATA_DIR) {
            return Err("便携包中不应包含 data 目录".into());
        }
    }
    let app_exe = fresh_dir.join("Termlet.exe");
    if !app_exe.is_file() {
        return Err("便携包中缺少主程序 Termlet.exe".into());
    }
    validate_pe_arch(&app_exe, expected_arch)?;

    let cli_exe = fresh_dir.join("bin").join("termlet.exe");
    if !cli_exe.is_file() {
        return Err("便携包中缺少命令行工具 bin/termlet.exe".into());
    }
    validate_pe_arch(&cli_exe, expected_arch)?;

    if !fresh_dir.join(PORTABLE_MARKER).is_file() {
        return Err(format!("便携包中缺少标记文件 {PORTABLE_MARKER}"));
    }
    Ok(())
}

/// 退出后由隐藏 PowerShell 5.1 执行的替换脚本（UTF-8 带 BOM 写入暂存目录，全部路径经环境变量传入，
/// 避免空格、方括号、中文与引号转义问题；并避开 `-EncodedCommand` 的安全软件误报）。
#[cfg(any(test, windows))]
pub(super) fn apply_script() -> &'static str {
    r#"$ErrorActionPreference = 'Stop'

$parentPid = [int]$env:TERMLET_UPD_PID
$targetDir = [System.IO.Path]::GetFullPath($env:TERMLET_UPD_TARGET).TrimEnd('\', '/')
$freshDir = [System.IO.Path]::GetFullPath($env:TERMLET_UPD_FRESH).TrimEnd('\', '/')
$stageDir = [System.IO.Path]::GetFullPath($env:TERMLET_UPD_STAGE).TrimEnd('\', '/')
$backupDir = [System.IO.Path]::GetFullPath($env:TERMLET_UPD_BACKUP).TrimEnd('\', '/')
$runAfter = $env:TERMLET_UPD_RUN_AFTER -eq '1'
$maxRetries = 20
if ($env:TERMLET_UPD_RETRIES) {
    $parsed = 0
    if ([int]::TryParse($env:TERMLET_UPD_RETRIES, [ref]$parsed) -and $parsed -ge 1) {
        $maxRetries = $parsed
    }
}

function Test-EntryExists([string]$path) {
    return [System.IO.File]::Exists($path) -or [System.IO.Directory]::Exists($path)
}

function Remove-EntryQuietly([string]$path) {
    if (Test-EntryExists $path) {
        Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# 1. 等待原 Termlet 进程退出（最多 30 秒）；超时则安全放弃，不强杀带窗口的进程
$exited = $false
for ($i = 0; $i -lt 200; $i++) {
    try {
        $p = [System.Diagnostics.Process]::GetProcessById($parentPid)
        if ($p.HasExited) {
            $exited = $true
            break
        }
    } catch {
        $exited = $true
        break
    }
    Start-Sleep -Milliseconds 150
}
if (-not $exited) {
    Remove-EntryQuietly $stageDir
    exit 1
}

# 2. 结束便携目录中残留的 OpenConsole.exe 或后台 bin\termlet.exe（别处的进程绝不动）
try {
    $prefix = $targetDir + '\'
    $procs = @(Get-CimInstance -ClassName Win32_Process -Filter "Name = 'OpenConsole.exe' OR Name = 'termlet.exe'" |
        Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) })
    foreach ($proc in $procs) {
        Stop-Process -Id $proc.ProcessId -Force -ErrorAction SilentlyContinue
    }
    foreach ($proc in $procs) {
        Wait-Process -Id $proc.ProcessId -Timeout 5 -ErrorAction SilentlyContinue
    }
} catch {
    # 查不了进程时继续尝试替换（后续移动带重试）
}

function Move-EntryWithRetry([string]$src, [string]$dst, [int]$retries) {
    for ($attempt = 1; $attempt -le $retries; $attempt++) {
        try {
            if ([System.IO.Directory]::Exists($src)) {
                [System.IO.Directory]::Move($src, $dst)
            } else {
                [System.IO.File]::Move($src, $dst)
            }
            return
        } catch {
            if ($attempt -eq $retries) {
                throw
            }
            Start-Sleep -Milliseconds 250
        }
    }
}

# 3. 确定本次替换的顶层条目：绝不触碰 data/，且已有 portable.txt 原位保留
$portableMarker = 'portable.txt'
$preservePortable = [System.IO.File]::Exists((Join-Path $targetDir $portableMarker))
$freshEntries = New-Object System.Collections.Generic.List[string]
foreach ($item in @(Get-ChildItem -LiteralPath $freshDir -Force)) {
    if ([string]::Equals($item.Name, 'data', [System.StringComparison]::OrdinalIgnoreCase)) {
        continue
    }
    if ($preservePortable -and [string]::Equals($item.Name, $portableMarker, [System.StringComparison]::OrdinalIgnoreCase)) {
        continue
    }
    $freshEntries.Add($item.Name)
}

$backupTargets = New-Object System.Collections.Generic.List[string]
foreach ($name in $freshEntries) {
    if (Test-EntryExists (Join-Path $targetDir $name)) {
        $backupTargets.Add($name)
    }
}
foreach ($item in @(Get-ChildItem -LiteralPath $targetDir -Force -File -ErrorAction SilentlyContinue)) {
    if ($item.Name -match '^license_.*\.txt$') {
        $already = $false
        foreach ($n in $backupTargets) {
            if ([string]::Equals($n, $item.Name, [System.StringComparison]::OrdinalIgnoreCase)) {
                $already = $true
                break
            }
        }
        if (-not $already) {
            $backupTargets.Add($item.Name)
        }
    }
}

[System.IO.Directory]::CreateDirectory($backupDir) | Out-Null
$backedUp = New-Object System.Collections.Generic.List[string]
$installed = New-Object System.Collections.Generic.List[string]

try {
    foreach ($name in $backupTargets) {
        $src = Join-Path $targetDir $name
        $dst = Join-Path $backupDir $name
        Move-EntryWithRetry $src $dst $maxRetries
        $backedUp.Add($name)
    }
    foreach ($name in $freshEntries) {
        $src = Join-Path $freshDir $name
        $dst = Join-Path $targetDir $name
        Move-EntryWithRetry $src $dst $maxRetries
        $installed.Add($name)
    }
} catch {
    # 任一步失败：撤回已移入的新文件，把备份全部恢复原位；若有任一项未能恢复，保留备份目录供人工找回
    for ($i = $installed.Count - 1; $i -ge 0; $i--) {
        Remove-EntryQuietly (Join-Path $targetDir $installed[$i])
    }
    $allRestored = $true
    for ($i = $backedUp.Count - 1; $i -ge 0; $i--) {
        $name = $backedUp[$i]
        $src = Join-Path $backupDir $name
        $dst = Join-Path $targetDir $name
        if (Test-EntryExists $src) {
            try {
                Move-EntryWithRetry $src $dst 5
            } catch {
                $allRestored = $false
            }
        }
    }
    if ($allRestored) {
        Remove-EntryQuietly $backupDir
    }
    Remove-EntryQuietly $stageDir
    exit 1
}

# 4. 清理备份与暂存目录，按需重新打开 Termlet.exe
Remove-EntryQuietly $backupDir
Remove-EntryQuietly $stageDir
if ($runAfter) {
    $exe = Join-Path $targetDir 'Termlet.exe'
    if ([System.IO.File]::Exists($exe)) {
        Start-Process -FilePath $exe -WorkingDirectory $targetDir
    }
}
exit 0
"#
}

#[cfg(windows)]
struct StagingGuard {
    path: Option<PathBuf>,
}

#[cfg(windows)]
impl StagingGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

#[cfg(windows)]
impl Drop for StagingGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

#[cfg(windows)]
fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

#[cfg(windows)]
fn powershell_exe() -> PathBuf {
    system_root()
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

#[cfg(windows)]
fn is_permission_fallback(err: &io::Error) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_WRITE_PROTECT: i32 = 19;
    matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    ) || matches!(
        err.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_WRITE_PROTECT)
    )
}

#[cfg(windows)]
fn probe_dir_writable(dir: &Path) -> io::Result<()> {
    let probe = dir.join(format!(
        ".termlet-update-write-check-{}",
        std::process::id()
    ));
    std::fs::write(&probe, b"")?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// 解压 zip 到 `dst_dir`：使用 PowerShell 的 `.NET ZipFile::ExtractToDirectory`，全程走 Win32 UTF-16
/// 接口并通过环境变量传路径（不受英文等非 UTF-8 系统代码页下 `System32\tar.exe` 截断中文/日文/韩文路径的影响，
/// 也能正确解压发布脚本用 `tar.exe --format zip` 打出的便携包）。
#[cfg(windows)]
pub(super) fn extract_zip(zip_file: &Path, dst_dir: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let script = dst_dir.join(".extract-zip.ps1");
    let body = "\u{feff}$ErrorActionPreference = 'Stop'\r\nAdd-Type -AssemblyName System.IO.Compression.FileSystem\r\n[System.IO.Compression.ZipFile]::ExtractToDirectory($env:TERMLET_UPD_ZIP, $env:TERMLET_UPD_DST)\r\n";
    std::fs::write(&script, body.as_bytes())?;
    let out = Command::new(powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script)
        .env("TERMLET_UPD_ZIP", zip_file)
        .env("TERMLET_UPD_DST", dst_dir)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output();
    let _ = std::fs::remove_file(&script);
    let out = out?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "解压便携包失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

/// 写出带 UTF-8 BOM 的辅助脚本并启动脱离父进程的隐藏 PowerShell 执行替换。
#[cfg(windows)]
fn spawn_apply_helper(
    parent_pid: u32,
    target_dir: &Path,
    fresh_dir: &Path,
    stage_dir: &Path,
    backup_dir: &Path,
    run_after: bool,
) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    };

    let script_path = stage_dir.join("apply-update.ps1");
    let mut content = String::with_capacity(apply_script().len() + 3);
    content.push('\u{feff}');
    content.push_str(apply_script());
    std::fs::write(&script_path, content.as_bytes())?;

    let ps = powershell_exe();
    let build = |flags: u32| {
        let mut cmd = Command::new(&ps);
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .env("TERMLET_UPD_PID", parent_pid.to_string())
        .env("TERMLET_UPD_TARGET", target_dir)
        .env("TERMLET_UPD_FRESH", fresh_dir)
        .env("TERMLET_UPD_STAGE", stage_dir)
        .env("TERMLET_UPD_BACKUP", backup_dir)
        .env("TERMLET_UPD_RUN_AFTER", if run_after { "1" } else { "0" })
        // 工作目录设在系统临时目录，避免辅助脚本自身占用目标或暂存目录句柄
        .current_dir(std::env::temp_dir())
        .creation_flags(flags)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        cmd
    };
    let flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    match build(flags | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        Ok(_) => Ok(()),
        Err(_) => build(flags).spawn().map(|_| ()),
    }
}

/// Windows 便携版安装入口：核对目录写权限、解压校验新包，并安排退出后原地替换。
/// 缺少写权限时返回 [`InstallOutcome::HandedToOs`]，由调用方在资源管理器中定位已校验的 zip。
#[cfg(windows)]
pub(super) fn install(
    zip_file: &Path,
    target_dir: &Path,
    run_after: bool,
) -> io::Result<InstallOutcome> {
    if let Err(err) = probe_dir_writable(target_dir) {
        if is_permission_fallback(&err) {
            tracing::warn!(
                target = %target_dir.display(),
                "便携目录缺少写入权限（{err}），改为在资源管理器中定位安装包"
            );
            return Ok(InstallOutcome::HandedToOs(zip_file.to_path_buf()));
        }
        return Err(err);
    }

    let pid = std::process::id();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // 暂存与备份都建在便携目录内（保证同卷，文件与目录移动为原子操作、不跨卷复制）
    let stage_dir = target_dir.join(format!("{STAGE_PREFIX}{pid}-{stamp}"));
    let backup_dir = target_dir.join(format!("{BACKUP_PREFIX}{pid}-{stamp}"));
    if let Err(err) = std::fs::create_dir_all(&stage_dir) {
        if is_permission_fallback(&err) {
            return Ok(InstallOutcome::HandedToOs(zip_file.to_path_buf()));
        }
        return Err(err);
    }
    let mut guard = StagingGuard::new(stage_dir.clone());

    extract_zip(zip_file, &stage_dir)?;
    let fresh_dir = stage_dir.join(PORTABLE_FOLDER);
    validate_extracted_portable(&fresh_dir, std::env::consts::ARCH)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidData, msg))?;

    spawn_apply_helper(
        pid,
        target_dir,
        &fresh_dir,
        &stage_dir,
        &backup_dir,
        run_after,
    )?;
    guard.disarm();
    Ok(InstallOutcome::Restart)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个最小的合法 PE 头（仅用于架构校验测试）。
    fn fake_pe(machine: u16) -> Vec<u8> {
        let mut buf = vec![0u8; 128];
        buf[0..2].copy_from_slice(b"MZ");
        buf[60..64].copy_from_slice(&64u32.to_le_bytes());
        buf[64..68].copy_from_slice(b"PE\0\0");
        buf[68..70].copy_from_slice(&machine.to_le_bytes());
        buf
    }

    #[test]
    fn validates_pe_header_and_architecture() {
        let tmp = tempfile::tempdir().unwrap();
        let x64 = tmp.path().join("x64.exe");
        let arm64 = tmp.path().join("arm64.exe");
        let bad = tmp.path().join("bad.exe");
        std::fs::write(&x64, fake_pe(IMAGE_FILE_MACHINE_AMD64)).unwrap();
        std::fs::write(&arm64, fake_pe(IMAGE_FILE_MACHINE_ARM64)).unwrap();
        std::fs::write(&bad, b"not-a-pe-executable").unwrap();

        assert!(validate_pe_arch(&x64, "x86_64").is_ok());
        assert!(validate_pe_arch(&arm64, "aarch64").is_ok());
        assert!(validate_pe_arch(&x64, "aarch64").is_err());
        assert!(validate_pe_arch(&arm64, "x86_64").is_err());
        assert!(validate_pe_arch(&bad, "x86_64").is_err());
    }

    #[test]
    fn validates_portable_layout_and_rejects_data_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let fresh = tmp.path().join(PORTABLE_FOLDER);
        std::fs::create_dir_all(fresh.join("bin")).unwrap();
        std::fs::write(fresh.join("Termlet.exe"), fake_pe(IMAGE_FILE_MACHINE_AMD64)).unwrap();
        std::fs::write(
            fresh.join("bin").join("termlet.exe"),
            fake_pe(IMAGE_FILE_MACHINE_AMD64),
        )
        .unwrap();
        std::fs::write(fresh.join(PORTABLE_MARKER), b"portable").unwrap();

        assert!(validate_extracted_portable(&fresh, "x86_64").is_ok());
        assert!(validate_extracted_portable(&fresh, "aarch64").is_err());

        // 夹带 data 目录必须拒绝，绝不允许覆盖用户数据
        std::fs::create_dir_all(fresh.join("data")).unwrap();
        assert!(validate_extracted_portable(&fresh, "x86_64").is_err());
        std::fs::remove_dir_all(fresh.join("data")).unwrap();

        // 缺少 portable.txt 必须拒绝
        std::fs::remove_file(fresh.join(PORTABLE_MARKER)).unwrap();
        assert!(validate_extracted_portable(&fresh, "x86_64").is_err());
    }

    #[test]
    fn apply_script_keeps_safety_invariants() {
        let script = apply_script();
        assert!(script.contains("TERMLET_UPD_TARGET"));
        assert!(script.contains("-LiteralPath"));
        assert!(script.contains("portable.txt"));
        assert!(script.contains("'data'"));
    }

    /// 真实 Windows 端到端测试：含中文、空格与方括号路径下，完整走 zip 解压 → 校验 → 辅助脚本等父进程退出后
    /// 原地替换，核对新版文件就位、旧许可清理、`data/` 与用户文件和原 `portable.txt` 原封不动，且临时目录清空；
    /// 同时测文件被占用时的失败回滚。
    #[cfg(windows)]
    #[test]
    fn real_windows_portable_swap_preserves_data_and_rolls_back_on_lock() {
        use std::os::windows::process::CommandExt as _;
        use std::process::{Command, Stdio};
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        let machine = if cfg!(target_arch = "aarch64") {
            IMAGE_FILE_MACHINE_ARM64
        } else {
            IMAGE_FILE_MACHINE_AMD64
        };
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("Termlet 便携 [测试] 日本語");
        std::fs::create_dir_all(target.join("bin")).unwrap();
        std::fs::create_dir_all(target.join("licenses")).unwrap();
        std::fs::create_dir_all(target.join("data").join("updates")).unwrap();

        // 旧版程序文件 + 用户数据与自定义文件
        let mut old_app = fake_pe(machine);
        old_app.extend_from_slice(b"OLD_APP");
        let mut old_cli = fake_pe(machine);
        old_cli.extend_from_slice(b"OLD_CLI");
        std::fs::write(target.join("Termlet.exe"), &old_app).unwrap();
        std::fs::write(target.join("bin").join("termlet.exe"), &old_cli).unwrap();
        std::fs::write(target.join("conpty.dll"), b"old-conpty").unwrap();
        std::fs::write(target.join("OpenConsole.exe"), b"old-console").unwrap();
        std::fs::write(target.join("licenses").join("old.txt"), b"old-lic").unwrap();
        std::fs::write(target.join("license_en.txt"), b"old-en").unwrap();
        std::fs::write(target.join("license_obsolete.txt"), b"obsolete").unwrap();
        std::fs::write(target.join(PORTABLE_MARKER), b"user-custom-portable-note").unwrap();
        std::fs::write(target.join("data").join("data.db"), b"precious-vault").unwrap();
        std::fs::write(target.join("user-notes.txt"), b"keep-me").unwrap();

        // 构造真实的新版便携 zip（与 scripts/release.mjs 相同结构）
        let pack_root = tmp.path().join("pack");
        let pack_dir = pack_root.join(PORTABLE_FOLDER);
        std::fs::create_dir_all(pack_dir.join("bin")).unwrap();
        std::fs::create_dir_all(pack_dir.join("licenses")).unwrap();
        let mut new_app = fake_pe(machine);
        new_app.extend_from_slice(b"NEW_APP");
        let mut new_cli = fake_pe(machine);
        new_cli.extend_from_slice(b"NEW_CLI");
        std::fs::write(pack_dir.join("Termlet.exe"), &new_app).unwrap();
        std::fs::write(pack_dir.join("bin").join("termlet.exe"), &new_cli).unwrap();
        std::fs::write(pack_dir.join("conpty.dll"), b"new-conpty").unwrap();
        std::fs::write(pack_dir.join("OpenConsole.exe"), b"new-console").unwrap();
        std::fs::write(pack_dir.join("licenses").join("new.txt"), b"new-lic").unwrap();
        std::fs::write(pack_dir.join("license_en.txt"), b"new-en").unwrap();
        std::fs::write(pack_dir.join(PORTABLE_MARKER), b"fresh-portable").unwrap();

        // 先用与 release.mjs 相同的 bsdtar（ASCII 路径）打包，再复制到含非 ASCII 字符的便携目录中，
        // 同时验证 bsdtar 产物的兼容性以及英文代码页下对 Unicode 路径的完整支持
        let ascii_zip = tmp.path().join("portable-pack.zip");
        let tar = system_root().join("System32").join("tar.exe");
        let out = Command::new(&tar)
            .args(["--format", "zip", "-c", "-f"])
            .arg(&ascii_zip)
            .arg("-C")
            .arg(&pack_root)
            .arg(PORTABLE_FOLDER)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "构造测试 zip 失败：{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let zip_path = target
            .join("data")
            .join("updates")
            .join("termlet-2.0.0-win-x64-portable.zip");
        std::fs::copy(&ascii_zip, &zip_path).unwrap();

        // --- 场景 1：目标文件被独占锁定时，辅助脚本失败并完整回滚 ---
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            let stage = target.join(format!("{STAGE_PREFIX}lock-1"));
            let backup = target.join(format!("{BACKUP_PREFIX}lock-1"));
            std::fs::create_dir_all(&stage).unwrap();
            extract_zip(&zip_path, &stage).unwrap();
            let fresh = stage.join(PORTABLE_FOLDER);
            validate_extracted_portable(&fresh, std::env::consts::ARCH).unwrap();

            let script = stage.join("apply-update.ps1");
            std::fs::write(&script, format!("\u{feff}{}", apply_script()).as_bytes()).unwrap();

            // 独占锁住 conpty.dll（share_mode = 0），让移动它在搬完其他文件后失败
            let _lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(target.join("conpty.dll"))
                .unwrap();

            let out = Command::new(powershell_exe())
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&script)
                // 使用一个已经退出的短命子进程 PID
                .env("TERMLET_UPD_PID", "99999999")
                .env("TERMLET_UPD_TARGET", &target)
                .env("TERMLET_UPD_FRESH", &fresh)
                .env("TERMLET_UPD_STAGE", &stage)
                .env("TERMLET_UPD_BACKUP", &backup)
                .env("TERMLET_UPD_RUN_AFTER", "0")
                .env("TERMLET_UPD_RETRIES", "2")
                .current_dir(std::env::temp_dir())
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(!out.status.success(), "锁定文件时应失败回滚");
            drop(_lock);

            // 全部旧文件必须已完整恢复原位
            assert_eq!(std::fs::read(target.join("Termlet.exe")).unwrap(), old_app);
            assert_eq!(
                std::fs::read(target.join("bin").join("termlet.exe")).unwrap(),
                old_cli
            );
            assert_eq!(
                std::fs::read(target.join("conpty.dll")).unwrap(),
                b"old-conpty"
            );
            assert_eq!(
                std::fs::read(target.join("license_obsolete.txt")).unwrap(),
                b"obsolete"
            );
            assert_eq!(
                std::fs::read(target.join("data").join("data.db")).unwrap(),
                b"precious-vault"
            );
            assert!(!stage.exists());
            assert!(!backup.exists());
        }

        // --- 场景 2：真实等待一个短命子进程退出后原地替换 ---
        let mut dummy = Command::new(system_root().join("System32").join("cmd.exe"))
            .args(["/C", "ping -n 2 127.0.0.1 >nul"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let dummy_pid = dummy.id();

        let stage = target.join(format!("{STAGE_PREFIX}{dummy_pid}-2"));
        let backup = target.join(format!("{BACKUP_PREFIX}{dummy_pid}-2"));
        std::fs::create_dir_all(&stage).unwrap();
        extract_zip(&zip_path, &stage).unwrap();
        let fresh = stage.join(PORTABLE_FOLDER);
        validate_extracted_portable(&fresh, std::env::consts::ARCH).unwrap();
        let script = stage.join("apply-update.ps1");
        std::fs::write(&script, format!("\u{feff}{}", apply_script()).as_bytes()).unwrap();

        let out = Command::new(powershell_exe())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script)
            .env("TERMLET_UPD_PID", dummy_pid.to_string())
            .env("TERMLET_UPD_TARGET", &target)
            .env("TERMLET_UPD_FRESH", &fresh)
            .env("TERMLET_UPD_STAGE", &stage)
            .env("TERMLET_UPD_BACKUP", &backup)
            .env("TERMLET_UPD_RUN_AFTER", "0")
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let _ = dummy.wait();
        assert!(
            out.status.success(),
            "替换脚本失败：stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );

        // 新版程序与许可已就位
        assert_eq!(std::fs::read(target.join("Termlet.exe")).unwrap(), new_app);
        assert_eq!(
            std::fs::read(target.join("bin").join("termlet.exe")).unwrap(),
            new_cli
        );
        assert_eq!(
            std::fs::read(target.join("conpty.dll")).unwrap(),
            b"new-conpty"
        );
        assert_eq!(
            std::fs::read(target.join("OpenConsole.exe")).unwrap(),
            b"new-console"
        );
        assert_eq!(
            std::fs::read(target.join("licenses").join("new.txt")).unwrap(),
            b"new-lic"
        );
        assert!(!target.join("licenses").join("old.txt").exists());
        assert_eq!(
            std::fs::read(target.join("license_en.txt")).unwrap(),
            b"new-en"
        );
        assert!(!target.join("license_obsolete.txt").exists());

        // 用户数据、自有文件、以及原 portable.txt 完整保留
        assert_eq!(
            std::fs::read(target.join(PORTABLE_MARKER)).unwrap(),
            b"user-custom-portable-note"
        );
        assert_eq!(
            std::fs::read(target.join("data").join("data.db")).unwrap(),
            b"precious-vault"
        );
        assert!(
            zip_path.is_file(),
            "下载的 zip 留待下次启动 clean_downloads 清理"
        );
        assert_eq!(
            std::fs::read(target.join("user-notes.txt")).unwrap(),
            b"keep-me"
        );
        assert!(!stage.exists());
        assert!(!backup.exists());
    }

    #[cfg(windows)]
    #[test]
    fn portable_rollback_failure_keeps_backup_directory() {
        use std::os::windows::process::CommandExt as _;
        use std::process::{Command, Stdio};
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("app");
        let stage = target.join(format!("{STAGE_PREFIX}rb-1"));
        let fresh = stage.join(PORTABLE_FOLDER);
        let backup = target.join(format!("{BACKUP_PREFIX}rb-1"));
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(target.join("Termlet.exe"), b"old-exe").unwrap();
        std::fs::write(fresh.join("Termlet.exe"), b"new-exe").unwrap();
        std::fs::write(fresh.join("z-fail.dll"), b"new-dll").unwrap();

        // 在真实 PowerShell 脚本中仅注入两次故障（换入 z-fail.dll 失败 + 恢复 Termlet.exe 失败），
        // 验证脚本在回滚未全部成功时保留备份目录（不删除最后一份旧程序）
        let injected = apply_script().replacen(
            "function Move-EntryWithRetry([string]$src, [string]$dst, [int]$retries) {",
            "function Move-EntryWithRetry([string]$src, [string]$dst, [int]$retries) {\r\n    if ($src.EndsWith('z-fail.dll')) { throw 'swap boom' }\r\n    if ($src.StartsWith($backupDir) -and $dst.EndsWith('Termlet.exe')) { throw 'restore boom' }\r\n    Move-EntryWithRetryReal $src $dst $retries\r\n}\r\nfunction Move-EntryWithRetryReal([string]$src, [string]$dst, [int]$retries) {",
            1,
        );
        assert_ne!(injected, apply_script(), "故障注入替换必须命中");
        let script = stage.join("apply-update.ps1");
        std::fs::write(&script, format!("\u{feff}{injected}").as_bytes()).unwrap();

        let out = Command::new(powershell_exe())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script)
            .env("TERMLET_UPD_PID", "999999")
            .env("TERMLET_UPD_TARGET", &target)
            .env("TERMLET_UPD_FRESH", &fresh)
            .env("TERMLET_UPD_STAGE", &stage)
            .env("TERMLET_UPD_BACKUP", &backup)
            .env("TERMLET_UPD_RUN_AFTER", "0")
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!out.status.success(), "双重故障应返回非零退出码");
        assert_eq!(
            std::fs::read(backup.join("Termlet.exe")).unwrap(),
            b"old-exe",
            "恢复失败时必须保留备份目录中的旧程序"
        );
    }
}
