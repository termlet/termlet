//! Linux 应用内原地更新：覆盖自包含的两种分发形式（AppImage 与 `.tar.gz`），deb / rpm 交由系统包管理器。
//!
//! - **AppImage**：核对新文件的 ELF 魔数与架构后，在目标 AppImage 同目录下写入临时文件、赋予执行权限并原子 `rename`
//!   覆盖原路径（保留外部指向它的 `~/.local/bin/termlet` 符号链接与桌面快捷方式；若 `APPIMAGE` 本身是符号链接则
//!   替换其指向的真实文件）。需要重启时由脱离父进程的 `/bin/sh` 等当前进程退出后清理 `APPIMAGE` / `APPDIR` 等
//!   挂载环境变量并重新执行。
//! - **`.tar.gz`**：解压到目标目录内的暂存目录，核对 `Termlet`、`bin/termlet` 的 ELF 架构与 `install.sh` 后，
//!   原地交换受管文件与目录（任一步失败自动回滚，绝不触碰用户自有文件）；若当前用户的桌面菜单项指向此目录，
//!   顺带静默运行一次新版 `install.sh` 刷新菜单与图标，最后在退出后清理备份并按需重启。
//! - 目标位置缺少写入权限时优雅退回 [`InstallOutcome::HandedToOs`]，由调用方在文件管理器中定位已校验的安装包。

#[cfg(any(test, target_os = "linux"))]
use std::fs::File;
#[cfg(any(test, target_os = "linux"))]
use std::io::{self, Read as _};
#[cfg(any(test, target_os = "linux"))]
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
use super::{BACKUP_PREFIX, InstallOutcome, STAGE_PREFIX};

/// ELF `e_machine` 常量（与 `packaging/linux/package.sh` 一致）。
#[cfg(any(test, target_os = "linux"))]
const EM_X86_64: u16 = 62;
#[cfg(any(test, target_os = "linux"))]
const EM_AARCH64: u16 = 183;

/// 核对文件是否为 64 位小端 ELF 可执行文件，且机器类型与 `expected_arch` 一致。
#[cfg(any(test, target_os = "linux"))]
pub(super) fn validate_elf_arch(path: &Path, expected_arch: &str) -> Result<(), String> {
    let want_machine = match expected_arch {
        "x86_64" => EM_X86_64,
        "aarch64" => EM_AARCH64,
        other => return Err(format!("不支持的 Linux 架构：{other}")),
    };
    let mut file = File::open(path).map_err(|e| format!("无法打开 {}：{e}", path.display()))?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)
        .map_err(|_| format!("{} 不是有效的 ELF 文件（头部不足 64 字节）", path.display()))?;
    if &header[0..4] != b"\x7fELF" {
        return Err(format!("{} 缺少 ELF 魔数", path.display()));
    }
    if header[4] != 2 || header[5] != 1 {
        return Err(format!(
            "{} 不是 64 位小端 ELF（class={}, data={}）",
            path.display(),
            header[4],
            header[5]
        ));
    }
    let machine = u16::from_le_bytes([header[18], header[19]]);
    if machine != want_machine {
        return Err(format!(
            "{} 的架构不匹配（期望 {expected_arch} / {want_machine}，实际 {machine}）",
            path.display()
        ));
    }
    Ok(())
}

/// 在解压目录中定位唯一的顶层目录（如 `termlet-0.3.15-linux-x64`）。
#[cfg(any(test, target_os = "linux"))]
pub(super) fn locate_extracted_tar_root(staging_root: &Path) -> Result<PathBuf, String> {
    let mut dirs = Vec::new();
    let entries = std::fs::read_dir(staging_root)
        .map_err(|e| format!("无法读取解压目录 {}：{e}", staging_root.display()))?;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            dirs.push(entry.path());
        }
    }
    if dirs.len() != 1 {
        return Err(format!(
            "tar.gz 解压结果异常：期望 1 个顶层目录，实际 {} 个",
            dirs.len()
        ));
    }
    Ok(dirs.remove(0))
}

