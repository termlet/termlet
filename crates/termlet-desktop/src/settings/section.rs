//! 设置页的版式：分组卡片、左右对齐项、折叠卡片、本机徽标、状态与说明。各页都用这里的写法，主次才一致：
//!
//! - 整页底色（[`canvas_bg`]）配轻圆角分组卡片（[`card`]，[`card_bg`]），卡片上方放弱化节标题（[`group`]）；
//! - 常规项写成“左读右控”横排（[`row_item`] / [`switch_row`]）：左列为标题、可选的「仅本机」微标（[`local_badge`]）
//!   与一行说明，右列为开关、分段选择、下拉框、输入框或动作按钮；条件子项用缩进底色行（`sub: true`）；
//! - 复杂/多行内容（预览、列表、路径浏览等）用卡片内堆叠行（[`stack_row`]）；
//! - 低频的一节默认收起成独立折叠卡片（[`fold_card`]），收起时行尾的摘要写明里面的状态（[`status`]）。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonRounded, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Hsla, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::prose::prose;
use crate::t;

// ------------------------------------------------------------ 表面色与分隔线

/// 设置右侧滚动区的柔和底色：与卡片表面拉出克制的层次（只用主题 token，不写死颜色）。
pub(crate) fn canvas_bg(cx: &App) -> Hsla {
    let theme = cx.theme();
    if theme.is_dark() {
        theme.background
    } else {
        theme.sidebar
    }
}

/// 分组卡片的表面色。
pub(crate) fn card_bg(cx: &App) -> Hsla {
    let theme = cx.theme();
    if theme.is_dark() {
        theme.title_bar
    } else {
        theme.background
    }
}

/// 卡片内条件子行（缩进从属行）的轻微底色。
pub(crate) fn sub_row_bg(cx: &App) -> Hsla {
    let theme = cx.theme();
    if theme.is_dark() {
        theme.background
    } else {
        theme.sidebar
    }
}

/// 卡片内相邻两行之间的柔和分隔线。
pub(crate) fn row_divider(cx: &App) -> Hsla {
    cx.theme().table_row_border
}

/// 安静态底部保存条的表面色。
pub(crate) fn calm_bar_bg(cx: &App) -> Hsla {
    let theme = cx.theme();
    if theme.is_dark() {
        theme.title_bar
    } else {
        theme.sidebar
    }
}

// ------------------------------------------------------------ 分组、卡片与行

/// 节里的小标题（列表、分组的标题）：与字段标签同一级。
pub(crate) fn subheading(title: SharedString) -> Div {
    div().text_sm().font_medium().child(title)
}

/// 一条说明：灰色小字，紧跟它说明的控件。
pub(crate) fn hint(text: SharedString, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(prose(text))
}

/// “仅本机”微标：标明只在这台电脑生效、不会随云同步上传。
pub(crate) fn local_badge(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_none()
        .px_1p5()
        .py_0p5()
        .rounded(theme.radius)
        .bg(theme.muted)
        .border_1()
        .border_color(theme.border)
        .text_size(rems(0.6875))
        .line_height(rems(1.))
        .text_color(theme.muted_foreground)
        .child(t!("settings.local_only"))
}

/// 输入框行尾的单位后缀（`px`、`行`、`秒`、`份`）。
pub(crate) fn unit_suffix(text: SharedString, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// 卡片内分段选择器：浅色沿用默认灰槽；深色下卡片本身与默认槽同色，改用 `muted` 拉出清晰轨道。
pub(crate) fn segmented(bar: TabBar, cx: &App) -> TabBar {
    let theme = cx.theme();
    bar.segmented()
        .small()
        .when(theme.is_dark(), |this| this.bg(theme.muted))
}

/// 轻圆角分组卡片容器：装同一节里的若干 [`row`] / [`stack_row`]。
pub(crate) fn card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(card_bg(cx))
        .overflow_hidden()
}

