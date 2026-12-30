use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, IntoElement, Render, TestAppContext, Window, div, px};

use super::*;
use crate::ui_scale::DialogTitleExt as _;

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// 对话框的计数：`on_ok` 被调用几次、`on_close` 被调用几次；`on_ok` 返回 `close`。
#[derive(Default)]
struct Counts {
    ok: Cell<usize>,
    closed: Cell<usize>,
    own: Cell<usize>,
    close: Cell<bool>,
}

fn open(window: &mut Window, cx: &mut gpui_kit::App, counts: Rc<Counts>, own: bool) {
    window.open_dialog(cx, move |dialog, _, _| {
        let (ok, closed, clicked) = (counts.clone(), counts.clone(), counts.clone());
        let buttons = DialogButtons::new()
            .aux(Button::new("t-aux").label("辅助"))
            .cancel("t-cancel");
        let buttons = if own {
            buttons.commit(
                Button::new("t-ok")
                    .label("保存")
                    .on_click(move |_, _, _| clicked.own.set(clicked.own.get() + 1)),
            )
        } else {
            buttons.confirm(Button::new("t-ok").label("保存"))
        };
        dialog
            .titled("对话框")
            .w(px(600.))
            .child(div().h(px(40.)))
            .footer(buttons)
            .on_ok(move |_, _, _| {
                ok.ok.set(ok.ok.get() + 1);
                ok.close.get()
            })
            .on_close(move |_, _, _| closed.closed.set(closed.closed.get() + 1))
    });
}

fn window(cx: &mut TestAppContext) -> gpui_kit::AnyWindowHandle {
    cx.update(gpui_kit::init);
    let (handle, _) =
        crate::testkit::open_window(cx, Default::default(), |_, cx| cx.new(|_| Empty)).unwrap();
    handle
}

// 点“取消”与按 Esc 都经 Cancel 动作关闭，`on_close` 照常触发（`window.close_dialog` 不触发它）
#[gpui_kit::test]
fn cancel_and_escape_run_on_close(cx: &mut TestAppContext) {
    let handle = window(cx);
    let counts = Rc::new(Counts::default());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        open(window, cx, counts.clone(), false);
        window.render_frame(cx);
        window.click("t-cancel", cx);
        window.render_frame(cx);
        assert!(window.try_find("t-ok").is_none(), "点取消后关闭");
        assert_eq!(counts.closed.get(), 1);
        assert_eq!(counts.ok.get(), 0);

        open(window, cx, counts.clone(), false);
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("t-ok").is_none(), "按 Esc 后关闭");
        assert_eq!(counts.closed.get(), 2);
    })
    .unwrap();
}

// 主按钮派发 Confirm：`on_ok` 返回 false 时不关，返回 true 时关闭并触发 `on_close`
#[gpui_kit::test]
fn confirm_goes_through_on_ok(cx: &mut TestAppContext) {
    let handle = window(cx);
    let counts = Rc::new(Counts::default());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        open(window, cx, counts.clone(), false);
        window.render_frame(cx);
    })
    .unwrap();
    // gpui-kit 1.2 等第一帧后的延迟初始焦点落定后才放行 Confirm
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.click("t-ok", cx);
        window.render_frame(cx);
        assert_eq!(counts.ok.get(), 1);
        assert!(window.try_find("t-ok").is_some(), "on_ok 返回 false 时不关");
        assert_eq!(counts.closed.get(), 0);

        counts.close.set(true);
        window.click("t-ok", cx);
        window.render_frame(cx);
        assert_eq!(counts.ok.get(), 2);
        assert!(window.try_find("t-ok").is_none(), "on_ok 返回 true 时关闭");
        assert_eq!(counts.closed.get(), 1);
    })
    .unwrap();
}

// commit 的主按钮只执行自己的点击处理，不经 on_ok
#[gpui_kit::test]
fn commit_runs_its_own_handler(cx: &mut TestAppContext) {
    let handle = window(cx);
    let counts = Rc::new(Counts::default());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        open(window, cx, counts.clone(), true);
        window.render_frame(cx);
        window.click("t-ok", cx);
        window.render_frame(cx);
        assert_eq!(counts.own.get(), 1);
        assert_eq!(counts.ok.get(), 0);
    })
    .unwrap();
}

