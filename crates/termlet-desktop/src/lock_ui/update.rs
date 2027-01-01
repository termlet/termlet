//! 更新状态的文案与标题栏的更新提示（[`UpdateBadge`]：新版本可用、下载中、已下载）。
//! 点击胶囊统一打开居中更新弹窗（[`super::update_dialog`]）。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px, rems,
};
use termlet_core::update::{UpdateErrorKind, UpdateState, UpdateStatus};

use super::progress;
use crate::app_state::AppState;
use crate::t;

/// 更新状态的一行说明。
pub(super) fn status_text(state: &UpdateState) -> SharedString {
    let current = state.current.as_str();
    match &state.status {
        UpdateStatus::Idle => t!("lock_ui.update.current", version = current),
        UpdateStatus::Checking => t!("lock_ui.update.checking"),
        UpdateStatus::Latest => t!("lock_ui.update.latest", version = current),
        UpdateStatus::Available { version } => t!("lock_ui.update.available", version = version),
        UpdateStatus::Downloading {
            version, percent, ..
        } => t!(
            "lock_ui.update.downloading",
            version = version,
            percent = percent
        ),
        UpdateStatus::Downloaded { version } => {
            t!("lock_ui.update.downloaded", version = version)
        }
        UpdateStatus::Failed { kind, .. } => match kind {
            UpdateErrorKind::Unpublished => t!("lock_ui.update.unpublished"),
            UpdateErrorKind::Network => t!("lock_ui.update.offline"),
            UpdateErrorKind::Signature => t!("lock_ui.update.bad_signature"),
            UpdateErrorKind::Other => t!("lock_ui.update.failed"),
        },
        // 远程配置中的提示是发布方写的，原样显示
        UpdateStatus::Disabled => match &state.message {
            Some(message) if !message.trim().is_empty() => message.clone().into(),
            _ => t!("lock_ui.update.disabled"),
        },
    }
}

/// 标题栏上要显示的更新提示（纯函数 [`badge_for`] 的结果）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Badge {
    None,
    /// 有新版本：点击打开居中更新弹窗（看更新说明、下载或跳转）
    Available {
        version: String,
    },
    /// 下载中：进度条 + 百分比，点击打开居中更新弹窗看详情
    Downloading {
        version: String,
        percent: u8,
        downloaded: u64,
        total: Option<u64>,
    },
    /// 已下载：点击打开居中更新弹窗确认重启安装
    Downloaded {
        version: String,
    },
}

/// 标题栏显示什么：
/// - 用户主动下载中、已下载的总是提示（哪怕关闭了自动检查更新）；
/// - 刚发现的新版本只在开启“自动检查更新”且未被“跳过此版本”时主动提示（手动查看仍在「关于」中可见）；
/// - 检查中、最新、失败、关闭更新时不显示。
pub(crate) fn badge_for(
    status: &UpdateStatus,
    auto_check: bool,
    skipped_version: Option<&str>,
) -> Badge {
    match status {
        UpdateStatus::Downloaded { version } => Badge::Downloaded {
            version: version.clone(),
        },
        UpdateStatus::Downloading {
            version,
            percent,
            downloaded,
            total,
        } => Badge::Downloading {
            version: version.clone(),
            percent: *percent,
            downloaded: *downloaded,
            total: *total,
        },
        UpdateStatus::Available { version }
            if auto_check && skipped_version != Some(version.as_str()) =>
        {
            Badge::Available {
                version: version.clone(),
            }
        }
        _ => Badge::None,
    }
}

/// 打开下载页上这种包、这个架构所在的一节（手动更新平台的“前往下载”、签名失败后的回退入口）。
pub(crate) fn open_download_page(cx: &mut App) {
    let page = crate::install_kind::InstallEnv::system(cx).download_page();
    cx.open_url(&page);
}

/// 窗口宽度窄于该值（按当前根字号折算，100% 缩放约 832px、150% 约 1248px）时，标题栏更新胶囊自动收成纯图标圆钮，
/// 把文字留给悬停提示，避免挤压工具栏按钮。
const COMPACT_WIDTH_REMS: f32 = 52.0;

