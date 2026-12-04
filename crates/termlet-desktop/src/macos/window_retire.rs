//! 关窗口时被 Touch Bar 观察的视图：把 KVO 需要的类补回去，留到 AppKit 撤销观察再放手。
//!
//! 带 Touch Bar 的 Mac 上，AppKit 的 Touch Bar 跟踪（`NSTouchBarFinder`）用 KVO 观察关键窗口的响应链上的视图（key path
//! `nextResponder`），KVO 靠给被观察的对象换一个类（`NSKVONotifying_…`）来实现。GPUI 的窗口里，内容视图本来是个普通的
//! `NSView`，建窗口时无障碍适配层（accesskit 的 subclassing adapter）就把它的类换成了自己的子类。关窗口时 GPUI 析构适配层
//! （gpui-pre-macos 的 `Drop for MacWindow`），适配层把类换回 `NSView`：类一换回去，登记在原来的类上的观察就再也撤销不了了。
//! AppKit 要到关窗之后的显示周期才撤销 Touch Bar 的观察，一撤销就抛 NSRangeException（“… because it is not registered as
//! an observer”），程序崩溃。只把窗口留着不放手没有用，撤销不了的是登记本身。没有 Touch Bar 的 Mac 上没有这些观察；Touch Bar
//! 闲置变暗之后 AppKit 也不再跟踪，那时关窗口也不出事。
//!
//! 做法：
//! - 窗口马上要关、GPUI 还没动它的视图之前（[`closing`]，Termlet 关窗口的各处调用），记下内容视图的子树里被 KVO 观察的
//!   视图和它们当时用的类，连同窗口一起持有。
//! - 视图还被观察、类却已经不是 KVO 的了，就把记下的类换回去（[`KeptView::put_kvo_class_back`]），登记和类重新对得上，
//!   AppKit 才撤销得了观察。补类有三处，越靠前越早：[`closing`] 往运行循环排的一步（GPUI 紧接着就移除窗口、析构适配层，
//!   这一步排在它后面马上执行）；关闭通知（适配层这时一定析构了）；之后计时器的每一眼。
//! - 之后开一个计时器，每 50 毫秒看一眼（[`reap`]）：观察撤销之后 KVO 把类换回它记的原类，那是适配层的子类，适配层却已经
//!   没了（它的方法直接解包适配层存在关联对象里的状态），换回适配层换成的那个；视图上没有观察了才放手。关窗之后最多看
//!   5 秒（[`MAX_SECONDS`]），还有观察者（不该发生）就不看了，窗口留在列表里，下次关窗口时连同新关的一起看；这样的窗口最多
//!   留 [`MAX_PARKED`] 个，多出来的最老的放手。
//!
//! 记窗口只认 [`closing`]：Termlet 的窗口都是 Termlet 自己关的；系统自己的窗口（菜单、提示之类）发关闭通知时不记，
//! 它们自有 AppKit 照看。
//!
//! 不拿显示周期计时：在 Core Animation 提交的完成回调里排回运行循环的块会马上执行，这样串起来的“每轮看一眼”不到 1 毫秒
//! 就把轮数用完，等不到 AppKit 撤销观察。
//!
//! GPUI 和 Termlet 都不在视图上登记 KVO，内容视图的子树里带着 KVO 的类的视图，只会是 AppKit 的 Touch Bar 跟踪观察的；
//! 窗口自己和标题栏里的视图另有 AppKit 自己的长期观察，不看。都只在主线程上用。

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{class, ffi, msg_send};

/// KVO 给被观察的对象换上的类，名字都带这个前缀
const KVO_CLASS_PREFIX: &[u8] = b"NSKVONotifying_";
/// 隔多久看一眼（秒）
const INTERVAL: f64 = 0.05;
/// 关窗之后最多看多久（秒）
const MAX_SECONDS: f64 = 5.0;
/// 看够 [`MAX_SECONDS`] 秒是这么多眼：计时器一声看一眼
const MAX_TICKS: u32 = (MAX_SECONDS / INTERVAL).round() as u32;
/// 看够了还有观察者的窗口最多留几个
const MAX_PARKED: usize = 8;

// 直接用到的两个系统框架（GPUI 已经链接了它们，这里写明，不靠间接链接）：AppKit 的通知名，Foundation 的运行循环模式
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    /// AppKit 导出的通知名 `NSWindowWillCloseNotification`
    static NSWindowWillCloseNotification: *mut AnyObject;
}
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    /// Foundation 导出的运行循环模式 `NSRunLoopCommonModes`：加在这个模式里的计时器，跟踪鼠标、菜单时也照常走
    static NSRunLoopCommonModes: *mut AnyObject;
}

