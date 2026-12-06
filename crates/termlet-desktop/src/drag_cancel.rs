//! 拖动中按 Esc 取消：GPUI 自己不在 Esc 时结束拖动，各处在拖动开始（`on_drag` 的回调）时把跟着指针的视图包进
//! [`EscapeCancels`]。

use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, KeystrokeEvent, Render, Subscription,
    Window,
};

/// 拖动时跟着指针的视图，外面包一层：拖动期间拦下开始拖动的窗口的 Esc，结束拖动，Esc 不再传给焦点所在的终端、
/// 输入框等。拦截在快捷键分发之前（应用级的，只管这个窗口）；它随这个视图丢弃，也就是在拖动结束（放下、取消）时。
/// 拖动结束后各处照常在重绘时清掉插入线与放置的高亮（看 `has_active_drag`），松开也不再放下。
pub(crate) struct EscapeCancels<V> {
    preview: Entity<V>,
    _escape: Subscription,
}

impl<V: Render> EscapeCancels<V> {
    /// 包住 `preview`，返回交给 GPUI 的视图。
    pub(crate) fn wrap(preview: Entity<V>, window: &Window, cx: &mut App) -> Entity<Self> {
        let own = window.window_handle();
        let escape = cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
            if window.window_handle() == own
                && event.keystroke.key == "escape"
                && cx.has_active_drag()
            {
                cx.stop_propagation();
                cx.stop_active_drag(window);
            }
        });
        cx.new(|_| Self {
            preview,
            _escape: escape,
        })
    }
}

impl<V: Render> Render for EscapeCancels<V> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.preview.clone()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
    use gpui_kit::{
        Bounds, FocusHandle, InteractiveElement as _, KeyDownEvent, MouseButton,
        ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestAppContext,
        TestSupportExt as _, WindowBounds, WindowOptions, div, point, px, size,
    };

    use super::*;

    struct Dragged;

    struct Preview;

    impl Render for Preview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size(px(20.))
        }
    }

    /// 焦点所在的根元素记下收到几次 Esc，里面有一个可以拖动的方块。
    struct Harness {
        focus: FocusHandle,
        escapes: usize,
    }

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("root")
                .track_focus(&self.focus)
                .size_full()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| {
                    if event.keystroke.key == "escape" {
                        this.escapes += 1;
                    }
                }))
                .child(div().id("source").test_support().size(px(40.)).on_drag(
                    Dragged,
                    |_, _, window, cx| {
                        let preview = cx.new(|_| Preview);
                        EscapeCancels::wrap(preview, window, cx)
                    },
                ))
        }
    }

    // 拖动中按 Esc：结束拖动，焦点所在处收不到这个 Esc；不在拖动时 Esc 照常传过去
    #[gpui_kit::test]
    fn escape_ends_the_drag_and_stops_there(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                size(px(320.), px(240.)),
            ))),
            ..Default::default()
        };
        let (handle, harness) = cx
            .update(|cx| {
                gpui_kit::open_window(options, cx, |window, cx| {
                    let focus = cx.focus_handle();
                    focus.focus(window, cx);
                    cx.new(|_| Harness { focus, escapes: 0 })
                })
            })
            .unwrap();
        cx.run_until_parked();
        let end = point(px(200.), px(150.));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let start = window.find("source").bounds().center();
            crate::testkit::drag_and_hold(window, start, end, cx);
            assert!(cx.has_active_drag(), "拖动中");
            window.press("escape", cx);
            assert!(!cx.has_active_drag(), "Esc 结束拖动");
            assert_eq!(harness.read(cx).escapes, 0, "Esc 不再传给焦点所在处");
            window.pointer_up(end, MouseButton::Left, cx);
            window.press("escape", cx);
            assert_eq!(harness.read(cx).escapes, 1, "不在拖动时照常传过去");
        })
        .unwrap();
    }
}
