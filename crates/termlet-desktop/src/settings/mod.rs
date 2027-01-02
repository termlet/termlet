//! 设置：主窗口停靠区中的一个 Tab（[`panel::SettingsPanel`]，一个窗口最多一个），左侧分类导航，右侧是该分类的内容，
//! 底部的保存条上“保存”一次写入所有分类的修改，“放弃修改”回到上次保存的值。保存后 Tab 不关，可以接着改。
//!
//! - 草稿：打开时从存储取一份，界面上的修改都在草稿里，保存时与存储中现在的值按字段三方合并（见
//!   [`termlet_core::model::merge_settings`]）：Tab 开着期间别处（标题栏、命令面板、云同步、另一个窗口）改的字段不会被
//!   这里的旧值覆盖。没有未保存的修改时别处改了设置，界面跟着重新载入（[`SettingsForm::reload_from_store`]）。
//! - 立即执行的操作（导入、清除、复制、安装等，与“保存”无关）的结果写在保存条左边的提示行里，换分类时清掉。
//! - 锁定时清空各页中输入到一半的密码。
//! - 导航顶上可以搜索（[`search`]）：按分类名、设置项的标题与说明过滤分类，命中的项加底色。

mod fonts;
mod highlight;
mod host_cas;
mod known_hosts;
mod local;
pub(crate) mod panel;
mod schemes;
pub(crate) mod search;
pub(crate) mod section;
mod shortcuts;
mod startup;
mod toolbar;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::AlertDialog;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::sidebar::{SidebarItem as _, SidebarMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, PathPromptOptions, Render, ScrollHandle,
    SharedString, Styled as _, Subscription, Task, TestSupportExt as _, Window, canvas, div, point,
    prelude::FluentBuilder as _, px, rems,
};
use termlet_core::history;
use termlet_core::model::{
    CursorShape, ExternalLaunch, IconStyle, LanguageSetting, LocalSettings, MonitorBar,
    RemoteEditorSetting, RightClick, Settings, TabPosition, ThemeSetting, merge_local_settings,
    merge_settings,
};
use termlet_core::store::{Store, StoreEvent};

use crate::app_state::AppState;
use crate::choice::{Choice, ChoiceState, choice_state, chosen};
use crate::cli_ui::CliPart;
use crate::notify::{self, Notice, NoticeLine};
use crate::prose::prose;
use crate::scrolling::TrackedScroll as _;
use crate::{store_errors, t};

use highlight::HighlightPage;
use known_hosts::KnownHostsPage;
use local::LocalPage;
use schemes::SchemesPage;
use section::Tone;
use shortcuts::ShortcutsPage;
use startup::StartupSection;
use toolbar::ToolbarPage;

/// 设置的分类（左侧导航的一项）。不超过 12 个（CLAUDE.md 的“防臃肿”）；原来单独成类、后来并进别的分类的几项，从别处
/// 打开时用 [`Target`] 直接去那里。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    /// 含标题栏的工具栏（一节，默认收起）
    General,
    Terminal,
    Local,
    /// 配色与高亮：终端配色、关键词高亮两个页签
    Colors,
    Connection,
    /// 应用锁、主机 CA 与主机指纹
    Security,
    Cli,
    Backup,
    Sync,
    Shortcuts,
    /// 隐私与诊断：使用统计、崩溃报告、诊断信息、日志的详细程度（原来在“关于”中）
    Privacy,
    About,
}

impl Page {
    pub(crate) const ALL: [Page; 12] = [
        Page::General,
        Page::Terminal,
        Page::Local,
        Page::Colors,
        Page::Connection,
        Page::Security,
        Page::Cli,
        Page::Backup,
        Page::Sync,
        Page::Shortcuts,
        Page::Privacy,
        Page::About,
    ];

    pub(crate) fn title(self) -> SharedString {
        t!(self.title_key())
    }

    /// 分类名的文案键（搜索时按五种语言的分类名匹配）。“AI 与自动化”与 `termlet` 的错误说明中“设置中的「AI 与
    /// 自动化」”一致。
    fn title_key(self) -> &'static str {
        match self {
            Page::General => "settings.nav.general",
            Page::Terminal => "settings.nav.terminal",
            Page::Local => "settings.nav.local",
            Page::Colors => "settings.nav.colors",
            Page::Connection => "settings.nav.connection",
            Page::Security => "lock_ui.nav.security",
            Page::Cli => "cli_ui.nav",
            Page::Backup => "settings.nav.backup",
            Page::Sync => "sync_ui.nav",
            Page::Shortcuts => "settings.nav.shortcuts",
            Page::Privacy => "settings.nav.privacy",
            Page::About => "settings.nav.about",
        }
    }

    /// 页标题行尾的“用户指南 ↗”链到的一章（放不下的说明都在那里）；没有时不显示。
    fn guide(self) -> Option<crate::website::GuideChapter> {
        match self {
            Page::General => Some(crate::website::GuideChapter::Interface),
            Page::Local => Some(crate::website::GuideChapter::LocalTerminals),
            Page::Connection => Some(crate::website::GuideChapter::Connection),
            Page::Security => Some(crate::website::GuideChapter::AppLock),
            Page::Backup => Some(crate::website::GuideChapter::Backup),
            Page::Shortcuts => Some(crate::website::GuideChapter::Shortcuts),
            Page::About => Some(crate::website::GuideChapter::Diagnostics),
            Page::Terminal => Some(crate::website::GuideChapter::Terminal),
            Page::Colors => Some(crate::website::GuideChapter::Terminal),
            Page::Sync => Some(crate::website::GuideChapter::Sync),
            Page::Privacy => Some(crate::website::GuideChapter::Diagnostics),
            Page::Cli => Some(crate::website::GuideChapter::CommandLine),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Page::General => Icon::new(IconName::SlidersHorizontal),
            Page::Terminal => Icon::new(IconName::SquareTerminal),
            Page::Local => Icon::new(IconName::Laptop),
            Page::Colors => Icon::new(IconName::Palette),
            Page::Connection => Icon::new(IconName::Network),
            Page::Security => Icon::new(IconName::ShieldCheck),
            Page::Cli => Icon::new(IconName::Bot),
            Page::Backup => Icon::new(IconName::DatabaseBackup),
            Page::Sync => Icon::new(IconName::Cloud),
            Page::Shortcuts => Icon::new(IconName::Keyboard),
            Page::Privacy => Icon::new(IconName::Activity),
            Page::About => Icon::new(IconName::Info),
        }
    }

    /// 导航项的 ID（按分类命名，加入新的分类不影响别的）。
    pub(crate) fn nav_id(self) -> SharedString {
        match self {
            Page::General => "settings-nav-general".into(),
            Page::Terminal => "settings-nav-terminal".into(),
            Page::Local => "settings-nav-local".into(),
            Page::Colors => "settings-nav-colors".into(),
            Page::Connection => "settings-nav-connection".into(),
            Page::Security => "settings-nav-security".into(),
            Page::Cli => "settings-nav-cli".into(),
            Page::Backup => "settings-nav-backup".into(),
            Page::Sync => "settings-nav-sync".into(),
            Page::Shortcuts => "settings-nav-shortcuts".into(),
            Page::Privacy => "settings-nav-privacy".into(),
            Page::About => "settings-nav-about".into(),
        }
    }
}

/// 打开设置时要去的地方：一个分类，或者分类中的某一处。工具栏、终端配色、关键词高亮原来各是一类，并进别的分类后，
/// 从标题栏、命令面板、菜单打开它们时仍直接去那里（展开那一节、切到那个页签）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Page(Page),
    /// “通用”中的工具栏（展开并滚到那里）
    Toolbar,
    /// “配色与高亮”的终端配色页签
    Schemes,
    /// “配色与高亮”的关键词高亮页签
    Highlight,
    /// “连接”中的“ssh-agent、X11 与本机代理”一节（展开；那里的值不合法时）
    ConnectionAdvanced,
}

impl Target {
    /// 所在的分类。
    pub(crate) fn page(self) -> Page {
        match self {
            Target::Page(page) => page,
            Target::Toolbar => Page::General,
            Target::Schemes | Target::Highlight => Page::Colors,
            Target::ConnectionAdvanced => Page::Connection,
        }
    }
}

impl From<Page> for Target {
    fn from(page: Page) -> Self {
        Target::Page(page)
    }
}

/// 页上可以展开、收起的一节（默认收起的低频项）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Fold {
    /// 通用：标题栏的工具栏
    Toolbar,
    /// 终端：状态条与通知
    StatusBar,
    /// 终端：文件传输
    FileTransfer,
    /// 终端：会话日志与录制
    Logs,
    /// 终端：命令历史与补全
    History,
    /// 连接：ssh-agent、X11 与本机代理
    ConnectionAdvanced,
}

impl Fold {
    /// 标题按钮的元素 ID。
    fn id(self) -> &'static str {
        match self {
            Fold::Toolbar => "settings-fold-toolbar",
            Fold::StatusBar => "settings-fold-status-bar",
            Fold::FileTransfer => "settings-fold-file-transfer",
            Fold::Logs => "settings-fold-logs",
            Fold::History => "settings-fold-history",
            Fold::ConnectionAdvanced => "settings-fold-connection-advanced",
        }
    }

    fn title(self) -> SharedString {
        match self {
            Fold::Toolbar => t!("toolbar.nav"),
            Fold::StatusBar => t!("settings.section.status_bar"),
            Fold::FileTransfer => t!("settings.section.file_transfer"),
            Fold::Logs => t!("settings.section.logs"),
            Fold::History => t!("settings.section.history"),
            Fold::ConnectionAdvanced => t!("settings.section.connection_advanced"),
        }
    }
}

/// “配色与高亮”中显示的页签。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ColorsTab {
    Schemes,
    Highlight,
}

/// 字号、历史行数、保活间隔的范围。
const FONT_SIZE: (u16, u16) = (8, 32);
const SCROLLBACK: (u32, u32) = (1000, 100_000);
const KEEPALIVE: (u32, u32) = (0, 600);

/// 让 shell 输出 OSC 133 提示符标记（命令历史据此准确记录）与 OSC 7 当前目录的配置片段，由用户自己加到服务器上。
/// bash 需要 4.4 起才有 PS0；fish 4 起默认输出，不需要配置。
const SHELL_SNIPPETS: [(&str, &str, &str); 2] = [
    (
        "bash",
        "~/.bashrc",
        r#"PS1='\[\e]133;A\a\e]7;file://\h$PWD\a\]'"$PS1"'\[\e]133;B\a\]'
PS0=$'\e]133;C\a'"$PS0""#,
    ),
    (
        "zsh",
        "~/.zshrc",
        r#"autoload -Uz add-zsh-hook
termlet_prompt() { print -n "\e]133;A\a\e]7;file://$HOST$PWD\a" }
termlet_preexec() { print -n '\e]133;C\a' }
add-zsh-hook precmd termlet_prompt
add-zsh-hook preexec termlet_preexec
PS1="$PS1"$'%{\e]133;B\a%}'"#,
    ),
];

/// 设置这一栏窄于它（rem）时，分类导航只显示图标（悬停显示分类名）：与终端并排、窗口窄、界面放大时给内容留地方。
const COMPACT_NAV_WIDTH: f32 = 40.;

/// 右侧内容的最大宽度（rem）：窗口再宽也不把说明拉成很长的一行。
const CONTENT_MAX_WIDTH: f32 = 46.;

/// 打开设置，去 `target`（一个分类或其中的某一处）：在这个窗口中打开设置 Tab，已经开着时切过去。不在工作区自己的更新
/// 中调用（工作区里用 [`crate::workspace::Workspace::open_settings`]）。
pub fn open(target: impl Into<Target>, window: &mut Window, cx: &mut App) {
    let target = target.into();
    match crate::workspace::Workspace::in_window(window, cx) {
        Some(workspace) => workspace.update(cx, |workspace, cx| {
            workspace.open_settings(target, window, cx)
        }),
        None => tracing::warn!(target = ?target, "这个窗口不是主窗口，打不开设置"),
    }
}

