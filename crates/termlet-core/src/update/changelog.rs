//! 更新日志拉取与解析：用于更新弹窗展示「当前版本 < v <= 目标版本」之间的改动。
//!
//! 双源容错（与更新清单的下载站 + GitHub 策略一致）：
//! 1. 主源：官网 `https://termlet.dev/changelog.json`（Cloudflare 静态边节点，单文件含中英文全版本）；
//! 2. 备源：GitHub `https://raw.githubusercontent.com/termlet/termlet/v<目标版本>/CHANGELOG.md`
//!    （英文用 `CHANGELOG.en.md`；无 GitHub API 60 次/小时未认证限流，且可兜底官网刚发版重建尚未完成或主源不通的情况）。

use std::cmp::Ordering;
use std::time::Duration;

use serde::Deserialize;
use url::Url;

use super::http::{self, Fetched};
use super::version::compare_versions;

/// 官网更新日志 JSON（`format: 1`，含 `zh-CN` 与 `en`）。
pub const CHANGELOG_JSON_URL: &str = "https://termlet.dev/changelog.json";
/// GitHub 备源前缀（后接 `/v<目标版本>/CHANGELOG.md` 或 `CHANGELOG.en.md`）。
pub const GITHUB_RAW_BASE: &str = "https://raw.githubusercontent.com/termlet/termlet";

const CHANGELOG_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CHANGELOG_BYTES: usize = 2 * 1024 * 1024;
/// 跨很多版本升级时最多合并展示这么多版，避免弹窗内容过长。
const MAX_RELEASES: usize = 10;

/// 更新日志的语言（官网与仓库均提供中文与英文两份）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangelogLang {
    Zh,
    En,
}

impl ChangelogLang {
    fn github_file(self) -> &'static str {
        match self {
            ChangelogLang::Zh => "CHANGELOG.md",
            ChangelogLang::En => "CHANGELOG.en.md",
        }
    }
}

/// 单个版本的更新日志。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseNote {
    pub version: String,
    pub date: Option<String>,
    pub title: String,
    pub body: String,
}

#[derive(Deserialize)]
struct ChangelogJson {
    #[serde(default)]
    releases: Vec<JsonRelease>,
}

#[derive(Deserialize)]
struct JsonRelease {
    version: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(rename = "zh-CN")]
    zh_cn: Option<JsonLocale>,
    en: Option<JsonLocale>,
}

#[derive(Deserialize)]
struct JsonLocale {
    title: String,
    body: String,
}

/// 解析官网 `changelog.json`。
pub fn parse_json(text: &str, lang: ChangelogLang) -> Result<Vec<ReleaseNote>, String> {
    let parsed: ChangelogJson = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(parsed.releases.len());
    for release in parsed.releases {
        let entry = match lang {
            ChangelogLang::Zh => release.zh_cn.or(release.en),
            ChangelogLang::En => release.en.or(release.zh_cn),
        };
        let Some(entry) = entry else {
            continue;
        };
        let body = entry.body.trim().to_string();
        if body.is_empty() {
            continue;
        }
        out.push(ReleaseNote {
            version: release.version.trim().to_string(),
            date: release
                .date
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty()),
            title: entry.title.trim().to_string(),
            body,
        });
    }
    Ok(out)
}

/// 解析仓库中的 `CHANGELOG.md` / `CHANGELOG.en.md`（跳过“未发布 / Unreleased”一节）。
pub fn parse_markdown(text: &str) -> Vec<ReleaseNote> {
    let mut out = Vec::new();
    let mut current: Option<(String, Option<String>, String, Vec<&str>)> = None;

    let flush = |slot: Option<(String, Option<String>, String, Vec<&str>)>,
                 out: &mut Vec<ReleaseNote>| {
        if let Some((version, date, title, lines)) = slot {
            let body = lines.join("\n").trim().to_string();
            if !body.is_empty() {
                out.push(ReleaseNote {
                    version,
                    date,
                    title,
                    body,
                });
            }
        }
    };

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(heading) = line.strip_prefix("## ") {
            flush(current.take(), &mut out);
            let title = heading.trim();
            if let Some((version, date)) = parse_version_heading(title) {
                current = Some((version, date, title.to_string(), Vec::new()));
            }
        } else if let Some((_, _, _, ref mut lines)) = current {
            lines.push(line);
        }
    }
    flush(current, &mut out);
    out
}

