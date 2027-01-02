//! 传输的安全性：远程已存在时继续不覆盖、跳过项不被自动清除、移除与继续的竞态、断线到重连之间的空档、
//! 不支持 posix-rename 时经备份替换、关闭窗口后的记录与临时文件、目录中的特殊文件。内存 SFTP 服务端。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use russh_sftp::protocol::StatusCode;

use super::memfs::{Gate, MemFs};
use super::*;
use crate::sftp::error::Side;
use crate::sftp::names::PART_SUFFIX;
use crate::sftp::{
    Direction, DownloadRequest, ManagerOptions, ResumeOptions, SftpError, UploadRequest,
    WriteTextRequest,
};

fn up(local: &std::path::Path, overwrite: bool) -> UploadRequest {
    UploadRequest {
        local_paths: vec![local.to_path_buf()],
        remote_dir: "/".into(),
        overwrite,
    }
}

fn remote_names(fs: &MemFs, dir: &str, sub: &str) -> Vec<String> {
    fs.names(dir)
        .into_iter()
        .filter(|n| n.contains(sub))
        .collect()
}

// 没有同意覆盖时上传到已有的文件因"已存在"失败：直接"继续"仍以"已存在"失败、远程不变；确认覆盖后继续才替换。
#[test]
fn resume_after_path_exists() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.put("/a.txt", b"remote");
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("a.txt");
        std::fs::write(&local, "local content").unwrap();
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let id = views[0].id.clone();
        let exists = |v: &TransferView| {
            v.state == TransferState::Failed
                && matches!(
                    v.error,
                    Some(SftpError::AlreadyExists {
                        side: Side::Remote,
                        ..
                    })
                )
        };
        let v = wait_finished(&m, &id).await;
        assert!(exists(&v), "远程已存在时应失败为已存在：{v:?}");
        m.resume(&id, ResumeOptions::default()).unwrap();
        let v = wait_finished(&m, &id).await;
        assert!(exists(&v), "没有同意覆盖时继续仍应失败：{v:?}");
        assert_eq!(fs.read("/a.txt").unwrap(), b"remote");
        m.resume(
            &id,
            ResumeOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(wait_finished(&m, &id).await.state, TransferState::Done);
        assert_eq!(fs.read("/a.txt").unwrap(), b"local content");
        m.close_all().await;
    });
}

// 目录同理：继续时不合并进已有的目录、不覆盖其中的同名文件。
#[test]
fn resume_after_path_exists_dir() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.mkdir("/d");
        fs.put("/d/f.txt", b"remote");
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("d");
        std::fs::create_dir(&local).unwrap();
        std::fs::write(local.join("f.txt"), "local").unwrap();
        std::fs::write(local.join("g.txt"), "new").unwrap();
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let id = views[0].id.clone();
        wait_finished(&m, &id).await;
        m.resume(&id, ResumeOptions::default()).unwrap();
        let v = wait_finished(&m, &id).await;
        assert!(
            v.state == TransferState::Failed
                && matches!(v.error, Some(SftpError::AlreadyExists { .. })),
            "没有同意覆盖时继续仍应失败：{v:?}"
        );
        assert_eq!(fs.read("/d/f.txt").unwrap(), b"remote");
        assert!(!fs.exists("/d/g.txt"), "不应合并进已有的目录");
        m.close_all().await;
    });
}

// 自动清除打开时，有跳过项的记录（成功完成但少了一些项）保留，不随成功的记录一起移除。
#[test]
fn auto_clear_keeps_skipped() {
    block_on(async {
        let m = SftpManager::new(ManagerOptions {
            auto_clear: Some(Arc::new(|| true)),
            auto_clear_delay: Duration::from_millis(20),
            ..options()
        });
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.mkdir("/d");
        fs.put("/d/a.txt", b"a");
        fs.put("/d/b.txt", b"b");
        fs.put("/ok.txt", b"ok");
        fs.deny_read("/d/b.txt", true);
        let out = tempfile::tempdir().unwrap();
        let views = m
            .download(
                &s,
                DownloadRequest {
                    remote_paths: vec!["/d".into(), "/ok.txt".into()],
                    local_dir: out.path().to_path_buf(),
                },
            )
            .await
            .unwrap();
        wait_until_async("只保留有跳过项的记录", || {
            let list = m.transfers(None);
            list.len() == 1 && list[0].id == views[0].id && list[0].skipped == 1
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(ids_of(&m), [views[0].id.clone()]);
        m.close_all().await;
    });
}

// "移除"与"继续"同时发生：记录已被移除后不能再继续（不在列表中却在后台运行）。
#[test]
fn requeue_after_removed() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.put("/a.bin", b"data");
        fs.fail_read(Some(0));
        let out = tempfile::tempdir().unwrap();
        let views = m
            .download(
                &s,
                DownloadRequest {
                    remote_paths: vec!["/a.bin".into()],
                    local_dir: out.path().to_path_buf(),
                },
            )
            .await
            .unwrap();
        let id = views[0].id.clone();
        wait_finished(&m, &id).await;
        let t = m.0.find(&id).unwrap();
        let n = m
            .clear(crate::sftp::ClearFilter {
                id: Some(id.clone()),
                ..Default::default()
            })
            .await;
        assert_eq!(n, 1);
        assert_eq!(t.requeue(&s, false), Err(SftpError::TransferNotFound));
        assert_eq!(
            m.resume(&id, ResumeOptions::default()),
            Err(SftpError::TransferNotFound)
        );
        m.close_all().await;
    });
}

// 传输因断线失败时，等会话标记为正在重连再记下失败：期间读到的不会是没有"等待重连"的失败
// （界面据此不把马上会自动继续的任务算作失败）。
#[test]
fn failure_waits_for_reconnecting() {
    block_on(async {
        let m = SftpManager::new(ManagerOptions {
            lost_wait: Duration::from_secs(2),
            reconnect_base: Duration::from_secs(3600),
            ..options()
        });
        let fs = MemFs::new();
        let s = open_mem_redial(&m, &fs, "w1", true).await;
        let t =
            m.0.add_transfer(
                &s,
                Direction::Upload,
                "a".into(),
                PathBuf::new(),
                "/a".into(),
                false,
                false,
            )
            .await;
        *t.test_work.lock().unwrap() = Some(Box::new(|_| {
            Box::pin(async { Err(SftpError::Disconnected) })
        }));
        m.0.spawn_run(&s, &t, false);
        tokio::time::sleep(Duration::from_millis(100)).await;
        for v in m.transfers(Some("w1")) {
            assert_ne!(
                v.state,
                TransferState::Failed,
                "会话还没标记为正在重连时不应读到失败：{v:?}"
            );
        }
        // 与连接断开时相同：标记为正在重连
        s.mark_reconnecting(1);
        let v = wait_view(&m, &t.id, |v| {
            v.state.is_finished() || v.state == TransferState::WaitingReconnect
        })
        .await;
        assert_eq!(v.state, TransferState::WaitingReconnect, "{v:?}");
        assert!(v.state.is_pending());
        m.close_all().await;
    });
}

