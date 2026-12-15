//! 批量将多台主机移到指定分组（或移到最外层）的对话框。

use gpui_kit::component::button::Button;
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    WeakEntity, Window, div, rems,
};
use termlet_core::id::{GroupId, HostId};
use termlet_core::model::{Group, Host};

use super::host_tree::HostTree;
use crate::app_state::AppState;
use crate::choice::{ChoiceState, choice_state, chosen};
use crate::dialog_footer::DialogButtons;
use crate::prose::prose;
use crate::ui_scale::DialogTitleExt as _;
use crate::{host_dialog, t};

struct MoveHostsForm {
    count: usize,
    group: Entity<ChoiceState<Option<GroupId>>>,
}

impl Render for MoveHostsForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(prose(t!("hosts.move_dialog.summary", count = self.count))),
            )
            .child(
                v_form().child(
                    field()
                        .label(t!("host.field.group"))
                        .child(crate::choice::select(&self.group).id("move-hosts-group")),
                ),
            )
    }
}

/// 打开“移到分组…”对话框；确认后把 `ids` 移到选中的分组（`None` 为最外层）。
pub(super) fn open(
    tree: WeakEntity<HostTree>,
    ids: Vec<HostId>,
    window: &mut Window,
    cx: &mut App,
) {
    if ids.is_empty() {
        return;
    }
    let store = AppState::store(cx);
    let groups = store.list::<Group>();
    let valid_parent = |id: &HostId| -> Option<GroupId> {
        let parent = store.get::<Host>(id)?.parent?;
        groups
            .iter()
            .any(|g| g.id.as_str() == parent)
            .then(|| GroupId::from_raw(parent))
    };
    // 所有选中的主机都在同一个分组里时默认选那个分组，否则默认选“不分组”
    let first = valid_parent(&ids[0]);
    let initial = if ids[1..].iter().all(|id| valid_parent(id) == first) {
        first
    } else {
        None
    };
    let choices = host_dialog::group_choices(&store);
    let count = ids.len();
    let form = cx.new(|cx| MoveHostsForm {
        count,
        group: choice_state(choices, &initial, true, window, cx),
    });
    let width = rems(24.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, _| {
        let submit = {
            let (tree, ids, form) = (tree.clone(), ids.clone(), form.clone());
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                let target = chosen(&form.read(cx).group, cx).flatten();
                let _ = tree.update(cx, |tree, cx| {
                    tree.move_hosts_to_group(&ids, target, window, cx)
                });
                true
            }
        };
        dialog
            .titled(t!("hosts.move_dialog.title"))
            .w(width)
            .overlay_closable(false)
            .child(form.clone())
            .on_ok(submit)
            .footer(
                DialogButtons::new()
                    .cancel("move-hosts-cancel")
                    .confirm(Button::new("move-hosts-ok").label(t!("hosts.move_dialog.ok"))),
            )
    });
}
