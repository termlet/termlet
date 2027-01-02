//! 自动更新（技术方案第 12 节）。
//!
//! 1. **更新源**：环境变量 `TERMLET_UPDATE_URL`（测试与内部渠道；`off` 关闭检查）> 远程配置给出的地址
//!    （只接受内置源同一来源下的，排在内置地址之前；远程配置还可以暂停更新并给出提示）> 内置地址。依次尝试，
//!    有一个成功即停止；全部失败时报告最后一个的原因（每个地址的原因都写进日志）。
//! 2. **下载前校验**：取本机的版本描述文件（Windows x64 是 `latest.yml`，其他平台与架构见
//!    [`manifest::metadata_file_for`]）与它的签名（`.minisig`），用内置公钥校验（[`signature`]），可信注释要与
//!    文件名、版本一致，解析出的版本号也要与签名中的一致；只接受比当前高的版本（防降级）。只提示的平台同样校验，
//!    免得提示一个不存在的新版本。测试的更新源在本机回环地址上时，另外信任 `TERMLET_UPDATE_TEST_PUBKEY` 给出的公钥。
//! 3. **下载**：检查更新本身只校验清单并提示新版本，不自动后台下包；用户在更新弹窗中点击“下载并更新”后
//!    （[`Updater::start_download`]），支持应用内更新的安装形态（Windows 安装版与便携版 x64 / arm64、
//!    macOS `.app` 应用包 arm64 / x64、Linux AppImage 与 `.tar.gz` x64 / arm64）才会下载本机对应的安装包到
//!    `{数据目录}/updates/`，边下边算 SHA-512，大小与哈希都与校验过签名的清单一致才算下载完成；已下载过的同一文件
//!    哈希相同时直接沿用。Linux deb / rpm、开发构建、未知布局及设了 `TERMLET_UPDATE_NOTIFY_ONLY` 时只提示新版本，
//!    界面打开下载页（[`DOWNLOAD_PAGE`]）。
//! 4. **安装**：安装前再核对一次文件的 SHA-512（下载后被替换也装不上）。Windows 安装版以静默方式启动安装程序
//!    （参数 `/S --updated`，装完要启动时加 `--force-run`，`/D=` 指定现在的安装目录）；Windows 便携版解压并核对
//!    PE 架构后，在退出后原地替换程序文件并保留 `data/` 与 `portable.txt`；macOS `.app` 用 `ditto` 解压并核对
//!    `CFBundleIdentifier` 后原地替换；Linux AppImage 核对 ELF 架构后原子替换原文件并清掉挂载环境变量重启；
//!    Linux `.tar.gz` 解压核对 ELF 架构后原地交换受管文件并按需刷新 `install.sh`。缺少目标目录写权限（或 macOS
//!    处于 AppTranslocation）时均优雅退回 [`InstallOutcome::HandedToOs`]，由调用方在系统文件管理器中定位已校验的
//!    安装包。“重启并安装”用 [`Updater::install_now`]，返回 [`InstallOutcome::Restart`] 时调用方退出应用；用户已主动
//!    下载完成但未点重启时，在退出应用时安装（[`Updater::install_on_quit`]），装完不启动。
//!
//! 状态经 [`Updater::subscribe`] 推送给界面；完整的错误只写日志（一行摘要），界面按 [`UpdateErrorKind`] 选文案。

pub mod changelog;
mod error;
pub(crate) mod http;
pub mod keys;
mod linux;
mod macos;
pub mod manifest;
mod portable;
pub mod signature;
#[cfg(test)]
pub(crate) mod test_support;
pub mod version;

use std::cmp::Ordering;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use data_encoding::BASE64;
use sha2::{Digest as _, Sha512};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::watch;
use url::Url;

pub use changelog::{ChangelogLang, ReleaseNote};
pub use error::{UpdateError, UpdateErrorKind, error_summary};
pub use manifest::PackageKind;
pub use signature::SignatureError;

/// 启动安装后的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    /// 已启动安装程序或完成原地替换并安排重新启动：调用方随后退出应用。
    Restart,
    /// 缺少目标目录写权限（或 macOS 处于 AppTranslocation），已保留并交回校验过的安装包路径，
    /// 由调用方在系统文件管理器中定位并提示用户，不强退应用。
    HandedToOs(PathBuf),
}

/// 可以直接在应用内下载并更新的安装目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallTarget {
    /// Windows 安装版（安装目录，包含 `Uninstall Termlet.exe`）
    WindowsInstaller(PathBuf),
    /// Windows 便携版（程序所在目录，包含 `portable.txt`）
    WindowsPortable(PathBuf),
    /// macOS `.app` 应用包根目录（如 `/Applications/Termlet.app`）
    MacApp(PathBuf),
    /// Linux AppImage 文件路径（环境变量 `APPIMAGE`）
    LinuxAppImage(PathBuf),
    /// Linux `.tar.gz` 解压目录（包含 `install.sh`，非系统包管理器安装）
    LinuxTarGz(PathBuf),
}

impl InstallTarget {
    /// 这个安装目标对应的清单安装包形态。
    pub fn package_kind(&self) -> PackageKind {
        match self {
            Self::WindowsInstaller(_) => PackageKind::WindowsInstaller,
            Self::WindowsPortable(_) => PackageKind::WindowsPortable,
            Self::MacApp(_) => PackageKind::MacApp,
            Self::LinuxAppImage(_) => PackageKind::LinuxAppImage,
            Self::LinuxTarGz(_) => PackageKind::LinuxTarGz,
        }
    }

