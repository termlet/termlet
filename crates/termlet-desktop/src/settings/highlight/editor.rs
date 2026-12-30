//! 关键词高亮的编辑框：名称、关键词或正则表达式、匹配方式、区分大小写、文字颜色、背景色，与只显示这一条的预览。
//!
//! - 改的是设置页的草稿：主按钮（编辑时“完成”，添加时“添加”）只把这一条交回清单，写入还要点设置底部的“保存”，
//!   所以不叫“保存”；“删除这条规则”也不再确认，保存前都能“放弃修改”。
//! - 颜色在下拉菜单中选：最上面是“不改变”（文字）或“无”（背景），下面是配色中自动、深色、亮色三组各六种（文字与背景
//!   同一张表），最后是“自定义颜色…”（gpui-kit 的取色器，存成 `#rrggbb`，之后点色块调整）。色块与预览都是当前配色
//!   上实际显示的样子。不认识的写法（以后的版本写的）文字按红色、背景按没有显示，没改时原样保存。
//! - 关键词为空、正则无效、文字颜色与背景色都没选时，点主按钮在按钮上方写明，不关闭。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Subscription, TestSupportExt as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, rems,
};
use termlet_core::model::{ColorScheme, HighlightRule, highlight_preset_of};
use termlet_core::schemes::{self, HighlightColor, HighlightPalette};

use super::{
    HighlightPage, background_color, preset_title, preview_box, rule_error, text_color, text_style,
};
use crate::dialog_footer::DialogButtons;
use crate::prose::prose;
use crate::schemes::{hex_of, hsla};
use crate::t;
use crate::ui_scale::DialogTitleExt as _;

/// 打开编辑框要的东西。
pub(super) struct EditorOptions {
    /// 改的是清单中的哪一行；添加时为 `None`
    pub key: Option<u64>,
    pub rule: HighlightRule,
    /// 预览、色块用的终端配色
    pub scheme: ColorScheme,
    /// 页面上的示例文字
    pub sample: String,
    pub page: WeakEntity<HighlightPage>,
}

/// 打开编辑框（宽度用表单一档）。编辑时焦点在名称上，添加时在关键词上。
pub(super) fn open(options: EditorOptions, window: &mut Window, cx: &mut App) {
    let editing = options.key.is_some();
    let editor = cx.new(|cx| RuleEditor::new(options, window, cx));
    let width = rems(36.).to_pixels(window.rem_size());
    let first = Rc::new(Cell::new(true));
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            let input = {
                let editor = editor.read(cx);
                if editing {
                    editor.name.clone()
                } else {
                    editor.pattern.clone()
                }
            };
            input.focus_handle(cx).focus(window, cx);
        }
        // 在输入框中按 Enter 与点主按钮相同（还缺什么时不关闭）
        let submit = {
            let editor = editor.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                editor.update(cx, |editor, cx| editor.submit(window, cx))
            }
        };
        dialog
            .titled(if editing {
                t!("settings.highlight.edit_title")
            } else {
                t!("settings.highlight.add")
            })
            .w(width)
            .overlay_closable(false)
            .child(editor.clone())
            .on_ok(submit)
    });
}

/// 文字颜色还是背景色。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Text,
    Background,
}

/// 一种颜色：设置中的写法（空为不改变 / 没有）与自定义颜色的取色器。
struct ColorField {
    value: String,
    picker: Entity<ColorPickerState>,
}

impl ColorField {
    fn new(value: &str, window: &mut Window, cx: &mut Context<RuleEditor>) -> Self {
        let picker = cx.new(|cx| {
            let state = ColorPickerState::new(window, cx);
            match HighlightColor::from_name(value) {
                Some(HighlightColor::Custom(rgb)) => state.default_value(hsla(&rgb.to_hex())),
                _ => state,
            }
        });
        Self {
            value: value.to_string(),
            picker,
        }
    }
}

pub(super) struct RuleEditor {
    key: Option<u64>,
    page: WeakEntity<HighlightPage>,
    /// 原来的规则：启用与否、以后的版本加的字段原样带回
    base: HighlightRule,
    name: Entity<InputState>,
    pattern: Entity<InputState>,
    regex: bool,
    case_sensitive: bool,
    color: ColorField,
    background: ColorField,
    sample: Entity<InputState>,
    scheme: ColorScheme,
    /// 点过主按钮（或按过 Enter）：之后一直写明还缺什么，填上了就不再写
    tried: bool,
    /// 刚打开这一种的取色器：弹出层第一次画出来之后把焦点移到它自己身上（gpui-kit 0.11 起），再下一帧把焦点放进
    /// 色值框。第二项为已经画过第一帧
    focus_hex: Option<(Slot, bool)>,
    _subscriptions: Vec<Subscription>,
}

