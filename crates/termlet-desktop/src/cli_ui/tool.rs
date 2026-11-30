//! 「AI 与自动化」页的“termlet 命令”：命令行工具的位置、是否已在当前用户的 PATH 中，以及加入、移出 PATH
//! （立即执行，只在 Windows 上由 Termlet 修改；其他平台给出手动链接的命令）。开发构建中命令行工具在程序旁边时
//! 给出它的路径、不改 PATH，没有时只作说明；
//! 便携版不修改 PATH，只说明用完整路径运行。Linux 上按安装方式说明（[`linux_install`]）：deb、rpm 已装好
//! `/usr/bin/termlet`；AppImage 显示 AppImage 文件本身（链接为 termlet 即为命令行工具），不显示每次都变的挂载点；
//! tar.gz 等给出手动链接的命令。

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, TestSupportExt as _,
    Window, div, prelude::FluentBuilder as _, rems,
};
use termlet_core::userpath;

use super::CliEnv;
use super::http::{LABEL_WIDTH, row};
use crate::app_state::AppState;
use crate::install_kind::{LinuxInstall, SYSTEM_CLI, linux_install};
use crate::notify::{self, Notice};
use crate::prose::prose;
use crate::settings::section::{self, Tone};
use crate::t;

/// 示例命令。
const EXAMPLES: &str = "termlet ls
termlet exec web \"df -h && uptime\"
echo 'cd /srv && ls' | termlet exec web --stdin
termlet upload web ./app.tar.gz /tmp/
termlet download web /var/log/nginx/error.log .";

/// PATH 的状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PathState {
    /// 开发构建：应用程序旁边没有命令行工具
    Missing,
    /// 开发构建：命令行工具在应用程序旁边（不改 PATH）
    DevBuild,
    /// 这个平台不能由 Termlet 修改 PATH
    Unsupported,
    /// 便携版：不修改 PATH
    Portable,
    /// Linux 的 deb、rpm：已是系统命令 `/usr/bin/termlet`
    SystemCommand,
    /// Linux 的 AppImage：链接为 termlet 即可
    AppImage,
    Checking,
    InPath(bool),
    /// 读取 PATH 失败（系统的报错）
    Failed(String),
}

pub(super) struct ToolSection {
    /// 命令行工具的完整路径与所在的目录；读不到应用程序的路径时为 `None`
    paths: Option<(PathBuf, PathBuf)>,
    pub(super) state: PathState,
    busy: bool,
    _task: Option<Task<()>>,
}

impl ToolSection {
    /// 正在修改 PATH。
    pub(super) fn is_busy(&self) -> bool {
        self.busy
    }

    pub(super) fn new(env: &CliEnv, cx: &mut Context<Self>) -> Self {
        let paths = env
            .exe
            .as_deref()
            .map(|exe| (userpath::cli_path(exe), userpath::cli_dir(exe)));
        let exists = paths.as_ref().is_some_and(|(path, _)| path.is_file());
        let linux = env.exe.as_deref().and_then(|exe| {
            linux_install(exe, env.system_link.as_deref(), env.appimage.as_deref())
        });
        let mut this = Self {
            paths,
            state: PathState::Missing,
            busy: false,
            _task: None,
        };
        let dev = if exists {
            None
        } else {
            env.exe.as_deref().and_then(super::dev_cli)
        };
        if let Some(dev) = dev {
            let dir = dev.parent().map(Path::to_path_buf).unwrap_or_default();
            this.paths = Some((dev, dir));
            this.state = PathState::DevBuild;
        } else if exists && env.portable {
            this.state = PathState::Portable;
        } else if let Some(linux) = linux {
            // 显示的是用户要用的那个文件：系统命令，或 AppImage 文件本身
            let shown = match linux {
                LinuxInstall::System => {
                    this.state = PathState::SystemCommand;
                    PathBuf::from(SYSTEM_CLI)
                }
                LinuxInstall::AppImage(image) => {
                    this.state = PathState::AppImage;
                    image
                }
            };
            let dir = shown.parent().map(Path::to_path_buf).unwrap_or_default();
            this.paths = Some((shown, dir));
        } else if exists && userpath::supported() {
            this.state = PathState::Checking;
            this.check(cx);
        } else if exists {
            this.state = PathState::Unsupported;
        }
        this
    }

    /// 显示的路径（测试用）。
    #[cfg(test)]
    pub(super) fn shown_path(&self) -> Option<&Path> {
        self.paths.as_ref().map(|(path, _)| path.as_path())
    }

