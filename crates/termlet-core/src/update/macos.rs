//! macOS 原地更新：把已校验签名的 `termlet-<版本>-mac-<架构>.zip` 用 `ditto -x -k` 解压到临时目录，
//! 核对 `CFBundleIdentifier` 为 `dev.termlet.Termlet` 后把当前 `.app` 移到临时目录并换入新 `.app`
//! （拷贝失败时立刻回滚，没有写入权限或处于 App Translocation 只读挂载时退回在访达中定位已校验的 zip），
//! 最后由脱离父进程的 `/bin/sh` 等当前进程退出后清理旧备份并按需重新打开新 `.app`。

#[cfg(any(test, target_os = "macos"))]
use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
use super::InstallOutcome;

/// `packaging/macos/Info.plist` 中的 Bundle ID，原地替换前核对，防止替换成错误的应用包。
#[cfg(any(test, target_os = "macos"))]
pub(super) const BUNDLE_ID: &str = "dev.termlet.Termlet";
/// zip 内顶层的 `.app` 目录名（`.github/workflows/release.yml` 用 `ditto -c -k --keepParent` 打包）。
#[cfg(any(test, target_os = "macos"))]
pub(super) const BUNDLE_NAME: &str = "Termlet.app";

/// 从当前可执行文件路径推算所在的 `.app` 根目录（`…/Termlet.app/Contents/MacOS/Termlet` → `…/Termlet.app`）。
/// 裸二进制（如 `cargo run`）返回 `None`。
pub(super) fn bundle_root_of(exe: &Path) -> Option<PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let bundle = contents_dir.parent()?;
    bundle
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        .then(|| bundle.to_path_buf())
}

/// macOS 从下载目录直接运行未移动的 `.app` 时可能落入只读的 `AppTranslocation` 路径，不能原地替换。
#[cfg(any(test, target_os = "macos"))]
pub(super) fn is_translocated(bundle: &Path) -> bool {
    bundle.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("AppTranslocation"))
    })
}

/// 从标准 XML `Info.plist` 中提取 `<key>{key}</key>` 对应的 `<string>…</string>` 值。
#[cfg(any(test, target_os = "macos"))]
pub(super) fn plist_string(xml: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let after = xml.split_once(&needle)?.1;
    let after_open = after.split_once("<string>")?.1;
    let value = after_open.split_once("</string>")?.0.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// 核对解压出来的 `.app` 是合法的 Termlet 应用包（用 `plist` 直接解析 XML 与二进制 plist）。
#[cfg(any(test, target_os = "macos"))]
pub(super) fn validate_extracted_bundle(bundle: &Path) -> Result<(), String> {
    if !bundle.is_dir() {
        return Err(format!("安装包中缺少 {BUNDLE_NAME}"));
    }
    let executable = bundle.join("Contents").join("MacOS").join("Termlet");
    if !executable.is_file() {
        return Err("安装包中缺少主程序 Contents/MacOS/Termlet".into());
    }
    let plist_path = bundle.join("Contents").join("Info.plist");
    let bundle_id = plist::Value::from_file(&plist_path)
        .ok()
        .and_then(|v| {
            v.as_dictionary()
                .and_then(|d| d.get("CFBundleIdentifier"))
                .and_then(|v| v.as_string())
                .map(str::to_string)
        })
        .or_else(|| {
            std::fs::read_to_string(&plist_path)
                .ok()
                .and_then(|xml| plist_string(&xml, "CFBundleIdentifier"))
        });
    if bundle_id.as_deref() != Some(BUNDLE_ID) {
        return Err(format!("应用包的 CFBundleIdentifier 不匹配：{bundle_id:?}"));
    }
    Ok(())
}

/// 备份旧 `.app` 的临时路径。
#[cfg(any(test, target_os = "macos"))]
pub(super) fn backup_bundle_path(parent: &Path, pid: u32, stamp: u64) -> PathBuf {
    parent.join(format!(".Termlet.app.previous-{pid}-{stamp}"))
}

/// 原地替换：先把新包完整复制到目标同目录的暂存路径（中途失败只清暂存，不碰旧包），
/// 再做两步同卷改名（旧 `target` 移到 `aside`，暂存包移到 `target`）；若第二步失败，目标尚空可无损移回旧包。
/// 成功时返回旧备份路径，供退出后清理。
#[cfg(any(test, target_os = "macos"))]
pub(super) fn swap_bundle_with(
    target: &Path,
    fresh: &Path,
    backup_parent: &Path,
    copy: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let pid = std::process::id();
    let target_parent = target.parent().unwrap_or(backup_parent);
    let staged = target_parent.join(format!(".Termlet.app.staging-{pid}-{stamp}"));
    let aside = backup_bundle_path(backup_parent, pid, stamp);
    // 先把新包完整复制到同卷暂存路径：复制中途失败（哪怕已写出部分子目录与文件）不会损坏或占用 target
    if let Err(err) = copy(fresh, &staged) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(err);
    }
    // 先把旧包改名挪开；若跨卷（EXDEV），调用方可退回同目录再试
    if let Err(err) = std::fs::rename(target, &aside) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&staged, target) {
        if let Err(restore_err) = std::fs::rename(&aside, target) {
            tracing::error!(
                aside = %aside.display(),
                target = %target.display(),
                "更新失败后恢复旧应用包也失败：{restore_err}"
            );
        }
        let _ = std::fs::remove_dir_all(&staged);
        return Err(err);
    }
    Ok(aside)
}

