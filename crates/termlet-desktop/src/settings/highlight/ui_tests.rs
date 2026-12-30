//! 设置“关键词高亮”页的界面：规则清单（预设的名称、添加预设的位置、满了不能再加、“⋯”中的操作、拖动排序与按 Esc
//! 取消、指针停着时的命中数）与编辑框（改名称、方式、颜色与背景色，添加时写明还缺什么，删除），以及保存后的内容。

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, MouseButton, Pixels, ScrollDelta, TestAppContext,
    point, px, size,
};
use termlet_core::model::{HIGHLIGHT_PRESETS, HighlightRule, HighlightSettings};

use crate::app_state::AppState;
use crate::i18n::{Language, set_language};
use crate::settings::Page;
use crate::testkit::{drag_and_hold, open_workspace_sized};

/// 打开主窗口（1280 × 800，编辑框整个放得下）与设置的“关键词高亮”页。
fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
    let handle = open_workspace_sized(cx, size(px(1280.), px(800.)));
    set_language(Language::ZhCn);
    open_page(cx, handle);
    handle
}

fn open_page(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("open-settings", cx);
        window.render_frame(cx);
        window.click(Page::Colors.nav_id(), cx);
        window.render_frame(cx);
        window.within("settings-colors-tabs").click(1usize, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn with_rules(cx: &mut TestAppContext, rules: Vec<HighlightRule>) {
    cx.update(|cx| {
        AppState::store(cx)
            .update_settings(|s| s.highlight.rules = rules)
            .unwrap();
    });
}

fn saved(cx: &mut TestAppContext) -> HighlightSettings {
    cx.update(|cx| AppState::store(cx).settings().highlight)
}

fn save(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-save", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn preset_pattern(id: &str) -> String {
    HIGHLIGHT_PRESETS
        .iter()
        .find(|p| p.id == id)
        .unwrap()
        .pattern
        .to_string()
}

fn rule(pattern: &str, color: &str) -> HighlightRule {
    HighlightRule {
        pattern: pattern.into(),
        color: color.into(),
        enabled: true,
        ..Default::default()
    }
}

/// 第 `key` 行显示的名称。
fn name_of(cx: &mut TestAppContext, handle: AnyWindowHandle, key: usize) -> String {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window
            .find(("highlight-name", key))
            .label()
            .unwrap_or_default()
            .to_string()
    })
    .unwrap()
}

fn row_bounds(cx: &mut TestAppContext, handle: AnyWindowHandle, key: usize) -> Bounds<Pixels> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(("highlight-row", key)).bounds()
    })
    .unwrap()
}

