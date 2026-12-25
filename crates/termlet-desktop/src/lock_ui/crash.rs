//! 崩溃记录：窗口打开后有新的记录时提示“Termlet 上次运行时出错了”（[`check_crashes`]，每次运行只提示一次，提示后
//! 标为已提示）；“查看…”打开崩溃记录对话框（[`open_crash_log`]），可以复制、删除。有接收地址时（远程配置给出、
//! 环境变量没有关掉），还没发送、没被拒的记录可以单独发送（`CrashLog::send_one`，与“自动发送崩溃报告”无关）。

use std::collections::HashSet;

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::AlertDialog;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};
use termlet_core::crash::{CrashLog, CrashRecord, MAX_RECORDS, SendError, Upload};

use crate::dialog_footer::DialogButtons;
use crate::prose::prose;
use crate::scrolling::ScrollGutter as _;
use crate::t;
use crate::ui_scale::DialogTitleExt as _;

/// 崩溃提示的通知（按类型去重）。
struct CrashNotice;

/// 窗口打开后调用：有还没提示过的崩溃记录时弹出提示，提示后标为已提示。多个窗口只提示一次。
pub(crate) fn check_crashes(window: &mut Window, cx: &mut App) {
    let Some(services) = super::services(cx) else {
        return;
    };
    if services.crashes_checked.replace(true) {
        return;
    }
    let crash = services.crash.clone();
    window
        .spawn(cx, async move |cx| {
            let unseen = crash.unseen().await;
            if unseen.is_empty() {
                return;
            }
            let shown = cx.update(|window, cx| {
                let notification =
                    Notification::warning(t!("lock_ui.crash.notice_message", count = unseen.len()))
                        .id::<CrashNotice>()
                        .title(t!("lock_ui.crash.notice_title"))
                        .action(|_, _, _| {
                            Button::new("crash-notice-view")
                                .outline()
                                .xsmall()
                                .label(t!("lock_ui.crash.view"))
                                .on_click(|_, window, cx| open_crash_log(window, cx))
                        });
                window.push_notification(notification, cx);
            });
            if shown.is_ok()
                && let Err(e) = crash.mark_seen().await
            {
                tracing::warn!("记下崩溃记录已提示失败：{e}");
            }
        })
        .detach();
}

/// 打开崩溃记录对话框（最新的在前）。
pub(crate) fn open_crash_log(window: &mut Window, cx: &mut App) {
    let Some(services) = super::services(cx) else {
        return;
    };
    let crash = services.crash.clone();
    let view = cx.new(|cx| CrashLogView::new(crash, window, cx));
    let notice = view.read(cx).notice.clone();
    let width = rems(44.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .titled(t!("lock_ui.crash.title"))
            .w(width)
            .child(view.clone())
    });
    crate::notify::attach(&notice, window, cx);
}

/// 崩溃记录的列表。
struct CrashLogView {
    crash: CrashLog,
    /// `None` 为还在读取
    records: Option<Vec<CrashRecord>>,
    error: Option<SharedString>,
    /// 复制、发送的结果（写在底部，见 [`crate::notify::show`]）；删除、再次发送时清掉（说的可能是已删除的记录）
    notice: Entity<crate::notify::NoticeLine>,
    /// 正在单独发送的记录
    sending: HashSet<String>,
    _load: Task<()>,
    _delete: Option<Task<()>>,
    /// 接收地址读到后重画（“发送”按钮要看有没有地址）
    _endpoint: Option<Subscription>,
}

impl CrashLogView {
    fn new(crash: CrashLog, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let load = Self::load(&crash, window, cx);
        let endpoint =
            super::update_model(cx).map(|model| cx.observe(&model, |_, _, cx| cx.notify()));
        super::ensure_crash_endpoint(cx);
        Self {
            crash,
            records: None,
            error: None,
            notice: crate::notify::NoticeLine::new(cx),
            sending: HashSet::new(),
            _load: load,
            _delete: None,
            _endpoint: endpoint,
        }
    }

    /// 能单独发送：有接收地址（还没读到远程配置时没有）。
    fn can_send(cx: &App) -> bool {
        super::update_model(cx).is_some_and(|model| model.read(cx).has_crash_endpoint())
    }