impl RuleEditor {
    fn new(options: EditorOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rule = options.rule;
        // 没起名的预设：名称框中淡淡地写着预设名（留空就显示它）
        let name_placeholder = match highlight_preset_of(&rule) {
            Some(preset) => preset_title(preset),
            None => t!("settings.highlight.name_placeholder"),
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(name_placeholder)
                .default_value(rule.name.clone())
        });
        let pattern = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(pattern_placeholder(rule.regex))
                .default_value(rule.pattern.clone())
        });
        let sample = cx.new(|cx| InputState::new(window, cx).default_value(options.sample));
        let color = ColorField::new(&rule.color, window, cx);
        let background = ColorField::new(&rule.background, window, cx);
        let mut subscriptions = vec![
            cx.subscribe(&pattern, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // 示例文字与页面上的是同一份：这里改了页面上跟着变
            cx.subscribe_in(
                &sample,
                window,
                |this, state, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = state.read(cx).value().to_string();
                        let _ = this
                            .page
                            .update(cx, |page, cx| page.set_sample(&text, window, cx));
                        cx.notify();
                    }
                },
            ),
        ];
        for slot in [Slot::Text, Slot::Background] {
            let picker = match slot {
                Slot::Text => &color.picker,
                Slot::Background => &background.picker,
            };
            // 取色器中选了颜色（拖动滑块时连续地来）：用这个自定义的颜色
            subscriptions.push(cx.subscribe(
                picker,
                move |this, _, event: &ColorPickerEvent, cx| {
                    if let ColorPickerEvent::Change(Some(color)) = event {
                        this.field_mut(slot).value = hex_of(*color);
                        cx.notify();
                    }
                },
            ));
        }
        Self {
            key: options.key,
            page: options.page,
            name,
            pattern,
            regex: rule.regex,
            case_sensitive: rule.case_sensitive,
            color,
            background,
            sample,
            scheme: options.scheme,
            base: rule,
            tried: false,
            focus_hex: None,
            _subscriptions: subscriptions,
        }
    }

    fn field(&self, slot: Slot) -> &ColorField {
        match slot {
            Slot::Text => &self.color,
            Slot::Background => &self.background,
        }
    }

    fn field_mut(&mut self, slot: Slot) -> &mut ColorField {
        match slot {
            Slot::Text => &mut self.color,
            Slot::Background => &mut self.background,
        }
    }

    /// 框中现在的规则。
    fn rule(&self, cx: &App) -> HighlightRule {
        HighlightRule {
            name: self.name.read(cx).value().trim().to_string(),
            pattern: self.pattern.read(cx).value().to_string(),
            regex: self.regex,
            case_sensitive: self.case_sensitive,
            color: self.color.value.clone(),
            background: self.background.value.clone(),
            ..self.base.clone()
        }
    }

    /// 还缺什么：关键词为空、正则无效、文字颜色与背景色都没选。
    fn problem(&self, cx: &App) -> Option<SharedString> {
        let rule = self.rule(cx);
        if rule.pattern.trim().is_empty() {
            Some(if rule.regex {
                t!("settings.highlight.need_regex")
            } else {
                t!("settings.highlight.need_keyword")
            })
        } else if rule_error(&rule).is_some() {
            Some(t!("settings.highlight.fix_regex"))
        } else if rule.color.is_empty() && rule.background.is_empty() {
            Some(t!("settings.highlight.need_color"))
        } else {
            None
        }
    }

    /// 主按钮：还缺什么时写明、不关闭；否则交回清单，关闭。
    fn submit(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        self.tried = true;
        if self.problem(cx).is_some() {
            cx.notify();
            return false;
        }
        let (key, rule) = (self.key, self.rule(cx));
        self.page
            .update(cx, |page, cx| page.commit(key, rule, cx))
            .is_ok()
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.key {
            let _ = self.page.update(cx, |page, cx| page.remove(key, cx));
        }
        window.close_dialog(cx);
    }

    /// 改用配色中的一种颜色（`None`：文字不改变、没有背景色）。
    fn choose(&mut self, slot: Slot, color: Option<HighlightColor>, cx: &mut Context<Self>) {
        self.field_mut(slot).value = color.map(|c| c.name().into_owned()).unwrap_or_default();
        cx.notify();
    }

    /// 选了“自定义颜色…”：还不是自定义的颜色时从现在显示的颜色（`start`，`#rrggbb`）开始，打开取色器，焦点放在
    /// 色值框中（可以直接输入色值、回车）。
    fn choose_custom(
        &mut self,
        slot: Slot,
        start: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.field_mut(slot);
        if !matches!(
            HighlightColor::from_name(&field.value),
            Some(HighlightColor::Custom(_))
        ) {
            field.value = start.to_string();
            field
                .picker
                .update(cx, |picker, cx| picker.set_value(hsla(start), window, cx));
        }
        let opening = !field.picker.read(cx).is_open();
        field
            .picker
            .update(cx, |picker, cx| picker.set_open(true, cx));
        if opening {
            // 弹出层画出来后把焦点移到它自己身上（gpui-kit 0.11 起），关上时还给打开前的焦点：先把焦点放在取色器上
            // （像点了它一样，不留在正要关上的菜单里，否则关上取色器时焦点就丢了，Esc 关不了编辑框），等弹出层移过
            // 再放进色值框（见 render）
            field.picker.read(cx).focus_handle(cx).focus(window, cx);
            self.focus_hex = Some((slot, false));
        } else {
            // 菜单关上时把焦点还给下拉按钮：等它还完再把焦点放进色值框
            let hex = field.picker.read(cx).hex_input().clone();
            window.defer(cx, move |window, cx| {
                hex.update(cx, |input, cx| input.focus(window, cx));
            });
        }
        cx.notify();
    }

    /// 一种颜色的色块与下拉菜单。
    fn render_color(
        &self,
        slot: Slot,
        colors: &HighlightPalette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let field = self.field(slot);
        let probe = HighlightRule {
            color: field.value.clone(),
            background: field.value.clone(),
            ..Default::default()
        };
        let shown = match slot {
            Slot::Text => text_color(&probe),
            Slot::Background => background_color(&probe),
        };
        let custom = matches!(shown, Some(HighlightColor::Custom(_)));
        let swatches: Vec<(HighlightColor, Hsla)> = HighlightColor::NAMED
            .into_iter()
            .map(|color| (color, hsla(&colors.get(color))))
            .collect();
        let border = cx.theme().border;
        let swatch = match shown {
            Some(HighlightColor::Custom(_)) => ColorPicker::new(&field.picker)
                .xsmall()
                // 取色器顶上一排（放得下 12 个）：深色、亮色两组
                .featured_colors(swatches[6..].iter().map(|(_, c)| *c).collect())
                .accessibility_label(t!("settings.highlight.custom"))
                .into_any_element(),
            Some(color) => div()
                .size_3()
                .rounded_full()
                .bg(hsla(&colors.get(color)))
                .into_any_element(),
            // 不改变、没有：空心的圈
            None => div()
                .size_3()
                .rounded_full()
                .border_1()
                .border_color(border)
                .into_any_element(),
        };
        let none_title = match slot {
            Slot::Text => t!("settings.highlight.unchanged"),
            Slot::Background => t!("settings.highlight.no_background"),
        };
        let title = shown.map(color_title).unwrap_or_else(|| none_title.clone());
        let start = shown.map_or_else(|| colors.get(HighlightColor::Red), |c| colors.get(c));
        let id = match slot {
            Slot::Text => "highlight-edit-color",
            Slot::Background => "highlight-edit-background",
        };
        let editor = cx.entity().downgrade();
        let menu = Button::new(id)
            .outline()
            .small()
            .w_full()
            .label(title)
            .dropdown_caret(true)
            .dropdown_menu(move |menu, window, _| {
                // 一共 27 行：窗口矮时可以滚动
                let max = window.bounds().size.height - window.rem_size() * 6.;
                let menu = menu
                    .scrollable(true)
                    .max_h(max.max(window.rem_size() * 16.));
                let pick = |color: Option<HighlightColor>| {
                    let editor = editor.clone();
                    move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = editor.update(cx, |editor, cx| editor.choose(slot, color, cx));
                    }
                };
                let menu = menu
                    .item(
                        none_item(none_title.clone(), border)
                            .checked(shown.is_none())
                            .on_click(pick(None)),
                    )
                    .separator();
                let groups = [
                    t!("settings.highlight.group_auto"),
                    t!("settings.highlight.group_dark"),
                    t!("settings.highlight.group_bright"),
                ];
                let named = swatches.chunks(6).zip(groups).enumerate().fold(
                    menu,
                    |menu, (i, (group, title))| {
                        let menu = if i == 0 { menu } else { menu.separator() };
                        group
                            .iter()
                            .fold(menu.label(title), |menu, &(color, swatch)| {
                                menu.item(
                                    color_item(color, swatch)
                                        .checked(shown == Some(color))
                                        .on_click(pick(Some(color))),
                                )
                            })
                    },
                );
                let (editor, start) = (editor.clone(), start.clone());
                named.separator().item(
                    PopupMenuItem::new(t!("settings.highlight.custom_color"))
                        .checked(custom)
                        .on_click(move |_, window, cx| {
                            let _ = editor.update(cx, |editor, cx| {
                                editor.choose_custom(slot, &start, window, cx)
                            });
                        }),
                )
            });
        h_flex()
            .gap_1p5()
            .child(
                div()
                    .w_4()
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(swatch),
            )
            .child(div().flex_1().min_w_0().child(menu))
    }
}