static INSTALLED: AtomicBool = AtomicBool::new(false);

/// 一个被 KVO 观察的视图，连同记下它的时候它用的类
struct KeptView {
    view: Retained<AnyObject>,
    /// 记下时视图的类：KVO 换上去的通知子类
    kvo: &'static AnyClass,
    /// 后来有人把类换成了别的（适配层析构时换回原样），这是换成的那个：观察撤销之后换回它
    back_to: Option<&'static AnyClass>,
}

struct Kept {
    window: Retained<AnyObject>,
    views: Vec<KeptView>,
    /// 关窗之后看了几眼
    ticks: u32,
}

#[derive(Default)]
struct State {
    /// 按关掉的先后
    kept: Vec<Kept>,
    /// 看一眼用的计时器；没有要看的窗口时为 `None`
    timer: Option<Retained<AnyObject>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// 监视窗口关闭的通知。装一次就够，重复调用什么也不做。
pub(super) fn install() {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    // SAFETY：都是公开的 API。queue 传 nil，块在发出通知的线程（主线程）上同步调用，读的是那个线程的 STATE；观察者对象
    // 由通知中心持有，这里的引用故意不释放，跟进程一起活着
    unsafe {
        let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
        let block = RcBlock::new(|_: NonNull<AnyObject>| closed());
        let observer: Retained<AnyObject> = msg_send![
            &center,
            addObserverForName: NSWindowWillCloseNotification,
            object: Option::<&AnyObject>::None,
            queue: Option::<&AnyObject>::None,
            usingBlock: &*block,
        ];
        std::mem::forget(observer);
    }
}

/// 窗口马上要关了，`view` 是窗口里的一个视图（GPUI 还没动它的视图）：记下它里面被观察的视图，开计时器；再往运行循环
/// 排一步，GPUI 一析构适配层就把 KVO 的类补回去
pub(super) fn closing(view: &AnyObject) {
    // SAFETY：window 是 NSView 的公开方法，窗口开着时有效，不为空
    let window: *mut AnyObject = unsafe { msg_send![view, window] };
    if !window.is_null() {
        // SAFETY：上面判过不为空，窗口开着
        if start_closing(unsafe { &*window }) {
            post(put_kvo_classes_back);
        }
    }
}

/// 窗口开始关：记下它里面还被 KVO 观察的视图，开计时器。返回有没有东西要看
fn start_closing(window: &AnyObject) -> bool {
    // SAFETY：调用 closing 的时候窗口还活着；正在释放的话 retain 返回 None，就不记了
    let Some(window) = (unsafe { Retained::retain(std::ptr::from_ref(window).cast_mut()) }) else {
        return false;
    };
    let views = observed_views(&window);
    let watching = remember(window, views);
    if watching {
        start_timer();
    }
    watching
}

/// 有窗口在关（关闭通知）：适配层这时已经析构，把 KVO 的类补回去，计时器没开着就开。只管钩子记过的窗口
fn closed() {
    put_kvo_classes_back();
    start_timer();
}

/// 把留着的视图的 KVO 类补回去：适配层析构之后、AppKit 撤销观察之前，越早越好
fn put_kvo_classes_back() {
    // 正看着的时候又进来了（重入，借不到）：这一回不补，关闭通知、计时器还会补
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return;
        };
        for view in state.kept.iter_mut().flat_map(|kept| &mut kept.views) {
            view.put_kvo_class_back();
        }
    });
}

/// 记下一个要关的窗口和它里面被观察的视图；已经记过的窗口只补上缺的视图。返回有没有东西要看
fn remember(window: Retained<AnyObject>, views: Vec<KeptView>) -> bool {
    if views.is_empty() {
        return false;
    }
    tracing::debug!(
        count = views.len(),
        "窗口正在关闭：记下被 Touch Bar 观察的视图"
    );
    // 正在看的时候又关了一个窗口（重入，借不到）：不留它，与没有这个修复时一样
    STATE
        .with(|state| {
            let mut state = state.try_borrow_mut().ok()?;
            match state.kept.iter_mut().find(|kept| {
                std::ptr::eq(Retained::as_ptr(&kept.window), Retained::as_ptr(&window))
            }) {
                Some(kept) => {
                    for view in views {
                        if !kept.views.iter().any(|old| {
                            std::ptr::eq(Retained::as_ptr(&old.view), Retained::as_ptr(&view.view))
                        }) {
                            kept.views.push(view);
                        }
                    }
                }
                None => state.kept.push(Kept {
                    window,
                    views,
                    ticks: 0,
                }),
            }
            Some(true)
        })
        .unwrap_or(false)
}