    /// 要更新的目标目录或文件路径。
    pub fn path(&self) -> &Path {
        match self {
            Self::WindowsInstaller(p)
            | Self::WindowsPortable(p)
            | Self::MacApp(p)
            | Self::LinuxAppImage(p)
            | Self::LinuxTarGz(p) => p,
        }
    }
}

/// 便携版与 Linux tar.gz 原地更新使用的暂存/备份目录前缀（异常中断遗留时由启动清理回收）。
pub(super) const STAGE_PREFIX: &str = ".termlet-update-stage-";
pub(super) const BACKUP_PREFIX: &str = ".termlet-update-backup-";
/// 仅回收早于该时长的遗留更新临时目录，避免与刚刚重启完仍在善后的更新辅助进程竞争。
const STALE_UPDATE_DIR_AGE: Duration = Duration::from_secs(5 * 60);
/// Linux deb / rpm 装的命令行工具符号链接位置（与 `termlet-desktop::install_kind::SYSTEM_CLI` 一致）。
const LINUX_SYSTEM_CLI: &str = "/usr/bin/termlet";

use crate::paths::DataDir;
use crate::remote_config::{RemoteConfigSource, trusted_feeds};
use http::Fetched;
use manifest::Manifest;

/// 内置更新源（按顺序尝试）：自己的下载站（`scripts/release.mjs publish` 上传），GitHub Releases
/// 备用（下载站不通时，或海外）。新加的地址同时加进 [`TRUSTED_FEED_PREFIXES`]。
pub const BUILTIN_FEEDS: &[&str] = &[
    "https://dl.termlet.dev",
    "https://github.com/termlet/termlet/releases/latest/download",
];
/// 远程配置给出的更新源只接受这些前缀下的地址：更新文件有签名，这里再限制来源，远程配置出问题也不能把更新指向别处。
pub const TRUSTED_FEED_PREFIXES: &[&str] = &[
    "https://dl.termlet.dev/",
    "https://github.com/termlet/termlet/releases/",
];
/// 手动下载页（官网的下载页；英文界面用 [`DOWNLOAD_PAGE_EN`]）：只提示新版本的平台、签名校验没有通过时打开它。
pub const DOWNLOAD_PAGE: &str = "https://termlet.dev/download/";
/// 英文的下载页。
pub const DOWNLOAD_PAGE_EN: &str = "https://termlet.dev/en/download/";
/// 这些主机上的更新源取版本描述文件时不加防缓存的参数：下载站的防火墙只放行不带参数的请求（带参数的会绕过 CDN
/// 缓存直接回源），版本描述文件在 CDN 上只缓存 60 秒，发布时也会清掉。
const NO_CACHE_BUSTING_HOSTS: &[&str] = &["dl.termlet.dev"];
/// 两次自动检查的最小间隔（同一次运行中；手动检查不受限制）。
pub const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// 下载进度最多隔这么久更新一次（百分比变了时也更新）：不必每收到一块就推给界面。
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

/// 下载的百分比：核对完才到 100，所以最多 99；总大小未知时为 0。
fn download_percent(received: u64, total: Option<u64>) -> u8 {
    total
        .and_then(|total| received.saturating_mul(100).checked_div(total))
        .map_or(0, |percent| percent.min(99) as u8)
}

/// 什么时候把下载进度推给界面：百分比变了，或距上次超过 [`PROGRESS_INTERVAL`]（总大小未知、下载很慢时
/// 也看得到字节数在涨）。
struct ProgressThrottle {
    last: Instant,
    percent: u8,
}

impl ProgressThrottle {
    fn new(now: Instant) -> Self {
        Self {
            last: now,
            percent: 0,
        }
    }

    /// 现在该不该更新；该更新时记下这次。
    fn due(&mut self, now: Instant, percent: u8) -> bool {
        if percent == self.percent && now.duration_since(self.last) < PROGRESS_INTERVAL {
            return false;
        }
        self.last = now;
        self.percent = percent;
        true
    }
}

/// 改更新源；值为 `off` 时关闭更新检查。
pub const UPDATE_URL_ENV: &str = "TERMLET_UPDATE_URL";
/// 设置后所有支持应用内更新的平台也只提示新版本。
pub const NOTIFY_ONLY_ENV: &str = "TERMLET_UPDATE_NOTIFY_ONLY";
/// 测试用的公钥：只在更新源是本机回环地址时额外信任。
pub const TEST_PUBKEY_ENV: &str = "TERMLET_UPDATE_TEST_PUBKEY";
/// 安装向导放在安装目录中的卸载程序；程序旁边有它才是安装版（可以自动安装）。
pub const UNINSTALLER_EXE: &str = "Uninstall Termlet.exe";

/// 版本描述文件与签名的时限。
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const PART_SUFFIX: &str = ".part";

/// 谁发起的检查。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckTrigger {
    /// 启动后（设置“自动检查更新”开启时）或定时：距上次检查不足 [`AUTO_CHECK_INTERVAL`] 时跳过
    Auto,
    /// 设置中点“检查更新”
    Manual,
}