impl Render for RuleEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((slot, drawn)) = self.focus_hex {
            if drawn {
                self.focus_hex = None;
                let hex = self.field(slot).picker.read(cx).hex_input().clone();
                if !hex.read(cx).focus_handle(cx).is_focused(window) {
                    window.defer(cx, move |window, cx| {
                        hex.update(cx, |input, cx| input.focus(window, cx));
                    });
                }
            } else {
                self.focus_hex = Some((slot, true));
                cx.notify();
            }
        }
        let colors = schemes::highlight_palette(&self.scheme);
        let rule = self.rule(cx);
        let invalid = (!rule.pattern.is_empty())
            .then(|| rule_error(&rule))
            .flatten();
        let problem = self.tried.then(|| self.problem(cx)).flatten();
        let theme = cx.theme();
        let danger = theme.danger;
        let mono = theme.mono_font_family.clone();

        // 预览：只有这一条（停用的也显示）
        let sample = self.sample.read(cx).value().to_string();
        let matches = if rule.pattern.is_empty() || invalid.is_some() {
            Vec::new()
        } else {
            let spec = termlet_terminal::HighlightRuleSpec {
                enabled: true,
                ..crate::terminal_colors::rule_spec(&rule)
            };
            termlet_terminal::Highlighter::new(&[spec])
                .0
                .find_matches(&sample)
        };
        let hits = (!rule.pattern.is_empty() && invalid.is_none())
            .then(|| t!("settings.highlight.editor_hits", count = matches.len()));
        let highlights = matches
            .iter()
            .map(|m| {
                let style = text_style(
                    &colors,
                    m.style.color.map(crate::terminal_colors::core_color),
                    m.style.background.map(crate::terminal_colors::core_color),
                );
                (m.range.clone(), style)
            })
            .collect::<Vec<_>>();

        let mode = RadioGroup::horizontal("highlight-edit-mode")
            .children(crate::radio::indexed([
                t!("settings.highlight.by_keyword"),
                t!("settings.highlight.by_regex"),
            ]))
            .selected_index(Some(usize::from(self.regex)))
            .on_change(cx.listener(|this, ix: &usize, window, cx| {
                this.regex = *ix == 1;
                let placeholder = pattern_placeholder(this.regex);
                this.pattern.update(cx, |state, cx| {
                    state.set_placeholder(placeholder, window, cx)
                });
                cx.notify();
            }));
        let case = Checkbox::new("highlight-edit-case")
            .label(t!("settings.highlight.case"))
            .checked(self.case_sensitive)
            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                this.case_sensitive = *checked;
                cx.notify();
            }));
        let preview_label = hits.clone();
        let form = v_form()
            .child(
                field()
                    .label(t!("settings.highlight.name"))
                    .child(Input::new(&self.name).id("highlight-edit-name")),
            )
            .child(
                field()
                    .label(if self.regex {
                        t!("settings.highlight.regex_pattern")
                    } else {
                        t!("settings.highlight.pattern")
                    })
                    .child(
                        Input::new(&self.pattern)
                            .font_family(mono)
                            .id("highlight-edit-pattern"),
                    )
                    .when_some(invalid, |this, error| {
                        this.child(
                            div()
                                .id("highlight-edit-invalid")
                                .test_support()
                                .text_xs()
                                .text_color(danger)
                                .child(prose(t!("settings.highlight.invalid", message = error))),
                        )
                    })
                    .child(
                        h_flex()
                            .pt_1()
                            .gap_3()
                            .child(mode)
                            .child(div().flex_1())
                            .child(case),
                    ),
            )
            .child(
                field().child(
                    h_flex()
                        .gap_3()
                        .items_start()
                        .child(
                            div().flex_1().min_w_0().child(
                                field()
                                    .label(t!("settings.highlight.text_color"))
                                    .child(self.render_color(Slot::Text, &colors, cx)),
                            ),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                field()
                                    .label(t!("settings.highlight.background"))
                                    .child(self.render_color(Slot::Background, &colors, cx)),
                            ),
                        ),
                ),
            )
            .child(
                field()
                    .label_fn(move |_, cx| {
                        h_flex()
                            .gap_2()
                            .child(t!("settings.highlight.editor_preview"))
                            .children(preview_label.clone().map(|hits| {
                                div()
                                    .id("highlight-edit-hits")
                                    .test_support()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(hits)
                            }))
                    })
                    .child(Input::new(&self.sample).small().id("highlight-edit-sample"))
                    .child(
                        preview_box(&self.scheme, cx)
                            .child(StyledText::new(sample).with_highlights(highlights)),
                    ),
            );
        let editing = self.key.is_some();
        div().child(form).child(
            DialogButtons::new()
                .separator()
                .when_some(problem, |buttons, problem| {
                    buttons.result(
                        div()
                            .id("highlight-edit-problem")
                            .test_support()
                            .aria_label(problem.clone())
                            .text_sm()
                            .text_color(danger)
                            .child(prose(problem)),
                    )
                })
                .when(editing, |buttons| {
                    buttons.aux_danger(
                        Button::new("highlight-edit-delete")
                            .label(t!("settings.highlight.delete"))
                            .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                    )
                })
                .cancel("highlight-edit-cancel")
                .confirm(Button::new("highlight-edit-ok").label(if editing {
                    t!("common.done")
                } else {
                    t!("common.add")
                })),
        )
    }
}