/// 点第 `key` 行的“⋯”，选菜单中的第 `item` 项（编辑、创建副本、上移、下移，分隔线，删除）。
fn row_menu(cx: &mut TestAppContext, handle: AnyWindowHandle, key: usize, item: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("highlight-more", key), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(item, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 点编辑框中文字颜色（`background` 时背景色）的下拉，选第 `item` 项：0 “不改变 / 无”，2 组名、3–8 自动，10 组名、
/// 11–16 深色，18 组名、19–24 亮色，26 “自定义颜色…”（分隔线也占一项）。
fn choose_color(cx: &mut TestAppContext, handle: AnyWindowHandle, background: bool, item: usize) {
    let id = if background {
        "highlight-edit-background"
    } else {
        "highlight-edit-color"
    };
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // 菜单比窗口高时可以滚动：靠后的项先滚到底
        if item > 12 {
            window.within("popup-menu").scroll(
                0usize,
                ScrollDelta::Pixels(point(px(0.), px(-5000.))),
                cx,
            );
            window.render_frame(cx);
        }
        window.within("popup-menu").click(item, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn is_open(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("highlight-edit-ok").is_some()
    })
    .unwrap()
}

// 清单中预设的行显示预设名；“添加预设规则”的菜单中已在清单里的打勾、不能再加；加入的预设按预设的先后插入
// （MAC 在 IPv4 之后，网址在最前），保存后记下默认规则的版本
#[gpui_kit::test]
fn presets_are_named_and_inserted_in_order(cx: &mut TestAppContext) {
    let handle = open(cx);
    // 默认 5 条：错误、警告、成功、IPv6、IPv4（行号 0–4）
    assert_eq!(name_of(cx, handle, 0), "错误关键词");
    assert_eq!(name_of(cx, handle, 3), "IPv6 地址");
    // 菜单按预设的先后：网址、错误、警告、成功、IPv6、IPv4、MAC、UUID、日期与时间、数字。错误已在清单中（打勾、
    // 禁用），点了不加、菜单不关；再点 MAC，之后另开一次菜单点网址
    for items in [&[1usize, 6][..], &[0]] {
        click(cx, handle, "highlight-add-preset");
        for &item in items {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.within("popup-menu").click(item, cx);
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    }
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(("highlight-row", 7usize)).is_none(),
            "错误关键词已在清单中，没加"
        );
    })
    .unwrap();
    assert_eq!(name_of(cx, handle, 5), "MAC 地址");
    assert!(
        row_bounds(cx, handle, 6).origin.y < row_bounds(cx, handle, 0).origin.y,
        "网址插在最前"
    );
    assert!(
        row_bounds(cx, handle, 5).origin.y > row_bounds(cx, handle, 4).origin.y,
        "MAC 插在 IPv4 之后"
    );
    save(cx, handle);
    let ids = [
        "url", "errors", "warnings", "success", "ipv6", "ipv4", "mac",
    ];
    let saved = saved(cx);
    assert_eq!(
        saved
            .rules
            .iter()
            .map(|r| r.pattern.clone())
            .collect::<Vec<_>>(),
        ids.map(preset_pattern).to_vec(),
        "保存后的顺序与预设的先后相同"
    );
    assert_eq!(saved.rules_version, Some(HighlightSettings::RULES_VERSION));
}

// 规则满 50 条时“添加规则”与“添加预设规则”都禁用，点了也不出菜单；“⋯”中的“创建副本”也不能点
#[gpui_kit::test]
fn adding_is_disabled_when_the_rules_are_full(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1280.), px(800.)));
    set_language(Language::ZhCn);
    with_rules(
        cx,
        (0..50)
            .map(|i| rule(&format!("keyword{i}"), "blue"))
            .collect(),
    );
    open_page(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("highlight-add").disabled(), Some(true));
        assert_eq!(window.find("highlight-add-preset").disabled(), Some(true));
        window.click("highlight-add-preset", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none(), "满了不出菜单");
    })
    .unwrap();
    // 创建副本：不能点，点了也不加
    row_menu(cx, handle, 0, 1);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("highlight-row", 50usize)).is_none());
    })
    .unwrap();
}

// 迁移：0.3.3 之前保存的、从没改过的 4 条默认规则读出来是新的默认（清单中有 IPv6 一行）；在“⋯”中删掉 IPv6 并保存
// 后，保存的内容带版本标记，再读出来不会把 IPv6 加回来
#[gpui_kit::test]
fn old_default_rules_are_upgraded_and_stay_edited(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1280.), px(800.)));
    set_language(Language::ZhCn);
    let old = r#"{"enabled":true,"rules":[
        {"pattern":"\\b(error|errors|fail|failed|failure|fatal|panic|denied|refused|exception|critical)\\b","regex":true,"caseSensitive":false,"color":"red","enabled":true},
        {"pattern":"\\b(warn|warning|warnings|deprecated)\\b","regex":true,"caseSensitive":false,"color":"yellow","enabled":true},
        {"pattern":"\\b(ok|success|successful|succeeded|passed)\\b","regex":true,"caseSensitive":false,"color":"green","enabled":true},
        {"pattern":"\\b(?:\\d{1,3}\\.){3}\\d{1,3}(?:/\\d{1,2})?\\b","regex":true,"caseSensitive":false,"color":"cyan","enabled":true}]}"#;
    let upgraded: HighlightSettings = serde_json::from_str(old).unwrap();
    assert_eq!(upgraded, HighlightSettings::default());
    cx.update(|cx| {
        AppState::store(cx)
            .update_settings(|s| s.highlight = upgraded)
            .unwrap();
    });
    open_page(cx, handle);
    assert_eq!(name_of(cx, handle, 3), "IPv6 地址");
    row_menu(cx, handle, 3, 5);
    save(cx, handle);
    let saved = saved(cx);
    assert_eq!(saved.rules.len(), 4);
    assert_eq!(saved.rules_version, Some(2));
    let json = serde_json::to_string(&saved).unwrap();
    let reread: HighlightSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(
        reread.rules, saved.rules,
        "带了版本标记，不再把 IPv6 加回来"
    );
}