/// 更新的状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    /// 已是最新版本
    Latest,
    /// 有新版本，但这个平台只提示（界面给出“前往下载”）
    Available {
        version: String,
    },
    /// 下载中：百分比（核对完才到 100）、已下载与总字节数（总大小未知时为 `None`）。约每
    /// [`PROGRESS_INTERVAL`] 或每 1% 更新一次
    Downloading {
        version: String,
        percent: u8,
        downloaded: u64,
        total: Option<u64>,
    },
    /// 已下载并校验：界面提示“重启并安装”，不点时退出时安装
    Downloaded {
        version: String,
    },
    Failed {
        kind: UpdateErrorKind,
        /// 简短的说明（悬停提示用，完整内容在日志中）
        error: String,
    },
    /// 关闭了更新检查或远程配置暂停了更新：显示 [`UpdateState::message`]，没有时显示“更新暂不可用”
    Disabled,
}

/// 推送给界面的状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateState {
    pub status: UpdateStatus,
    /// 当前版本
    pub current: String,
    /// 远程配置中的提示
    pub message: Option<String>,
    /// false 表示这个平台只提示、需要手动下载
    pub auto_install: bool,
    /// 本次发现的新版本的发布日期（清单中的 `releaseDate`，可能没有）
    pub release_date: Option<String>,
    /// 本次发现的新版本安装包大小（字节，仅可应用内直接更新时有）
    pub release_size: Option<u64>,
}

/// 更新源从哪里来。
#[derive(Clone, Debug)]
pub enum FeedSource {
    /// 关闭更新检查（`TERMLET_UPDATE_URL=off`）
    Off,
    /// 固定的更新源（`TERMLET_UPDATE_URL=<地址>`）
    Fixed(String),
    /// 远程配置给出的（只接受 `trusted_prefixes` 下的）排在内置地址之前；远程配置不可用时只用内置地址
    Remote {
        config: Box<RemoteConfigSource>,
        builtin: Vec<String>,
        trusted_prefixes: Vec<String>,
    },
}

/// 更新的参数。正式运行用 [`UpdaterOptions::from_env`]，测试可以逐项指定。
#[derive(Clone, Debug)]
pub struct UpdaterOptions {
    pub current_version: String,
    /// 下载安装包的目录
    pub download_dir: PathBuf,
    /// 可以直接应用内更新的安装目标；`None` 表示只提示新版本
    pub install_target: Option<InstallTarget>,
    pub feeds: FeedSource,
    /// 受信任的公钥（minisign 格式）
    pub keys: Vec<String>,
    /// 测试用的公钥，只在本机回环地址的更新源上生效
    pub test_public_key: Option<String>,
    /// 安装包文件名中的平台（`win-x64`、`win-arm64`、`mac-arm64`、`linux-x64` 等）
    pub platform: String,
    /// 版本描述文件名（`latest.yml`、`latest-arm64.yml`、`latest-mac.yml`、`latest-linux.yml` 等）
    pub metadata_file: String,
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

impl UpdaterOptions {
    /// 按环境变量与程序所在位置确定：更新源、能否自动安装。
    pub fn from_env(data_dir: &DataDir) -> Self {
        let feeds = match env_value(UPDATE_URL_ENV) {
            Some(v) if v.trim() == "off" => FeedSource::Off,
            Some(v) => FeedSource::Fixed(v.trim().to_string()),
            None => FeedSource::Remote {
                config: Box::new(RemoteConfigSource::new(data_dir)),
                builtin: BUILTIN_FEEDS.iter().map(|s| s.to_string()).collect(),
                trusted_prefixes: TRUSTED_FEED_PREFIXES
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            },
        };
        let install_target = detect_install_target(data_dir.is_portable());
        Self {
            current_version: crate::VERSION.to_string(),
            download_dir: data_dir.updates_dir(),
            install_target,
            feeds,
            keys: keys::UPDATE_PUBLIC_KEYS
                .iter()
                .map(|k| k.to_string())
                .collect(),
            test_public_key: env_value(TEST_PUBKEY_ENV),
            platform: manifest::platform_tag(),
            metadata_file: manifest::metadata_file(),
        }
    }
}

/// 探测安装目标所依赖的环境输入（抽为结构体方便全平台单测，不依赖当前运行 OS）。
#[derive(Clone, Debug)]
struct TargetEnv<'a> {
    os: &'a str,
    arch: &'a str,
    notify_only: bool,
    data_dir_portable: bool,
    exe: Option<PathBuf>,
    /// Linux：环境变量 `APPIMAGE`
    appimage: Option<PathBuf>,
    /// Linux：`/usr/bin/termlet` 解析后的真实路径（deb / rpm 安装标志）
    system_cli_target: Option<PathBuf>,
}