/// 标题栏的更新提示（紧凑语义胶囊，点击统一打开居中更新弹窗）：
/// - 有新版本：柔蓝胶囊 `vX.Y.Z`；
/// - 下载中：柔蓝胶囊（图标 + 小进度条 + 百分比）；
/// - 已下载：柔绿胶囊 `更新 X.Y.Z`。
///
/// 其余时候隐藏不占位（见 [`badge_for`]）。`compact` 或窗口偏窄时只显示圆形语义图标钮，完整说明留在悬停提示中。
pub(crate) struct UpdateBadge {
    compact: bool,
    _observe: Vec<Subscription>,
}

impl UpdateBadge {
    pub(crate) fn new(compact: bool, cx: &mut Context<Self>) -> Self {
        let mut observe: Vec<Subscription> = super::update_model(cx)
            .map(|model| cx.observe(&model, |_, _, cx| cx.notify()))
            .into_iter()
            .collect();
        // 设置中开关“自动检查更新”或“跳过此版本”后跟着显示或隐藏
        if let Some(app) = cx.try_global::<AppState>() {
            let store = app.store.clone();
            observe.push(cx.observe(&store, |_, _, cx| cx.notify()));
        }
        Self {
            compact,
            _observe: observe,
        }
    }
}

impl Render for UpdateBadge {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(model) = super::update_model(cx) else {
            return div().hidden().into_any_element();
        };
        let (auto_check, skipped) = if cx.try_global::<AppState>().is_some() {
            let store = AppState::store(cx);
            (
                store.settings().general.auto_check_update,
                store.local_settings().window.skipped_update_version,
            )
        } else {
            (true, None)
        };
        let badge = badge_for(
            &model.read(cx).state().status,
            auto_check,
            skipped.as_deref(),
        );
        let compact =
            self.compact || window.viewport_size().width < window.rem_size() * COMPACT_WIDTH_REMS;
        match badge {
            Badge::None => div().hidden().into_any_element(),
            Badge::Downloaded { version } => Button::new("update-badge")
                .success()
                .outline()
                .small()
                .rounded(px(999.))
                .icon(IconName::Download)
                .tooltip(t!("lock_ui.update.banner", version = version.clone()))
                .when(!compact, |this| {
                    this.label(t!(
                        "lock_ui.update.badge_downloaded_short",
                        version = version
                    ))
                })
                .on_click(|_, window, cx| super::update_dialog::open(window, cx))
                .into_any_element(),
            Badge::Available { version } => Button::new("update-badge-available")
                .info()
                .outline()
                .small()
                .rounded(px(999.))
                .icon(IconName::CircleArrowUp)
                .tooltip(t!(
                    "lock_ui.update.badge_available_hint",
                    version = version.clone()
                ))
                .when(!compact, |this| this.label(format!("v{version}")))
                .on_click(|_, window, cx| super::update_dialog::open(window, cx))
                .into_any_element(),
            Badge::Downloading {
                version,
                percent,
                downloaded,
                total,
            } => {
                let detail = t!(
                    "lock_ui.update.downloading_detail",
                    version = version,
                    percent = percent,
                    progress = progress::format_progress(downloaded, total)
                );
                h_flex()
                    .child(
                        Button::new("update-badge-downloading")
                            .info()
                            .outline()
                            .small()
                            .rounded(px(999.))
                            .icon(IconName::Download)
                            .tooltip(detail)
                            .when(!compact, |this| {
                                this.child(
                                    Progress::new("update-badge-progress")
                                        .value(f32::from(percent))
                                        .w(rems(2.5))
                                        .h_1(),
                                )
                                .label(format!("{percent}%"))
                            })
                            .on_click(|_, window, cx| super::update_dialog::open(window, cx)),
                    )
                    .into_any_element()
            }
        }
    }
}

