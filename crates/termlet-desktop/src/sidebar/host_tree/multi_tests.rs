//! 侧边栏主机树多选、批量移动（拖动与“移到分组…”）、批量删除、导出与短右键菜单的 UI 测试。

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, Entity, Modifiers, Role, TestAppContext, point, px, size};
use termlet_core::id::{GroupId, HostId};
use termlet_core::model::{Group, Host, Workspace as SavedWorkspace};
use termlet_core::store::Position;

use super::*;
use crate::i18n::{Language, set_language};
use crate::testkit::{click_menu_in, expand_host_tree, menu_labels_in, open_workspace_sized};

fn add_group(cx: &mut TestAppContext, name: &str, parent: Option<&GroupId>) -> GroupId {
    cx.update(|cx| {
        AppState::store(cx)
            .create(
                Group {
                    name: name.into(),
                    ..Default::default()
                },
                parent.map(|p| p.as_str().to_string()),
                Position::Last,
            )
            .unwrap()
    })
}

fn add_host(cx: &mut TestAppContext, name: &str, parent: Option<&GroupId>) -> HostId {
    cx.update(|cx| {
        AppState::store(cx)
            .create(
                Host {
                    name: name.into(),
                    address: "10.0.0.1".into(),
                    username: "ops".into(),
                    ..Default::default()
                },
                parent.map(|p| p.as_str().to_string()),
                Position::Last,
            )
            .unwrap()
    })
}

fn host_tree(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Entity<HostTree> {
    cx.update_window(handle, |_, window, cx| {
        crate::Workspace::in_window(window, cx)
            .unwrap()
            .read(cx)
            .host_tree(cx)
    })
    .unwrap()
}

fn row_id(id: &HostId) -> String {
    format!("row-host-{id}")
}

fn group_row_id(id: &GroupId) -> String {
    format!("row-group-{id}")
}

fn ctrl_click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &str) {
    let id = id.to_string();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let mods = Modifiers::secondary_key(cx);
        window.click_with_modifiers(id, mods, cx);
    })
    .unwrap();
}

fn shift_click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &str) {
    let id = id.to_string();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let mods = Modifiers {
            shift: true,
            ..Default::default()
        };
        window.click_with_modifiers(id, mods, cx);
    })
    .unwrap();
}

fn click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &str) {
    let id = id.to_string();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
}

fn selected_hosts(tree: &Entity<HostTree>, cx: &mut TestAppContext) -> Vec<HostId> {
    cx.update(|cx| {
        let tree = tree.read(cx);
        if !tree.multi.is_empty() {
            tree.selected_multi_hosts()
        } else if let Some(RowKey::Host { id, .. }) = &tree.selected {
            vec![id.clone()]
        } else {
            Vec::new()
        }
    })
}

fn hosts_in(cx: &mut TestAppContext, parent: Option<&GroupId>) -> Vec<HostId> {
    let expected = parent.map(GroupId::as_str);
    cx.update(|cx| {
        AppState::store(cx)
            .list::<Host>()
            .into_iter()
            .filter(|h| h.parent.as_deref() == expected)
            .map(|h| h.id)
            .collect()
    })
}

