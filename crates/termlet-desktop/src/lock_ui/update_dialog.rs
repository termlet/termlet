//! 居中更新弹窗：标题栏胶囊与设置「关于」共用。
//!
//! 展示当前版本到目标版本之间的 Markdown 更新说明（官网 `changelog.json` 为主、GitHub `CHANGELOG*.md` 兜底），
//! 按状态提供“下载并更新 / 前往下载”“跳过此版本”“后台下载”“重启并安装”等操作。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, rems,
};
use termlet_core::update::changelog::{ChangelogLang, format_markdown};
use termlet_core::update::{UpdateErrorKind, UpdateState, UpdateStatus};

use super::progress;
use super::update::{open_download_page, status_text};
use super::{ChangelogState, UpdateModel};
use crate::dialog_footer::DialogButtons;
use crate::i18n::{Language, language};
use crate::prose::prose;
use crate::sftp::list_model::format_size;
use crate::t;
use crate::ui_scale::DialogTitleExt as _;

/// 弹窗宽度（rem；100% 缩放约 512px，随界面大小缩放）。
const DIALOG_WIDTH_REMS: f32 = 32.;

/// 当前界面语言对应的更新日志语言（简体/繁体用中文，其余用英文）。
pub(super) fn changelog_lang() -> ChangelogLang {
    match language() {
        Language::ZhCn | Language::ZhTw => ChangelogLang::Zh,
        Language::En | Language::Ja | Language::Ko => ChangelogLang::En,
    }
}

/// 从更新状态中提取目标版本号。
fn target_version(status: &UpdateStatus) -> Option<&str> {
    match status {
        UpdateStatus::Available { version }
        | UpdateStatus::Downloading { version, .. }
        | UpdateStatus::Downloaded { version } => Some(version.as_str()),
        _ => None,
    }
}

/// 从 ISO 时间或日期串中截取 `YYYY-MM-DD`。
fn short_date(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .split_once('T')
        .map_or(trimmed, |(date, _)| date)
        .trim()
}

/// 打开居中更新弹窗（标题栏胶囊与设置「关于」共用）。
pub(crate) fn open(window: &mut Window, cx: &mut App) {
    let Some(model) = super::update_model(cx) else {
        return;
    };
    if let Some(version) = target_version(&model.read(cx).state().status).map(str::to_string) {
        super::ensure_changelog(version, cx);
    }
    let view = cx.new(|cx| UpdateDialogView::new(model.clone(), cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let width = rems(DIALOG_WIDTH_REMS).to_pixels(window.rem_size());
        let title = dialog_title(model.read(cx).state());
        dialog.w(width).titled(title).child(view.clone())
    });
}

fn dialog_title(state: &UpdateState) -> SharedString {
    match &state.status {
        UpdateStatus::Available { version } => {
            t!("lock_ui.update.available_title", version = version)
        }
        UpdateStatus::Downloading { version, .. } => {
            t!("lock_ui.update.panel_title", version = version)
        }
        UpdateStatus::Downloaded { version } => t!("lock_ui.update.ready_title", version = version),
        UpdateStatus::Failed { .. } => t!("lock_ui.update.failed_title"),
        _ => t!("lock_ui.update.section"),
    }
}

struct UpdateDialogView {
    model: Entity<UpdateModel>,
    _observe: Subscription,
}