#[cfg(target_os = "macos")]
struct StagingGuard(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for StagingGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
fn ditto_copy(src: &Path, dst: &Path) -> io::Result<()> {
    let out = std::process::Command::new("/usr/bin/ditto")
        .arg(src)
        .arg(dst)
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "ditto 失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

#[cfg(target_os = "macos")]
fn is_permission_fallback(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    ) || matches!(
        err.raw_os_error(),
        Some(libc::EACCES | libc::EPERM | libc::EROFS)
    )
}

/// macOS 安装入口：优先原地替换当前 `.app` 并安排退出后清理备份（`run_after` 时重新打开）；
/// 处于 AppTranslocation 或缺少目标目录写权限时返回 [`InstallOutcome::HandedToOs`]，
/// 由调用方在访达中定位已校验的 zip。
#[cfg(target_os = "macos")]
pub(super) fn install(
    zip_file: &Path,
    target_bundle: &Path,
    run_after: bool,
) -> io::Result<InstallOutcome> {
    if is_translocated(target_bundle) {
        tracing::info!(
            target = %target_bundle.display(),
            "应用运行在 AppTranslocation 只读路径中，改为在访达中定位安装包"
        );
        return Ok(InstallOutcome::HandedToOs(zip_file.to_path_buf()));
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let staging_root = zip_file
        .parent()
        .unwrap_or_else(|| Path::new("/tmp"))
        .join(format!(".staging-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&staging_root)?;
    let _guard = StagingGuard(staging_root.clone());

    let extract = std::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(zip_file)
        .arg(&staging_root)
        .output()?;
    if !extract.status.success() {
        return Err(io::Error::other(format!(
            "ditto 解压失败：{}",
            String::from_utf8_lossy(&extract.stderr).trim()
        )));
    }

    let fresh = staging_root.join(BUNDLE_NAME);
    validate_extracted_bundle(&fresh)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidData, msg))?;

    let temp_dir = std::env::temp_dir();
    let swap = match swap_bundle_with(target_bundle, &fresh, &temp_dir, ditto_copy) {
        Ok(aside) => Ok(aside),
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            if let Some(parent) = target_bundle.parent() {
                swap_bundle_with(target_bundle, &fresh, parent, ditto_copy)
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    };

    let aside = match swap {
        Ok(aside) => aside,
        Err(err) if is_permission_fallback(&err) => {
            tracing::warn!(
                target = %target_bundle.display(),
                "没有替换应用包的写入权限（{err}），改为在访达中定位安装包"
            );
            return Ok(InstallOutcome::HandedToOs(zip_file.to_path_buf()));
        }
        Err(err) => return Err(err),
    };

    // 交给独立 sh：等当前进程退出后再删旧备份，必要时重新打开新应用包（最多等 30 秒防滞留）。
    // 所有路径经位置参数传入，避免引号转义问题。
    let pid = std::process::id().to_string();
    let mut sh = std::process::Command::new("/bin/sh");
    sh.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if run_after {
        sh.arg("-c")
            .arg(
                "i=0; while /bin/kill -0 \"$1\" 2>/dev/null; do i=$((i + 1)); [ \"$i\" -ge 300 ] && exit 0; /bin/sleep 0.1; done; /bin/rm -rf \"$3\"; /usr/bin/open \"$2\"",
            )
            .arg("--")
            .arg(pid)
            .arg(target_bundle)
            .arg(&aside);
    } else {
        sh.arg("-c")
            .arg(
                "i=0; while /bin/kill -0 \"$1\" 2>/dev/null; do i=$((i + 1)); [ \"$i\" -ge 300 ] && exit 0; /bin/sleep 0.1; done; /bin/rm -rf \"$2\"",
            )
            .arg("--")
            .arg(pid)
            .arg(&aside);
    }
    sh.spawn()?;
    Ok(InstallOutcome::Restart)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_app_bundle_root_and_translocation() {
        assert_eq!(
            bundle_root_of(Path::new(
                "/Applications/Termlet.app/Contents/MacOS/Termlet"
            )),
            Some(PathBuf::from("/Applications/Termlet.app"))
        );
        assert_eq!(
            bundle_root_of(Path::new(
                "/Users/u/Applications/Termlet.app/Contents/MacOS/Termlet"
            )),
            Some(PathBuf::from("/Users/u/Applications/Termlet.app"))
        );
        assert_eq!(
            bundle_root_of(Path::new("/tmp/target/debug/termlet-desktop")),
            None
        );
        assert_eq!(
            bundle_root_of(Path::new("/Applications/Termlet.app/Contents/Termlet")),
            None
        );

        assert!(is_translocated(Path::new(
            "/private/var/folders/xx/yy/T/AppTranslocation/1234/d/Termlet.app"
        )));
        assert!(!is_translocated(Path::new("/Applications/Termlet.app")));
    }

    #[test]
    fn extracts_plist_string_and_validates_bundle() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>Termlet</string>
	<key>CFBundleIdentifier</key>
	<string>dev.termlet.Termlet</string>
</dict>
</plist>"#;
        assert_eq!(
            plist_string(plist, "CFBundleIdentifier").as_deref(),
            Some(BUNDLE_ID)
        );
        assert_eq!(plist_string(plist, "Missing"), None);

        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join(BUNDLE_NAME);
        std::fs::create_dir_all(app.join("Contents").join("MacOS")).unwrap();
        std::fs::write(app.join("Contents").join("MacOS").join("Termlet"), b"bin").unwrap();
        std::fs::write(app.join("Contents").join("Info.plist"), plist).unwrap();
        assert!(validate_extracted_bundle(&app).is_ok());

        // 错误的 Bundle ID 必须拒绝
        std::fs::write(
            app.join("Contents").join("Info.plist"),
            plist.replace(BUNDLE_ID, "com.other.App"),
        )
        .unwrap();
        assert!(validate_extracted_bundle(&app).is_err());
    }

    #[test]
    fn swap_replaces_bundle_and_rolls_back_on_copy_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("Termlet.app");
        let fresh = tmp.path().join("fresh.app");
        let backup = tmp.path().join("backup");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(target.join("ver"), b"old").unwrap();
        std::fs::write(fresh.join("ver"), b"new").unwrap();

        // 拷贝失败：旧包自动回滚到原位
        let err = swap_bundle_with(&target, &fresh, &backup, |_, _| {
            Err(io::Error::other("copy boom"))
        })
        .unwrap_err();
        assert!(err.to_string().contains("copy boom"));
        assert_eq!(std::fs::read(target.join("ver")).unwrap(), b"old");

        // 拷贝成功：原位换成新包，旧包在 backup 目录下等待退出后清理
        let aside = swap_bundle_with(&target, &fresh, &backup, |src, dst| {
            std::fs::create_dir_all(dst)?;
            std::fs::copy(src.join("ver"), dst.join("ver"))?;
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read(target.join("ver")).unwrap(), b"new");
        assert_eq!(std::fs::read(aside.join("ver")).unwrap(), b"old");
    }

    #[test]
    fn review_partial_copy_should_restore_old_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Termlet.app");
        let fresh = dir.path().join("fresh.app");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(target.join("ver"), b"old").unwrap();
        let result = swap_bundle_with(&target, &fresh, dir.path(), |_, dst| {
            std::fs::create_dir_all(dst.join("Contents"))?;
            std::fs::write(dst.join("Contents/file"), b"fragment")?;
            Err(io::Error::other("copy interrupted"))
        });
        assert!(result.is_err());
        assert_eq!(
            std::fs::read(target.join("ver")).ok(),
            Some(b"old".to_vec()),
            "partial file left = {}",
            target.join("Contents/file").exists()
        );
    }
}
