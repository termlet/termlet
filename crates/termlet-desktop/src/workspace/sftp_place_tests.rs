//! SFTP 停在终端旁边的位置（issue #13）：拖到终端的一侧、调过大小之后，关掉再从终端打开，照样放在那一侧；
//! 拖回终端所在的 Tab 组后，又作为 Tab 打开；从主机列表打开的不改记下的位置。

use gpui_kit::component::Placement;
use gpui_kit::component::dock::{DockPlacement, InsertTarget, PaneRef, PanelId};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, EntityId, TestAppContext, px};
use termlet_core::id::HostId;
use termlet_core::model::Host;
use termlet_core::store::Position;
use termlet_core::ui_state::SftpBeside;

use super::sftp_place::{Place, place_of};
use crate::app_state::AppState;
use crate::sftp::panel::SftpPanel;
use crate::terminal_panel::TerminalPanel;
use crate::workspace::Workspace;

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>, HostId) {
    let handle = crate::testkit::open_workspace(cx);
    crate::i18n::set_language(crate::i18n::Language::ZhCn);
    let workspace = cx
        .update_window(handle, |_, window, cx| {
            Workspace::in_window(window, cx).unwrap()
        })
        .unwrap();
    // 连不上的主机：终端的 Tab 照样在，从它打开 SFTP
    let host = cx.update(|cx| {
        AppState::store(cx)
            .create(
                Host {
                    name: "web".into(),
                    address: "127.0.0.1".into(),
                    port: 1,
                    username: "alice".into(),
                    ..Default::default()
                },
                None,
                Position::Last,
            )
            .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |w, cx| w.open_host(&host, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    (handle, workspace, host)
}

fn terminal(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> Entity<TerminalPanel> {
    cx.update(|cx| workspace.read(cx).live_terminals()[0].clone())
}

fn open_from_terminal(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
) -> Entity<SftpPanel> {
    let terminal = terminal(cx, workspace);
    let sftp = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |w, cx| w.open_sftp_for_terminal(terminal, window, cx))
        })
        .unwrap()
        .expect("SFTP 的 Tab");
    cx.run_until_parked();
    sftp
}

/// SFTP 面板现在在哪里（只把 SFTP 当作 SFTP）。
fn place(cx: &mut TestAppContext, workspace: &Entity<Workspace>, sftp: EntityId) -> Place {
    cx.update(|cx| {
        let tree = workspace
            .read(cx)
            .dock_area
            .read(cx)
            .layout(DockPlacement::Center)
            .unwrap()
            .clone();
        let sftps: Vec<EntityId> = workspace
            .read(cx)
            .sftps
            .iter()
            .filter_map(|p| p.upgrade())
            .map(|p| p.entity_id())
            .collect();
        let is_sftp = |id: PanelId| sftps.iter().any(|e| PanelId::from(*e) == id);
        place_of(tree.root(), PanelId::from(sftp), &is_sftp).expect("SFTP 在中间区域")
    })
}

fn remembered(cx: &mut TestAppContext) -> Option<SftpBeside> {
    cx.update(|cx| AppState::ui(cx).read(cx).state().sftp_beside.clone())
}

/// 终端所在的 Tab 组。
fn terminal_group(
    cx: &mut TestAppContext,
    workspace: &Entity<Workspace>,
) -> gpui_kit::component::dock::NodeId {
    let terminal = terminal(cx, workspace);
    cx.update(|cx| {
        workspace
            .read(cx)
            .dock_area
            .read(cx)
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(PanelId::from(terminal.entity_id())))
            .unwrap()
    })
}

/// 像用户拖 Tab 那样把 SFTP 挪到 `target`。
fn drag(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    sftp: &Entity<SftpPanel>,
    target: InsertTarget,
) {
    let id = PanelId::from(sftp.entity_id());
    cx.update_window(handle, |_, window, cx| {
        let dock = workspace.read(cx).dock_area.clone();
        dock.update(cx, |dock, cx| dock.move_panel(id, target, window, cx));
    })
    .unwrap();
    cx.run_until_parked();
}