/// 根据运行环境与目录布局判断能否在应用内直接更新（纯规则，仅对给定路径做存在性检查）。
///
/// - 设了 [`NOTIFY_ONLY_ENV`] 或系统/架构不在支持列表内 → `None`；
/// - Windows：仅有卸载程序且非便携数据时为安装版；仅有 `portable.txt` 且程序名为 `Termlet.exe` 时为便携版；
///   开发构建（`termlet-desktop.exe`）及异常混合目录返回 `None`；
/// - macOS：运行在 `.app` 包内时为应用包根目录；
/// - Linux：优先按 `APPIMAGE` 文件判定 AppImage；若 `/usr/bin/termlet` 指向本程序旁的 `bin/termlet` 则为
///   deb / rpm（返回 `None`）；否则程序名为 `Termlet` 且同目录有 `install.sh` 时为 `.tar.gz`。
fn detect_target_with(env: &TargetEnv<'_>) -> Option<InstallTarget> {
    if env.notify_only || !auto_install_supported(env.os, env.arch) {
        return None;
    }
    match env.os {
        "windows" => {
            let exe = env.exe.as_deref()?;
            let dir = exe.parent()?;
            let has_uninstaller = dir.join(UNINSTALLER_EXE).is_file();
            let has_portable = dir.join(termlet_proto::endpoint::PORTABLE_MARKER).is_file();
            if !env.data_dir_portable && has_uninstaller && !has_portable {
                return Some(InstallTarget::WindowsInstaller(dir.to_path_buf()));
            }
            let is_release_exe = exe
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("Termlet.exe"));
            if has_portable && !has_uninstaller && is_release_exe {
                return Some(InstallTarget::WindowsPortable(dir.to_path_buf()));
            }
            None
        }
        "macos" => env
            .exe
            .as_deref()
            .and_then(macos::bundle_root_of)
            .map(InstallTarget::MacApp),
        "linux" => {
            if let Some(image) = env
                .appimage
                .as_deref()
                .filter(|p| !p.as_os_str().is_empty() && p.is_file())
            {
                return Some(InstallTarget::LinuxAppImage(image.to_path_buf()));
            }
            let exe = env.exe.as_deref()?;
            let dir = exe.parent()?;
            let cli = crate::userpath::cli_path(exe);
            let cli_canon = std::fs::canonicalize(&cli).ok();
            if env
                .system_cli_target
                .as_deref()
                .is_some_and(|target| target == cli || cli_canon.as_deref() == Some(target))
            {
                return None;
            }
            let is_release_exe = exe
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "Termlet");
            if is_release_exe && dir.join("install.sh").is_file() {
                return Some(InstallTarget::LinuxTarGz(dir.to_path_buf()));
            }
            None
        }
        _ => None,
    }
}

/// 这个系统与架构（`std::env::consts` 的写法）是否有受支持的应用内更新形态：
/// Windows（x64 / arm64，安装版与便携版）、macOS（arm64 / x64，`.app`）、
/// Linux（x64 / arm64，AppImage 与 `.tar.gz`；deb / rpm 由系统包管理器更新，探测阶段返回 `None`）。
pub fn auto_install_supported(os: &str, arch: &str) -> bool {
    matches!(
        (os, arch),
        ("windows" | "macos" | "linux", "x86_64" | "aarch64")
    )
}

/// 探测本机当前运行实例能否直接应用内更新，以及更新目标路径。
pub fn detect_install_target(data_dir_portable: bool) -> Option<InstallTarget> {
    let linux = cfg!(target_os = "linux");
    let env = TargetEnv {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        notify_only: env_value(NOTIFY_ONLY_ENV).is_some(),
        data_dir_portable,
        exe: std::env::current_exe().ok(),
        appimage: linux
            .then(|| std::env::var_os("APPIMAGE"))
            .flatten()
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        system_cli_target: linux
            .then(|| std::fs::canonicalize(LINUX_SYSTEM_CLI).ok())
            .flatten(),
    };
    detect_target_with(&env)
}

/// 受信任的公钥：内置的；更新源是本机回环地址时另加测试公钥。
pub fn trusted_keys(feed: &str, builtin: &[String], test_key: Option<&str>) -> Vec<String> {
    let mut keys = builtin.to_vec();
    if let Some(test) = test_key
        && Url::parse(feed).is_ok_and(|u| http::is_loopback(&u))
    {
        keys.push(test.to_string());
    }
    keys
}

/// 启动安装程序的参数（与 electron-updater 启动 NSIS 安装程序的参数相同；`/D=` 另加在最后）。都带 /S：退出时安装照旧静默；
/// 带 `--force-run`（“重启并安装”）时，安装程序在 `.onInit` 中改回显示，只出一个进度窗口（见 `packaging/windows/installer.nsi`）。
pub fn installer_args(run_after: bool) -> Vec<&'static str> {
    let mut args = vec!["/S", "--updated"];
    if run_after {
        args.push("--force-run");
    }
    args
}

/// 已校验过签名的、本机要下载与安装的版本。
#[derive(Clone, Debug)]
struct Release {
    version: String,
    url: Url,
    file: PathBuf,
    sha512: String,
    size: Option<u64>,
}

/// 自动更新。克隆后共用同一份状态。
#[derive(Clone)]
pub struct Updater {
    inner: Arc<Inner>,
}

struct Inner {
    options: UpdaterOptions,
    state: watch::Sender<UpdateState>,
    last_check: Mutex<Option<Instant>>,
    /// 最近一次校验过签名的版本；安装前用它核对下载的文件
    release: Mutex<Option<Release>>,
    /// 已经启动过安装程序（“重启并安装”之后退出时不再启动一次）
    launched: AtomicBool,
}

impl Updater {
    pub fn new(options: UpdaterOptions) -> Self {
        let state = UpdateState {
            status: UpdateStatus::Idle,
            current: options.current_version.clone(),
            message: None,
            auto_install: options.install_target.is_some(),
            release_date: None,
            release_size: None,
        };
        Self {
            inner: Arc::new(Inner {
                options,
                state: watch::channel(state).0,
                last_check: Mutex::new(None),
                release: Mutex::new(None),
                launched: AtomicBool::new(false),
            }),
        }
    }

    /// 按环境变量与数据目录创建（正式运行用）。
    pub fn from_env(data_dir: &DataDir) -> Self {
        Self::new(UpdaterOptions::from_env(data_dir))
    }

    pub fn state(&self) -> UpdateState {
        self.inner.state.borrow().clone()
    }

