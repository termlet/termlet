//! 设置中的「AI 与自动化」页，按用户的任务分成三块：
//!
//! - 访问：外部 CLI 的开关（“允许 AI 工具与脚本访问”，开着时写明允许了几台主机）、Termlet 没有打开时也能使用
//!   （开关的子项）与审计日志的入口；
//! - 接入 AI 工具（默认收起，收起时行尾写明 Skill、HTTP 的状态；勾选开关时自动展开）：Agent Skill、MCP 服务与
//!   termlet 命令三选一，一次显示一种；
//! - 危险命令规则。
//!
//! 开关、MCP 的 HTTP 接入（开关与端口）与规则是草稿，随设置的“保存”写入（[`CliPage::apply`]，有不能使用的
//! 自定义规则或端口时 [`CliPage::validate`] 返回错误）；安装、PATH、重新生成 HTTP 令牌立即执行。规则测试用草稿中的
//! 规则，输入命令时即时显示命中哪一条。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TestSupportExt as _,
    Window, div, prelude::FluentBuilder as _,
};
use termlet_core::cli::{APPROVAL_TIMEOUT, HttpStatus};
use termlet_core::guard::{Guard, MAX_CUSTOM_RULES, Rule, RuleError, builtin_rules};
use termlet_core::model::{Approval, Host, Kind, LocalSettings, Settings};
use termlet_core::store::StoreEvent;

use super::CliEnv;
use super::mcp::{Access, McpSection};
use super::rules::{
    custom_error, custom_patterns, draft_settings, error_text, outcome_text, rule_name,
    set_rule_enabled, test_command,
};
use super::skill::SkillSection;
use super::tool::ToolSection;
use crate::app_state::AppState;
use crate::settings::search::Hits;
use crate::settings::section::{self, Tone};
use crate::t;

/// “命中规则时”的选项，按界面上的顺序。
const APPROVALS: [Approval; 2] = [Approval::Ask, Approval::Block];

/// 一条自定义规则（界面上的一行）。规则没有 ID，用递增的编号区分各行。
pub(super) struct CustomRule {
    key: u64,
    input: Entity<InputState>,
    /// 输入框中的原文（随输入更新，保存时不必读输入框）
    pattern: String,
    /// 正则不能使用的原因（随输入更新）；数量超出上限另算，见 [`CliPage::custom_errors`]
    error: Option<RuleError>,
    _subscription: Subscription,
}

/// 接入 AI 工具的三种方式（分段选择，一次显示一种；只是看哪一种，不保存）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AccessTab {
    Skill,
    Mcp,
    Tool,
}

impl AccessTab {
    const ALL: [AccessTab; 3] = [AccessTab::Skill, AccessTab::Mcp, AccessTab::Tool];
}

/// 这一页默认收起、只显示其一的部分（设置搜索命中其中的项时展开、切过去）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    /// 接入 AI 工具
    Access,
    /// 内置的危险命令规则
    Builtin,
    /// 接入 AI 工具中的一种方式
    Tab(AccessTab),
}

pub(crate) struct CliPage {
    /// 外部 CLI 的开关（本机设置）
    enabled: bool,
    /// Termlet 没有打开时由命令行自动在后台启动（本机设置）
    auto_start: bool,
    approval: Approval,
    /// 关闭的内置规则（设置中不认识的 ID 原样保留）
    disabled_rules: Vec<String>,
    pub(super) custom: Vec<CustomRule>,
    next_key: u64,
    test: Entity<InputState>,
    /// 规则测试的结果：`None` 为没有输入命令，`Some(None)` 为没有命中
    pub(super) test_result: Option<Option<Rule>>,
    /// 按草稿中的规则建好的检查器，规则改了时清掉、测试时再建
    guard: Option<Guard>,
    pub(super) tool: Entity<ToolSection>,
    pub(super) skill: Entity<SkillSection>,
    pub(super) mcp: Entity<McpSection>,
    /// 展开着“接入 AI 工具”（默认收起）
    pub(super) access_open: bool,
    /// “接入 AI 工具”中显示的方式
    pub(super) access_tab: AccessTab,
    /// 勾选开关时已经自动展开过“接入 AI 工具”（只展开一次，之后由用户自己收起、展开）
    access_auto_opened: bool,
    /// 展开着内置规则的列表（默认收起）
    pub(super) builtin_open: bool,
    /// 允许 AI 工具与脚本使用的主机有几台（主机改了时重算）
    pub(super) allowed_hosts: usize,
    _subscriptions: Vec<Subscription>,
}