pub(crate) struct SettingsForm {
    page: Page,
    /// 导航顶上的搜索框（见 [`search`]）
    search: Entity<InputState>,
    /// 搜索命中的项（没有在搜索时什么也不命中），各页渲染时据此加底色
    hits: Rc<search::Hits>,
    /// 有命中的分类与各自命中的项数；没有在搜索时为 `None`（导航显示全部分类）
    found: Option<Vec<(Page, usize)>>,
    /// 画完这一帧后滚到第一个命中的项（搜索的文字变了、搜索时换了分类）
    reveal: bool,
    /// 搜索展开的几节（不是自己点开的）：边输入边搜时，不再命中的收起，免得越开越多
    search_opened: HashSet<search::Place>,
    /// 展开着的几节（默认都收起）
    folds: HashSet<Fold>,
    /// “配色与高亮”中显示的页签
    colors_tab: ColorsTab,
    /// 整个设置的焦点：焦点在里面时操作的结果写进这里的提示行，Ctrl+S 保存
    focus: gpui_kit::FocusHandle,
    /// 左侧分页导航的焦点（见 [`crate::page_nav`]）
    nav_focus: gpui_kit::FocusHandle,
    store: Arc<Store>,
    /// 载入时（打开、保存、放弃、重新载入）存储中的设置：保存时以它为基准与存储中现在的值三方合并
    initial: Settings,
    initial_local: LocalSettings,
    /// 正在编辑的设置（复选框直接改这里，输入框与下拉框在保存时读出）
    draft: Settings,
    local: LocalSettings,
    /// 载入时界面上的值（[`Self::collect`]）：现在的与它不同才算有未保存的修改。不直接与 `initial` 比：有的值读进
    /// 界面再读出来会规范化（多余的空格、旧版本的写法），没动过也不该算修改
    baseline: Option<(Settings, LocalSettings)>,
    /// 有未保存的修改（界面上的值可能变了时由 [`Self::refresh_dirty`] 重新计算；Tab 名前的“●”、保存条据此显示）
    dirty: bool,
    /// 各分类中有未保存修改的集合（用于左侧导航蓝点与底部保存条列出分类名）
    dirty_pages: HashSet<Page>,
    /// 上一帧设置这一栏的位置与大小：窄时分类导航只显示图标
    bounds: Rc<Cell<gpui_kit::Bounds<gpui_kit::Pixels>>>,
    language: Entity<ChoiceState<LanguageSetting>>,
    /// 界面大小（本机设置，见 [`crate::ui_scale::choices`]）
    ui_scale: Entity<ChoiceState<u16>>,
    /// 文件管理中“在编辑器中打开”显示哪些编辑器（本机设置）
    remote_editor: Entity<ChoiceState<RemoteEditorSetting>>,
    /// 启动时打开（本机设置）
    startup: Entity<StartupSection>,
    /// 标题栏的工具栏（本机设置）
    toolbar: Entity<ToolbarPage>,
    font_size: Entity<InputState>,
    scrollback: Entity<InputState>,
    font_family: Entity<ChoiceState<String>>,
    /// 本机的等宽字体；`None` 为还在读取
    installed_fonts: Option<Arc<Vec<String>>>,
    right_click: Entity<ChoiceState<RightClick>>,
    log_dir: Entity<InputState>,
    /// 会话录制的目录（本机设置）
    record_dir: Entity<InputState>,
    keepalive: Entity<InputState>,
    agent_path: Entity<InputState>,
    /// 本机的 X 显示（X11 转发，本机设置）
    x11_display: Entity<InputState>,
    /// 把本机代理借给服务器：本机的 HTTP 代理与服务器上的端口（本机设置）
    local_proxy: Entity<InputState>,
    local_proxy_port: Entity<InputState>,
    /// 打开设置时找到的系统代理（说明中显示）
    system_proxy: Option<String>,
    /// 这台电脑上确认过的代理命令有几条
    allowed_proxy_commands: usize,
    highlight: Entity<HighlightPage>,
    local_page: Entity<LocalPage>,
    shortcuts: Entity<ShortcutsPage>,
    known_hosts: Entity<KnownHostsPage>,
    security_page: Entity<crate::lock_ui::SecurityPage>,
    about_extras: Entity<crate::lock_ui::AboutExtras>,
    cli_page: Entity<crate::cli_ui::CliPage>,
    backup_page: Entity<crate::backup_ui::BackupPage>,
    sync_page: Entity<crate::sync_ui::SyncPage>,
    schemes: Entity<SchemesPage>,
    shell_snippets_open: bool,
    error: Option<SharedString>,
    /// 底部的提示行：立即执行的操作（导入、清除、复制等）的结果写在这里（见 [`crate::notify::show`]），换分类时清掉
    notice: Entity<NoticeLine>,
    /// 右边分类内容的滚动位置：换分类时回到顶上（否则沿用上一页滚到的位置）
    page_scroll: ScrollHandle,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsForm {
    pub(crate) fn new(
        target: impl Into<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = AppState::store(cx);
        let settings = store.settings();
        let local_settings = store.local_settings();
        let input = |value: String,
                     placeholder: SharedString,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let terminal = &settings.terminal;
        let language = choice_state(
            vec![
                Choice::new(t!("settings.language.system"), LanguageSetting::System),
                Choice::new("简体中文", LanguageSetting::ZhCn),
                Choice::new("繁體中文", LanguageSetting::ZhTw),
                Choice::new("English", LanguageSetting::En),
                Choice::new("日本語", LanguageSetting::Ja),
                Choice::new("한국어", LanguageSetting::Ko),
            ],
            &settings.appearance.language,
            false,
            window,
            cx,
        );
        let (scale_choices, scale) = crate::ui_scale::choices(
            cx.platform_info().os,
            crate::ui_scale::system_percent(cx),
            local_settings.window.ui_scale,
        );
        let ui_scale = choice_state(scale_choices, &scale, false, window, cx);
        let remote_editor = choice_state(
            vec![
                Choice::new(t!("settings.remote_editor.auto"), RemoteEditorSetting::Auto),
                Choice::new(
                    t!("settings.remote_editor.vscode"),
                    RemoteEditorSetting::VsCode,
                ),
                Choice::new(t!("settings.remote_editor.zed"), RemoteEditorSetting::Zed),
                Choice::new(t!("settings.remote_editor.off"), RemoteEditorSetting::Off),
            ],
            &local_settings.window.remote_editor,
            false,
            window,
            cx,
        );
        let startup = cx.new(|cx| StartupSection::new(&local_settings, window, cx));
        let toolbar = cx.new(|_| ToolbarPage::new(&local_settings.window.toolbar));
        let font_size = input(
            terminal.font_size.to_string(),
            SharedString::default(),
            window,
            cx,
        );
        let scrollback = input(
            terminal.scrollback.to_string(),
            SharedString::default(),
            window,
            cx,
        );
        let font_family = choice_state(
            font_choices(None, &terminal.font_family),
            &terminal.font_family,
            true,
            window,
            cx,
        );
        let right_click = choice_state(
            vec![
                Choice::new(t!("settings.right_click.auto"), RightClick::Auto),
                Choice::new(t!("settings.right_click.paste"), RightClick::Paste),
                Choice::new(t!("settings.right_click.menu"), RightClick::Menu),
            ],
            &terminal.right_click,
            false,
            window,
            cx,
        );
        let log_dir = input(
            local_settings.logs.session_log_dir.clone(),
            t!("settings.session_log_dir_default"),
            window,
            cx,
        );
        let record_dir = input(
            local_settings.logs.recording_dir.clone(),
            t!("settings.record_dir_default"),
            window,
            cx,
        );
        let keepalive = input(
            settings.connection.keepalive_seconds.to_string(),
            SharedString::default(),
            window,
            cx,
        );
        let agent_path = input(
            settings.connection.agent_path.clone(),
            t!("settings.agent_path_placeholder"),
            window,
            cx,
        );
        let x11_display = input(
            local_settings.connection.x11_display.clone(),
            t!(
                "settings.x11_display_placeholder",
                display = termlet_core::ssh::X11Options::local_display("")
            ),
            window,
            cx,
        );
        let local_proxy = input(
            local_settings.connection.local_proxy.clone(),
            t!("settings.local_proxy_placeholder"),
            window,
            cx,
        );
        let local_proxy_port = input(
            match local_settings.connection.local_proxy_port {
                0 => String::new(),
                port => port.to_string(),
            },
            t!("settings.local_proxy_port_placeholder"),
            window,
            cx,
        );
        let system_proxy = termlet_core::forward::system_proxy().map(|(a, _)| a.display());
        let allowed_proxy_commands = termlet_core::ssh::proxy_command::allowed_count(&store);
        let highlight = cx.new(|cx| HighlightPage::new(&settings.highlight, window, cx));
        let local_page = cx.new(|cx| LocalPage::new(&local_settings.shells, window, cx));
        let shortcuts = cx
            .new(|cx| ShortcutsPage::new(&settings.keybindings, terminal.right_click, window, cx));
        let known_hosts = cx.new(|cx| KnownHostsPage::new(window, cx));
        let security_page =
            cx.new(|cx| crate::lock_ui::SecurityPage::new(&local_settings, window, cx));
        let about_extras =
            cx.new(|cx| crate::lock_ui::AboutExtras::new(&settings, &local_settings, window, cx));
        let cli_page =
            cx.new(|cx| crate::cli_ui::CliPage::new(&settings, &local_settings, window, cx));
        let backup_page =
            cx.new(|cx| crate::backup_ui::BackupPage::new(&local_settings, window, cx));
        // 恢复替换了全部数据（包括设置）：草稿已经过时，从存储重新载入，结果写在提示行里
        let backup_restored = cx.subscribe_in(
            &backup_page,
            window,
            |this, _, event: &crate::backup_ui::BackupPageEvent, window, cx| match event {
                crate::backup_ui::BackupPageEvent::Restored { message, .. } => {
                    this.reload_from_store(true, window, cx);
                    notify::show(Notice::success(message.clone()), window, cx);
                }
            },
        );
        let sync_page = cx.new(|cx| crate::sync_ui::SyncPage::new(window, cx));
        let schemes = cx.new(|cx| SchemesPage::new(&settings, window, cx));
        let mut subscriptions = vec![
            // 字号改了：预览跟着变
            cx.observe(&font_size, |_, _, cx| cx.notify()),
            cx.observe(&font_family, |_, _, cx| cx.notify()),
            // “终端”分页显示当前的配色
            cx.observe(&schemes, |_, _, cx| cx.notify()),
            backup_restored,
            // 别处改了设置：没有未保存的修改时跟着重新载入
            cx.subscribe_in(
                &AppState::global(cx).store.clone(),
                window,
                |this, _, event: &StoreEvent, window, cx| {
                    if matches!(
                        event,
                        StoreEvent::SettingsChanged | StoreEvent::LocalSettingsChanged
                    ) {
                        this.on_external_change(window, cx);
                    }
                },
            ),
        ];
        // 锁定时清空各页中输入到一半的密码（锁屏盖住了设置，草稿照留）
        if let Some(model) = crate::lock_ui::lock_model(cx) {
            subscriptions.push(cx.observe_in(&model, window, |this, model, window, cx| {
                if model.read(cx).is_locked() {
                    this.clear_secrets(window, cx);
                }
            }));
        }
        // 界面上的值可能变了：重新算有没有未保存的修改。输入框看内容变化（光标闪烁也会通知，不用 observe），下拉框与
        // 各分页看通知；各分页里的输入框在这里够不着，焦点在设置里时按键后也算一次
        for input in [
            &font_size,
            &scrollback,
            &log_dir,
            &record_dir,
            &keepalive,
            &agent_path,
            &x11_display,
            &local_proxy,
            &local_proxy_port,
        ] {
            subscriptions.push(cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_dirty(cx);
                }
            }));
        }
        subscriptions.extend([
            cx.observe(&language, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&ui_scale, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&remote_editor, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&font_family, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&right_click, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&startup, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&toolbar, |this, _, cx| {
                this.refresh_dirty(cx);
                cx.notify();
            }),
            cx.observe(&highlight, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&local_page, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&shortcuts, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&security_page, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&about_extras, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&cli_page, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&backup_page, |this, _, cx| this.refresh_dirty(cx)),
            cx.observe(&schemes, |this, _, cx| this.refresh_dirty(cx)),
        ]);
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.search.placeholder"))
                .clean_on_escape()
        });
        subscriptions.push(cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_search(window, cx);
                }
            },
        ));
        // 设置关了：撤销这个窗口中登记的搜索结果
        subscriptions.push(cx.on_release(|this, cx| search::withdraw(&this.hits, cx)));
        let focus = cx.focus_handle();
        subscriptions.push(cx.observe_keystrokes({
            let focus = focus.clone();
            move |this, _, window, cx| {
                if focus.contains_focused(window, cx) {
                    this.refresh_dirty(cx);
                }
            }
        }));
        let target = target.into();
        let mut this = Self {
            page: target.page(),
            search,
            hits: Rc::default(),
            found: None,
            reveal: false,
            search_opened: HashSet::new(),
            folds: HashSet::new(),
            colors_tab: ColorsTab::Schemes,
            focus,
            nav_focus: cx.focus_handle().tab_stop(true),
            store,
            initial: settings.clone(),
            initial_local: local_settings.clone(),
            draft: settings,
            local: local_settings,
            baseline: None,
            dirty: false,
            dirty_pages: HashSet::new(),
            bounds: Rc::default(),
            language,
            ui_scale,
            remote_editor,
            startup,
            toolbar,
            font_size,
            scrollback,
            font_family,
            installed_fonts: None,
            right_click,
            log_dir,
            record_dir,
            keepalive,
            agent_path,
            x11_display,
            local_proxy,
            local_proxy_port,
            system_proxy,
            allowed_proxy_commands,
            highlight,
            local_page,
            shortcuts,
            known_hosts,
            security_page,
            about_extras,
            cli_page,
            backup_page,
            sync_page,
            schemes,
            shell_snippets_open: false,
            error: None,
            notice: NoticeLine::new(cx),
            page_scroll: ScrollHandle::new(),
            _tasks: Vec::new(),
            _subscriptions: subscriptions,
        };
        this.load_fonts(window, cx);
        this.set_page(target, cx);
        this.baseline = this.collect(cx).ok();
        this
    }

    /// 现在显示的分类。
    pub(crate) fn page(&self) -> Page {
        self.page
    }

    /// 去 `target`（已经开着设置时从别处打开某一页、某一处）。
    pub(crate) fn show(&mut self, target: Target, cx: &mut Context<Self>) {
        self.set_page(target, cx);
    }

    /// 底部的提示行（设置 Tab 登记在窗口上，见 [`crate::notify::attach_tab`]）。
    pub(crate) fn notice(&self) -> Entity<NoticeLine> {
        self.notice.clone()
    }

    /// 有未保存的修改（上一次算出的，界面上的值变了时重新算）。
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 现在算一次有没有未保存的修改（关闭、移到别的窗口之前：不用等界面上的值变了才算的那次）。
    pub(crate) fn has_changes(&self, cx: &App) -> bool {
        !self.compute_dirty_pages(cx).is_empty()
    }

    /// 宽容收集界面上的值（不合法的字段记入对应分类并保留旧值，不阻断其他分类的脏状态判断）。
    fn collect_tolerant(&self, cx: &App) -> ((Settings, LocalSettings), HashSet<Page>) {
        let mut draft = self.draft.clone();
        let mut local = self.local.clone();
        let mut invalid = HashSet::new();
        let number = |state: &Entity<InputState>| state.read(cx).value().trim().parse::<u32>().ok();

        match number(&self.font_size)
            .filter(|n| (FONT_SIZE.0 as u32..=FONT_SIZE.1 as u32).contains(n))
        {
            Some(v) => draft.terminal.font_size = v as u16,
            None => {
                invalid.insert(Page::Terminal);
            }
        }
        match number(&self.scrollback).filter(|n| (SCROLLBACK.0..=SCROLLBACK.1).contains(n)) {
            Some(v) => draft.terminal.scrollback = v,
            None => {
                invalid.insert(Page::Terminal);
            }
        }
        match number(&self.keepalive).filter(|n| (KEEPALIVE.0..=KEEPALIVE.1).contains(n)) {
            Some(v) => draft.connection.keepalive_seconds = v,
            None => {
                invalid.insert(Page::Connection);
            }
        }
        if self
            .highlight
            .read(cx)
            .apply(&mut draft.highlight, cx)
            .is_err()
        {
            invalid.insert(Page::Colors);
        }
        self.local_page.read(cx).apply(&mut local.shells);
        self.security_page.read(cx).apply(&mut local);
        self.about_extras.read(cx).apply(&mut draft, &mut local, cx);
        let cli_page = self.cli_page.read(cx);
        if cli_page.validate(cx).is_err() {
            invalid.insert(Page::Cli);
        }
        cli_page.apply(&mut draft, &mut local, cx);
        let backup_page = self.backup_page.read(cx);
        if backup_page.validate(cx).is_err() {
            invalid.insert(Page::Backup);
        }
        backup_page.apply(&mut local, cx);
        self.shortcuts.read(cx).apply(&mut draft.keybindings);
        self.startup.read(cx).apply(&mut local);
        self.toolbar.read(cx).apply(&mut local);
        self.schemes.read(cx).apply(&mut draft.terminal);

        if let Some(language) = chosen(&self.language, cx) {
            draft.appearance.language = language;
        }
        if let Some(scale) = chosen(&self.ui_scale, cx) {
            local.window.ui_scale = scale;
        }
        if let Some(editor) = chosen(&self.remote_editor, cx) {
            local.window.remote_editor = editor;
        }
        draft.terminal.font_family = chosen(&self.font_family, cx).unwrap_or_default();
        if let Some(right_click) = chosen(&self.right_click, cx) {
            draft.terminal.right_click = right_click;
        }
        draft.connection.agent_path = self.agent_path.read(cx).value().trim().to_string();
        let x11_display = self.x11_display.read(cx).value().trim().to_string();
        if !x11_display.is_empty() && termlet_core::ssh::x11::Display::parse(&x11_display).is_none()
        {
            invalid.insert(Page::Connection);
        }
        local.connection.x11_display = x11_display;
        let local_proxy = self.local_proxy.read(cx).value().trim().to_string();
        if !local_proxy.is_empty()
            && termlet_core::forward::ProxyAddress::parse(&local_proxy).is_none()
        {
            invalid.insert(Page::Connection);
        }
        local.connection.local_proxy = local_proxy;
        let port = self.local_proxy_port.read(cx).value().trim().to_string();
        if port.is_empty() {
            local.connection.local_proxy_port = 0;
        } else if let Ok(port) = port.parse::<u16>() {
            local.connection.local_proxy_port = port;
        } else {
            invalid.insert(Page::Connection);
        }
        local.logs.session_log_dir = self.log_dir.read(cx).value().trim().to_string();
        local.logs.recording_dir = self.record_dir.read(cx).value().trim().to_string();
        ((draft, local), invalid)
    }

    /// 算出哪些分类有未保存的修改（用于导航蓝点、底部保存条与关闭前确认）。
    fn compute_dirty_pages(&self, cx: &App) -> HashSet<Page> {
        let collected = self.collect_tolerant(cx);
        self.compute_dirty_pages_from(&collected, cx)
    }

    fn compute_dirty_pages_from(
        &self,
        collected: &((Settings, LocalSettings), HashSet<Page>),
        cx: &App,
    ) -> HashSet<Page> {
        let ((cur, cur_local), invalid) = collected;
        let mut pages = invalid.clone();
        if self.schemes.read(cx).has_changes() {
            pages.insert(Page::Colors);
        }
        let Some((base, base_local)) = &self.baseline else {
            return pages;
        };
        if cur.appearance != base.appearance
            || cur.general.confirm_close != base.general.confirm_close
            || cur.general.show_host_address != base.general.show_host_address
            || cur_local.window != base_local.window
        {
            pages.insert(Page::General);
        }
        let mut cur_term = cur.terminal.clone();
        let mut base_term = base.terminal.clone();
        cur_term.scheme_light = String::new();
        cur_term.scheme_dark = String::new();
        cur_term.min_contrast = 0.;
        base_term.scheme_light = String::new();
        base_term.scheme_dark = String::new();
        base_term.min_contrast = 0.;
        if cur_term != base_term
            || cur_local.logs.session_log_dir != base_local.logs.session_log_dir
            || cur_local.logs.recording_dir != base_local.logs.recording_dir
        {
            pages.insert(Page::Terminal);
        }
        if cur_local.shells != base_local.shells {
            pages.insert(Page::Local);
        }
        if cur.terminal.scheme_light != base.terminal.scheme_light
            || cur.terminal.scheme_dark != base.terminal.scheme_dark
            || (cur.terminal.min_contrast > 1.) != (base.terminal.min_contrast > 1.)
            || cur.highlight != base.highlight
        {
            pages.insert(Page::Colors);
        }
        if cur.connection != base.connection || cur_local.connection != base_local.connection {
            pages.insert(Page::Connection);
        }
        if cur_local.app_lock != base_local.app_lock {
            pages.insert(Page::Security);
        }
        if cur.guard != base.guard || cur_local.cli != base_local.cli {
            pages.insert(Page::Cli);
        }
        if cur_local.backup != base_local.backup {
            pages.insert(Page::Backup);
        }
        if cur.keybindings != base.keybindings {
            pages.insert(Page::Shortcuts);
        }
        if cur_local.usage != base_local.usage
            || cur_local.logs.level != base_local.logs.level
            || cur_local.logs.crash_report != base_local.logs.crash_report
        {
            pages.insert(Page::Privacy);
        }
        if cur.general.auto_check_update != base.general.auto_check_update {
            pages.insert(Page::About);
        }
        pages
    }

    /// 这一页是否支持“恢复本页默认”，且当前值与默认值不同（未改动且已是默认时不显示，零干扰）。
    fn page_can_reset_from(
        &self,
        page: Page,
        collected: &((Settings, LocalSettings), HashSet<Page>),
        cx: &App,
    ) -> bool {
        let ((cur, cur_local), invalid) = collected;
        let def = Settings::default();
        let def_local = LocalSettings::default();
        match page {
            Page::General => {
                invalid.contains(&Page::General)
                    || cur.appearance != def.appearance
                    || cur.general.confirm_close != def.general.confirm_close
                    || cur.general.show_host_address != def.general.show_host_address
                    || cur_local.window.ui_scale != def_local.window.ui_scale
                    || cur_local.window.close_to_tray != def_local.window.close_to_tray
                    || cur_local.window.taskbar_progress != def_local.window.taskbar_progress
                    || cur_local.window.tab_position != def_local.window.tab_position
                    || cur_local.window.group_tabs_by_host != def_local.window.group_tabs_by_host
                    || cur_local.window.startup != def_local.window.startup
                    || cur_local.window.remote_editor != def_local.window.remote_editor
                    || crate::toolbar::resolve(&cur_local.window.toolbar)
                        != crate::toolbar::defaults()
            }
            Page::Terminal => {
                let mut ct = cur.terminal.clone();
                let mut dt = def.terminal.clone();
                ct.scheme_light = String::new();
                ct.scheme_dark = String::new();
                ct.min_contrast = 0.;
                dt.scheme_light = String::new();
                dt.scheme_dark = String::new();
                dt.min_contrast = 0.;
                invalid.contains(&Page::Terminal)
                    || ct != dt
                    || cur_local.logs.session_log_dir != def_local.logs.session_log_dir
                    || cur_local.logs.recording_dir != def_local.logs.recording_dir
            }
            Page::Colors => {
                invalid.contains(&Page::Colors)
                    || cur.terminal.scheme_light != def.terminal.scheme_light
                    || cur.terminal.scheme_dark != def.terminal.scheme_dark
                    || (cur.terminal.min_contrast > 1.) != (def.terminal.min_contrast > 1.)
                    || cur.highlight.enabled != def.highlight.enabled
                    || cur.highlight.rules != def.highlight.rules
            }
            Page::Connection => {
                invalid.contains(&Page::Connection)
                    || cur.connection != def.connection
                    || cur_local.connection != def_local.connection
            }
            Page::Security => {
                crate::lock_ui::is_enabled(cx)
                    && !self.security_page.read(cx).is_busy(cx)
                    && cur_local.app_lock != def_local.app_lock
            }
            Page::Cli => {
                !self.cli_page.read(cx).is_busy(cx)
                    && (invalid.contains(&Page::Cli)
                        || cur.guard != def.guard
                        || cur_local.cli != def_local.cli)
            }
            Page::Backup => {
                !self.closing_blocked(cx)
                    && (invalid.contains(&Page::Backup) || cur_local.backup != def_local.backup)
            }
            Page::Shortcuts => self.shortcuts.read(cx).is_customized(cx),
            Page::Privacy => {
                let usage_differs =
                    crate::usage_ui::env_off(cx).is_none() && cur_local.usage != def_local.usage;
                !self.about_extras.read(cx).is_busy()
                    && (usage_differs
                        || cur_local.logs.level != def_local.logs.level
                        || cur_local.logs.crash_report != def_local.logs.crash_report)
            }
            Page::About => {
                !self.about_extras.read(cx).is_busy()
                    && cur.general.auto_check_update != def.general.auto_check_update
            }
            Page::Local | Page::Sync => false,
        }
    }

    /// 仅恢复当前分类的草稿为默认值（仍需点“保存”写入；不满意可点“放弃修改”）。
    fn reset_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let def = Settings::default();
        let def_local = LocalSettings::default();
        match page {
            Page::General => {
                self.draft.appearance = def.appearance.clone();
                self.draft.general.confirm_close = def.general.confirm_close;
                self.draft.general.show_host_address = def.general.show_host_address;
                self.local.window = def_local.window.clone();
                set_choice(&self.language, &def.appearance.language, window, cx);
                set_choice(
                    &self.remote_editor,
                    &def_local.window.remote_editor,
                    window,
                    cx,
                );
                let (scale_choices, scale) = crate::ui_scale::choices(
                    cx.platform_info().os,
                    crate::ui_scale::system_percent(cx),
                    def_local.window.ui_scale,
                );
                self.ui_scale.update(cx, |state, cx| {
                    state.set_items(SearchableVec::new(scale_choices), window, cx);
                    state.set_selected_value(&scale, window, cx);
                });
                self.startup
                    .update(cx, |p, cx| *p = StartupSection::new(&def_local, window, cx));
                self.toolbar
                    .update(cx, |p, _| *p = ToolbarPage::new(&def_local.window.toolbar));
            }
            Page::Terminal => {
                let mut t = def.terminal.clone();
                t.scheme_light = self.draft.terminal.scheme_light.clone();
                t.scheme_dark = self.draft.terminal.scheme_dark.clone();
                t.min_contrast = self.draft.terminal.min_contrast;
                self.draft.terminal = t;
                self.local.logs.session_log_dir = def_local.logs.session_log_dir.clone();
                self.local.logs.recording_dir = def_local.logs.recording_dir.clone();
                set_input(
                    &self.font_size,
                    def.terminal.font_size.to_string(),
                    window,
                    cx,
                );
                set_input(
                    &self.scrollback,
                    def.terminal.scrollback.to_string(),
                    window,
                    cx,
                );
                set_choice(&self.right_click, &def.terminal.right_click, window, cx);
                let fonts = self.installed_fonts.clone();
                let family = def.terminal.font_family.clone();
                self.font_family.update(cx, |state, cx| {
                    state.set_items(
                        SearchableVec::new(font_choices(
                            fonts.as_deref().map(|f| f.as_slice()),
                            &family,
                        )),
                        window,
                        cx,
                    );
                    state.set_selected_value(&family, window, cx);
                });
                set_input(&self.log_dir, def_local.logs.session_log_dir, window, cx);
                set_input(&self.record_dir, def_local.logs.recording_dir, window, cx);
            }
            Page::Colors => {
                self.schemes
                    .update(cx, |p, cx| p.reset_defaults(window, cx));
                self.highlight.update(cx, |p, cx| {
                    *p = HighlightPage::new(&def.highlight, window, cx)
                });
                self.preview_highlight(cx);
            }
            Page::Connection => {
                self.draft.connection = def.connection.clone();
                self.local.connection = def_local.connection.clone();
                set_input(
                    &self.keepalive,
                    def.connection.keepalive_seconds.to_string(),
                    window,
                    cx,
                );
                set_input(&self.agent_path, def.connection.agent_path, window, cx);
                set_input(
                    &self.x11_display,
                    def_local.connection.x11_display,
                    window,
                    cx,
                );
                set_input(
                    &self.local_proxy,
                    def_local.connection.local_proxy,
                    window,
                    cx,
                );
                set_input(&self.local_proxy_port, String::new(), window, cx);
            }
            Page::Security => {
                if !self.security_page.read(cx).is_busy(cx) {
                    self.local.app_lock = def_local.app_lock.clone();
                    self.security_page.update(cx, |p, cx| {
                        *p = crate::lock_ui::SecurityPage::new(&def_local, window, cx)
                    });
                }
            }
            Page::Cli => {
                if !self.cli_page.read(cx).is_busy(cx) {
                    self.draft.guard = def.guard.clone();
                    self.local.cli = def_local.cli.clone();
                    self.cli_page.update(cx, |p, cx| {
                        *p = crate::cli_ui::CliPage::new(&def, &def_local, window, cx)
                    });
                }
            }
            Page::Backup => {
                if !self.closing_blocked(cx) {
                    self.local.backup = def_local.backup.clone();
                    self.backup_page.update(cx, |p, cx| {
                        *p = crate::backup_ui::BackupPage::new(&def_local, window, cx)
                    });
                }
            }
            Page::Shortcuts => {
                self.shortcuts.update(cx, |p, cx| p.reset_to_defaults(cx));
            }
            Page::Privacy => {
                if !self.about_extras.read(cx).is_busy() {
                    self.about_extras
                        .update(cx, |p, cx| p.reset_privacy(window, cx));
                }
            }
            Page::About => {
                if !self.about_extras.read(cx).is_busy() {
                    self.about_extras.update(cx, |p, cx| p.reset_updates(cx));
                }
            }
            Page::Local | Page::Sync => return,
        }
        self.error = None;
        self.refresh_dirty(cx);
        cx.notify();
    }

    /// 界面上的值可能变了：重新算有没有未保存的修改，变了时重画（Tab 名前的“●”、导航蓝点、保存条）。
    fn refresh_dirty(&mut self, cx: &mut Context<Self>) {
        let pages = self.compute_dirty_pages(cx);
        let dirty = !pages.is_empty();
        if dirty != self.dirty || pages != self.dirty_pages {
            self.dirty = dirty;
            self.dirty_pages = pages;
            cx.notify();
        }
    }

    /// 结束快捷键的录入（离开设置 Tab 时）。
    pub(crate) fn stop_recording(&self, cx: &mut App) {
        self.shortcuts.update(cx, |p, cx| p.stop_recording(cx));
    }

    /// 别处改了设置：没有未保存的修改、也没有在备份或恢复时，跟着存储重新载入；有修改时保留，保存时合并。
    fn on_external_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing_blocked(cx) || self.has_changes(cx) {
            return;
        }
        self.reload_from_store(false, window, cx);
    }

    /// 放弃修改：回到存储中现在的值。
    pub(crate) fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        tracing::info!("放弃设置的修改");
        self.notice.update(cx, |line, cx| line.clear(cx));
        self.reload_from_store(true, window, cx);
    }

    /// 从存储重新载入：草稿换成存储中现在的值，界面上与它不同的控件、分页跟着换（`force` 时全部换，放弃修改用；否则
    /// 只换不同的，免得正在看、正在点的分页无故重建，焦点也不丢）。分页里进行中的操作（备份、令牌、密码）不受影响：
    /// 正忙的分页不重建，保存时照样按字段合并。
    pub(crate) fn reload_from_store(
        &mut self,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = if force { None } else { self.collect(cx).ok() };
        let settings = self.store.settings();
        let local = self.store.local_settings();
        // 这一部分界面上显示的与存储中的不同（或者全部重新载入）
        let differs = |same: &dyn Fn(&Settings, &LocalSettings) -> bool| {
            shown
                .as_ref()
                .is_none_or(|(shown, shown_local)| !same(shown, shown_local))
        };
        let terminal = &settings.terminal;
        set_input(&self.font_size, terminal.font_size.to_string(), window, cx);
        set_input(
            &self.scrollback,
            terminal.scrollback.to_string(),
            window,
            cx,
        );
        set_input(
            &self.log_dir,
            local.logs.session_log_dir.clone(),
            window,
            cx,
        );
        set_input(
            &self.record_dir,
            local.logs.recording_dir.clone(),
            window,
            cx,
        );
        set_input(
            &self.keepalive,
            settings.connection.keepalive_seconds.to_string(),
            window,
            cx,
        );
        set_input(
            &self.agent_path,
            settings.connection.agent_path.clone(),
            window,
            cx,
        );
        set_input(
            &self.x11_display,
            local.connection.x11_display.clone(),
            window,
            cx,
        );
        set_input(
            &self.local_proxy,
            local.connection.local_proxy.clone(),
            window,
            cx,
        );
        set_input(
            &self.local_proxy_port,
            match local.connection.local_proxy_port {
                0 => String::new(),
                port => port.to_string(),
            },
            window,
            cx,
        );
        set_choice(&self.language, &settings.appearance.language, window, cx);
        set_choice(&self.remote_editor, &local.window.remote_editor, window, cx);
        set_choice(&self.right_click, &terminal.right_click, window, cx);
        let (scale_choices, scale) = crate::ui_scale::choices(
            cx.platform_info().os,
            crate::ui_scale::system_percent(cx),
            local.window.ui_scale,
        );
        self.ui_scale.update(cx, |state, cx| {
            state.set_items(SearchableVec::new(scale_choices), window, cx);
            state.set_selected_value(&scale, window, cx);
        });
        let fonts = self.installed_fonts.clone();
        let family = terminal.font_family.clone();
        self.font_family.update(cx, |state, cx| {
            state.set_items(
                SearchableVec::new(font_choices(
                    fonts.as_deref().map(|f| f.as_slice()),
                    &family,
                )),
                window,
                cx,
            );
            state.set_selected_value(&family, window, cx);
        });

        if differs(&|_, l| l.window.startup == local.window.startup) {
            self.startup
                .update(cx, |p, cx| *p = StartupSection::new(&local, window, cx));
        }
        if differs(&|_, l| l.window.toolbar == local.window.toolbar) {
            self.toolbar
                .update(cx, |p, _| *p = ToolbarPage::new(&local.window.toolbar));
        }
        if differs(&|s, _| s.highlight == settings.highlight) {
            self.highlight.update(cx, |p, cx| {
                *p = HighlightPage::new(&settings.highlight, window, cx)
            });
        }
        if differs(&|_, l| l.shells == local.shells) {
            self.local_page
                .update(cx, |p, cx| *p = LocalPage::new(&local.shells, window, cx));
        }
        if differs(&|s, _| s.keybindings == settings.keybindings) {
            let right_click = terminal.right_click;
            self.shortcuts
                .update(cx, |p, cx| p.reload(&settings.keybindings, right_click, cx));
        }
        let schemes_differ = differs(&|s, _| {
            s.terminal.scheme_light == terminal.scheme_light
                && s.terminal.scheme_dark == terminal.scheme_dark
                && s.terminal.min_contrast == terminal.min_contrast
        });
        if schemes_differ || force || self.schemes.read(cx).has_changes() {
            self.schemes
                .update(cx, |p, cx| *p = SchemesPage::new(&settings, window, cx));
        }
        if differs(&|_, l| l.app_lock == local.app_lock) && !self.security_page.read(cx).is_busy(cx)
        {
            self.security_page.update(cx, |p, cx| {
                *p = crate::lock_ui::SecurityPage::new(&local, window, cx)
            });
        }
        let about_differs = differs(&|s, l| {
            s.general.auto_check_update == settings.general.auto_check_update
                && l.logs.level == local.logs.level
                && l.usage.enabled == local.usage.enabled
                && l.logs.crash_report == local.logs.crash_report
        });
        if about_differs && !self.about_extras.read(cx).is_busy() {
            self.about_extras.update(cx, |p, cx| {
                *p = crate::lock_ui::AboutExtras::new(&settings, &local, window, cx)
            });
        }
        if differs(&|s, l| l.cli == local.cli && s.guard == settings.guard)
            && !self.cli_page.read(cx).is_busy(cx)
        {
            self.cli_page.update(cx, |p, cx| {
                *p = crate::cli_ui::CliPage::new(&settings, &local, window, cx)
            });
        }
        let backup_differs = differs(&|_, l| {
            l.backup.auto == local.backup.auto && l.backup.keep == local.backup.keep
        });
        if backup_differs && !self.closing_blocked(cx) {
            self.backup_page.update(cx, |p, cx| {
                *p = crate::backup_ui::BackupPage::new(&local, window, cx)
            });
        }

        self.allowed_proxy_commands = termlet_core::ssh::proxy_command::allowed_count(&self.store);
        self.initial = settings.clone();
        self.initial_local = local.clone();
        self.draft = settings;
        self.local = local;
        self.error = None;
        self.baseline = self.collect(cx).ok();
        self.dirty = false;
        self.dirty_pages.clear();
        // 依赖别的分类的预览（高亮用的配色、快捷键页中右键的说明）按现在的值
        self.set_page(self.page, cx);
        cx.notify();
    }

    /// 锁定时清空各页中输入到一半的密码（应用锁、主密码、备份、同步）。
    pub(crate) fn clear_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.security_page
            .update(cx, |p, cx| p.clear_secrets(window, cx));
        self.backup_page
            .update(cx, |p, cx| p.clear_secrets(window, cx));
        self.sync_page
            .update(cx, |p, cx| p.clear_secrets(window, cx));
    }

    /// 读取本机的等宽字体，读完后更新字体的下拉框。
    fn load_fonts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fonts = fonts::monospace_fonts(cx);
        let task = cx.spawn_in(window, async move |this, cx| {
            let fonts = fonts.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let current = chosen(&this.font_family, cx).unwrap_or_default();
                let choices = font_choices(Some(&fonts), &current);
                this.font_family.update(cx, |state, cx| {
                    state.set_items(
                        gpui_kit::component::searchable_list::SearchableVec::new(choices),
                        window,
                        cx,
                    );
                    state.set_selected_value(&current, window, cx);
                });
                this.installed_fonts = Some(fonts);
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    fn set_page(&mut self, target: impl Into<Target>, cx: &mut Context<Self>) {
        let target = target.into();
        let page = target.page();
        match target {
            Target::Toolbar => {
                self.folds.insert(Fold::Toolbar);
            }
            Target::Schemes => self.colors_tab = ColorsTab::Schemes,
            Target::Highlight => self.colors_tab = ColorsTab::Highlight,
            Target::ConnectionAdvanced => {
                self.folds.insert(Fold::ConnectionAdvanced);
            }
            Target::Page(_) => {}
        }
        if page != Page::Shortcuts {
            // 离开快捷键页：结束录入（否则在别的页上按的键会被录成快捷键）
            self.shortcuts.update(cx, |p, cx| p.stop_recording(cx));
        }
        if page != self.page {
            self.notice.update(cx, |line, cx| line.clear(cx));
            self.page_scroll.set_offset(point(px(0.), px(0.)));
        }
        // 工具栏在“通用”页上的第二块（滚动区中的第 0 个是标题）：滚到它的顶上
        if target == Target::Toolbar {
            self.page_scroll.scroll_to_top_of_item(2);
        }
        self.page = page;
        // “关于”与“隐私与诊断”共用一块，各显示自己的几节
        let part = if page == Page::Privacy {
            crate::lock_ui::AboutPart::Privacy
        } else {
            crate::lock_ui::AboutPart::Updates
        };
        self.about_extras.update(cx, |p, cx| p.set_part(part, cx));
        if page == Page::Colors && self.colors_tab == ColorsTab::Highlight {
            self.preview_highlight(cx);
        }
        if page == Page::Shortcuts {
            // 固定快捷键中“右键”的说明跟随“终端”分类中（尚未保存）的选择
            let right_click = chosen(&self.right_click, cx).unwrap_or_default();
            self.shortcuts.update(cx, |p, cx| {
                p.right_click = right_click;
                cx.notify();
            });
        }
        // 搜索时换了分类：画好后滚到这一页第一个命中的项
        if self.found.is_some() {
            self.reveal = true;
        }
        cx.notify();
    }

    /// 关键词高亮的预览用“终端配色”页签中（尚未保存的）当前深浅的配色。
    fn preview_highlight(&mut self, cx: &mut Context<Self>) {
        let scheme = self
            .schemes
            .read(cx)
            .slot_entry(cx.theme().is_dark())
            .scheme;
        self.highlight.update(cx, |p, cx| p.set_scheme(scheme, cx));
    }

    /// 切换“配色与高亮”的页签。
    fn set_colors_tab(&mut self, tab: ColorsTab, cx: &mut Context<Self>) {
        self.colors_tab = tab;
        if tab == ColorsTab::Highlight {
            self.preview_highlight(cx);
        }
        cx.notify();
    }

    /// 展开或收起一节（自己点的：之后搜索不再替它收起）。
    fn toggle_fold(&mut self, fold: Fold, cx: &mut Context<Self>) {
        if !self.folds.remove(&fold) {
            self.folds.insert(fold);
        }
        self.search_opened.remove(&search::Place::Fold(fold));
        cx.notify();
    }

    /// 独立的折叠卡片：收起时为一行圆角卡（标题 + 可选「仅本机」微标 + 行尾摘要），展开时在同一张卡片内渲染主体。
    fn fold_card(
        &self,
        fold: Fold,
        local: bool,
        body: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.folds.contains(&fold);
        let summary = self.fold_summary(fold, cx).into_any_element();
        let card = section::fold_card(
            fold.id(),
            fold.title(),
            open,
            local,
            Some(summary),
            body,
            cx.listener(move |this, _, _, cx| this.toggle_fold(fold, cx)),
            cx,
        );
        self.hits.mark_row(card, fold.id(), cx)
    }

    /// 收起的一节行尾的摘要：里面最重要的一两个状态（按草稿中的值），收起时也看得到。
    fn fold_summary(&self, fold: Fold, cx: &App) -> impl IntoElement + use<> {
        let terminal = &self.draft.terminal;
        let neutral = |text: SharedString| section::status(Tone::Neutral, text, cx);
        let mut items = Vec::new();
        match fold {
            Fold::Toolbar => items.push(neutral(t!(
                "settings.summary.toolbar",
                count = self.toolbar.read(cx).shown_count()
            ))),
            Fold::StatusBar => {
                items.push(neutral(if !terminal.monitor && !terminal.latency {
                    t!("settings.summary.status_bar_off")
                } else {
                    match terminal.monitor_bar {
                        MonitorBar::Full => t!("settings.summary.status_bar_full"),
                        MonitorBar::Compact => t!("settings.summary.status_bar_compact"),
                    }
                }));
                if terminal.notify_command_done {
                    items.push(neutral(t!("settings.summary.notify_on")));
                }
            }
            Fold::FileTransfer => items.push(neutral(if terminal.file_transfer {
                t!("settings.summary.transfer_on")
            } else {
                t!("settings.summary.transfer_off")
            })),
            Fold::Logs => {
                items.push(neutral(if terminal.session_log {
                    t!("settings.summary.log_on")
                } else {
                    t!("settings.summary.log_off")
                }));
                // 录制输入会记下密码：收起时也提醒
                if terminal.record_input {
                    items.push(section::status(
                        Tone::Attention,
                        t!("settings.summary.record_input"),
                        cx,
                    ));
                }
            }
            Fold::History => {
                items.push(neutral(if terminal.command_history {
                    t!("settings.summary.history_on")
                } else {
                    t!("settings.summary.history_off")
                }));
                if terminal.command_history && terminal.command_suggest {
                    items.push(neutral(t!("settings.summary.suggest_on")));
                }
            }
            Fold::ConnectionAdvanced => {
                let set = [
                    &self.agent_path,
                    &self.x11_display,
                    &self.local_proxy,
                    &self.local_proxy_port,
                ]
                .into_iter()
                .filter(|input| !input.read(cx).value().trim().is_empty())
                .count();
                items.push(neutral(if set == 0 {
                    t!("settings.summary.connection_defaults")
                } else {
                    t!("settings.summary.connection_customized", count = set)
                }));
            }
        }
        h_flex().flex_none().gap_3().children(items)
    }

    // ------------------------------------------------------------ 搜索

    /// 把焦点移到搜索框（Ctrl+F、⌘F）。
    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut App) {
        self.search.update(cx, |state, cx| state.focus(window, cx));
    }

    /// 搜索框中现在的文字（重新建设置时带过去）。
    pub(crate) fn query(&self, cx: &App) -> SharedString {
        self.search.read(cx).value()
    }

    /// 换上搜索的文字并搜索（重新建设置时）。
    pub(crate) fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |state, cx| {
            state.set_value(query.to_string(), window, cx)
        });
        self.on_search(window, cx);
    }

    /// 搜索的文字变了：找出有命中的分类与项。现在的分类没有命中时换到第一个有命中的；命中的项在收起的一节里、另一个
    /// 页签上的展开、切过去（搜索结束后照样开着，不打乱正在看的地方），画好后滚到第一个命中的项。快捷键页有命中的行
    /// 时把文字带到那一页的搜索框，只显示命中的行。
    fn on_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        let terms = search::terms(&query);
        if terms.is_empty() {
            // 搜索展开的几节照样开着，不打乱正在看的地方
            self.search_opened.clear();
            self.hits = Rc::default();
            self.found = None;
            self.shortcuts
                .update(cx, |p, cx| p.set_query("", window, cx));
            cx.notify();
            return;
        }
        let shortcuts = self.shortcuts.read(cx).count_matches(&terms, cx);
        self.shortcuts.update(cx, |p, cx| {
            p.set_query(if shortcuts > 0 { &query } else { "" }, window, cx)
        });
        let found = search::find(&terms, shortcuts, cx);
        let mut tabs = Vec::new();
        let mut cli_tabs = Vec::new();
        let mut wanted = HashSet::new();
        for place in found.items.iter().filter_map(|item| item.place) {
            match place {
                search::Place::Colors(tab) => tabs.push(tab),
                // “接入 AI 工具”中的一种方式：展开那一节，与页签一样切过去
                search::Place::Cli(CliPart::Tab(tab)) => {
                    cli_tabs.push(tab);
                    wanted.insert(search::Place::Cli(CliPart::Access));
                }
                place => {
                    wanted.insert(place);
                }
            }
        }
        let stale: Vec<search::Place> = self
            .search_opened
            .iter()
            .filter(|place| !wanted.contains(place))
            .copied()
            .collect();
        for place in stale {
            self.search_opened.remove(&place);
            self.set_place_open(place, false, cx);
        }
        for place in wanted {
            if !self.place_open(place, cx) {
                self.set_place_open(place, true, cx);
                self.search_opened.insert(place);
            }
        }
        if let Some(tab) = tabs.first()
            && !tabs.contains(&self.colors_tab)
        {
            self.set_colors_tab(*tab, cx);
        }
        if let Some(tab) = cli_tabs.first()
            && !cli_tabs.contains(&self.cli_page.read(cx).access_tab())
        {
            let tab = *tab;
            self.cli_page
                .update(cx, |p, cx| p.set_part_open(CliPart::Tab(tab), true, cx));
        }
        self.hits = Rc::new(search::Hits::new(&found.items));
        let first = found.pages.first().map(|(page, _)| *page);
        let here = found.pages.iter().any(|(page, _)| *page == self.page);
        self.found = Some(found.pages);
        match first {
            Some(page) if !here => self.set_page(page, cx),
            _ => {
                self.reveal = true;
                cx.notify();
            }
        }
    }

    /// 收起的一节（含“AI 与自动化”中默认收起的部分）现在开着没有；页签算开着。
    fn place_open(&self, place: search::Place, cx: &App) -> bool {
        match place {
            search::Place::Fold(fold) => self.folds.contains(&fold),
            search::Place::Cli(part) => self.cli_page.read(cx).part_open(part),
            search::Place::Colors(_) => true,
        }
    }

    /// 展开或收起一节（搜索用）。
    fn set_place_open(&mut self, place: search::Place, open: bool, cx: &mut Context<Self>) {
        match place {
            search::Place::Fold(fold) if open => {
                self.folds.insert(fold);
            }
            search::Place::Fold(fold) => {
                self.folds.remove(&fold);
            }
            search::Place::Cli(part) => self
                .cli_page
                .update(cx, |p, cx| p.set_part_open(part, open, cx)),
            search::Place::Colors(_) => {}
        }
    }

    /// 滚到第一个命中的项（上一帧画出的位置），上方留出标签的位置；命中的项都已经看得到时不动。
    fn reveal_first_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((top, bottom)) = self.hits.drawn_span() else {
            return;
        };
        let view = self.page_scroll.bounds();
        if top >= view.top() && bottom <= view.bottom() {
            return;
        }
        let margin = rems(2.5).to_pixels(window.rem_size());
        let offset = self.page_scroll.offset();
        let max = self.page_scroll.max_offset().y;
        let y = (offset.y - (top - margin - view.top())).clamp(-max, px(0.));
        if y != offset.y {
            self.page_scroll.set_offset(point(offset.x, y));
            // 记下的位置是滚动前的：下一帧画出来之前不再按它滚
            self.hits.begin_frame();
            cx.notify();
        }
    }

    /// 搜索框（导航顶上；设置这一栏窄时在内容上方）与没有命中时的说明。
    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let none = self.found.as_ref().is_some_and(|pages| pages.is_empty());
        v_flex()
            .flex_none()
            .gap_2()
            .child(
                Input::new(&self.search)
                    .id("settings-search")
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).xsmall().text_color(muted)),
            )
            .when(none, |this| {
                this.child(
                    div()
                        .id("settings-search-none")
                        .test_support()
                        .px_1()
                        .text_xs()
                        .text_color(muted)
                        .child(prose(t!("settings.search.none"))),
                )
            })
    }

    /// 校验没过：去出错的地方并说明原因（不合法的值在收起的一节中时展开它）。
    fn show_error(&mut self, target: Target, error: SharedString, cx: &mut Context<Self>) {
        match target {
            Target::Schemes => self.colors_tab = ColorsTab::Schemes,
            Target::Highlight => self.colors_tab = ColorsTab::Highlight,
            Target::ConnectionAdvanced => {
                self.folds.insert(Fold::ConnectionAdvanced);
            }
            Target::Page(Page::Cli) => self.cli_page.update(cx, |p, cx| p.reveal_invalid(cx)),
            Target::Page(_) | Target::Toolbar => {}
        }
        if target.page() != self.page {
            self.page_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.page = target.page();
        self.error = Some(error);
        cx.notify();
    }

    /// 备份页的操作（备份、恢复）进行中：不能保存、不能关闭、不能移到别的窗口。恢复会替换全部数据（含设置），
    /// 这时保存会用过时的草稿覆盖恢复出的设置；关掉设置则看不到结果。
    pub(crate) fn closing_blocked(&self, cx: &App) -> bool {
        self.backup_page.read(cx).is_busy()
    }

    #[cfg(test)]
    pub(crate) fn set_busy_for_test(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.backup_page
            .update(cx, |p, _| p.set_busy_for_test(busy));
    }

    /// 校验并保存；有错误时停在出错的分类并显示原因，返回 false。保存后设置照常开着。
    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing_blocked(cx) {
            return false;
        }
        self.error = None;
        self.notice.update(cx, |line, cx| line.clear(cx));
        // 先校验各分类，有错误时什么也不写
        if let Err((target, error)) = self.collect(cx) {
            self.show_error(target, error, cx);
            return false;
        }
        // 自定义配色的增、删、改先写进存储：新建的配色这时才有 ID，配色槽要用它（下面的 collect 读到的是换过的）
        let store = self.store.clone();
        if let Err(e) = self
            .schemes
            .update(cx, |page, cx| page.commit(&store, window, cx))
        {
            tracing::error!("保存终端配色失败：{e}");
            let error = t!("schemes.save_failed", error = store_errors::describe(&e));
            self.show_error(Target::Schemes, error, cx);
            return false;
        }
        match self.collect(cx) {
            Ok((draft, local)) => {
                let initial = &self.initial;
                let initial_local = &self.initial_local;
                // 只记改了哪些组（值里可能有不想写进日志的内容，例如代理地址、规则）
                let mut groups: Vec<&str> = Vec::new();
                macro_rules! note {
                    ($new:ident, $old:ident; $($section:ident),*) => {$(
                        if $new.$section != $old.$section {
                            groups.push(stringify!($section));
                        }
                    )*};
                }
                note!(draft, initial; general, appearance, terminal, highlight, connection, guard, keybindings);
                note!(local, initial_local; cli, app_lock, backup, shells, logs, usage, window, connection);
                tracing::info!(?groups, "保存设置");
                // 与存储中现在的值按字段合并：打开后别处改了的字段（确认过的代理命令、标题栏切换的深浅色……）不被
                // 这里的旧值覆盖
                let result = self
                    .store
                    .update_settings(|s| *s = merge_settings(initial, &draft, s))
                    .and_then(|()| {
                        self.store.update_local_settings(|s| {
                            *s = merge_local_settings(initial_local, &local, s)
                        })
                    });
                match result {
                    Ok(()) => {
                        // 界面上与合并结果不同的（别处改了、这里没动的）跟着换，之后以现在的值为准
                        self.reload_from_store(false, window, cx);
                        true
                    }
                    Err(e) => {
                        tracing::error!("保存设置失败：{e}");
                        self.error = Some(t!(
                            "settings.save_failed",
                            error = store_errors::describe(&e)
                        ));
                        cx.notify();
                        false
                    }
                }
            }
            Err((target, error)) => {
                self.show_error(target, error, cx);
                false
            }
        }
    }

    /// 把界面上的值合进草稿；不合法时返回出错的分类与原因。
    fn collect(&self, cx: &App) -> Result<(Settings, LocalSettings), (Target, SharedString)> {
        let mut draft = self.draft.clone();
        let mut local = self.local.clone();
        let number = |state: &Entity<InputState>| state.read(cx).value().trim().parse::<u32>().ok();

        let font_size = number(&self.font_size)
            .filter(|n| (FONT_SIZE.0 as u32..=FONT_SIZE.1 as u32).contains(n))
            .ok_or_else(|| {
                (
                    Page::Terminal.into(),
                    t!(
                        "settings.error.font_size",
                        min = FONT_SIZE.0,
                        max = FONT_SIZE.1
                    ),
                )
            })?;
        let scrollback = number(&self.scrollback)
            .filter(|n| (SCROLLBACK.0..=SCROLLBACK.1).contains(n))
            .ok_or_else(|| {
                (
                    Page::Terminal.into(),
                    t!(
                        "settings.error.scrollback",
                        min = SCROLLBACK.0,
                        max = SCROLLBACK.1
                    ),
                )
            })?;
        let keepalive = number(&self.keepalive)
            .filter(|n| (KEEPALIVE.0..=KEEPALIVE.1).contains(n))
            .ok_or_else(|| {
                (
                    Page::Connection.into(),
                    t!(
                        "settings.error.keepalive",
                        min = KEEPALIVE.0,
                        max = KEEPALIVE.1
                    ),
                )
            })?;
        self.highlight
            .read(cx)
            .apply(&mut draft.highlight, cx)
            .map_err(|e| (Target::Highlight, e))?;
        self.local_page.read(cx).apply(&mut local.shells);
        self.security_page.read(cx).apply(&mut local);
        self.about_extras.read(cx).apply(&mut draft, &mut local, cx);
        let cli_page = self.cli_page.read(cx);
        cli_page.validate(cx).map_err(|e| (Page::Cli.into(), e))?;
        cli_page.apply(&mut draft, &mut local, cx);
        let backup_page = self.backup_page.read(cx);
        backup_page
            .validate(cx)
            .map_err(|e| (Page::Backup.into(), e))?;
        backup_page.apply(&mut local, cx);
        self.shortcuts.read(cx).apply(&mut draft.keybindings);
        self.startup.read(cx).apply(&mut local);
        self.toolbar.read(cx).apply(&mut local);
        self.schemes.read(cx).apply(&mut draft.terminal);

        if let Some(language) = chosen(&self.language, cx) {
            draft.appearance.language = language;
        }
        if let Some(scale) = chosen(&self.ui_scale, cx) {
            local.window.ui_scale = scale;
        }
        if let Some(editor) = chosen(&self.remote_editor, cx) {
            local.window.remote_editor = editor;
        }
        let terminal = &mut draft.terminal;
        terminal.font_size = font_size as u16;
        terminal.scrollback = scrollback;
        terminal.font_family = chosen(&self.font_family, cx).unwrap_or_default();
        if let Some(right_click) = chosen(&self.right_click, cx) {
            terminal.right_click = right_click;
        }
        draft.connection.keepalive_seconds = keepalive;
        draft.connection.agent_path = self.agent_path.read(cx).value().trim().to_string();
        let x11_display = self.x11_display.read(cx).value().trim().to_string();
        if !x11_display.is_empty() && termlet_core::ssh::x11::Display::parse(&x11_display).is_none()
        {
            return Err((
                Target::ConnectionAdvanced,
                t!("settings.error.x11_display", display = x11_display),
            ));
        }
        local.connection.x11_display = x11_display;
        let local_proxy = self.local_proxy.read(cx).value().trim().to_string();
        if !local_proxy.is_empty()
            && termlet_core::forward::ProxyAddress::parse(&local_proxy).is_none()
        {
            return Err((
                Target::ConnectionAdvanced,
                t!("settings.error.local_proxy", address = local_proxy),
            ));
        }
        local.connection.local_proxy = local_proxy;
        let port = self.local_proxy_port.read(cx).value().trim().to_string();
        local.connection.local_proxy_port = if port.is_empty() {
            0
        } else {
            match port.parse::<u16>() {
                Ok(port) => port,
                Err(_) => {
                    return Err((
                        Target::ConnectionAdvanced,
                        t!("settings.error.local_proxy_port", port = port),
                    ));
                }
            }
        };
        local.logs.session_log_dir = self.log_dir.read(cx).value().trim().to_string();
        local.logs.recording_dir = self.record_dir.read(cx).value().trim().to_string();
        Ok((draft, local))
    }

    /// 选一个目录填进 `target`（会话日志、录制的目录）。
    fn pick_dir(
        &mut self,
        target: fn(&Self) -> &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                target(this).clone().update(cx, |state, cx| {
                    state.set_value(dir.to_string_lossy().to_string(), window, cx)
                });
            });
        });
        self._tasks.push(task);
    }

    /// 忘掉这台电脑上确认过的代理命令（立即执行，与“保存”无关）：之后每条命令第一次执行前重新询问。
    fn forget_proxy_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match termlet_core::ssh::proxy_command::forget_all(&self.store) {
            Ok(()) => {
                tracing::info!(
                    count = self.allowed_proxy_commands,
                    "已清除确认过的代理命令"
                );
                self.allowed_proxy_commands = 0;
                notify::show(
                    Notice::success(t!("settings.proxy_commands_forgotten")),
                    window,
                    cx,
                );
            }
            Err(e) => notify::show(Notice::error(store_errors::describe(&e)), window, cx),
        }
        cx.notify();
    }

    /// 确认后清空所有主机的命令历史（立即执行，与“保存”无关）。
    fn confirm_clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        crate::ui_scale::open_alert(window, cx, move |alert: AlertDialog, _, _| {
            let store = store.clone();
            alert
                .confirm()
                .title(t!("settings.clear_history_confirm"))
                .ok_text(t!("settings.clear_history_ok"))
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(t!("common.cancel"))
                .on_ok(move |_, window, cx| {
                    match history::clear(&store, None) {
                        Ok(()) => {
                            tracing::info!("已清空全部命令历史");
                            notify::show(
                                Notice::success(t!("settings.history_cleared")),
                                window,
                                cx,
                            );
                        }
                        Err(e) => {
                            notify::show(Notice::error(store_errors::describe(&e)), window, cx)
                        }
                    }
                    true
                })
        });
    }

    // ------------------------------------------------------------ 渲染

    /// 左侧的分类导航（保持原有 12 项扁平顺序，不分组）；`compact` 时只显示图标（悬停显示分类名），搜索框移到内容上方。
    /// 搜索时只列出有命中的分类并在行尾写命中的项数；有未保存修改的分类行尾亮一个小蓝点。
    fn render_nav(
        &self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pages: Vec<(Page, usize)> = match &self.found {
            Some(found) => found.clone(),
            None => Page::ALL.map(|page| (page, 0)).to_vec(),
        };
        // 逐项渲染（不经 SidebarMenu）：导航项的 ID 见 Page::nav_id
        let items = pages
            .iter()
            .map(|&(page, count)| {
                let this = cx.entity().downgrade();
                let dirty = self.dirty_pages.contains(&page);
                let mut item = SidebarMenuItem::new(page.title())
                    .icon(page.icon())
                    .active(self.page == page)
                    .collapsed(compact)
                    .on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.set_page(page, cx));
                    });
                if count > 0 || dirty {
                    item = item.suffix(move |_, cx| {
                        let theme = cx.theme();
                        h_flex()
                            .flex_none()
                            .gap_1p5()
                            .items_center()
                            .when(count > 0, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(count.to_string()),
                                )
                            })
                            .when(dirty, |this| {
                                this.child(
                                    div()
                                        .id(SharedString::from(format!("{}-dirty", page.nav_id())))
                                        .test_support()
                                        .size_1p5()
                                        .rounded_full()
                                        .bg(theme.list_highlight_foreground),
                                )
                            })
                    });
                }
                item.render(page.nav_id(), window, cx).into_any_element()
            })
            .collect::<Vec<_>>();
        let visible: Vec<Page> = pages.iter().map(|(page, _)| *page).collect();
        let current = visible.iter().position(|p| *p == self.page).unwrap_or(0);
        let nav_bg = if cx.theme().is_dark() {
            cx.theme().sidebar
        } else {
            cx.theme().background
        };
        let column = if compact {
            div()
                .flex_none()
                .px_2()
                .py_3()
                .bg(nav_bg)
                .border_r_1()
                .border_color(cx.theme().border)
        } else {
            crate::page_nav::column(cx).pl_3().py_3().bg(nav_bg)
        };
        let (nav, list) = crate::page_nav::frame("settings-nav", &self.nav_focus, window, cx);
        let nav = nav
            .on_key_down(
                cx.listener(move |this, event: &gpui_kit::KeyDownEvent, _, cx| {
                    if let Some(ix) = crate::page_nav::step(event, current, visible.len()) {
                        this.set_page(visible[ix], cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(list.list(v_flex().gap_0p5().children(items)));
        column.child(
            v_flex()
                .h_full()
                .gap_2()
                .when(!compact, |this| this.child(self.render_search(cx)))
                .child(div().flex_1().min_h_0().child(nav)),
        )
    }

    /// 卡片内的开关行，状态存在 `slot` 指向的设置项中。
    #[allow(clippy::too_many_arguments)]
    fn switch_row(
        &mut self,
        id: &'static str,
        label: SharedString,
        hint: Option<SharedString>,
        local: bool,
        first: bool,
        sub: bool,
        disabled: bool,
        slot: fn(&mut Self) -> &mut bool,
        cx: &Context<Self>,
    ) -> Div {
        let checked = *slot(self);
        let row = section::switch_row(
            id,
            label,
            hint,
            checked,
            local,
            first,
            sub,
            disabled,
            cx.listener(move |this, checked: &bool, _, cx| {
                *slot(this) = *checked;
                cx.notify();
                this.refresh_dirty(cx);
            }),
            cx,
        );
        self.hits.mark_row(row, id, cx)
    }

    fn render_general(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let os = cx.platform_info().os;
        let scale_hint = if crate::ui_scale::follows_system(os) {
            t!("settings.ui_scale_hint_windows")
        } else {
            t!("settings.ui_scale_hint")
        };
        // 只有 Linux 要说明前提（要桌面环境支持）；Windows、macOS 一看标签便知
        let taskbar_texts = match os {
            gpui_kit::OperatingSystem::Windows => Some((t!("settings.taskbar_progress"), None)),
            gpui_kit::OperatingSystem::Mac => Some((t!("settings.taskbar_progress_mac"), None)),
            gpui_kit::OperatingSystem::Linux => Some((
                t!("settings.taskbar_progress_linux"),
                Some(t!("settings.taskbar_progress_linux_hint")),
            )),
            _ => None,
        };
        let installed = crate::sftp::open_in_editor::installed(cx);
        let editors_found = if installed.is_empty() {
            t!("settings.remote_editor_none")
        } else {
            let names: Vec<&str> = installed.iter().map(|e| e.name()).collect();
            t!(
                "settings.remote_editor_found",
                editors = names.join(&t!("sftp.list_separator"))
            )
        };
        let editors_tone = if installed.is_empty() {
            Tone::Neutral
        } else {
            Tone::Active
        };
        let is_top_tabs = self.local.window.tab_position == TabPosition::Top;
        let group_tabs_hint = if is_top_tabs {
            t!("settings.group_tabs_needs_left_hint")
        } else {
            t!("settings.group_tabs_by_host_hint")
        };

        let appearance_card = section::card(cx)
            .child(
                self.hits.mark_row(
                    section::row_item(
                        t!("settings.language"),
                        None,
                        false,
                        true,
                        false,
                        false,
                        div()
                            .w(rems(11.))
                            .child(crate::choice::select(&self.language).id("settings-language"))
                            .into_any_element(),
                        cx,
                    ),
                    "settings-language",
                    cx,
                ),
            )
            .child(self.hits.mark_row(
                section::row_item(
                    t!("settings.app_theme"),
                    None,
                    false,
                    false,
                    false,
                    false,
                    self.theme_segmented(cx).into_any_element(),
                    cx,
                ),
                "settings-theme",
                cx,
            ))
            .child(self.hits.mark_row(
                section::row_item(
                    t!("settings.icons"),
                    None,
                    false,
                    false,
                    false,
                    false,
                    self.icons_segmented(cx).into_any_element(),
                    cx,
                ),
                "settings-icons",
                cx,
            ))
            .child(
                self.hits.mark_row(
                    section::row_item(
                        t!("settings.ui_scale"),
                        Some(scale_hint),
                        true,
                        false,
                        false,
                        false,
                        div()
                            .w(rems(11.))
                            .child(crate::choice::select(&self.ui_scale).id("settings-ui-scale"))
                            .into_any_element(),
                        cx,
                    ),
                    "settings-ui-scale",
                    cx,
                ),
            );

        let window_card = section::card(cx)
            .child(self.switch_row(
                "settings-confirm-close",
                t!("settings.confirm_close"),
                Some(t!("settings.confirm_close_hint")),
                false,
                true,
                false,
                false,
                |this| &mut this.draft.general.confirm_close,
                cx,
            ))
            .child(self.switch_row(
                "settings-show-host-address",
                t!("settings.show_host_address"),
                Some(t!("settings.show_host_address_hint")),
                false,
                false,
                false,
                false,
                |this| &mut this.draft.general.show_host_address,
                cx,
            ))
            // 只在 Windows 上有（本机设置）：macOS 关闭最后一个窗口后本来就留在程序坞
            .when(crate::tray::supported(os), |el| {
                el.child(self.switch_row(
                    "settings-close-to-tray",
                    t!("settings.close_to_tray"),
                    Some(t!("settings.close_to_tray_hint")),
                    true,
                    false,
                    false,
                    false,
                    |this| &mut this.local.window.close_to_tray,
                    cx,
                ))
            })
            // 任务栏按钮（Windows）、程序坞图标（macOS）上的传输进度（本机设置）
            .when_some(taskbar_texts, |el, (label, hint)| {
                el.child(self.switch_row(
                    "settings-taskbar-progress",
                    label,
                    hint,
                    true,
                    false,
                    false,
                    false,
                    |this| &mut this.local.window.taskbar_progress,
                    cx,
                ))
            })
            .child(self.hits.mark_row(
                section::row_item(
                    t!("settings.tab_position"),
                    None,
                    true,
                    false,
                    false,
                    false,
                    self.tab_position_segmented(cx).into_any_element(),
                    cx,
                ),
                "settings-tab-position",
                cx,
            ))
            .child(self.switch_row(
                "settings-group-tabs-by-host",
                t!("settings.group_tabs_by_host"),
                Some(group_tabs_hint),
                true,
                false,
                true,
                is_top_tabs,
                |this| &mut this.local.window.group_tabs_by_host,
                cx,
            ));

        let startup_card = section::card(cx)
            .child(
                self.hits.mark_row(
                    section::stack_row(true, false, cx)
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(section::row_title(t!("startup_open.label"), true, cx))
                                .child(section::hint(t!("startup_open.hint"), cx)),
                        )
                        .child(self.startup.clone()),
                    "settings-startup",
                    cx,
                ),
            )
            .child(
                self.hits.mark_row(
                    section::row(false, cx)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(section::row_title(t!("settings.remote_editor"), true, cx))
                                .child(section::hint(t!("settings.remote_editor_hint"), cx))
                                .child(
                                    div()
                                        .id("settings-remote-editor-found")
                                        .test_support()
                                        .pt_0p5()
                                        .child(section::status(editors_tone, editors_found, cx)),
                                ),
                        )
                        .child(div().flex_none().w(rems(13.)).child(
                            crate::choice::select(&self.remote_editor).id("settings-remote-editor"),
                        )),
                    "settings-remote-editor",
                    cx,
                ),
            );

        v_flex()
            .gap_4()
            .child(section::group(
                Some(t!("settings.section.appearance")),
                None,
                appearance_card,
                cx,
            ))
            .child(section::group(
                Some(t!("settings.section.window_tabs")),
                None,
                window_card,
                cx,
            ))
            .child(section::group(
                Some(t!("settings.section.startup")),
                None,
                startup_card,
                cx,
            ))
            .into_any_element()
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let open = |fold| self.folds.contains(&fold);
        let (status_open, transfer_open, logs_open, history_open) = (
            open(Fold::StatusBar),
            open(Fold::FileTransfer),
            open(Fold::Logs),
            open(Fold::History),
        );
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let family = chosen(&self.font_family, cx).unwrap_or_default();
        let preview_family: SharedString = if family.is_empty() {
            termlet_terminal::fonts::DEFAULT_FAMILY.into()
        } else {
            family.clone().into()
        };
        let preview_size = self
            .font_size
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .ok()
            .map(|n| n.clamp(FONT_SIZE.0 as f32, FONT_SIZE.1 as f32))
            .unwrap_or(14.);
        // 没装的推荐字体给出下载地址
        let missing: Vec<&fonts::Recommended> = match &self.installed_fonts {
            Some(installed) => fonts::RECOMMENDED
                .iter()
                .filter(|r| !installed.iter().any(|f| f == r.family))
                .collect(),
            None => Vec::new(),
        };
        let font_hint = if self.installed_fonts.is_none() {
            t!("settings.font.loading")
        } else {
            t!("settings.font.hint")
        };
        // 配色在“终端配色”中设置，这里显示界面当前深浅所用的（草稿中的），单击跳过去
        let scheme = self.schemes.read(cx).slot_entry(theme.is_dark());
        let border = theme.border;
        let radius = theme.radius;
        let preview_bg = section::sub_row_bg(cx);

        let appearance_card = section::card(cx)
            .child(
                self.hits.mark_row(
                    section::row_item(
                        t!("schemes.terminal_field"),
                        Some(t!("schemes.terminal_field_hint")),
                        false,
                        true,
                        false,
                        false,
                        div()
                            .w(rems(13.))
                            .child(schemes::slot_button(&scheme).on_click(
                                cx.listener(|this, _, _, cx| this.set_page(Target::Schemes, cx)),
                            ))
                            .into_any_element(),
                        cx,
                    ),
                    "settings-scheme-slot",
                    cx,
                ),
            )
            .child(
                section::stack_row(false, false, cx)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .items_start()
                            .child(
                                self.hits.mark(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_0p5()
                                        .child(section::row_title(
                                            t!("settings.font.label"),
                                            false,
                                            cx,
                                        ))
                                        .child(section::hint(font_hint, cx))
                                        .when(!missing.is_empty(), |this| {
                                            this.child(
                                                h_flex()
                                                    .flex_wrap()
                                                    .gap_x_2()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child(prose(t!("settings.font.more")))
                                                    .children(missing.into_iter().map(|r| {
                                                        let url = r.url;
                                                        Button::new(SharedString::from(format!(
                                                            "font-link-{}",
                                                            r.family
                                                        )))
                                                        .link()
                                                        .xsmall()
                                                        .label(t!(
                                                            "choice.name_with_detail",
                                                            name = r.family,
                                                            detail = r.note()
                                                        ))
                                                        .on_click(move |_, _, cx| cx.open_url(url))
                                                    })),
                                            )
                                        }),
                                    "settings-font-family",
                                    cx,
                                ),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div().w(rems(12.)).child(
                                            crate::choice::select(&self.font_family)
                                                .id("settings-font-family"),
                                        ),
                                    )
                                    .child(
                                        self.hits.mark(
                                            div().w(rems(5.5)).child(
                                                Input::new(&self.font_size)
                                                    .id("settings-font-size")
                                                    .suffix(section::unit_suffix(
                                                        t!("settings.px_unit"),
                                                        cx,
                                                    )),
                                            ),
                                            "settings-font-size",
                                            cx,
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-font-preview")
                            .px_3()
                            .py_2()
                            .rounded(radius)
                            .border_1()
                            .border_color(border)
                            .bg(preview_bg)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(preview_family)
                            // 与终端一致：不显示连字（=> 是两个字符）
                            .font_features(gpui_kit::FontFeatures::disable_ligatures())
                            .text_size(px(preview_size))
                            .child("$ ls -la ~/app && echo 0O 1lI {}[] => 中文 ✓"),
                    ),
            )
            .child(self.hits.mark_row(
                section::row_item(
                    t!("settings.cursor.label"),
                    Some(t!("settings.cursor.hint")),
                    false,
                    false,
                    false,
                    false,
                    self.cursor_shape_segmented(cx).into_any_element(),
                    cx,
                ),
                "settings-cursor-shape",
                cx,
            ))
            .child(self.switch_row(
                "settings-cursor-blink",
                t!("settings.cursor_blink"),
                None,
                false,
                false,
                false,
                false,
                |this| &mut this.draft.terminal.cursor_blink,
                cx,
            ));

        let behavior_card = section::card(cx)
            .child(
                self.hits.mark_row(
                    section::row_item(
                        t!("settings.scrollback"),
                        None,
                        false,
                        true,
                        false,
                        false,
                        div()
                            .w(rems(7.5))
                            .child(
                                Input::new(&self.scrollback)
                                    .id("settings-scrollback")
                                    .suffix(section::unit_suffix(t!("settings.lines_unit"), cx)),
                            )
                            .into_any_element(),
                        cx,
                    ),
                    "settings-scrollback",
                    cx,
                ),
            )
            .child(
                self.hits.mark_row(
                    section::row_item(
                        t!("settings.right_click.label"),
                        None,
                        false,
                        false,
                        false,
                        false,
                        div()
                            .w(rems(14.))
                            .child(
                                crate::choice::select(&self.right_click).id("settings-right-click"),
                            )
                            .into_any_element(),
                        cx,
                    ),
                    "settings-right-click",
                    cx,
                ),
            )
            .child(self.switch_row(
                "settings-copy-on-select",
                t!("settings.copy_on_select"),
                None,
                false,
                false,
                false,
                false,
                |this| &mut this.draft.terminal.copy_on_select,
                cx,
            ))
            .child(self.switch_row(
                "settings-clipboard-write",
                t!("settings.clipboard_write"),
                Some(t!("settings.clipboard_write_hint")),
                false,
                false,
                false,
                false,
                |this| &mut this.draft.terminal.clipboard_write,
                cx,
            ))
            // 只在 macOS 上有：其他系统上 Alt 本来就作为 Meta
            .when(
                cx.platform_info().os == gpui_kit::OperatingSystem::Mac,
                |el| {
                    el.child(self.switch_row(
                        "settings-option-as-meta",
                        t!("settings.option_as_meta"),
                        Some(t!("settings.option_as_meta_hint")),
                        false,
                        false,
                        false,
                        false,
                        |this| &mut this.draft.terminal.option_as_meta,
                        cx,
                    ))
                },
            )
            .child(self.switch_row(
                "settings-paste-warning",
                t!("settings.paste_warning"),
                Some(t!("settings.paste_warning_hint")),
                false,
                false,
                false,
                false,
                |this| &mut this.draft.terminal.paste_warning,
                cx,
            ))
            .child(self.switch_row(
                "settings-password-fill",
                t!("settings.password_fill"),
                Some(t!("settings.password_fill_hint")),
                false,
                false,
                false,
                false,
                |this| &mut this.draft.terminal.password_fill,
                cx,
            ));

        let status_body = status_open.then(|| {
            v_flex()
                .child(self.switch_row(
                    "settings-monitor",
                    t!("settings.monitor"),
                    Some(t!("settings.monitor_hint")),
                    false,
                    true,
                    false,
                    false,
                    |this| &mut this.draft.terminal.monitor,
                    cx,
                ))
                .child(self.switch_row(
                    "settings-latency",
                    t!("settings.latency"),
                    None,
                    false,
                    false,
                    false,
                    false,
                    |this| &mut this.draft.terminal.latency,
                    cx,
                ))
                .child(self.hits.mark_row(
                    section::row_item(
                        t!("settings.monitor_bar.label"),
                        Some(t!("settings.monitor_bar.hint")),
                        false,
                        false,
                        false,
                        false,
                        self.monitor_bar_segmented(cx).into_any_element(),
                        cx,
                    ),
                    "settings-monitor-bar",
                    cx,
                ))
                .child(self.switch_row(
                    "settings-tab-activity",
                    t!("settings.tab_activity"),
                    Some(t!("settings.tab_activity_hint")),
                    false,
                    false,
                    false,
                    false,
                    |this| &mut this.draft.terminal.tab_activity,
                    cx,
                ))
                .child(self.switch_row(
                    "settings-notify-done",
                    t!("settings.notify_command_done"),
                    Some(t!("settings.notify_command_done_hint")),
                    false,
                    false,
                    false,
                    false,
                    |this| &mut this.draft.terminal.notify_command_done,
                    cx,
                ))
                .into_any_element()
        });

        let transfer_on = self.draft.terminal.file_transfer;
        let transfer_body = transfer_open.then(|| {
            v_flex()
                .child(self.switch_row(
                    "settings-file-transfer",
                    t!("settings.file_transfer"),
                    Some(t!("settings.file_transfer_hint")),
                    false,
                    true,
                    false,
                    false,
                    |this| &mut this.draft.terminal.file_transfer,
                    cx,
                ))
                .child(self.switch_row(
                    "settings-transfer-auto-clear",
                    t!("settings.transfer_auto_clear"),
                    Some(t!("settings.transfer_auto_clear_hint")),
                    false,
                    false,
                    true,
                    !transfer_on,
                    |this| &mut this.draft.terminal.transfer_auto_clear,
                    cx,
                ))
                .into_any_element()
        });

        let record_input_on = self.draft.terminal.record_input;
        let logs_body = logs_open.then(|| {
            v_flex()
                .child(self.switch_row(
                    "settings-session-log",
                    t!("settings.session_log"),
                    Some(t!("settings.session_log_hint")),
                    false,
                    true,
                    false,
                    false,
                    |this| &mut this.draft.terminal.session_log,
                    cx,
                ))
                .child(
                    self.hits.mark_row(
                        section::stack_row(false, false, cx)
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(section::row_title(
                                        t!("settings.session_log_dir"),
                                        true,
                                        cx,
                                    ))
                                    .child(section::hint(t!("settings.session_log_dir_hint"), cx)),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div().flex_1().child(
                                            Input::new(&self.log_dir).id("settings-log-dir"),
                                        ),
                                    )
                                    .child(
                                        Button::new("settings-log-dir-browse")
                                            .outline()
                                            .label(t!("settings.browse"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_dir(|this| &this.log_dir, window, cx)
                                            })),
                                    ),
                            ),
                        "settings-log-dir",
                        cx,
                    ),
                )
                .child(
                    v_flex()
                        .child(self.switch_row(
                            "settings-record-input",
                            t!("settings.record_input"),
                            Some(t!("settings.record_input_hint")),
                            false,
                            false,
                            false,
                            false,
                            |this| &mut this.draft.terminal.record_input,
                            cx,
                        ))
                        .when(record_input_on, |this| {
                            this.child(
                                section::stack_row(true, true, cx).py_1p5().child(
                                    section::warning(t!("settings.record_input_warning"), cx),
                                ),
                            )
                        }),
                )
                .child(
                    self.hits.mark_row(
                        section::stack_row(false, false, cx)
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(section::row_title(t!("settings.record_dir"), true, cx))
                                    .child(section::hint(t!("settings.record_dir_hint"), cx)),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(div().flex_1().child(
                                        Input::new(&self.record_dir).id("settings-record-dir"),
                                    ))
                                    .child(
                                        Button::new("settings-record-dir-browse")
                                            .outline()
                                            .label(t!("settings.browse"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_dir(|this| &this.record_dir, window, cx)
                                            })),
                                    ),
                            ),
                        "settings-record-dir",
                        cx,
                    ),
                )
                .into_any_element()
        });

        let history_body = history_open.then(|| {
            v_flex()
                .child(self.switch_row(
                    "settings-command-history",
                    t!("settings.command_history"),
                    Some(t!("settings.command_history_hint")),
                    false,
                    true,
                    false,
                    false,
                    |this| &mut this.draft.terminal.command_history,
                    cx,
                ))
                .child(self.hits.mark_row(
                    section::stack_row(false, true, cx).child(self.render_shell_snippets(cx)),
                    "settings-shell-integration",
                    cx,
                ))
                .child(self.command_suggest_row(cx))
                .child(
                    self.hits.mark_row(
                        section::row_item(
                            t!("settings.clear_history"),
                            None,
                            false,
                            false,
                            false,
                            false,
                            Button::new("settings-clear-history")
                                .outline()
                                .small()
                                .label(t!("settings.clear_history"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_clear_history(window, cx)
                                }))
                                .into_any_element(),
                            cx,
                        ),
                        "settings-clear-history",
                        cx,
                    ),
                )
                .into_any_element()
        });

        v_flex()
            .gap_4()
            .child(section::group(
                Some(t!("settings.section.appearance")),
                None,
                appearance_card,
                cx,
            ))
            .child(section::group(
                Some(t!("settings.section.behavior")),
                None,
                behavior_card,
                cx,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .child(self.fold_card(Fold::StatusBar, false, status_body, cx))
                    .child(self.fold_card(Fold::FileTransfer, false, transfer_body, cx))
                    .child(self.fold_card(Fold::Logs, false, logs_body, cx))
                    .child(self.fold_card(Fold::History, false, history_body, cx)),
            )
            .into_any_element()
    }

    /// “按命令历史给出补全提示”：靠命令历史，命令历史关闭时不可用并说明原因；说明中的按键按当前系统写。
    fn command_suggest_row(&self, cx: &Context<Self>) -> Div {
        let history_on = self.draft.terminal.command_history;
        let os = cx.platform_info().os;
        // 与同一句里的 → 写法一致：Ctrl+Right 写作 Ctrl+→（macOS 本来就是 ⌥→）
        let word = termlet_core::keymap::label_of(
            termlet_terminal::suggest::accept_word_combo(os),
            crate::keymap::key_os(os),
        )
        .replace("Right", "→");
        let desc = if history_on {
            t!("settings.command_suggest_hint", word = word)
        } else {
            t!("settings.command_suggest_needs_history")
        };
        let row = section::switch_row(
            "settings-command-suggest",
            t!("settings.command_suggest"),
            Some(desc),
            history_on && self.draft.terminal.command_suggest,
            false,
            false,
            true,
            !history_on,
            cx.listener(|this, checked: &bool, _, cx| {
                this.draft.terminal.command_suggest = *checked;
                cx.notify();
                this.refresh_dirty(cx);
            }),
            cx,
        );
        self.hits.mark_row(row, "settings-command-suggest", cx)
    }

    /// “让命令历史更准确”：可展开的 shell 集成说明与配置片段。
    fn render_shell_snippets(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.shell_snippets_open;
        let fold = section::fold(
            "settings-shell-integration",
            t!("settings.shell_integration"),
            open,
            cx.listener(|this, _, _, cx| {
                this.shell_snippets_open = !this.shell_snippets_open;
                cx.notify();
            }),
        )
        .part();
        let theme = cx.theme();
        v_flex()
            .gap_2()
            .w_full()
            .text_xs()
            .child(fold)
            .when(open, |this| {
                this.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(prose(t!("settings.shell_integration_hint"))),
                )
                .children(SHELL_SNIPPETS.iter().map(|&(shell, file, code)| {
                    v_flex()
                        .gap_1()
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    h_flex().gap_1().child(shell).child(
                                        div().text_color(theme.muted_foreground).child(file),
                                    ),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "copy-snippet-{shell}"
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Copy)
                                    .label(t!("settings.copy_snippet"))
                                    .on_click(
                                        move |_, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                code.to_string(),
                                            ));
                                            notify::show(
                                                Notice::success(t!(
                                                    "settings.snippet_copied",
                                                    shell = shell
                                                )),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(theme.radius)
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.muted)
                                .font_family(termlet_terminal::fonts::DEFAULT_FAMILY)
                                .whitespace_normal()
                                .children(code.lines().map(|line| div().child(line.to_string()))),
                        )
                }))
            })
    }

    fn render_connection(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let advanced_open = self.folds.contains(&Fold::ConnectionAdvanced);
        let main_card = section::card(cx)
            .child(
                self.hits.mark_row(
                    section::row_item(
                        t!("settings.keepalive"),
                        Some(t!("settings.keepalive_hint")),
                        false,
                        true,
                        false,
                        false,
                        div()
                            .w(rems(6.5))
                            .child(
                                Input::new(&self.keepalive)
                                    .id("settings-keepalive")
                                    .suffix(section::unit_suffix(t!("settings.seconds_unit"), cx)),
                            )
                            .into_any_element(),
                        cx,
                    ),
                    "settings-keepalive",
                    cx,
                ),
            )
            .child(self.switch_row(
                "settings-auto-reconnect",
                t!("settings.auto_reconnect"),
                None,
                false,
                false,
                false,
                false,
                |this| &mut this.draft.connection.auto_reconnect,
                cx,
            ))
            .child(self.switch_row(
                "settings-detect-os",
                t!("settings.detect_os"),
                Some(t!("settings.detect_os_hint")),
                false,
                false,
                false,
                false,
                |this| &mut this.draft.connection.detect_os,
                cx,
            ))
            .child(self.hits.mark_row(
                section::row_item(
                    t!("settings.external_launch"),
                    Some(t!("settings.external_launch_hint")),
                    false,
                    false,
                    false,
                    false,
                    self.external_launch_segmented(cx).into_any_element(),
                    cx,
                ),
                "settings-external-launch",
                cx,
            ));

        let system_proxy = self
            .system_proxy
            .clone()
            .unwrap_or_else(|| t!("settings.local_proxy_none").to_string());
        let allowed_proxy_commands = self.allowed_proxy_commands;
        let advanced_body = advanced_open.then(|| {
            v_flex()
                .child(
                    self.hits.mark_row(
                        section::row_item(
                            t!("settings.agent_path"),
                            Some(t!("settings.agent_path_hint")),
                            true,
                            true,
                            false,
                            false,
                            div()
                                .w(rems(14.))
                                .child(Input::new(&self.agent_path).id("settings-agent-path"))
                                .into_any_element(),
                            cx,
                        ),
                        "settings-agent-path",
                        cx,
                    ),
                )
                .child(
                    self.hits.mark_row(
                        section::row_item(
                            t!("settings.x11_display"),
                            Some(t!("settings.x11_display_hint")),
                            true,
                            false,
                            false,
                            false,
                            div()
                                .w(rems(14.))
                                .child(Input::new(&self.x11_display).id("settings-x11-display"))
                                .into_any_element(),
                            cx,
                        ),
                        "settings-x11-display",
                        cx,
                    ),
                )
                .child(
                    self.hits.mark_row(
                        section::row_item(
                            t!("settings.local_proxy"),
                            Some(t!("settings.local_proxy_hint", system = system_proxy)),
                            true,
                            false,
                            false,
                            false,
                            div()
                                .w(rems(14.))
                                .child(Input::new(&self.local_proxy).id("settings-local-proxy"))
                                .into_any_element(),
                            cx,
                        ),
                        "settings-local-proxy",
                        cx,
                    ),
                )
                .child(
                    self.hits.mark_row(
                        section::row_item(
                            t!("settings.local_proxy_port"),
                            Some(t!("settings.local_proxy_port_hint")),
                            true,
                            false,
                            false,
                            false,
                            div()
                                .w(rems(7.5))
                                .child(
                                    Input::new(&self.local_proxy_port)
                                        .id("settings-local-proxy-port"),
                                )
                                .into_any_element(),
                            cx,
                        ),
                        "settings-local-proxy-port",
                        cx,
                    ),
                )
                .child(
                    self.hits.mark_row(
                        section::row_item(
                            t!("settings.proxy_commands"),
                            Some(t!("settings.proxy_commands_hint")),
                            true,
                            false,
                            false,
                            false,
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(section::status(
                                    Tone::Neutral,
                                    if allowed_proxy_commands == 0 {
                                        t!("settings.proxy_commands_none")
                                    } else {
                                        t!(
                                            "settings.proxy_commands_count",
                                            count = allowed_proxy_commands
                                        )
                                    },
                                    cx,
                                ))
                                .when(allowed_proxy_commands > 0, |this| {
                                    this.child(
                                        Button::new("settings-forget-proxy-commands")
                                            .outline()
                                            .small()
                                            .label(t!("settings.proxy_commands_forget"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.forget_proxy_commands(window, cx)
                                            })),
                                    )
                                })
                                .into_any_element(),
                            cx,
                        ),
                        "settings-proxy-commands",
                        cx,
                    ),
                )
                .into_any_element()
        });

        v_flex()
            .gap_4()
            .child(main_card)
            .child(self.fold_card(Fold::ConnectionAdvanced, true, advanced_body, cx))
            .into_any_element()
    }

    /// 界面主题：浅色 / 深色 / 跟随系统。
    fn theme_segmented(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CHOICES: [ThemeSetting; 3] = [
            ThemeSetting::Light,
            ThemeSetting::Dark,
            ThemeSetting::System,
        ];
        let current = self.draft.appearance.theme;
        div().id("settings-theme").test_support().child(
            section::segmented(TabBar::new("settings-theme-bar"), cx)
                .selected_index(CHOICES.iter().position(|c| *c == current).unwrap_or(0))
                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(choice) = CHOICES.get(*ix) {
                        this.draft.appearance.theme = *choice;
                        cx.notify();
                        this.refresh_dirty(cx);
                    }
                }))
                .child(Tab::new().label(t!("settings.theme.light")))
                .child(Tab::new().label(t!("settings.theme.dark")))
                .child(Tab::new().label(t!("settings.theme.system"))),
        )
    }

    /// 图标：彩色 / 单色。
    fn icons_segmented(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CHOICES: [IconStyle; 2] = [IconStyle::Color, IconStyle::Mono];
        let current = self.draft.appearance.icons;
        div().id("settings-icons").test_support().child(
            section::segmented(TabBar::new("settings-icons-bar"), cx)
                .selected_index(CHOICES.iter().position(|c| *c == current).unwrap_or(0))
                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(choice) = CHOICES.get(*ix) {
                        this.draft.appearance.icons = *choice;
                        cx.notify();
                        this.refresh_dirty(cx);
                    }
                }))
                .child(Tab::new().label(t!("settings.icons.color")))
                .child(Tab::new().label(t!("settings.icons.mono"))),
        )
    }

    /// 光标的默认样式：方块 / 竖线 / 下划线。
    fn cursor_shape_segmented(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CHOICES: [CursorShape; 3] =
            [CursorShape::Block, CursorShape::Bar, CursorShape::Underline];
        let current = self.draft.terminal.cursor_shape;
        div().id("settings-cursor-shape").test_support().child(
            section::segmented(TabBar::new("settings-cursor-shape-bar"), cx)
                .selected_index(CHOICES.iter().position(|c| *c == current).unwrap_or(0))
                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(choice) = CHOICES.get(*ix) {
                        this.draft.terminal.cursor_shape = *choice;
                        cx.notify();
                        this.refresh_dirty(cx);
                    }
                }))
                .child(Tab::new().label(t!("settings.cursor.block")))
                .child(Tab::new().label(t!("settings.cursor.bar")))
                .child(Tab::new().label(t!("settings.cursor.underline"))),
        )
    }

    /// Tab 的位置：顶部 / 左侧（本机设置，与命令面板的“切换 Tab 的位置”改的是同一项）。
    fn tab_position_segmented(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CHOICES: [TabPosition; 2] = [TabPosition::Top, TabPosition::Left];
        let current = self.local.window.tab_position;
        div().id("settings-tab-position").test_support().child(
            section::segmented(TabBar::new("settings-tab-position-bar"), cx)
                .selected_index(CHOICES.iter().position(|c| *c == current).unwrap_or(0))
                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(choice) = CHOICES.get(*ix) {
                        this.local.window.tab_position = *choice;
                        cx.notify();
                        this.refresh_dirty(cx);
                    }
                }))
                .child(Tab::new().label(t!("settings.tab_position_top")))
                .child(Tab::new().label(t!("settings.tab_position_left"))),
        )
    }

    /// 终端底部状态条的样式：完整 / 精简（在状态条上右键改的是同一项）。
    fn monitor_bar_segmented(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CHOICES: [MonitorBar; 2] = [MonitorBar::Full, MonitorBar::Compact];
        let current = self.draft.terminal.monitor_bar;
        div().id("settings-monitor-bar").test_support().child(
            section::segmented(TabBar::new("settings-monitor-bar-bar"), cx)
                .selected_index(CHOICES.iter().position(|c| *c == current).unwrap_or(0))
                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(choice) = CHOICES.get(*ix) {
                        this.draft.terminal.monitor_bar = *choice;
                        cx.notify();
                        this.refresh_dirty(cx);
                    }
                }))
                .child(Tab::new().label(t!("monitor.bar.style_full")))
                .child(Tab::new().label(t!("monitor.bar.style_compact"))),
        )
    }

    /// 被外部程序调起时：每次询问 / 直接打开 / 忽略。
    fn external_launch_segmented(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CHOICES: [ExternalLaunch; 3] = [
            ExternalLaunch::Ask,
            ExternalLaunch::Allow,
            ExternalLaunch::Off,
        ];
        let current = self.draft.connection.external_launch;
        div().id("settings-external-launch").test_support().child(
            section::segmented(TabBar::new("settings-external-launch-bar"), cx)
                .selected_index(CHOICES.iter().position(|c| *c == current).unwrap_or(0))
                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(choice) = CHOICES.get(*ix) {
                        this.draft.connection.external_launch = *choice;
                        cx.notify();
                        this.refresh_dirty(cx);
                    }
                }))
                .child(Tab::new().label(t!("settings.external_launch_ask")))
                .child(Tab::new().label(t!("settings.external_launch_allow")))
                .child(Tab::new().label(t!("settings.external_launch_off"))),
        )
    }

    fn render_about(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let data_dir_path = AppState::global(cx).data_dir.root().to_path_buf();
        let data_dir = data_dir_path.display().to_string();
        let portable = AppState::global(cx).data_dir.is_portable();
        let info_card = section::card(cx)
            .child(self.hits.mark_row(
                section::stack_row(true, false, cx).child(crate::lock_ui::app_info(cx)),
                "about-app-info",
                cx,
            ))
            .child(
                self.hits.mark_row(
                    section::row(false, cx)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(section::row_title(t!("settings.data_dir"), false, cx))
                                .when(portable, |this| {
                                    this.child(section::hint(t!("settings.data_dir_portable"), cx))
                                })
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .font_family(termlet_terminal::fonts::DEFAULT_FAMILY)
                                        .child(data_dir),
                                ),
                        )
                        .child(
                            Button::new("settings-open-data-dir")
                                .outline()
                                .small()
                                .icon(IconName::FolderOpen)
                                .label(t!("settings.open_data_dir"))
                                .on_click(move |_, _, cx| {
                                    crate::open_dir(&data_dir_path, cx);
                                }),
                        ),
                    "settings-data-dir",
                    cx,
                ),
            );
        v_flex()
            .gap_4()
            .child(info_card)
            // 更新、诊断信息与崩溃上报
            .child(self.about_extras.clone())
            .into_any_element()
    }

    /// 这一页的内容，分成几块（滚动区的直接子元素，第一块之前是标题）。并进来的一处单独成块：从别处打开它时滚到
    /// 那一块的顶上（[`Target::Toolbar`] 是“通用”页的第二块）。
    fn render_blocks(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.page {
            Page::General => {
                let toolbar = self
                    .folds
                    .contains(&Fold::Toolbar)
                    .then(|| self.toolbar.clone().into_any_element());
                vec![
                    self.render_general(cx),
                    self.fold_card(Fold::Toolbar, true, toolbar, cx)
                        .into_any_element(),
                ]
            }
            Page::Terminal => vec![self.render_terminal(cx)],
            Page::Local => vec![self.local_page.clone().into_any_element()],
            Page::Colors => vec![self.render_colors(cx)],
            Page::Connection => vec![self.render_connection(cx)],
            Page::Security => vec![
                self.hits
                    .mark(
                        section::group(
                            Some(t!("settings.section.app_lock")),
                            None,
                            self.security_page.clone(),
                            cx,
                        ),
                        "settings-app-lock",
                        cx,
                    )
                    .into_any_element(),
                self.hits
                    .mark(
                        section::group(
                            Some(t!("settings.nav.known_hosts")),
                            None,
                            self.known_hosts.clone(),
                            cx,
                        ),
                        "settings-known-hosts",
                        cx,
                    )
                    .into_any_element(),
            ],
            Page::Cli => vec![self.cli_page.clone().into_any_element()],
            Page::Backup => vec![self.backup_page.clone().into_any_element()],
            Page::Sync => vec![self.sync_page.clone().into_any_element()],
            Page::Shortcuts => vec![self.shortcuts.clone().into_any_element()],
            Page::Privacy => vec![self.about_extras.clone().into_any_element()],
            Page::About => vec![self.render_about(cx)],
        }
    }

    /// 配色与高亮：紧凑分段页签切换终端配色与关键词高亮。
    fn render_colors(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.colors_tab;
        v_flex()
            .gap_4()
            .child(
                h_flex().child(
                    TabBar::new("settings-colors-tabs")
                        .segmented()
                        .small()
                        .selected_index(match tab {
                            ColorsTab::Schemes => 0,
                            ColorsTab::Highlight => 1,
                        })
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            let tab = if *ix == 1 {
                                ColorsTab::Highlight
                            } else {
                                ColorsTab::Schemes
                            };
                            this.set_colors_tab(tab, cx);
                        }))
                        .child(Tab::new().label(t!("schemes.nav")))
                        .child(Tab::new().label(t!("settings.nav.highlight"))),
                ),
            )
            .child(match tab {
                ColorsTab::Schemes => self.schemes.clone().into_any_element(),
                ColorsTab::Highlight => self.highlight.clone().into_any_element(),
            })
            .into_any_element()
    }

    /// 底部的保存条：无修改时安静退后（不与页内主按钮争抢焦点）；有修改时亮起蓝点、列出改过的分类名并唤醒主保存按钮。
    fn render_save_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let blocked = self.closing_blocked(cx);
        let theme = cx.theme();
        let notice_shown = self.notice.read(cx).is_shown();
        let bar_bg = if self.dirty {
            section::card_bg(cx)
        } else {
            section::calm_bar_bg(cx)
        };
        let status = (self.dirty && self.error.is_none()).then(|| {
            let names: Vec<String> = Page::ALL
                .into_iter()
                .filter(|p| self.dirty_pages.contains(p))
                .map(|p| p.title().to_string())
                .collect();
            let text = if names.is_empty() {
                t!("settings.unsaved")
            } else {
                t!(
                    "settings.unsaved_pages",
                    pages = names.join(&t!("settings.list_separator"))
                )
            };
            h_flex()
                .id("settings-unsaved")
                .test_support()
                .gap_1p5()
                .items_center()
                .text_xs()
                .font_medium()
                .child(
                    div()
                        .flex_none()
                        .size_1p5()
                        .rounded_full()
                        .bg(theme.list_highlight_foreground),
                )
                .child(text)
        });
        let calm = (!self.dirty && self.error.is_none() && !notice_shown).then(|| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(t!("settings.all_saved"))
        });
        h_flex()
            .flex_none()
            .gap_2()
            .px_4()
            .py_2()
            .bg(bar_bg)
            .border_t_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .text_sm()
                    .when_some(self.error.clone(), |this, error| {
                        this.child(div().text_color(theme.danger).child(prose(error)))
                    })
                    .child(self.notice.clone())
                    .children(status)
                    .children(calm),
            )
            .child(
                Button::new("settings-discard")
                    .label(t!("settings.discard"))
                    .disabled(blocked || !self.dirty)
                    .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))),
            )
            .child(
                Button::new("settings-save")
                    .when(self.dirty, |b| b.primary())
                    .when(!self.dirty, |b| b.outline())
                    .label(t!("common.save"))
                    .disabled(blocked || !self.dirty)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save(window, cx);
                    })),
            )
    }
}