/// 核对解压出来的 `.tar.gz` 根目录包含本机架构的 `Termlet`、`bin/termlet` 与 `install.sh`。
#[cfg(any(test, target_os = "linux"))]
pub(super) fn validate_extracted_tar_gz(
    fresh_root: &Path,
    expected_arch: &str,
) -> Result<(), String> {
    let app = fresh_root.join("Termlet");
    if !app.is_file() {
        return Err("压缩包中缺少主程序 Termlet".into());
    }
    validate_elf_arch(&app, expected_arch)?;

    let cli = fresh_root.join("bin").join("termlet");
    if !cli.is_file() {
        return Err("压缩包中缺少命令行工具 bin/termlet".into());
    }
    validate_elf_arch(&cli, expected_arch)?;

    if !fresh_root.join("install.sh").is_file() {
        return Err("压缩包中缺少 install.sh".into());
    }
    Ok(())
}

/// 把已校验的新 AppImage 原子替换到 `target`（先写入同目录临时文件、设执行权限，再 `rename` 覆盖）。
/// 任何一步失败都会清理临时文件，绝不破坏原文件。
#[cfg(any(test, target_os = "linux"))]
pub(super) fn replace_appimage_file(
    downloaded: &Path,
    target: &Path,
    expected_arch: &str,
) -> io::Result<()> {
    validate_elf_arch(downloaded, expected_arch)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidData, msg))?;

    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "无法确定 AppImage 所在目录"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let staged = parent.join(format!(
        ".termlet-update-{}-{stamp}.AppImage",
        std::process::id()
    ));

    let result = (|| -> io::Result<()> {
        std::fs::copy(downloaded, &staged)?;
        if let Ok(file) = File::open(&staged) {
            let _ = file.sync_all();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(target)
                .map(|m| (m.permissions().mode() & 0o777) | 0o700)
                .unwrap_or(0o755);
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(mode))?;
        }
        std::fs::rename(&staged, target)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result
}

/// 原地交换 `.tar.gz` 解压目录中的受管文件与目录（`fresh_root` 内的全部顶层项，以及旧版遗留的 `license_*.txt`），
/// 保留目录中其他用户自有文件；任一步失败立即回滚。调用方负责把 `backup_dir` 与 `target_dir` 放在同一文件系统上。
#[cfg(any(test, target_os = "linux"))]
pub(super) fn swap_tar_directory(
    target_dir: &Path,
    fresh_root: &Path,
    backup_dir: &Path,
) -> io::Result<()> {
    swap_tar_directory_with(target_dir, fresh_root, backup_dir, |src, dst| {
        std::fs::rename(src, dst)
    })
}

#[cfg(any(test, target_os = "linux"))]
fn swap_tar_directory_with(
    target_dir: &Path,
    fresh_root: &Path,
    backup_dir: &Path,
    mut move_entry: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut fresh_names = Vec::new();
    for entry in std::fs::read_dir(fresh_root)? {
        let entry = entry?;
        fresh_names.push(entry.file_name());
    }
    fresh_names.sort();

    let mut backup_targets = Vec::new();
    for name in &fresh_names {
        if target_dir.join(name).exists() {
            backup_targets.push(name.clone());
        }
    }
    // 清理旧版本遗留的 license_*.txt（新包中不再包含时一并移入备份）
    for entry in std::fs::read_dir(target_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if text.starts_with("license_")
            && text.ends_with(".txt")
            && entry.file_type().is_ok_and(|t| t.is_file())
            && !backup_targets.contains(&name)
        {
            backup_targets.push(name);
        }
    }

    std::fs::create_dir_all(backup_dir)?;
    let mut backed_up = Vec::new();
    let mut installed = Vec::new();

    let step = (|| -> io::Result<()> {
        for name in &backup_targets {
            move_entry(&target_dir.join(name), &backup_dir.join(name))?;
            backed_up.push(name.clone());
        }
        for name in &fresh_names {
            move_entry(&fresh_root.join(name), &target_dir.join(name))?;
            installed.push(name.clone());
        }
        Ok(())
    })();

    if let Err(err) = step {
        // 撤回已换入的新条目，并恢复全部备份
        for name in installed.into_iter().rev() {
            let dst = target_dir.join(&name);
            let _ = std::fs::rename(&dst, fresh_root.join(&name)).or_else(|_| {
                if dst.is_dir() {
                    std::fs::remove_dir_all(&dst)
                } else {
                    std::fs::remove_file(&dst)
                }
            });
        }
        let mut failed_restores = Vec::new();
        for name in backed_up.into_iter().rev() {
            if let Err(restore_err) =
                std::fs::rename(backup_dir.join(&name), target_dir.join(&name))
            {
                let item = name.to_string_lossy().into_owned();
                tracing::error!(
                    name = %item,
                    backup_dir = %backup_dir.display(),
                    "tar.gz 更新失败后恢复旧文件也失败：{restore_err}"
                );
                failed_restores.push(item);
            }
        }
        if failed_restores.is_empty() {
            let _ = std::fs::remove_dir_all(backup_dir);
            return Err(err);
        }
        return Err(io::Error::new(
            err.kind(),
            format!(
                "{err}（部分旧文件未能自动恢复：[{}]，备份已保留于 {}）",
                failed_restores.join(", "),
                backup_dir.display()
            ),
        ));
    }

    Ok(())
}

