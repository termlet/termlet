//! 快捷命令栏的界面测试：拖动按钮调整先后（与侧边栏同一份顺序，侧边栏随之改变）、单击照旧发送、拖到栏外或按 Esc 取消、
//! 拖动中用滚轮滚到放不下的按钮。

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, InputEvent, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, TestAppContext, Window, point, px,
};
use termlet_core::id::SnippetId;
use termlet_core::model::Snippet;
use termlet_core::snippet_order;
use termlet_core::store::Position;

use crate::app_state::AppState;
use crate::testkit::open_workspace;

fn add(cx: &mut TestAppContext, group: &str, name: &str) -> SnippetId {
    cx.update(|cx| {
        AppState::store(cx)
            .create(
                Snippet {
                    name: name.into(),
                    group: group.into(),
                    content: format!("echo {name}\n"),
                    ..Default::default()
                },
                None,
                Position::Last,
            )
            .unwrap()
    })
}

/// 打开主窗口，切到侧边栏的“快捷命令”页，显示快捷命令栏。
fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
    let handle = open_workspace(cx);
    cx.update(super::bar::toggle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("sidebar-pages").click(1usize, cx);
    })
    .unwrap();
    cx.run_until_parked();
    handle
}

/// 存储中的顺序：每个分组一行，`分组: 名称 名称`（未分组写作 `-`）。
fn layout(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        let store = AppState::store(cx);
        let list = store.list::<Snippet>();
        let order = store.settings().snippets.group_order;
        snippet_order::grouped(&list, &order)
            .into_iter()
            .map(|(group, members)| {
                let names: Vec<&str> = members.iter().map(|s| s.doc.name.as_str()).collect();
                let group = if group.is_empty() { "-" } else { &group };
                format!("{group}: {}", names.join(" "))
            })
            .collect()
    })
}

fn bar_button(id: &SnippetId) -> SharedString {
    format!("snippet-bar-{id}").into()
}

/// 界面上的顺序（名称）：侧边栏的行从上到下、栏上的按钮从左到右。
fn on_screen(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    snippets: &[(&SnippetId, &str)],
) -> (Vec<String>, Vec<String>) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let sorted = |key: &dyn Fn(&SnippetId) -> Pixels| {
            let mut named: Vec<(Pixels, String)> = snippets
                .iter()
                .map(|(id, name)| (key(id), name.to_string()))
                .collect();
            named.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            named.into_iter().map(|(_, name)| name).collect::<Vec<_>>()
        };
        let rows = sorted(&|id| {
            window
                .find(SharedString::from(format!("snippet-row-{id}")))
                .bounds()
                .top()
        });
        let buttons = sorted(&|id| window.find(bar_button(id)).bounds().left());
        (rows, buttons)
    })
    .unwrap()
}

/// 按钮 `id` 上横向相对位置 `x` 处（0 在左沿）。
fn spot(window: &mut Window, id: &SnippetId, x: f32) -> Point<Pixels> {
    let bounds = window.find(bar_button(id)).bounds();
    point(bounds.left() + bounds.size.width * x, bounds.center().y)
}

/// 在栏上从按钮 `from` 的中间拖到按钮 `to` 上横向相对位置 `x` 处放下。
fn drag_in_bar(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    from: &SnippetId,
    to: &SnippetId,
    x: f32,
) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let start = spot(window, from, 0.5);
        let end = spot(window, to, x);
        window.drag(start, end, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 派发一个鼠标事件并画一帧（按下、移动、松开分开做，中间可以检查、按 Esc）。
fn mouse(window: &mut Window, event: impl InputEvent, cx: &mut App) {
    window.dispatch_event(event.to_platform_input(), cx);
    window.render_frame(cx);
}

fn press_at(window: &mut Window, position: Point<Pixels>, cx: &mut App) {
    let event = MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    mouse(window, event, cx);
}

fn move_to(window: &mut Window, position: Point<Pixels>, cx: &mut App) {
    let event = MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    };
    mouse(window, event, cx);
}

fn release_at(window: &mut Window, position: Point<Pixels>, cx: &mut App) {
    let event = MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
    };
    mouse(window, event, cx);
}

// 组内拖到前面；拖到别组的快捷命令后面即移到那一组；分组交界的空隙挨着自己的分组时留在原组。侧边栏与栏都按新的顺序
#[gpui_kit::test]
fn dragging_in_the_bar_reorders_the_sidebar_too(cx: &mut TestAppContext) {
    let handle = open(cx);
    let n1 = add(cx, "", "n1");
    let a1 = add(cx, "a", "a1");
    let a2 = add(cx, "a", "a2");
    let b1 = add(cx, "b", "b1");
    cx.run_until_parked();
    let all = [(&n1, "n1"), (&a1, "a1"), (&a2, "a2"), (&b1, "b1")];
    assert_eq!(layout(cx), ["-: n1", "a: a1 a2", "b: b1"]);
    let order = |names: &[&str]| -> (Vec<String>, Vec<String>) {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        (names.clone(), names)
    };

    drag_in_bar(cx, handle, &a2, &a1, 0.25);
    assert_eq!(layout(cx), ["-: n1", "a: a2 a1", "b: b1"], "放在 a1 前面");
    assert_eq!(
        on_screen(cx, handle, &all),
        order(&["n1", "a2", "a1", "b1"])
    );

    drag_in_bar(cx, handle, &n1, &b1, 0.75);
    assert_eq!(
        layout(cx),
        ["a: a2 a1", "b: b1 n1"],
        "放在 b1 后面，移到分组 b"
    );
    let moved = cx.update(|cx| AppState::store(cx).get::<Snippet>(&n1).unwrap());
    assert_eq!(moved.doc.group, "b");
    assert_eq!(
        on_screen(cx, handle, &all),
        order(&["a2", "a1", "b1", "n1"])
    );

    drag_in_bar(cx, handle, &a2, &b1, 0.25);
    assert_eq!(
        layout(cx),
        ["a: a1 a2", "b: b1 n1"],
        "b1 前面的空隙挨着 a1：留在分组 a，排到最后"
    );
    assert_eq!(
        on_screen(cx, handle, &all),
        order(&["a1", "a2", "b1", "n1"])
    );
}