impl Render for SettingsForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 各页渲染时按窗口取搜索结果、给命中的项加底色；画好后（记下了位置）需要时滚到第一个命中的项
        search::publish(&self.hits, window, cx);
        self.hits.begin_frame();
        if std::mem::take(&mut self.reveal) {
            cx.defer_in(window, |this, window, cx| this.reveal_first_hit(window, cx));
        }
        // 与子视图的变更保持同帧一致（弹窗回调、下拉框确认等在刷新前可能尚未跑到 observe）
        let collected = self.collect_tolerant(cx);
        self.dirty_pages = self.compute_dirty_pages_from(&collected, cx);
        self.dirty = !self.dirty_pages.is_empty();
        let blocks = self.render_blocks(cx);
        let can_reset = self.page_can_reset_from(self.page, &collected, cx);
        let current_page = self.page;
        // 按上一帧的宽度：窄时分类导航只显示图标
        let width = self.bounds.get().size.width;
        let compact =
            width > px(0.) && width < rems(COMPACT_NAV_WIDTH).to_pixels(window.rem_size());
        let bounds = self.bounds.clone();
        v_flex()
            .id("settings-tab")
            .test_support()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(section::canvas_bg(cx))
            // 点在设置里（按钮不拿焦点）：焦点移进来，操作的结果写进这里的提示行、Ctrl+S 能用
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus.contains_focused(window, cx) {
                        this.focus.focus(window, cx);
                    }
                }),
            )
            // 点过以后界面上的值可能变了（开关、分段、下拉框、拖动排序……）
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.refresh_dirty(cx)),
            )
            .child(
                canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .child(self.render_nav(compact, window, cx)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            // 窄时导航放不下搜索框：放在内容上方
                            .when(compact, |this| {
                                this.child(
                                    div().flex_none().px_5().pt_3().child(
                                        div()
                                            .max_w(rems(CONTENT_MAX_WIDTH))
                                            .child(self.render_search(cx)),
                                    ),
                                )
                            })
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .child(
                                        // 标题与各块是滚动区的直接子元素：并进来的一处（工具栏）可以按序号滚到顶上
                                        v_flex()
                                            .id("settings-page")
                                            .test_support()
                                            .size_full()
                                            .tracked_y(&self.page_scroll)
                                            .gap_4()
                                            .px_6()
                                            .pt_4()
                                            .pb_6()
                                            .child(
                                                h_flex()
                                                    .flex_none()
                                                    .w_full()
                                                    .max_w(rems(CONTENT_MAX_WIDTH))
                                                    .gap_3()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_lg()
                                                            .font_semibold()
                                                            .child(self.page.title()),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .flex_none()
                                                            .gap_1p5()
                                                            .items_center()
                                                            .when(can_reset, |this| {
                                                                this.child(
                                                                    Button::new(
                                                                        "settings-reset-page",
                                                                    )
                                                                    .outline()
                                                                    .xsmall()
                                                                    .icon(IconName::RotateCcw)
                                                                    .label(t!(
                                                                        "settings.reset_page"
                                                                    ))
                                                                    .tooltip(t!(
                                                                        "settings.reset_page_tip"
                                                                    ))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, window, cx| {
                                                                            this.reset_page(
                                                                                current_page,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            })
                                                            .children(self.page.guide().map(
                                                                |chapter| {
                                                                    let url = crate::website::guide(
                                                                        chapter,
                                                                    );
                                                                    Button::new("settings-guide")
                                                                        .link()
                                                                        .small()
                                                                        .icon(
                                                                            IconName::ExternalLink,
                                                                        )
                                                                        .label(t!("settings.guide"))
                                                                        .on_click(
                                                                            move |_, _, cx| {
                                                                                cx.open_url(&url)
                                                                            },
                                                                        )
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .children(blocks.into_iter().map(|block| {
                                                div()
                                                    .flex_none()
                                                    .w_full()
                                                    .max_w(rems(CONTENT_MAX_WIDTH))
                                                    .child(block)
                                            })),
                                    )
                                    .vertical_scrollbar(&self.page_scroll),
                            ),
                    ),
            )
            .child(self.render_save_bar(cx))
    }
}

/// 输入框中的文字与 `value` 不同时换成它（相同时不动：正在输入的光标位置不变）。
fn set_input(state: &Entity<InputState>, value: String, window: &mut Window, cx: &mut App) {
    if state.read(cx).value() != value.as_str() {
        state.update(cx, |state, cx| state.set_value(value, window, cx));
    }
}

/// 下拉框选中的值与 `value` 不同时换成它。
fn set_choice<V: Clone + PartialEq + 'static>(
    state: &Entity<ChoiceState<V>>,
    value: &V,
    window: &mut Window,
    cx: &mut App,
) {
    if chosen(state, cx).as_ref() != Some(value) {
        state.update(cx, |state, cx| state.set_selected_value(value, window, cx));
    }
}

/// 字体下拉框的选项：默认（内置字体）、本机已装的推荐字体、其余等宽字体。当前值不在其中（字体已卸载，
/// 或字体列表还没读到）时也列出来。
fn font_choices(installed: Option<&[String]>, current: &str) -> Vec<Choice<String>> {
    let mut choices = vec![Choice::new(t!("settings.font.default"), String::new())];
    let installed = installed.unwrap_or(&[]);
    for r in fonts::RECOMMENDED
        .iter()
        .filter(|r| installed.iter().any(|f| f == r.family))
    {
        choices.push(Choice::new(
            t!(
                "settings.font.recommended",
                name = r.family,
                note = r.note()
            ),
            r.family.to_string(),
        ));
    }
    for f in installed {
        if !fonts::RECOMMENDED.iter().any(|r| r.family == f) {
            choices.push(Choice::new(f.clone(), f.clone()));
        }
    }
    if !current.is_empty() && !choices.iter().any(|c| c.value == current) {
        choices.insert(1, Choice::new(current.to_string(), current.to_string()));
    }
    choices
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::Page;
    use crate::i18n::{Language, set_language};
    use crate::testkit::{assert_nav_labels_fit, open_workspace};

    // 左侧导航的每一项在每种语言下都放得下分页名：英文的比中文长，导航随最长的放宽，不裁掉文字
    #[gpui_kit::test]
    fn nav_labels_fit_in_every_language(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        for language in Language::ALL {
            set_language(language);
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("open-settings", cx);
                window.render_frame(cx);
                let items = Page::ALL.map(|page| (page.nav_id(), page.title()));
                assert_nav_labels_fit(window, items, &format!("设置（{language:?}）"));
            })
            .unwrap();
            cx.run_until_parked();
        }
        set_language(Language::ZhCn);
    }

    /// 在模拟的 `os` 上打开设置的“终端”页：有“Option 键作为 Meta 键”时勾选并保存。返回有没有这一项、保存后的设置。
    fn option_as_meta_on(cx: &mut TestAppContext, os: gpui_kit::OperatingSystem) -> (bool, bool) {
        cx.set_platform_info(gpui_kit::PlatformInfo {
            os,
            target: gpui_kit::PlatformTarget::Native,
        });
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        let shown = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("open-settings", cx);
                window.render_frame(cx);
                window.click(Page::Terminal.nav_id(), cx);
                window.render_frame(cx);
                let shown = window.try_find("settings-option-as-meta").is_some();
                if shown {
                    // 各系统的字体高度不同，这一项可能在可见区域下面：先在页面上往下滚
                    window.scroll(
                        "settings-font-size",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                            gpui_kit::px(0.),
                            gpui_kit::px(-400.),
                        )),
                        cx,
                    );
                    window.render_frame(cx);
                    window.click("settings-option-as-meta", cx);
                    window.render_frame(cx);
                }
                window.click("settings-save", cx);
                shown
            })
            .unwrap();
        cx.run_until_parked();
        let saved = cx.update(|cx| {
            crate::app_state::AppState::store(cx)
                .settings()
                .terminal
                .option_as_meta
        });
        (shown, saved)
    }

    // “Option 键作为 Meta 键”只在 macOS 的“终端”页上有，勾选后保存进设置；其他系统上 Alt 本来就作为 Meta，没有这一项
    #[gpui_kit::test]
    fn option_as_meta_is_on_the_mac_terminal_page(cx: &mut TestAppContext) {
        assert_eq!(
            option_as_meta_on(cx, gpui_kit::OperatingSystem::Mac),
            (true, true)
        );
    }

    #[gpui_kit::test]
    fn option_as_meta_is_not_on_other_systems(cx: &mut TestAppContext) {
        assert_eq!(
            option_as_meta_on(cx, gpui_kit::OperatingSystem::Windows),
            (false, false)
        );
    }

    // “关于”页最上面：版本、复制版本信息的按钮、官网等链接与版权；开发版没有随程序分发的第三方许可，不显示那一项
    #[gpui_kit::test]
    fn about_page_shows_the_app_and_its_links(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::About.nav_id(), cx);
            window.render_frame(cx);
            for id in [
                "about-copy-version",
                "about-website",
                "about-changelog",
                "about-feedback",
                "about-license",
                "about-source",
                "about-copyright",
            ] {
                assert!(window.try_find(id).is_some(), "{id}");
            }
            assert!(window.try_find("about-third-party").is_none(), "开发版没有");
            assert!(window.try_find("about-portable").is_none(), "不是便携版");
            window.click("about-copy-version", cx);
        })
        .unwrap();
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        assert!(copied.starts_with(&format!("Termlet {}\n", termlet_core::VERSION)));
    }

    // “打开数据目录”走系统的文件管理器（open_with_system），不走 open_url（macOS 上 open_url 传本地路径会报 -50）
    #[gpui_kit::test]
    fn open_data_dir_uses_system_opener(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        let expected = cx.update(|cx| {
            cx.set_global(crate::OpenedPaths::default());
            crate::AppState::global(cx).data_dir.root().to_path_buf()
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::About.nav_id(), cx);
            window.render_frame(cx);
            window.click("settings-open-data-dir", cx);
        })
        .unwrap();
        assert_eq!(cx.opened_url(), None, "不能把本地目录当成网址交给 open_url");
        let opened = cx.read(|cx| cx.global::<crate::OpenedPaths>().0.borrow().clone());
        assert_eq!(opened, vec![expected]);
    }

    // 立即执行的操作（复制版本信息）的结果写在设置底部保存条左边的提示行里、靠近做操作的地方，不弹出通知；
    // 换到别的分类后清掉
    #[gpui_kit::test]
    fn results_show_in_the_save_bar(cx: &mut TestAppContext) {
        use crate::notify::{Notice, shown};
        use gpui_kit::component::WindowExt as _;
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::About.nav_id(), cx);
            window.render_frame(cx);
            let toasts = window.notifications(cx).len();
            assert!(window.try_find("dialog-notice").is_none());
            window.click("about-copy-version", cx);
            window.render_frame(cx);
            assert_eq!(
                shown(window, cx),
                Some(Notice::success(crate::t!("settings.about.version_copied")))
            );
            assert_eq!(window.notifications(cx).len(), toasts, "不弹出通知");
            let tab = window.find("settings-tab").bounds();
            let page = window.find("settings-page").bounds();
            let notice = window.find("dialog-notice").bounds();
            let discard = window.find("settings-discard").bounds();
            assert!(
                notice.left() >= tab.left()
                    && notice.right() <= discard.left()
                    && notice.top() >= page.bottom()
                    && notice.bottom() <= tab.bottom(),
                "在设置底部、按钮的左边：{notice:?} / {tab:?}"
            );

            window.click(Page::General.nav_id(), cx);
            window.render_frame(cx);
            assert_eq!(shown(window, cx), None);
            assert!(window.try_find("dialog-notice").is_none());
        })
        .unwrap();
    }

    // 换分类时内容回到顶上：在“终端”页滚到下面后换到“通用”，“通用”不沿用滚动位置（实测时因此误点了勾选框）
    #[gpui_kit::test]
    fn switching_pages_scrolls_back_to_the_top(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::Terminal.nav_id(), cx);
            window.render_frame(cx);
            let top = window.find("settings-font-size").bounds().top();
            window.scroll(
                "settings-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-400.),
                )),
                cx,
            );
            window.render_frame(cx);
            let scrolled = window.find("settings-font-size").bounds().top();
            assert!(scrolled < top, "“终端”页滚动了：{top:?} → {scrolled:?}");

            window.click(Page::General.nav_id(), cx);
            window.render_frame(cx);
            window.click(Page::Terminal.nav_id(), cx);
            window.render_frame(cx);
            assert_eq!(window.find("settings-font-size").bounds().top(), top);
        })
        .unwrap();
    }

    // 便携版：“关于”页的版本旁注明便携版，数据目录下说明数据在程序旁边；复制的版本信息也注明
    #[gpui_kit::test]
    fn about_page_marks_the_portable_version(cx: &mut TestAppContext) {
        let handle = crate::testkit::open_portable_workspace(cx);
        set_language(Language::ZhCn);
        // 第一次打开时选了“只在这台电脑上使用”
        cx.update(|cx| {
            crate::app_state::AppState::store(cx)
                .choose_vault_keyring()
                .unwrap()
        });
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::About.nav_id(), cx);
            window.render_frame(cx);
            assert!(window.try_find("about-portable").is_some());
            window.click("about-copy-version", cx);
        })
        .unwrap();
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        assert!(copied.starts_with(&format!("Termlet {} (portable)\n", termlet_core::VERSION)));
    }

    // “终端”页的光标样式与光标闪烁：默认方块、不闪烁；选竖线、勾上闪烁后保存进（会同步的）终端设置
    #[gpui_kit::test]
    fn cursor_style_and_blink_are_saved(cx: &mut TestAppContext) {
        use termlet_core::model::CursorShape;
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        let terminal = |cx: &mut TestAppContext| {
            cx.update(|cx| crate::app_state::AppState::store(cx).settings().terminal)
        };
        let before = terminal(cx);
        assert_eq!(
            (before.cursor_shape, before.cursor_blink),
            (CursorShape::Block, false)
        );
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::Terminal.nav_id(), cx);
            window.render_frame(cx);
            window.within("settings-cursor-shape").click(1usize, cx);
            window.click("settings-cursor-blink", cx);
            window.render_frame(cx);
            window.click("settings-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let after = terminal(cx);
        assert_eq!(
            (after.cursor_shape, after.cursor_blink),
            (CursorShape::Bar, true)
        );
    }

    // “终端”页的状态条样式：默认完整；选精简后保存进（会同步的）终端设置，与在状态条上右键改的是同一项
    #[gpui_kit::test]
    fn monitor_bar_style_is_saved(cx: &mut TestAppContext) {
        use termlet_core::model::MonitorBar;
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        let style = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                crate::app_state::AppState::store(cx)
                    .settings()
                    .terminal
                    .monitor_bar
            })
        };
        assert_eq!(style(cx), MonitorBar::Full);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::Terminal.nav_id(), cx);
            window.render_frame(cx);
            // 在默认收起的“状态条与通知”中：滚到下面展开它，再往下滚才看得到
            let down = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                window.scroll(
                    "settings-page",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(-600.),
                    )),
                    cx,
                );
                window.render_frame(cx);
            };
            down(window, cx);
            assert!(
                window.try_find("settings-monitor-bar").is_none(),
                "默认收起"
            );
            window.click("settings-fold-status-bar", cx);
            window.render_frame(cx);
            down(window, cx);
            window.within("settings-monitor-bar").click(1usize, cx);
            window.render_frame(cx);
            window.click("settings-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(style(cx), MonitorBar::Compact);
    }

    // “通用”页的界面大小：选 150% 保存进本机设置（不同步），保存后界面立即放大；再打开设置时选中的是它
    #[gpui_kit::test]
    fn ui_scale_is_saved_locally_and_applied(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        let open_form = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, cx| {
                cx.new(|cx| super::SettingsForm::new(Page::General, window, cx))
            })
            .unwrap()
        };
        let form = open_form(cx);
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| {
                form.ui_scale
                    .update(cx, |state, cx| state.set_selected_value(&150, window, cx));
                assert!(form.save(window, cx));
            })
        })
        .unwrap();
        cx.run_until_parked();
        let store = cx.update(|cx| crate::app_state::AppState::store(cx));
        assert_eq!(store.local_settings().window.ui_scale, 150);
        assert_eq!(store.settings(), Default::default(), "会同步的设置没有变");
        let rem = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.rem_size()
            })
            .unwrap();
        assert_eq!(rem, gpui_kit::px(24.));
        let reopened = open_form(cx);
        assert_eq!(
            cx.update(|cx| super::chosen(&reopened.read(cx).ui_scale, cx)),
            Some(150)
        );
    }

    // “通用”页的“在编辑器中打开远程目录”与任务栏进度：保存进本机设置（不同步）；任务栏进度的开关只在 Windows、macOS 上有
    #[gpui_kit::test]
    fn remote_editor_and_taskbar_progress_are_saved_locally(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        let form = cx
            .update_window(handle, |_, window, cx| {
                cx.new(|cx| super::SettingsForm::new(Page::General, window, cx))
            })
            .unwrap();
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| {
                form.remote_editor.update(cx, |state, cx| {
                    state.set_selected_value(
                        &termlet_core::model::RemoteEditorSetting::Zed,
                        window,
                        cx,
                    )
                });
                form.local.window.taskbar_progress = false;
                assert!(form.save(window, cx));
            })
        })
        .unwrap();
        let store = cx.update(|cx| crate::app_state::AppState::store(cx));
        let window_settings = store.local_settings().window;
        assert_eq!(
            window_settings.remote_editor,
            termlet_core::model::RemoteEditorSetting::Zed
        );
        assert!(!window_settings.taskbar_progress);
        assert_eq!(store.settings(), Default::default(), "会同步的设置没有变");
        let reopened = cx
            .update_window(handle, |_, window, cx| {
                cx.new(|cx| super::SettingsForm::new(Page::General, window, cx))
            })
            .unwrap();
        assert_eq!(
            cx.update(|cx| super::chosen(&reopened.read(cx).remote_editor, cx)),
            Some(termlet_core::model::RemoteEditorSetting::Zed)
        );
        assert!(crate::taskbar::supported(
            gpui_kit::OperatingSystem::Windows
        ));
        assert!(crate::taskbar::supported(gpui_kit::OperatingSystem::Mac));
        assert!(crate::taskbar::supported(gpui_kit::OperatingSystem::Linux));
        assert!(!crate::taskbar::supported(
            gpui_kit::OperatingSystem::FreeBsd
        ));
    }

    // 界面放大到 150% 时，设置的导航放得下分页名，“通用”页的下拉框都在页面之内（不横向溢出）
    #[gpui_kit::test]
    fn general_page_fits_at_150_percent(cx: &mut TestAppContext) {
        let handle = crate::testkit::open_workspace_sized(
            cx,
            gpui_kit::size(gpui_kit::px(1600.), gpui_kit::px(900.)),
        );
        set_language(Language::En);
        cx.update(|cx| {
            crate::app_state::AppState::store(cx)
                .update_local_settings(|s| s.window.ui_scale = 150)
                .unwrap()
        });
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.rem_size(), gpui_kit::px(24.));
            window.click("open-settings", cx);
            window.render_frame(cx);
            let items = Page::ALL.map(|page| (page.nav_id(), page.title()));
            assert_nav_labels_fit(window, items, "设置（150%）");
            let page = window.find("settings-page").bounds();
            for id in [
                "settings-language",
                "settings-theme",
                "settings-icons",
                "settings-ui-scale",
                "settings-remote-editor",
            ] {
                let bounds = window.find(id).bounds();
                assert!(
                    bounds.left() >= page.left() && bounds.right() <= page.right(),
                    "{id} 超出了页面：{bounds:?}，页面 {page:?}"
                );
            }
        })
        .unwrap();
        set_language(Language::ZhCn);
    }

    // 底部保存条安静态与导航蓝点：无修改时保存按钮禁用、不亮蓝点；修改多页后两页同时亮蓝点，保存后恢复安静
    #[gpui_kit::test]
    fn calm_save_bar_and_nav_dirty_dots_follow_changes(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("settings-save").disabled(),
                Some(true),
                "无修改时保存按钮禁用"
            );
            assert!(window.try_find("settings-unsaved").is_none());
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::General.nav_id()))
                    .is_none()
            );

            window.within("settings-icons").click(1usize, cx);
            window.render_frame(cx);
            assert_ne!(window.find("settings-save").disabled(), Some(true));
            assert!(window.try_find("settings-unsaved").is_some());
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::General.nav_id()))
                    .is_some()
            );

            window.click(Page::Terminal.nav_id(), cx);
            window.render_frame(cx);
            window.click("settings-cursor-blink", cx);
            window.render_frame(cx);
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::General.nav_id()))
                    .is_some()
            );
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::Terminal.nav_id()))
                    .is_some()
            );

            window.click("settings-save", cx);
            window.render_frame(cx);
            assert_eq!(window.find("settings-save").disabled(), Some(true));
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::General.nav_id()))
                    .is_none()
            );
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::Terminal.nav_id()))
                    .is_none()
            );
        })
        .unwrap();
    }

    // “按主机折叠 Tab”仅在左侧 Tab 模式下可用，顶部 Tab 时禁用且不能点开
    #[gpui_kit::test]
    fn group_tabs_by_host_disabled_when_tabs_on_top(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.scroll(
                "settings-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-300.),
                )),
                cx,
            );
            window.render_frame(cx);
            assert_eq!(
                window.find("settings-group-tabs-by-host").disabled(),
                Some(true),
                "顶部 Tab 时按主机折叠应禁用"
            );
            window.within("settings-tab-position").click(1usize, cx);
            window.render_frame(cx);
            assert_ne!(
                window.find("settings-group-tabs-by-host").disabled(),
                Some(true),
                "切到左侧 Tab 后启用"
            );
        })
        .unwrap();
    }

    // “恢复本页默认”按需出现，且只恢复当前分类的草稿、不影响其他分类，并可放弃修改
    #[gpui_kit::test]
    fn reset_page_only_resets_current_category_draft(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("settings-reset-page").is_none(),
                "当前页已是默认时不显示恢复按钮"
            );

            // 改通用页与终端页各一项
            window.within("settings-icons").click(1usize, cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-reset-page").is_some());

            window.click(Page::Terminal.nav_id(), cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-reset-page").is_none());
            window.click("settings-cursor-blink", cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-reset-page").is_some());

            // 仅恢复终端页默认：通用页蓝点仍在，终端页回到默认
            window.click("settings-reset-page", cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-reset-page").is_none());
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::Terminal.nav_id()))
                    .is_none()
            );
            assert!(
                window
                    .try_find(format!("{}-dirty", Page::General.nav_id()))
                    .is_some()
            );
        })
        .unwrap();
    }

    // “配色与高亮”页标题栏同样有“用户指南 ↗”入口
    #[gpui_kit::test]
    fn colors_page_shows_guide_link(cx: &mut TestAppContext) {
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::Colors.nav_id(), cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-guide").is_some());
        })
        .unwrap();
    }

    // P2-2：环境变量禁用使用统计时，“恢复本页默认”不把被锁定的统计偏好计入差异，也不得改写已保存的偏好
    #[gpui_kit::test]
    fn privacy_reset_preserves_env_locked_usage_preference(cx: &mut TestAppContext) {
        use std::sync::Arc;
        use termlet_core::model::LogLevel;
        use termlet_core::usage::{
            DO_NOT_TRACK_ENV, FeatureLog, ReporterOptions, Route, UsageReporter,
        };

        use crate::app_state::AppState;

        for initial_enabled in [false, true] {
            let handle = open_workspace(cx);
            set_language(Language::ZhCn);
            cx.update(|cx| {
                AppState::store(cx)
                    .update_local_settings(|s| {
                        s.usage.enabled = initial_enabled;
                        s.logs.level = LogLevel::Normal;
                    })
                    .unwrap();
                let reporter = UsageReporter::with(ReporterOptions {
                    state_file: AppState::global(cx).data_dir.usage_state(),
                    route: Route::EnvOff(DO_NOT_TRACK_ENV),
                    remote: None,
                    builtin: termlet_core::usage::USAGE_URL.parse().unwrap(),
                    features: Arc::new(FeatureLog::default()),
                    skill_installed: || false,
                    crashes: None,
                    install: None,
                });
                crate::usage_ui::install_with(
                    crate::usage_ui::Setup {
                        reporter,
                        follow_activity: false,
                    },
                    cx,
                );
            });

            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("open-settings", cx);
                window.render_frame(cx);
                window.click(Page::Privacy.nav_id(), cx);
                window.render_frame(cx);
                // 仅有受环境变量锁定的 usage 与默认不同时，不提示“恢复本页默认”
                assert!(
                    window.try_find("settings-reset-page").is_none(),
                    "initial={initial_enabled}: 受控字段不应触发恢复本页默认"
                );
            })
            .unwrap();

            // 修改同页另一个不受控选项（日志级别）→ 出现“恢复本页默认”→ 点击恢复并保存 → 原统计偏好保持不变
            cx.update(|cx| {
                AppState::store(cx)
                    .update_local_settings(|s| s.logs.level = LogLevel::Detailed)
                    .unwrap();
            });
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("settings-reset-page").is_some());
                window.click("settings-reset-page", cx);
                window.render_frame(cx);
                assert!(window.try_find("settings-reset-page").is_none());
                window.click("settings-save", cx);
                window.render_frame(cx);
            })
            .unwrap();
            let saved = cx.update(|cx| AppState::store(cx).local_settings());
            assert_eq!(saved.logs.level, LogLevel::Normal, "日志级别已恢复默认");
            assert_eq!(
                saved.usage.enabled, initial_enabled,
                "环境变量锁定时恢复默认不得改写原统计偏好"
            );
        }

        // 无环境变量锁定时，原偏好为关应正常显示“恢复本页默认”并恢复为默认开启
        let handle = open_workspace(cx);
        set_language(Language::ZhCn);
        cx.update(|cx| {
            AppState::store(cx)
                .update_local_settings(|s| s.usage.enabled = false)
                .unwrap();
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("open-settings", cx);
            window.render_frame(cx);
            window.click(Page::Privacy.nav_id(), cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-reset-page").is_some());
            window.click("settings-reset-page", cx);
            window.render_frame(cx);
            window.click("settings-save", cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert!(cx.update(|cx| AppState::store(cx).local_settings().usage.enabled));
    }
}