/// 还有要接着看的窗口：把计时器开起来（已经开着就什么都不做）
fn start_timer() {
    STATE.with(|state| {
        let mut state = state.try_borrow_mut().ok()?;
        if !state.kept.is_empty() && state.timer.is_none() {
            state.timer = Some(new_timer());
        }
        Some(())
    });
}

/// 排回运行循环：当前这批事件和任务处理完就执行 `later`，不用等计时器（主线程上就是主运行循环）
fn post(later: impl Fn() + 'static) {
    let block = RcBlock::new(later);
    // SAFETY：NSRunLoop 的公开方法，块由运行循环复制、在这个线程上调用
    unsafe {
        let run_loop: Retained<AnyObject> = msg_send![class!(NSRunLoop), currentRunLoop];
        let _: () = msg_send![&run_loop, performBlock: &*block];
    }
}

/// 计时器：每隔 [`INTERVAL`] 秒看一眼（[`reap`]），加在当前线程的运行循环上，也就是主运行循环
fn new_timer() -> Retained<AnyObject> {
    let block = RcBlock::new(|_: NonNull<AnyObject>| reap());
    // SAFETY：timerWithTimeInterval:repeats:block:、currentRunLoop、addTimer:forMode: 都是公开方法，块由计时器复制。
    // 计时器是 autorelease 的，下面 retain 接住
    unsafe {
        let timer: *mut AnyObject = msg_send![
            class!(NSTimer),
            timerWithTimeInterval: INTERVAL,
            repeats: Bool::YES,
            block: &*block,
        ];
        let run_loop: Retained<AnyObject> = msg_send![class!(NSRunLoop), currentRunLoop];
        let _: () = msg_send![
            &run_loop,
            addTimer: timer,
            forMode: NSRunLoopCommonModes
        ];
        Retained::retain(timer).expect("计时器刚建出来")
    }
}

impl State {
    /// 看一眼，返回还要不要接着看，以及这一轮放掉的窗口：销毁窗口会跑一大段 AppKit 与 GPUI 的代码，交给调用方在借用之外
    /// 释放
    fn reap(&mut self) -> (bool, Vec<Kept>) {
        let mut released = Vec::new();
        let mut kept = Vec::with_capacity(self.kept.len());
        for mut entry in self.kept.drain(..) {
            entry.ticks += 1;
            entry.views.retain_mut(KeptView::settle);
            if entry.views.is_empty() {
                tracing::debug!(
                    ticks = entry.ticks,
                    "关闭的窗口：视图上已经没有观察者，放手"
                );
                released.push(entry);
            } else {
                kept.push(entry);
            }
        }
        self.kept = kept;
        // 看够了还留着的：别越留越多，多出来的最老的放手
        let excess = self
            .kept
            .iter()
            .filter(|entry| entry.ticks >= MAX_TICKS)
            .count()
            .saturating_sub(MAX_PARKED);
        let mut dropped = 0;
        let mut index = 0;
        while dropped < excess && index < self.kept.len() {
            if self.kept[index].ticks >= MAX_TICKS {
                tracing::warn!("关窗后看了 {MAX_SECONDS} 秒，视图上还有观察者，不再保留");
                released.push(self.kept.remove(index));
                dropped += 1;
            } else {
                index += 1;
            }
        }
        let watching = self.kept.iter().any(|entry| entry.ticks < MAX_TICKS);
        (watching, released)
    }
}

impl KeptView {
    /// 还被观察、类却已经不是 KVO 的了（适配层析构时换回了原样，登记还在）：换回记下的那个类，AppKit 才撤销得了观察。
    /// 换成的那个类记下来，观察撤销之后再换回去
    fn put_kvo_class_back(&mut self) {
        // SAFETY：observationInfo 是公开方法；object_getClass 只读。换类安全：KVO 的类是记下的那个类的子类，适配层换成的
        // 类是它的父类，都不带额外的实例变量
        unsafe {
            if !is_observed(&self.view) || has_kvo_class(&self.view) {
                return;
            }
            tracing::debug!("关闭的窗口：视图还被观察，类却被换了回去，换回 KVO 的类");
            self.back_to = Some(class_of(&self.view));
            ffi::object_setClass(Retained::as_ptr(&self.view).cast_mut(), self.kvo);
        }
    }

