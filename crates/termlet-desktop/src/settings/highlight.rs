//! 设置中的“关键词高亮”：开关、规则清单与预览；一条规则的细节在编辑框中改（[`editor`]）。
//!
//! - 规则没有 ID，清单中每一行用一个递增的编号区分。一行是拖动柄、启用勾选、样式块（在终端配色的底色上写“Aa”，
//!   文字颜色与背景色是终端里实际显示的样子）、名称（没起名时是预设名或关键词）与关键词摘要，行尾“⋯”中有编辑、
//!   创建副本、上移、下移与删除。点一行打开编辑框；拖动调整先后（规则重叠时靠上的优先），拖动中按 Esc 取消
//!   （[`crate::drag_cancel`]）。
//! - 指针停在一行上时，预览只显示这一条命中的地方（与终端一样按先后，被靠上的规则占了的不算），行尾写命中几处。
//! - “添加预设规则”列出核心的 [`HIGHLIGHT_PRESETS`]：按预设的先后插入（不是加在最后），已在清单中的打勾、不能再加。
//! - 改的是设置的草稿，靠设置底部的“保存”写入。关键词为空的规则保存时去掉；有无效的正则时不能保存。规则中这一页
//!   不认识的颜色与字段（以后的版本写的）原样保存。

mod editor;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, DragMoveEvent, ElementId, Entity,
    HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, TestSupportExt as _,
    Window, div, prelude::FluentBuilder as _, px, rems,
};
use termlet_core::model::{
    ColorScheme, HIGHLIGHT_PRESETS, HighlightPreset, HighlightRule, HighlightSettings,
    highlight_preset_of, preset_insert_position,
};
use termlet_core::schemes::{self, HighlightColor, HighlightHit, HighlightPalette};
use termlet_terminal::colors::to_hsla;

use super::section;
use crate::app_state::AppState;
use crate::drag_cancel::EscapeCancels;
use crate::prose::prose;
use crate::schemes::hsla;
use crate::sidebar::host_tree::DragPreview;
use crate::{t, terminal_colors};

/// 规则最多这么多条。
const MAX_RULES: usize = 50;
/// 预览的默认文字：覆盖默认规则（时间、数字也能演示对应的预设）。
const SAMPLE: &str = "12:00:01 ERROR connect 10.0.0.12:5432 refused · 12:00:02 WARN retry 1/3 via [2001:db8::1]:22 · 12:00:03 OK connected";

/// 清单中的一条规则。
struct RuleItem {
    key: u64,
    rule: HighlightRule,
}

/// 拖动中的一行（它的编号）。
#[derive(Clone)]
struct DraggedRule(u64);

pub(super) struct HighlightPage {
    enabled: bool,
    rules: Vec<RuleItem>,
    next_key: u64,
    sample: Entity<InputState>,
    /// 预览用的终端配色：设置中（尚未保存的）当前深浅的配色，由设置在切到这一页时给出
    scheme: Option<ColorScheme>,
    /// 指针停着的一行：预览只显示它命中的地方
    hovered: Option<u64>,
    /// 拖动时放在哪一行的前面（`false`）或后面（`true`）
    drop_target: Option<(u64, bool)>,
    /// 上一次渲染时检查、匹配的结果：规则与示例文字没变时不重新编译正则
    memo: Option<Memo>,
    _sample_subscription: Subscription,
}

/// 规则的检查结果与预览的匹配。
struct Memo {
    enabled: bool,
    rules: Vec<HighlightRule>,
    sample: String,
    /// 与 `rules` 一一对应：无效的规则的错误信息
    errors: Vec<Option<String>>,
    /// 示例文字中的匹配（按先后，与终端相同）与命中的是第几条规则
    matches: Vec<(HighlightHit, usize)>,
}

impl HighlightPage {
    pub(super) fn new(
        settings: &HighlightSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sample = cx.new(|cx| InputState::new(window, cx).default_value(SAMPLE));
        let sample_subscription = cx.observe(&sample, |_, _, cx| cx.notify());
        let mut this = Self {
            enabled: settings.enabled,
            rules: Vec::new(),
            next_key: 0,
            sample,
            scheme: None,
            hovered: None,
            drop_target: None,
            memo: None,
            _sample_subscription: sample_subscription,
        };
        for rule in &settings.rules {
            this.insert(this.rules.len(), rule.clone());
        }
        this
    }