/// 允许 AI 工具与脚本使用的主机有几台（只有 SSH 主机能用，与命令行服务一致）。
fn count_allowed_hosts(cx: &App) -> usize {
    AppState::store(cx)
        .list::<Host>()
        .iter()
        .filter(|record| record.doc.cli_usable())
        .count()
}

impl CliPage {
    pub(crate) fn new(
        settings: &Settings,
        local: &LocalSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_env(settings, local, CliEnv::system(cx), window, cx)
    }

    /// 指定本机环境（应用程序的路径、用户主目录），测试中用临时目录。
    pub(super) fn with_env(
        settings: &Settings,
        local: &LocalSettings,
        env: CliEnv,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let test = cx
            .new(|cx| InputState::new(window, cx).placeholder(t!("cli_ui.rules.test_placeholder")));
        let tool = {
            let env = env.clone();
            cx.new(|cx| ToolSection::new(&env, cx))
        };
        let mcp = cx.new(|cx| McpSection::new(&env, local, window, cx));
        let skill = cx.new(|cx| SkillSection::new(env, cx));
        let subscriptions = vec![
            cx.subscribe(&test, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_test(cx);
                    cx.notify();
                }
            }),
            // “接入 AI 工具”收起时行尾的摘要写 Skill 与 HTTP 的状态
            cx.observe(&skill, |_, _, cx| cx.notify()),
            cx.observe(&mcp, |_, _, cx| cx.notify()),
            cx.subscribe(
                &AppState::global(cx).store.clone(),
                |this, _, event: &StoreEvent, cx| {
                    if matches!(event, StoreEvent::Changed(Kind::Host)) {
                        this.allowed_hosts = count_allowed_hosts(cx);
                        cx.notify();
                    }
                },
            ),
        ];
        let guard = &settings.guard;
        let mut this = Self {
            enabled: local.cli.enabled,
            auto_start: local.cli.auto_start,
            approval: guard.approval,
            disabled_rules: guard.disabled_rules.clone(),
            custom: Vec::new(),
            next_key: 0,
            test,
            test_result: None,
            guard: None,
            tool,
            skill,
            mcp,
            access_open: false,
            // 打开过 HTTP 的多半在用 MCP
            access_tab: if local.cli.http.enabled {
                AccessTab::Mcp
            } else {
                AccessTab::Skill
            },
            access_auto_opened: false,
            builtin_open: false,
            allowed_hosts: count_allowed_hosts(cx),
            _subscriptions: subscriptions,
        };
        for pattern in &guard.custom_rules {
            this.push_custom(pattern, window, cx);
        }
        this
    }

    /// 写进设置：外部 CLI 与 MCP 的 HTTP 接入的开关、端口写本机设置，规则写同步的设置（其余字段不动）。
    pub(crate) fn apply(&self, settings: &mut Settings, local: &mut LocalSettings, cx: &App) {
        local.cli.enabled = self.enabled;
        local.cli.auto_start = self.auto_start;
        self.mcp.read(cx).http.read(cx).apply(&mut local.cli.http);
        let guard = &mut settings.guard;
        guard.disabled_rules = self.disabled_rules.clone();
        guard.custom_rules = custom_patterns(self.custom.iter().map(|r| r.pattern.as_str()));
        guard.approval = self.approval;
    }

    /// 立即执行的操作（重新生成令牌、安装 Skill、修改 PATH）正在进行（这时设置不重新载入这一页）。
    pub(crate) fn is_busy(&self, cx: &App) -> bool {
        self.mcp.read(cx).http.read(cx).is_busy()
            || self.skill.read(cx).is_busy()
            || self.tool.read(cx).is_busy()
    }

    /// 保存时有不合法的值：在收起的“接入 AI 工具”中（MCP 的 HTTP 端口）时展开它、切到 HTTP，看得到哪里不对。
    pub(crate) fn reveal_invalid(&mut self, cx: &mut Context<Self>) {
        if self.mcp.read(cx).http.read(cx).validate().is_err() {
            self.access_open = true;
            self.access_tab = AccessTab::Mcp;
            self.mcp.update(cx, |mcp, cx| {
                mcp.access = Access::Http;
                cx.notify();
            });
            cx.notify();
        }
    }

    /// “接入 AI 工具”中显示的方式。
    pub(crate) fn access_tab(&self) -> AccessTab {
        self.access_tab
    }

    /// 默认收起的一部分现在开着没有（设置搜索命中其中的项时展开）。
    pub(crate) fn part_open(&self, part: Part) -> bool {
        match part {
            Part::Access => self.access_open,
            Part::Builtin => self.builtin_open,
            Part::Tab(tab) => self.access_open && self.access_tab == tab,
        }
    }

    /// 展开或收起默认收起的一部分；一种方式“展开”即展开“接入 AI 工具”并切到它，收起时不动。
    pub(crate) fn set_part_open(&mut self, part: Part, open: bool, cx: &mut Context<Self>) {
        match part {
            Part::Access => self.access_open = open,
            Part::Builtin => self.builtin_open = open,
            Part::Tab(tab) if open => {
                self.access_open = true;
                self.access_tab = tab;
            }
            Part::Tab(_) => {}
        }
        cx.notify();
    }

    /// 关掉了几条内置规则（设置中不认识的 ID 不算）。
    fn disabled_builtin(&self) -> usize {
        builtin_rules()
            .filter(|rule| self.disabled_rules.iter().any(|d| d == rule.id()))
            .count()
    }

    /// 有不能使用的自定义规则（不合法的正则、会匹配空命令的、超出数量上限的）时不能保存。
    pub(crate) fn validate(&self, cx: &App) -> Result<(), SharedString> {
        if self.custom_errors().iter().any(Option::is_some) {
            return Err(t!("cli_ui.rules.fix_custom"));
        }
        self.mcp.read(cx).http.read(cx).validate()
    }

    /// 各行自定义规则的错误：正则本身的错误，以及非空的规则中排在上限之后的（保存后会被跳过）。
    fn custom_errors(&self) -> Vec<Option<RuleError>> {
        let mut filled = 0;
        self.custom
            .iter()
            .map(|row| {
                if row.pattern.trim().is_empty() {
                    return None;
                }
                filled += 1;
                if filled > MAX_CUSTOM_RULES {
                    Some(RuleError::TooMany)
                } else {
                    row.error.clone()
                }
            })
            .collect()
    }

    fn push_custom(&mut self, pattern: &str, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.next_key;
        self.next_key += 1;
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("cli_ui.rules.custom_placeholder"))
                .default_value(pattern.to_string())
        });
        let subscription = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let value = input.read(cx).value().to_string();
            if let Some(row) = this.custom.iter_mut().find(|r| r.key == key) {
                row.error = custom_error(&value);
                row.pattern = value;
            }
            this.rules_changed(cx);
        });
        self.custom.push(CustomRule {
            key,
            input,
            pattern: pattern.to_string(),
            error: custom_error(pattern),
            _subscription: subscription,
        });
    }

    /// 草稿中的规则改了：规则测试按新的规则重算。
    fn rules_changed(&mut self, cx: &mut Context<Self>) {
        self.guard = None;
        self.refresh_test(cx);
        cx.notify();
    }

    fn refresh_test(&mut self, cx: &App) {
        let command = self.test.read(cx).value();
        if command.trim().is_empty() {
            self.test_result = None;
            return;
        }
        if self.guard.is_none() {
            let settings = draft_settings(
                &self.disabled_rules,
                custom_patterns(self.custom.iter().map(|r| r.pattern.as_str())),
                self.approval,
            );
            self.guard = Some(Guard::from_settings(&settings).0);
        }
        self.test_result = self
            .guard
            .as_ref()
            .and_then(|guard| test_command(guard, &command));
    }

    // ------------------------------------------------------------ 渲染

    /// 访问：开关（开着时写明允许了几台主机）与它的子项“Termlet 没有打开时也能使用”（开关关着时不能改）。
    fn render_access_card(&self, hits: &Hits, cx: &mut Context<Self>) -> Div {
        let hosts = self.enabled.then(|| {
            let status = if self.allowed_hosts == 0 {
                section::status(Tone::Attention, t!("cli_ui.allowed_hosts_none_note"), cx)
            } else {
                section::status(
                    Tone::Neutral,
                    t!("cli_ui.allowed_hosts", count = self.allowed_hosts),
                    cx,
                )
            };
            div().id("cli-allowed-hosts").test_support().child(status)
        });
        let enabled_row = v_flex()
            .child(section::switch_row(
                "cli-enabled",
                t!("cli_ui.enabled"),
                Some(t!("cli_ui.enabled_hint")),
                self.enabled,
                true,
                true,
                false,
                false,
                cx.listener(|this, checked: &bool, _, cx| {
                    this.enabled = *checked;
                    // HTTP 的状态行据此说明要先打开这一项
                    let http = this.mcp.read(cx).http.clone();
                    http.update(cx, |http, cx| http.set_cli_enabled(*checked, cx));
                    // 接下来要接上 AI 工具：第一次勾选时展开那一节
                    if *checked && !this.access_auto_opened {
                        this.access_open = true;
                        this.access_auto_opened = true;
                    }
                    cx.notify();
                }),
                cx,
            ))
            .when_some(hosts, |this, hosts| {
                this.child(section::stack_row(true, true, cx).py_1p5().child(hosts))
            });
        let auto_start_row = section::switch_row(
            "cli-auto-start",
            t!("cli_ui.auto_start"),
            Some(t!("cli_ui.auto_start_hint")),
            self.auto_start,
            true,
            false,
            true,
            !self.enabled,
            cx.listener(|this, checked: &bool, _, cx| {
                this.auto_start = *checked;
                cx.notify();
            }),
            cx,
        );
        let audit = Button::new("cli-open-audit")
            .outline()
            .small()
            .icon(IconName::FileText)
            .label(t!("cli_ui.audit.open"))
            .on_click(|_, window, cx| super::open_audit(window, cx))
            .into_any_element();
        section::card(cx)
            .child(hits.mark_row(enabled_row, "cli-enabled", cx))
            .child(hits.mark_row(auto_start_row, "cli-auto-start", cx))
            .child(hits.mark_row(
                section::row_item(
                    t!("cli_ui.audit.label"),
                    Some(t!("cli_ui.audit.hint")),
                    true,
                    false,
                    false,
                    false,
                    audit,
                    cx,
                ),
                "cli-audit",
                cx,
            ))
    }

    /// “接入 AI 工具”收起时行尾的摘要：没有允许访问、Skill 装了几处、HTTP 在监听或没能监听。
    fn access_summary(&self, cx: &App) -> impl IntoElement + use<> {
        let mut items = Vec::new();
        if !self.enabled {
            items.push(section::status(
                Tone::Neutral,
                t!("cli_ui.summary.no_access"),
                cx,
            ));
        }
        match self.skill.read(cx).installed() {
            Some(0) => items.push(section::status(
                Tone::Neutral,
                t!("cli_ui.summary.no_skill"),
                cx,
            )),
            Some(count) => items.push(section::status(
                Tone::Neutral,
                t!("cli_ui.summary.skill", count = count),
                cx,
            )),
            None => {}
        }
        // HTTP 开着才写：在监听意味着开着端口，收起时也要看得到
        match self.mcp.read(cx).http.read(cx).status {
            HttpStatus::Listening { .. } => items.push(section::status(
                Tone::Active,
                t!("cli_ui.summary.http_on"),
                cx,
            )),
            HttpStatus::Failed { .. } => items.push(section::status(
                Tone::Error,
                t!("cli_ui.summary.http_failed"),
                cx,
            )),
            HttpStatus::Off => {}
        }
        h_flex()
            .id("cli-access-summary")
            .test_support()
            .flex_none()
            .gap_3()
            .children(items)
    }

    /// 接入 AI 工具：三种方式的分段，下面是选中的一种与它适合谁。
    fn render_access(&self, hits: &Hits, cx: &mut Context<Self>) -> Div {
        let tab = self.access_tab;
        let (anchor, hint, content) = match tab {
            AccessTab::Skill => (
                "cli-skill",
                t!("cli_ui.skill.hint"),
                self.skill.clone().into_any_element(),
            ),
            AccessTab::Mcp => (
                "cli-mcp",
                t!("cli_ui.mcp.hint"),
                self.mcp.clone().into_any_element(),
            ),
            AccessTab::Tool => (
                "cli-tool",
                t!("cli_ui.tool.hint"),
                self.tool.clone().into_any_element(),
            ),
        };
        section::stack_row(true, false, cx)
            .child(section::hint(t!("cli_ui.access_hint"), cx))
            .child(
                h_flex().child(
                    section::segmented(TabBar::new("cli-access-tabs"), cx)
                        .selected_index(
                            AccessTab::ALL
                                .iter()
                                .position(|t| *t == tab)
                                .unwrap_or_default(),
                        )
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            if let Some(tab) = AccessTab::ALL.get(*ix) {
                                this.access_tab = *tab;
                                cx.notify();
                            }
                        }))
                        .child(Tab::new().label(t!("cli_ui.skill.label")))
                        .child(Tab::new().label(t!("cli_ui.mcp.label")))
                        .child(Tab::new().label(t!("cli_ui.tool.label"))),
                ),
            )
            .child(
                hits.mark(
                    v_flex()
                        .gap_2()
                        .child(section::hint(hint, cx))
                        .child(content),
                    anchor,
                    cx,
                ),
            )
    }

    fn render_approval(&self, cx: &mut Context<Self>) -> Div {
        section::row_item(
            t!("cli_ui.rules.approval"),
            Some(t!(
                "cli_ui.rules.approval_hint",
                seconds = APPROVAL_TIMEOUT.as_secs()
            )),
            false,
            true,
            false,
            false,
            section::segmented(TabBar::new("cli-approval"), cx)
                .selected_index(
                    APPROVALS
                        .iter()
                        .position(|a| *a == self.approval)
                        .unwrap_or(0),
                )
                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(approval) = APPROVALS.get(*ix) {
                        this.approval = *approval;
                        cx.notify();
                    }
                }))
                .child(Tab::new().label(t!("cli_ui.rules.approval_ask")))
                .child(Tab::new().label(t!("cli_ui.rules.approval_block")))
                .into_any_element(),
            cx,
        )
    }

    fn render_builtin(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, border, radius) = (theme.muted_foreground, theme.border, theme.radius);
        let mono = theme.mono_font_family.clone();
        let last = builtin_rules().len().saturating_sub(1);
        let rows = builtin_rules().enumerate().map(|(i, rule)| {
            let id = rule.id();
            let enabled = !self.disabled_rules.iter().any(|d| d == id);
            v_flex()
                .gap_0p5()
                .px_3()
                .py_1p5()
                .when(i < last, |this| this.border_b_1().border_color(border))
                .child(
                    Checkbox::new(SharedString::from(format!("cli-rule-{id}")))
                        .label(rule_name(rule))
                        .checked(enabled)
                        .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                            set_rule_enabled(&mut this.disabled_rules, id, *checked);
                            this.rules_changed(cx);
                        })),
                )
                .child(
                    div()
                        .pl_6()
                        .text_xs()
                        .text_color(muted)
                        .font_family(mono.clone())
                        .child(id),
                )
        });
        v_flex()
            .border_1()
            .border_color(border)
            .rounded(radius)
            .bg(section::sub_row_bg(cx))
            .overflow_hidden()
            .children(rows)
    }

    /// 自定义规则：标题行的行尾是“添加规则”，说明紧跟各行。
    fn render_custom(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let danger = theme.danger;
        let mono = theme.mono_font_family.clone();
        let errors = self.custom_errors();
        let full = self.custom.len() >= MAX_CUSTOM_RULES;
        let rows = self.custom.iter().zip(errors).map(|(row, error)| {
            let key = row.key;
            v_flex()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&row.input)
                                    .small()
                                    .font_family(mono.clone())
                                    .id(("cli-custom-rule", key)),
                            ),
                        )
                        .child(
                            Button::new(("cli-custom-rule-delete", key))
                                .ghost()
                                .small()
                                .icon(IconName::Trash)
                                .tooltip(t!("cli_ui.rules.delete"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.custom.retain(|r| r.key != key);
                                    this.rules_changed(cx);
                                })),
                        ),
                )
                .when_some(error, |this, error| {
                    this.child(
                        div()
                            .id(("cli-custom-rule-error", key))
                            .test_support()
                            .text_xs()
                            .text_color(danger)
                            .child(error_text(&error)),
                    )
                })
        });
        let add = Button::new("cli-custom-rule-add")
            .outline()
            .small()
            .icon(IconName::Plus)
            .label(t!("cli_ui.rules.add"))
            .disabled(full)
            .on_click(cx.listener(|this, _, window, cx| {
                this.push_custom("", window, cx);
                if let Some(row) = this.custom.last() {
                    row.input.update(cx, |s, cx| s.focus(window, cx));
                }
                cx.notify();
            }));
        section::stack_row(false, false, cx)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(section::subheading(t!("cli_ui.rules.custom")).flex_1())
                    .child(add),
            )
            .children(rows)
            .when(full, |this| {
                this.child(section::hint(
                    t!("cli_ui.rules.too_many", max = MAX_CUSTOM_RULES),
                    cx,
                ))
            })
            .child(section::hint(t!("cli_ui.rules.custom_hint"), cx))
    }

    /// 测试命令：说明紧跟输入框，结果出现在说明下面，不把说明挤开。
    fn render_test(&self, cx: &mut Context<Self>) -> Div {
        let mono = cx.theme().mono_font_family.clone();
        let result = self.test_result.as_ref().map(|hit| {
            let tone = match (hit, self.approval) {
                (None, _) => Tone::Neutral,
                (Some(_), Approval::Ask) => Tone::Attention,
                (Some(_), Approval::Block) => Tone::Error,
            };
            div()
                .id("cli-rule-test-result")
                .test_support()
                .child(section::status(
                    tone,
                    outcome_text(hit.as_ref(), self.approval),
                    cx,
                ))
        });
        section::stack_row(false, false, cx)
            .on_action(|_: &gpui_kit::base::actions::Confirm, _, _| {})
            .child(section::subheading(t!("cli_ui.rules.test")))
            .child(
                Input::new(&self.test)
                    .small()
                    .font_family(mono)
                    .id("cli-rule-test"),
            )
            .child(section::hint(t!("cli_ui.rules.test_hint"), cx))
            .children(result)
    }
}