impl UpdateDialogView {
    fn new(model: Entity<UpdateModel>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&model, |this, _, cx| {
            let status = this.model.read(cx).state().status.clone();
            if let Some(version) = target_version(&status).map(str::to_string) {
                super::ensure_changelog(version, cx);
            }
            cx.notify();
        });
        Self {
            model,
            _observe: observe,
        }
    }

    fn render_notes(
        &self,
        version: Option<&str>,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let version = version?;
        let theme = cx.theme();
        let (muted, border, bg, radius) = (
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.radius,
        );
        let lang = changelog_lang();
        let changelog = self.model.read(cx).changelog_for(version, lang);
        // 矮窗（如 720×480）下自动压缩滚动区高度，保证底部按钮始终可见
        let rem = window.rem_size();
        let max_h = (window.viewport_size().height - rem * 19.0).clamp(rem * 8.0, rem * 18.0);
        let body = match changelog {
            ChangelogState::Loading => div()
                .id("update-dialog-notes-loading")
                .test_support()
                .text_xs()
                .text_color(muted)
                .child(prose(t!("lock_ui.update.notes_loading")))
                .into_any_element(),
            ChangelogState::Loaded(notes) if !notes.is_empty() => {
                let md = format_markdown(notes);
                div()
                    .id("update-dialog-notes")
                    .test_support()
                    .text_xs()
                    .child(TextView::markdown(
                        SharedString::from(format!("update-dialog-md-{version}")),
                        md,
                    ))
                    .into_any_element()
            }
            _ => div()
                .id("update-dialog-notes-empty")
                .test_support()
                .text_xs()
                .text_color(muted)
                .child(prose(t!("lock_ui.update.notes_empty")))
                .into_any_element(),
        };
        Some(
            div()
                .w_full()
                .max_h(max_h)
                .bg(bg)
                .border_1()
                .border_color(border)
                .rounded(radius)
                .p_3()
                .overflow_y_scrollbar()
                .child(body),
        )
    }

    fn render_footer(&self, state: &UpdateState) -> DialogButtons {
        let buttons = DialogButtons::new().separator();

        match &state.status {
            UpdateStatus::Available { version } => {
                let skip_ver = version.clone();
                let buttons = buttons
                    .aux(
                        Button::new("update-dialog-skip")
                            .label(t!("lock_ui.update.skip_version"))
                            .on_click(move |_, window, cx| {
                                super::skip_version(skip_ver.clone(), cx);
                                window.close_dialog(cx);
                            }),
                    )
                    .cancel_with(
                        Button::new("update-dialog-later").label(t!("lock_ui.update.later")),
                    );
                if state.auto_install {
                    buttons.commit(
                        Button::new("update-dialog-download")
                            .icon(IconName::Download)
                            .label(t!("lock_ui.update.download_and_update"))
                            .on_click(|_, _, cx| super::start_download(cx)),
                    )
                } else {
                    buttons.commit(
                        Button::new("update-dialog-open-download")
                            .icon(IconName::ExternalLink)
                            .label(t!("lock_ui.update.download"))
                            .on_click(|_, window, cx| {
                                open_download_page(cx);
                                window.close_dialog(cx);
                            }),
                    )
                }
            }
            UpdateStatus::Downloading { .. } => buttons.cancel_with(
                Button::new("update-dialog-background")
                    .label(t!("lock_ui.update.background_download")),
            ),
            UpdateStatus::Downloaded { .. } => buttons
                .cancel_with(
                    Button::new("update-dialog-later").label(t!("lock_ui.update.install_later")),
                )
                .commit(
                    Button::new("update-dialog-restart")
                        .icon(IconName::Download)
                        .label(t!("lock_ui.update.restart"))
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                            super::restart_and_install(window, cx);
                        }),
                ),
            UpdateStatus::Failed { kind, .. } => {
                let buttons = buttons.close("update-dialog-close");
                if *kind == UpdateErrorKind::Signature || !state.auto_install {
                    buttons.commit(
                        Button::new("update-dialog-open-download")
                            .icon(IconName::ExternalLink)
                            .label(t!("lock_ui.update.download"))
                            .on_click(|_, window, cx| {
                                open_download_page(cx);
                                window.close_dialog(cx);
                            }),
                    )
                } else {
                    buttons.commit(
                        Button::new("update-dialog-retry")
                            .icon(IconName::RefreshCw)
                            .label(t!("lock_ui.update.retry_download"))
                            .on_click(|_, _, cx| super::retry_download(cx)),
                    )
                }
            }
            _ => buttons.close("update-dialog-close"),
        }
    }
}