    /// 在第 `index` 条插入一条规则，返回它的编号。
    fn insert(&mut self, index: usize, rule: HighlightRule) -> u64 {
        let key = self.next_key;
        self.next_key += 1;
        self.rules
            .insert(index.min(self.rules.len()), RuleItem { key, rule });
        key
    }

    fn index_of(&self, key: u64) -> Option<usize> {
        self.rules.iter().position(|item| item.key == key)
    }

    fn current_rules(&self) -> Vec<HighlightRule> {
        self.rules.iter().map(|item| item.rule.clone()).collect()
    }

    fn is_full(&self) -> bool {
        self.rules.len() >= MAX_RULES
    }

    /// 添加一条预设：插在第一条顺序在它后面的预设之前（见 [`preset_insert_position`]）。
    fn add_preset(&mut self, preset: &HighlightPreset, cx: &mut Context<Self>) {
        let rules = self.current_rules();
        if self.is_full() || rules.iter().any(|rule| preset.matches(rule)) {
            return;
        }
        self.insert(preset_insert_position(&rules, preset), preset.rule());
        termlet_core::usage::mark(termlet_core::usage::Feature::HighlightPresets);
        cx.notify();
    }

    /// 编辑框点了“完成”（`key` 为这一行）或“添加”（`key` 为 `None`，加在最后）。
    fn commit(&mut self, key: Option<u64>, rule: HighlightRule, cx: &mut Context<Self>) {
        match key.and_then(|key| self.index_of(key)) {
            Some(index) => self.rules[index].rule = rule,
            None if !self.is_full() => {
                self.insert(self.rules.len(), rule);
            }
            None => {}
        }
        cx.notify();
    }

    fn remove(&mut self, key: u64, cx: &mut Context<Self>) {
        self.rules.retain(|item| item.key != key);
        if self.hovered == Some(key) {
            self.hovered = None;
        }
        cx.notify();
    }

    /// 在这一条后面插一份一样的。
    fn duplicate(&mut self, key: u64, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(key)
            && !self.is_full()
        {
            let rule = self.rules[index].rule.clone();
            self.insert(index + 1, rule);
            cx.notify();
        }
    }

    /// 上移（`up`）或下移一条。
    fn shift(&mut self, key: u64, up: bool, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(key) {
            let to = if up {
                index.checked_sub(1)
            } else {
                (index + 1 < self.rules.len()).then_some(index + 1)
            };
            if let Some(to) = to {
                self.rules.swap(index, to);
                cx.notify();
            }
        }
    }

    fn set_enabled(&mut self, key: u64, enabled: bool, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(key) {
            self.rules[index].rule.enabled = enabled;
            cx.notify();
        }
    }

    /// 编辑框中改了示例文字：页面上的跟着变。
    fn set_sample(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sample.update(cx, |state, cx| {
            state.set_value(text.to_string(), window, cx)
        });
    }

    /// 预览改用这套配色（设置中尚未保存的当前配色）。
    pub(super) fn set_scheme(&mut self, scheme: ColorScheme, cx: &mut Context<Self>) {
        if self.scheme.as_ref() != Some(&scheme) {
            self.scheme = Some(scheme);
            cx.notify();
        }
    }

    /// 预览用的终端配色：设置给出的，没有时是已保存的全局配色。
    fn preview_scheme(&self, cx: &App) -> ColorScheme {
        match &self.scheme {
            Some(scheme) => scheme.clone(),
            None => {
                let store = AppState::store(cx);
                terminal_colors::global_scheme(&store, &store.settings(), cx.theme().is_dark())
            }
        }
    }

    /// 写进设置；有无效的正则、超过条数上限时返回错误。
    pub(super) fn apply(
        &self,
        settings: &mut HighlightSettings,
        _: &App,
    ) -> Result<(), SharedString> {
        let rules: Vec<HighlightRule> = self
            .current_rules()
            .into_iter()
            .filter(|rule| !rule.pattern.trim().is_empty())
            .collect();
        if rules.iter().any(|rule| rule_error(rule).is_some()) {
            return Err(t!("settings.highlight.fix"));
        }
        // 终端只用前 MAX_RULES 条（同步来的可能更多）：多出的保存了也不生效
        if rules.len() > MAX_RULES {
            return Err(t!("settings.highlight.too_many", max = MAX_RULES));
        }
        settings.enabled = self.enabled;
        // 规则改过的记下默认规则的版本：之后读取时不再把它当作没改过的旧默认规则升级
        if settings.rules != rules {
            settings.rules_version = Some(HighlightSettings::RULES_VERSION);
        }
        settings.rules = rules;
        Ok(())
    }

