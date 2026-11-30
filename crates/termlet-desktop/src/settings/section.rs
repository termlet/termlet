//! 设置页的版式：几级标题、说明、动作行、状态与可以展开、收起的一节。各页都用这里的写法，主次才一致：
//!
//! - 页标题（分类名，在 `settings/mod.rs` 中）> 节标题 [`heading`] > 项（字段标签、复选框、[`subheading`]）> 说明
//!   [`hint`]，字号一级比一级小；
//! - 按钮与短状态放在行尾（[`action_row`]），状态写成圆点与短语（[`status`]），不写成说明句；
//! - 低频的一节默认收起（一页默认显示的控件不超过 12 个，见 CLAUDE.md 的“防臃肿”），收起时行尾的摘要写明里面的状态
//!   （[`FoldRow::summary`]）。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _,
};

use crate::prose::prose;

/// 节标题：比项大一号；`first` 时是页上的第一节，不画与上一节之间的分隔线。
pub(crate) fn heading(title: SharedString, first: bool, cx: &App) -> Div {
    div()
        .when(!first, |this| divider(this, cx))
        .text_base()
        .font_semibold()
        .child(title)
}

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

/// 动作行：标题与说明在左，按钮或状态在行尾（同一节中行尾的元素对齐成一列）。标题已由节标题写明时可以省略。
pub(crate) fn action_row(
    title: Option<SharedString>,
    description: Option<SharedString>,
    trailing: Option<AnyElement>,
    cx: &App,
) -> Div {
    h_flex()
        .gap_3()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .children(title.map(subheading))
                .children(description.map(|text| hint(text, cx))),
        )
        .children(
            trailing.map(|trailing| h_flex().flex_none().gap_2().items_center().child(trailing)),
        )
}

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
