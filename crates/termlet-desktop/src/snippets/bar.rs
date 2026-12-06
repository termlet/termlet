//! 快捷命令栏：终端区域下方的一行按钮（WindTerm 的 Quick Bar、Tabby 下载最多的快捷命令插件），单击把快捷命令
//! 发到当前终端（与侧边栏的单击相同：带参数的先填写参数，按保存时的设置执行或只写入）。
//!
//! 默认不显示；命令面板的“显示快捷命令栏”、快捷命令页的按钮或栏上的 × 切换，开关与选中的分组记在本机的
//! 界面状态中。有分组时最前面是分组的选择（全部、未分组、各分组）。按钮太多时横向滚动，鼠标滚轮也能左右滚（与 Tab 栏
//! 相同，竖向的滚动换成横向）。
//!
//! 拖动按钮调整先后，改的就是侧边栏中的顺序（放在哪里见 [`super::drag::bar_move`]，写入同侧边栏的拖动）：按钮的左半
//! 放在前面、右半放在后面，画插入线（跟着指针的名称画在栏的上面，不挡住它）；拖到栏外放下或按 Esc 取消。拖动与单击
//! 在同一个按钮上，按住移动超过 GPUI 的拖动阈值才算拖动，之后松开不再算单击。拖到两端不自动滚动（同侧边栏），拖动中
//! 照样可以用滚轮滚。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableMask;
use gpui_kit::component::{ActiveTheme as _, InteractiveElementExt as _, Sizable as _, h_flex};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, DragMoveEvent, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, KeystrokeEvent, ParentElement as _, Render, ScrollHandle,
    SharedString, Styled as _, Subscription, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use termlet_core::id::SnippetId;
use termlet_core::model::{Kind, Snippet};
use termlet_core::snippet_order;
use termlet_core::store::{Record, StoreEvent};

use super::drag;
use crate::app_state::AppState;
use crate::prose::prose;
use crate::scrolling::TrackedScroll as _;
use crate::sidebar::host_tree::DragPreview;
use crate::{store_errors, t};

/// 快捷命令栏发给工作区的请求。
pub enum SnippetBarEvent {
    /// 发送到当前终端（按保存时的设置执行或只写入）
    Send(SnippetId),
    /// 打开侧边栏的“快捷命令”页（还没有快捷命令时的“添加”）
    OpenList,
}

/// 显示快捷命令栏。
pub fn is_open(cx: &App) -> bool {
    AppState::global(cx).ui.read(cx).state().snippet_bar_open
}

/// 显示 / 隐藏快捷命令栏。
pub fn toggle(cx: &mut App) {
    let open = !is_open(cx);
    tracing::debug!(open, "快捷命令栏");
    AppState::ui(cx).update(cx, |ui, cx| ui.update(|s| s.snippet_bar_open = open, cx));
}

/// 栏的高度（rem）。
const BAR_HEIGHT: f32 = 2.25;

/// 栏上正在拖动的快捷命令（与侧边栏的拖动分开：拖到侧边栏上不接）。
struct BarDragged(SnippetId);

/// 拖动时跟着指针的名称：抬高一个栏高，画在栏的上面，不挡住栏上的按钮与插入线。
struct BarDragPreview(Entity<DragPreview>);

impl Render for BarDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .bottom(rems(BAR_HEIGHT))
            .child(self.0.clone())
    }
}

pub struct SnippetBar {
    /// 按显示顺序
    snippets: Vec<Record<Snippet>>,
    /// 保存的分组顺序
    group_order: Vec<String>,
    /// 按钮那一条的横向滚动
    scroll: ScrollHandle,
    /// 正在拖动（拖动开始到放下或取消）
    dragging: bool,
    /// 拖动时放在哪个按钮的前后（`true` 为后面）
    drop_target: Option<(SnippetId, bool)>,
    /// 拖动期间拦下 Esc 取消拖动
    _escape: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SnippetBarEvent> for SnippetBar {}

impl SnippetBar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let store = AppState::global(cx).store.clone();
        let ui = AppState::ui(cx);
        let subscriptions = vec![
            cx.subscribe(&store, |this, _, event: &StoreEvent, cx| {
                if matches!(
                    event,
                    StoreEvent::Changed(Kind::Snippet) | StoreEvent::SettingsChanged
                ) {
                    this.reload(cx);
                }
            }),
            cx.observe(&ui, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            snippets: Vec::new(),
            group_order: Vec::new(),
            scroll: ScrollHandle::new(),
            dragging: false,
            drop_target: None,
            _escape: None,
            _subscriptions: subscriptions,
        };
        this.reload(cx);
        this
    }