// 服务器不支持 posix-rename 时上传经备份替换原文件：临时文件意外消失（改名失败）时原文件不丢、不残留备份，可以继续。
#[test]
fn upload_rename_fallback_keeps_original() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.put("/conf.txt", b"old");
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("conf.txt");
        std::fs::write(&local, "new content").unwrap();
        fs.fail_rename(Some(StatusCode::OpUnsupported), None);
        fs.on_rename(Some(Box::new(|from, _| {
            from.ends_with(PART_SUFFIX)
                .then_some(StatusCode::NoSuchFile)
        })));
        let views = m.upload(&s, up(&local, true)).await.unwrap();
        let failed = wait_finished(&m, &views[0].id).await;
        assert!(
            failed.state == TransferState::Failed && failed.resumable,
            "{failed:?}"
        );
        assert_eq!(fs.read("/conf.txt").unwrap(), b"old");
        assert!(remote_names(&fs, "/", ".bak").is_empty(), "不应残留备份");
        fs.on_rename(None);
        m.resume(&failed.id, ResumeOptions::default()).unwrap();
        assert_eq!(
            wait_finished(&m, &failed.id).await.state,
            TransferState::Done
        );
        assert_eq!(fs.read("/conf.txt").unwrap(), b"new content");
        assert!(
            remote_names(&fs, "/", ".termlet-").is_empty(),
            "不应残留临时文件或备份"
        );
        m.close_all().await;
    });
}

// 编辑器保存时服务器不支持 posix-rename：改名失败时原文件恢复、临时文件删除；连备份都改不回时，原文件在备份中、
// 新内容在临时文件中，都保留，错误中带上它们的路径。
#[test]
fn write_text_rename_fallback_keeps_original() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.put("/conf.txt", b"old");
        fs.fail_rename(Some(StatusCode::OpUnsupported), None);
        fs.on_rename(Some(Box::new(|from, _| {
            from.ends_with(".tmp")
                .then_some(StatusCode::PermissionDenied)
        })));
        let request = WriteTextRequest {
            path: "/conf.txt".into(),
            content: "new".into(),
            ..Default::default()
        };
        assert!(
            s.write_text(&request).await.is_err(),
            "改名失败时保存应失败"
        );
        assert_eq!(fs.read("/conf.txt").unwrap(), b"old");
        assert!(
            remote_names(&fs, "/", ".termlet-").is_empty(),
            "原文件已恢复时不应残留"
        );

        fs.on_rename(Some(Box::new(|from, _| {
            (from.ends_with(".tmp") || from.ends_with(".bak"))
                .then_some(StatusCode::PermissionDenied)
        })));
        let error = s.write_text(&request).await.unwrap_err().to_string();
        let tmp = remote_names(&fs, "/", ".tmp");
        let bak = remote_names(&fs, "/", ".bak");
        assert!(
            tmp.len() == 1 && bak.len() == 1 && error.contains(&tmp[0]) && error.contains(&bak[0]),
            "备份改不回时应保留临时文件与备份并在错误中说明：{error} {tmp:?} {bak:?}"
        );
        assert_eq!(fs.read(&format!("/{}", bak[0])).unwrap(), b"old");
        assert_eq!(fs.read(&format!("/{}", tmp[0])).unwrap(), b"new");
        m.close_all().await;
    });
}

// 文件名接近 255 字节时编辑器照样能保存（临时文件改用短名称）
#[test]
fn write_text_with_long_name() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let name = format!("/{}.conf", "长".repeat(80));
        fs.put(&name, b"old");
        let request = WriteTextRequest {
            path: name.clone(),
            content: "new".into(),
            ..Default::default()
        };
        s.write_text(&request).await.unwrap();
        assert_eq!(fs.read(&name).unwrap(), b"new");
        assert!(remote_names(&fs, "/", ".tmp").is_empty());
        m.close_all().await;
    });
}

// 继续后在排队时会话被关闭（关闭了文件管理 Tab）：上次失败留下的远程临时文件趁连接还在时删除。
#[test]
fn close_session_removes_queued_part() {
    block_on(async {
        let m = SftpManager::new(ManagerOptions {
            per_session: 1,
            ..options()
        });
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let data = random_bytes(1 << 20);
        let tmp = tempfile::tempdir().unwrap();
        let big = tmp.path().join("big.bin");
        std::fs::write(&big, &data).unwrap();
        fs.fail_write(256 << 10);
        let views = m.upload(&s, up(&big, false)).await.unwrap();
        let failed = wait_finished(&m, &views[0].id).await;
        assert!(failed.state == TransferState::Failed && remote_parts(&fs, "/").len() == 1);

        // 占住唯一的传输位置，再继续失败的任务（排队）
        let hold = fs.hold_next_write();
        let small = tmp.path().join("small.bin");
        std::fs::write(&small, &data[..1024]).unwrap();
        m.upload(&s, up(&small, false)).await.unwrap();
        wait_until_async("small 的临时文件出现", || {
            fs.exists("/small.bin.termlet-part")
        })
        .await;
        m.resume(&failed.id, ResumeOptions::default()).unwrap();
        let release = hold.clone();
        crate::runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            release.release();
        });
        m.close(s.id()).await.unwrap();
        let v = wait_finished(&m, &failed.id).await;
        assert_eq!(
            v.state,
            TransferState::Canceled,
            "会话关闭后应为已取消：{v:?}"
        );
        assert!(
            remote_parts(&fs, "/").is_empty(),
            "排队中被取消的任务的临时文件应已删除：{:?}",
            fs.names("/")
        );
        m.close_all().await;
    });
}

// 关闭窗口时超过等待时间仍没结束的任务：结束后随即删除记录，不会永久留在列表中。
#[test]
fn close_owner_drops_late_transfer() {
    block_on(async {
        let m = SftpManager::new(ManagerOptions {
            cleanup_wait: Duration::from_millis(50),
            ..options()
        });
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let t =
            m.0.add_transfer(
                &s,
                Direction::Upload,
                "late".into(),
                PathBuf::new(),
                "/late".into(),
                false,
                false,
            )
            .await;
        let release = Gate::default();
        let gate = release.clone();
        // 连接没有响应：取消后也要过一会儿才结束
        *t.test_work.lock().unwrap() = Some(Box::new(move |_| {
            Box::pin(async move {
                gate.wait_open().await;
                Err(SftpError::Canceled)
            })
        }));
        m.0.spawn_run(&s, &t, false);
        wait_states(&m, &[TransferState::Running]).await;
        m.close_owner(Some("w1")).await;
        assert_eq!(
            ids_of(&m),
            std::slice::from_ref(&t.id),
            "还没结束的任务此时还在"
        );
        release.release();
        wait_until_async("窗口关闭后才结束的任务应随即删除", || {
            ids_of(&m).is_empty()
        })
        .await;
        m.close_all().await;
    });
}

// 目录下载中的符号链接不传输，计入跳过（类型不支持）。
#[test]
fn download_directory_skips_symlink() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.mkdir("/d");
        fs.put("/d/a.txt", b"a");
        fs.symlink("/d/a.txt", "/d/link");
        let out = tempfile::tempdir().unwrap();
        let views = m
            .download(
                &s,
                DownloadRequest {
                    remote_paths: vec!["/d".into()],
                    local_dir: out.path().to_path_buf(),
                },
            )
            .await
            .unwrap();
        let v = wait_finished(&m, &views[0].id).await;
        assert!(
            v.state == TransferState::Done
                && v.skipped == 1
                && v.skipped_special == 1
                && v.skipped_paths == ["/d/link"]
                && (v.files, v.files_done) == (1, 1),
            "符号链接应计入跳过（类型不支持）：{v:?}"
        );
        m.close_all().await;
    });
}