fn close(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    sftp: Entity<SftpPanel>,
) {
    cx.update_window(handle, |_, window, cx| {
        let dock = workspace.read(cx).dock_area.clone();
        dock.update(cx, |dock, cx| dock.remove_panel(sftp, window, cx));
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn sftp_reopens_where_it_was_docked(cx: &mut TestAppContext) {
    let (handle, workspace, host) = open(cx);

    // 没拖过：作为 Tab 打开，什么也不记
    let sftp = open_from_terminal(cx, handle, &workspace);
    assert_eq!(place(cx, &workspace, sftp.entity_id()), Place::Tab);
    assert_eq!(remembered(cx), None);

    // 拖到终端右侧：记下右侧、平分
    let node = terminal_group(cx, &workspace);
    drag(
        cx,
        handle,
        &workspace,
        &sftp,
        InsertTarget::Split {
            node,
            placement: Placement::Right,
            size: None,
        },
    );
    assert_eq!(
        remembered(cx),
        Some(SftpBeside {
            side: "right".into(),
            ratio: Some(0.5)
        })
    );

    // 调分隔条（拖完写回各格的大小）：记下比例
    let split = cx.update(|cx| {
        let dock = workspace.read(cx).dock_area.read(cx);
        let root = dock.layout(DockPlacement::Center).unwrap().root();
        assert!(matches!(root.kind(), PaneRef::Split { .. }), "左右分屏");
        root.id()
    });
    cx.update_window(handle, |_, window, cx| {
        let dock = workspace.read(cx).dock_area.clone();
        dock.update(cx, |dock, cx| {
            dock.set_split_sizes(split, vec![px(600.), px(200.)], window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        remembered(cx).and_then(|b| b.ratio),
        Some(0.25),
        "比例跟着分隔条"
    );

    // 关掉：位置照旧记着；再从终端打开，回到终端右侧
    close(cx, handle, &workspace, sftp);
    assert_eq!(remembered(cx).map(|b| b.side), Some("right".into()));
    let sftp = open_from_terminal(cx, handle, &workspace);
    assert!(
        matches!(
            place(cx, &workspace, sftp.entity_id()),
            Place::Beside {
                placement: Placement::Right,
                ..
            }
        ),
        "回到终端右侧"
    );
    assert_eq!(
        remembered(cx).and_then(|b| b.ratio),
        Some(0.25),
        "照着放不算挪过，记下的比例不变"
    );

    // 从主机列表打开的：作为 Tab，不改记下的位置
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |w, cx| w.open_host_sftp(&host, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(remembered(cx).map(|b| b.side), Some("right".into()));

    // 拖回终端所在的 Tab 组：又作为 Tab 打开
    let node = terminal_group(cx, &workspace);
    drag(
        cx,
        handle,
        &workspace,
        &sftp,
        InsertTarget::Tabs {
            node,
            ix: None,
            activate: true,
        },
    );
    assert_eq!(remembered(cx), None, "拖回 Tab 组后不再记着一侧");
    close(cx, handle, &workspace, sftp);
    let sftp = open_from_terminal(cx, handle, &workspace);
    assert_eq!(place(cx, &workspace, sftp.entity_id()), Place::Tab);
}

// 拖到终端下方也一样（上下分屏）
#[gpui_kit::test]
fn sftp_reopens_below_the_terminal(cx: &mut TestAppContext) {
    let (handle, workspace, _) = open(cx);
    let sftp = open_from_terminal(cx, handle, &workspace);
    let node = terminal_group(cx, &workspace);
    drag(
        cx,
        handle,
        &workspace,
        &sftp,
        InsertTarget::Split {
            node,
            placement: Placement::Bottom,
            size: None,
        },
    );
    assert_eq!(remembered(cx).map(|b| b.side), Some("bottom".into()));
    close(cx, handle, &workspace, sftp);
    let sftp = open_from_terminal(cx, handle, &workspace);
    assert!(matches!(
        place(cx, &workspace, sftp.entity_id()),
        Place::Beside {
            placement: Placement::Bottom,
            ..
        }
    ));
}