    /// 订阅状态变化（界面据此刷新设置中的更新一节与“新版本已下载”的提示）。
    pub fn subscribe(&self) -> watch::Receiver<UpdateState> {
        self.inner.state.subscribe()
    }

    fn set_status(&self, status: UpdateStatus) {
        self.inner.state.send_modify(|s| s.status = status);
    }

    /// 检查更新，返回检查完的状态（即使支持直接安装也只停在 [`UpdateStatus::Available`]，由用户在弹窗中显式触发
    /// [`Self::start_download`]）。正在检查、下载中或已下载时直接返回当前状态。要在 tokio 运行时中执行。
    pub async fn check(&self, trigger: CheckTrigger) -> UpdateState {
        {
            let mut last = self.inner.last_check.lock().unwrap();
            if trigger == CheckTrigger::Auto
                && last.is_some_and(|t| t.elapsed() < AUTO_CHECK_INTERVAL)
            {
                return self.state();
            }
            let downloaded_file_present = self
                .inner
                .release
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|r| r.file.is_file());
            let started = self.inner.state.send_if_modified(|s| {
                if matches!(
                    s.status,
                    UpdateStatus::Checking | UpdateStatus::Downloading { .. }
                ) || (matches!(s.status, UpdateStatus::Downloaded { .. })
                    && downloaded_file_present)
                {
                    return false;
                }
                s.status = UpdateStatus::Checking;
                true
            });
            if !started {
                return self.state();
            }
            *last = Some(Instant::now());
        }
        self.clean_downloads();