// 目录上传中的链接（Windows 上是目录联接）同样计入跳过。
#[test]
fn upload_directory_skips_link() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let root = tempfile::tempdir().unwrap();
        let local = root.path().join("d");
        std::fs::create_dir(&local).unwrap();
        std::fs::write(local.join("a.txt"), "a").unwrap();
        let target = root.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        link_dir(&target, &local.join("link"));
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let v = wait_finished(&m, &views[0].id).await;
        assert!(
            v.state == TransferState::Done
                && v.skipped == 1
                && v.skipped_special == 1
                && v.files_done == 1,
            "链接应计入跳过（类型不支持）：{v:?}"
        );
        assert_eq!(fs.read("/d/a.txt").unwrap(), b"a");
        m.close_all().await;
    });
}

// 断线后自动重连（内存服务端断开全部连接）：会话 ID 不变，期间失败的传输重连后从中断处继续，最后内容完整；
// 状态依次报告为正在重连、已连接；这一批只结束一次。
#[test]
fn auto_reconnect_resumes_mem() {
    block_on(async {
        let m = SftpManager::new(ManagerOptions {
            reconnect_base: Duration::from_millis(50),
            ..options()
        });
        let events = m.events();
        let fs = MemFs::new();
        let s = open_mem_redial(&m, &fs, "w1", false).await;
        let mut states = s.watch_state();
        let data = random_bytes(2 << 20);
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("big.bin");
        std::fs::write(&local, &data).unwrap();
        let hold = fs.hold_next_write();
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        wait_until_async("临时文件出现", || fs.exists("/big.bin.termlet-part")).await;
        let saw_reconnecting = Arc::new(AtomicBool::new(false));
        let watcher = {
            let saw = saw_reconnecting.clone();
            crate::runtime::spawn(async move {
                while states.changed().await.is_ok() {
                    if matches!(
                        *states.borrow(),
                        crate::sftp::SessionState::Reconnecting { .. }
                    ) {
                        saw.store(true, Ordering::SeqCst);
                    }
                }
            })
        };
        fs.drop_connections();
        let v = wait_finished(&m, &views[0].id).await;
        assert!(
            v.state == TransferState::Done && v.session == *s.id() && v.resumed == 1,
            "重连后应继续传完：{v:?}"
        );
        assert_eq!(fs.read("/big.bin").unwrap(), data);
        assert!(saw_reconnecting.load(Ordering::SeqCst), "应报告正在重连");
        assert_eq!(s.state(), crate::sftp::SessionState::Connected);
        assert!(m.session(s.id()).is_some(), "重连后会话 ID 不变");
        hold.release();
        // 这一批（含断线、自动继续）只结束一次，结果是上传成功
        let report = loop {
            match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
                Ok(Ok(crate::sftp::SftpEvent::BatchEnded(report))) => break report,
                Ok(Ok(_)) => continue,
                other => panic!("没有收到一批结束：{other:?}"),
            }
        };
        assert_eq!(
            (report.summary.uploaded, report.summary.failed),
            (1, 0),
            "{report:?}"
        );
        watcher.abort();
        m.close_all().await;
    });
}

/// 构造一个仅用于直调底层上传/下载函数的独立传输任务。
fn raw_transfer(
    direction: Direction,
    local: PathBuf,
    remote: &str,
    overwrite: bool,
) -> Arc<crate::sftp::transfer::Transfer> {
    Arc::new(crate::sftp::transfer::Transfer::new(
        None,
        direction,
        crate::sftp::session::SessionId::new(),
        "h1".into(),
        "w1".into(),
        local
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        local,
        remote.into(),
        false,
        overwrite,
        0,
    ))
}