// 拖动没超过阈值（按住不动）时松开是单击，照旧发送（没有终端时提示）；拖动后在按钮上松开不算单击
#[gpui_kit::test]
fn click_still_sends_and_a_drag_is_not_a_click(cx: &mut TestAppContext) {
    let handle = open(cx);
    let a1 = add(cx, "", "a1");
    let a2 = add(cx, "", "a2");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let start = spot(window, &a1, 0.5);
        press_at(window, start, cx);
        move_to(window, start + point(px(4.), px(0.)), cx);
        assert!(cx.has_active_drag(), "移动超过阈值：开始拖动");
        release_at(window, start + point(px(4.), px(0.)), cx);
        assert!(window.notifications(cx).is_empty(), "拖动后松开不发送");
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(layout(cx), ["-: a1 a2"], "放在自己身上：不动");

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(bar_button(&a2), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            window.notifications(cx).len(),
            1,
            "单击照旧发送：没有终端时提示"
        );
    })
    .unwrap();
    assert_eq!(layout(cx), ["-: a1 a2"]);
}

// 拖动中画插入线；拖到栏外不画，在那里放下不改顺序；按 Esc 结束拖动，之后在按钮上松开也不改、不算单击
#[gpui_kit::test]
fn dragging_out_of_the_bar_or_pressing_escape_cancels(cx: &mut TestAppContext) {
    let handle = open(cx);
    let a1 = add(cx, "", "a1");
    let a2 = add(cx, "", "a2");
    cx.run_until_parked();
    let line = "snippet-bar-drop-line";

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let start = spot(window, &a2, 0.5);
        let target = spot(window, &a1, 0.25);
        press_at(window, start, cx);
        // 第一次移动超过阈值时才开始拖动，放在哪里从下一次移动算起
        move_to(window, start + point(px(4.), px(0.)), cx);
        move_to(window, target, cx);
        assert!(window.try_find(line).is_some(), "在 a1 的左半：画插入线");
        let outside = point(
            target.x,
            window.find("snippet-bar").bounds().top() - px(200.),
        );
        move_to(window, outside, cx);
        assert!(window.try_find(line).is_none(), "拖到栏外：不画插入线");
        release_at(window, outside, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(layout(cx), ["-: a1 a2"], "在栏外放下：不改");

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let start = spot(window, &a2, 0.5);
        let target = spot(window, &a1, 0.25);
        press_at(window, start, cx);
        // 第一次移动超过阈值时才开始拖动，放在哪里从下一次移动算起
        move_to(window, start + point(px(4.), px(0.)), cx);
        move_to(window, target, cx);
        assert!(window.try_find(line).is_some(), "再拖一次：画插入线");
        window.press("escape", cx);
        assert!(!cx.has_active_drag(), "Esc 结束拖动");
        window.render_frame(cx);
        assert!(window.try_find(line).is_none(), "Esc 后不画插入线");
        release_at(window, target, cx);
        assert!(window.notifications(cx).is_empty(), "松开不算单击");
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(layout(cx), ["-: a1 a2"], "按了 Esc：不改");
}

// 拖到两端不自动滚动（同侧边栏），拖动中用滚轮滚到放不下的按钮那里再放
#[gpui_kit::test]
fn wheel_scrolls_while_dragging(cx: &mut TestAppContext) {
    let handle = open(cx);
    let ids: Vec<SnippetId> = (0..20)
        .map(|ix| add(cx, "", &format!("快捷命令 {ix:02}")))
        .collect();
    cx.run_until_parked();
    let (first, last) = (&ids[0], &ids[19]);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let strip = window.find("snippet-bar-items").bounds();
        assert!(
            window.find(bar_button(last)).bounds().left() > strip.right(),
            "放不下：最后一个在右边外面"
        );
        let start = spot(window, first, 0.5);
        press_at(window, start, cx);
        move_to(window, start + point(px(4.), px(0.)), cx);
        window.scroll(
            "snippet-bar-items",
            gpui_kit::ScrollDelta::Lines(point(0., -100.)),
            cx,
        );
        window.render_frame(cx);
        let end = window.find(bar_button(last)).bounds();
        assert!(
            end.right() <= strip.right(),
            "拖动中滚到了最后：{end:?} / {strip:?}"
        );
        let target = spot(window, last, 0.75);
        move_to(window, target, cx);
        release_at(window, target, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let order = cx.update(|cx| AppState::store(cx).snippets_in_order());
    assert_eq!(&order[19].id, first, "放到了最后一个后面");
}
