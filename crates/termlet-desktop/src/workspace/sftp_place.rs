//! SFTP 停在终端旁边的位置：拖到终端的一侧之后，下次从终端打开 SFTP 照样放在那一侧、用上次的大小。
//!
//! 记在本机的界面状态（[`termlet_core::ui_state::SftpBeside`]），只跟着用户自己的拖动、调大小走：
//! 停靠区的布局每变一次，对照各个 SFTP 面板上次的位置，变了的就记下；新打开的（包括这里按记下的放好的、
//! 从主机列表打开的、从别的窗口移进来的）只记作已知，不算用户挪过；关掉 SFTP 时位置照旧记着。

use std::collections::HashMap;

use gpui_kit::component::Placement;
use gpui_kit::component::dock::{DockPlacement, InsertTarget, PaneNode, PaneRef, PanelId};
use gpui_kit::{App, Axis, Context, Entity, EntityId, Focusable as _, Pixels, Window};
use termlet_core::ui_state::SftpBeside;

use super::Workspace;
use crate::app_state::AppState;
use crate::sftp::panel::SftpPanel;
use crate::terminal_panel::TerminalPanel;

/// 记下的比例的范围：太窄、太扁的放不下文件列表。
const MIN_RATIO: f32 = 0.15;
const MAX_RATIO: f32 = 0.85;

/// SFTP 面板在中间区域的位置。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Place {
    /// 在一个 Tab 组中与终端等其他 Tab 并列，或者整个区域只有这一组：作为 Tab 打开
    Tab,
    /// 自成一组（组里只有 SFTP），停在旁边那一格的某一侧；`ratio` 是占那一行（列）的比例，算不出时为 `None`
    Beside {
        placement: Placement,
        ratio: Option<f32>,
    },
}

/// `panel` 在布局树中的位置；不在这棵树中时为 `None`。`is_sftp` 判断一个面板是不是 SFTP。
pub(crate) fn place_of(
    root: &PaneNode,
    panel: PanelId,
    is_sftp: &dyn Fn(PanelId) -> bool,
) -> Option<Place> {
    find(root, panel, None, is_sftp)
}

/// 所在的分屏：方向、各格的大小、这一组是第几格。
type Parent<'a> = (Axis, &'a [Option<Pixels>], usize);

fn find(
    node: &PaneNode,
    panel: PanelId,
    parent: Option<Parent<'_>>,
    is_sftp: &dyn Fn(PanelId) -> bool,
) -> Option<Place> {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => {
            if !panels.contains(&panel) {
                return None;
            }
            // 组里还有别的 Tab（终端、编辑器……），或者没有分屏：是作为 Tab 放着的
            let only_sftp = panels.iter().all(|p| is_sftp(*p));
            let Some((axis, sizes, ix)) = parent.filter(|_| only_sftp) else {
                return Some(Place::Tab);
            };
            let first = ix == 0;
            let placement = match (axis, first) {
                (Axis::Horizontal, true) => Placement::Left,
                (Axis::Horizontal, false) => Placement::Right,
                (Axis::Vertical, true) => Placement::Top,
                (Axis::Vertical, false) => Placement::Bottom,
            };
            Some(Place::Beside {
                placement,
                ratio: ratio_of(sizes, ix),
            })
        }
        PaneRef::Split {
            axis,
            children,
            sizes,
        } => children
            .iter()
            .enumerate()
            .find_map(|(ix, child)| find(child, panel, Some((axis, sizes, ix)), is_sftp)),
    }
}

/// 第 `ix` 格占这一行（列）的比例：都有大小时按大小算；都没有（平分）时是几分之一；有的有、有的没有时算不出。
/// 留两位小数，窗口量出的零头不算挪过。
fn ratio_of(sizes: &[Option<Pixels>], ix: usize) -> Option<f32> {
    let ratio = if sizes.iter().all(Option::is_none) {
        1.0 / sizes.len().max(1) as f32
    } else {
        let all: Option<Vec<f32>> = sizes.iter().map(|s| s.map(f32::from)).collect();
        let all = all?;
        let total: f32 = all.iter().sum();
        if total <= 0.0 {
            return None;
        }
        all[ix] / total
    };
    Some(((ratio * 100.0).round() / 100.0).clamp(MIN_RATIO, MAX_RATIO))
}

/// 记下的位置：要作为 Tab 打开时为 `None`。算不出比例时沿用 `previous` 的（同一侧时），否则平分。
pub(crate) fn to_state(place: Place, previous: Option<&SftpBeside>) -> Option<SftpBeside> {
    let Place::Beside { placement, ratio } = place else {
        return None;
    };
    let side = side_name(placement);
    let ratio = ratio.or_else(|| previous.filter(|p| p.side == side).and_then(|p| p.ratio));
    Some(SftpBeside {
        side: side.into(),
        ratio,
    })
}

/// 记下的位置能用时：哪一侧、占多大（比例在范围内）。
pub(crate) fn from_state(state: &SftpBeside) -> Option<(Placement, Option<f32>)> {
    let placement = match state.side.as_str() {
        "left" => Placement::Left,
        "right" => Placement::Right,
        "top" => Placement::Top,
        "bottom" => Placement::Bottom,
        _ => return None,
    };
    let ratio = state
        .ratio
        .filter(|r| r.is_finite())
        .map(|r| r.clamp(MIN_RATIO, MAX_RATIO));
    Some((placement, ratio))
}

fn side_name(placement: Placement) -> &'static str {
    match placement {
        Placement::Left => "left",
        Placement::Right => "right",
        Placement::Top => "top",
        Placement::Bottom => "bottom",
    }
}