// FT-02：SFTP 上传提前 EOF（源文件被截短）或变长时拒绝提交，保留远端旧文件，不发布残缺文件；
// 非零续传偏移按绝对结束位置核对；正常空文件与完整续传照常通过；恢复源后重试能完整传完。
#[test]
fn upload_rejects_length_mismatch_and_recovers_on_retry() {
    use crate::sftp::cancel::Cancel;
    use crate::sftp::transfer::{PartPath, Partial, upload};

    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let client_arc = s.client();
        let client = client_arc.as_ref();
        let tmp = tempfile::tempdir().unwrap();

        // 1. 取元数据（8192 字节）后本地文件被截短到 3072 字节：应失败，旧远端文件不变
        let local = tmp.path().join("short.bin");
        let full = random_bytes(8192);
        std::fs::write(&local, &full).unwrap();
        let stale_meta = std::fs::metadata(&local).unwrap();
        std::fs::write(&local, &full[..3072]).unwrap();
        fs.put("/target.bin", b"OLD-REMOTE");

        let t = raw_transfer(Direction::Upload, local.clone(), "/target.bin", true);
        let err = upload::upload_file(
            None,
            client,
            &t,
            &Cancel::new(),
            &local,
            "/target.bin",
            &stale_meta,
            false,
        )
        .await
        .unwrap_err()
        .into_inner();
        match &err {
            SftpError::Failed {
                side: Side::Local,
                path,
                message,
            } => {
                assert!(path.contains("short.bin"), "{err:?}");
                assert!(
                    message.contains("3072") && message.contains("8192"),
                    "{err:?}"
                );
            }
            other => panic!("期望本机侧长度错误，实际：{other:?}"),
        }
        assert_eq!(fs.read("/target.bin").unwrap(), b"OLD-REMOTE");
        let part_state = t.lock().part.clone().expect("保留临时文件供调用方清理");
        assert_eq!(part_state.safe, 0, "不得把 safe 提升到旧长度");
        if let Some(p) = part_state.remote_part() {
            let _ = client.remove(p).await;
        }

        // 2. 远端原本不存在时，截短上传不得发布正式文件
        let t_new = raw_transfer(Direction::Upload, local.clone(), "/absent.bin", true);
        assert!(
            upload::upload_file(
                None,
                client,
                &t_new,
                &Cancel::new(),
                &local,
                "/absent.bin",
                &stale_meta,
                false,
            )
            .await
            .is_err()
        );
        assert!(!fs.exists("/absent.bin"), "不得发布残缺正式文件");
        let p = t_new
            .lock()
            .part
            .as_ref()
            .and_then(|p| p.remote_part().map(str::to_string));
        if let Some(p) = p {
            let _ = client.remove(&p).await;
        }

        // 3. 源文件在取元数据后变长：拒绝提交，旧远端文件不变
        std::fs::write(&local, random_bytes(10240)).unwrap();
        let t_grow = raw_transfer(Direction::Upload, local.clone(), "/target.bin", true);
        let err = upload::upload_file(
            None,
            client,
            &t_grow,
            &Cancel::new(),
            &local,
            "/target.bin",
            &stale_meta,
            false,
        )
        .await
        .unwrap_err()
        .into_inner();
        assert!(
            matches!(err, SftpError::Failed { side: Side::Local, ref message, .. } if message.contains("10240") && message.contains("8192")),
            "{err:?}"
        );
        assert_eq!(fs.read("/target.bin").unwrap(), b"OLD-REMOTE");
        let p = t_grow
            .lock()
            .part
            .as_ref()
            .and_then(|p| p.remote_part().map(str::to_string));
        if let Some(p) = p {
            let _ = client.remove(&p).await;
        }

        // 4. 非零续传偏移：预期 8192、起点 2048，实际截短到 3072（只再写 1024）应按绝对结束位置 3072 失败
        std::fs::write(&local, &full[..3072]).unwrap();
        let part_name = "/target.bin.termlet-part";
        fs.put(part_name, &full[..2048]);
        let t_off = raw_transfer(Direction::Upload, local.clone(), "/target.bin", true);
        t_off.set_part(Some(Partial {
            local: local.clone(),
            remote: "/target.bin".into(),
            part: PartPath::Remote(part_name.into()),
            size: 8192,
            mtime: upload::local_mtime(&stale_meta),
            safe: 2048,
            file: None,
        }));
        let err = upload::upload_file(
            None,
            client,
            &t_off,
            &Cancel::new(),
            &local,
            "/target.bin",
            &stale_meta,
            true,
        )
        .await
        .unwrap_err()
        .into_inner();
        assert!(
            matches!(err, SftpError::Failed { side: Side::Local, ref message, .. } if message.contains("3072") && message.contains("8192")),
            "不应二次叠加起点：{err:?}"
        );
        assert_eq!(fs.read("/target.bin").unwrap(), b"OLD-REMOTE");
        assert_eq!(t_off.lock().part.as_ref().unwrap().safe, 0);

        // 对照：恢复到完整 8192 字节，从 2048 续传余下 6144 字节应成功
        std::fs::write(&local, &full).unwrap();
        fs.put(part_name, &full[..2048]);
        t_off.set_safe(2048);
        upload::upload_file(
            None,
            client,
            &t_off,
            &Cancel::new(),
            &local,
            "/target.bin",
            &stale_meta,
            true,
        )
        .await
        .unwrap();
        assert_eq!(fs.read("/target.bin").unwrap(), full);

        // 5. 正常空文件：长度为 0 时应正常成功
        let empty = tmp.path().join("empty.bin");
        std::fs::write(&empty, b"").unwrap();
        let empty_meta = std::fs::metadata(&empty).unwrap();
        let t_empty = raw_transfer(Direction::Upload, empty.clone(), "/empty.bin", true);
        upload::upload_file(
            None,
            client,
            &t_empty,
            &Cancel::new(),
            &empty,
            "/empty.bin",
            &empty_meta,
            false,
        )
        .await
        .unwrap();
        assert_eq!(fs.read("/empty.bin").unwrap(), b"");

        // 6. 经任务管理器完整流程：上传 4 MiB 文件（超过读写流水线缓冲）中途截短到 2 MiB -> 失败且旧远端保留；
        //    恢复完整文件后重试（即使保持原 mtime）-> 从头重传成功。
        let big_path = tmp.path().join("big-trunc.bin");
        let big_data = random_bytes(4 * 1024 * 1024);
        std::fs::write(&big_path, &big_data).unwrap();
        let orig_mtime = std::fs::metadata(&big_path).unwrap().modified().unwrap();
        fs.put("/big-trunc.bin", b"KEEP-OLD");
        let hold = fs.hold_next_write();
        let views = m.upload(&s, up(&big_path, true)).await.unwrap();
        let id = views[0].id.clone();
        hold.wait_entered().await;
        // 截短文件让后续读块提前 EOF
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(&big_path)
            .unwrap();
        f.set_len(2 * 1024 * 1024).unwrap();
        drop(f);
        hold.release();
        let failed = wait_finished(&m, &id).await;
        assert_eq!(failed.state, TransferState::Failed, "{failed:?}");
        assert_eq!(fs.read("/big-trunc.bin").unwrap(), b"KEEP-OLD");

        // 恢复原文件并还原 mtime 后重试
        let restored = random_bytes(4 * 1024 * 1024);
        std::fs::write(&big_path, &restored).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&big_path)
            .unwrap()
            .set_modified(orig_mtime)
            .unwrap();
        m.resume(&id, ResumeOptions::default()).unwrap();
        let ok = wait_finished(&m, &id).await;
        assert_eq!(ok.state, TransferState::Done, "{ok:?}");
        assert_eq!(fs.read("/big-trunc.bin").unwrap(), restored);

        m.close_all().await;
    });
}