    /// 与侧边栏的顺序相同（[`snippet_order`]）。
    fn reload(&mut self, cx: &mut Context<Self>) {
        let store = AppState::store(cx);
        self.snippets = store.snippets_in_order();
        self.group_order = store.settings().snippets.group_order;
        cx.notify();
    }

    /// 选中的分组：界面状态中记下的分组已经不存在时为全部。
    fn group(&self, cx: &App) -> Option<String> {
        AppState::global(cx)
            .ui
            .read(cx)
            .state()
            .snippet_bar_group
            .clone()
            .filter(|g| self.snippets.iter().any(|s| &s.doc.group == g))
    }

    /// 分组名，与侧边栏的顺序相同（未分组在前）。
    fn groups(&self) -> Vec<String> {
        snippet_order::group_names(&self.snippets, &self.group_order)
    }

    /// 栏上显示的快捷命令：选了分组时只有这一组的。
    fn shown<'a>(
        &'a self,
        group: Option<&'a String>,
    ) -> impl Iterator<Item = &'a Record<Snippet>> + 'a {
        self.snippets
            .iter()
            .filter(move |s| group.is_none_or(|g| &s.doc.group == g))
    }

    // ------------------------------------------------------------ 拖动

    fn start_drag(&mut self, own: AnyWindowHandle, cx: &mut Context<Self>) {
        self.dragging = true;
        self.drop_target = None;
        // Esc 在快捷键分发之前拦下（焦点多半在终端里，不能让终端收到）；拦截是应用级的，只管这个窗口的按键
        let this = cx.entity().downgrade();
        self._escape = Some(
            cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
                if window.window_handle() != own
                    || event.keystroke.key != "escape"
                    || !cx.has_active_drag()
                {
                    return;
                }
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = this.update(cx, |this, cx| this.end_drag(cx));
            }),
        );
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.dragging = false;
        self.drop_target = None;
        self._escape = None;
        cx.notify();
    }

    /// 拖动结束而没有放在栏上（放到了栏外）。
    fn finish_drag_if_cancelled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && !cx.has_active_drag() {
            cx.defer_in(window, |this, _, cx| {
                if this.dragging && !cx.has_active_drag() {
                    this.end_drag(cx);
                }
            });
        }
    }

    /// 指针在按钮 `id` 上：左半放在前面、右半放在后面。被滚出可见部分的按钮不算。
    fn on_button_drag_move(
        &mut self,
        id: &SnippetId,
        event: &DragMoveEvent<BarDragged>,
        cx: &mut Context<Self>,
    ) {
        let position = event.event.position;
        if !event.bounds.contains(&position) || !self.scroll.bounds().contains(&position) {
            return;
        }
        let width = f32::from(event.bounds.size.width).max(1.);
        let after = f32::from(position.x - event.bounds.origin.x) / width >= 0.5;
        let target = (&event.drag(cx).0 != id).then(|| (id.clone(), after));
        if target != self.drop_target {
            self.drop_target = target;
            cx.notify();
        }
    }

    /// 指针离开按钮那一条：不画插入线，放下也不动。
    fn on_strip_drag_move(&mut self, event: &DragMoveEvent<BarDragged>, cx: &mut Context<Self>) {
        if self.drop_target.is_some() && !self.scroll.bounds().contains(&event.event.position) {
            self.drop_target = None;
            cx.notify();
        }
    }

    fn on_drop(&mut self, dragged: &BarDragged, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.drop_target.take();
        self.end_drag(cx);
        let Some((beside, after)) = target else {
            return;
        };
        let group = self.group(cx);
        let shown: Vec<(SnippetId, String)> = self
            .shown(group.as_ref())
            .map(|s| (s.id.clone(), s.doc.group.clone()))
            .collect();
        let Some((group, position)) = drag::bar_move(&dragged.0, &beside, after, &shown) else {
            return;
        };
        tracing::info!(snippet = %dragged.0, "在快捷命令栏中拖动快捷命令");
        let store = AppState::store(cx);
        if let Err(e) = store.move_snippet(&dragged.0, &group, position) {
            crate::notify::error(store_errors::describe(&e), window, cx);
        }
    }

    fn render_group_menu(&self, groups: Vec<String>, current: Option<String>) -> impl IntoElement {
        let label: SharedString = match &current {
            None => t!("snippets.bar.all"),
            Some(g) if g.is_empty() => t!("snippets.ungrouped"),
            Some(g) => g.clone().into(),
        };
        Button::new("snippet-bar-group")
            .ghost()
            .xsmall()
            .label(label)
            .dropdown_caret(true)
            .tooltip(t!("snippets.bar.group"))
            .dropdown_menu(crate::menu_fit::fitted(move |menu, _, _| {
                let pick = |group: Option<String>| {
                    move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                        let group = group.clone();
                        AppState::ui(cx)
                            .update(cx, |ui, cx| ui.update(|s| s.snippet_bar_group = group, cx));
                    }
                };
                let menu = menu.item(
                    PopupMenuItem::new(t!("snippets.bar.all"))
                        .checked(current.is_none())
                        .on_click(pick(None)),
                );
                groups.iter().fold(menu, |menu, group| {
                    let name: SharedString = if group.is_empty() {
                        t!("snippets.ungrouped")
                    } else {
                        group.clone().into()
                    };
                    menu.item(
                        PopupMenuItem::new(name)
                            .checked(current.as_ref() == Some(group))
                            .on_click(pick(Some(group.clone()))),
                    )
                })
            }))
    }
}