    /// 打开编辑框：`key` 为要改的一行，`None` 为添加一条（默认红字）。
    fn open_editor(&mut self, key: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let rule = key
            .and_then(|key| self.index_of(key))
            .map(|index| self.rules[index].rule.clone())
            .unwrap_or_else(|| HighlightRule {
                color: HighlightColor::Red.name().into(),
                enabled: true,
                ..Default::default()
            });
        let options = editor::EditorOptions {
            key,
            rule,
            scheme: self.preview_scheme(cx),
            sample: self.sample.read(cx).value().to_string(),
            page: cx.entity().downgrade(),
        };
        editor::open(options, window, cx);
    }

    /// 检查规则、匹配示例文字；规则与示例文字没变时沿用上一次的结果。
    fn refresh_memo(&mut self, cx: &App) {
        let rules = self.current_rules();
        let sample = self.sample.read(cx).value().to_string();
        if let Some(memo) = &self.memo
            && memo.enabled == self.enabled
            && memo.rules == rules
            && memo.sample == sample
        {
            return;
        }
        let errors = rules.iter().map(rule_error).collect();
        let matches = if self.enabled {
            preview_matches(&sample, &rules)
        } else {
            Vec::new()
        };
        self.memo = Some(Memo {
            enabled: self.enabled,
            rules,
            sample,
            errors,
            matches,
        });
    }

    // ------------------------------------------------------------ 拖动

    fn on_row_drag_move(
        &mut self,
        key: u64,
        event: &DragMoveEvent<DraggedRule>,
        cx: &mut Context<Self>,
    ) {
        if !event.bounds.contains(&event.event.position) {
            return;
        }
        let height = f32::from(event.bounds.size.height).max(1.);
        let after = f32::from(event.event.position.y - event.bounds.origin.y) / height >= 0.5;
        let target = (event.drag(cx).0 != key).then_some((key, after));
        if target != self.drop_target {
            self.drop_target = target;
            cx.notify();
        }
    }

    fn on_drop(&mut self, dragged: &DraggedRule, cx: &mut Context<Self>) {
        if let Some((key, after)) = self.drop_target.take()
            && let (Some(from), Some(to)) = (self.index_of(dragged.0), self.index_of(key))
        {
            move_item(&mut self.rules, from, to, after);
        }
        cx.notify();
    }

    // ------------------------------------------------------------ 绘制