// FT-03：SFTP 下载提前 EOF 时拒绝提交，覆盖模式保留本地旧文件、另存模式不发布短文件；
// 非零续传偏移、空文件、未知长度、活跃增长文件、受限短块及恢复后重试全部符合预期。
#[test]
fn download_rejects_short_read_and_handles_edge_cases() {
    use russh_sftp::protocol::FileAttributes;

    use crate::sftp::cancel::Cancel;
    use crate::sftp::client::size_attrs;
    use crate::sftp::names::local_part;
    use crate::sftp::os::file_id_of;
    use crate::sftp::transfer::download::{self, Source};
    use crate::sftp::transfer::{PartPath, Partial};

    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let s2 = open_mem(&m, &fs, "w2").await;
        let client_arc = s.client();
        let client = client_arc.as_ref();
        let tmp = tempfile::tempdir().unwrap();

        // 1. 覆盖模式（模拟 CLI / MCP / 批量）：取 8192 字节属性后远端截短到 3072 字节 -> 失败，旧本地不变，无残留临时文件
        let full = random_bytes(8192);
        fs.put("/r.bin", &full);
        let stale_attrs = client.stat("/r.bin").await.unwrap();
        s2.client()
            .setstat("/r.bin", size_attrs(3072))
            .await
            .unwrap();
        let local = tmp.path().join("r.bin");
        std::fs::write(&local, b"OLD-LOCAL").unwrap();

        let t = raw_transfer(Direction::Download, local.clone(), "/r.bin", true);
        let err = download::download_from(
            Source::Sftp(client),
            &t,
            &Cancel::new(),
            "/r.bin",
            &local,
            &stale_attrs,
            false,
        )
        .await
        .unwrap_err()
        .into_inner();
        match &err {
            SftpError::Failed {
                side: Side::Remote,
                path,
                message,
            } => {
                assert_eq!(path, "/r.bin");
                assert!(
                    message.contains("3072") && message.contains("8192"),
                    "{err:?}"
                );
            }
            other => panic!("期望远端侧长度错误，实际：{other:?}"),
        }
        assert_eq!(std::fs::read(&local).unwrap(), b"OLD-LOCAL");
        let leaked: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(PART_SUFFIX))
            .collect();
        assert!(leaked.is_empty(), "不应残留临时文件：{leaked:?}");

        // 2. 非零续传偏移：预期 8192、起点 2048，远端只剩 3072 -> 按绝对结束位置 3072 失败
        let local_res = tmp.path().join("res.bin");
        std::fs::write(&local_res, b"OLD-RES").unwrap();
        let part_path = local_part(&local_res);
        std::fs::write(&part_path, &full[..2048]).unwrap();
        let id = file_id_of(&std::fs::File::open(&part_path).unwrap());
        let t_off = raw_transfer(Direction::Download, local_res.clone(), "/r.bin", false);
        t_off.lock().target = Some(local_res.clone());
        t_off.set_part(Some(Partial {
            local: local_res.clone(),
            remote: "/r.bin".into(),
            part: PartPath::Local(part_path.clone()),
            size: 8192,
            mtime: stale_attrs.mtime.unwrap_or(0) as i64,
            safe: 2048,
            file: id,
        }));
        let err = download::download_from(
            Source::Sftp(client),
            &t_off,
            &Cancel::new(),
            "/r.bin",
            &local_res,
            &stale_attrs,
            true,
        )
        .await
        .unwrap_err()
        .into_inner();
        assert!(
            matches!(err, SftpError::Failed { side: Side::Remote, ref message, .. } if message.contains("3072") && message.contains("8192")),
            "{err:?}"
        );
        assert_eq!(std::fs::read(&local_res).unwrap(), b"OLD-RES");
        assert!(!part_path.exists(), "失效的本机临时文件应被清理");

        // 对照：恢复远端为 8192 字节，从 2048 续传余下 6144 字节应成功（覆盖模式）
        fs.put("/r.bin", &full);
        let ok_attrs = client.stat("/r.bin").await.unwrap();
        std::fs::write(&part_path, &full[..2048]).unwrap();
        let id2 = file_id_of(&std::fs::File::open(&part_path).unwrap());
        let t_ok = raw_transfer(Direction::Download, local_res.clone(), "/r.bin", true);
        t_ok.set_part(Some(Partial {
            local: local_res.clone(),
            remote: "/r.bin".into(),
            part: PartPath::Local(part_path.clone()),
            size: 8192,
            mtime: ok_attrs.mtime.unwrap_or(0) as i64,
            safe: 2048,
            file: id2,
        }));
        download::download_from(
            Source::Sftp(client),
            &t_ok,
            &Cancel::new(),
            "/r.bin",
            &local_res,
            &ok_attrs,
            true,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&local_res).unwrap(), full);

        // 3. 正向对照：正常空文件、大小缺失但有数据、增长中的日志文件、受限短块补齐
        fs.put("/zero.bin", b"");
        let zero_attrs = client.stat("/zero.bin").await.unwrap();
        let zero_local = tmp.path().join("zero.bin");
        let t_zero = raw_transfer(Direction::Download, zero_local.clone(), "/zero.bin", true);
        download::download_from(
            Source::Sftp(client),
            &t_zero,
            &Cancel::new(),
            "/zero.bin",
            &zero_local,
            &zero_attrs,
            false,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&zero_local).unwrap(), b"");

        let unknown_data = random_bytes(4096);
        fs.put("/unknown.bin", &unknown_data);
        let mut unknown_attrs = client.stat("/unknown.bin").await.unwrap();
        unknown_attrs.size = None;
        let unknown_local = tmp.path().join("unknown.bin");
        let t_unk = raw_transfer(
            Direction::Download,
            unknown_local.clone(),
            "/unknown.bin",
            true,
        );
        download::download_from(
            Source::Sftp(client),
            &t_unk,
            &Cancel::new(),
            "/unknown.bin",
            &unknown_local,
            &unknown_attrs,
            false,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&unknown_local).unwrap(), unknown_data);

        let grown_data = random_bytes(5000);
        fs.put("/growing.log", &grown_data);
        let grown_attrs = FileAttributes {
            size: Some(4096),
            ..client.stat("/growing.log").await.unwrap()
        };
        let grown_local = tmp.path().join("growing.log");
        let t_grow = raw_transfer(
            Direction::Download,
            grown_local.clone(),
            "/growing.log",
            true,
        );
        download::download_from(
            Source::Sftp(client),
            &t_grow,
            &Cancel::new(),
            "/growing.log",
            &grown_local,
            &grown_attrs,
            false,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&grown_local).unwrap(), grown_data);

        fs.cap_reads(Some(512));
        let cap_local = tmp.path().join("capped.bin");
        let t_cap = raw_transfer(Direction::Download, cap_local.clone(), "/r.bin", true);
        download::download_from(
            Source::Sftp(client),
            &t_cap,
            &Cancel::new(),
            "/r.bin",
            &cap_local,
            &ok_attrs,
            false,
        )
        .await
        .unwrap();
        fs.cap_reads(None);
        assert_eq!(std::fs::read(&cap_local).unwrap(), full);

        // 4. 经任务管理器（桌面非覆盖另存模式）注入读前截短：不发布原名或编号短文件；恢复后重试完整下载
        let desk_dir = tempfile::tempdir().unwrap();
        let live_data = random_bytes(8192);
        fs.put("/live.bin", &live_data);
        let hold = fs.hold_next_read();
        let views = m
            .download(
                &s,
                DownloadRequest {
                    remote_paths: vec!["/live.bin".into()],
                    local_dir: desk_dir.path().to_path_buf(),
                },
            )
            .await
            .unwrap();
        let dl_id = views[0].id.clone();
        hold.wait_entered().await;
        // 通过另一会话原地截短同一文件节点，再放行读取
        s2.client()
            .setstat("/live.bin", size_attrs(3072))
            .await
            .unwrap();
        hold.release();
        let failed = wait_finished(&m, &dl_id).await;
        assert_eq!(failed.state, TransferState::Failed, "{failed:?}");
        let entries: Vec<_> = std::fs::read_dir(desk_dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            entries.is_empty(),
            "桌面模式截短失败不得发布正式或编号短文件，也不应残留临时文件：{entries:?}"
        );

        // 恢复远端文件后重试下载：完整落盘
        fs.put("/live.bin", &live_data);
        m.resume(&dl_id, ResumeOptions::default()).unwrap();
        let ok = wait_finished(&m, &dl_id).await;
        assert_eq!(ok.state, TransferState::Done, "{ok:?}");
        assert_eq!(
            std::fs::read(desk_dir.path().join("live.bin")).unwrap(),
            live_data
        );

        m.close_all().await;
    });
}

