//! macOS 上 GPUI 没有提供、或者做得不对的几处应用级行为，经 Objective-C 运行时补上（[`appkit`] 与 [`window_retire`]，
//! 只依赖 objc2 及其配套的 block2）；其他系统上这里的函数什么也不做，调用方不用区分系统。
//!
//! - 系统请求退出（程序坞的“退出”、关机、注销、其他程序请它退出）：GPUI 的应用委托没有实现
//!   `applicationShouldTerminate:`，系统发来的退出直接结束。这里在 GPUI 建好委托之前给它的类补上这个方法
//!   （[`install_terminate_hook`]），由 Termlet 决定现在退出还是先确认（[`on_terminate_request`]）。
//! - 窗口菜单：GPUI 只把名为 “Window” 的菜单设为系统的窗口菜单（系统在其中列出打开的窗口、加上平铺等项），
//!   简体、繁體中文界面的“窗口”“視窗”菜单由这里设置（[`set_windows_menu`]）。
//! - 关窗口时被 Touch Bar 观察的视图：带 Touch Bar 的 Mac 上，关窗口时 GPUI 析构无障碍适配层，把内容视图的类换了回去，
//!   AppKit 之后撤销 Touch Bar 对它的 KVO 观察时撤销不了，程序崩溃。Termlet 关窗口的各处先调用 [`window_will_close`]，
//!   由这里记下被观察的视图，把 KVO 需要的类补回去，留到观察撤销再释放（[`install_window_retirement`]）。

#[cfg(target_os = "macos")]
mod appkit;
#[cfg(target_os = "macos")]
mod window_retire;

/// 给 GPUI 的应用委托补上 `applicationShouldTerminate:`。要在创建应用（`gpui_kit::application()`）之前调用：
/// 应用把委托设好之后，系统可能已经记下它有哪些方法。
pub fn install_terminate_hook() {
    #[cfg(target_os = "macos")]
    appkit::install_terminate_hook();
}

/// 系统请求退出时问 `handler`：返回 `true` 现在退出，`false` 取消这次退出（Termlet 确认后自己再退出）。
/// 没有登记、`handler` 正在执行（重入）或出错时现在退出，与没有这个回调时相同。
pub fn on_terminate_request(handler: impl FnMut() -> bool + 'static) {
    #[cfg(target_os = "macos")]
    appkit::on_terminate_request(Box::new(handler));
    #[cfg(not(target_os = "macos"))]
    let _ = handler;
}

/// 监视窗口关闭的通知，被 Touch Bar 观察的视图留到 AppKit 撤销观察再释放（见 [`window_will_close`]）。在创建应用之前
/// 调用。
pub fn install_window_retirement() {
    #[cfg(target_os = "macos")]
    window_retire::install();
}

/// 窗口马上要关了：在 GPUI 移除它（`gpui_kit::Window::remove_window`，或者关闭回调返回“可以关”）之前调用。带 Touch Bar
/// 的 Mac 上，GPUI 移除窗口时析构无障碍适配层，适配层把内容视图的类换了回去，AppKit 之后撤销 Touch Bar 对它的 KVO 观察时
/// 撤销不了，程序崩溃；这里趁视图还完好，记下被观察的视图和它们当时的类，之后把类补回去，留到观察撤销再释放。
/// 其他系统上什么也不做。
pub fn window_will_close(window: &gpui_kit::Window) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY：窗口开着，它的 GPUIView 一直在
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<objc2::runtime::AnyObject>() };
        window_retire::closing(view);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

/// 把菜单栏中第 `index` 个菜单（从应用菜单数起）设为系统的窗口菜单。设置菜单栏（`cx.set_menus`）之后调用。
pub fn set_windows_menu(index: usize) {
    #[cfg(target_os = "macos")]
    appkit::set_windows_menu(index);
    #[cfg(not(target_os = "macos"))]
    let _ = index;
}