    /// 单独发送一份：成功、被拒后重新读取（显示“已发送”“发送被拒”）；暂时发不出去时提示，记录不变。
    fn send(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = super::update_model(cx).and_then(|model| model.read(cx).crash_report_url())
        else {
            return;
        };
        if !self.sending.insert(id.clone()) {
            return;
        }
        self.notice.update(cx, |line, cx| line.clear(cx));
        cx.notify();
        let crash = self.crash.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = crash.send_one(&id, &url).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending.remove(&id);
                // 被拒已记进记录（`Ok(Upload::Rejected)`），记录已删掉的重新读取后就没有了：都不用另外提示
                let failed = match result {
                    Ok(_) | Err(SendError::Missing | SendError::Rejected { .. }) => None,
                    Err(SendError::Status { status, .. }) => {
                        Some(t!("lock_ui.crash.send_failed_status", status = status))
                    }
                    Err(SendError::Network(_)) => Some(t!("lock_ui.crash.send_failed_network")),
                };
                if let Some(text) = failed {
                    crate::notify::show(crate::notify::Notice::error(text), window, cx);
                }
                this.reload(window, cx);
            });
        })
        .detach();
    }

    fn load(crash: &CrashLog, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let crash = crash.clone();
        cx.spawn_in(window, async move |this, cx| {
            let records = crash.list().await;
            let _ = this.update(cx, |this, cx| {
                this.records = Some(records);
                cx.notify();
            });
        })
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._load = Self::load(&self.crash, window, cx);
    }

    fn copy(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(record) = self.records.iter().flatten().find(|r| r.id == id) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(record.to_text()));
        crate::notify::show(
            crate::notify::Notice::success(t!("lock_ui.crash.copied")),
            window,
            cx,
        );
    }

    /// “全部删除”：先确认（删除后不能恢复）。
    fn confirm_delete_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        crate::ui_scale::open_alert(window, cx, move |alert: AlertDialog, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(t!("lock_ui.crash.delete_all_title"))
                .description(prose(t!("lock_ui.crash.delete_all_body")))
                .ok_text(t!("lock_ui.crash.delete_all_ok"))
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(t!("common.cancel"))
                .on_ok(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| view.delete(None, window, cx));
                    true
                })
        });
    }

    /// 删除一份（`id` 为 `None` 时全部删除），然后重新读取。
    fn delete(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.notice.update(cx, |line, cx| line.clear(cx));
        let crash = self.crash.clone();
        self._delete = Some(cx.spawn_in(window, async move |this, cx| {
            let result = match &id {
                Some(id) => crash.delete(id).await,
                None => crash.clear().await.map(drop),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.error = result.err().map(|e| {
                    tracing::warn!("删除崩溃记录失败：{e}");
                    t!("lock_ui.crash.delete_failed", error = e.to_string())
                });
                this.reload(window, cx);
            });
        }));
    }

    fn render_record(
        &self,
        record: &CrashRecord,
        can_send: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border, radius, mono, code_bg) = (
            theme.muted_foreground,
            theme.border,
            theme.radius,
            theme.mono_font_family.clone(),
            theme.muted,
        );
        let report = &record.report;
        let id = record.id.clone();
        let element_id = |name: &str| ElementId::Name(format!("{name}-{id}").into());
        // 还没发送、没被拒的可以单独发送（写入时没开自动发送的也可以）
        let can_send = can_send && matches!(record.upload, Upload::None | Upload::Pending);
        let state = match record.upload {
            Upload::Sent => Some(t!("lock_ui.crash.sent")),
            Upload::Rejected => Some(t!("lock_ui.crash.rejected")),
            Upload::None | Upload::Pending => None,
        };
        let line = |label: SharedString, value: &Option<String>| {
            value.as_ref().map(|value| {
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(div().w(rems(5.)).flex_none().text_color(muted).child(label))
                    .child(div().flex_1().min_w_0().child(value.clone()))
            })
        };
        v_flex()
            .id(element_id("crash-record"))
            .test_support()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(border)
            .rounded(radius)
            .text_xs()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_medium()
                                    .child(termlet_core::time::format_local(record.created_at)),
                            )
                            .child(div().text_color(muted).child(prose(t!(
                                "lock_ui.crash.version",
                                version = report.version,
                                platform = report.platform,
                                os = report.os_release,
                                arch = report.arch
                            )))),
                    )
                    .when_some(state, |this, state| {
                        this.child(
                            div()
                                .id(element_id("crash-state"))
                                .test_support()
                                .text_color(muted)
                                .child(state),
                        )
                    })
                    .when(can_send, |this| {
                        this.child(
                            Button::new(element_id("crash-send"))
                                .ghost()
                                .xsmall()
                                .label(t!("lock_ui.crash.send"))
                                .loading(self.sending.contains(&id))
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, window, cx| this.send(id.clone(), window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new(element_id("crash-copy"))
                            .ghost()
                            .xsmall()
                            .label(t!("lock_ui.crash.copy"))
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| this.copy(&id, window, cx)
                            })),
                    )
                    .child(
                        Button::new(element_id("crash-delete"))
                            .ghost()
                            .xsmall()
                            .label(t!("common.delete"))
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| this.delete(Some(id.clone()), window, cx)
                            })),
                    ),
            )
            .children(line(t!("lock_ui.crash.thread"), &report.thread))
            .children(line(t!("lock_ui.crash.location"), &report.location))
            .children(line(t!("lock_ui.crash.message"), &report.message))
            // 原生崩溃：内存转储只在本机，可以在文件夹中找到它
            .when_some(self.crash.dump_path(report), |this, path| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(rems(5.))
                                .flex_none()
                                .text_color(muted)
                                .child(t!("lock_ui.crash.dump")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(report.dump.clone().unwrap_or_default()),
                        )
                        .child(
                            Button::new(element_id("crash-reveal-dump"))
                                .ghost()
                                .xsmall()
                                .label(t!("lock_ui.crash.reveal_dump"))
                                .on_click(move |_, _, cx| cx.reveal_path(&path)),
                        ),
                )
                .child(
                    div()
                        .text_color(muted)
                        .child(prose(t!("lock_ui.crash.dump_hint"))),
                )
            })
            .when_some(report.stack.clone(), |this, stack| {
                this.child(div().text_color(muted).child(t!("lock_ui.crash.stack")))
                    .child(
                        div().rounded(radius).bg(code_bg).overflow_hidden().child(
                            div()
                                .max_h(rems(12.))
                                .px_2()
                                .py_1()
                                .font_family(mono)
                                .overflow_y_scrollbar()
                                .id(element_id("crash-stack"))
                                .children(stack.lines().map(|l| div().child(l.to_string()))),
                        ),
                    )
            })
    }
}