impl Render for UpdateDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let state = model.state().clone();
        let theme = cx.theme();
        let (muted, warning, success, border, bg, radius) = (
            theme.muted_foreground,
            theme.warning,
            theme.success,
            theme.border,
            theme.secondary,
            theme.radius,
        );
        let version = target_version(&state.status).map(str::to_string);
        let lang = changelog_lang();
        // 发布日期优先取清单中的 releaseDate，缺省时用更新日志首条的日期
        let date_str = state
            .release_date
            .as_deref()
            .map(short_date)
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let ver = version.as_deref()?;
                match model.changelog_for(ver, lang) {
                    ChangelogState::Loaded(notes) => notes.first().and_then(|n| n.date.clone()),
                    _ => None,
                }
            });

        let mut meta_parts = Vec::new();
        if let Some(ver) = &version {
            meta_parts.push(format!("{} → {ver}", state.current));
        } else {
            meta_parts.push(state.current.clone());
        }
        if let Some(date) = &date_str {
            meta_parts.push(date.clone());
        }
        if let Some(size) = state.release_size.filter(|&s| s > 0) {
            meta_parts.push(format_size(size));
        }
        let meta_line = meta_parts.join(" · ");

        let download_block = match &state.status {
            UpdateStatus::Downloading {
                percent,
                downloaded,
                total,
                ..
            } => {
                let speed = model.meter().speed();
                let eta = model.meter().eta(*total);
                Some(
                    v_flex()
                        .id("update-dialog-progress-card")
                        .test_support()
                        .gap_1p5()
                        .p_2p5()
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .rounded(radius)
                        .child(Progress::new("update-dialog-progress").value(f32::from(*percent)))
                        .child(
                            h_flex()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .id("update-dialog-size")
                                        .test_support()
                                        .child(progress::format_progress(*downloaded, *total)),
                                )
                                .child(div().text_color(muted).child(format!("{percent}%"))),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .text_color(muted)
                                .child(div().id("update-dialog-speed").test_support().children(
                                    speed.map(|speed| {
                                        t!(
                                            "lock_ui.update.speed",
                                            speed = progress::format_speed(speed)
                                        )
                                    }),
                                ))
                                .child(
                                    div()
                                        .id("update-dialog-eta")
                                        .test_support()
                                        .children(eta.map(progress::format_eta)),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(prose(t!("lock_ui.update.panel_hint"))),
                        ),
                )
            }
            _ => None,
        };

        let status_note = match &state.status {
            UpdateStatus::Downloaded { .. } => Some(
                h_flex()
                    .id("update-dialog-ready-note")
                    .test_support()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(success)
                    .child(Icon::new(IconName::ShieldCheck).size_3p5())
                    .child(div().flex_1().child(prose(t!("lock_ui.update.ready_note"))))
                    .into_any_element(),
            ),
            UpdateStatus::Available { .. } if state.auto_install => Some(
                h_flex()
                    .id("update-dialog-verify-note")
                    .test_support()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(IconName::ShieldCheck).size_3p5())
                    .child(t!("lock_ui.update.verified_badge"))
                    .into_any_element(),
            ),
            UpdateStatus::Available { .. } => Some(
                div()
                    .id("update-dialog-manual-note")
                    .test_support()
                    .text_xs()
                    .text_color(muted)
                    .child(prose(t!("lock_ui.update.available_note")))
                    .into_any_element(),
            ),
            UpdateStatus::Failed { error, .. } => Some(
                div()
                    .id("update-dialog-error")
                    .test_support()
                    .text_xs()
                    .text_color(warning)
                    .tooltip(crate::menu_tooltip::text(SharedString::from(error.clone())))
                    .child(prose(status_text(&state)))
                    .into_any_element(),
            ),
            _ => None,
        };

        v_flex()
            .id("update-dialog")
            .test_support()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        div()
                            .id("update-dialog-meta")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .child(meta_line),
                    )
                    .child(
                        Button::new("update-dialog-changelog")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ExternalLink)
                            .label(t!("lock_ui.update.full_changelog"))
                            .on_click(|_, _, cx| cx.open_url(crate::website::changelog())),
                    ),
            )
            .children(self.render_notes(version.as_deref(), window, cx))
            .children(download_block)
            .children(status_note)
            .child(self.render_footer(&state))
    }
}
