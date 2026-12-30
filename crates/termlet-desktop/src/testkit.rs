//! 单元测试共用的辅助：打开主窗口、展开主机树、轮询等待后台的操作、用完删掉的临时目录、真实 sshd 的测试容器、
//! 检查导航的分页名放不放得下、右键菜单（含一层子菜单）中按名称找项、点项、拖动中途停住。
//!
//! 集成测试（`tests/ui.rs`）用不了只在 `cfg(test)` 中编译的库代码，那里另有自己的一份 `wait_until`、`test_server`。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::test::{ScopedWindow, TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, ElementId, Entity, MouseButton, Pixels, Point,
    Render, SharedString, Task, TestAppContext, Window, WindowBounds, WindowOptions, point, px,
    rems, size,
};

use crate::app_state::AppState;

/// 取出已经跑完的异步任务的结果（测试里先 `run_until_parked()`）。
pub(crate) fn ready<T: 'static>(task: Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("异步任务尚未完成，请先调用 run_until_parked()"),
    }
}

/// 打开测试窗口并驱动到建好返回（gpui-kit 0.13 起 `gpui_kit::open_window` 返回异步 `Task`）。
pub(crate) fn open_window<V: Render>(
    cx: &mut TestAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> gpui_kit::Result<(AnyWindowHandle, Entity<V>)> {
    let task = cx.update(|cx| gpui_kit::open_window(options, cx, build));
    cx.run_until_parked();
    ready(task)
}

/// 打开主窗口（1024 × 640，内存中的数据；关掉动画，免得点击时元素还在移动）。
pub(crate) fn open_workspace(cx: &mut TestAppContext) -> AnyWindowHandle {
    open_workspace_with(cx, AppState::install_in_memory)
}

/// 像便携版那样打开主窗口：数据目录标为便携版，保险库还没有选保管方式（界面上是保险库关卡）。
pub(crate) fn open_portable_workspace(cx: &mut TestAppContext) -> AnyWindowHandle {
    open_workspace_with(cx, AppState::install_in_memory_portable)
}

/// 用 `install` 装好应用状态后打开主窗口（例如保险库等着输入主密码时）。
pub(crate) fn open_workspace_with(
    cx: &mut TestAppContext,
    install: impl FnOnce(&mut App),
) -> AnyWindowHandle {
    open_workspace_sized_with(cx, install, size(px(1024.), px(640.)))
}

/// 按指定的大小打开主窗口（内存中的数据）。
pub(crate) fn open_workspace_sized(
    cx: &mut TestAppContext,
    window_size: gpui_kit::Size<gpui_kit::Pixels>,
) -> AnyWindowHandle {
    open_workspace_sized_with(cx, AppState::install_in_memory, window_size)
}

fn open_workspace_sized_with(
    cx: &mut TestAppContext,
    install: impl FnOnce(&mut App),
    window_size: gpui_kit::Size<gpui_kit::Pixels>,
) -> AnyWindowHandle {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    cx.update(install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (handle, _) = open_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                window_size,
            ))),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| crate::Workspace::new(window, cx)),
    )
    .expect("打开测试窗口");
    handle
}

/// 主机树的分组与节默认全部折叠：展开“主机”一节与现有的全部分组（测试要点到其中的主机时用）。
pub(crate) fn expand_host_tree(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let groups: Vec<String> = AppState::store(cx)
            .list::<termlet_core::model::Group>()
            .into_iter()
            .map(|g| g.id.as_str().to_string())
            .collect();
        AppState::ui(cx).update(cx, |ui, cx| {
            ui.update(
                |state| {
                    state
                        .expanded_groups
                        .insert(crate::sidebar::rows::HOSTS_SECTION.to_string());
                    state.expanded_groups.extend(groups);
                },
                cx,
            )
        });
    });
    cx.run_until_parked();
}

/// 对话框左侧导航（设置、主机对话框）的每一项都放得下分页名：按这个窗口的文字系统量分页名（`items` 为导航项的
/// 元素 ID 与分页名），加上侧边菜单项（gpui-kit 的 `SidebarMenuItem`）左右的内边距（各 0.5rem）、图标（与文字
/// 同大，0.875rem）与间距（0.5rem）。
pub(crate) fn assert_nav_labels_fit(
    window: &Window,
    items: impl IntoIterator<Item = (SharedString, SharedString)>,
    what: &str,
) {
    let rem = window.rem_size();
    let font_size = rems(0.875).to_pixels(rem);
    let chrome = rems(2.375).to_pixels(rem);
    for (id, label) in items {
        let width = window.find(id).bounds().size.width;
        let run = window.text_style().to_run(label.len());
        let text = window
            .text_system()
            .shape_line(label.clone(), font_size, &[run], None)
            .width;
        assert!(
            text + chrome <= width + px(0.5),
            "{what}：“{label}”要 {:?}，导航项只有 {width:?}",
            text + chrome
        );
    }
}

/// 轮询到 `ready` 为真：核心运行时上的操作（SFTP、同步、读写文件……）`run_until_parked` 不等它，
/// 反复让出时间；超过 60 秒失败。
pub(crate) fn poll_until(
    cx: &mut TestAppContext,
    what: &str,
    mut ready: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        cx.run_until_parked();
        if ready(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "等待超时：{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 同 [`poll_until`]，每次先渲染窗口再检查（界面上的元素渲染后才更新）。
pub(crate) fn wait_until(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window, &mut App) -> bool,
) {
    poll_until(cx, what, |cx| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            ready(window, cx)
        })
        .unwrap()
    });
}