impl Render for CrashLogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let has_records = self.records.as_ref().is_some_and(|r| !r.is_empty());
        let body = match &self.records {
            None => div()
                .text_sm()
                .text_color(muted)
                .child(prose(t!("lock_ui.crash.loading")))
                .into_any_element(),
            Some(records) if records.is_empty() => div()
                .id("crash-empty")
                .test_support()
                .text_sm()
                .text_color(muted)
                .child(t!("lock_ui.crash.empty"))
                .into_any_element(),
            Some(records) => {
                let can_send = Self::can_send(cx);
                let rows: Vec<_> = records
                    .iter()
                    .map(|record| self.render_record(record, can_send, cx).into_any_element())
                    .collect();
                v_flex().gap_2().children(rows).into_any_element()
            }
        };
        // 列表高度随窗口，留出标题与按钮
        let max_height = rems(32.)
            .to_pixels(window.rem_size())
            .min(window.viewport_size().height - rems(12.).to_pixels(window.rem_size()));
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(prose(t!("lock_ui.crash.hint", max = MAX_RECORDS))),
            )
            .child(
                div()
                    .max_h(max_height)
                    // 各条右上角的发送、复制、删除让出滚动条
                    .scrollbar_gutter()
                    .overflow_y_scrollbar()
                    .id("crash-list")
                    .child(body),
            )
            .child(
                DialogButtons::new()
                    .separator()
                    .when_some(self.error.clone(), |buttons, error| {
                        buttons.result(div().text_xs().text_color(danger).child(prose(error)))
                    })
                    .when(has_records, |buttons| {
                        buttons.aux_danger(
                            Button::new("crash-delete-all")
                                .label(t!("lock_ui.crash.delete_all"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_delete_all(window, cx)
                                })),
                        )
                    })
                    .status(div().text_xs().child(self.notice.clone()))
                    .close("crash-close"),
            )
    }
}