        let (feeds, disabled, message) = self.feeds().await;
        self.inner.state.send_modify(|s| s.message = message);
        if disabled {
            self.set_status(UpdateStatus::Disabled);
            return self.state();
        }
        let mut last_error = None;
        tracing::debug!(feeds = feeds.len(), "检查更新");
        for feed in &feeds {
            match self.check_feed(feed).await {
                // 开始下载时 check_feed 已经设好了状态：下载任务可能已经结束并改了状态，不能再覆盖
                Ok(UpdateStatus::Downloading { .. }) => return self.state(),
                Ok(status) => {
                    self.set_status(status);
                    return self.state();
                }
                Err(e) => {
                    tracing::warn!(feed = %feed, "检查更新失败：{}", error_summary(&e.to_string(), 300));
                    last_error = Some(e);
                }
            }
        }
        let error = last_error.unwrap_or_else(|| UpdateError::Manifest("没有可用的更新源".into()));
        self.set_status(UpdateStatus::Failed {
            kind: error.kind(),
            error: error.short(),
        });
        self.state()
    }

    /// 更新源、是否暂停、远程配置中的提示。
    async fn feeds(&self) -> (Vec<String>, bool, Option<String>) {
        match &self.inner.options.feeds {
            FeedSource::Off => (Vec::new(), true, None),
            FeedSource::Fixed(url) => (vec![url.trim_end_matches('/').to_string()], false, None),
            FeedSource::Remote {
                config,
                builtin,
                trusted_prefixes,
            } => match config.fetch().await {
                None => (builtin.clone(), false, None),
                Some(cfg) => {
                    let mut feeds = trusted_feeds(cfg.feeds.as_deref(), trusted_prefixes);
                    for b in builtin {
                        if !feeds.contains(b) {
                            feeds.push(b.clone());
                        }
                    }
                    (feeds, cfg.disabled == Some(true), cfg.message)
                }
            },
        }
    }

    /// 检查一个更新源，返回检查后的状态；需要下载时先把状态设为下载中，再在后台开始下载。
    async fn check_feed(&self, feed: &str) -> Result<UpdateStatus, UpdateError> {
        let options = &self.inner.options;
        let file = options.metadata_file.as_str();
        // 地址末尾补上 /，否则相对地址会替换掉最后一段
        let mut base = Url::parse(feed).map_err(|e| UpdateError::Manifest(e.to_string()))?;
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let fetch = |name: String| {
            let base = base.clone();
            async move {
                let url = manifest_url(&base, &name)?;
                http::get_text(&url, MANIFEST_TIMEOUT, MAX_MANIFEST_BYTES).await
            }
        };
        let text = match fetch(file.to_string()).await? {
            Fetched::Body(text) => text,
            Fetched::Status(404) => return Err(UpdateError::Unpublished(file.into())),
            Fetched::Status(status) => {
                return Err(UpdateError::Http {
                    file: file.into(),
                    status,
                });
            }
        };
        let sig = match fetch(format!("{file}.minisig")).await? {
            Fetched::Body(text) => text,
            Fetched::Status(status) => {
                return Err(SignatureError::Missing {
                    file: file.into(),
                    status,
                }
                .into());
            }
        };
        let keys = trusted_keys(feed, &options.keys, options.test_public_key.as_deref());
        let version = signature::verify_manifest(&text, &sig, file, &keys)?;
        let manifest = Manifest::parse(&text)?;
        // 签名覆盖的是原文：解析出的版本号也要与签名中的一致
        if manifest.version != version {
            return Err(SignatureError::VersionMismatch(manifest.version).into());
        }
        if version::compare_versions(&version, &options.current_version) != Ordering::Greater {
            tracing::info!(latest = %version, current = %options.current_version, "已是最新版本");
            *self.inner.release.lock().unwrap() = None;
            self.inner.state.send_modify(|s| {
                s.release_date = None;
                s.release_size = None;
            });
            return Ok(UpdateStatus::Latest);
        }
        tracing::info!(version = %version, feed = %feed, "发现新版本");
        let release_date = manifest.release_date.clone();
        let Some(target) = &options.install_target else {
            *self.inner.release.lock().unwrap() = None;
            self.inner.state.send_modify(|s| {
                s.release_date = release_date;
                s.release_size = None;
            });
            return Ok(UpdateStatus::Available { version });
        };
        let entry = manifest
            .package(&options.platform, target.package_kind())
            .ok_or(UpdateError::NoInstaller)?;
        let url = base
            .join(&entry.url)
            .map_err(|e| UpdateError::Manifest(e.to_string()))?;
        let name = manifest::file_name(&url)
            .ok_or_else(|| UpdateError::Manifest("安装包的文件名不合法".into()))?;
        let release = Release {
            version: version.clone(),
            url,
            file: options.download_dir.join(name),
            sha512: entry.sha512.clone(),
            size: entry.size,
        };
        let release_size = release.size;
        *self.inner.release.lock().unwrap() = Some(release);
        self.inner.state.send_modify(|s| {
            s.release_date = release_date;
            s.release_size = release_size;
        });
        Ok(UpdateStatus::Available { version })
    }

    /// 显式开始下载最近一次检查校验通过的安装包（用户在更新弹窗中点击“下载并更新”或重试下载时调用）。
    /// 要在 tokio 运行时中调用。
    pub fn start_download(&self) -> Result<UpdateState, UpdateError> {
        if self.inner.options.install_target.is_none() {
            return Err(UpdateError::NoInstaller);
        }
        let release = self
            .inner
            .release
            .lock()
            .unwrap()
            .clone()
            .ok_or(UpdateError::NotDownloaded)?;
        let started = self.inner.state.send_if_modified(|s| {
            if matches!(
                s.status,
                UpdateStatus::Downloading { .. } | UpdateStatus::Downloaded { .. }
            ) {
                return false;
            }
            s.status = UpdateStatus::Downloading {
                version: release.version.clone(),
                percent: 0,
                downloaded: 0,
                total: release.size,
            };
            true
        });
        if started {
            let this = self.clone();
            tokio::spawn(async move { this.download(release).await });
        }
        Ok(self.state())
    }

    /// 是否有已校验清单、可以立即（重试）下载的安装包。
    pub fn has_verified_release(&self) -> bool {
        self.inner.options.install_target.is_some() && self.inner.release.lock().unwrap().is_some()
    }

    /// 拉取当前版本到 `target` 之间的更新日志（更新源设为 `Off` 时不发起网络请求，直接返回 `None`）。
    pub async fn fetch_changelog(
        &self,
        target: &str,
        lang: ChangelogLang,
    ) -> Option<Vec<ReleaseNote>> {
        if matches!(self.inner.options.feeds, FeedSource::Off) {
            return None;
        }
        changelog::fetch(&self.inner.options.current_version, target, lang).await
    }

    async fn download(&self, release: Release) {
        match self.download_to_file(&release).await {
            Ok(()) => {
                tracing::info!(version = %release.version, "更新已下载并核对");
                self.set_status(UpdateStatus::Downloaded {
                    version: release.version,
                });
            }
            Err(e) => {
                tracing::warn!("下载更新失败：{}", error_summary(&e.to_string(), 300));
                if matches!(e, UpdateError::Signature(_)) {
                    *self.inner.release.lock().unwrap() = None;
                }
                self.set_status(UpdateStatus::Failed {
                    kind: e.kind(),
                    error: e.short(),
                });
            }
        }
    }

    async fn download_to_file(&self, release: &Release) -> Result<(), UpdateError> {
        let dir = &self.inner.options.download_dir;
        tokio::fs::create_dir_all(dir).await?;
        self.remove_downloads_except(Some(&release.file));
        // 已下载过的同一文件：哈希与这次校验过的清单相同时沿用
        if release.file.is_file() {
            let path = release.file.clone();
            let sha = tokio::task::spawn_blocking(move || manifest::sha512_file(&path))
                .await
                .map_err(|e| UpdateError::Io(std::io::Error::other(e)))??;
            if sha == release.sha512 {
                return Ok(());
            }
            let _ = tokio::fs::remove_file(&release.file).await;
        }
        let part = part_path(&release.file);
        let result = self.receive(release, &part).await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        result?;
        tokio::fs::rename(&part, &release.file).await?;
        Ok(())
    }

    /// 下载到 `part`，边下边算 SHA-512，大小与哈希都要与清单一致。
    async fn receive(&self, release: &Release, part: &Path) -> Result<(), UpdateError> {
        let name = release
            .file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut response = http::get(&release.url, None).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(UpdateError::Http {
                file: name,
                status: status.as_u16(),
            });
        }
        let total = release
            .size
            .or(response.content_length())
            .filter(|&total| total > 0);
        let mut out = tokio::fs::File::create(part).await?;
        let mut hasher = Sha512::new();
        let mut received: u64 = 0;
        let mut progress = ProgressThrottle::new(Instant::now());
        while let Some(chunk) = response.chunk().await.map_err(UpdateError::network)? {
            received += chunk.len() as u64;
            if release.size.is_some_and(|size| received > size) {
                return Err(UpdateError::Download("比版本信息中的大小更大".into()));
            }
            hasher.update(&chunk);
            out.write_all(&chunk).await?;
            let percent = download_percent(received, total);
            if progress.due(Instant::now(), percent) {
                self.inner.state.send_if_modified(|s| match &mut s.status {
                    UpdateStatus::Downloading {
                        percent: p,
                        downloaded,
                        total: t,
                        ..
                    } => {
                        *p = percent;
                        *downloaded = received;
                        *t = total;
                        true
                    }
                    _ => false,
                });
            }
        }
        out.flush().await?;
        out.sync_all().await?;
        drop(out);
        if release.size.is_some_and(|size| received != size) {
            return Err(UpdateError::Download(format!(
                "大小为 {received} 字节，版本信息中为 {} 字节",
                release.size.unwrap_or_default()
            )));
        }
        if BASE64.encode(&hasher.finalize()) != release.sha512 {
            return Err(UpdateError::Download("SHA-512 不同".into()));
        }
        Ok(())
    }

    /// 安装前核对：已下载的安装包必须是最近一次校验过签名的版本信息中列出的（SHA-512 相同）。
    fn verified_installer(&self) -> Result<Release, UpdateError> {
        if !matches!(self.state().status, UpdateStatus::Downloaded { .. }) {
            return Err(UpdateError::NotDownloaded);
        }
        let release = self
            .inner
            .release
            .lock()
            .unwrap()
            .clone()
            .ok_or(SignatureError::Unverified)?;
        let sha = match manifest::sha512_file(&release.file) {
            Ok(sha) => sha,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!(
                    file = %release.file.display(),
                    "已下载的安装包已不存在，重置状态以便重新下载"
                );
                *self.inner.release.lock().unwrap() = None;
                let error = UpdateError::Io(err);
                self.set_status(UpdateStatus::Failed {
                    kind: error.kind(),
                    error: error.short(),
                });
                return Err(error);
            }
            Err(err) => return Err(err.into()),
        };
        if sha != release.sha512 {
            tracing::warn!("下载的安装包与签名的版本信息不一致，不安装");
            let _ = std::fs::remove_file(&release.file);
            *self.inner.release.lock().unwrap() = None;
            let error = UpdateError::from(SignatureError::InstallerMismatch);
            self.set_status(UpdateStatus::Failed {
                kind: error.kind(),
                error: error.short(),
            });
            return Err(error);
        }
        tracing::info!(version = %release.version, "安装包与签名的版本信息一致");
        Ok(release)
    }

    /// “重启并安装”：核对后启动安装程序或原地替换应用文件。返回 [`InstallOutcome::Restart`]
    /// 时调用方随后退出应用；返回 [`InstallOutcome::HandedToOs`] 时由调用方在系统文件管理器中定位安装包，
    /// 不必强制退出。
    /// 调用前先请有未保存的文件、未完成的传输的窗口确认（安装程序启动后再取消退出就来不及了）。
    pub fn install_now(&self) -> Result<InstallOutcome, UpdateError> {
        self.launch(true)
    }

    /// 退出应用时调用：用户已主动下载完成更新时静默安装（装完不启动），返回是否启动了安装。
    /// 没有下载、已经由 [`Self::install_now`] 启动过、核对没有通过或缺少写权限时什么也不做。
    pub fn install_on_quit(&self) -> bool {
        if self.inner.launched.load(AtomicOrdering::SeqCst)
            || !matches!(self.state().status, UpdateStatus::Downloaded { .. })
        {
            return false;
        }
        match self.launch(false) {
            Ok(InstallOutcome::Restart) => true,
            Ok(InstallOutcome::HandedToOs(_)) => false,
            Err(e) => {
                tracing::warn!("退出时安装更新失败：{e}");
                false
            }
        }
    }

    fn launch(&self, run_after: bool) -> Result<InstallOutcome, UpdateError> {
        let Some(target) = self.inner.options.install_target.clone() else {
            return Err(UpdateError::NotDownloaded);
        };
        let release = self.verified_installer()?;
        if self.inner.launched.swap(true, AtomicOrdering::SeqCst) {
            return Ok(InstallOutcome::Restart);
        }
        match spawn_installer(&release.file, &target, run_after) {
            Ok(outcome) => {
                if matches!(outcome, InstallOutcome::HandedToOs(_)) {
                    self.inner.launched.store(false, AtomicOrdering::SeqCst);
                }
                tracing::info!(version = %release.version, run_after, ?outcome, "已处理更新安装");
                Ok(outcome)
            }
            Err(e) => {
                self.inner.launched.store(false, AtomicOrdering::SeqCst);
                Err(UpdateError::Launch(e))
            }
        }
    }

    /// 清理下载目录：没下完的、不比当前版本新的安装包（装好之后留下的），以及便携版 / Linux tar.gz
    /// 异常中断遗留的旧暂存/备份目录。启动后在后台调用；检查更新时也会调用。
    pub fn clean_downloads(&self) {
        let options = &self.inner.options;
        if let Some(InstallTarget::WindowsPortable(dir) | InstallTarget::LinuxTarGz(dir)) =
            &options.install_target
        {
            clean_stale_update_dirs(dir);
        }
        let Ok(entries) = std::fs::read_dir(&options.download_dir) else {
            return;
        };
        let pending = self
            .inner
            .release
            .lock()
            .unwrap()
            .as_ref()
            .map(|r| r.file.clone());
        for entry in entries.flatten() {
            let path = entry.path();
            if pending.as_ref() == Some(&path) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let newer = installer_version(&name, &options.platform).is_some_and(|v| {
                version::compare_versions(v, &options.current_version) == Ordering::Greater
            });
            if !newer {
                remove_quietly(&path);
            }
        }
    }

    /// 只留下 `keep`（这次要下载的），其余都删除。
    fn remove_downloads_except(&self, keep: Option<&Path>) {
        let Ok(entries) = std::fs::read_dir(&self.inner.options.download_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if Some(path.as_path()) != keep {
                remove_quietly(&path);
            }
        }
    }
}