/// 照比例算出新的一格沿分屏方向的大小：`extent` 是旁边那一格（终端）现在的大小。
pub(crate) fn size_for(placement: Placement, ratio: f32, width: Pixels, height: Pixels) -> Pixels {
    let extent = match placement {
        Placement::Left | Placement::Right => width,
        Placement::Top | Placement::Bottom => height,
    };
    extent * ratio
}

impl Workspace {
    /// 中间区域里各个 SFTP 面板现在的位置（不在中间区域的不算）。
    fn sftp_places_now(&self, cx: &App) -> HashMap<EntityId, Place> {
        let Some(tree) = self.dock_area.read(cx).layout(DockPlacement::Center) else {
            return HashMap::new();
        };
        let sftps: Vec<EntityId> = self
            .sftps
            .iter()
            .filter_map(|p| p.upgrade())
            .map(|p| p.entity_id())
            .collect();
        let is_sftp = |id: PanelId| sftps.iter().any(|e| PanelId::from(*e) == id);
        sftps
            .iter()
            .filter_map(|e| Some((*e, place_of(tree.root(), PanelId::from(*e), &is_sftp)?)))
            .collect()
    }

    /// 布局变了：用户挪过的 SFTP 面板（上次已经知道它在哪、这次位置不同）记下新的位置。
    pub(super) fn note_sftp_places(&mut self, cx: &mut Context<Self>) {
        let now = self.sftp_places_now(cx);
        let moved = now
            .iter()
            .filter(|(id, place)| {
                self.sftp_places
                    .get(id)
                    .is_some_and(|before| before != *place)
            })
            .map(|(_, place)| *place)
            .last();
        self.sftp_places = now;
        let Some(place) = moved else {
            return;
        };
        let ui = AppState::ui(cx);
        let previous = ui.read(cx).state().sftp_beside.clone();
        let next = to_state(place, previous.as_ref());
        if next != previous {
            tracing::debug!(?next, "记下 SFTP 停靠的位置");
            ui.update(cx, |ui, cx| ui.update(|s| s.sftp_beside = next, cx));
        }
    }

    /// 从终端打开的 SFTP：上次停在终端旁边时照样放到那一侧、用上次的大小；之后把它现在的位置记作已知。
    pub(super) fn place_new_sftp(
        &mut self,
        panel: &Entity<SftpPanel>,
        terminal: Option<&Entity<TerminalPanel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remembered = AppState::global(cx)
            .ui
            .read(cx)
            .state()
            .sftp_beside
            .as_ref()
            .and_then(from_state);
        if let (Some(terminal), Some((placement, ratio))) = (terminal, remembered) {
            let node = self
                .dock_area
                .read(cx)
                .layout(DockPlacement::Center)
                .and_then(|tree| tree.find_panel_node(PanelId::from(terminal.entity_id())));
            if let Some(node) = node {
                let size = ratio
                    .zip(terminal.read(cx).visible_bounds())
                    .map(|(ratio, b)| size_for(placement, ratio, b.size.width, b.size.height));
                tracing::info!(?placement, ?ratio, "SFTP 放到终端旁边（上次停靠的位置）");
                let target = InsertTarget::Split {
                    node,
                    placement,
                    size,
                };
                self.dock_area.update(cx, |dock, cx| {
                    dock.move_panel(PanelId::from(panel.entity_id()), target, window, cx)
                });
                panel.read(cx).focus_handle(cx).focus(window, cx);
            }
        }
        // 新打开的只记作已知，不算用户挪过
        if let Some(place) = self.sftp_places_now(cx).remove(&panel.entity_id()) {
            self.sftp_places.insert(panel.entity_id(), place);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn ratio_follows_the_sizes() {
        assert_eq!(ratio_of(&[None, None], 1), Some(0.5));
        assert_eq!(ratio_of(&[None, None, None], 0), Some(0.33));
        assert_eq!(ratio_of(&[Some(px(600.)), Some(px(200.))], 1), Some(0.25));
        // 太窄的按下限
        assert_eq!(
            ratio_of(&[Some(px(950.)), Some(px(50.))], 1),
            Some(MIN_RATIO)
        );
        // 有的有大小、有的没有：算不出
        assert_eq!(ratio_of(&[None, Some(px(300.))], 1), None);
    }

    #[test]
    fn state_round_trips_and_keeps_the_last_ratio() {
        let previous = SftpBeside {
            side: "right".into(),
            ratio: Some(0.3),
        };
        let beside = |placement, ratio| Place::Beside { placement, ratio };
        // 同一侧、这次算不出比例：沿用上次的
        assert_eq!(
            to_state(beside(Placement::Right, None), Some(&previous)),
            Some(previous.clone())
        );
        // 换了一侧：不沿用
        assert_eq!(
            to_state(beside(Placement::Bottom, None), Some(&previous)),
            Some(SftpBeside {
                side: "bottom".into(),
                ratio: None
            })
        );
        assert_eq!(to_state(Place::Tab, Some(&previous)), None);
        assert_eq!(from_state(&previous), Some((Placement::Right, Some(0.3))));
        // 不认识的一侧、超出范围的比例
        let odd = SftpBeside {
            side: "middle".into(),
            ratio: Some(0.5),
        };
        assert_eq!(from_state(&odd), None);
        let wide = SftpBeside {
            side: "left".into(),
            ratio: Some(0.99),
        };
        assert_eq!(from_state(&wide), Some((Placement::Left, Some(MAX_RATIO))));
    }

    #[test]
    fn size_is_along_the_split() {
        assert_eq!(
            size_for(Placement::Right, 0.25, px(800.), px(600.)),
            px(200.)
        );
        assert_eq!(
            size_for(Placement::Bottom, 0.5, px(800.), px(600.)),
            px(300.)
        );
    }
}