// 单文件接口（CLI / MCP / 批量任务复用 put_with 与 get_with）：提前 EOF 失败时保留原有目标并删掉一次性临时文件。
#[test]
fn single_put_and_get_clean_temp_on_short_read() {
    use crate::sftp::backend::Backend;
    use crate::sftp::cancel::Cancel;
    use crate::sftp::client::size_attrs;
    use crate::sftp::single;

    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let s2 = open_mem(&m, &fs, "w2").await;
        let backend = Backend::Sftp(s.client());
        let tmp = tempfile::tempdir().unwrap();

        // put_with：取 8192 字节元数据后截短到 3072 -> 失败、远端旧文件不变、远程临时文件已清理
        let local_up = tmp.path().join("cli-up.bin");
        let full = random_bytes(8192);
        std::fs::write(&local_up, &full).unwrap();
        let stale_meta = std::fs::metadata(&local_up).unwrap();
        std::fs::write(&local_up, &full[..3072]).unwrap();
        fs.put("/cli-up.bin", b"OLD-REMOTE");
        let err = single::put_with(
            &backend,
            &local_up,
            "/cli-up.bin",
            &stale_meta,
            &Cancel::new(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, SftpError::Failed { side: Side::Local, ref message, .. } if message.contains("3072") && message.contains("8192")),
            "{err:?}"
        );
        assert_eq!(fs.read("/cli-up.bin").unwrap(), b"OLD-REMOTE");
        assert!(
            remote_names(&fs, "/", PART_SUFFIX).is_empty(),
            "put_with 失败后应删掉远程临时文件"
        );

        // get_with：读被挂起后远端原地截短 -> 失败、本机旧文件不变、本机临时文件已清理
        fs.put("/cli-dl.bin", &full);
        let local_dl = tmp.path().join("cli-dl.bin");
        std::fs::write(&local_dl, b"OLD-LOCAL").unwrap();
        let hold = fs.hold_next_read();
        let backend_dl = backend.clone();
        let dl_path = local_dl.clone();
        let task = crate::runtime::spawn(async move {
            single::get_with(&backend_dl, "/cli-dl.bin", &dl_path, &Cancel::new()).await
        });
        hold.wait_entered().await;
        s2.client()
            .setstat("/cli-dl.bin", size_attrs(3072))
            .await
            .unwrap();
        hold.release();
        let err = task.await.unwrap().unwrap_err();
        assert!(
            matches!(err, SftpError::Failed { side: Side::Remote, ref message, .. } if message.contains("3072") && message.contains("8192")),
            "{err:?}"
        );
        assert_eq!(std::fs::read(&local_dl).unwrap(), b"OLD-LOCAL");
        let leaked: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(PART_SUFFIX))
            .collect();
        assert!(
            leaked.is_empty(),
            "get_with 失败后应删掉本机临时文件：{leaked:?}"
        );

        m.close_all().await;
    });
}

// FT-01 复现 A（A01）：未授权上传（overwrite=false）通过初始检查后，传输期间远端被并发创建同名文件：
// 最终提交拒绝替换，保留他人内容并返回 AlreadyExists；未授权重试仍冲突；明确授权后完整写入。
#[test]
fn unauthorized_upload_rejects_concurrent_creation() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("same.bin");
        let a = random_bytes(256 << 10);
        std::fs::write(&local, &a).unwrap();

        let hold = fs.hold_next_write();
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let id = views[0].id.clone();
        hold.wait_entered().await;
        // 首次冲突检查已通过，此时远端出现另一方创建的同名文件
        fs.put("/same.bin", b"created-by-B");
        hold.release();

        let v = wait_finished(&m, &id).await;
        assert!(
            v.state == TransferState::Failed
                && matches!(
                    v.error,
                    Some(SftpError::AlreadyExists {
                        side: Side::Remote,
                        ..
                    })
                ),
            "未授权上传应因并发创建返回冲突：{v:?}"
        );
        assert_eq!(fs.read("/same.bin").unwrap(), b"created-by-B");

        // 不授权直接再试：仍应冲突、仍保留 B
        m.resume(&id, ResumeOptions::default()).unwrap();
        let v2 = wait_finished(&m, &id).await;
        assert!(
            v2.state == TransferState::Failed
                && matches!(
                    v2.error,
                    Some(SftpError::AlreadyExists {
                        side: Side::Remote,
                        ..
                    })
                ),
            "不授权重试仍应冲突：{v2:?}"
        );
        assert_eq!(fs.read("/same.bin").unwrap(), b"created-by-B");

        // 明确授权覆盖后继续：应完整写入 A 并清掉临时文件
        m.resume(
            &id,
            ResumeOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        let v3 = wait_finished(&m, &id).await;
        assert_eq!(v3.state, TransferState::Done, "{v3:?}");
        assert_eq!(fs.read("/same.bin").unwrap(), a);
        assert!(remote_names(&fs, "/", PART_SUFFIX).is_empty());
        m.close_all().await;
    });
}

// FT-01 复现 B（A02）：未授权上传中途断线，重连返回新连接前远端出现同名文件：
// 自动恢复不得替换远端内容，任务停在可确认冲突状态，批次不计为上传成功；用户授权后才覆盖。
#[test]
fn unauthorized_upload_rejects_target_created_before_reconnect() {
    use crate::sftp::backend::Backend;
    use crate::sftp::client::SftpClient;
    use crate::sftp::session::{Link, Redial};

    block_on(async {
        let m = SftpManager::new(ManagerOptions {
            reconnect_base: Duration::from_millis(20),
            ..options()
        });
        let events = m.events();
        let fs = MemFs::new();
        let redial_gate = Gate::default();
        let client = SftpClient::connect(fs.connect(), crate::model::Encoding::Utf8)
            .await
            .unwrap();
        let redial: Redial = {
            let fs = fs.clone();
            let gate = redial_gate.clone();
            Arc::new(move || {
                let fs = fs.clone();
                let gate = gate.clone();
                Box::pin(async move {
                    gate.wait_open().await;
                    Ok(Link {
                        backend: Backend::Sftp(Arc::new(
                            SftpClient::connect(fs.connect(), crate::model::Encoding::Utf8).await?,
                        )),
                        connection: None,
                        group: None,
                    })
                })
            })
        };
        let link = Link {
            backend: Backend::Sftp(Arc::new(client)),
            connection: None,
            group: None,
        };
        let s = m.0.add("h1".into(), "w1".into(), link, Some(redial)).await;

        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("reconn.bin");
        let a = random_bytes(256 << 10);
        std::fs::write(&local, &a).unwrap();

        let hold = fs.hold_next_write();
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let id = views[0].id.clone();
        hold.wait_entered().await;
        fs.drop_connections();
        hold.release();

        // 等重连回调真正停在门口，再创建远端同名目标，然后放行重连
        redial_gate.wait_entered().await;
        fs.put("/reconn.bin", b"created-during-disconnect");
        redial_gate.release();

        let v = wait_finished(&m, &id).await;
        assert!(
            v.state == TransferState::Failed
                && v.resumed >= 1
                && matches!(
                    v.error,
                    Some(SftpError::AlreadyExists {
                        side: Side::Remote,
                        ..
                    })
                ),
            "重连后发现同名目标应报冲突：{v:?}"
        );
        assert_eq!(
            fs.read("/reconn.bin").unwrap(),
            b"created-during-disconnect"
        );

        let report = loop {
            match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
                Ok(Ok(crate::sftp::SftpEvent::BatchEnded(report))) => break report,
                Ok(Ok(_)) => continue,
                other => panic!("没有收到批次结束：{other:?}"),
            }
        };
        assert_eq!(
            (report.summary.uploaded, report.summary.failed),
            (0, 1),
            "冲突后批次不得计为上传成功：{report:?}"
        );

        // 用户确认覆盖后完成上传
        m.resume(
            &id,
            ResumeOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(wait_finished(&m, &id).await.state, TransferState::Done);
        assert_eq!(fs.read("/reconn.bin").unwrap(), a);
        m.close_all().await;
    });
}