    /// 看一眼这个视图，返回还要不要接着留它
    fn settle(&mut self) -> bool {
        self.put_kvo_class_back();
        if is_observed(&self.view) {
            return true;
        }
        // KVO 撤销观察时把类换回了它记的原类，那是适配层的子类，适配层却已经没了：换回适配层换成的那个
        if let Some(class) = self.back_to.take() {
            set_class(&self.view, class);
        }
        false
    }
}

/// 计时器响了一声：看一眼；没有要接着看的窗口了就把计时器停掉
fn reap() {
    let (released, timer) = STATE.with(|state| match state.try_borrow_mut() {
        Ok(mut state) => {
            let (watching, released) = state.reap();
            let timer = if watching { None } else { state.timer.take() };
            (released, timer)
        }
        // 正看着的时候又进来了（重入，借不到）：这一回不算，下一声再看
        Err(_) => (Vec::new(), None),
    });
    // 在借用之外放手：销毁窗口会跑一大段 AppKit 与 GPUI 的代码
    drop(released);
    if let Some(timer) = timer {
        // SAFETY：invalidate 是公开方法，在计时器自己的回调里调用也可以
        unsafe {
            let _: () = msg_send![&timer, invalidate];
        }
    }
}

/// 窗口的内容视图的子树里被 KVO 观察的视图
fn observed_views(window: &AnyObject) -> Vec<KeptView> {
    let mut views = Vec::new();
    // SAFETY：contentView 是公开方法；内容视图由窗口持有
    unsafe {
        let content: *mut AnyObject = msg_send![window, contentView];
        if !content.is_null() {
            collect_observed(&*content, &mut views);
        }
    }
    views
}

/// `view` 和它的子视图里被 KVO 观察的视图，先父后子
fn collect_observed(view: &AnyObject, views: &mut Vec<KeptView>) {
    // SAFETY：observationInfo、subviews、count、objectAtIndex: 都是公开方法，子视图由父视图持有，autorelease 的数组在这轮
    // run loop 里有效；object_getClass 只读
    unsafe {
        if is_observed(view) {
            let class = class_of(view);
            if is_kvo_class(class)
                && let Some(retained) = Retained::retain(std::ptr::from_ref(view).cast_mut())
            {
                views.push(KeptView {
                    view: retained,
                    kvo: class,
                    back_to: None,
                });
            }
        }
        let subviews: *mut AnyObject = msg_send![view, subviews];
        if subviews.is_null() {
            return;
        }
        let count: usize = msg_send![subviews, count];
        for index in 0..count {
            let subview: *mut AnyObject = msg_send![subviews, objectAtIndex: index];
            if !subview.is_null() {
                collect_observed(&*subview, views);
            }
        }
    }
}

/// 视图上有没有 KVO 观察者
fn is_observed(view: &AnyObject) -> bool {
    // SAFETY：observationInfo 是公开方法
    let info: *const c_void = unsafe { msg_send![view, observationInfo] };
    !info.is_null()
}

/// 对象现在的类
fn class_of(object: &AnyObject) -> &'static AnyClass {
    // SAFETY：object_getClass 只读，对有效的对象不返回空；类对象跟进程一起活着
    let class = unsafe { ffi::object_getClass(std::ptr::from_ref(object)) };
    // SAFETY：同上，不为空
    unsafe { &*class }
}

/// 对象的类是不是 KVO 换上去的
fn has_kvo_class(object: &AnyObject) -> bool {
    is_kvo_class(class_of(object))
}

fn is_kvo_class(class: &AnyClass) -> bool {
    class.name().to_bytes().starts_with(KVO_CLASS_PREFIX)
}

/// 换对象的类（`class` 不能带额外的实例变量）
fn set_class(object: &AnyObject, class: &'static AnyClass) {
    // SAFETY：调用方保证换上去的类与现在的类布局相同
    unsafe { ffi::object_setClass(std::ptr::from_ref(object).cast_mut(), class) };
}

#[cfg(test)]
mod tests {
    use std::ffi::CStr;
    use std::sync::OnceLock;