/// 删除测试建的、在其中开过本地终端的目录：先结束 `workspace` 中各终端的 shell（Windows 上删不掉进程的当前目录），
/// 再经 [`remove_test_dir`] 删。
pub(crate) fn remove_shell_dir(
    cx: &mut TestAppContext,
    workspace: &gpui_kit::Entity<crate::workspace::Workspace>,
    dir: &Path,
) {
    cx.update(|cx| {
        for panel in workspace.read(cx).live_terminals() {
            panel.read(cx).end_session(cx);
        }
    });
    remove_test_dir(dir);
}

/// 删除测试建的目录。Windows 上一时删不掉的重试（结束了还没退出的进程的当前目录、别的进程开着的文件，如杀毒软件
/// 扫描刚写的文件）；10 秒还删不掉就让测试失败，免得在临时目录里越积越多。测试已经失败时只尽力删。
pub(crate) fn remove_test_dir(dir: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            // 测试已经失败（正在展开）时不再 panic，那会直接中止进程
            Err(_) if Instant::now() >= deadline && std::thread::panicking() => return,
            Err(e) if Instant::now() >= deadline => panic!("删不掉 {}：{e}", dir.display()),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// 测试用的临时目录（系统临时目录下的 `<prefix>-<随机>`），丢弃时经 [`remove_test_dir`] 删掉，测试中途失败也删。
pub(crate) struct TestDir(PathBuf);

impl TestDir {
    pub(crate) fn new(prefix: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("{prefix}-{}", termlet_core::id::random_token(8)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        remove_test_dir(&self.0);
    }
}

/// 测试容器的 sshd（`TERMLET_TEST_SSH=127.0.0.1:2222`，账号 termlet / termlet-e2e）；没有设置时为 `None`，测试跳过。
pub(crate) fn test_server() -> Option<(String, u16)> {
    let value = std::env::var("TERMLET_TEST_SSH").ok()?;
    let (host, port) = value.rsplit_once(':')?;
    Some((host.to_string(), port.parse().ok()?))
}

/// 弹出着的菜单（`nested` 时是其中打开着的子菜单）里的操作。子菜单画在菜单项之下（gpui-kit 的 `submenu`），两层的
/// 项都以序号为 ID：打开子菜单后在 `submenu` 之内找。
fn in_menu<R>(window: &mut Window, nested: bool, f: impl FnOnce(&mut ScopedWindow<'_>) -> R) -> R {
    if nested {
        f(&mut window.within("submenu"))
    } else {
        f(&mut window.within("popup-menu"))
    }
}

/// 菜单中名称为 `label` 的项的序号（分隔线也占一个序号）。
fn menu_index(menu: &ScopedWindow<'_>, label: &str) -> usize {
    (0..100usize)
        .find(|ix| {
            menu.try_find(*ix)
                .is_some_and(|item| item.label() == Some(label))
        })
        .unwrap_or_else(|| panic!("菜单中没有“{label}”"))
}

/// 右键 `target` 打开菜单；有 `submenu` 时再悬停它打开子菜单。
fn open_menu(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    target: ElementId,
    submenu: Option<&str>,
) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(target, cx);
    })
    .unwrap();
    cx.run_until_parked();
    if let Some(submenu) = submenu {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            in_menu(window, false, |menu| {
                let ix = menu_index(menu, submenu);
                menu.hover(ix, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
    }
}

/// 关掉还开着的菜单（子菜单与菜单各按一次 Esc），返回之前是否开着。
fn close_menus(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let open = !window.find_all("popup-menu").is_empty();
        for _ in 0..2 {
            if window.find_all("popup-menu").is_empty() {
                break;
            }
            window.press("escape", cx);
            window.render_frame(cx);
        }
        open
    })
    .unwrap()
}

/// 右键 `target`，返回菜单（有 `submenu` 时是这个子菜单）中各项的名称（分隔线不算），再关掉菜单。
pub(crate) fn menu_labels_in(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    target: impl Into<ElementId>,
    submenu: Option<&str>,
) -> Vec<String> {
    open_menu(cx, handle, target.into(), submenu);
    let labels = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            in_menu(window, submenu.is_some(), |menu| {
                (0..100usize)
                    .filter_map(|ix| menu.try_find(ix))
                    .filter_map(|item| item.label().map(str::to_string))
                    .collect()
            })
        })
        .unwrap();
    close_menus(cx, handle);
    labels
}

/// 右键 `target`，点菜单（有 `submenu` 时是这个子菜单）中的 `label`；返回这一项是否可用（不可用的点了没有反应，
/// 再按 Esc 关掉菜单）。
pub(crate) fn click_menu_in(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    target: impl Into<ElementId>,
    submenu: Option<&str>,
    label: &str,
) -> bool {
    open_menu(cx, handle, target.into(), submenu);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        in_menu(window, submenu.is_some(), |menu| {
            let ix = menu_index(menu, label);
            menu.click(ix, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    !close_menus(cx, handle)
}

/// 从 `from` 按住左键拖到 `to`，不松开（之后可以检查拖动中的样子、按 Esc，再 `pointer_up`）。第一次移动超过 GPUI 的
/// 拖动阈值时才开始拖动，放在哪里从下一次移动算起，所以先挪一小步。
pub(crate) fn drag_and_hold(
    window: &mut Window,
    from: Point<Pixels>,
    to: Point<Pixels>,
    cx: &mut App,
) {
    window.pointer_move(from, None, cx);
    window.pointer_down(from, MouseButton::Left, cx);
    window.pointer_move(from + point(px(4.), px(0.)), Some(MouseButton::Left), cx);
    window.pointer_move(to, Some(MouseButton::Left), cx);
}