// FT-01 边界（A03、A04）：
// - 查询目标权限不足时保留真实 PermissionDenied 错误，不得当成不存在覆盖，也不得把改名权限错转成冲突；
// - 不支持 posix-rename 的服务器在未授权时禁止走备份替换，授权后仍可正常替换。
#[test]
fn unauthorized_upload_preserves_errors_and_never_uses_backup_replace() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let tmp = tempfile::tempdir().unwrap();

        // A03-1：lstat 返回 PermissionDenied -> 直接报错 PermissionDenied，不覆盖已有目标
        fs.put("/locked.bin", b"OLD");
        let local = tmp.path().join("locked.bin");
        std::fs::write(&local, b"NEW-DATA").unwrap();
        fs.fail_lstat(Some(StatusCode::PermissionDenied));
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let v = wait_finished(&m, &views[0].id).await;
        assert!(
            matches!(
                v.error,
                Some(SftpError::PermissionDenied {
                    side: Side::Remote,
                    ..
                })
            ),
            "查询权限错误应原样保留：{v:?}"
        );
        assert_eq!(fs.read("/locked.bin").unwrap(), b"OLD");
        fs.fail_lstat(None);

        // A03-2：未授权提交时 rename 因 PermissionDenied 失败 -> 不得误转成 AlreadyExists
        let local2 = tmp.path().join("perm.bin");
        std::fs::write(&local2, b"DATA").unwrap();
        fs.fail_rename(None, Some(StatusCode::PermissionDenied));
        let views = m.upload(&s, up(&local2, false)).await.unwrap();
        let v = wait_finished(&m, &views[0].id).await;
        assert!(
            matches!(
                v.error,
                Some(SftpError::PermissionDenied {
                    side: Side::Remote,
                    ..
                })
            ),
            "改名权限错误不得误转成冲突：{v:?}"
        );
        fs.fail_rename(None, None);

        // A04：服务器不支持 posix-rename，未授权并发创建 -> 报冲突、不建 .bak、原文件不变；授权后走备份替换成功
        let local3 = tmp.path().join("noposix.bin");
        let payload = random_bytes(128 << 10);
        std::fs::write(&local3, &payload).unwrap();
        fs.fail_rename(Some(StatusCode::OpUnsupported), None);
        let hold = fs.hold_next_write();
        let views = m.upload(&s, up(&local3, false)).await.unwrap();
        let id = views[0].id.clone();
        hold.wait_entered().await;
        fs.put("/noposix.bin", b"OTHER");
        hold.release();

        let v = wait_finished(&m, &id).await;
        assert!(
            matches!(
                v.error,
                Some(SftpError::AlreadyExists {
                    side: Side::Remote,
                    ..
                })
            ),
            "{v:?}"
        );
        assert_eq!(fs.read("/noposix.bin").unwrap(), b"OTHER");
        assert!(
            remote_names(&fs, "/", ".bak").is_empty(),
            "未授权时禁止进入备份替换"
        );

        m.resume(
            &id,
            ResumeOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(wait_finished(&m, &id).await.state, TransferState::Done);
        assert_eq!(fs.read("/noposix.bin").unwrap(), payload);
        assert!(remote_names(&fs, "/", ".bak").is_empty());
        m.close_all().await;
    });
}

// FT-04（A06）：冲突后用户点击“覆盖”，即使源与远端目标字节数相同且修改时间在同一秒，也必须实际替换：
// 覆盖单文件、确认后中途断线自动重连、以及目录根目录冲突后的同名子文件；同时验证未授权目录不覆盖外部新建子文件。
#[test]
fn confirmed_overwrite_replaces_equal_size_same_mtime_files() {
    use crate::sftp::transfer::upload::local_mtime;

    block_on(async {
        let m = SftpManager::new(ManagerOptions {
            reconnect_base: Duration::from_millis(20),
            ..options()
        });
        let fs = MemFs::new();
        let s = open_mem_redial(&m, &fs, "w1", false).await;
        let tmp = tempfile::tempdir().unwrap();
        let fixed_secs: u64 = 1_700_000_000;
        let fixed_time = std::time::UNIX_EPOCH + Duration::from_secs(fixed_secs);

        // 1. 单文件：本地 AAA、远端 BBB，长度同为 3 字节、修改时间同为 fixed_secs
        let local = tmp.path().join("cfg.txt");
        std::fs::write(&local, b"AAA").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&local)
            .unwrap()
            .set_modified(fixed_time)
            .unwrap();
        assert_eq!(
            local_mtime(&std::fs::metadata(&local).unwrap()),
            fixed_secs as i64
        );
        fs.put("/cfg.txt", b"BBB");
        fs.set_mtime("/cfg.txt", fixed_secs as u32);
        assert_eq!(
            s.client().lstat("/cfg.txt").await.unwrap().mtime,
            Some(fixed_secs as u32)
        );

        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let id = views[0].id.clone();
        let v = wait_finished(&m, &id).await;
        assert!(
            matches!(v.error, Some(SftpError::AlreadyExists { .. })),
            "{v:?}"
        );
        assert_eq!(fs.read("/cfg.txt").unwrap(), b"BBB");

        // 不确认直接重试仍冲突
        m.resume(&id, ResumeOptions::default()).unwrap();
        let v = wait_finished(&m, &id).await;
        assert!(
            matches!(v.error, Some(SftpError::AlreadyExists { .. })),
            "{v:?}"
        );
        assert_eq!(fs.read("/cfg.txt").unwrap(), b"BBB");

        // 确认覆盖后中途断线再自动重连：仍不得因等长同秒误跳过，最终远端必须为 AAA
        let hold = fs.hold_next_write();
        m.resume(
            &id,
            ResumeOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        hold.wait_entered().await;
        fs.drop_connections();
        hold.release();
        let v = wait_finished(&m, &id).await;
        assert_eq!(v.state, TransferState::Done, "{v:?}");
        assert_eq!(
            fs.read("/cfg.txt").unwrap(),
            b"AAA",
            "确认覆盖后必须更新内容"
        );

        // 2. 目录根目录冲突，且同名子文件等长同秒：确认覆盖后子文件必须更新
        let dir = tmp.path().join("confdir");
        std::fs::create_dir(&dir).unwrap();
        let f_local = dir.join("f.txt");
        std::fs::write(&f_local, b"AAA").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&f_local)
            .unwrap()
            .set_modified(fixed_time)
            .unwrap();
        std::fs::write(dir.join("g.txt"), b"new").unwrap();
        fs.mkdir("/confdir");
        fs.put("/confdir/f.txt", b"BBB");
        fs.set_mtime("/confdir/f.txt", fixed_secs as u32);

        let views = m.upload(&s, up(&dir, false)).await.unwrap();
        let dir_id = views[0].id.clone();
        let v = wait_finished(&m, &dir_id).await;
        assert!(
            matches!(v.error, Some(SftpError::AlreadyExists { .. })),
            "{v:?}"
        );
        assert_eq!(fs.read("/confdir/f.txt").unwrap(), b"BBB");

        m.resume(
            &dir_id,
            ResumeOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        let v = wait_finished(&m, &dir_id).await;
        assert_eq!(v.state, TransferState::Done, "{v:?}");
        assert_eq!(fs.read("/confdir/f.txt").unwrap(), b"AAA");
        assert_eq!(fs.read("/confdir/g.txt").unwrap(), b"new");

        // 3. 未授权目录上传中第一个文件正在写时，外部新建第二个子文件：必须拒绝覆盖该子文件
        let dir4 = tmp.path().join("dir4");
        std::fs::create_dir(&dir4).unwrap();
        let big_a = random_bytes(256 << 10);
        std::fs::write(dir4.join("01.bin"), &big_a).unwrap();
        std::fs::write(dir4.join("02.bin"), b"second").unwrap();
        let hold = fs.hold_next_write();
        let views = m.upload(&s, up(&dir4, false)).await.unwrap();
        let d4_id = views[0].id.clone();
        hold.wait_entered().await;
        fs.put("/dir4/02.bin", b"THIRD-PARTY");
        hold.release();
        let v = wait_finished(&m, &d4_id).await;
        assert!(
            v.state == TransferState::Failed
                && matches!(
                    v.error,
                    Some(SftpError::AlreadyExists {
                        side: Side::Remote,
                        ref path,
                    }) if path == "/dir4/02.bin"
                ),
            "目录中未授权不得覆盖外部新建的子文件：{v:?}"
        );
        assert_eq!(fs.read("/dir4/01.bin").unwrap(), big_a);
        assert_eq!(fs.read("/dir4/02.bin").unwrap(), b"THIRD-PARTY");

        m.close_all().await;
    });
}