/// 从 `0.3.13（2027-01-01）`、`0.3.13 (2027-01-01)` 或 `0.3.13` 提取版本号与日期；“未发布 / Unreleased”返回 `None`。
fn parse_version_heading(title: &str) -> Option<(String, Option<String>)> {
    let title = title.trim();
    let (ver_part, date_part) = if let Some((v, rest)) = title.split_once('（') {
        (v.trim(), rest.strip_suffix('）').map(str::trim))
    } else if let Some((v, rest)) = title.split_once('(') {
        (v.trim(), rest.strip_suffix(')').map(str::trim))
    } else {
        (title, None)
    };
    let ver = ver_part.strip_prefix('v').unwrap_or(ver_part);
    // 必须以数字开头且包含点（过滤掉“未发布”“Unreleased”等非版本标题）
    if !ver.chars().next().is_some_and(|c| c.is_ascii_digit()) || !ver.contains('.') {
        return None;
    }
    let date = date_part.filter(|d| !d.is_empty()).map(str::to_string);
    Some((ver.to_string(), date))
}

/// 筛出 `current < version <= target` 的版本，按版本从新到旧排序并限制最多 [`MAX_RELEASES`] 条。
pub fn filter_range(notes: Vec<ReleaseNote>, current: &str, target: &str) -> Vec<ReleaseNote> {
    let mut filtered: Vec<ReleaseNote> = notes
        .into_iter()
        .filter(|note| {
            compare_versions(&note.version, current) == Ordering::Greater
                && compare_versions(&note.version, target) != Ordering::Greater
        })
        .collect();
    filtered.sort_by(|a, b| compare_versions(&b.version, &a.version));
    filtered.truncate(MAX_RELEASES);
    filtered
}

/// 合并为供弹窗 Markdown 视图渲染的正文：单版本直接用正文，多版本按版本标题分隔。
pub fn format_markdown(notes: &[ReleaseNote]) -> String {
    match notes {
        [] => String::new(),
        [only] => only.body.clone(),
        many => many
            .iter()
            .map(|note| format!("## {}\n\n{}", note.title, note.body))
            .collect::<Vec<_>>()
            .join("\n\n---\n\n"),
    }
}

/// 拉取 `current` 到 `target` 之间的更新日志（官网为主、GitHub 对应标签的 `CHANGELOG*.md` 兜底）。
pub async fn fetch(current: &str, target: &str, lang: ChangelogLang) -> Option<Vec<ReleaseNote>> {
    let primary = Url::parse(CHANGELOG_JSON_URL).ok()?;
    let tag = target.trim().trim_start_matches('v');
    let fallback = Url::parse(&format!("{GITHUB_RAW_BASE}/v{tag}/{}", lang.github_file())).ok()?;
    fetch_from(&primary, &fallback, current, target, lang).await
}

/// 按主源 JSON → 备源 Markdown 的顺序拉取；若主源尚未包含目标版本（刚发版重建中），自动尝试备源。
pub(crate) async fn fetch_from(
    primary: &Url,
    fallback: &Url,
    current: &str,
    target: &str,
    lang: ChangelogLang,
) -> Option<Vec<ReleaseNote>> {
    let mut partial = None;
    match http::get_text(primary, CHANGELOG_TIMEOUT, MAX_CHANGELOG_BYTES).await {
        Ok(Fetched::Body(text)) => match parse_json(&text, lang) {
            Ok(all) => {
                let notes = filter_range(all, current, target);
                let has_target = notes
                    .iter()
                    .any(|n| compare_versions(&n.version, target) == Ordering::Equal);
                if has_target {
                    return Some(notes);
                }
                if !notes.is_empty() {
                    partial = Some(notes);
                }
                tracing::debug!(
                    target,
                    "官网 changelog.json 尚未包含目标版本，尝试从 GitHub 备源获取"
                );
            }
            Err(e) => tracing::debug!("解析 changelog.json 失败：{e}"),
        },
        Ok(Fetched::Status(status)) => {
            tracing::debug!(status, "读取 changelog.json 返回非 200，改试 GitHub 备源");
        }
        Err(e) => tracing::debug!("连接 changelog.json 失败（{e}），改试 GitHub 备源"),
    }

    match http::get_text(fallback, CHANGELOG_TIMEOUT, MAX_CHANGELOG_BYTES).await {
        Ok(Fetched::Body(text)) => {
            let notes = filter_range(parse_markdown(&text), current, target);
            if !notes.is_empty() {
                return Some(notes);
            }
        }
        Ok(Fetched::Status(status)) => {
            tracing::debug!(status, "读取 GitHub CHANGELOG 返回非 200");
        }
        Err(e) => tracing::debug!("连接 GitHub CHANGELOG 失败：{e}"),
    }

    partial
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::test_support::TestServer;

    const SAMPLE_JSON: &str = r####"{
        "format": 1,
        "releases": [
            {
                "version": "0.3.14",
                "date": "2027-01-05",
                "zh-CN": { "title": "0.3.14（2027-01-05）", "body": "### 新增\n\n- macOS 原地更新" },
                "en": { "title": "0.3.14 (2027-01-05)", "body": "### Added\n\n- macOS in-place update" }
            },
            {
                "version": "0.3.13",
                "date": "2027-01-01",
                "zh-CN": { "title": "0.3.13（2027-01-01）", "body": "### 改进\n\n- PowerShell 支持" },
                "en": { "title": "0.3.13 (2027-01-01)", "body": "### Improved\n\n- PowerShell support" }
            },
            {
                "version": "0.3.12",
                "date": "2026-12-31",
                "zh-CN": { "title": "0.3.12（2026-12-31）", "body": "### 修复\n\n- 目录打开" },
                "en": { "title": "0.3.12 (2026-12-31)", "body": "### Fixed\n\n- Open folder" }
            }
        ]
    }"####;

    const SAMPLE_MD: &str = r#"# 更新日志