    use objc2::encode::{Encode, Encoding};
    use objc2::rc::{Allocated, autoreleasepool};
    use objc2::runtime::AnyClass;

    use super::*;

    // AppKit 只允许在主线程上建窗口，测试进程把测试放在工作线程上跑，所以测试里用真实的视图树（一个视图带一个子视图）
    // 代替“窗口的内容视图”，并冒充无障碍适配层给根视图换一个动态子类，检查时直接对它的根视图调用产品代码里的那套遍历。

    /// NSRect（CGRect）：建视图时当参数
    #[repr(C)]
    struct Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }
    // SAFETY：与 NSRect 的布局、类型编码一致（CGPoint 与 CGSize 各两个 CGFloat）；objc2 在运行时会按方法的签名校验
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
                Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
            ],
        );
    }

    fn object(class: &CStr) -> Retained<AnyObject> {
        // SAFETY：测试用到的类都由 AppKit、Foundation 导出；new 返回 +1 的对象
        unsafe { msg_send![AnyClass::get(class).unwrap(), new] }
    }

    fn view() -> Retained<AnyObject> {
        // SAFETY：alloc、initWithFrame: 是 NSView 的公开方法，返回 +1 的对象
        unsafe {
            let allocated: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
            msg_send![
                allocated,
                initWithFrame: Rect { x: 0.0, y: 0.0, width: 120.0, height: 80.0 }
            ]
        }
    }

    /// 一个视图带一个子视图，返回（它，子视图）
    fn view_with_child() -> (Retained<AnyObject>, Retained<AnyObject>) {
        let (parent, child) = (view(), view());
        // SAFETY：addSubview: 是公开方法，父视图持有子视图
        unsafe {
            let _: () = msg_send![&parent, addSubview: &*child];
        }
        (parent, child)
    }

    fn retain_count(object: &AnyObject) -> usize {
        // SAFETY：公开方法
        unsafe { msg_send![object, retainCount] }
    }

    fn key_path() -> Retained<AnyObject> {
        // SAFETY：公开的类方法，返回 autorelease 的字符串
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c"nextResponder".as_ptr()] }
    }

    /// 让 `observer` 用 KVO 观察 `view` 的 `nextResponder`（Touch Bar 的跟踪观察的就是它）
    fn observe(view: &AnyObject, observer: &AnyObject) {
        // SAFETY：KVO 的公开方法，key path 是 NSString
        unsafe {
            let _: () = msg_send![
                view,
                addObserver: observer,
                forKeyPath: &*key_path(),
                options: 0usize,
                context: std::ptr::null_mut::<c_void>(),
            ];
        }
    }

    fn stop_observing(view: &AnyObject, observer: &AnyObject) {
        // SAFETY：KVO 的公开方法
        unsafe {
            let _: () = msg_send![
                view,
                removeObserver: observer,
                forKeyPath: &*key_path(),
                context: std::ptr::null_mut::<c_void>(),
            ];
        }
    }

    /// 冒充无障碍适配层给内容视图换上的子类：NSView 的一个动态子类，不带额外的实例变量
    fn adapter_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            // SAFETY：不带额外的实例变量；只在这里建、注册一次
            unsafe {
                let class = ffi::objc_allocateClassPair(
                    class!(NSView),
                    c"TermletTestAdapterSubclass".as_ptr(),
                    0,
                );
                assert!(!class.is_null(), "建不出 NSView 的子类");
                ffi::objc_registerClassPair(class);
                &*class
            }
        })
    }

    /// 适配层建窗口时换上自己的类 / 析构时换回原样
    fn adapter_installed(view: &AnyObject) {
        set_class(view, adapter_class());
    }

    fn adapter_dropped(view: &AnyObject) {
        set_class(view, class!(NSView));
    }

    fn same_class(first: &AnyClass, second: &AnyClass) -> bool {
        std::ptr::eq(first, second)
    }

    fn same_object(first: &Retained<AnyObject>, second: &Retained<AnyObject>) -> bool {
        std::ptr::eq(Retained::as_ptr(first), Retained::as_ptr(second))
    }

    fn collect(root: &AnyObject) -> Vec<KeptView> {
        let mut views = Vec::new();
        collect_observed(root, &mut views);
        views
    }

    /// 模拟 Termlet 关窗口的各处记下的那一步（测试里用根视图代替窗口）。在 autorelease 池里做：遍历出来的子视图数组是
    /// autorelease 的，工作线程上没有池的话它留着的引用到不了断言那里
    fn keep(window: &Retained<AnyObject>) -> bool {
        autoreleasepool(|_| remember(window.clone(), collect(window)))
    }

    fn pending() -> usize {
        STATE.with(|state| state.borrow().kept.len())
    }

    fn timer_running() -> bool {
        STATE.with(|state| state.borrow().timer.is_some())
    }

    /// 计时器响了一声（不经过运行循环，测试里自己一声一声地敲），返回还要不要接着看
    fn tick() -> bool {
        autoreleasepool(|_| STATE.with(|state| state.borrow_mut().reap()).0)
    }

    fn reset() {
        STATE.with(|state| *state.borrow_mut() = State::default());
    }

    /// 让这个线程的运行循环跑一会儿（至多 `seconds` 秒，处理了一个输入就返回）
    fn run_loop_a_bit(seconds: f64) {
        // SAFETY：NSRunLoop、NSString、NSDate 的公开方法；runMode:beforeDate: 跑到日期为止
        unsafe {
            let run_loop: Retained<AnyObject> = msg_send![class!(NSRunLoop), currentRunLoop];
            let mode: Retained<AnyObject> = msg_send![class!(NSString), stringWithUTF8String: c"kCFRunLoopDefaultMode".as_ptr()];
            let until: Retained<AnyObject> =
                msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: seconds];
            let _: Bool = msg_send![&run_loop, runMode: &*mode, beforeDate: &*until];
        }
    }

    #[test]
    fn records_observed_views_with_the_class_kvo_gave_them() {
        let (parent, child) = view_with_child();
        let plain = view();
        // SAFETY：addSubview: 是公开方法，父视图持有子视图
        unsafe {
            let _: () = msg_send![&parent, addSubview: &*plain];
        }
        let observer = object(c"NSObject");
        adapter_installed(&parent);
        observe(&parent, &observer);
        observe(&child, &observer);

        let views = collect(&parent);
        assert_eq!(views.len(), 2, "没人观察的视图不记");
        assert!(same_object(&views[0].view, &parent), "先父");
        assert!(same_object(&views[1].view, &child), "后子");
        for kept in &views {
            assert!(same_class(kept.kvo, class_of(&kept.view)), "记下它当时的类");
            assert!(is_kvo_class(kept.kvo));
            assert_eq!(kept.back_to, None);
        }
        assert!(
            same_class(views[0].kvo.superclass().unwrap(), adapter_class()),
            "内容视图的 KVO 类派生自适配层的子类"
        );
        assert!(
            same_class(views[1].kvo.superclass().unwrap(), class!(NSView)),
            "子视图没人换过类，KVO 类派生自 NSView"
        );

        stop_observing(&parent, &observer);
        stop_observing(&child, &observer);
        assert!(collect(&parent).is_empty(), "观察撤销了就不记");
    }

    #[test]
    fn puts_the_kvo_class_back_once_the_adapter_took_it_away() {
        let (parent, child) = view_with_child();
        let observer = object(c"NSObject");
        adapter_installed(&parent);
        observe(&parent, &observer);
        observe(&child, &observer);
        let mut views = collect(&parent);

        // 适配层析构，内容视图的类换回了 NSView：登记还在，类没了
        adapter_dropped(&parent);
        assert!(is_observed(&parent) && !has_kvo_class(&parent));
        for kept in &mut views {
            kept.put_kvo_class_back();
        }
        assert!(
            same_class(class_of(&parent), views[0].kvo),
            "内容视图：换回 KVO 的类"
        );
        assert!(same_class(views[0].back_to.unwrap(), class!(NSView)));
        assert!(
            same_class(class_of(&child), views[1].kvo),
            "没人换过类的视图不动"
        );
        assert_eq!(views[1].back_to, None);

        // AppKit 撤销观察：类对得上，撤销得了。撤销不了的话这里抛 NSRangeException，测试进程直接终止
        stop_observing(&parent, &observer);
        stop_observing(&child, &observer);
        assert!(!is_observed(&parent));
        assert!(
            same_class(class_of(&parent), adapter_class()),
            "KVO 把类换回了它记的原类：适配层的子类"
        );

        // 适配层已经没了：换成它换成的那个，放手
        assert!(!views[0].settle());
        assert!(same_class(class_of(&parent), class!(NSView)));
        assert!(!views[1].settle());
        assert!(same_class(class_of(&child), class!(NSView)));
    }

    #[test]
    fn a_closing_window_survives_its_adapter_and_the_deregistration() {
        reset();
        let (parent, child) = view_with_child();
        let observer = object(c"NSObject");
        adapter_installed(&parent);
        observe(&parent, &observer);
        observe(&child, &observer);
        let before = (retain_count(&parent), retain_count(&child));
        assert!(keep(&parent), "有被观察的视图，要看");
        assert_eq!(pending(), 1);
        assert_eq!(
            (retain_count(&parent), retain_count(&child)),
            (before.0 + 2, before.1 + 1),
            "根视图顶替窗口，多保留两次（一次算窗口，一次算被观察的视图）；子视图多保留一次"
        );

        // 关窗口：GPUI 析构适配层。之后看一眼：KVO 的类补回去了
        let (parent_kvo, child_kvo) = (class_of(&parent), class_of(&child));
        adapter_dropped(&parent);
        assert!(tick(), "还被观察，接着看");
        assert!(same_class(class_of(&parent), parent_kvo));
        assert!(same_class(class_of(&child), child_kvo));

        // AppKit 撤销观察（登记和类对得上，撤销得了）
        stop_observing(&parent, &observer);
        stop_observing(&child, &observer);
        assert!(!tick(), "没有观察者了，放手，也不用再看");
        assert_eq!(pending(), 0);
        assert_eq!(
            (retain_count(&parent), retain_count(&child)),
            before,
            "列表清空时释放"
        );
        assert!(
            same_class(class_of(&parent), class!(NSView)),
            "适配层换成的类换了回去"
        );
    }

    #[test]
    fn a_window_no_one_observes_is_not_kept() {
        reset();
        let (parent, _child) = view_with_child();
        let before = retain_count(&parent);
        assert!(collect(&parent).is_empty());
        assert!(!keep(&parent), "没有被观察的视图，不用看");
        assert_eq!(pending(), 0);
        assert_eq!(retain_count(&parent), before, "什么都不留");
    }

    #[test]
    fn the_closing_notification_only_touches_windows_the_hook_recorded() {
        reset();
        let (parent, child) = view_with_child();
        let observer = object(c"NSObject");
        observe(&child, &observer);
        // 系统自己的窗口关了：钩子没记过它，关闭通知什么都不做
        closed();
        assert_eq!(pending(), 0, "不记没经钩子的窗口");
        assert!(!timer_running(), "没有要看的窗口，不开计时器");
        assert_eq!(retain_count(&parent), 1 + 1, "什么都不留");
        stop_observing(&child, &observer);

        // 钩子记过的窗口：关闭通知把 KVO 的类补回去
        let (parent, child) = view_with_child();
        adapter_installed(&parent);
        observe(&parent, &observer);
        observe(&child, &observer);
        let kvo = class_of(&parent);
        assert!(keep(&parent));
        let before = retain_count(&parent);
        adapter_dropped(&parent);
        closed();
        assert!(same_class(class_of(&parent), kvo), "补回去了");
        assert!(timer_running(), "计时器开着");
        assert_eq!(retain_count(&parent), before, "关闭通知不另外保留什么");
    }

    #[test]
    fn the_step_posted_by_the_hook_runs_before_the_timer_ticks() {
        reset();
        let (parent, child) = view_with_child();
        let observer = object(c"NSObject");
        adapter_installed(&parent);
        observe(&parent, &observer);
        observe(&child, &observer);
        let kvo = class_of(&parent);
        assert!(keep(&parent));
        post(put_kvo_classes_back);
        adapter_dropped(&parent);
        assert!(!has_kvo_class(&parent), "排进去的时候不执行");
        assert!(!timer_running(), "还没开计时器");

        run_loop_a_bit(INTERVAL * 4.0);
        assert!(
            same_class(class_of(&parent), kvo),
            "运行循环这一轮末尾就补回去了"
        );
        assert!(!timer_running(), "它也不开计时器");
        assert_eq!(pending(), 1, "窗口还留着");
    }

    #[test]
    fn the_timer_releases_the_window_once_no_one_observes_its_views() {
        reset();
        let (parent, child) = view_with_child();
        let observer = object(c"NSObject");
        observe(&child, &observer);
        let before = retain_count(&parent);
        assert!(keep(&parent));
        start_timer();
        assert!(timer_running(), "有要看的窗口，计时器开着");
        assert!(timer_running(), "再开一次还是那一个");

        // 观察撤销了，计时器还没响：先留着
        stop_observing(&child, &observer);
        assert_eq!(retain_count(&parent), before + 1);

        // 计时器一响：放手，然后没有要看的了，计时器停掉
        run_loop_a_bit(INTERVAL * 4.0);
        assert_eq!(pending(), 0);
        assert_eq!(retain_count(&parent), before, "放手之后引用还回去");
        assert!(!timer_running(), "没有要看的窗口了，计时器停了");
    }

    #[test]
    fn keeps_the_window_while_its_views_are_observed() {
        reset();
        let (parent, child) = view_with_child();
        let observer = object(c"NSObject");
        observe(&child, &observer);
        let before = retain_count(&parent);
        assert!(keep(&parent));

        // 还没看够：观察者还在，窗口一直留着，也一直接着看
        for _ in 1..MAX_TICKS {
            assert!(tick());
            assert_eq!(pending(), 1);
        }
        assert_eq!(
            retain_count(&parent),
            before + 1,
            "视图还有人观察，不能放手"
        );

        // 观察者走了：下一声就放手，也不用再看了
        stop_observing(&child, &observer);
        assert!(!tick());
        assert_eq!(pending(), 0);
        assert_eq!(retain_count(&parent), before);
    }

    #[test]
    fn stops_looking_after_max_seconds() {
        reset();
        let (parent, child) = view_with_child();
        let observer = object(c"NSObject");
        observe(&child, &observer);
        let before = retain_count(&parent);
        assert!(keep(&parent));

        for _ in 1..MAX_TICKS {
            assert!(tick(), "还没看够，接着看");
        }
        assert!(!tick(), "看够了 {MAX_SECONDS} 秒，不再主动看");
        assert_eq!(pending(), 1, "窗口还留着");
        assert_eq!(retain_count(&parent), before + 1);

        // 之后又关了一个窗口，计时器重新开起来：连它一起看，老的这个已经可以放了
        stop_observing(&child, &observer);
        let (other, other_child) = view_with_child();
        observe(&other_child, &observer);
        let other_before = retain_count(&other);
        assert!(keep(&other));
        assert!(tick(), "新关的还要接着看");
        assert_eq!(pending(), 1, "老的那个放手了");
        assert_eq!(retain_count(&parent), before);
        assert_eq!(retain_count(&other), other_before + 1);
        stop_observing(&other_child, &observer);
    }

    #[test]
    fn keeps_at_most_max_parked_windows() {
        reset();
        let observer = object(c"NSObject");
        let windows: Vec<(Retained<AnyObject>, Retained<AnyObject>, usize)> = (0..MAX_PARKED + 2)
            .map(|_| {
                let (parent, child) = view_with_child();
                observe(&child, &observer);
                let before = retain_count(&parent);
                assert!(keep(&parent));
                (parent, child, before)
            })
            .collect();
        // 看够了：都还有人观察，就都留着，但最多留 MAX_PARKED 个，多出来的最老的两个放手
        for _ in 1..MAX_TICKS {
            assert!(tick(), "还没看够，接着看");
        }
        assert!(!tick(), "看够了，不再主动看");
        assert_eq!(pending(), MAX_PARKED, "留着的最多这么多");
        assert_eq!(
            retain_count(&windows[0].0),
            windows[0].2,
            "最老的超出名额，放手"
        );
        assert_eq!(
            retain_count(&windows[1].0),
            windows[1].2,
            "第二老的超出名额，放手"
        );
        assert_eq!(retain_count(&windows[2].0), windows[2].2 + 1, "其余的留着");

        // 之后又关了一个窗口：连它一起再看一声，留着的里面已经没有人观察的那个这一回放手
        stop_observing(&windows[2].1, &observer);
        let (newest, newest_child) = view_with_child();
        observe(&newest_child, &observer);
        let newest_before = retain_count(&newest);
        assert!(keep(&newest));
        assert!(tick(), "新关的还要接着看");
        assert_eq!(pending(), MAX_PARKED, "新关的留着，老的放了一个");
        assert_eq!(retain_count(&windows[2].0), windows[2].2);
        assert_eq!(retain_count(&windows[3].0), windows[3].2 + 1);
        assert_eq!(retain_count(&newest), newest_before + 1);
        stop_observing(&newest_child, &observer);
        for window in &windows[3..] {
            stop_observing(&window.1, &observer);
        }
    }
}