// 组合用例 AB1：用户已确认覆盖，但随后源文件提前 EOF（截短）——覆盖授权不得豁免完整性校验，旧目标保持不变。
#[test]
fn confirmed_overwrite_still_enforces_length_integrity() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("ab1.bin");
        let full = random_bytes(4 * 1024 * 1024);
        std::fs::write(&local, &full).unwrap();
        fs.put("/ab1.bin", b"OLD-REMOTE");

        // 首次未授权 -> 冲突
        let views = m.upload(&s, up(&local, false)).await.unwrap();
        let id = views[0].id.clone();
        let v = wait_finished(&m, &id).await;
        assert!(
            matches!(v.error, Some(SftpError::AlreadyExists { .. })),
            "{v:?}"
        );

        // 确认覆盖，但写入中途源文件被截短到 2 MiB -> 必须失败且保留 OLD-REMOTE
        let hold = fs.hold_next_write();
        m.resume(
            &id,
            ResumeOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        hold.wait_entered().await;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&local)
            .unwrap()
            .set_len(2 * 1024 * 1024)
            .unwrap();
        hold.release();

        let v = wait_finished(&m, &id).await;
        assert_eq!(v.state, TransferState::Failed, "{v:?}");
        assert_eq!(
            fs.read("/ab1.bin").unwrap(),
            b"OLD-REMOTE",
            "确认覆盖后出现截短仍必须保留旧目标"
        );
        m.close_all().await;
    });
}

// R3：初始已同意覆盖的单文件任务若首次提交失败，重试时即使旧目标等长同秒也不得跳过，必须发布新内容
#[test]
fn initial_overwrite_single_file_retry_must_publish() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("same.txt");
        std::fs::write(&path, b"AAA").unwrap();
        fs.put("/same.txt", b"BBB");
        let stamp = crate::sftp::transfer::upload::local_mtime(&std::fs::metadata(&path).unwrap());
        fs.set_mtime("/same.txt", stamp as u32);
        fs.fail_rename(
            Some(StatusCode::PermissionDenied),
            Some(StatusCode::Failure),
        );
        let id = m.upload(&s, up(&path, true)).await.unwrap()[0].id.clone();
        let first = wait_finished(&m, &id).await;
        assert_eq!(first.state, TransferState::Failed);
        fs.fail_rename(None, None);
        m.resume(&id, ResumeOptions::default()).unwrap();
        let second = wait_finished(&m, &id).await;
        assert_eq!(second.state, TransferState::Done);
        let content = fs.read("/same.txt").unwrap();
        m.close_all().await;
        assert_eq!(content, b"AAA", "单文件重试完成后目标内容必须替换为新文件");
    });
}

// R1 核心侧对照：仅对已确认冲突项 A 传 overwrite=true，其余未确认项 B 传 overwrite=false；
// 即使确认期间远端新建了 B，A 被更新、B 保留并报冲突
#[test]
fn split_overwrite_preserves_unconfirmed_concurrent_file() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        std::fs::write(&a, b"new-A").unwrap();
        std::fs::write(&b, b"new-B").unwrap();
        fs.put("/a.txt", b"old-A");
        // 模拟弹窗确认期间外部新建了 b.txt
        fs.put("/b.txt", b"other-B");

        let va = m.upload(&s, up(&a, true)).await.unwrap()[0].id.clone();
        let vb = m.upload(&s, up(&b, false)).await.unwrap()[0].id.clone();
        let ra = wait_finished(&m, &va).await;
        let rb = wait_finished(&m, &vb).await;

        assert_eq!(ra.state, TransferState::Done);
        assert_eq!(rb.state, TransferState::Failed);
        assert!(
            matches!(rb.error, Some(SftpError::AlreadyExists { .. })),
            "{rb:?}"
        );
        assert_eq!(fs.read("/a.txt").unwrap(), b"new-A");
        assert_eq!(fs.read("/b.txt").unwrap(), b"other-B");
        m.close_all().await;
    });
}

// 复核补充（P2）：初始已同意覆盖的目录上传，若子文件首次提交失败，重试时即使远端旧目标等长同秒也不得跳过，必须发布新内容
#[test]
fn initial_overwrite_directory_retry_must_publish() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("tree");
        std::fs::create_dir(&dir).unwrap();
        fs.mkdir("/tree");
        let path = dir.join("same.txt");
        std::fs::write(&path, b"AAA").unwrap();
        fs.put("/tree/same.txt", b"BBB");
        let stamp = crate::sftp::transfer::upload::local_mtime(&std::fs::metadata(&path).unwrap());
        fs.set_mtime("/tree/same.txt", stamp as u32);
        fs.fail_rename(
            Some(StatusCode::PermissionDenied),
            Some(StatusCode::Failure),
        );

        let id = m.upload(&s, up(&dir, true)).await.unwrap()[0].id.clone();
        let first = wait_finished(&m, &id).await;
        assert_eq!(first.state, TransferState::Failed);
        assert_eq!(fs.read("/tree/same.txt").unwrap(), b"BBB");

        fs.fail_rename(None, None);
        m.resume(&id, ResumeOptions::default()).unwrap();
        let second = wait_finished(&m, &id).await;
        assert_eq!(second.state, TransferState::Done);
        let content = fs.read("/tree/same.txt").unwrap();
        m.close_all().await;
        assert_eq!(
            content, b"AAA",
            "目录子文件重试完成后目标内容必须替换为新文件"
        );
    });
}

#[test]
fn review_editor_keeps_link_on_lstat_error() {
    block_on(async {
        let m = manager();
        let fs = MemFs::new();
        let s = open_mem(&m, &fs, "w1").await;
        fs.put("/real", b"old");
        fs.symlink("/real", "/link");
        fs.fail_lstat(Some(StatusCode::PermissionDenied));
        let result = s
            .write_text(&WriteTextRequest {
                path: "/link".into(),
                content: "new".into(),
                ..Default::default()
            })
            .await;
        let link = fs.read("/link");
        let real = fs.read("/real");
        m.close_all().await;
        assert!(
            result.is_err()
                && fs.exists("/link")
                && link.is_none()
                && real == Some(b"old".to_vec()),
            "saved={}, link={link:?}, real={real:?}",
            result.is_ok()
        );
    });
}