/// 一组设置：上方可选的弱化节标题（行尾可放快捷按钮或链接），下方是分组卡片或内容。
pub(crate) fn group(
    title: Option<SharedString>,
    trailing: Option<AnyElement>,
    content: impl IntoElement,
    cx: &App,
) -> Div {
    let has_head = title.is_some() || trailing.is_some();
    let muted = cx.theme().muted_foreground;
    v_flex()
        .w_full()
        .gap_1p5()
        .when(has_head, |this| {
            this.child(
                h_flex()
                    .w_full()
                    .px_0p5()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_semibold()
                            .text_color(muted)
                            .children(title),
                    )
                    .children(trailing),
            )
        })
        .child(content)
}

/// 一组只在本机生效的设置：节标题紧跟「仅本机」微标（与行内微标位置一致）。
pub(crate) fn group_local(
    title: SharedString,
    trailing: Option<AnyElement>,
    content: impl IntoElement,
    cx: &App,
) -> Div {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .px_0p5()
                .gap_2()
                .items_center()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(muted)
                                .child(title),
                        )
                        .child(local_badge(cx)),
                )
                .children(trailing),
        )
        .child(content)
}

/// 卡片内横排基础行：不是第一行时顶部画细分隔线。
pub(crate) fn row(first: bool, cx: &App) -> Div {
    h_flex()
        .w_full()
        .gap_4()
        .px_3p5()
        .py_2p5()
        .items_center()
        .when(!first, |this| {
            this.border_t_1().border_color(row_divider(cx))
        })
}

/// 卡片内堆叠基础行（适合路径浏览、搜索列表、字体预览等宽控件）。
pub(crate) fn stack_row(first: bool, sub: bool, cx: &App) -> Div {
    v_flex()
        .w_full()
        .gap_2()
        .px_3p5()
        .py_2p5()
        .when(!first, |this| {
            this.border_t_1().border_color(row_divider(cx))
        })
        .when(sub, |this| this.pl_7().bg(sub_row_bg(cx)))
}

/// 卡片内的一行标题文字（含可选的「仅本机」微标）。
pub(crate) fn row_title(title: SharedString, local: bool, cx: &App) -> Div {
    h_flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(div().text_sm().font_medium().child(prose(title)))
        .when(local, |this| this.child(local_badge(cx)))
}

/// 卡片内标准的“左读右控”设置行。
pub(crate) fn row_item(
    title: SharedString,
    description: Option<SharedString>,
    local: bool,
    first: bool,
    sub: bool,
    disabled: bool,
    trailing: AnyElement,
    cx: &App,
) -> Div {
    row(first, cx)
        .when(sub, |this| this.pl_7().bg(sub_row_bg(cx)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .when(disabled, |this| this.opacity(0.55))
                .child(row_title(title, local, cx))
                .children(description.map(|text| hint(text, cx))),
        )
        .child(h_flex().flex_none().gap_2().items_center().child(trailing))
}

/// 卡片内的开关行（`Switch` 靠右对齐，保留原元素 ID 与无障碍标签）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn switch_row(
    id: impl Into<ElementId>,
    title: SharedString,
    description: Option<SharedString>,
    checked: bool,
    local: bool,
    first: bool,
    sub: bool,
    disabled: bool,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let switch = Switch::new(id)
        .small()
        .checked(checked)
        .disabled(disabled)
        .accessibility_label(title.clone())
        .on_change(on_change);
    row_item(
        title,
        description,
        local,
        first,
        sub,
        disabled,
        switch.into_any_element(),
        cx,
    )
}

// ------------------------------------------------------------ 状态与警告

/// 状态的语气：正常的不着色；正在对外提供服务（如在监听端口）、需要用户处理、失败才用颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Neutral,
    Active,
    Attention,
    Error,
}

/// 一个状态：圆点与短语（与保存条的“有未保存的修改”同一种写法）。折行时圆点对着第一行。
pub(crate) fn status(tone: Tone, text: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match tone {
        Tone::Neutral => theme.muted_foreground,
        Tone::Active => theme.success,
        Tone::Attention => theme.warning,
        Tone::Error => theme.danger,
    };
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_start()
        .text_xs()
        .text_color(color)
        // 与 text_xs 的行高同高，圆点在第一行的中间
        .child(
            h_flex()
                .flex_none()
                .h_4()
                .items_center()
                .child(div().size_1p5().rounded_full().bg(color)),
        )
        .child(div().min_w_0().child(prose(text)))
}