// “⋯”中的创建副本插在这一条后面；上移、下移；勾选框直接启停，不打开编辑框
#[gpui_kit::test]
fn row_menu_duplicates_and_moves(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1280.), px(800.)));
    set_language(Language::ZhCn);
    with_rules(
        cx,
        vec![rule("a", "red"), rule("b", "green"), rule("c", "blue")],
    );
    open_page(cx, handle);
    // 第 0 行（a）创建副本：a a b c
    row_menu(cx, handle, 0, 1);
    // 第 2 行（c）上移：a a c b
    row_menu(cx, handle, 2, 2);
    // 第 0 行（a）下移：a a c b（与副本对调，内容不变）；第 1 行（b）下移到底：已在最后，不能点
    row_menu(cx, handle, 0, 3);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("highlight-enabled", 1usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!is_open(cx, handle), "点勾选框不打开编辑框");
    save(cx, handle);
    let rules = saved(cx).rules;
    let patterns: Vec<&str> = rules.iter().map(|r| r.pattern.as_str()).collect();
    assert_eq!(patterns, ["a", "a", "c", "b"]);
    assert!(!rules[3].enabled, "第 1 行（b）停用");
    assert!(rules[..3].iter().all(|r| r.enabled));
}

// 拖动一行放到别的行的上半：放在它前面
#[gpui_kit::test]
fn rows_are_reordered_by_dragging(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1280.), px(800.)));
    set_language(Language::ZhCn);
    with_rules(
        cx,
        vec![rule("a", "red"), rule("b", "green"), rule("c", "blue")],
    );
    open_page(cx, handle);
    let from = row_bounds(cx, handle, 2);
    let to = row_bounds(cx, handle, 0);
    cx.update_window(handle, |_, window, cx| {
        let start = point(from.origin.x + px(120.), from.center().y);
        let end = point(to.origin.x + px(120.), to.origin.y + to.size.height / 4.);
        window.drag(start, end, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    save(cx, handle);
    let patterns: Vec<String> = saved(cx).rules.into_iter().map(|r| r.pattern).collect();
    assert_eq!(patterns, ["c", "a", "b"]);
}

// 拖动中按 Esc 取消：插入线去掉，松开也不改先后
#[gpui_kit::test]
fn escape_cancels_a_drag(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1280.), px(800.)));
    set_language(Language::ZhCn);
    with_rules(
        cx,
        vec![rule("a", "red"), rule("b", "green"), rule("c", "blue")],
    );
    open_page(cx, handle);
    let from = row_bounds(cx, handle, 2);
    let to = row_bounds(cx, handle, 0);
    let end = point(to.origin.x + px(120.), to.origin.y + to.size.height / 4.);
    cx.update_window(handle, |_, window, cx| {
        let start = point(from.origin.x + px(120.), from.center().y);
        drag_and_hold(window, start, end, cx);
        assert!(
            window.try_find("highlight-drop-line").is_some(),
            "拖动中有插入线"
        );
        window.press("escape", cx);
        assert!(!cx.has_active_drag(), "Esc 结束拖动");
        window.render_frame(cx);
        assert!(
            window.try_find("highlight-drop-line").is_none(),
            "插入线去掉"
        );
        window.pointer_up(end, MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    save(cx, handle);
    let patterns: Vec<String> = saved(cx).rules.into_iter().map(|r| r.pattern).collect();
    assert_eq!(patterns, ["a", "b", "c"], "松开不改先后");
}

// 指针停在一行上时行尾写示例文字中它命中几处（与终端一样，被靠上的规则占了的不算）
#[gpui_kit::test]
fn hovering_a_row_shows_its_hits(cx: &mut TestAppContext) {
    let handle = open(cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("highlight-hits", 0usize)).is_none());
        window.hover(("highlight-row", 0usize), cx);
        window.render_frame(cx);
        // 示例文字中的错误关键词：ERROR、refused
        assert_eq!(
            window.find(("highlight-hits", 0usize)).label(),
            Some("2 处")
        );
        window.hover(("highlight-row", 4usize), cx);
        window.render_frame(cx);
        assert!(window.try_find(("highlight-hits", 0usize)).is_none());
        // IPv4：10.0.0.12（:5432 不算）
        assert_eq!(
            window.find(("highlight-hits", 4usize)).label(),
            Some("1 处")
        );
    })
    .unwrap();
}