/// 判断桌面菜单项文件内容是否指向 `target_dir/Termlet`（即用户曾在该目录运行过 `./install.sh`）。
#[cfg(any(test, target_os = "linux"))]
pub(super) fn desktop_entry_points_to(desktop_content: &str, target_dir: &Path) -> bool {
    let dir = target_dir.to_string_lossy();
    let dir = dir.trim_end_matches('/');
    let exe_str = format!("{dir}/Termlet");
    let quoted = format!("Exec=\"{exe_str}\"");
    let bare = format!("Exec={exe_str}");
    desktop_content.lines().any(|line| {
        let trimmed = line.trim();
        trimmed == quoted || trimmed == bare
    })
}

#[cfg(target_os = "linux")]
struct StagingGuard(PathBuf);

#[cfg(target_os = "linux")]
impl Drop for StagingGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "linux")]
fn is_permission_fallback(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    ) || matches!(
        err.raw_os_error(),
        Some(libc::EACCES | libc::EPERM | libc::EROFS)
    )
}

#[cfg(target_os = "linux")]
fn probe_dir_writable(dir: &Path) -> io::Result<()> {
    let probe = dir.join(format!(
        ".termlet-update-write-check-{}",
        std::process::id()
    ));
    std::fs::write(&probe, b"")?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// 由脱离父进程的 `/bin/sh` 等当前进程退出后（最多等 30 秒防滞留），清理可选备份并按需重启目标可执行文件。
/// 清除 AppImage 挂载环境变量，确保新启动的 AppImage 挂载自身的新 squashfs 而非旧挂载点。
#[cfg(target_os = "linux")]
fn spawn_detached_helper(relaunch: Option<&Path>, cleanup_dir: Option<&Path>) -> io::Result<()> {
    let pid = std::process::id().to_string();
    let mut sh = std::process::Command::new("/bin/sh");
    sh.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .env_remove("APPIMAGE")
        .env_remove("APPDIR")
        .env_remove("ARGV0")
        .env_remove("OWD")
        .env_remove("TERMLET_APP");

    match (cleanup_dir, relaunch) {
        (Some(backup), Some(exe)) => {
            sh.arg("-c")
                .arg(
                    "i=0; while kill -0 \"$1\" 2>/dev/null; do i=$((i + 1)); [ \"$i\" -ge 300 ] && exit 0; sleep 0.1; done; rm -rf \"$2\"; exec \"$3\"",
                )
                .arg("--")
                .arg(pid)
                .arg(backup)
                .arg(exe);
        }
        (Some(backup), None) => {
            sh.arg("-c")
                .arg(
                    "i=0; while kill -0 \"$1\" 2>/dev/null; do i=$((i + 1)); [ \"$i\" -ge 300 ] && exit 0; sleep 0.1; done; rm -rf \"$2\"",
                )
                .arg("--")
                .arg(pid)
                .arg(backup);
        }
        (None, Some(exe)) => {
            sh.arg("-c")
                .arg(
                    "i=0; while kill -0 \"$1\" 2>/dev/null; do i=$((i + 1)); [ \"$i\" -ge 300 ] && exit 0; sleep 0.1; done; exec \"$2\"",
                )
                .arg("--")
                .arg(pid)
                .arg(exe);
        }
        (None, None) => return Ok(()),
    }
    sh.spawn()?;
    Ok(())
}

/// Linux AppImage 原地更新入口。
#[cfg(target_os = "linux")]
pub(super) fn install_appimage(
    downloaded: &Path,
    appimage_path: &Path,
    run_after: bool,
) -> io::Result<InstallOutcome> {
    // 若 APPIMAGE 自身是符号链接，替换它指向的真实文件并保留符号链接本身；重启仍沿用原路径
    let real_target =
        if std::fs::symlink_metadata(appimage_path).is_ok_and(|m| m.file_type().is_symlink()) {
            std::fs::canonicalize(appimage_path)?
        } else {
            appimage_path.to_path_buf()
        };

    match replace_appimage_file(downloaded, &real_target, std::env::consts::ARCH) {
        Ok(()) => {}
        Err(err) if is_permission_fallback(&err) => {
            tracing::warn!(
                target = %real_target.display(),
                "没有替换 AppImage 的写入权限（{err}），改为在文件管理器中定位安装包"
            );
            return Ok(InstallOutcome::HandedToOs(downloaded.to_path_buf()));
        }
        Err(err) => return Err(err),
    }

    if run_after {
        spawn_detached_helper(Some(appimage_path), None)?;
    }
    Ok(InstallOutcome::Restart)
}

/// 若当前用户曾在此目录运行过 `./install.sh` 注册菜单项，则静默再运行一次新版 `install.sh` 刷新图标与菜单项。
#[cfg(target_os = "linux")]
fn refresh_desktop_entry_if_installed(target_dir: &Path) {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")));
    let Some(data_home) = data_home else {
        return;
    };
    let desktop = data_home
        .join("applications")
        .join("dev.termlet.Termlet.desktop");
    let Ok(content) = std::fs::read_to_string(&desktop) else {
        return;
    };
    let canonical = std::fs::canonicalize(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    if !desktop_entry_points_to(&content, target_dir)
        && !desktop_entry_points_to(&content, &canonical)
    {
        return;
    }
    let script = target_dir.join("install.sh");
    if !script.is_file() {
        return;
    }
    match std::process::Command::new("/bin/sh")
        .arg(&script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {
            tracing::info!("已刷新 Linux 桌面菜单项与图标");
        }
        Ok(status) => {
            tracing::debug!("刷新桌面菜单项返回非零状态：{status}");
        }
        Err(e) => {
            tracing::debug!("刷新桌面菜单项失败：{e}");
        }
    }
}

/// Linux `.tar.gz` 解压目录原地更新入口。
#[cfg(target_os = "linux")]
pub(super) fn install_tar_gz(
    archive: &Path,
    target_dir: &Path,
    run_after: bool,
) -> io::Result<InstallOutcome> {
    if let Err(err) = probe_dir_writable(target_dir) {
        if is_permission_fallback(&err) {
            tracing::warn!(
                target = %target_dir.display(),
                "没有替换 tar.gz 目录的写入权限（{err}），改为在文件管理器中定位安装包"
            );
            return Ok(InstallOutcome::HandedToOs(archive.to_path_buf()));
        }
        return Err(err);
    }

    let pid = std::process::id();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let staging_root = target_dir.join(format!("{STAGE_PREFIX}{pid}-{stamp}"));
    let backup_dir = target_dir.join(format!("{BACKUP_PREFIX}{pid}-{stamp}"));
    if let Err(err) = std::fs::create_dir_all(&staging_root) {
        if is_permission_fallback(&err) {
            return Ok(InstallOutcome::HandedToOs(archive.to_path_buf()));
        }
        return Err(err);
    }
    let _guard = StagingGuard(staging_root.clone());

    let extract = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(&staging_root)
        .stdin(std::process::Stdio::null())
        .output()?;
    if !extract.status.success() {
        return Err(io::Error::other(format!(
            "tar 解压失败：{}",
            String::from_utf8_lossy(&extract.stderr).trim()
        )));
    }

    let fresh_root = locate_extracted_tar_root(&staging_root)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidData, msg))?;
    validate_extracted_tar_gz(&fresh_root, std::env::consts::ARCH)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidData, msg))?;

    {
        use std::os::unix::fs::PermissionsExt as _;
        for rel in ["Termlet", "bin/termlet", "install.sh"] {
            let p = fresh_root.join(rel);
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
        }
    }

    if let Err(err) = swap_tar_directory(target_dir, &fresh_root, &backup_dir) {
        if is_permission_fallback(&err) {
            tracing::warn!(
                target = %target_dir.display(),
                "替换 tar.gz 目录时缺少写入权限（{err}），改为在文件管理器中定位安装包"
            );
            return Ok(InstallOutcome::HandedToOs(archive.to_path_buf()));
        }
        return Err(err);
    }

    refresh_desktop_entry_if_installed(target_dir);
    let relaunch_exe = target_dir.join("Termlet");
    spawn_detached_helper(
        run_after.then_some(relaunch_exe.as_path()),
        Some(&backup_dir),
    )?;
    Ok(InstallOutcome::Restart)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个最小的 64 位小端 ELF 头（仅用于架构校验与替换测试）。
    fn fake_elf(machine: u16) -> Vec<u8> {
        let mut buf = vec![0u8; 64];
        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[4] = 2; // ELFCLASS64
        buf[5] = 1; // ELFDATA2LSB
        buf[18..20].copy_from_slice(&machine.to_le_bytes());
        buf
    }

    #[test]
    fn validates_elf_header_and_architecture() {
        let tmp = tempfile::tempdir().unwrap();
        let x64 = tmp.path().join("x64");
        let arm64 = tmp.path().join("arm64");
        let bad_magic = tmp.path().join("bad");
        let elf32 = tmp.path().join("elf32");
        std::fs::write(&x64, fake_elf(EM_X86_64)).unwrap();
        std::fs::write(&arm64, fake_elf(EM_AARCH64)).unwrap();
        std::fs::write(&bad_magic, b"not-elf-at-all").unwrap();
        let mut e32 = fake_elf(EM_X86_64);
        e32[4] = 1;
        std::fs::write(&elf32, e32).unwrap();

        assert!(validate_elf_arch(&x64, "x86_64").is_ok());
        assert!(validate_elf_arch(&arm64, "aarch64").is_ok());
        assert!(validate_elf_arch(&x64, "aarch64").is_err());
        assert!(validate_elf_arch(&arm64, "x86_64").is_err());
        assert!(validate_elf_arch(&bad_magic, "x86_64").is_err());
        assert!(validate_elf_arch(&elf32, "x86_64").is_err());
    }

    #[test]
    fn replaces_appimage_atomically_and_rejects_wrong_arch() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("termlet-0.3.14-linux-x64.AppImage");
        let mut old_bytes = fake_elf(EM_X86_64);
        old_bytes.extend_from_slice(b"OLD");
        std::fs::write(&target, &old_bytes).unwrap();

        // 错误架构拒绝替换且原文件不受影响
        let wrong_arch = tmp.path().join("wrong.AppImage");
        std::fs::write(&wrong_arch, fake_elf(EM_AARCH64)).unwrap();
        let err = replace_appimage_file(&wrong_arch, &target, "x86_64").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&target).unwrap(), old_bytes);

        // 正确架构原地替换成功且不遗留临时文件
        let new_file = tmp.path().join("new.AppImage");
        let mut new_bytes = fake_elf(EM_X86_64);
        new_bytes.extend_from_slice(b"NEW");
        std::fs::write(&new_file, &new_bytes).unwrap();
        replace_appimage_file(&new_file, &target, "x86_64").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), new_bytes);
        let leftovers: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".termlet-update-")
            })
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn validates_and_swaps_tar_gz_directory_preserving_user_files() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("termlet-dir");
        std::fs::create_dir_all(target.join("bin")).unwrap();
        std::fs::create_dir_all(target.join("share")).unwrap();
        std::fs::create_dir_all(target.join("licenses")).unwrap();
        std::fs::write(target.join("Termlet"), fake_elf(EM_X86_64)).unwrap();
        std::fs::write(target.join("bin").join("termlet"), fake_elf(EM_X86_64)).unwrap();
        std::fs::write(target.join("install.sh"), b"old-install").unwrap();
        std::fs::write(target.join("share").join("old.desktop"), b"old").unwrap();
        std::fs::write(target.join("licenses").join("old.txt"), b"old").unwrap();
        std::fs::write(target.join("license_en.txt"), b"old-en").unwrap();
        std::fs::write(target.join("license_removed.txt"), b"remove-me").unwrap();
        std::fs::write(target.join("my-notes.txt"), b"keep-user-file").unwrap();

        let staging = tmp.path().join("stage");
        let fresh = staging.join("termlet-0.3.15-linux-x64");
        std::fs::create_dir_all(fresh.join("bin")).unwrap();
        std::fs::create_dir_all(fresh.join("share")).unwrap();
        std::fs::create_dir_all(fresh.join("licenses")).unwrap();
        let mut new_bin = fake_elf(EM_X86_64);
        new_bin.extend_from_slice(b"NEW");
        std::fs::write(fresh.join("Termlet"), &new_bin).unwrap();
        std::fs::write(fresh.join("bin").join("termlet"), &new_bin).unwrap();
        std::fs::write(fresh.join("install.sh"), b"new-install").unwrap();
        std::fs::write(fresh.join("share").join("new.desktop"), b"new").unwrap();
        std::fs::write(fresh.join("licenses").join("new.txt"), b"new").unwrap();
        std::fs::write(fresh.join("license_en.txt"), b"new-en").unwrap();

        assert_eq!(locate_extracted_tar_root(&staging).unwrap(), fresh);
        assert!(validate_extracted_tar_gz(&fresh, "x86_64").is_ok());
        assert!(validate_extracted_tar_gz(&fresh, "aarch64").is_err());

        let backup = target.join(".termlet-update-backup-test");
        swap_tar_directory(&target, &fresh, &backup).unwrap();

        assert_eq!(std::fs::read(target.join("Termlet")).unwrap(), new_bin);
        assert_eq!(
            std::fs::read(target.join("bin").join("termlet")).unwrap(),
            new_bin
        );
        assert_eq!(
            std::fs::read(target.join("install.sh")).unwrap(),
            b"new-install"
        );
        assert_eq!(
            std::fs::read(target.join("share").join("new.desktop")).unwrap(),
            b"new"
        );
        assert!(!target.join("share").join("old.desktop").exists());
        assert!(!target.join("license_removed.txt").exists());
        assert_eq!(
            std::fs::read(target.join("license_en.txt")).unwrap(),
            b"new-en"
        );
        assert_eq!(
            std::fs::read(target.join("my-notes.txt")).unwrap(),
            b"keep-user-file"
        );
        assert!(backup.join("license_removed.txt").is_file());
    }

    #[test]
    fn swap_tar_directory_rolls_back_mid_swap_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("termlet-dir");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("Termlet"), b"old-app").unwrap();
        std::fs::write(target.join("install.sh"), b"old-install").unwrap();
        std::fs::write(target.join("license_old.txt"), b"old-lic").unwrap();
        std::fs::write(target.join("user.txt"), b"keep").unwrap();

        let fresh = tmp.path().join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(fresh.join("Termlet"), b"new-app").unwrap();
        std::fs::write(fresh.join("install.sh"), b"new-install").unwrap();

        let backup = target.join(".termlet-update-backup-rollback");
        // 前 3 次移动（备份旧文件）+ 第 4 次（移入新 Termlet）成功，第 5 次（移入新 install.sh）失败：触发完整回滚
        let mut moves = 0usize;
        let err = swap_tar_directory_with(&target, &fresh, &backup, |src, dst| {
            moves += 1;
            if moves == 5 {
                return Err(io::Error::other("simulated mid-swap boom"));
            }
            std::fs::rename(src, dst)
        })
        .unwrap_err();
        assert!(err.to_string().contains("simulated mid-swap boom"));
        assert_eq!(std::fs::read(target.join("Termlet")).unwrap(), b"old-app");
        assert_eq!(
            std::fs::read(target.join("install.sh")).unwrap(),
            b"old-install"
        );
        assert_eq!(
            std::fs::read(target.join("license_old.txt")).unwrap(),
            b"old-lic"
        );
        assert_eq!(std::fs::read(target.join("user.txt")).unwrap(), b"keep");
        assert!(!backup.exists());
    }

    #[test]
    fn matches_desktop_entry_exec_line() {
        let dir = Path::new("/home/user/apps/termlet");
        let matching = "[Desktop Entry]\nName=Termlet\nExec=\"/home/user/apps/termlet/Termlet\"\n";
        let other = "[Desktop Entry]\nName=Termlet\nExec=\"/opt/termlet/Termlet\"\n";
        assert!(desktop_entry_points_to(matching, dir));
        assert!(!desktop_entry_points_to(other, dir));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_tar_gz_end_to_end_extracts_and_swaps() {
        let machine = if cfg!(target_arch = "aarch64") {
            EM_AARCH64
        } else {
            EM_X86_64
        };
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("termlet-tar");
        std::fs::create_dir_all(target.join("bin")).unwrap();
        std::fs::write(target.join("Termlet"), fake_elf(machine)).unwrap();
        std::fs::write(target.join("bin").join("termlet"), fake_elf(machine)).unwrap();
        std::fs::write(target.join("install.sh"), b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::write(target.join("user-note.txt"), b"keep-me").unwrap();

        let pack_root = tmp.path().join("pack");
        let pkg_dir = pack_root.join("termlet-2.0.0-linux");
        std::fs::create_dir_all(pkg_dir.join("bin")).unwrap();
        let mut new_bin = fake_elf(machine);
        new_bin.extend_from_slice(b"NEW_TAR");
        std::fs::write(pkg_dir.join("Termlet"), &new_bin).unwrap();
        std::fs::write(pkg_dir.join("bin").join("termlet"), &new_bin).unwrap();
        std::fs::write(pkg_dir.join("install.sh"), b"#!/bin/sh\n# v2\nexit 0\n").unwrap();

        let archive = tmp.path().join("termlet-2.0.0-linux.tar.gz");
        let status = std::process::Command::new("tar")
            .arg("-C")
            .arg(&pack_root)
            .args(["-czf"])
            .arg(&archive)
            .arg("termlet-2.0.0-linux")
            .status()
            .unwrap();
        assert!(status.success());

        let outcome = install_tar_gz(&archive, &target, false).unwrap();
        assert_eq!(outcome, InstallOutcome::Restart);
        assert_eq!(std::fs::read(target.join("Termlet")).unwrap(), new_bin);
        assert_eq!(
            std::fs::read(target.join("bin").join("termlet")).unwrap(),
            new_bin
        );
        assert_eq!(
            std::fs::read(target.join("user-note.txt")).unwrap(),
            b"keep-me"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_appimage_symlink_is_preserved_and_readonly_falls_back() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let machine = if cfg!(target_arch = "aarch64") {
            EM_AARCH64
        } else {
            EM_X86_64
        };
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("termlet-0.3.14-linux.AppImage");
        let link = tmp.path().join("Termlet.AppImage");
        let mut old_bytes = fake_elf(machine);
        old_bytes.extend_from_slice(b"OLD");
        std::fs::write(&real, &old_bytes).unwrap();
        symlink(&real, &link).unwrap();

        let fresh = tmp.path().join("downloaded.AppImage");
        let mut new_bytes = fake_elf(machine);
        new_bytes.extend_from_slice(b"NEW");
        std::fs::write(&fresh, &new_bytes).unwrap();

        let outcome = install_appimage(&fresh, &link, false).unwrap();
        assert_eq!(outcome, InstallOutcome::Restart);
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "符号链接本身保持不变"
        );
        assert_eq!(std::fs::read(&real).unwrap(), new_bytes);

        // 非 root 时验证只读目录降级为 HandedToOs
        if unsafe { libc::geteuid() } != 0 {
            let ro_dir = tmp.path().join("readonly");
            std::fs::create_dir_all(&ro_dir).unwrap();
            let ro_img = ro_dir.join("termlet.AppImage");
            std::fs::write(&ro_img, &old_bytes).unwrap();
            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let outcome = install_appimage(&fresh, &ro_img, false).unwrap();
            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(outcome, InstallOutcome::HandedToOs(fresh.clone()));
            assert_eq!(std::fs::read(&ro_img).unwrap(), old_bytes);
        }
    }

    #[test]
    fn rollback_failure_keeps_backup_directory_intact() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        let fresh = tmp.path().join("fresh");
        let backup = tmp.path().join("backup");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(target.join("Termlet"), b"old-bin").unwrap();
        std::fs::write(fresh.join("Termlet"), b"new-bin").unwrap();

        let err = swap_tar_directory_with(&target, &fresh, &backup, |src, dst| {
            if src.starts_with(&fresh) {
                // 模拟换入失败且目标位置恰好被非空目录占用，导致恢复重命名也会失败
                std::fs::create_dir_all(target.join("Termlet").join("blocker"))?;
                return Err(io::Error::other("swap boom"));
            }
            std::fs::rename(src, dst)
        })
        .unwrap_err();
        assert!(err.to_string().contains("swap boom"), "{err}");
        assert!(
            err.to_string().contains(&backup.display().to_string()),
            "错误信息应带备份路径以便找回：{err}"
        );
        assert_eq!(
            std::fs::read(backup.join("Termlet")).unwrap(),
            b"old-bin",
            "恢复失败时绝不能删除备份目录"
        );
    }
}