    /// 在后台读取 PATH（Windows 注册表）。
    fn check(&mut self, cx: &mut Context<Self>) {
        let Some((_, dir)) = self.paths.clone() else {
            return;
        };
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { userpath::contains(&dir) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(contains) => PathState::InPath(contains),
                    Err(e) => PathState::Failed(e.to_string()),
                };
                cx.notify();
            });
        }));
    }

    /// 加入或移出 PATH，并记下（或删除）由 Termlet 加入的目录：重装换了位置时据此跟随。
    fn change(&mut self, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, dir)) = self.paths.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        tracing::info!(add, dir = %dir.display(), "命令行工具：修改 PATH");
        let record = AppState::global(cx).data_dir.cli_path_record();
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if add {
                        userpath::add(&dir)?;
                    } else {
                        userpath::remove(&dir)?;
                    }
                    if let Err(e) = userpath::record(&record, add.then_some(dir.as_path())) {
                        tracing::warn!("记录 PATH 中的命令行工具目录失败：{e}");
                    }
                    userpath::contains(&dir)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                let notice = match result {
                    Ok(contains) => {
                        tracing::info!(add, in_path = contains, "命令行工具：已修改 PATH");
                        this.state = PathState::InPath(contains);
                        Notice::success(if add {
                            t!("cli_ui.tool.added")
                        } else {
                            t!("cli_ui.tool.removed")
                        })
                    }
                    Err(e) => {
                        tracing::warn!("修改 PATH 失败：{e}");
                        Notice::error(t!("cli_ui.tool.change_failed", error = e.to_string()))
                    }
                };
                notify::show(notice, window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn render_path(&self, path: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let copied = path.to_string();
        h_flex()
            .gap_2()
            .child(
                div()
                    .id("cli-tool-path")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .truncate()
                    .child(path.to_string()),
            )
            .child(
                Button::new("cli-tool-copy-path")
                    .ghost()
                    .small()
                    .icon(IconName::Copy)
                    .tooltip(t!("cli_ui.tool.copy_path"))
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        notify::show(Notice::success(t!("cli_ui.tool.path_copied")), window, cx);
                    }),
            )
    }

    /// 一段代码（示例、手动链接的命令）。
    fn code(text: String, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .bg(theme.muted)
            .text_xs()
            .font_family(theme.mono_font_family.clone())
            .children(text.lines().map(|line| div().child(line.to_string())))
    }

    /// PATH 的状态：能由 Termlet 修改时是一行（状态与行尾的按钮），其余是一句说明（有时带一条手动链接的命令）。
    fn render_state(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let note = |id: &'static str, text: SharedString, cx: &App| {
            div()
                .id(id)
                .test_support()
                .child(section::hint(text, cx))
                .into_any_element()
        };
        match &self.state {
            PathState::Missing => div().into_any_element(),
            PathState::Checking => note("cli-tool-checking", t!("cli_ui.tool.checking"), cx),
            PathState::Failed(error) => div()
                .text_xs()
                .text_color(cx.theme().danger)
                .child(prose(t!("cli_ui.tool.check_failed", error = error.clone())))
                .into_any_element(),
            PathState::DevBuild => {
                note("cli-tool-dev-found", t!("cli_ui.tool.dev_build_found"), cx)
            }
            PathState::Portable => note("cli-tool-portable", t!("cli_ui.tool.portable_note"), cx),
            PathState::SystemCommand => {
                note("cli-tool-system", t!("cli_ui.tool.system_command_note"), cx)
            }
            PathState::AppImage => v_flex()
                .id("cli-tool-appimage")
                .test_support()
                .gap_1()
                .child(section::hint(t!("cli_ui.tool.appimage_note"), cx))
                .child(Self::code(
                    format!("ln -s \"{path}\" ~/.local/bin/termlet"),
                    cx,
                ))
                .into_any_element(),
            PathState::Unsupported => v_flex()
                .gap_1()
                .child(section::hint(t!("cli_ui.tool.manual"), cx))
                .child(Self::code(
                    format!("sudo ln -sf \"{path}\" /usr/local/bin/termlet"),
                    cx,
                ))
                .into_any_element(),
            PathState::InPath(contains) => {
                let contains = *contains;
                row(
                    t!("cli_ui.tool.path_row"),
                    muted,
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .id("cli-tool-path-state")
                                .test_support()
                                .flex_1()
                                .min_w_0()
                                .child(section::status(
                                    Tone::Neutral,
                                    if contains {
                                        t!("cli_ui.tool.in_path")
                                    } else {
                                        t!("cli_ui.tool.not_in_path")
                                    },
                                    cx,
                                )),
                        )
                        .child(
                            Button::new("cli-tool-path-toggle")
                                .outline()
                                .small()
                                .label(if contains {
                                    t!("cli_ui.tool.remove")
                                } else {
                                    t!("cli_ui.tool.add")
                                })
                                .loading(self.busy)
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.change(!contains, window, cx)
                                })),
                        ),
                )
                .into_any_element()
            }
        }
    }
}

impl Render for ToolSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let path: Option<SharedString> = match (&self.state, &self.paths) {
            (PathState::Missing, _) | (_, None) => None,
            (_, Some((path, _))) => Some(path.display().to_string().into()),
        };
        // 与 MCP 的各行共用一条标签列：路径、PATH、示例
        v_flex()
            .gap_2()
            .map(|this| match &path {
                None => this.child(
                    div()
                        .id("cli-tool-dev-build")
                        .test_support()
                        .child(section::hint(t!("cli_ui.tool.dev_build"), cx)),
                ),
                Some(path) => this
                    .child(row(
                        t!("cli_ui.tool.location"),
                        muted,
                        self.render_path(path, cx),
                    ))
                    .child(self.render_state(path, cx)),
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        div()
                            .w(rems(LABEL_WIDTH))
                            .flex_none()
                            .pt_1()
                            .text_sm()
                            .text_color(muted)
                            .child(t!("cli_ui.tool.examples")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Self::code(EXAMPLES.into(), cx)),
                    ),
            )
    }
}