// 辅助操作在左，取消在主按钮左边紧挨着；按钮按文字的宽度，不各占一半
#[gpui_kit::test]
fn buttons_keep_their_order_and_width(cx: &mut TestAppContext) {
    let handle = window(cx);
    let counts = Rc::new(Counts::default());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        open(window, cx, counts.clone(), false);
        window.render_frame(cx);
        let aux = window.find("t-aux").bounds();
        let cancel = window.find("t-cancel").bounds();
        let ok = window.find("t-ok").bounds();
        assert!(aux.right() < cancel.left(), "辅助操作在取消左边");
        assert!(cancel.right() < ok.left(), "取消在主按钮左边");
        assert!(ok.left() - cancel.right() < px(16.), "取消紧挨主按钮");
        assert!(cancel.size.width < px(120.), "取消按文字的宽度：{cancel:?}");
        assert!(ok.size.width < px(120.), "主按钮按文字的宽度：{ok:?}");
    })
    .unwrap();
}

// 打开时焦点不停在左边的危险按钮上（gpui-kit 0.12 起对话框把焦点移到第一个控件）：按空格不按下它，Enter 照旧确认
#[gpui_kit::test]
fn opening_does_not_leave_focus_on_a_button(cx: &mut TestAppContext) {
    let handle = window(cx);
    let counts = Rc::new(Counts::default());
    let discarded = Rc::new(Cell::new(0));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let (counts, discarded) = (counts.clone(), discarded.clone());
        window.open_dialog(cx, move |dialog, _, _| {
            let (ok, discarded) = (counts.clone(), discarded.clone());
            dialog
                .titled("对话框")
                .w(px(600.))
                .footer(
                    DialogButtons::new()
                        .aux_danger(
                            Button::new("t-discard")
                                .label("放弃修改")
                                .on_click(move |_, _, _| discarded.set(discarded.get() + 1)),
                        )
                        .cancel("t-cancel")
                        .confirm(Button::new("t-ok").label("保存")),
                )
                .on_ok(move |_, _, _| {
                    ok.ok.set(ok.ok.get() + 1);
                    false
                })
        });
    })
    .unwrap();
    for _ in 0..3 {
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(handle, |_, window, cx| {
        window.press("space", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(discarded.get(), 0, "空格没有按下“放弃修改”");
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("t-ok").is_some(), "对话框还开着");
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(counts.ok.get(), 1, "Enter 确认");
    assert_eq!(discarded.get(), 0);
}

// 确认类的对话框（focus_buttons）：打开时焦点不落在正文的复选框上，空格不勾上它，Enter 照旧确认
#[gpui_kit::test]
fn confirmation_keeps_focus_off_the_body(cx: &mut TestAppContext) {
    let handle = window(cx);
    let counts = Rc::new(Counts::default());
    let checked = Rc::new(Cell::new(false));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let (counts, checked) = (counts.clone(), checked.clone());
        window.open_dialog(cx, move |dialog, _, _| {
            let (ok, toggle) = (counts.clone(), checked.clone());
            dialog
                .titled("关闭窗口")
                .w(px(600.))
                .child(
                    Checkbox::new("t-dont-ask")
                        .label("以后不再询问")
                        .checked(checked.get())
                        .on_click(move |value: &bool, _, _| toggle.set(*value)),
                )
                .footer(
                    DialogButtons::new()
                        .focus_buttons()
                        .cancel("t-cancel")
                        .confirm(Button::new("t-ok").label("关闭")),
                )
                .on_ok(move |_, _, _| {
                    ok.ok.set(ok.ok.get() + 1);
                    false
                })
        });
    })
    .unwrap();
    for _ in 0..3 {
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(handle, |_, window, cx| {
        window.press("space", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!checked.get(), "空格没有勾上正文的复选框");
    cx.update_window(handle, |_, window, cx| {
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(counts.ok.get(), 1, "Enter 确认");
}