说明文字

## 未发布

### 新增
- 草稿

## 0.3.14（2027-01-05）

### 新增

- macOS 原地更新

## 0.3.13（2027-01-01）

### 改进

- PowerShell 支持

## 0.3.12（2026-12-31）

### 修复

- 目录打开
"#;

    #[test]
    fn parses_json_and_markdown_and_filters_version_range() {
        let zh = filter_range(
            parse_json(SAMPLE_JSON, ChangelogLang::Zh).unwrap(),
            "0.3.12",
            "0.3.14",
        );
        assert_eq!(zh.len(), 2);
        assert_eq!(zh[0].version, "0.3.14");
        assert_eq!(zh[1].version, "0.3.13");
        assert!(format_markdown(&zh).contains("## 0.3.14（2027-01-05）"));
        assert!(format_markdown(&zh).contains("## 0.3.13（2027-01-01）"));

        let single = filter_range(
            parse_json(SAMPLE_JSON, ChangelogLang::En).unwrap(),
            "0.3.13",
            "0.3.14",
        );
        assert_eq!(single.len(), 1);
        assert_eq!(
            format_markdown(&single),
            "### Added\n\n- macOS in-place update"
        );

        let md = filter_range(parse_markdown(SAMPLE_MD), "0.3.12", "0.3.14");
        assert_eq!(md.len(), 2);
        assert_eq!(md[0].version, "0.3.14");
        assert_eq!(md[0].date.as_deref(), Some("2027-01-05"));
        assert!(md[0].body.contains("macOS 原地更新"));
        assert!(!md.iter().any(|n| n.body.contains("草稿")));
    }

    #[tokio::test]
    async fn primary_json_falls_back_to_github_markdown_when_stale_or_offline() {
        let server = TestServer::start().await;
        server.put("/changelog.json", SAMPLE_JSON);
        server.put("/v0.3.15/CHANGELOG.md", "## 0.3.15（2027-01-08）\n\n### 新增\n\n- 最新改动\n\n## 0.3.14（2027-01-05）\n\n### 改进\n\n- 旧改动\n");

        let primary = Url::parse(&server.url("/changelog.json")).unwrap();
        let fallback_14 = Url::parse(&server.url("/v0.3.14/CHANGELOG.md")).unwrap();
        // 主源已含目标版本 0.3.14：直接返回，不碰备源
        let notes = fetch_from(
            &primary,
            &fallback_14,
            "0.3.13",
            "0.3.14",
            ChangelogLang::Zh,
        )
        .await
        .unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].version, "0.3.14");
        assert!(!server.requests().iter().any(|r| r.contains("CHANGELOG.md")));

        // 主源尚未重建出 0.3.15：自动退回 GitHub 备源拿到完整 0.3.14 + 0.3.15
        let fallback_15 = Url::parse(&server.url("/v0.3.15/CHANGELOG.md")).unwrap();
        let notes = fetch_from(
            &primary,
            &fallback_15,
            "0.3.13",
            "0.3.15",
            ChangelogLang::Zh,
        )
        .await
        .unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].version, "0.3.15");
        assert_eq!(notes[1].version, "0.3.14");

        // 主源 404 时同样退回 GitHub 备源
        let missing = Url::parse(&server.url("/missing.json")).unwrap();
        let notes = fetch_from(
            &missing,
            &fallback_15,
            "0.3.14",
            "0.3.15",
            ChangelogLang::Zh,
        )
        .await
        .unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].version, "0.3.15");
    }
}