impl Render for CliPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hits = crate::settings::search::hits(window, cx);
        let access_body = self
            .access_open
            .then(|| self.render_access(&hits, cx).into_any_element());
        let access_fold = hits.mark_row(
            section::fold_card(
                "cli-access",
                t!("cli_ui.section.tool"),
                self.access_open,
                false,
                Some(self.access_summary(cx).into_any_element()),
                access_body,
                cx.listener(|this, _, _, cx| {
                    this.access_open = !this.access_open;
                    cx.notify();
                }),
                cx,
            ),
            "cli-access",
            cx,
        );
        let rules_card = section::card(cx)
            .child(hits.mark_row(self.render_approval(cx), "cli-approval", cx))
            // 15 条内置规则逐条列出时太长，默认收成一行（写明启用了几条）
            .child(
                hits.mark_row(
                    section::stack_row(false, false, cx)
                        .child(
                            section::fold(
                                "cli-builtin-rules",
                                t!("cli_ui.rules.builtin"),
                                self.builtin_open,
                                cx.listener(|this, _, _, cx| {
                                    this.builtin_open = !this.builtin_open;
                                    cx.notify();
                                }),
                            )
                            .part()
                            .summary(section::status(
                                Tone::Neutral,
                                t!(
                                    "cli_ui.rules.builtin_enabled",
                                    enabled = builtin_rules().count() - self.disabled_builtin(),
                                    total = builtin_rules().count()
                                ),
                                cx,
                            )),
                        )
                        .when(self.builtin_open, |this| {
                            this.child(self.render_builtin(cx))
                        }),
                    "cli-builtin-rules",
                    cx,
                ),
            )
            .child(hits.mark_row(self.render_custom(cx), "cli-custom-rules", cx))
            .child(hits.mark_row(self.render_test(cx), "cli-rule-test", cx));

        v_flex()
            .gap_4()
            .child(self.render_access_card(&hits, cx))
            .child(access_fold)
            .child(
                hits.mark(
                    v_flex()
                        .gap_1p5()
                        .child(section::group(
                            Some(t!("cli_ui.section.rules")),
                            None,
                            rules_card,
                            cx,
                        ))
                        .child(section::hint(t!("cli_ui.rules.hint"), cx)),
                    "cli-rules",
                    cx,
                ),
            )
    }
}