/// 要用户留意的风险（如局域网上明文传输）：警告色加图标，紧跟带来风险的控件，每屏最多一处。
pub(crate) fn warning(text: SharedString, cx: &App) -> Div {
    let color = cx.theme().warning;
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_start()
        .text_xs()
        .text_color(color)
        // 与 text_xs 的行高同高，图标在第一行的中间
        .child(
            h_flex()
                .flex_none()
                .h_4()
                .items_center()
                .child(Icon::new(IconName::TriangleAlert).xsmall()),
        )
        .child(div().min_w_0().child(prose(text)))
}

/// 与上一节之间的分隔线（画在节标题、折叠行的上方）。
fn divider(this: Div, cx: &App) -> Div {
    this.mt_2()
        .pt_3()
        .border_t_1()
        .border_color(cx.theme().border)
}

// ------------------------------------------------------------ 折叠行与折叠卡片

/// 折叠行的层级。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    /// 一整节：节标题的字号
    Section,
    /// 节里的一部分：项的字号
    Part,
}

/// 可以展开、收起的一节（[`fold`] 建的）：箭头与标题，整行可点；行尾可以有摘要。
#[derive(IntoElement)]
pub(crate) struct FoldRow {
    id: ElementId,
    title: SharedString,
    open: bool,
    level: Level,
    divider: bool,
    summary: Option<AnyElement>,
    on_toggle: Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
}

/// 可以展开、收起的一整节（节标题的字号，与上一节之间有分隔线），点了展开或收起。`id` 是标题按钮的元素 ID。
pub(crate) fn fold(
    id: impl Into<ElementId>,
    title: SharedString,
    open: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> FoldRow {
    FoldRow {
        id: id.into(),
        title,
        open,
        level: Level::Section,
        divider: true,
        summary: None,
        on_toggle: Box::new(on_toggle),
    }
}

impl FoldRow {
    /// 节里的一部分：项的字号，不画分隔线。
    pub(crate) fn part(mut self) -> Self {
        self.level = Level::Part;
        self.divider = false;
        self
    }

    /// 行尾的摘要：里面最重要的一两个状态（用 [`status`]），收起时也看得到。
    pub(crate) fn summary(mut self, summary: impl IntoElement) -> Self {
        self.summary = Some(summary.into_any_element());
        self
    }
}

impl RenderOnce for FoldRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let part = self.level == Level::Part;
        // 与节标题、字段标签同样的字号、字重与颜色（文字按钮默认淡一点）
        let title = div()
            .flex_1()
            .min_w_0()
            .text_left()
            .text_color(cx.theme().foreground)
            .map(|this| {
                if part {
                    this.text_sm().font_medium()
                } else {
                    this.text_base().font_semibold()
                }
            })
            .child(self.title.clone());
        div().when(self.divider, |this| divider(this, cx)).child(
            Button::new(self.id)
                .text()
                .when(part, |this| this.small())
                .w_full()
                .icon(if self.open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .accessibility_label(self.title)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .child(title)
                        .children(self.summary),
                )
                .on_click(self.on_toggle),
        )
    }
}

/// 独立的折叠卡片：收起时为一行圆角卡（标题 + 可选「仅本机」微标 + 行尾摘要），展开时在同一张卡片内
/// 以细线分隔渲染主体内容。`header_wrapper` 可用于 `Hits::mark` 标出搜索命中。
#[allow(clippy::too_many_arguments)]
pub(crate) fn fold_card(
    id: impl Into<ElementId>,
    title: SharedString,
    open: bool,
    local: bool,
    summary: Option<AnyElement>,
    body: Option<AnyElement>,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let head = Button::new(id)
        .text()
        .rounded(ButtonRounded::None)
        .w_full()
        .h_auto()
        .px_3p5()
        .py_2p5()
        .icon(if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        })
        .accessibility_label(title.clone())
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .items_center()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_left()
                                .text_color(cx.theme().foreground)
                                .child(title),
                        )
                        .when(local, |this| this.child(local_badge(cx))),
                )
                .children(summary),
        )
        .on_click(on_toggle);
    card(cx).child(head).when_some(body, |this, body| {
        this.child(
            v_flex()
                .w_full()
                .border_t_1()
                .border_color(row_divider(cx))
                .child(body),
        )
    })
}