    /// 清单中的一行。`hits`：指针停在这一行上时，示例文字中它命中几处。
    fn render_row(
        &self,
        index: usize,
        error: bool,
        hits: Option<usize>,
        colors: &HighlightPalette,
        scheme: &ColorScheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let item = &self.rules[index];
        let (key, rule) = (item.key, &item.rule);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let id = |name: &'static str| ElementId::from((name, key as usize));
        let name = display_name(rule);
        // 名称与关键词不同时（起了名、是预设）后面跟着关键词
        let summary =
            (name.as_ref() != rule.pattern).then(|| SharedString::from(rule.pattern.clone()));
        let page = cx.entity().downgrade();
        let (first, last, full) = (index == 0, index + 1 == self.rules.len(), self.is_full());
        let more = Button::new(id("highlight-more"))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .tooltip(t!("settings.highlight.more"))
            .dropdown_menu(move |menu, _, _| {
                let act =
                    |f: fn(&mut HighlightPage, u64, &mut Window, &mut Context<HighlightPage>)| {
                        let page = page.clone();
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let _ = page.update(cx, |page, cx| f(page, key, window, cx));
                        }
                    };
                menu.item(
                    PopupMenuItem::new(t!("settings.highlight.edit")).on_click(act(
                        |page, key, window, cx| page.open_editor(Some(key), window, cx),
                    )),
                )
                .item(
                    PopupMenuItem::new(t!("settings.highlight.duplicate"))
                        .disabled(full)
                        .on_click(act(|page, key, _, cx| page.duplicate(key, cx))),
                )
                .item(
                    PopupMenuItem::new(t!("common.move_up"))
                        .disabled(first)
                        .on_click(act(|page, key, _, cx| page.shift(key, true, cx))),
                )
                .item(
                    PopupMenuItem::new(t!("common.move_down"))
                        .disabled(last)
                        .on_click(act(|page, key, _, cx| page.shift(key, false, cx))),
                )
                .separator()
                .item(
                    PopupMenuItem::new(t!("common.delete"))
                        .on_click(act(|page, key, _, cx| page.remove(key, cx))),
                )
            });
        // 勾选框与“⋯”上的点击不再传到整行（整行点了打开编辑框）
        let stop = |name: &'static str| {
            div()
                .id(id(name))
                .flex_none()
                .on_click(|_, _, cx| cx.stop_propagation())
        };
        let row = h_flex()
            .id(id("highlight-row"))
            .test_support()
            .relative()
            .gap_2()
            .px_1p5()
            .py_1()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|s| s.bg(theme.list_hover))
            .child(Icon::new(IconName::GripVertical).xsmall().text_color(muted))
            .child(
                stop("highlight-enabled-cell").child(
                    Checkbox::new(id("highlight-enabled"))
                        .checked(rule.enabled)
                        .tooltip(t!("settings.highlight.rule_enabled"))
                        .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                            this.set_enabled(key, *checked, cx)
                        })),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .when(!rule.enabled, |this| this.opacity(0.5))
                    .child(style_chip(rule, colors, scheme, cx))
                    .child(
                        h_flex()
                            .w(rems(10.))
                            .flex_none()
                            .min_w_0()
                            .gap_1p5()
                            .when(error, |this| {
                                this.child(
                                    div()
                                        .id(id("highlight-invalid"))
                                        .test_support()
                                        .flex_none()
                                        .size_1p5()
                                        .rounded_full()
                                        .bg(theme.danger),
                                )
                            })
                            .child(
                                div()
                                    .id(id("highlight-name"))
                                    .test_support()
                                    .aria_label(name.clone())
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .font_family(theme.mono_font_family.clone())
                            .children(summary),
                    ),
            )
            .children(hits.map(|count| {
                let text = t!("settings.highlight.hits", count = count);
                div()
                    .id(id("highlight-hits"))
                    .test_support()
                    .aria_label(text.clone())
                    .flex_none()
                    .text_xs()
                    .text_color(muted)
                    .child(text)
            }))
            .child(stop("highlight-more-cell").child(more))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let hovered = if *hovered {
                    Some(key)
                } else if this.hovered == Some(key) {
                    None
                } else {
                    return;
                };
                if this.hovered != hovered {
                    this.hovered = hovered;
                    cx.notify();
                }
            }))
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_editor(Some(key), window, cx)),
            )
            .on_drag_move::<DraggedRule>(cx.listener(
                move |this, event: &DragMoveEvent<DraggedRule>, _, cx| {
                    this.on_row_drag_move(key, event, cx)
                },
            ))
            .on_drop(cx.listener(|this, dragged: &DraggedRule, _, cx| this.on_drop(dragged, cx)));
        // 拖动时的插入线（2 像素的指示线是物理边界）
        let row = match self.drop_target.filter(|(target, _)| *target == key) {
            Some((_, after)) => {
                let line = div()
                    .id("highlight-drop-line")
                    .test_support()
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(theme.drag_border);
                row.child(if after { line.bottom_0() } else { line.top_0() })
            }
            None => row,
        };
        let label = name;
        row.on_drag(DraggedRule(key), move |_, _, window, cx| {
            let preview = cx.new(|_| DragPreview(label.clone()));
            EscapeCancels::wrap(preview, window, cx)
        })
        .into_any_element()
    }

    /// 清单的标题行：“规则”与先后的说明，行尾是添加的两个按钮。
    fn render_list_header(
        &self,
        presets: Vec<Option<&'static HighlightPreset>>,
        cx: &Context<Self>,
    ) -> Div {
        let full = self.is_full();
        let page = cx.entity().downgrade();
        let add_preset = Button::new("highlight-add-preset")
            .outline()
            .small()
            .icon(IconName::Plus)
            .label(t!("settings.highlight.add_preset"))
            .dropdown_caret(true)
            .disabled(full)
            .dropdown_menu(move |menu, _, _| {
                HIGHLIGHT_PRESETS.iter().fold(menu, |menu, preset| {
                    let added = presets.contains(&Some(preset));
                    let page = page.clone();
                    menu.item(
                        PopupMenuItem::new(preset_title(preset))
                            .checked(added)
                            .disabled(added || full)
                            .on_click(move |_, _, cx| {
                                let _ = page.update(cx, |page, cx| page.add_preset(preset, cx));
                            }),
                    )
                })
            });
        h_flex()
            .gap_2()
            .child(section::subheading(t!("settings.highlight.rules")))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(prose(t!("settings.highlight.rules_order"))),
            )
            .child(
                Button::new("highlight-add")
                    .outline()
                    .small()
                    .icon(IconName::Plus)
                    .label(t!("settings.highlight.add"))
                    .disabled(full)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_editor(None, window, cx)),
                    ),
            )
            .child(add_preset)
    }

    /// 预览：按当前（未保存）的规则给示例文字着色，背景与颜色取设置中当前深浅的终端配色，高亮色与终端中相同
    /// （对背景对比度不够时调整过的）。指针停在一行上时只显示这一条命中的地方。
    fn render_preview(
        &self,
        scheme: &ColorScheme,
        colors: &HighlightPalette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let focus = self.hovered.and_then(|key| self.index_of(key));
        let (text, matches) = match &self.memo {
            Some(memo) => (SharedString::from(memo.sample.clone()), &memo.matches[..]),
            None => (SharedString::default(), &[][..]),
        };
        let highlights = matches
            .iter()
            .filter(|(_, rule)| focus.is_none_or(|focus| focus == *rule))
            .map(|((range, color, background), _)| {
                (range.clone(), text_style(colors, *color, *background))
            })
            .collect::<Vec<_>>();
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .child(prose(t!("settings.highlight.preview"))),
            )
            .child(Input::new(&self.sample).small())
            .child(preview_box(scheme, cx).child(StyledText::new(text).with_highlights(highlights)))
    }
}