impl Render for SnippetBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.finish_drag_if_cancelled(window, cx);
        let theme = cx.theme();
        let (border, background, muted) = (theme.border, theme.secondary, theme.muted_foreground);
        let drag_border = theme.drag_border;
        let groups = self.groups();
        let current = self.group(cx);
        let this = cx.entity().downgrade();
        let drag_active = cx.has_active_drag();
        let items = self
            .shown(current.as_ref())
            .map(|snippet| {
                let id = snippet.id.clone();
                let name: SharedString = snippet.doc.name.clone().into();
                let preview: SharedString = snippet.doc.content.trim_end().to_string().into();
                let mut button =
                    Button::new(SharedString::from(format!("snippet-bar-{}", snippet.id)))
                        .outline()
                        .xsmall()
                        .label(name.clone())
                        .tooltip(preview)
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |_, _, _, cx| cx.emit(SnippetBarEvent::Send(id.clone()))
                        }));
                // 拖动挂在按钮自己身上（与单击同一个元素）：拖动开始后 GPUI 不再把松开算作单击
                button.interactivity().on_drag(BarDragged(id.clone()), {
                    let this = this.clone();
                    move |_, _, window, cx| {
                        let own = window.window_handle();
                        let _ = this.update(cx, |this, cx| this.start_drag(own, cx));
                        let preview = cx.new(|_| DragPreview(name.clone()));
                        cx.new(|_| BarDragPreview(preview))
                    }
                });
                let place = self
                    .drop_target
                    .as_ref()
                    .filter(|(target, _)| *target == id && drag_active)
                    .map(|(_, after)| *after);
                div()
                    .relative()
                    .flex_none()
                    .child(button)
                    .on_drag_move::<BarDragged>(cx.listener(
                        move |this, event: &DragMoveEvent<BarDragged>, _, cx| {
                            this.on_button_drag_move(&id, event, cx)
                        },
                    ))
                    .on_drop(cx.listener(|this, dragged: &BarDragged, window, cx| {
                        this.on_drop(dragged, window, cx)
                    }))
                    // 插入线（2 像素的指示线是物理边界）
                    .when_some(place, |el, after| {
                        let line = div()
                            .id("snippet-bar-drop-line")
                            .test_support()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(drag_border);
                        el.child(if after { line.right_0() } else { line.left_0() })
                    })
            })
            .collect::<Vec<_>>();
        let empty = self.snippets.is_empty();
        h_flex()
            .id("snippet-bar")
            .test_support()
            .flex_none()
            .w_full()
            .h(rems(BAR_HEIGHT))
            .px_2()
            .gap_1()
            .border_t_1()
            .border_color(border)
            .bg(background)
            // 有不止一个分组（或有分组的快捷命令）时才需要选择
            .when(groups.iter().any(|g| !g.is_empty()), |this| {
                this.child(self.render_group_menu(groups, current))
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        h_flex()
                            .id("snippet-bar-items")
                            .tracked_x(&self.scroll)
                            .lock_scroll_axis()
                            .test_support()
                            .size_full()
                            .gap_1()
                            .on_drag_move::<BarDragged>(cx.listener(
                                |this, event: &DragMoveEvent<BarDragged>, _, cx| {
                                    this.on_strip_drag_move(event, cx)
                                },
                            ))
                            // 放在两个按钮之间的空隙里、最后一个按钮之后：照拖动时指着的位置放
                            .on_drop(cx.listener(|this, dragged: &BarDragged, window, cx| {
                                this.on_drop(dragged, window, cx)
                            }))
                            .when(empty, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(prose(t!("snippets.bar.empty"))),
                                )
                                .child(
                                    Button::new("snippet-bar-add")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Plus)
                                        .label(t!("snippets.bar.add"))
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.emit(SnippetBarEvent::OpenList)
                                        })),
                                )
                            })
                            .children(items),
                    )
                    // 鼠标滚轮的竖向滚动换成横向（gpui-kit 的 Tab 栏也是这样做的）
                    .child(ScrollableMask::vertical_wheel(&self.scroll)),
            )
            .child(
                Button::new("snippet-bar-close")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip(t!("snippets.bar.hide"))
                    .on_click(|_, _, cx| toggle(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Bounds, ScrollDelta, TestAppContext, WindowBounds, WindowOptions, point, px, size,
    };
    use termlet_core::store::Position;

    use super::*;

    // 与侧边栏的顺序相同：分组的选择与按钮都按拖动排好的分组顺序，未分组在前
    #[gpui_kit::test]
    fn follows_the_group_order(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(crate::init);
        cx.update(AppState::install_in_memory);
        let bar = cx.update(|cx| {
            let store = AppState::store(cx);
            for (group, name) in [("b", "b1"), ("a", "a1"), ("", "n1"), ("b", "b2")] {
                store
                    .create(
                        Snippet {
                            name: name.into(),
                            group: group.into(),
                            content: format!("echo {name}"),
                            ..Default::default()
                        },
                        None,
                        Position::Last,
                    )
                    .unwrap();
            }
            store
                .update_settings(|s| s.snippets.group_order = vec!["b".into(), "a".into()])
                .unwrap();
            cx.new(SnippetBar::new)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let bar = bar.read(cx);
            assert_eq!(bar.groups(), ["", "b", "a"]);
            let names: Vec<&str> = bar.snippets.iter().map(|s| s.doc.name.as_str()).collect();
            assert_eq!(names, ["n1", "b1", "b2", "a1"]);
        });
    }

    // 按钮放不下时，鼠标滚轮（只有竖向）把这一条向左滚：最后一个按钮滚进视野，完整露出
    #[gpui_kit::test]
    fn wheel_scrolls_the_bar_sideways(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(crate::init);
        cx.update(AppState::install_in_memory);
        let last = cx.update(|cx| {
            let store = AppState::store(cx);
            (0..20)
                .map(|ix| {
                    store
                        .create(
                            Snippet {
                                name: format!("快捷命令 {ix:02}"),
                                content: format!("echo {ix}"),
                                ..Default::default()
                            },
                            None,
                            Position::Last,
                        )
                        .unwrap()
                })
                .collect::<Vec<_>>()
                .pop()
                .unwrap()
        });
        let (handle, _) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(480.), px(120.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    |_, cx| cx.new(SnippetBar::new),
                )
            })
            .unwrap();
        cx.run_until_parked();
        let last = SharedString::from(format!("snippet-bar-{last}"));
        let (strip, before) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                (
                    window.find("snippet-bar-items").bounds(),
                    window.find(last.clone()).bounds(),
                )
            })
            .unwrap();
        assert!(before.right() > strip.right(), "放不下：最后一个在右边外面");
        cx.update_window(handle, |_, window, cx| {
            window.scroll(
                "snippet-bar-items",
                ScrollDelta::Lines(point(0., -100.)),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        let after = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find(last.clone()).bounds()
            })
            .unwrap();
        assert!(
            after.left() >= strip.left() && after.right() <= strip.right(),
            "滚到最后：最后一个完整露出（{after:?}，可见部分 {strip:?}）"
        );
    }
}
