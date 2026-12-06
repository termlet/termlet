//! 对话框的底部按钮：左边是辅助操作，右边是“取消”与主按钮，结果与错误在按钮上方一整行，一行的短状态在两组之间。
//!
//! 样式在这里定死：取消、关闭与辅助操作带边框，主按钮黑底（危险的操作浅红），都按文字的宽度，不等分；调用处只给
//! 按钮的 ID、文案与要做的事，测试照旧按 ID 点。gpui-kit 的 `DialogFooter`、`DialogClose`、`DialogAction` 把按钮
//! 撑成一样宽，`clippy.toml` 不许直接用。
//!
//! - “取消”“关闭”派发对话框的 Cancel 动作，与 Esc、右上角的 × 同一条路：`on_cancel`、`on_close` 照常触发
//!   （`window.close_dialog` 不经过它们）。
//! - 主按钮用 [`DialogButtons::confirm`] 时派发 Confirm 动作，与 Enter 同一条路，由对话框的 `on_ok` 决定关不关；
//!   用 [`DialogButtons::commit`] 时执行按钮自己的点击处理（没有 `on_ok` 的、确认框里另有几个出口的）。
//! - 两个动作都从按钮旁边的一个焦点节点派发，焦点在别处（如终端）时也只落到按钮所在的对话框上。
//! - 对话框打开时焦点不停在底部的按钮上：gpui-kit 0.12 起对话框打开后把焦点移到第一个控件，没有输入框等控件的
//!   确认框里第一个就是左边的按钮（常是“放弃修改”这类危险操作），按空格会按下它。焦点移到这里时改放在这一层自己
//!   （不进 Tab 顺序），与以前停在对话框上相同：Enter 确认、Esc 取消，空格不按下哪个按钮。

use std::cell::Cell;

use gpui_kit::base::DialogClose;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::Confirm;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, Styled as _, Window, div, prelude::FluentBuilder as _,
};

use crate::t;

/// 主按钮：派发 Confirm（交给对话框的 `on_ok`），或执行按钮自己的点击处理。
enum Commit {
    Confirm(Button),
    Own(Button),
}

/// 一个对话框的底部按钮，规矩见 CLAUDE.md 的约定。
#[derive(IntoElement, Default)]
pub struct DialogButtons {
    aux: Vec<AnyElement>,
    status: Option<AnyElement>,
    result: Option<AnyElement>,
    cancel: Option<Button>,
    commit: Option<Commit>,
    separator: bool,
    focus_buttons: bool,
}

impl DialogButtons {
    pub fn new() -> Self {
        Self::default()
    }

    /// 左边的辅助操作（测试连接、恢复默认、另一种做法……），带边框。
    pub fn aux(mut self, button: Button) -> Self {
        self.aux.push(
            button
                .with_variant(ButtonVariant::Default)
                .outline()
                .into_any_element(),
        );
        self
    }

    /// 左边的危险操作（删除正在编辑的这一项、放弃修改、停止），带边框、红字。
    pub fn aux_danger(mut self, button: Button) -> Self {
        self.aux.push(
            button
                .with_variant(ButtonVariant::Danger)
                .outline()
                .into_any_element(),
        );
        self
    }

    /// 左边的辅助操作中已经画好的（带下拉菜单的按钮）：调用处自己给它加 `outline()`。
    pub fn aux_element(mut self, element: impl IntoElement) -> Self {
        self.aux.push(element.into_any_element());
        self
    }

    /// 两组按钮之间的一行短状态（已选 N 台、合计……），放不下时截断。
    pub fn status(mut self, element: impl IntoElement) -> Self {
        self.status = Some(element.into_any_element());
        self
    }

    /// 按钮上方一整行的结果与错误。
    pub fn result(mut self, element: impl IntoElement) -> Self {
        self.result = Some(element.into_any_element());
        self
    }

    /// 写着“取消”的取消。
    pub fn cancel(self, id: impl Into<ElementId>) -> Self {
        self.cancel_with(Button::new(id).label(t!("common.cancel")))
    }

    /// 文案另写的取消（以后再说、跳过）。按钮不要另带点击处理：点击由对话框的 Cancel 动作处理（`on_cancel`、
    /// `on_close`）。
    pub fn cancel_with(mut self, button: Button) -> Self {
        self.cancel = Some(button.with_variant(ButtonVariant::Default).outline());
        self
    }