impl Render for HighlightPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hits = super::search::hits(window, cx);
        self.refresh_memo(cx);
        // 拖动结束而没有放在清单上（放到了别处、按了 Esc）：去掉插入线
        if !cx.has_active_drag() {
            self.drop_target = None;
        }
        let scheme = self.preview_scheme(cx);
        let colors = schemes::highlight_palette(&scheme);
        let muted = cx.theme().muted_foreground;
        let (errors, presets): (Vec<Option<String>>, Vec<Option<&'static HighlightPreset>>) = self
            .memo
            .as_ref()
            .map(|m| {
                (
                    m.errors.clone(),
                    m.rules.iter().map(highlight_preset_of).collect(),
                )
            })
            .unwrap_or_default();
        let focus = self.hovered.and_then(|key| self.index_of(key));
        let rows = (0..self.rules.len())
            .map(|index| {
                let error = errors.get(index).is_some_and(Option::is_some);
                let hits = (focus == Some(index)).then(|| {
                    self.memo.as_ref().map_or(0, |m| {
                        m.matches.iter().filter(|(_, rule)| *rule == index).count()
                    })
                });
                self.render_row(index, error, hits, &colors, &scheme, cx)
            })
            .collect::<Vec<_>>();
        let list = if rows.is_empty() {
            div()
                .py_2()
                .text_xs()
                .text_color(muted)
                .child(prose(t!("settings.highlight.empty")))
                .into_any_element()
        } else {
            v_flex()
                .id("highlight-list")
                .gap_0p5()
                .children(rows)
                .into_any_element()
        };
        v_flex()
            .gap_3()
            .child(
                hits.mark(
                    v_flex()
                        .gap_1()
                        .child(
                            Checkbox::new("settings-highlight")
                                .label(t!("settings.highlight.enable"))
                                .checked(self.enabled)
                                .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                    this.enabled = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .pl_6()
                                .text_xs()
                                .text_color(muted)
                                .child(prose(t!("settings.highlight.hint"))),
                        ),
                    "settings-highlight",
                    cx,
                ),
            )
            .child(
                hits.mark(
                    v_flex()
                        .id("highlight-rules")
                        .gap_1p5()
                        .when(!self.enabled, |this| this.opacity(0.5))
                        .child(self.render_list_header(presets, cx))
                        .child(list),
                    "highlight-rules",
                    cx,
                ),
            )
            .child(hits.mark(
                div().child(self.render_preview(&scheme, &colors, cx)),
                "settings-highlight-preview",
                cx,
            ))
    }
}

/// 把第 `from` 条挪到第 `to` 条的前面（`after` 时后面）；位置没变时返回 `false`。
fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize, after: bool) -> bool {
    if from >= items.len() || to >= items.len() || from == to {
        return false;
    }
    let target = if after { to + 1 } else { to };
    let target = if from < target { target - 1 } else { target };
    if target == from {
        return false;
    }
    let item = items.remove(from);
    items.insert(target, item);
    true
}