/// 关键词框中的示例：按正则表达式时是一条正则。
fn pattern_placeholder(regex: bool) -> SharedString {
    if regex {
        t!("settings.highlight.regex_placeholder")
    } else {
        t!("settings.highlight.keyword_placeholder")
    }
}

/// “不改变”“无”：空心的圈与名称。
fn none_item(title: SharedString, border: Hsla) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        h_flex()
            .gap_2()
            .child(
                div()
                    .size_3()
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(border),
            )
            .child(title.clone())
    })
}

/// 颜色菜单中的一项：色块与名称。
fn color_item(color: HighlightColor, swatch: Hsla) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        h_flex()
            .gap_2()
            .child(div().size_3().flex_none().rounded_full().bg(swatch))
            .child(color_title(color))
    })
}

/// 颜色的名称（下拉按钮与菜单）；自定义的颜色写“自定义”（色块的提示中有色值）。
fn color_title(color: HighlightColor) -> SharedString {
    match color {
        HighlightColor::Red => t!("settings.color.red"),
        HighlightColor::Green => t!("settings.color.green"),
        HighlightColor::Yellow => t!("settings.color.yellow"),
        HighlightColor::Blue => t!("settings.color.blue"),
        HighlightColor::Magenta => t!("settings.color.magenta"),
        HighlightColor::Cyan => t!("settings.color.cyan"),
        HighlightColor::DarkRed => t!("settings.color.dark_red"),
        HighlightColor::DarkGreen => t!("settings.color.dark_green"),
        HighlightColor::DarkYellow => t!("settings.color.dark_yellow"),
        HighlightColor::DarkBlue => t!("settings.color.dark_blue"),
        HighlightColor::DarkMagenta => t!("settings.color.dark_magenta"),
        HighlightColor::DarkCyan => t!("settings.color.dark_cyan"),
        HighlightColor::BrightRed => t!("settings.color.bright_red"),
        HighlightColor::BrightGreen => t!("settings.color.bright_green"),
        HighlightColor::BrightYellow => t!("settings.color.bright_yellow"),
        HighlightColor::BrightBlue => t!("settings.color.bright_blue"),
        HighlightColor::BrightMagenta => t!("settings.color.bright_magenta"),
        HighlightColor::BrightCyan => t!("settings.color.bright_cyan"),
        HighlightColor::Custom(_) => t!("settings.highlight.custom"),
    }
}