/// Ctrl 点击加选 / 取消、Shift 跨分组连续选（跳过分组与折叠着的分组里的主机）、单击 / 方向键 / Esc / 点空白处清掉、
/// 搜索过滤掉或删除时从多选中去掉，且不选分组、工作区等别的行。
#[gpui_kit::test]
fn selection_ctrl_shift_clear_and_prune(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1024.), px(720.)));
    set_language(Language::ZhCn);

    let g1 = add_group(cx, "分组一", None);
    let g_folded = add_group(cx, "折叠组", None);
    let g2 = add_group(cx, "分组二", None);
    let h1 = add_host(cx, "alpha", Some(&g1));
    let h2 = add_host(cx, "beta", Some(&g1));
    let h_hidden = add_host(cx, "hidden", Some(&g_folded));
    let h3 = add_host(cx, "gamma", Some(&g2));
    let h4 = add_host(cx, "delta", None);
    let ws = cx.update(|cx| {
        AppState::store(cx)
            .create(
                SavedWorkspace {
                    name: "巡检".into(),
                    ..Default::default()
                },
                None,
                Position::Last,
            )
            .unwrap()
    });
    // 展开“主机”、分组一、分组二，保持“折叠组”折叠
    cx.update(|cx| {
        AppState::ui(cx).update(cx, |ui, cx| {
            ui.update(
                |state| {
                    state.expanded_groups.insert(HOSTS_SECTION.to_string());
                    state.expanded_groups.insert(WORKSPACES_SECTION.to_string());
                    state.expanded_groups.insert(g1.as_str().to_string());
                    state.expanded_groups.insert(g2.as_str().to_string());
                },
                cx,
            )
        });
    });
    cx.run_until_parked();
    let tree = host_tree(cx, handle);

    // 普通单击单选，Ctrl 加选与取消
    click(cx, handle, &row_id(&h1));
    assert_eq!(selected_hosts(&tree, cx), std::slice::from_ref(&h1));
    ctrl_click(cx, handle, &row_id(&h3));
    assert_eq!(selected_hosts(&tree, cx), [h1.clone(), h3.clone()]);
    ctrl_click(cx, handle, &row_id(&h4));
    assert_eq!(
        selected_hosts(&tree, cx),
        [h1.clone(), h3.clone(), h4.clone()]
    );
    // Ctrl 点击分组、工作区不会加入多选
    ctrl_click(cx, handle, &group_row_id(&g1));
    ctrl_click(cx, handle, &format!("row-workspace-{ws}"));
    assert_eq!(
        selected_hosts(&tree, cx),
        [h1.clone(), h3.clone(), h4.clone()],
        "多选只选主机，不选分组与工作区"
    );
    // Ctrl 取消其中一台
    ctrl_click(cx, handle, &row_id(&h3));
    assert_eq!(selected_hosts(&tree, cx), [h1.clone(), h4.clone()]);
    // 再取消一台退回单选，再取消最后一台变为空
    ctrl_click(cx, handle, &row_id(&h4));
    assert_eq!(selected_hosts(&tree, cx), std::slice::from_ref(&h1));
    assert!(cx.update(|cx| tree.read(cx).multi.is_empty()));
    ctrl_click(cx, handle, &row_id(&h1));
    assert!(selected_hosts(&tree, cx).is_empty());

    // Shift 跨分组连续选：包含展开着的 g1、g2 里的主机，跳过分组行，折叠着的 g_folded 里的不算
    click(cx, handle, &row_id(&h1));
    shift_click(cx, handle, &row_id(&h4));
    assert_eq!(
        selected_hosts(&tree, cx),
        [h1.clone(), h2.clone(), h3.clone(), h4.clone()]
    );
    assert!(!cx.update(|cx| tree.read(cx).multi.contains(&h_hidden)));

    // 普通单击清掉多选，只选中点击的那一台
    click(cx, handle, &row_id(&h2));
    assert_eq!(selected_hosts(&tree, cx), std::slice::from_ref(&h2));
    assert!(cx.update(|cx| tree.read(cx).multi.is_empty()));

    // Esc 清掉多选
    shift_click(cx, handle, &row_id(&h4));
    assert_eq!(
        selected_hosts(&tree, cx),
        [h2.clone(), h3.clone(), h4.clone()]
    );
    cx.update_window(handle, |_, window, cx| {
        window.press("escape", cx);
    })
    .unwrap();
    assert!(selected_hosts(&tree, cx).is_empty(), "Esc 清掉多选");
    assert!(cx.update(|cx| tree.read(cx).multi.is_empty() && tree.read(cx).selected.is_none()));

    // 键盘方向键移动单个选中行并清掉多选
    click(cx, handle, &row_id(&h1));
    ctrl_click(cx, handle, &row_id(&h2));
    assert_eq!(selected_hosts(&tree, cx), [h1.clone(), h2.clone()]);
    cx.update_window(handle, |_, window, cx| {
        window.press("down", cx);
    })
    .unwrap();
    assert!(
        cx.update(|cx| tree.read(cx).multi.is_empty()),
        "方向键清掉多选"
    );

    // 点空白处清掉多选
    click(cx, handle, &row_id(&h1));
    ctrl_click(cx, handle, &row_id(&h4));
    assert_eq!(selected_hosts(&tree, cx), [h1.clone(), h4.clone()]);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let container = window.find("host-tree").bounds();
        let last = window.find(row_id(&h4)).bounds();
        assert!(
            last.bottom() + px(20.) < container.bottom(),
            "最下方应有空白区域可点"
        );
        let blank_y = (last.bottom() + container.bottom()) * 0.5 - container.origin.y;
        window.click_at("host-tree", point(container.size.width * 0.5, blank_y), cx);
    })
    .unwrap();
    assert!(selected_hosts(&tree, cx).is_empty(), "点空白处清掉多选");

    // 搜索过滤掉的主机从多选中去掉
    click(cx, handle, &row_id(&h1));
    ctrl_click(cx, handle, &row_id(&h2));
    ctrl_click(cx, handle, &row_id(&h3));
    assert_eq!(
        selected_hosts(&tree, cx),
        [h1.clone(), h2.clone(), h3.clone()]
    );
    cx.update_window(handle, |_, window, cx| {
        tree.update(cx, |t, cx| {
            t.search
                .update(cx, |input, cx| input.set_value("a", window, cx));
            t.rebuild(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    // alpha、beta、gamma 都含 'a'，改为 "al" 只剩 alpha
    cx.update_window(handle, |_, window, cx| {
        tree.update(cx, |t, cx| {
            t.search
                .update(cx, |input, cx| input.set_value("al", window, cx));
            t.rebuild(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        selected_hosts(&tree, cx),
        std::slice::from_ref(&h1),
        "被过滤掉的从多选中去掉"
    );
    cx.update_window(handle, |_, window, cx| {
        tree.update(cx, |t, cx| {
            t.search
                .update(cx, |input, cx| input.set_value("", window, cx));
            t.rebuild(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        selected_hosts(&tree, cx),
        std::slice::from_ref(&h1),
        "清空搜索后被去掉的不恢复"
    );

    // 删除其中一台时从多选中去掉
    ctrl_click(cx, handle, &row_id(&h2));
    ctrl_click(cx, handle, &row_id(&h3));
    assert_eq!(
        selected_hosts(&tree, cx),
        [h1.clone(), h2.clone(), h3.clone()]
    );
    cx.update(|cx| AppState::store(cx).delete::<Host>(&h2).unwrap());
    cx.run_until_parked();
    assert_eq!(selected_hosts(&tree, cx), [h1.clone(), h3.clone()]);
}

/// 拖动多选中的任意一台：放进分组、放到另一台主机前后、移到最外层都一起移动且保持先后；放在选中的主机自己身上不动。
#[gpui_kit::test]
fn dragging_multiple_hosts_preserves_order(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1024.), px(720.)));
    set_language(Language::ZhCn);

    let g = add_group(cx, "目标组", None);
    let existing = add_host(cx, "g-0", Some(&g));
    let a = add_host(cx, "h-1", None);
    let b = add_host(cx, "h-2", None);
    let c = add_host(cx, "h-3", None);
    let d = add_host(cx, "h-4", None);
    expand_host_tree(cx);

    // 选中 a、c（不连续），从第二台 c 开始拖进分组 g：a 在 c 前面
    click(cx, handle, &row_id(&a));
    ctrl_click(cx, handle, &row_id(&c));
    cx.update_window(handle, |_, window, cx| {
        window.drag_to(row_id(&c), group_row_id(&g), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        hosts_in(cx, Some(&g)),
        [existing.clone(), a.clone(), c.clone()],
        "多台一起进分组且保持原来的先后"
    );
    assert_eq!(hosts_in(cx, None), [b.clone(), d.clone()]);

    // 放在选中的主机自己身上（拖 a 到 c）：顺序与分组都不变
    cx.update_window(handle, |_, window, cx| {
        window.drag_to(row_id(&a), row_id(&c), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        hosts_in(cx, Some(&g)),
        [existing.clone(), a.clone(), c.clone()],
        "放在选中的主机自己身上不动"
    );

    // 拖到最外层 b 的下半（After(b)）：a、c 一起插到 b 后面、d 前面，先后不变（不会颠倒成 c、a）
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let from = window.find(row_id(&a)).bounds().center();
        let target = window.find(row_id(&b)).bounds();
        let to = point(target.center().x, target.top() + target.size.height * 0.75);
        window.drag(from, to, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        hosts_in(cx, None),
        [b.clone(), a.clone(), c.clone(), d.clone()],
        "放到某台主机后面保持原来的先后"
    );
    assert_eq!(hosts_in(cx, Some(&g)), std::slice::from_ref(&existing));

    // 再拖到 b 的上半（Before(b)）：a、c 一起排到 b 前面
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let from = window.find(row_id(&c)).bounds().center();
        let target = window.find(row_id(&b)).bounds();
        let to = point(target.center().x, target.top() + target.size.height * 0.25);
        window.drag(from, to, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        hosts_in(cx, None),
        [a.clone(), c.clone(), b.clone(), d.clone()],
        "放到某台主机前面保持原来的先后"
    );
}

/// “移到分组…”对话框：把多台主机移到某个分组，再移回最外层（不分组），都保持原来的先后。
#[gpui_kit::test]
fn move_to_group_dialog_moves_hosts_and_top_level(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1024.), px(720.)));
    set_language(Language::ZhCn);

    let g1 = add_group(cx, "生产", None);
    let g2 = add_group(cx, "测试", None);
    let a = add_host(cx, "web-1", None);
    let b = add_host(cx, "web-2", None);
    let c = add_host(cx, "web-3", None);
    expand_host_tree(cx);

    // 多选 a、b，右键点“移到分组…”，下拉选第二项“生产”，点“移动”
    click(cx, handle, &row_id(&a));
    ctrl_click(cx, handle, &row_id(&b));
    assert!(click_menu_in(
        cx,
        handle,
        row_id(&a),
        None,
        &t!("hosts.menu.move_to_group")
    ));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // 选项顺序：[0] 不分组，[1] 生产，[2] 测试
        window.click("move-hosts-group", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("move-hosts-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(hosts_in(cx, Some(&g1)), [a.clone(), b.clone()]);
    assert_eq!(hosts_in(cx, None), std::slice::from_ref(&c));
    assert!(hosts_in(cx, Some(&g2)).is_empty());

    // 再打开“移到分组…”（现在两台都在“生产”，默认选“生产”），向上选第一项“不分组”，移回最外层
    assert!(click_menu_in(
        cx,
        handle,
        row_id(&b),
        None,
        &t!("hosts.menu.move_to_group")
    ));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("move-hosts-group", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("up", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("move-hosts-ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(hosts_in(cx, Some(&g1)).is_empty());
    assert_eq!(
        hosts_in(cx, None),
        [c.clone(), a.clone(), b.clone()],
        "移回最外层且保持先后"
    );
}

/// 批量删除确认框：列出前几台名字（超过 5 台写“等 N 台”），取消后都在，确认后都删掉；未选中的不受影响。
#[gpui_kit::test]
fn batch_delete_dialog_lists_names_cancels_and_deletes(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1024.), px(720.)));
    set_language(Language::ZhCn);

    let names = ["s1", "s2", "s3", "s4", "s5", "s6"];
    let ids: Vec<HostId> = names.iter().map(|n| add_host(cx, n, None)).collect();
    let keep = add_host(cx, "keep", None);
    expand_host_tree(cx);

    // 连续选 s1..=s6（共 6 台），按 Delete 弹批量删除确认框
    click(cx, handle, &row_id(&ids[0]));
    shift_click(cx, handle, &row_id(&ids[5]));
    cx.update_window(handle, |_, window, cx| {
        window.press("delete", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // 检查确认框标题与正文列出的前 5 台 + “等 6 台”，点取消后 6 台都在
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let dialogs = window.find_all_by_role(Role::AlertDialog);
        assert_eq!(dialogs.len(), 1, "弹出一次批量删除确认框");
        assert_eq!(dialogs[0].label(), Some("删除 6 台主机？"));
        assert_eq!(
            window.find("delete-hosts-names").label(),
            Some("s1、s2、s3、s4、s5 等 6 台")
        );
        window.click("cancel", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(hosts_in(cx, None).len(), 7, "取消后全部主机都在");

    // 通过右键短菜单“删除 6 台主机…”再次弹出，点确认删除
    assert!(click_menu_in(
        cx,
        handle,
        row_id(&ids[2]),
        None,
        &t!("hosts.menu.delete_many", count = 6)
    ));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("delete-hosts-names").label(),
            Some("s1、s2、s3、s4、s5 等 6 台")
        );
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        hosts_in(cx, None),
        [keep],
        "确认后选中的 6 台都删掉，未选中的保留"
    );
}

/// 多选时右键是短菜单（移到分组、导出、删除 N 台主机），点导出预勾选这几台；右键未选中的行清掉多选并弹单台菜单，
/// 单台菜单项数不变。
#[gpui_kit::test]
fn multi_context_menu_is_short_and_single_menu_unchanged(cx: &mut TestAppContext) {
    let handle = open_workspace_sized(cx, size(px(1024.), px(720.)));
    set_language(Language::ZhCn);

    let a = add_host(cx, "web-1", None);
    let b = add_host(cx, "web-2", None);
    let c = add_host(cx, "db-1", None);
    expand_host_tree(cx);
    let tree = host_tree(cx, handle);

    // 单台主机的菜单：记下项数与标签作为基线（SSH 主机为 10 项）
    let single_labels = menu_labels_in(cx, handle, row_id(&c), None);
    assert_eq!(
        single_labels.len(),
        10,
        "单台主机菜单项数不变：{single_labels:?}"
    );

    // 多选 a、b 后在 b 上右键：换成短菜单
    click(cx, handle, &row_id(&a));
    ctrl_click(cx, handle, &row_id(&b));
    let multi_labels = menu_labels_in(cx, handle, row_id(&b), None);
    assert_eq!(
        multi_labels,
        vec![
            t!("hosts.menu.move_to_group").to_string(),
            t!("hosts.menu.export").to_string(),
            t!("hosts.menu.delete_many", count = 2).to_string(),
        ]
    );

    // menu_labels_in 关菜单时可能多按一次 Esc（菜单下一帧才移除），焦点回到主机树后清掉了多选：重新选上
    click(cx, handle, &row_id(&a));
    ctrl_click(cx, handle, &row_id(&b));
    // 点短菜单的“导出…”：打开导出对话框且只勾选 a、b，不勾选 c
    assert!(click_menu_in(
        cx,
        handle,
        row_id(&a),
        None,
        &t!("hosts.menu.export")
    ));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(format!("export-host-{a}")).checked(),
            Some(true)
        );
        assert_eq!(
            window.find(format!("export-host-{b}")).checked(),
            Some(true)
        );
        assert_eq!(
            window.find(format!("export-host-{c}")).checked(),
            Some(false)
        );
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // 在未选中的 c 上右键：先清掉多选，照旧弹单台菜单
    let after_right = menu_labels_in(cx, handle, row_id(&c), None);
    assert_eq!(after_right, single_labels, "右键未选中的行弹单台菜单");
    assert!(cx.update(|cx| tree.read(cx).multi.is_empty()), "多选已清掉");
    assert_eq!(selected_hosts(&tree, cx), [c]);
}

#[test]
fn delete_names_format_up_to_five_and_more() {
    set_language(Language::ZhCn);
    let three: Vec<String> = ["a", "b", "c"].into_iter().map(str::to_string).collect();
    assert_eq!(host_dialog::format_delete_names(&three), "a、b、c");

    let five: Vec<String> = ["a", "b", "c", "d", "e"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(host_dialog::format_delete_names(&five), "a、b、c、d、e");

    let seven: Vec<String> = ["a", "b", "c", "d", "e", "f", "g"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(
        host_dialog::format_delete_names(&seven),
        "a、b、c、d、e 等 7 台"
    );
}

#[test]
fn multi_select_texts_exist() {
    for key in [
        "hosts.drag_many",
        "hosts.menu.move_to_group",
        "hosts.menu.delete_many",
        "hosts.move_dialog.title",
        "hosts.move_dialog.summary",
        "hosts.move_dialog.ok",
        "hosts.delete_many.title",
        "hosts.delete_many.description",
        "hosts.delete_many.names_more",
        "hosts.name_separator",
    ] {
        assert_ne!(t!(key).as_ref(), key, "缺少文案 {key}");
    }
}