/// 清单中显示的名称：起了名的用名称，没起名的预设用预设名（随界面语言变），否则是关键词。
fn display_name(rule: &HighlightRule) -> SharedString {
    if !rule.name.trim().is_empty() {
        return rule.name.clone().into();
    }
    match highlight_preset_of(rule) {
        Some(preset) => preset_title(preset),
        None => rule.pattern.clone().into(),
    }
}

/// 规则的文字颜色：空为不改变；不认识的写法（以后的版本写的）按红色，与终端相同。
fn text_color(rule: &HighlightRule) -> Option<HighlightColor> {
    (!rule.color.is_empty())
        .then(|| HighlightColor::from_name(&rule.color).unwrap_or(HighlightColor::Red))
}

/// 规则的背景色：空或不认识的写法为没有，与终端相同。
fn background_color(rule: &HighlightRule) -> Option<HighlightColor> {
    HighlightColor::from_name(&rule.background)
}

/// 一处命中画成的样子（文字颜色、背景色是终端里实际显示的）。
fn text_style(
    colors: &HighlightPalette,
    color: Option<HighlightColor>,
    background: Option<HighlightColor>,
) -> HighlightStyle {
    let (fg, bg) = colors.style(color, background);
    HighlightStyle {
        color: fg.map(|c| hsla(&c)),
        background_color: bg.map(|c| hsla(&c)),
        ..Default::default()
    }
}

/// 样式块：在终端配色的底色上写“Aa”，文字颜色、背景色是终端里实际显示的样子。
fn style_chip(
    rule: &HighlightRule,
    colors: &HighlightPalette,
    scheme: &ColorScheme,
    cx: &App,
) -> Div {
    let (fg, bg) = colors.style(text_color(rule), background_color(rule));
    div()
        .flex_none()
        .px_1()
        .py_0p5()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(hsla(&scheme.background))
        .child(
            div()
                .px_0p5()
                .font_family(termlet_terminal::fonts::DEFAULT_FAMILY)
                .text_xs()
                .text_color(hsla(fg.as_deref().unwrap_or(&scheme.foreground)))
                .when_some(bg, |this, bg| this.bg(hsla(&bg)))
                .child("Aa"),
        )
}

/// 预览的底：终端配色的背景、前景与字体。
fn preview_box(scheme: &ColorScheme, cx: &App) -> Div {
    let palette = terminal_colors::palette_from(scheme);
    div()
        .px_3()
        .py_2()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(to_hsla(palette.background))
        .text_color(to_hsla(palette.foreground))
        .font_family(termlet_terminal::fonts::DEFAULT_FAMILY)
        .text_sm()
}

/// 预设的名称（菜单、清单中的名称）。
fn preset_title(preset: &HighlightPreset) -> SharedString {
    match preset.id {
        "url" => t!("settings.highlight.preset.url"),
        "errors" => t!("settings.highlight.preset.errors"),
        "warnings" => t!("settings.highlight.preset.warnings"),
        "success" => t!("settings.highlight.preset.success"),
        "ipv6" => t!("settings.highlight.preset.ipv6"),
        "ipv4" => t!("settings.highlight.preset.ipv4"),
        "mac" => t!("settings.highlight.preset.mac"),
        "uuid" => t!("settings.highlight.preset.uuid"),
        "datetime" => t!("settings.highlight.preset.datetime"),
        _ => t!("settings.highlight.preset.number"),
    }
}

/// 无效的规则返回正则的错误信息；关键词为空不算错误（保存时去掉）。与终端用同一套规则。
fn rule_error(rule: &HighlightRule) -> Option<String> {
    termlet_terminal::rule_error(&terminal_colors::rule_spec(rule))
}

/// 示例文字中的匹配与命中的是第几条规则，与终端中的匹配相同。
fn preview_matches(text: &str, rules: &[HighlightRule]) -> Vec<(HighlightHit, usize)> {
    let specs: Vec<_> = rules.iter().map(terminal_colors::rule_spec).collect();
    let (highlighter, _) = termlet_terminal::Highlighter::new(&specs);
    highlighter
        .find_matches(text)
        .into_iter()
        .map(|m| {
            let hit = (
                m.range,
                m.style.color.map(terminal_colors::core_color),
                m.style.background.map(terminal_colors::core_color),
            );
            (hit, m.rule)
        })
        .collect()
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod ui_tests;