/// 版本描述文件或签名的地址（`base` 以 `/` 结尾）：带随机参数，避免取到缓存的旧文件；下载站上不带
/// （[`NO_CACHE_BUSTING_HOSTS`]）。
fn manifest_url(base: &Url, name: &str) -> Result<Url, UpdateError> {
    let mut url = base
        .join(name)
        .map_err(|e| UpdateError::Manifest(e.to_string()))?;
    let busting = !url.host_str().is_some_and(|h| {
        NO_CACHE_BUSTING_HOSTS
            .iter()
            .any(|n| h.eq_ignore_ascii_case(n))
    });
    if busting {
        url.query_pairs_mut()
            .append_pair("noCache", &crate::id::random_token(8));
    }
    Ok(url)
}

fn remove_quietly(path: &Path) {
    let result = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    // 安装程序还在运行时删不掉，下次再删
    if let Err(e) = result {
        tracing::debug!(path = %path.display(), "删除更新文件失败：{e}");
    }
}

fn part_path(file: &Path) -> PathBuf {
    let mut name = file.file_name().map(OsString::from).unwrap_or_default();
    name.push(PART_SUFFIX);
    file.with_file_name(name)
}

/// 清理目标目录中早于 [`STALE_UPDATE_DIR_AGE`] 的遗留更新暂存/备份目录。
fn clean_stale_update_dirs(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(STAGE_PREFIX) && !name.starts_with(BACKUP_PREFIX) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= STALE_UPDATE_DIR_AGE);
        if stale {
            remove_quietly(&entry.path());
        }
    }
}