    /// 查看类、已经做完的对话框的“关闭”（带边框，不用黑底）。
    pub fn close(self, id: impl Into<ElementId>) -> Self {
        self.cancel_with(Button::new(id).label(t!("common.close")))
    }

    /// 主按钮，点击与 Enter 一样交给对话框的 `on_ok`。
    pub fn confirm(mut self, button: Button) -> Self {
        self.commit = Some(Commit::Confirm(button.primary()));
        self
    }

    /// 主按钮，执行按钮自己的点击处理。
    pub fn commit(mut self, button: Button) -> Self {
        self.commit = Some(Commit::Own(button.primary()));
        self
    }

    /// 危险操作的主按钮，执行按钮自己的点击处理。
    pub fn commit_danger(mut self, button: Button) -> Self {
        self.commit = Some(Commit::Own(button.danger()));
        self
    }

    /// 上方的分隔线：内容区会滚动时加上，分清哪里是内容、哪里是按钮。
    pub fn separator(mut self) -> Self {
        self.separator = true;
        self
    }

    /// 确认类的对话框：打开时焦点放在这一层（Enter 确认、Esc 取消），不落在正文的控件上（如“以后不再询问”的复选框，
    /// 空格会勾上它）。有输入框的表单不用它，照 gpui-kit 的做法聚焦第一个输入框。
    pub fn focus_buttons(mut self) -> Self {
        self.focus_buttons = true;
        self
    }
}

impl RenderOnce for DialogButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border;
        // 这一层的焦点节点与“还没画过”的标记，随对话框打开、关闭建立与释放
        let focus = window
            .use_keyed_state("dialog-buttons-focus", cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let first = window.use_keyed_state("dialog-buttons-first", cx, |_, _| Cell::new(true));
        if first.read(cx).replace(false) {
            // 对话框把焦点移到第一个控件，是在它画出第一帧之后（排在这里之前）：落在这几个按钮上时改放在这一层；
            // 确认类的（focus_buttons）落在正文的控件上也改放在这一层
            let focus = focus.clone();
            let take = self.focus_buttons;
            window.defer(cx, move |window, cx| {
                if take || (focus.contains_focused(window, cx) && !focus.is_focused(window)) {
                    focus.focus(window, cx);
                }
            });
        }
        let commit = self.commit.map(|commit| match commit {
            Commit::Confirm(button) => ConfirmButton(button).into_any_element(),
            Commit::Own(button) => button.into_any_element(),
        });
        // 有 ID 的一层：取消与主按钮的焦点节点按它区分，不与右上角 × 的混在一起
        v_flex()
            .id("dialog-buttons")
            .track_focus(&focus)
            .gap_2()
            .when(self.separator, |this| {
                this.pt_3().border_t_1().border_color(border)
            })
            .children(self.result)
            .child(
                h_flex()
                    .gap_2()
                    .children(self.aux)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .children(self.status),
                    )
                    .children(
                        self.cancel
                            .map(|button| DialogClose::new().flex_none().child(button)),
                    )
                    .children(commit),
            )
    }
}

/// 派发 Confirm 的主按钮。焦点节点要在“dialog-buttons”这一层里建，所以单独做成一个组件（渲染时才建）。
#[derive(IntoElement)]
struct ConfirmButton(Button);

impl RenderOnce for ConfirmButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let anchor = window
            .use_keyed_state("dialog-confirm-anchor", cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let target = anchor.clone();
        div()
            .flex_none()
            .relative()
            // 不占位置、不进 Tab 顺序的焦点节点，只用来从这里派发动作
            .child(div().absolute().size_0().track_focus(&anchor))
            .child(self.0.on_click(move |_, window, cx| {
                let confirm = Confirm { secondary: false };
                // 这一帧画过它时从它派发，否则（不该发生）交给当前的焦点
                if target.contains(&target, window) {
                    target.dispatch_action(&confirm, window, cx);
                } else {
                    window.dispatch_action(Box::new(confirm), cx);
                }
            }))
    }
}

#[cfg(test)]
mod tests;