// 编辑框：点一行打开，改名称、改成按关键词、文字选亮色、背景选黄色，点“完成”后清单中显示新名称；取消不改
#[gpui_kit::test]
fn editor_changes_a_rule(cx: &mut TestAppContext) {
    let handle = open(cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("highlight-row", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(is_open(cx, handle));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("highlight-edit-ok").label(), Some("完成"));
        assert_eq!(
            window.find("highlight-edit-name").placeholder(),
            Some("警告关键词"),
            "没起名的预设：名称框中淡淡地写着预设名"
        );
        window.click("highlight-edit-name", cx);
        window.input("告警", cx);
        // 改成按关键词：标签跟着变
        window.within("highlight-edit-mode").click(0usize, cx);
        window.render_frame(cx);
        window.click("highlight-edit-pattern", cx);
        window.press("secondary-a", cx);
        window.input("WARN", cx);
        window.render_frame(cx);
    })
    .unwrap();
    choose_color(cx, handle, false, 21);
    choose_color(cx, handle, true, 5);
    click(cx, handle, "highlight-edit-ok");
    assert!(!is_open(cx, handle));
    assert_eq!(name_of(cx, handle, 1), "告警");
    // 再打开、改个名，取消：不改
    cx.update_window(handle, |_, window, cx| {
        window.click(("highlight-row", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("highlight-edit-name", cx);
        window.input("不要", cx);
    })
    .unwrap();
    click(cx, handle, "highlight-edit-cancel");
    assert_eq!(name_of(cx, handle, 1), "告警");
    save(cx, handle);
    let rule = saved(cx).rules[1].clone();
    assert_eq!(rule.name, "告警");
    assert_eq!(rule.pattern, "WARN");
    assert!(!rule.regex);
    assert_eq!(rule.color, "brightYellow");
    assert_eq!(rule.background, "yellow");
}

// 添加：空的点“添加”写明缺关键词；正则写错时框下写错误、点了写明要改；文字颜色选“不改变”、背景选“无”时写明至少
// 选一个；都好了加在最后。编辑框中的“删除这条规则”删掉这一行
#[gpui_kit::test]
fn editor_says_what_is_missing_and_deletes(cx: &mut TestAppContext) {
    let handle = open(cx);
    click(cx, handle, "highlight-add");
    assert!(is_open(cx, handle));
    let problem = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find("highlight-edit-problem")
                .and_then(|p| p.label().map(str::to_string))
        })
        .unwrap()
    };
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("highlight-edit-ok").label(), Some("添加"));
        assert!(
            window.try_find("highlight-edit-delete").is_none(),
            "添加时没有删除"
        );
    })
    .unwrap();
    click(cx, handle, "highlight-edit-ok");
    assert_eq!(problem(cx).as_deref(), Some("请填写关键词。"));
    cx.update_window(handle, |_, window, cx| {
        window.within("highlight-edit-mode").click(1usize, cx);
        window.click("highlight-edit-pattern", cx);
        window.input("(", cx);
        window.render_frame(cx);
        assert!(window.try_find("highlight-edit-invalid").is_some());
    })
    .unwrap();
    click(cx, handle, "highlight-edit-ok");
    assert_eq!(problem(cx).as_deref(), Some("正则表达式无效，改好后再点。"));
    cx.update_window(handle, |_, window, cx| {
        window.click("highlight-edit-pattern", cx);
        window.press("secondary-a", cx);
        window.input(r"\bORA-\d{5}\b", cx);
        window.render_frame(cx);
    })
    .unwrap();
    choose_color(cx, handle, false, 0);
    click(cx, handle, "highlight-edit-ok");
    assert_eq!(problem(cx).as_deref(), Some("文字颜色与背景色至少选一个。"));
    assert!(is_open(cx, handle));
    choose_color(cx, handle, true, 3);
    click(cx, handle, "highlight-edit-ok");
    assert!(!is_open(cx, handle));
    assert_eq!(
        name_of(cx, handle, 5),
        r"\bORA-\d{5}\b",
        "没起名时显示关键词"
    );

    // 删除第 0 行（错误关键词）
    cx.update_window(handle, |_, window, cx| {
        window.click(("highlight-row", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    click(cx, handle, "highlight-edit-delete");
    assert!(!is_open(cx, handle));
    save(cx, handle);
    let rules = saved(cx).rules;
    assert_eq!(rules.len(), 5);
    assert_eq!(rules[0].pattern, preset_pattern("warnings"));
    let added = rules.last().unwrap();
    assert_eq!(added.pattern, r"\bORA-\d{5}\b");
    assert!(added.regex && added.enabled);
    assert_eq!(
        (added.color.as_str(), added.background.as_str()),
        ("", "red")
    );
}

// 文字颜色选“自定义颜色…”：从现在显示的颜色开始（存成 #rrggbb），打开取色器、焦点在色值框中；输入色值回车只确认颜色
#[gpui_kit::test]
fn editor_takes_a_custom_color(cx: &mut TestAppContext) {
    let handle = open(cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("highlight-row", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    choose_color(cx, handle, false, 26);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("secondary-a", cx);
        window.input("#ff8800", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(is_open(cx, handle), "回车只确认颜色，编辑框还开着");
    click(cx, handle, "highlight-edit-ok");
    save(cx, handle);
    assert_eq!(saved(cx).rules[0].color, "#ff8800");
}

// 自定义颜色输入色值回车后，焦点回到编辑框里（不落到已经关上的取色器上）：按 Esc 关闭编辑框
#[gpui_kit::test]
fn escape_closes_the_editor_after_a_custom_color(cx: &mut TestAppContext) {
    let handle = open(cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("highlight-row", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    choose_color(cx, handle, false, 26);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("secondary-a", cx);
        window.input("#ff8800", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(is_open(cx, handle));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!is_open(cx, handle), "Esc 关闭编辑框");
}

// 规则中不认识的颜色与字段（以后的版本写的）：改了别的规则保存时这一条原样保留；打开编辑框点“完成”也保留
#[gpui_kit::test]
fn unknown_colors_and_fields_are_kept(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1280.), px(800.)));
    set_language(Language::ZhCn);
    let mut future = rule("slow", "dim");
    future.background = "glow".into();
    future
        .extra
        .insert("style".into(), serde_json::json!({"bold": true}));
    with_rules(cx, vec![future.clone(), rule("ok", "green")]);
    open_page(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("highlight-row", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    click(cx, handle, "highlight-edit-ok");
    cx.update_window(handle, |_, window, cx| {
        window.click(("highlight-row", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    choose_color(cx, handle, false, 5);
    click(cx, handle, "highlight-edit-ok");
    save(cx, handle);
    let rules = saved(cx).rules;
    assert_eq!(rules[0], future);
    assert_eq!(rules[1].color, "yellow");
}

#[test]
fn moving_items() {
    use super::move_item;
    let moved = |from, to, after| {
        let mut items = vec!['a', 'b', 'c', 'd'];
        let changed = move_item(&mut items, from, to, after);
        (changed, items.into_iter().collect::<String>())
    };
    assert_eq!(moved(0, 2, false), (true, "bacd".into()));
    assert_eq!(moved(0, 2, true), (true, "bcad".into()));
    assert_eq!(moved(3, 1, false), (true, "adbc".into()));
    assert_eq!(moved(1, 0, true), (false, "abcd".into()), "放回原处");
    assert_eq!(moved(1, 2, false), (false, "abcd".into()), "放回原处");
    assert_eq!(moved(1, 1, true), (false, "abcd".into()));
}