/// 安装包文件名中的版本号，支持本机平台的全部应用内更新包格式：
/// - Windows：`termlet-<版本>-<平台>.exe`、`termlet-<版本>-<平台>-portable.zip`
/// - macOS：`termlet-<版本>-<平台>.zip`
/// - Linux：`termlet-<版本>-<平台>.AppImage`（扩展名不区分大小写）、`termlet-<版本>-<平台>.tar.gz`
fn installer_version<'a>(name: &'a str, platform: &str) -> Option<&'a str> {
    let rest = name.strip_prefix("termlet-")?;
    let suffixes: &[&str] = if platform.starts_with("win-") {
        &[".exe", "-portable.zip"]
    } else if platform.starts_with("mac-") {
        &[".zip"]
    } else if platform.starts_with("linux-") {
        &[".AppImage", ".appimage", ".tar.gz"]
    } else {
        return None;
    };
    for ext in suffixes {
        if let Some(version) = rest
            .strip_suffix(ext)
            .and_then(|s| s.strip_suffix(platform))
            .and_then(|s| s.strip_suffix('-'))
            .filter(|v| !v.is_empty())
        {
            return Some(version);
        }
    }
    None
}

#[cfg(windows)]
fn spawn_installer(
    file: &Path,
    target: &InstallTarget,
    run_after: bool,
) -> std::io::Result<InstallOutcome> {
    match target {
        InstallTarget::WindowsInstaller(install_dir) => {
            use std::os::windows::process::CommandExt as _;
            use std::process::{Command, Stdio};
            use windows_sys::Win32::System::Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS,
            };

            let build = |flags: u32| {
                let mut cmd = Command::new(file);
                cmd.args(installer_args(run_after));
                // NSIS 的 /D= 必须放在最后，并且不能加引号（路径中有空格也一样）
                let mut dir = OsString::from("/D=");
                dir.push(install_dir.as_os_str());
                cmd.raw_arg(dir)
                    .creation_flags(flags)
                    .current_dir(file.parent().unwrap_or(Path::new(".")))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                cmd
            };
            let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
            // 应用退出后安装程序要继续运行：先尝试脱离应用所在的作业对象（作业不允许时退回不脱离）
            match build(flags | CREATE_BREAKAWAY_FROM_JOB).spawn() {
                Ok(_) => Ok(InstallOutcome::Restart),
                Err(_) => build(flags).spawn().map(|_| InstallOutcome::Restart),
            }
        }
        InstallTarget::WindowsPortable(portable_dir) => {
            portable::install(file, portable_dir, run_after)
        }
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前系统不支持该安装目标",
        )),
    }
}

#[cfg(target_os = "macos")]
fn spawn_installer(
    file: &Path,
    target: &InstallTarget,
    run_after: bool,
) -> std::io::Result<InstallOutcome> {
    match target {
        InstallTarget::MacApp(bundle) => macos::install(file, bundle, run_after),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前系统不支持该安装目标",
        )),
    }
}

#[cfg(target_os = "linux")]
fn spawn_installer(
    file: &Path,
    target: &InstallTarget,
    run_after: bool,
) -> std::io::Result<InstallOutcome> {
    match target {
        InstallTarget::LinuxAppImage(image) => linux::install_appimage(file, image, run_after),
        InstallTarget::LinuxTarGz(dir) => linux::install_tar_gz(file, dir, run_after),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前系统不支持该安装目标",
        )),
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn spawn_installer(
    _file: &Path,
    _target: &InstallTarget,
    _run_after: bool,
) -> std::io::Result<InstallOutcome> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "这个平台不支持自动安装",
    ))
}

#[cfg(test)]
mod tests;