/// 开发构建中预览标题栏的更新提示与更新弹窗（截图核对用，不真的检查、下载）：环境变量 `TERMLET_UPDATE_PREVIEW` 为
/// `available`、`manual`、`downloading`、`downloaded` 之一时，启动后把更新状态换成它（`downloading` 按约 0.8 MB/s
/// 涨到 99%），并注入示例更新日志。同时请设 `TERMLET_UPDATE_URL=off`，免得真的检查覆盖它。正式构建中没有。
#[cfg(debug_assertions)]
pub(super) fn start_preview(model: &gpui_kit::Entity<super::UpdateModel>, cx: &mut App) {
    let Ok(kind) = std::env::var("TERMLET_UPDATE_PREVIEW") else {
        return;
    };
    let model = model.downgrade();
    cx.spawn(async move |cx| {
        let version = "0.3.14".to_string();
        let total: u64 = 14 * 1024 * 1024 + 200 * 1024;
        let auto_install = kind != "manual";
        let notes = vec![termlet_core::update::ReleaseNote {
            version: version.clone(),
            date: Some("2027-01-05".into()),
            title: "0.3.14（2027-01-05）".into(),
            body: "### 新增\n\n- macOS 支持应用内直接下载、校验并原地替换重启更新（无写权限时在访达中定位安装包）。\n- 更新弹窗内直接展示当前版本到目标版本之间的更新说明（官网为主，GitHub 兜底）。\n\n### 改进\n\n- 标题栏更新提示升级为紧凑语义胶囊，点击统一打开居中更新弹窗。\n- 将已停服的 Gemini CLI 替换为 `Antigravity`（Agent Skill 检测、`agy mcp add` 与审批识别）。".into(),
        }];
        let _ = model.update(cx, |model, cx| {
            model.set_preview_changelog(
                version.clone(),
                super::update_dialog::changelog_lang(),
                notes,
                cx,
            );
        });
        let mut downloaded: u64 = 0;
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let status = match kind.as_str() {
                "available" | "manual" => UpdateStatus::Available {
                    version: version.clone(),
                },
                "downloaded" => UpdateStatus::Downloaded {
                    version: version.clone(),
                },
                _ => {
                    downloaded = (downloaded + 200 * 1024).min(total * 99 / 100);
                    UpdateStatus::Downloading {
                        version: version.clone(),
                        percent: (downloaded * 100 / total) as u8,
                        downloaded,
                        total: Some(total),
                    }
                }
            };
            let alive = model.update(cx, |model, cx| {
                let state = UpdateState {
                    status,
                    current: termlet_core::VERSION.to_string(),
                    message: None,
                    auto_install,
                    release_date: Some("2027-01-05T00:00:00.000Z".into()),
                    release_size: auto_install.then_some(total),
                };
                model.set_state(state, std::time::Instant::now(), cx);
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::i18n::{self, Language};

    fn state(status: UpdateStatus) -> UpdateState {
        UpdateState {
            status,
            current: "1.0.0".into(),
            message: None,
            auto_install: true,
            release_date: None,
            release_size: None,
        }
    }

    #[test]
    fn status_text_follows_the_old_version() {
        let original = i18n::language();
        i18n::set_language(Language::ZhCn);
        assert_eq!(status_text(&state(UpdateStatus::Idle)), "当前版本 1.0.0");
        assert_eq!(
            status_text(&state(UpdateStatus::Latest)),
            "当前版本 1.0.0 · 已是最新版本"
        );
        assert_eq!(
            status_text(&state(UpdateStatus::Downloading {
                version: "1.1.0".into(),
                percent: 42,
                downloaded: 420,
                total: Some(1000),
            })),
            "正在下载 1.1.0（42%）"
        );
        assert_eq!(
            status_text(&state(UpdateStatus::Failed {
                kind: UpdateErrorKind::Network,
                error: "连接被拒绝".into()
            })),
            "无法连接更新服务器，请检查网络后重试"
        );
        assert_eq!(status_text(&state(UpdateStatus::Disabled)), "更新暂不可用");
        let mut paused = state(UpdateStatus::Disabled);
        paused.message = Some("维护中，明天恢复".into());
        assert_eq!(status_text(&paused), "维护中，明天恢复");
        i18n::set_language(Language::En);
        assert_eq!(
            status_text(&state(UpdateStatus::Downloaded {
                version: "1.1.0".into()
            })),
            "Version 1.1.0 is ready"
        );
        assert_eq!(
            status_text(&state(UpdateStatus::Failed {
                kind: UpdateErrorKind::Signature,
                error: String::new()
            })),
            "The update failed signature verification and was stopped. Download it manually from the releases page"
        );
        i18n::set_language(original);
    }

    // 标题栏：已下载与主动下载中总是提示；有新版本在开启自动检查且未跳过时提示；其余不提示
    #[test]
    fn badge_follows_the_status_auto_check_and_skip() {
        let available = UpdateStatus::Available {
            version: "2.0.0".into(),
        };
        let downloading = UpdateStatus::Downloading {
            version: "2.0.0".into(),
            percent: 45,
            downloaded: 450,
            total: Some(1000),
        };
        let downloaded = UpdateStatus::Downloaded {
            version: "2.0.0".into(),
        };
        assert_eq!(
            badge_for(&available, true, None),
            Badge::Available {
                version: "2.0.0".into()
            }
        );
        assert_eq!(badge_for(&available, true, Some("2.0.0")), Badge::None);
        assert_eq!(
            badge_for(&available, true, Some("1.9.0")),
            Badge::Available {
                version: "2.0.0".into()
            }
        );
        assert_eq!(badge_for(&available, false, None), Badge::None);
        for auto_check in [true, false] {
            assert_eq!(
                badge_for(&downloading, auto_check, Some("2.0.0")),
                Badge::Downloading {
                    version: "2.0.0".into(),
                    percent: 45,
                    downloaded: 450,
                    total: Some(1000)
                }
            );
            assert_eq!(
                badge_for(&downloaded, auto_check, Some("2.0.0")),
                Badge::Downloaded {
                    version: "2.0.0".into()
                }
            );
        }
        for status in [
            UpdateStatus::Idle,
            UpdateStatus::Checking,
            UpdateStatus::Latest,
            UpdateStatus::Disabled,
            UpdateStatus::Failed {
                kind: UpdateErrorKind::Network,
                error: String::new(),
            },
        ] {
            assert_eq!(badge_for(&status, true, None), Badge::None, "{status:?}");
        }
    }
}

/// 标题栏的更新提示与居中更新弹窗：在主窗口中模拟各种更新状态，检查显示、跳过版本、下载进度与弹窗动作。
#[cfg(test)]
mod badge_tests {
    use std::time::{Duration, Instant};

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};
    use termlet_core::update::{ChangelogLang, ReleaseNote, UpdateState, UpdateStatus};

    use crate::app_state::AppState;
    use crate::i18n::{Language, set_language};
    use crate::testkit::open_workspace;

    fn set(cx: &mut TestAppContext, status: UpdateStatus, auto_install: bool, at: Instant) {
        cx.update(|cx| {
            let model = super::super::update_model(cx).expect("更新模型");
            model.update(cx, |model, cx| {
                let state = UpdateState {
                    status,
                    current: "0.3.13".into(),
                    message: None,
                    auto_install,
                    release_date: Some("2027-01-05T00:00:00.000Z".into()),
                    release_size: auto_install.then_some(14 * 1024 * 1024),
                };
                model.set_state(state, at, cx);
                model.set_preview_changelog(
                    "0.3.14".into(),
                    ChangelogLang::Zh,
                    vec![ReleaseNote {
                        version: "0.3.14".into(),
                        date: Some("2027-01-05".into()),
                        title: "0.3.14（2027-01-05）".into(),
                        body: "### 新增\n\n- 更新弹窗内展示更新日志".into(),
                    }],
                    cx,
                );
            });
        });
        cx.run_until_parked();
    }

    fn shown(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) -> bool {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    }

    const BADGES: [&str; 3] = [
        "update-badge-available",
        "update-badge-downloading",
        "update-badge",
    ];

    // 有新版本（手动下载平台）：点胶囊打开居中更新弹窗，展示 Markdown 更新说明，可跳完整日志、前往下载或跳过此版本
    #[gpui_kit::test]
    fn available_manual_opens_dialog_and_can_skip(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        assert!(
            BADGES.iter().all(|id| !shown(cx, handle, id)),
            "最新时不显示"
        );
        let available = UpdateStatus::Available {
            version: "0.3.14".into(),
        };
        set(cx, available, false, Instant::now());
        assert!(!shown(cx, handle, "update-dialog"), "点开前不显示弹窗");

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-badge-available", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(shown(cx, handle, "update-dialog"));
        assert!(shown(cx, handle, "update-dialog-notes"));
        assert!(shown(cx, handle, "update-dialog-manual-note"));
        assert!(shown(cx, handle, "update-dialog-open-download"));
        assert_eq!(cx.opened_url(), None, "点胶囊本身不直接跳转");

        // 点击弹窗里的“完整日志”
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-dialog-changelog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.opened_url(),
            Some(crate::website::changelog().to_string())
        );

        // 点击“前往下载”打开下载页并关闭弹窗
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-dialog-open-download", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let expected = cx.update(|cx| crate::install_kind::InstallEnv::system(cx).download_page());
        assert_eq!(cx.opened_url(), Some(expected));
        assert!(!shown(cx, handle, "update-dialog"));

        // 再次打开并点击“跳过此版本”：记录到本地设置且隐藏标题栏胶囊
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-badge-available", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-dialog-skip", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!shown(cx, handle, "update-dialog"));
        assert!(!shown(cx, handle, "update-badge-available"));
        let skipped = cx.update(|cx| {
            AppState::store(cx)
                .local_settings()
                .window
                .skipped_update_version
        });
        assert_eq!(skipped.as_deref(), Some("0.3.14"));
    }

    // 有新版本（支持直接更新平台）：弹窗给出“下载并更新”按钮（不是外链），下载中点胶囊展示实时进度与“后台下载”
    #[gpui_kit::test]
    fn direct_update_dialog_shows_download_and_progress(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        set(
            cx,
            UpdateStatus::Available {
                version: "0.3.14".into(),
            },
            true,
            Instant::now(),
        );
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-badge-available", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(shown(cx, handle, "update-dialog-download"));
        assert!(!shown(cx, handle, "update-dialog-open-download"));

        let mb = 1024 * 1024;
        let total = Some(14 * mb);
        let start = Instant::now();
        for (seconds, downloaded) in [(0, 0), (2, 4 * mb), (4, 8 * mb)] {
            set(
                cx,
                UpdateStatus::Downloading {
                    version: "0.3.14".into(),
                    percent: (downloaded * 100 / (14 * mb)) as u8,
                    downloaded,
                    total,
                },
                true,
                start + Duration::from_secs(seconds),
            );
        }
        assert!(shown(cx, handle, "update-dialog-progress-card"));
        assert!(shown(cx, handle, "update-dialog-speed"));
        assert!(shown(cx, handle, "update-dialog-background"));
        let (speed, eta) = cx.update(|cx| {
            let model = super::super::update_model(cx).unwrap();
            let meter = model.read(cx).meter();
            (meter.speed(), meter.eta(total))
        });
        assert_eq!(speed, Some(2. * mb as f64));
        assert_eq!(eta, Some(Duration::from_secs(3)));

        // 点“后台下载”关闭弹窗，标题栏下载胶囊继续保留
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-dialog-background", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!shown(cx, handle, "update-dialog"));
        assert!(shown(cx, handle, "update-badge-downloading"));
    }

    // 已下载：宽窗显示紧凑胶囊，点开弹出含“重启并安装”和更新说明的居中弹窗；窄窗自动收成纯图标圆钮；回到最新时隐藏
    #[gpui_kit::test]
    fn downloaded_opens_dialog_and_compacts_when_narrow(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        set(
            cx,
            UpdateStatus::Downloaded {
                version: "0.3.14".into(),
            },
            true,
            Instant::now(),
        );
        assert!(shown(cx, handle, "update-badge"));
        assert!(!shown(cx, handle, "update-badge-available"));
        let normal_width = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("update-badge").bounds().size.width
            })
            .unwrap();
        assert!(
            normal_width > gpui_kit::px(48.) && normal_width < gpui_kit::px(120.),
            "常规窗口下应显示紧凑胶囊：{normal_width:?}"
        );

        // 点击胶囊打开居中更新弹窗
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-badge", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(shown(cx, handle, "update-dialog"));
        assert!(shown(cx, handle, "update-dialog-notes"));
        assert!(shown(cx, handle, "update-dialog-ready-note"));
        assert!(shown(cx, handle, "update-dialog-restart"));
        assert!(shown(cx, handle, "update-dialog-later"));

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-dialog-later", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!shown(cx, handle, "update-dialog"));

        // 缩窄窗口到最小宽度：自动收成纯图标圆形按钮
        cx.simulate_window_resize(
            handle,
            gpui_kit::size(gpui_kit::px(720.), gpui_kit::px(480.)),
        );
        cx.run_until_parked();
        let compact_width = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("update-badge").bounds().size.width
            })
            .unwrap();
        assert!(
            compact_width <= gpui_kit::px(32.),
            "窄窗口下应自动收成纯图标圆钮：{compact_width:?}"
        );

        set(cx, UpdateStatus::Latest, true, Instant::now());
        assert!(BADGES.iter().all(|id| !shown(cx, handle, id)));
    }

    // 五种语言下底部按钮不重叠不溢出，矮窗（720×480）下整个弹窗仍在视口内；从设置「关于」也能打开同一弹窗
    #[gpui_kit::test]
    fn dialog_fits_all_locales_small_window_and_about_entry(cx: &mut TestAppContext) {
        let handle = crate::testkit::open_workspace_sized(
            cx,
            gpui_kit::size(gpui_kit::px(720.), gpui_kit::px(480.)),
        );
        set(
            cx,
            UpdateStatus::Available {
                version: "0.3.14".into(),
            },
            true,
            Instant::now(),
        );
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-badge-available", cx);
        })
        .unwrap();
        cx.run_until_parked();

        for lang in [
            Language::ZhCn,
            Language::En,
            Language::ZhTw,
            Language::Ja,
            Language::Ko,
        ] {
            set_language(lang);
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let skip = window.find("update-dialog-skip").bounds();
                let later = window.find("update-dialog-later").bounds();
                let download = window.find("update-dialog-download").bounds();
                let viewport = window.viewport_size();
                assert!(
                    skip.right() < later.left(),
                    "{lang:?}：跳过与稍后重叠 skip={skip:?} later={later:?}"
                );
                assert!(
                    later.right() < download.left(),
                    "{lang:?}：稍后与下载重叠 later={later:?} download={download:?}"
                );
                assert!(
                    download.bottom() <= viewport.height,
                    "{lang:?}：720×480 下主按钮超出视口 bottom={:?} h={:?}",
                    download.bottom(),
                    viewport.height
                );
            })
            .unwrap();
        }
        set_language(Language::ZhCn);

        cx.update_window(handle, |_, window, cx| {
            window.click("update-dialog-later", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!shown(cx, handle, "update-dialog"));

        // 恢复常规窗口后从设置「关于」点击“查看更新…”打开同一居中弹窗
        cx.simulate_window_resize(
            handle,
            gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
        );
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            crate::settings::open(
                crate::settings::Target::Page(crate::settings::Page::About),
                window,
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("update-view", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(shown(cx, handle, "update-dialog"));
        assert!(shown(cx, handle, "update-dialog-download"));
    }
}
