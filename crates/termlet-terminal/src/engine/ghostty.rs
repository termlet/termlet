//! `libghostty-vt`（C ABI 1.1.0）后端：用 Ghostty VT 引擎实现内核接口（[`Kernel`]）。
//!
//! 设计要点：
//! - 生命周期：终端句柄、渲染状态、扫描窗口与追踪引用全部归 `GhosttyKernel` 独占（`!Send`、`!Sync`），
//!   只会在引擎线程上创建、使用与释放；回调状态通过 `Pin<Box<CallbackState>>` 固定在堆上，移动内核不会让
//!   `userdata` 指针悬空。
//! - 精确回滚上限：`libghostty-vt` 按 page 粒度裁剪历史，物理回滚行数可能略大于配置值；这里同时向 Ghostty
//!   设置 `SCROLLBACK_MAX_LINES`（确保释放内存）并在内核层维护精确可见历史行数 `retained_history`，
//!   保证 `history_size`、滚动偏移、缩小/扩大回滚上限与所有测试约定完全一致。
//! - 格子标记与滚动计数：利用 Ghostty 原生 `GhosttyTrackedGridRef` 在主屏幕第 0 行维护一枚锚点，
//!   每次写入前后比较锚点在 `SCREEN` 坐标系下的位移即可得到精确上移行数（即使回滚已满、发生页裁剪也不丢准度），
//!   无需任何临时滚动视口的 hack。
//! - 同步更新（DEC 2026）：在热路径用无拷贝扫描（普通日志不含 `?` 时零开销）拦截 `?2026h` / `?2026l`，
//!   缓冲期间维持 150ms 超时与 2 MiB 安全上限，精确满足引擎的 `sync_deadline` / `sync_buffered` / `sync_now` 语义。
//! - 高速快照与全量检索：
//!   - 渲染快照经 `GhosttyRenderState` + `OVERSCAN` 批量读取 `CELLS_RAW`，配合 `CellLayout`（由 `ghostty_type_json`
//!     一次性解析）和按行样式缓存，将单帧快照耗时压到与原生 Rust 结构同级。
//!   - 全量回滚检索（`GridText`）通过独立 `ScanWindow`（自适应窗口 `GhosttyRenderState`）成批加载历史行，
//!     既不破坏主渲染脏标记，又避免按行遍历页链表带来的 O(N²) 开销。
//! - 关键帧（`dump::checkpoint`）：用 `GhosttyFormatter(VT)` 读取滚动区域、制表位、字符集与超链接 ID，
//!   用 `ghostty_snapshot_encode/decode` 克隆只读副本执行 DECRC 与切回主屏幕，完全不触碰实时终端状态。

use std::cell::{Cell as StdCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_void};
use std::marker::PhantomData;
use std::ops::{Range, RangeInclusive};
use std::pin::Pin;
use std::ptr;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use termlet_ghostty_sys::{
    CellLayout, GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE, GHOSTTY_CELL_CONTENT_BG_COLOR_RGB,
    GHOSTTY_CELL_CONTENT_CODEPOINT, GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME,
    GHOSTTY_CELL_DATA_WIDE, GHOSTTY_CELL_WIDE_NARROW, GHOSTTY_CELL_WIDE_SPACER_HEAD,
    GHOSTTY_CELL_WIDE_SPACER_TAIL, GHOSTTY_CELL_WIDE_WIDE, GHOSTTY_CLIPBOARD_LOCATION_STANDARD,
    GHOSTTY_CLIPBOARD_WRITE_RESULT_SUCCESS, GHOSTTY_COLOR_SCHEME_DARK, GHOSTTY_COLOR_SCHEME_LIGHT,
    GHOSTTY_CURSOR_STYLE_BAR, GHOSTTY_CURSOR_STYLE_BLOCK, GHOSTTY_CURSOR_STYLE_UNDERLINE,
    GHOSTTY_FORMATTER_EXTRA_CHARSETS, GHOSTTY_FORMATTER_EXTRA_HYPERLINK,
    GHOSTTY_FORMATTER_EXTRA_SCROLLING_REGION, GHOSTTY_FORMATTER_EXTRA_TABSTOPS,
    GHOSTTY_FORMATTER_EXTRAS_NONE, GHOSTTY_FORMATTER_FORMAT_PLAIN, GHOSTTY_FORMATTER_FORMAT_VT,
    GHOSTTY_FORMATTER_OPT_EMIT, GHOSTTY_FORMATTER_OPT_EXTRAS, GHOSTTY_FORMATTER_OPT_SELECTION,
    GHOSTTY_FORMATTER_OPT_TRIM, GHOSTTY_FORMATTER_OPT_UNWRAP, GHOSTTY_IMAGE_LAYER_ABOVE_TEXT,
    GHOSTTY_IMAGE_LAYER_BELOW_BACKGROUND, GHOSTTY_IMAGE_LAYER_BELOW_TEXT,
    GHOSTTY_IMAGE_PROTOCOL_KITTY, GHOSTTY_KITTY_GRAPHICS_DATA_GENERATION,
    GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_FORMAT, GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_HEIGHT,
    GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS, GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_WIDTH,
    GHOSTTY_KITTY_IMAGE_FORMAT_GRAY, GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA,
    GHOSTTY_KITTY_IMAGE_FORMAT_RGB, GHOSTTY_KITTY_IMAGE_FORMAT_RGBA, GHOSTTY_MODE_BRACKETED_PASTE,
    GHOSTTY_MODE_CURSOR_KEYS, GHOSTTY_MODE_GRAPHEME_CLUSTER, GHOSTTY_MODE_INSERT,
    GHOSTTY_MODE_LINEFEED, GHOSTTY_MODE_MOUSE_ALTERNATE_SCROLL, GHOSTTY_MODE_MOUSE_EVENT_ANY,
    GHOSTTY_MODE_MOUSE_EVENT_BUTTON, GHOSTTY_MODE_MOUSE_EVENT_NORMAL,
    GHOSTTY_MODE_MOUSE_FORMAT_SGR, GHOSTTY_MODE_MOUSE_FORMAT_UTF8, GHOSTTY_MODE_ORIGIN,
    GHOSTTY_MODE_REPORT_COLOR_SCHEME, GHOSTTY_MODE_SYNCHRONIZED_OUTPUT, GHOSTTY_MODE_WRAPAROUND,
    GHOSTTY_OUT_OF_SPACE, GHOSTTY_POINT_TAG_SCREEN, GHOSTTY_RENDER_STATE_DATA_COLORS,
    GHOSTTY_RENDER_STATE_DATA_CURSOR, GHOSTTY_RENDER_STATE_DATA_DIRTY,
    GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR,
    GHOSTTY_RENDER_STATE_DATA_IMAGE_PLACEMENTS_GENERATION, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
    GHOSTTY_RENDER_STATE_DIRTY_FALSE, GHOSTTY_RENDER_STATE_DIRTY_FULL,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_X, GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_Y,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_GENERATION, GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_LAYER, GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_HEIGHT,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_WIDTH, GHOSTTY_RENDER_STATE_IMAGE_DATA_PROTOCOL,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_HEIGHT, GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_WIDTH,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_X, GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL, GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_Z, GHOSTTY_RENDER_STATE_OPT_DIRTY,
    GHOSTTY_RENDER_STATE_OPT_OVERSCAN, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
    GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY,
    GHOSTTY_RENDER_STATE_ROW_DATA_ID, GHOSTTY_RENDER_STATE_ROW_DATA_RAW,
    GHOSTTY_RENDER_STATE_ROW_DATA_VIEWPORT_Y, GHOSTTY_ROW_DATA_GRAPHEME,
    GHOSTTY_ROW_DATA_HYPERLINK, GHOSTTY_ROW_DATA_STYLED, GHOSTTY_ROW_DATA_WRAP,
    GHOSTTY_ROW_DATA_WRAP_CONTINUATION, GHOSTTY_SGR_UNDERLINE_CURLY, GHOSTTY_SGR_UNDERLINE_DASHED,
    GHOSTTY_SGR_UNDERLINE_DOTTED, GHOSTTY_SGR_UNDERLINE_DOUBLE, GHOSTTY_SGR_UNDERLINE_SINGLE,
    GHOSTTY_STYLE_COLOR_PALETTE, GHOSTTY_STYLE_COLOR_RGB, GHOSTTY_STYLE_FLAG_BOLD,
    GHOSTTY_STYLE_FLAG_FAINT, GHOSTTY_STYLE_FLAG_INVERSE, GHOSTTY_STYLE_FLAG_INVISIBLE,
    GHOSTTY_STYLE_FLAG_ITALIC, GHOSTTY_STYLE_FLAG_STRIKETHROUGH, GHOSTTY_SUCCESS,
    GHOSTTY_SYS_OPT_DECODE_PNG, GHOSTTY_TERMINAL_COMPRESSION_MODE_INCREMENTAL,
    GHOSTTY_TERMINAL_COMPRESSION_RESULT_COMPLETE, GHOSTTY_TERMINAL_COMPRESSION_RESULT_PENDING,
    GHOSTTY_TERMINAL_COMPRESSION_RESULT_UNSUPPORTED, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
    GHOSTTY_TERMINAL_DATA_COLOR_BACKGROUND, GHOSTTY_TERMINAL_DATA_COLOR_CURSOR,
    GHOSTTY_TERMINAL_DATA_COLOR_FOREGROUND, GHOSTTY_TERMINAL_DATA_COLOR_PALETTE,
    GHOSTTY_TERMINAL_DATA_COLS, GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP,
    GHOSTTY_TERMINAL_DATA_CURSOR_SGR_STYLE, GHOSTTY_TERMINAL_DATA_CURSOR_VISIBLE,
    GHOSTTY_TERMINAL_DATA_CURSOR_X, GHOSTTY_TERMINAL_DATA_CURSOR_Y,
    GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS, GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS,
    GHOSTTY_TERMINAL_DATA_MODE, GHOSTTY_TERMINAL_DATA_ROWS, GHOSTTY_TERMINAL_DATA_SCROLLBAR,
    GHOSTTY_TERMINAL_DATA_TITLE, GHOSTTY_TERMINAL_DATA_VIEWPORT_ACTIVE, GHOSTTY_TERMINAL_OPT_BELL,
    GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE, GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND,
    GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND,
    GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, GHOSTTY_TERMINAL_OPT_COLOR_SCHEME,
    GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES, GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK,
    GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE, GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_FILE,
    GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_SHARED_MEM,
    GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_TEMP_FILE,
    GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT, GHOSTTY_TERMINAL_OPT_MODE,
    GHOSTTY_TERMINAL_OPT_MODE_DEFAULT, GHOSTTY_TERMINAL_OPT_RESET,
    GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES, GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
    GHOSTTY_TERMINAL_OPT_SIZE, GHOSTTY_TERMINAL_OPT_TITLE_CHANGED, GHOSTTY_TERMINAL_OPT_USERDATA,
    GHOSTTY_TERMINAL_OPT_WRITE_PTY, GHOSTTY_TERMINAL_SCREEN_ALTERNATE, GhosttyAllocator,
    GhosttyCell, GhosttyCellsView, GhosttyClipboardWrite, GhosttyClipboardWriteReply,
    GhosttyCodepointBuffer, GhosttyColorRgb, GhosttyColorScheme, GhosttyCursorStyle,
    GhosttyFormatter, GhosttyGridRef, GhosttyImageLayer, GhosttyImageProtocol,
    GhosttyKittyGraphics, GhosttyKittyImageFormat, GhosttyMode, GhosttyPoint,
    GhosttyPointCoordinate, GhosttyRenderState, GhosttyRenderStateColors, GhosttyRenderStateCursor,
    GhosttyRenderStateDirty, GhosttyRenderStateImageIterator, GhosttyRenderStateOverscan,
    GhosttyRenderStateRowCells, GhosttyRenderStateRowId, GhosttyRenderStateRowIterator, GhosttyRow,
    GhosttySelection, GhosttySizeReportSize, GhosttySnapshotDecoder, GhosttyString, GhosttyStyle,
    GhosttyStyleColor, GhosttySysDecodePngFn, GhosttySysImage, GhosttyTerminal,
    GhosttyTerminalCompressionResult, GhosttyTerminalModeConfig, GhosttyTerminalScrollViewport,
    GhosttyTerminalScrollbar, GhosttyTerminalSelectLineOptions,
    GhosttyTerminalSelectWordBetweenOptions, GhosttyTerminalSelectWordOptions,
    GhosttyTrackedGridRef, ghostty_alloc, ghostty_cell_get, ghostty_formatter_format_alloc,
    ghostty_formatter_free, ghostty_formatter_set, ghostty_formatter_terminal_new, ghostty_free,
    ghostty_grid_ref_cell, ghostty_grid_ref_graphemes, ghostty_grid_ref_hyperlink_uri,
    ghostty_grid_ref_row, ghostty_grid_ref_style, ghostty_kitty_graphics_animation_tick,
    ghostty_kitty_graphics_get, ghostty_kitty_graphics_image, ghostty_kitty_graphics_image_get,
    ghostty_render_state_clean, ghostty_render_state_free, ghostty_render_state_get,
    ghostty_render_state_image_get, ghostty_render_state_image_iterator_free,
    ghostty_render_state_image_iterator_new, ghostty_render_state_image_iterator_next,
    ghostty_render_state_new, ghostty_render_state_row_cells_free,
    ghostty_render_state_row_cells_get, ghostty_render_state_row_cells_new,
    ghostty_render_state_row_cells_select, ghostty_render_state_row_get,
    ghostty_render_state_row_iterator_free, ghostty_render_state_row_iterator_new,
    ghostty_render_state_row_iterator_next, ghostty_render_state_set, ghostty_render_state_update,
    ghostty_row_get, ghostty_snapshot_decoder_decode, ghostty_snapshot_decoder_free,
    ghostty_snapshot_decoder_new_buf, ghostty_snapshot_encode_alloc, ghostty_sys_set,
    ghostty_terminal_compress, ghostty_terminal_compression_activity, ghostty_terminal_free,
    ghostty_terminal_get, ghostty_terminal_grid_ref, ghostty_terminal_grid_ref_track,
    ghostty_terminal_new, ghostty_terminal_point_from_grid_ref, ghostty_terminal_resize,
    ghostty_terminal_scroll_viewport, ghostty_terminal_select_line, ghostty_terminal_select_word,
    ghostty_terminal_select_word_between, ghostty_terminal_set, ghostty_terminal_vt_write,
    ghostty_tracked_grid_ref_free, ghostty_tracked_grid_ref_point, ghostty_tracked_grid_ref_set,
};
use termlet_io::GridSize;

use super::kernel::{Kernel, KernelEvents};
use crate::colors::{Color, ColorOverrides, Palette, Rgb};
use crate::dump::{HiddenState, SavedCursor};
use crate::grid::{
    Cell, CellExtra, CellFlags, Cursor, CursorShape, GridDimensions, GridMark, GridPoint,
    GridSnapshot, GridText, Hyperlink, ImageLayer, ImagePlacement, MouseEncoding, MouseTracking,
    Scroll, ScrollPosition, SelectionKind, SelectionRange, Side, TerminalImage, TerminalModes,
};
use crate::kitty_keyboard::KeyboardFlags;
use crate::theme_mode::Theme;

/// 单屏 Kitty 内联图片的存储上限（64 MiB；未传图时零占用）。
const KITTY_IMAGE_STORAGE_LIMIT: u64 = 64 * 1024 * 1024;

/// PNG 解码安全上限：防止远端恶意构造超大尺寸或高压缩比 PNG 炸弹耗尽内存。
const MAX_PNG_INPUT_BYTES: usize = 32 * 1024 * 1024;
const MAX_PNG_DIMENSION: u32 = 8192;
const MAX_PNG_DECODED_BYTES: usize = 64 * 1024 * 1024;

/// 进程级注册一次 PNG 解码回调（`sys.h` 约定在使用任何终端功能前注册一次）。
fn ensure_sys_png_decoder() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let cb: GhosttySysDecodePngFn = decode_png_callback;
        unsafe {
            let _ = ghostty_sys_set(GHOSTTY_SYS_OPT_DECODE_PNG, cb as *const c_void);
        }
    });
}

/// `libghostty-vt` 收到 Kitty PNG 图片（`f=100`）时调用的系统解码回调。
unsafe extern "C" fn decode_png_callback(
    _userdata: *mut c_void,
    allocator: *const GhosttyAllocator,
    data: *const u8,
    data_len: usize,
    out: *mut GhosttySysImage,
) -> bool {
    if data.is_null() || out.is_null() || data_len == 0 || data_len > MAX_PNG_INPUT_BYTES {
        return false;
    }
    let result = std::panic::catch_unwind(|| {
        let bytes = unsafe { std::slice::from_raw_parts(data, data_len) };
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_PNG_DIMENSION);
        limits.max_image_height = Some(MAX_PNG_DIMENSION);
        limits.max_alloc = Some(MAX_PNG_DECODED_BYTES as u64);
        reader.limits(limits);
        let decoded = reader.decode().ok()?;
        let rgba = decoded.into_rgba8();
        let (width, height) = rgba.dimensions();
        if width == 0 || height == 0 {
            return None;
        }
        let raw = rgba.as_raw();
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if raw.len() != expected || expected > MAX_PNG_DECODED_BYTES {
            return None;
        }
        let ptr = unsafe { ghostty_alloc(allocator, expected) };
        if ptr.is_null() {
            return None;
        }
        unsafe {
            ptr::copy_nonoverlapping(raw.as_ptr(), ptr, expected);
            *out = GhosttySysImage {
                width,
                height,
                data: ptr,
                data_len: expected,
            };
        }
        Some(())
    });
    matches!(result, Ok(Some(())))
}

/// DEC 2026 同步更新的最长等待时间（与 alacritty/vte 一致）。
const SYNC_TIMEOUT: Duration = Duration::from_millis(150);

/// DEC 2026 同步更新缓冲的安全上限（避免远端不发结束标记时无限制吃内存）。
const MAX_SYNC_BYTES: usize = 2 << 20;

/// 终端空闲多久后开始对旧回滚页做增量压缩（既不干扰活跃输出，又能大幅降低长连接空闲内存）。
const COMPRESS_IDLE_DELAY: Duration = Duration::from_secs(3);

/// 增量压缩尚未完成时每步之间的间隔，期间优先响应界面命令与新输出。
const COMPRESS_STEP_INTERVAL: Duration = Duration::from_millis(50);

/// 回滚页增量压缩的调度状态（单线程内部可变，读写历史解压时也能感知活动变化）。
#[derive(Clone, Copy, Debug)]
struct CompressState {
    supported: bool,
    last_activity: u64,
    deadline: Option<Instant>,
}

/// 跨块解析 DEC 2026 控制序列的小状态机。
#[derive(Clone, Debug, Default)]
enum SyncParseState {
    #[default]
    Ground,
    Esc,
    Csi,
    DecPrivate(Vec<u8>),
}

/// 由 `GhosttyTerminal` 回调访问的堆上固定状态（随 `GhosttyKernel` 生命周期存活）。
struct CallbackState {
    events: KernelEvents,
    replies: String,
    theme: Theme,
    suppress_replies: bool,
    was_reset: bool,
}

/// 传给 Ghostty 的 `userdata` 回调实现。
unsafe extern "C" fn on_write_pty(
    _term: GhosttyTerminal,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) {
    if userdata.is_null() || data.is_null() || len == 0 {
        return;
    }
    let state = unsafe { &mut *userdata.cast::<CallbackState>() };
    if state.suppress_replies {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    state.replies.push_str(&String::from_utf8_lossy(bytes));
}

unsafe extern "C" fn on_bell(_term: GhosttyTerminal, userdata: *mut c_void) {
    if userdata.is_null() {
        return;
    }
    let state = unsafe { &mut *userdata.cast::<CallbackState>() };
    if !state.suppress_replies {
        state.events.bell();
    }
}

unsafe extern "C" fn on_title_changed(term: GhosttyTerminal, userdata: *mut c_void) {
    if userdata.is_null() {
        return;
    }
    let state = unsafe { &mut *userdata.cast::<CallbackState>() };
    if state.suppress_replies {
        return;
    }
    let mut title = GhosttyString {
        ptr: ptr::null(),
        len: 0,
    };
    let ok =
        unsafe { ghostty_terminal_get(term, GHOSTTY_TERMINAL_DATA_TITLE, (&raw mut title).cast()) };
    if ok == GHOSTTY_SUCCESS {
        let bytes = if title.ptr.is_null() || title.len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(title.ptr, title.len) }
        };
        let text = String::from_utf8_lossy(bytes).into_owned();
        state.events.title(Some(text));
    }
}

unsafe extern "C" fn on_reset(_term: GhosttyTerminal, userdata: *mut c_void) {
    if userdata.is_null() {
        return;
    }
    let state = unsafe { &mut *userdata.cast::<CallbackState>() };
    state.was_reset = true;
    if !state.suppress_replies {
        state.events.title(None);
    }
}

unsafe extern "C" fn on_color_scheme(
    _term: GhosttyTerminal,
    userdata: *mut c_void,
    out_scheme: *mut GhosttyColorScheme,
) -> bool {
    if userdata.is_null() || out_scheme.is_null() {
        return false;
    }
    let state = unsafe { &*userdata.cast::<CallbackState>() };
    let scheme = match state.theme {
        Theme::Dark => GHOSTTY_COLOR_SCHEME_DARK,
        Theme::Light => GHOSTTY_COLOR_SCHEME_LIGHT,
    };
    unsafe {
        *out_scheme = scheme;
    }
    true
}

unsafe extern "C" fn on_size(
    _term: GhosttyTerminal,
    userdata: *mut c_void,
    out_size: *mut GhosttySizeReportSize,
) -> bool {
    if userdata.is_null() || out_size.is_null() {
        return false;
    }
    let state = unsafe { &*userdata.cast::<CallbackState>() };
    let size = state.events.size();
    unsafe {
        *out_size = GhosttySizeReportSize {
            rows: size.rows,
            columns: size.columns,
            cell_width: u32::from(size.cell_width),
            cell_height: u32::from(size.cell_height),
        };
    }
    true
}

unsafe extern "C" fn on_clipboard_write(
    _term: GhosttyTerminal,
    userdata: *mut c_void,
    write: *const GhosttyClipboardWrite,
) {
    if userdata.is_null() || write.is_null() {
        return;
    }
    let state = unsafe { &mut *userdata.cast::<CallbackState>() };
    let req = unsafe { &*write };
    if !state.suppress_replies && !req.contents.is_null() && req.contents_len > 0 {
        let items = unsafe { std::slice::from_raw_parts(req.contents, req.contents_len) };
        // 优先取 text/plain，否则取第一项
        let chosen = items
            .iter()
            .find(|item| {
                if item.mime.ptr.is_null() {
                    return false;
                }
                let mime = unsafe { std::slice::from_raw_parts(item.mime.ptr, item.mime.len) };
                mime.starts_with(b"text/plain")
            })
            .unwrap_or(&items[0]);
        if !chosen.data.ptr.is_null() && chosen.data.len > 0 {
            let bytes = unsafe { std::slice::from_raw_parts(chosen.data.ptr, chosen.data.len) };
            let text = String::from_utf8_lossy(bytes).into_owned();
            let primary = req.location != GHOSTTY_CLIPBOARD_LOCATION_STANDARD;
            state.events.clipboard(text, primary);
        }
    }
    if let Some(reply_fn) = req.reply {
        let reply = GhosttyClipboardWriteReply {
            size: std::mem::size_of::<GhosttyClipboardWriteReply>(),
            result: GHOSTTY_CLIPBOARD_WRITE_RESULT_SUCCESS,
            remember: false,
        };
        unsafe {
            reply_fn(write, &raw const reply);
        }
    }
}

/// 选区状态：使用 Ghostty 追踪引用保存起止锚点，内容滚动时自动跟随。
struct SelectionState {
    kind: SelectionKind,
    anchor: GhosttyTrackedGridRef,
    anchor_side: Side,
    end: GhosttyTrackedGridRef,
    end_side: Side,
}

impl Drop for SelectionState {
    fn drop(&mut self) {
        unsafe {
            ghostty_tracked_grid_ref_free(self.anchor);
            ghostty_tracked_grid_ref_free(self.end);
        }
    }
}

/// 给 Ghostty 底层设置的物理回滚行上限：预留页粒度裁剪余量，避免按 page 淘汰时把逻辑上限以内的历史提前裁掉；
/// 对外可见的 `history_size()` 仍精确截断在 `scrollback_limit`。
#[inline]
fn ghostty_scrollback_lines(limit: usize) -> usize {
    if limit == 0 {
        0
    } else {
        limit.saturating_add(4096)
    }
}

/// 主渲染状态与增量行解码缓存（可复用，避免每帧重新分配 C 对象或重复解码未改动行）。
struct RenderCache {
    state: GhosttyRenderState,
    row_iter: GhosttyRenderStateRowIterator,
    row_cells: GhosttyRenderStateRowCells,
    image_iter: GhosttyRenderStateImageIterator,
    overscan: GhosttyRenderStateOverscan,
    /// `state` 是否已同步到终端最新状态
    synced: bool,
    /// `rows`/`cells` 是否已同步到 `state`
    rows_synced: bool,
    /// `placements` 是否已同步到 `state`
    images_synced: bool,
    /// 下次 `update` 前是否需要强制 `DIRTY_FULL`
    force_full_state: bool,
    /// 下次重建行缓存时是否忽略上一帧的 `row_id` 复用
    invalidate_rows: bool,
    /// 光标形状或闪烁是否可能因近期 VT 写入而变化
    cursor_dirty: bool,
    last_cursor_shape: CursorShape,
    last_cursor_blinking: bool,
    /// 上次 `update` 缓存的光标与配色
    cursor: GhosttyRenderStateCursor,
    colors: GhosttyRenderStateColors,
    /// 缓存的可见区图片放置与按 `image_generation` 去重的直通 BGRA 像素
    placements_gen: u64,
    placements: Vec<ImagePlacement>,
    pixel_cache: HashMap<u64, Arc<TerminalImage>>,
    /// 上一帧已解码的行缓存（双缓冲复用）
    cached_cols: usize,
    rows: Vec<CachedRenderRow>,
    cells: Vec<Cell>,
    raw_cells: Vec<GhosttyCell>,
    graphemes: Vec<(u16, u32, u32)>,
    zerowidth: Vec<char>,
    /// 重建用的备用缓冲（与上面交换，零分配）
    next_rows: Vec<CachedRenderRow>,
    next_cells: Vec<Cell>,
    next_raw_cells: Vec<GhosttyCell>,
    next_graphemes: Vec<(u16, u32, u32)>,
    next_zerowidth: Vec<char>,
}

#[derive(Clone, Copy)]
struct CachedRenderRow {
    id: GhosttyRenderStateRowId,
    raw_row: GhosttyRow,
    viewport_y: i32,
    wrap: bool,
    wrap_continuation: bool,
    cells_start: usize,
    graphemes_start: usize,
    graphemes_end: usize,
}

impl RenderCache {
    fn new() -> Self {
        let mut state: GhosttyRenderState = ptr::null_mut();
        let mut row_iter: GhosttyRenderStateRowIterator = ptr::null_mut();
        let mut row_cells: GhosttyRenderStateRowCells = ptr::null_mut();
        let mut image_iter: GhosttyRenderStateImageIterator = ptr::null_mut();
        unsafe {
            assert_eq!(
                ghostty_render_state_new(ptr::null(), &raw mut state),
                GHOSTTY_SUCCESS
            );
            assert_eq!(
                ghostty_render_state_row_iterator_new(ptr::null(), &raw mut row_iter),
                GHOSTTY_SUCCESS
            );
            assert_eq!(
                ghostty_render_state_row_cells_new(ptr::null(), &raw mut row_cells),
                GHOSTTY_SUCCESS
            );
            assert_eq!(
                ghostty_render_state_image_iterator_new(ptr::null(), &raw mut image_iter),
                GHOSTTY_SUCCESS
            );
        }
        Self {
            state,
            row_iter,
            row_cells,
            image_iter,
            overscan: GhosttyRenderStateOverscan::default(),
            synced: false,
            rows_synced: false,
            images_synced: false,
            force_full_state: true,
            invalidate_rows: true,
            cursor_dirty: true,
            last_cursor_shape: CursorShape::Block,
            last_cursor_blinking: false,
            cursor: GhosttyRenderStateCursor::default(),
            colors: GhosttyRenderStateColors::default(),
            placements_gen: 0,
            placements: Vec::new(),
            pixel_cache: HashMap::new(),
            cached_cols: 0,
            rows: Vec::new(),
            cells: Vec::new(),
            raw_cells: Vec::new(),
            graphemes: Vec::new(),
            zerowidth: Vec::new(),
            next_rows: Vec::new(),
            next_cells: Vec::new(),
            next_raw_cells: Vec::new(),
            next_graphemes: Vec::new(),
            next_zerowidth: Vec::new(),
        }
    }

    #[inline]
    fn mark_vt_dirty(&mut self) {
        self.synced = false;
        self.rows_synced = false;
        self.images_synced = false;
        self.cursor_dirty = true;
    }

    #[inline]
    fn invalidate_all(&mut self) {
        self.synced = false;
        self.rows_synced = false;
        self.images_synced = false;
        self.force_full_state = true;
        self.invalidate_rows = true;
        self.cursor_dirty = true;
    }

    /// 将 `GhosttyRenderState` 与终端同步（若已同步则零开销跳过）。
    fn ensure_synced(&mut self, term: GhosttyTerminal) {
        if self.synced {
            return;
        }
        unsafe {
            if self.force_full_state {
                let full = GHOSTTY_RENDER_STATE_DIRTY_FULL;
                ghostty_render_state_set(
                    self.state,
                    GHOSTTY_RENDER_STATE_OPT_DIRTY,
                    (&raw const full).cast(),
                );
                self.force_full_state = false;
            }
            ghostty_render_state_update(self.state, term);
            ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_CURSOR,
                (&raw mut self.cursor).cast(),
            );
            ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_COLORS,
                (&raw mut self.colors).cast(),
            );
        }
        self.synced = true;
        self.rows_synced = false;
        self.images_synced = false;
    }

    /// 同步可见区内的 Kitty 图形放置列表：无图片或放置代次未变时只读一次 `u64`，零分配。
    fn ensure_images_synced(&mut self, term: GhosttyTerminal) {
        self.ensure_synced(term);
        if self.images_synced {
            return;
        }
        let mut pgen: u64 = 0;
        let ok = unsafe {
            ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_IMAGE_PLACEMENTS_GENERATION,
                (&raw mut pgen).cast(),
            )
        };
        if ok != GHOSTTY_SUCCESS {
            self.placements.clear();
            self.pixel_cache.clear();
            self.placements_gen = 0;
            self.images_synced = true;
            return;
        }
        if pgen == self.placements_gen && (pgen != 0 || self.placements.is_empty()) {
            self.images_synced = true;
            return;
        }
        self.placements_gen = pgen;
        self.placements.clear();

        if pgen == 0 {
            self.pixel_cache.clear();
            self.images_synced = true;
            return;
        }

        let mut graphics: GhosttyKittyGraphics = ptr::null_mut();
        let has_graphics = unsafe {
            ghostty_terminal_get(
                term,
                GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                (&raw mut graphics).cast(),
            ) == GHOSTTY_SUCCESS
                && !graphics.is_null()
        };
        if !has_graphics {
            self.pixel_cache.clear();
            self.images_synced = true;
            return;
        }

        let mut active_gens = HashSet::new();
        unsafe {
            if ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR,
                (&raw mut self.image_iter).cast(),
            ) == GHOSTTY_SUCCESS
            {
                while ghostty_render_state_image_iterator_next(self.image_iter) {
                    let mut protocol: GhosttyImageProtocol = -1;
                    if ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_PROTOCOL,
                        (&raw mut protocol).cast(),
                    ) != GHOSTTY_SUCCESS
                        || protocol != GHOSTTY_IMAGE_PROTOCOL_KITTY
                    {
                        continue;
                    }
                    let mut image_id: u32 = 0;
                    let mut image_gen: u64 = 0;
                    let mut layer_raw: GhosttyImageLayer = GHOSTTY_IMAGE_LAYER_ABOVE_TEXT;
                    let mut z: i32 = 0;
                    let mut viewport_col: i32 = 0;
                    let mut viewport_row: i32 = 0;
                    let mut cell_offset_x: u32 = 0;
                    let mut cell_offset_y: u32 = 0;
                    let mut pixel_width: u32 = 0;
                    let mut pixel_height: u32 = 0;
                    let mut source_x: u32 = 0;
                    let mut source_y: u32 = 0;
                    let mut source_width: u32 = 0;
                    let mut source_height: u32 = 0;

                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID,
                        (&raw mut image_id).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_GENERATION,
                        (&raw mut image_gen).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_LAYER,
                        (&raw mut layer_raw).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_Z,
                        (&raw mut z).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL,
                        (&raw mut viewport_col).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW,
                        (&raw mut viewport_row).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_X,
                        (&raw mut cell_offset_x).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_Y,
                        (&raw mut cell_offset_y).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_WIDTH,
                        (&raw mut pixel_width).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_HEIGHT,
                        (&raw mut pixel_height).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_X,
                        (&raw mut source_x).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y,
                        (&raw mut source_y).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_WIDTH,
                        (&raw mut source_width).cast(),
                    );
                    ghostty_render_state_image_get(
                        self.image_iter,
                        GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_HEIGHT,
                        (&raw mut source_height).cast(),
                    );

                    if image_gen == 0
                        || pixel_width == 0
                        || pixel_height == 0
                        || source_width == 0
                        || source_height == 0
                    {
                        continue;
                    }

                    let image = if let Some(cached) = self.pixel_cache.get(&image_gen) {
                        cached.clone()
                    } else {
                        let Some(loaded) = load_kitty_image_bgra(graphics, image_id, image_gen)
                        else {
                            continue;
                        };
                        let arc = Arc::new(loaded);
                        self.pixel_cache.insert(image_gen, arc.clone());
                        arc
                    };
                    active_gens.insert(image_gen);

                    let layer = match layer_raw {
                        GHOSTTY_IMAGE_LAYER_BELOW_BACKGROUND => ImageLayer::BelowBackground,
                        GHOSTTY_IMAGE_LAYER_BELOW_TEXT => ImageLayer::BelowText,
                        _ => ImageLayer::AboveText,
                    };
                    self.placements.push(ImagePlacement {
                        image,
                        layer,
                        z,
                        viewport_col,
                        viewport_row,
                        cell_offset_x,
                        cell_offset_y,
                        pixel_width,
                        pixel_height,
                        source_x,
                        source_y,
                        source_width,
                        source_height,
                    });
                }
            }
        }

        self.placements.sort_by_key(|p| (p.layer, p.z));
        self.pixel_cache
            .retain(|generation, _| active_gens.contains(generation));
        self.images_synced = true;
    }

    /// 将当前 `GhosttyRenderState` 里的行增量解码进 `self.rows` / `self.cells`，未改动的行按 `row_id` 直接 `memcpy` 复用。
    fn ensure_rows_decoded(&mut self, term: GhosttyTerminal, columns: usize) {
        self.ensure_synced(term);
        if self.rows_synced && self.cached_cols == columns {
            return;
        }

        let mut dirty: GhosttyRenderStateDirty = GHOSTTY_RENDER_STATE_DIRTY_FULL;
        unsafe {
            ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_DIRTY,
                (&raw mut dirty).cast(),
            );
        }
        if dirty == GHOSTTY_RENDER_STATE_DIRTY_FALSE
            && !self.invalidate_rows
            && self.cached_cols == columns
            && !self.rows.is_empty()
        {
            self.rows_synced = true;
            return;
        }

        let can_reuse =
            !self.invalidate_rows && self.cached_cols == columns && !self.rows.is_empty();
        self.next_rows.clear();
        self.next_cells.clear();
        self.next_raw_cells.clear();
        self.next_graphemes.clear();
        self.next_zerowidth.clear();

        let layout = CellLayout::get();
        let mut style_cache = [(0u16, DecodedStyle::DEFAULT); 256];
        let mut prev_cursor = 0usize;

        unsafe {
            ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                (&raw mut self.row_iter).cast(),
            );
            while ghostty_render_state_row_iterator_next(self.row_iter) {
                let mut vp_y: i32 = 0;
                let mut raw_row: GhosttyRow = 0;
                let mut row_dirty = true;
                let mut row_id = GhosttyRenderStateRowId::default();
                let mut view = GhosttyCellsView {
                    ptr: ptr::null(),
                    len: 0,
                };
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_VIEWPORT_Y,
                    (&raw mut vp_y).cast(),
                );
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_RAW,
                    (&raw mut raw_row).cast(),
                );
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY,
                    (&raw mut row_dirty).cast(),
                );
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_ID,
                    (&raw mut row_id).cast(),
                );
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW,
                    (&raw mut view).cast(),
                );

                let mut wrap = false;
                let mut wrap_continuation = false;
                let mut grapheme = false;
                ghostty_row_get(raw_row, GHOSTTY_ROW_DATA_WRAP, (&raw mut wrap).cast());
                ghostty_row_get(
                    raw_row,
                    GHOSTTY_ROW_DATA_WRAP_CONTINUATION,
                    (&raw mut wrap_continuation).cast(),
                );
                ghostty_row_get(
                    raw_row,
                    GHOSTTY_ROW_DATA_GRAPHEME,
                    (&raw mut grapheme).cast(),
                );

                let raw_slice = if view.ptr.is_null() {
                    &[]
                } else {
                    std::slice::from_raw_parts(view.ptr, view.len)
                };

                let cells_start = self.next_cells.len();
                let graphemes_start = self.next_graphemes.len();

                // 尝试按 row_id 复用上一帧已解码的行：
                // - 非脏行直接复用（零 memcmp）
                // - 滚屏导致位置上移但内容未变的脏行，校验 raw_row + raw_cells 逐字一致后直接 memcpy 复用（~40ns/行）
                let reused = if can_reuse && row_id.is_valid() {
                    let found = self.rows[prev_cursor..]
                        .iter()
                        .position(|r| r.id == row_id)
                        .map(|off| prev_cursor + off)
                        .or_else(|| self.rows[..prev_cursor].iter().position(|r| r.id == row_id));
                    if let Some(prev_idx) = found {
                        prev_cursor = prev_idx + 1;
                        let prev = self.rows[prev_idx];
                        let prev_raw =
                            &self.raw_cells[prev.cells_start..prev.cells_start + columns];
                        let unchanged = !row_dirty
                            || (!grapheme
                                && prev.raw_row == raw_row
                                && raw_slice.len() == columns
                                && prev_raw == raw_slice);
                        if unchanged {
                            self.next_cells.extend_from_slice(
                                &self.cells[prev.cells_start..prev.cells_start + columns],
                            );
                            self.next_raw_cells.extend_from_slice(prev_raw);
                            for &(col, zs, ze) in
                                &self.graphemes[prev.graphemes_start..prev.graphemes_end]
                            {
                                let ns = self.next_zerowidth.len() as u32;
                                self.next_zerowidth
                                    .extend_from_slice(&self.zerowidth[zs as usize..ze as usize]);
                                let ne = self.next_zerowidth.len() as u32;
                                self.next_graphemes.push((col, ns, ne));
                            }
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };

                if !reused {
                    let mut styled = false;
                    ghostty_row_get(raw_row, GHOSTTY_ROW_DATA_STYLED, (&raw mut styled).cast());

                    if styled || grapheme {
                        ghostty_render_state_row_get(
                            self.row_iter,
                            GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                            (&raw mut self.row_cells).cast(),
                        );
                        style_cache.fill((0, DecodedStyle::DEFAULT));
                    }

                    if raw_slice.len() >= columns {
                        self.next_raw_cells.extend_from_slice(&raw_slice[..columns]);
                    } else {
                        self.next_raw_cells.extend_from_slice(raw_slice);
                        self.next_raw_cells
                            .resize(self.next_raw_cells.len() + (columns - raw_slice.len()), 0);
                    }

                    self.next_cells.reserve(columns);
                    for col in 0..columns {
                        let Some(&raw_cell) = raw_slice.get(col) else {
                            self.next_cells.push(Cell::default());
                            continue;
                        };
                        if raw_cell == 0 {
                            self.next_cells.push(Cell::default());
                            continue;
                        }
                        let tag = layout.content_tag.extract(raw_cell) as c_int;
                        let wide = layout.wide.extract(raw_cell) as c_int;
                        let style_id = layout.style_id.extract(raw_cell) as u16;
                        let has_link = layout.hyperlink.extract(raw_cell) != 0;

                        let mut flags = CellFlags::empty();
                        match wide {
                            GHOSTTY_CELL_WIDE_WIDE => flags |= CellFlags::WIDE,
                            GHOSTTY_CELL_WIDE_SPACER_TAIL => flags |= CellFlags::WIDE_SPACER,
                            GHOSTTY_CELL_WIDE_SPACER_HEAD => {
                                flags |= CellFlags::LEADING_WIDE_SPACER
                            }
                            _ => {}
                        }
                        if has_link {
                            flags |= CellFlags::HYPERLINK;
                        }

                        let mut c = ' ';
                        let mut bg_override: Option<Color> = None;
                        match tag {
                            GHOSTTY_CELL_CONTENT_CODEPOINT => {
                                let cp = layout.content_codepoint.extract(raw_cell) as u32;
                                if cp != 0 {
                                    c = char::from_u32(cp).unwrap_or(' ');
                                }
                            }
                            GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME => {
                                let cp = layout.content_codepoint.extract(raw_cell) as u32;
                                if cp != 0 {
                                    c = char::from_u32(cp).unwrap_or(' ');
                                }
                                let start = self.next_zerowidth.len() as u32;
                                read_render_cell_zerowidth(
                                    self.row_cells,
                                    col as u16,
                                    &mut self.next_zerowidth,
                                );
                                let end = self.next_zerowidth.len() as u32;
                                if end > start {
                                    flags |= CellFlags::GRAPHEME;
                                    self.next_graphemes.push((col as u16, start, end));
                                }
                            }
                            GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE => {
                                let pal = layout.content_palette.extract(raw_cell) as u8;
                                bg_override = Some(Color::Indexed(pal));
                            }
                            GHOSTTY_CELL_CONTENT_BG_COLOR_RGB => {
                                let r = layout.content_rgb_r.extract(raw_cell) as u8;
                                let g = layout.content_rgb_g.extract(raw_cell) as u8;
                                let b = layout.content_rgb_b.extract(raw_cell) as u8;
                                bg_override = Some(Color::Rgb(Rgb { r, g, b }));
                            }
                            _ => {}
                        }

                        let (fg, bg, style_flags) = if style_id != 0 {
                            let slot = &mut style_cache[(style_id as usize) & 255];
                            let decoded = if slot.0 == style_id {
                                slot.1
                            } else {
                                let mut st = GhosttyStyle::default();
                                ghostty_render_state_row_cells_select(self.row_cells, col as u16);
                                ghostty_render_state_row_cells_get(
                                    self.row_cells,
                                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                                    (&raw mut st).cast(),
                                );
                                let d = decode_style(&st);
                                *slot = (style_id, d);
                                d
                            };
                            (decoded.fg, decoded.bg, decoded.flags)
                        } else {
                            (Color::Foreground, Color::Background, CellFlags::empty())
                        };

                        self.next_cells.push(Cell {
                            c,
                            fg,
                            bg: bg_override.unwrap_or(bg),
                            flags: flags | style_flags,
                        });
                    }
                }

                let graphemes_end = self.next_graphemes.len();
                self.next_rows.push(CachedRenderRow {
                    id: row_id,
                    raw_row,
                    viewport_y: vp_y,
                    wrap,
                    wrap_continuation,
                    cells_start,
                    graphemes_start,
                    graphemes_end,
                });
            }
            ghostty_render_state_clean(self.state);
        }

        std::mem::swap(&mut self.rows, &mut self.next_rows);
        std::mem::swap(&mut self.cells, &mut self.next_cells);
        std::mem::swap(&mut self.raw_cells, &mut self.next_raw_cells);
        std::mem::swap(&mut self.graphemes, &mut self.next_graphemes);
        std::mem::swap(&mut self.zerowidth, &mut self.next_zerowidth);
        self.cached_cols = columns;
        self.invalidate_rows = false;
        self.rows_synced = true;
    }
}

impl Drop for RenderCache {
    fn drop(&mut self) {
        unsafe {
            ghostty_render_state_image_iterator_free(self.image_iter);
            ghostty_render_state_row_cells_free(self.row_cells);
            ghostty_render_state_row_iterator_free(self.row_iter);
            ghostty_render_state_free(self.state);
        }
    }
}

/// 从 `GhosttyKittyGraphics` 存储读出一张图片的像素并转换为直通 BGRA（供 GPUI `RenderImage` 直接上传）。
fn load_kitty_image_bgra(
    graphics: GhosttyKittyGraphics,
    image_id: u32,
    generation: u64,
) -> Option<TerminalImage> {
    let img = unsafe { ghostty_kitty_graphics_image(graphics, image_id) };
    if img.is_null() {
        return None;
    }
    let mut width: u32 = 0;
    let mut height: u32 = 0;
    let mut format: GhosttyKittyImageFormat = GHOSTTY_KITTY_IMAGE_FORMAT_RGBA;
    let mut pixels = GhosttyString {
        ptr: ptr::null(),
        len: 0,
    };
    unsafe {
        if ghostty_kitty_graphics_image_get(
            img,
            GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_WIDTH,
            (&raw mut width).cast(),
        ) != GHOSTTY_SUCCESS
            || ghostty_kitty_graphics_image_get(
                img,
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_HEIGHT,
                (&raw mut height).cast(),
            ) != GHOSTTY_SUCCESS
            || ghostty_kitty_graphics_image_get(
                img,
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_FORMAT,
                (&raw mut format).cast(),
            ) != GHOSTTY_SUCCESS
            || ghostty_kitty_graphics_image_get(
                img,
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS,
                (&raw mut pixels).cast(),
            ) != GHOSTTY_SUCCESS
        {
            return None;
        }
    }
    if width == 0 || height == 0 || pixels.ptr.is_null() || pixels.len == 0 {
        return None;
    }
    let pixel_count = (width as usize).checked_mul(height as usize)?;
    let out_len = pixel_count.checked_mul(4)?;
    let src = unsafe { std::slice::from_raw_parts(pixels.ptr, pixels.len) };
    let mut bgra = Vec::with_capacity(out_len);
    match format {
        GHOSTTY_KITTY_IMAGE_FORMAT_RGBA => {
            if src.len() != out_len {
                return None;
            }
            for &[r, g, b, a] in src.as_chunks::<4>().0 {
                bgra.extend_from_slice(&[b, g, r, a]);
            }
        }
        GHOSTTY_KITTY_IMAGE_FORMAT_RGB => {
            if src.len() != pixel_count.checked_mul(3)? {
                return None;
            }
            for &[r, g, b] in src.as_chunks::<3>().0 {
                bgra.extend_from_slice(&[b, g, r, 0xFF]);
            }
        }
        GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA => {
            if src.len() != pixel_count.checked_mul(2)? {
                return None;
            }
            for &[y, a] in src.as_chunks::<2>().0 {
                bgra.extend_from_slice(&[y, y, y, a]);
            }
        }
        GHOSTTY_KITTY_IMAGE_FORMAT_GRAY => {
            if src.len() != pixel_count {
                return None;
            }
            for &y in src {
                bgra.extend_from_slice(&[y, y, y, 0xFF]);
            }
        }
        _ => return None,
    }
    Some(TerminalImage {
        generation,
        width,
        height,
        bgra,
    })
}

/// 全量回滚检索使用的滑动行窗口缓存（独立 `GhosttyRenderState`，仅在读取历史时按需填充）。
struct ScanWindow {
    state: GhosttyRenderState,
    row_iter: GhosttyRenderStateRowIterator,
    row_cells: GhosttyRenderStateRowCells,
    valid: bool,
    /// 窗口覆盖的行范围（Termlet 行号，含两端）
    top_line: i32,
    bottom_line: i32,
    /// 下次扩容窗口时的步长（512 -> 2048 -> 8192 -> 16384，增量搜索只拉少量行，全量搜索大步快扫）
    next_span: usize,
    rows: Vec<ScanRow>,
    /// 仅保存带组合字符格子的附加码点，按 `(row_idx * cols + col)` 升序排列
    graphemes: Vec<(usize, u32, u32)>,
    zerowidth: Vec<char>,
    cols: usize,
}

#[derive(Clone, Copy)]
struct ScanRow {
    cells_ptr: *const GhosttyCell,
    cells_len: usize,
    wrap: bool,
}

impl ScanWindow {
    fn new() -> Self {
        let mut state: GhosttyRenderState = ptr::null_mut();
        let mut row_iter: GhosttyRenderStateRowIterator = ptr::null_mut();
        let mut row_cells: GhosttyRenderStateRowCells = ptr::null_mut();
        unsafe {
            assert_eq!(
                ghostty_render_state_new(ptr::null(), &raw mut state),
                GHOSTTY_SUCCESS
            );
            assert_eq!(
                ghostty_render_state_row_iterator_new(ptr::null(), &raw mut row_iter),
                GHOSTTY_SUCCESS
            );
            assert_eq!(
                ghostty_render_state_row_cells_new(ptr::null(), &raw mut row_cells),
                GHOSTTY_SUCCESS
            );
        }
        Self {
            state,
            row_iter,
            row_cells,
            valid: false,
            top_line: 0,
            bottom_line: -1,
            next_span: 512,
            rows: Vec::new(),
            graphemes: Vec::new(),
            zerowidth: Vec::new(),
            cols: 0,
        }
    }

    fn invalidate(&mut self) {
        self.valid = false;
        self.rows.clear();
        self.graphemes.clear();
        self.zerowidth.clear();
        self.next_span = 512;
    }

    #[inline]
    fn contains(&self, line: i32) -> bool {
        self.valid && line >= self.top_line && line <= self.bottom_line
    }

    /// 填充覆盖 `target_line` 的一块行窗口；不改变调用前后的视口位置。
    fn load_covering(
        &mut self,
        term: GhosttyTerminal,
        target_line: i32,
        history_size: usize,
        raw_history: usize,
        screen_lines: usize,
        cols: usize,
    ) {
        let min_line = -(history_size as i32);
        let max_line = screen_lines as i32 - 1;
        if target_line < min_line || target_line > max_line {
            return;
        }
        let span = self.next_span.min(16_384) as i32;
        self.next_span = (self.next_span * 4).min(16_384);

        // 根据访问方向决定窗口延展方向，并保留 16 行重叠，防止在块边界上 `wraps(line - 1)` 与 `push_text(line)` 乒乓抖动
        const OVERLAP: i32 = 16;
        let (want_top, want_bottom) = if self.valid && target_line > self.bottom_line {
            let top = (target_line - OVERLAP).max(min_line);
            let bot = (top + span - 1).min(max_line);
            (top, bot)
        } else if self.valid && target_line < self.top_line {
            let bot = (target_line + OVERLAP).min(max_line);
            let top = (bot - span + 1).max(min_line);
            (top, bot)
        } else if target_line - min_line < max_line - target_line {
            let top = (target_line - OVERLAP).max(min_line);
            let bot = (top + span - 1).min(max_line);
            (top, bot)
        } else {
            // 靠近底部时直接对齐到底部（from_bottom == 0，免除任何 delta 滚动）
            let bot = if max_line - target_line <= screen_lines as i32 + OVERLAP {
                max_line
            } else {
                (target_line + OVERLAP).min(max_line)
            };
            let top = (bot - span + 1).max(min_line);
            (top, bot)
        };

        // 把视口放到能覆盖 want_bottom 的位置，再用 overscan.above 覆盖到 want_top
        let screen_top = (raw_history as i64 + want_top as i64) as usize;
        let screen_bottom = (raw_history as i64 + want_bottom as i64) as usize;
        let vp_top_screen = screen_bottom
            .saturating_add(1)
            .saturating_sub(screen_lines)
            .min(raw_history);
        let above = vp_top_screen
            .saturating_sub(screen_top)
            .min(u16::MAX as usize) as u16;
        let below = screen_bottom
            .saturating_sub(vp_top_screen + screen_lines - 1)
            .min(u16::MAX as usize) as u16;

        // 记录原来的视口状态（是否钉在底部活跃区 + 偏移），填充完成后原样恢复
        let mut orig_active = true;
        let mut orig_sb = GhosttyTerminalScrollbar::default();
        unsafe {
            ghostty_terminal_get(
                term,
                GHOSTTY_TERMINAL_DATA_VIEWPORT_ACTIVE,
                (&raw mut orig_active).cast(),
            );
            ghostty_terminal_get(
                term,
                GHOSTTY_TERMINAL_DATA_SCROLLBAR,
                (&raw mut orig_sb).cast(),
            );
            let overscan = GhosttyRenderStateOverscan { above, below };
            ghostty_render_state_set(
                self.state,
                GHOSTTY_RENDER_STATE_OPT_OVERSCAN,
                (&raw const overscan).cast(),
            );
            let full = GHOSTTY_RENDER_STATE_DIRTY_FULL;
            ghostty_render_state_set(
                self.state,
                GHOSTTY_RENDER_STATE_OPT_DIRTY,
                (&raw const full).cast(),
            );
            // 从离目标更近的一端定位视口：近底部的增量查找从 BOTTOM 向上只走几百行，避免从 10 万行顶部遍历页链表
            scroll_viewport_to_row_fast(term, vp_top_screen, raw_history);
            ghostty_render_state_update(self.state, term);
            if orig_active {
                ghostty_terminal_scroll_viewport(term, GhosttyTerminalScrollViewport::bottom());
            } else {
                scroll_viewport_to_row_fast(term, orig_sb.offset as usize, raw_history);
            }
        }

        self.rows.clear();
        self.graphemes.clear();
        self.zerowidth.clear();
        self.cols = cols;
        let layout = CellLayout::get();

        let mut first_line: Option<i32> = None;
        let mut last_line: i32 = -1;
        unsafe {
            ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                (&raw mut self.row_iter).cast(),
            );
            while ghostty_render_state_row_iterator_next(self.row_iter) {
                let mut vp_y: i32 = 0;
                let mut raw_row: GhosttyRow = 0;
                let mut view = GhosttyCellsView {
                    ptr: ptr::null(),
                    len: 0,
                };
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_VIEWPORT_Y,
                    (&raw mut vp_y).cast(),
                );
                let screen_y = vp_top_screen as i64 + vp_y as i64;
                let term_line = (screen_y - raw_history as i64) as i32;
                if term_line < min_line || term_line > max_line {
                    continue;
                }
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_RAW,
                    (&raw mut raw_row).cast(),
                );
                ghostty_render_state_row_get(
                    self.row_iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW,
                    (&raw mut view).cast(),
                );
                let mut wrap = false;
                let mut has_grapheme = false;
                ghostty_row_get(raw_row, GHOSTTY_ROW_DATA_WRAP, (&raw mut wrap).cast());
                ghostty_row_get(
                    raw_row,
                    GHOSTTY_ROW_DATA_GRAPHEME,
                    (&raw mut has_grapheme).cast(),
                );
                let row_idx = self.rows.len();
                if first_line.is_none() {
                    first_line = Some(term_line);
                }
                last_line = term_line;
                self.rows.push(ScanRow {
                    cells_ptr: view.ptr,
                    cells_len: view.len,
                    wrap,
                });
                if has_grapheme && !view.ptr.is_null() {
                    ghostty_render_state_row_get(
                        self.row_iter,
                        GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                        (&raw mut self.row_cells).cast(),
                    );
                    let slice = std::slice::from_raw_parts(view.ptr, view.len);
                    for (col, &raw_cell) in slice.iter().enumerate() {
                        let tag = layout.content_tag.extract(raw_cell) as c_int;
                        if tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
                            let start = self.zerowidth.len() as u32;
                            read_render_cell_zerowidth(
                                self.row_cells,
                                col as u16,
                                &mut self.zerowidth,
                            );
                            let end = self.zerowidth.len() as u32;
                            if end > start {
                                self.graphemes.push((row_idx * cols + col, start, end));
                            }
                        }
                    }
                }
            }
        }
        if let Some(top) = first_line {
            self.top_line = top;
            self.bottom_line = last_line;
            self.valid = true;
        } else {
            self.valid = false;
        }
    }

    fn zerowidth(&self, row_idx: usize, col: usize) -> &[char] {
        let key = row_idx * self.cols + col;
        match self.graphemes.binary_search_by_key(&key, |&(k, ..)| k) {
            Ok(i) => {
                let (_, s, e) = self.graphemes[i];
                &self.zerowidth[s as usize..e as usize]
            }
            Err(_) => &[],
        }
    }
}

impl Drop for ScanWindow {
    fn drop(&mut self) {
        unsafe {
            ghostty_render_state_row_cells_free(self.row_cells);
            ghostty_render_state_row_iterator_free(self.row_iter);
            ghostty_render_state_free(self.state);
        }
    }
}

/// 用 `libghostty-vt` 实现的终端内核。
pub(crate) struct GhosttyKernel {
    term: GhosttyTerminal,
    /// 堆上固定地址的回调状态（注册为 Ghostty 的 userdata）
    cb: Pin<Box<CallbackState>>,
    /// 渲染状态缓存（`snapshot(&self)` 内部复用）
    render: RefCell<RenderCache>,
    /// 历史扫描缓存（`GridText` 内部复用）
    scan: RefCell<ScanWindow>,
    /// 主屏幕第 0 行的追踪锚点：用于计算每次输出上移了多少行
    anchor: GhosttyTrackedGridRef,
    /// 当前是否已在主屏幕第 0 行放好锚点（切到备用屏幕期间暂不重置，回主屏幕后一次结清）
    anchor_active: bool,
    /// 逻辑配置的最大回滚行数
    scrollback_limit: usize,
    /// 当前可见的精确历史行数（`<= min(raw_history, scrollback_limit)`）
    retained_history: usize,
    /// 主屏幕内容累计上移的行数
    scrolled: i64,
    /// 布局代数：重排、重置、清回滚或单次滚动超出回滚范围时加一
    layout_gen: u64,
    /// 配色与默认 256 色表（用于比较程序 OSC 4/10/11/12 改过的颜色）
    palette: Palette,
    default_palette_rgb: [GhosttyColorRgb; 256],
    /// 默认光标样式（设置项）
    default_cursor: (CursorShape, bool),
    /// 活跃选区
    selection: Option<SelectionState>,
    /// DEC 2026 同步更新状态与缓冲
    sync_active: bool,
    sync_deadline: Option<Instant>,
    sync_buf: Vec<u8>,
    sync_parse: SyncParseState,
    /// 传给 Ghostty 的单格像素尺寸（Kitty 图片放置坐标和大小都以此为单位）
    cell_size_px: (u32, u32),
    /// 空闲回滚压缩调度状态
    compress: StdCell<CompressState>,
    /// Kitty 动画帧单调时钟起点与下次切帧时间
    anim_epoch: Instant,
    anim_deadline: Option<Instant>,
    /// 上一次观察到的 Kitty 图形存储代次（用于快速跳过无动画时的 tick）
    last_kitty_gfx_gen: u64,
    /// `!Send`、`!Sync` 标记
    _not_send: PhantomData<*const ()>,
}

impl Drop for GhosttyKernel {
    fn drop(&mut self) {
        // 先销毁所有引用 term 的对象，再销毁 term，最后 Pin<Box<CallbackState>> 自然释放
        self.selection = None;
        unsafe {
            ghostty_tracked_grid_ref_free(self.anchor);
        }
        // RefCell 内的 RenderCache / ScanWindow 在结构体字段按声明顺序析构时析构；
        // 但 term 字段在它们之前声明，必须在这里先手动确保顺序：先把回调清空再释放？
        // 更稳妥：在 Drop 中先把 render/scan 的句柄置空或直接先不释放 term？
        // Rust 中 Drop::drop 在字段析构之前执行！所以我们必须先释放 render/scan 吗？
        // RenderCache 与 ScanWindow 不在 Drop 时访问 term（各自只调 ghostty_render_state_free），
        // 只要 term 在它们之后释放、或它们只持有自有内存即可；为了绝对安全，先清空 userdata 回调再 free term。
        unsafe {
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_USERDATA, ptr::null());
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_WRITE_PTY, ptr::null());
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_BELL, ptr::null());
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_TITLE_CHANGED, ptr::null());
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_RESET, ptr::null());
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_COLOR_SCHEME, ptr::null());
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_SIZE, ptr::null());
            ghostty_terminal_set(self.term, GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE, ptr::null());
            ghostty_terminal_free(self.term);
        }
    }
}

impl GhosttyKernel {
    pub(crate) fn new(scrollback: usize, size: GridSize, events: KernelEvents) -> Self {
        ensure_sys_png_decoder();
        let cols = size.columns.max(2);
        let rows = size.rows.max(1);
        let cell_w = if size.cell_width > 0 {
            u32::from(size.cell_width)
        } else {
            8
        };
        let cell_h = if size.cell_height > 0 {
            u32::from(size.cell_height)
        } else {
            16
        };
        let mut term: GhosttyTerminal = ptr::null_mut();
        unsafe {
            assert_eq!(
                ghostty_terminal_new(ptr::null(), &raw mut term, cols, rows),
                GHOSTTY_SUCCESS,
                "创建 GhosttyTerminal 失败"
            );
            let _ = ghostty_terminal_resize(term, cols, rows, cell_w, cell_h);
            // 默认开启 DEC 2027 字素簇模式（组合 emoji / 肤色 / 国旗 / VS16 统一按单簇排版），
            // 复位（RIS）后仍保持开启，程序可按需发 CSI ?2027l 临时关闭
            let grapheme_mode = GhosttyTerminalModeConfig {
                mode: GHOSTTY_MODE_GRAPHEME_CLUSTER,
                value: true,
            };
            let _ = ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_MODE_DEFAULT,
                (&raw const grapheme_mode).cast(),
            );
            // Kitty 图形协议：限制单屏存储上限，严格禁用本机文件/临时文件/共享内存媒介（只接受直传 t=d）
            let limit = KITTY_IMAGE_STORAGE_LIMIT;
            let disabled = false;
            let _ = ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                (&raw const limit).cast(),
            );
            let _ = ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_FILE,
                (&raw const disabled).cast(),
            );
            let _ = ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_TEMP_FILE,
                ptr::null(),
            );
            let _ = ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_SHARED_MEM,
                (&raw const disabled).cast(),
            );
        }
        Self::from_raw(term, scrollback, (cell_w, cell_h), events)
    }

    fn from_raw(
        term: GhosttyTerminal,
        scrollback: usize,
        cell_size_px: (u32, u32),
        events: KernelEvents,
    ) -> Self {
        ensure_sys_png_decoder();
        let palette = Palette::default_dark();
        let theme = Theme::of_background(palette.background);
        let mut cb = Box::pin(CallbackState {
            events,
            replies: String::new(),
            theme,
            suppress_replies: false,
            was_reset: false,
        });
        let userdata = (&raw mut *cb).cast::<c_void>();

        let default_palette_rgb = palette_to_ghostty(&palette);
        let fg = to_ghostty_rgb(palette.foreground);
        let bg = to_ghostty_rgb(palette.background);
        let cur = to_ghostty_rgb(palette.cursor);
        let unlimited_bytes = usize::MAX;
        let cont_bytes: usize = 4096;

        let mut anchor: GhosttyTrackedGridRef = ptr::null_mut();
        unsafe {
            ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_USERDATA, userdata);
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_WRITE_PTY,
                on_write_pty as *const c_void,
            );
            ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_BELL, on_bell as *const c_void);
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_TITLE_CHANGED,
                on_title_changed as *const c_void,
            );
            ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_RESET, on_reset as *const c_void);
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_COLOR_SCHEME,
                on_color_scheme as *const c_void,
            );
            ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_SIZE, on_size as *const c_void);
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE,
                on_clipboard_write as *const c_void,
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND,
                (&raw const fg).cast(),
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND,
                (&raw const bg).cast(),
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_COLOR_CURSOR,
                (&raw const cur).cast(),
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_COLOR_PALETTE,
                default_palette_rgb.as_ptr().cast(),
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
                (&raw const unlimited_bytes).cast(),
            );
            let phys_lines = ghostty_scrollback_lines(scrollback);
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                (&raw const phys_lines).cast(),
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES,
                (&raw const cont_bytes).cast(),
            );
            let default_style = GHOSTTY_CURSOR_STYLE_BLOCK;
            let default_blink = false;
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE,
                (&raw const default_style).cast(),
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK,
                (&raw const default_blink).cast(),
            );
            assert_eq!(
                ghostty_terminal_grid_ref_track(term, GhosttyPoint::active(0, 0), &raw mut anchor),
                GHOSTTY_SUCCESS
            );
        }

        let mut init_activity: u64 = 0;
        let _ = unsafe { ghostty_terminal_compression_activity(term, &raw mut init_activity) };

        Self {
            term,
            cb,
            render: RefCell::new(RenderCache::new()),
            scan: RefCell::new(ScanWindow::new()),
            anchor,
            anchor_active: true,
            scrollback_limit: scrollback,
            retained_history: 0,
            scrolled: 0,
            layout_gen: 0,
            palette,
            default_palette_rgb,
            default_cursor: (CursorShape::Block, false),
            selection: None,
            sync_active: false,
            sync_deadline: None,
            sync_buf: Vec::new(),
            sync_parse: SyncParseState::Ground,
            cell_size_px,
            compress: StdCell::new(CompressState {
                supported: true,
                last_activity: init_activity,
                deadline: None,
            }),
            anim_epoch: Instant::now(),
            anim_deadline: None,
            last_kitty_gfx_gen: 0,
            _not_send: PhantomData,
        }
    }

    // ------------------------------------------------------------ 基础只读查询

    #[inline]
    fn cols(&self) -> usize {
        let mut c: u16 = 0;
        unsafe {
            ghostty_terminal_get(self.term, GHOSTTY_TERMINAL_DATA_COLS, (&raw mut c).cast());
        }
        usize::from(c)
    }

    #[inline]
    fn rows(&self) -> usize {
        let mut r: u16 = 0;
        unsafe {
            ghostty_terminal_get(self.term, GHOSTTY_TERMINAL_DATA_ROWS, (&raw mut r).cast());
        }
        usize::from(r)
    }

    #[inline]
    fn scrollbar(&self) -> GhosttyTerminalScrollbar {
        let mut sb = GhosttyTerminalScrollbar::default();
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_SCROLLBAR,
                (&raw mut sb).cast(),
            );
        }
        sb
    }

    #[inline]
    fn is_alt_screen(&self) -> bool {
        let mut screen: c_int = 0;
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
                (&raw mut screen).cast(),
            );
        }
        screen == GHOSTTY_TERMINAL_SCREEN_ALTERNATE
    }

    #[inline]
    fn get_mode(&self, mode: GhosttyMode) -> bool {
        let mut cfg = GhosttyTerminalModeConfig { mode, value: false };
        unsafe {
            ghostty_terminal_get(self.term, GHOSTTY_TERMINAL_DATA_MODE, (&raw mut cfg).cast());
        }
        cfg.value
    }

    #[inline]
    fn set_mode(&mut self, mode: GhosttyMode, value: bool) {
        let cfg = GhosttyTerminalModeConfig { mode, value };
        unsafe {
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_MODE,
                (&raw const cfg).cast(),
            );
        }
    }

    /// 物理历史行数（主屏幕下为 `scrollbar.total - scrollbar.len`，备用屏幕下为 0）。
    #[inline]
    fn raw_history(&self) -> usize {
        if self.is_alt_screen() {
            return 0;
        }
        let sb = self.scrollbar();
        sb.total.saturating_sub(sb.len) as usize
    }

    /// 对外暴露的精确历史行数（受 `scrollback_limit` 与缩容后的 `retained_history` 约束）。
    #[inline]
    fn history_size(&self) -> usize {
        if self.is_alt_screen() {
            return 0;
        }
        self.raw_history()
            .min(self.scrollback_limit)
            .min(self.retained_history)
    }

    /// Termlet 行号转换为 Ghostty `GhosttyPoint`。
    #[inline]
    fn to_ghostty_point(&self, point: GridPoint) -> Option<GhosttyPoint> {
        let cols = self.cols();
        let rows = self.rows();
        let history = self.history_size();
        if point.column >= cols || point.line < -(history as i32) || point.line >= rows as i32 {
            return None;
        }
        if point.line >= 0 {
            Some(GhosttyPoint::active(point.column as u16, point.line as u32))
        } else {
            let raw = self.raw_history();
            let y = (raw as i64 + point.line as i64).try_into().ok()?;
            Some(GhosttyPoint::screen(point.column as u16, y))
        }
    }

    /// 把 Ghostty `SCREEN` 坐标换回 Termlet `GridPoint`（超出可见历史上限时返回 `None`）。
    #[inline]
    fn screen_coord_to_point(&self, coord: GhosttyPointCoordinate) -> Option<GridPoint> {
        let raw = self.raw_history();
        let line = coord.y as i64 - raw as i64;
        let history = self.history_size() as i64;
        let rows = self.rows() as i64;
        if line < -history || line >= rows {
            return None;
        }
        Some(GridPoint::new(line as i32, usize::from(coord.x)))
    }

    fn set_display_offset(&mut self, target: usize) {
        if self.is_alt_screen() {
            return;
        }
        let max_offset = self.history_size();
        let clamped = target.min(max_offset);
        if clamped == 0 {
            unsafe {
                ghostty_terminal_scroll_viewport(
                    self.term,
                    GhosttyTerminalScrollViewport::bottom(),
                );
            }
        } else {
            let raw = self.raw_history();
            unsafe {
                scroll_viewport_to_row_fast(self.term, raw.saturating_sub(clamped), raw);
            }
        }
        let mut cache = self.render.borrow_mut();
        cache.synced = false;
        cache.rows_synced = false;
    }

    fn invalidate_caches(&self) {
        self.scan.borrow_mut().invalidate();
        self.render.borrow_mut().invalidate_all();
    }

    /// 扫描历史会临时滚动视口并消费终端脏位，标记主渲染缓存下次全量重建即可。
    fn sync_render_before_scan(&self) {
        self.render.borrow_mut().invalidate_all();
    }

    // ------------------------------------------------------------ 写入与锚点追踪

    /// 把一段字节真正交给 Ghostty 解析，同时维护主屏幕滚动锚点、历史行数与视口钳位。
    fn write_vt_tracked(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let was_alt = self.is_alt_screen();
        let raw_before = if was_alt { 0 } else { self.raw_history() };
        self.cb.was_reset = false;

        unsafe {
            ghostty_terminal_vt_write(self.term, bytes.as_ptr(), bytes.len());
        }
        self.scan.borrow_mut().invalidate();

        let is_alt = self.is_alt_screen();
        let was_reset = self.cb.was_reset;
        if was_reset {
            self.cb.was_reset = false;
            self.retained_history = 0;
            self.layout_gen += 1;
            self.selection = None;
            if !is_alt {
                self.reanchor_primary();
            } else {
                self.anchor_active = false;
            }
        } else if !is_alt {
            let raw_after = self.raw_history();
            if self.anchor_active {
                let mut pt = GhosttyPointCoordinate::default();
                let res = unsafe {
                    ghostty_tracked_grid_ref_point(
                        self.anchor,
                        GHOSTTY_POINT_TAG_SCREEN,
                        &raw mut pt,
                    )
                };
                if res == GHOSTTY_SUCCESS {
                    let moved = raw_after.checked_sub(pt.y as usize);
                    match moved {
                        Some(lines) => {
                            // 若发生了 CSI 3 J 清空回滚：raw_before > 0 但 raw_after == 0 且 moved == 0
                            if !was_alt && raw_before > 0 && raw_after == 0 && lines == 0 {
                                self.retained_history = 0;
                                self.layout_gen += 1;
                            } else {
                                self.scrolled += lines as i64;
                                self.retained_history = self
                                    .retained_history
                                    .saturating_add(lines)
                                    .min(self.scrollback_limit)
                                    .min(raw_after);
                            }
                        }
                        None => {
                            self.retained_history = raw_after.min(self.scrollback_limit);
                            self.layout_gen += 1;
                        }
                    }
                } else {
                    // 锚点滚出历史（或清屏丢弃）：标记失效
                    self.retained_history = raw_after.min(self.scrollback_limit);
                    self.layout_gen += 1;
                }
            } else {
                self.retained_history = raw_after.min(self.scrollback_limit);
            }
            self.reanchor_primary();

            // 确保视口不超出逻辑 scrollback_limit
            let sb = self.scrollbar();
            let cur_offset = (raw_after as u64).saturating_sub(sb.offset) as usize;
            let max_offset = self.history_size();
            if cur_offset > max_offset {
                self.set_display_offset(max_offset);
            }
        } else if !was_alt {
            // 刚切入备用屏幕：清掉主屏幕选区，保留主屏幕 anchor 等切回主屏幕时结清位移
            self.selection = None;
        }

        // 增量标脏：普通输出只标 vt 脏（保留 row_id 增量缓存），切屏或重置时全量失效
        {
            let mut cache = self.render.borrow_mut();
            if was_reset || was_alt != is_alt {
                cache.invalidate_all();
            } else {
                cache.mark_vt_dirty();
            }
        }

        // 仅当 Kitty 图形存储代次发生变化（或切屏/重置）时检查动画调度，普通文本输出零开销
        self.check_kitty_animation_schedule(was_reset || was_alt != is_alt);
    }

    /// 检查当前屏幕的 Kitty 图形存储代次，若变化则刷新动画切帧调度时间。
    fn check_kitty_animation_schedule(&mut self, force: bool) {
        let mut graphics: GhosttyKittyGraphics = ptr::null_mut();
        let ok = unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                (&raw mut graphics).cast(),
            ) == GHOSTTY_SUCCESS
                && !graphics.is_null()
        };
        if !ok {
            self.anim_deadline = None;
            return;
        }
        let mut generation: u64 = 0;
        let _ = unsafe {
            ghostty_kitty_graphics_get(
                graphics,
                GHOSTTY_KITTY_GRAPHICS_DATA_GENERATION,
                (&raw mut generation).cast(),
            )
        };
        if !force && generation == self.last_kitty_gfx_gen {
            return;
        }
        self.last_kitty_gfx_gen = generation;
        if generation == 0 {
            self.anim_deadline = None;
            return;
        }
        self.advance_kitty_animation_at(graphics, Instant::now());
    }

    /// 推进当前屏幕的 Kitty 动画帧并更新下一次到期时间，返回是否有播放中的动画。
    fn advance_kitty_animation_at(&mut self, graphics: GhosttyKittyGraphics, now: Instant) -> bool {
        let now_ms = now.saturating_duration_since(self.anim_epoch).as_millis() as u64;
        let mut next_ms: u64 = 0;
        let res =
            unsafe { ghostty_kitty_graphics_animation_tick(graphics, now_ms, &raw mut next_ms) };
        if res == GHOSTTY_SUCCESS {
            let target_ms = next_ms.max(now_ms.saturating_add(1));
            self.anim_deadline = Some(self.anim_epoch + Duration::from_millis(target_ms));
            true
        } else {
            self.anim_deadline = None;
            false
        }
    }

    fn reanchor_primary(&mut self) {
        let res = unsafe {
            ghostty_tracked_grid_ref_set(self.anchor, self.term, GhosttyPoint::active(0, 0))
        };
        self.anchor_active = res == GHOSTTY_SUCCESS;
    }

    /// 读当前光标的视觉形状与闪烁状态；仅当近期有 VT 写入时同步一次 `RenderState`，顺带发出 `CursorBlinkingChange`。
    fn read_cursor_visual(&self) -> (CursorShape, bool) {
        let mut cache = self.render.borrow_mut();
        if !cache.cursor_dirty {
            return (cache.last_cursor_shape, cache.last_cursor_blinking);
        }
        cache.ensure_synced(self.term);
        let shape = from_ghostty_cursor_style(cache.cursor.visual_style);
        let blinking = cache.cursor.blinking;
        cache.cursor_dirty = false;
        if shape != cache.last_cursor_shape || blinking != cache.last_cursor_blinking {
            cache.last_cursor_shape = shape;
            cache.last_cursor_blinking = blinking;
            if !self.cb.suppress_replies {
                self.cb.events.cursor_blinking_changed();
            }
        }
        (shape, blinking)
    }

    // ------------------------------------------------------------ DEC 2026 同步更新扫描

    /// 扫描远端输出中的 DEC 2026 开始/结束标记，按需缓冲。
    fn feed_with_sync(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            if !self.sync_active {
                // 99.9% 热路径：处于 Ground 且整段不含 '?'，直接零拷贝交给 Ghostty
                if matches!(self.sync_parse, SyncParseState::Ground) && !bytes.contains(&b'?') {
                    // 只记住末尾 1~2 字节以处理跨块的 "\x1b[?" 或 "\x9b?"
                    if bytes.ends_with(b"\x1b[") || bytes.ends_with(&[0x9b]) {
                        self.sync_parse = SyncParseState::Csi;
                    } else if bytes.ends_with(b"\x1b") {
                        self.sync_parse = SyncParseState::Esc;
                    }
                    self.write_vt_tracked(bytes);
                    return;
                }
                // 慢路径：查找是否存在 ?2026h
                if let Some(end_idx) = self.scan_for_sync_begin(bytes) {
                    let (before, after) = bytes.split_at(end_idx);
                    self.write_vt_tracked(before);
                    self.sync_active = true;
                    self.sync_deadline = Some(Instant::now() + SYNC_TIMEOUT);
                    self.sync_parse = SyncParseState::Ground;
                    bytes = after;
                } else {
                    self.write_vt_tracked(bytes);
                    return;
                }
            } else {
                // 同步更新进行中：扫描结束标记 ?2026l 或 RIS (ESC c)
                if let Some(end_idx) = self.scan_for_sync_end(bytes) {
                    let (part, rest) = bytes.split_at(end_idx);
                    self.sync_buf.extend_from_slice(part);
                    let flushed = std::mem::take(&mut self.sync_buf);
                    self.sync_active = false;
                    self.sync_deadline = None;
                    self.sync_parse = SyncParseState::Ground;
                    self.write_vt_tracked(&flushed);
                    bytes = rest;
                } else {
                    self.sync_buf.extend_from_slice(bytes);
                    if self.sync_buf.len() >= MAX_SYNC_BYTES {
                        self.stop_sync();
                    }
                    return;
                }
            }
        }
    }

    /// 扫描 `?2026h`（含复合参数如 `?1049;2026h`）；找到时返回包含结束字节 `h` 的偏移。
    fn scan_for_sync_begin(&mut self, bytes: &[u8]) -> Option<usize> {
        for (i, &b) in bytes.iter().enumerate() {
            match &mut self.sync_parse {
                SyncParseState::Ground => {
                    if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else if b == 0x9b {
                        self.sync_parse = SyncParseState::Csi;
                    }
                }
                SyncParseState::Esc => {
                    if b == b'[' {
                        self.sync_parse = SyncParseState::Csi;
                    } else if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else {
                        self.sync_parse = SyncParseState::Ground;
                    }
                }
                SyncParseState::Csi => {
                    if b == b'?' {
                        self.sync_parse = SyncParseState::DecPrivate(Vec::new());
                    } else if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else {
                        self.sync_parse = SyncParseState::Ground;
                    }
                }
                SyncParseState::DecPrivate(params) => {
                    if (b.is_ascii_digit() || b == b';') && params.len() < 64 {
                        params.push(b);
                    } else if b == b'h' && params_contain_2026(params) {
                        self.sync_parse = SyncParseState::Ground;
                        return Some(i + 1);
                    } else if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else {
                        self.sync_parse = SyncParseState::Ground;
                    }
                }
            }
        }
        None
    }

    /// 扫描 `?2026l` 或 RIS (`ESC c`)；找到时返回包含结束字节的偏移。
    fn scan_for_sync_end(&mut self, bytes: &[u8]) -> Option<usize> {
        for (i, &b) in bytes.iter().enumerate() {
            match &mut self.sync_parse {
                SyncParseState::Ground => {
                    if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else if b == 0x9b {
                        self.sync_parse = SyncParseState::Csi;
                    }
                }
                SyncParseState::Esc => {
                    if b == b'[' {
                        self.sync_parse = SyncParseState::Csi;
                    } else if b == b'c' {
                        self.sync_parse = SyncParseState::Ground;
                        return Some(i + 1);
                    } else if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else {
                        self.sync_parse = SyncParseState::Ground;
                    }
                }
                SyncParseState::Csi => {
                    if b == b'?' {
                        self.sync_parse = SyncParseState::DecPrivate(Vec::new());
                    } else if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else {
                        self.sync_parse = SyncParseState::Ground;
                    }
                }
                SyncParseState::DecPrivate(params) => {
                    if (b.is_ascii_digit() || b == b';') && params.len() < 64 {
                        params.push(b);
                    } else if b == b'l' && params_contain_2026(params) {
                        self.sync_parse = SyncParseState::Ground;
                        return Some(i + 1);
                    } else if b == 0x1b {
                        self.sync_parse = SyncParseState::Esc;
                    } else {
                        self.sync_parse = SyncParseState::Ground;
                    }
                }
            }
        }
        None
    }

    // ------------------------------------------------------------ 选区计算

    fn resolve_tracked(&self, tr: GhosttyTrackedGridRef) -> Option<GridPoint> {
        let mut pt = GhosttyPointCoordinate::default();
        let res =
            unsafe { ghostty_tracked_grid_ref_point(tr, GHOSTTY_POINT_TAG_SCREEN, &raw mut pt) };
        if res != GHOSTTY_SUCCESS {
            return None;
        }
        self.screen_coord_to_point(pt)
    }

    /// 把当前活跃选区换算成规范化的 `SelectionRange`（含两端）；选区为空时返回 `None`。
    fn selection_range(&self) -> Option<SelectionRange> {
        let sel = self.selection.as_ref()?;
        let cols = self.cols();
        if cols == 0 {
            return None;
        }
        let anchor = self.resolve_tracked(sel.anchor)?;
        let end = self.resolve_tracked(sel.end)?;
        match sel.kind {
            SelectionKind::Semantic | SelectionKind::Lines => {
                // Semantic 与 Lines 存的就是已规范好的 inclusive 端点
                let (start, end) = if anchor <= end {
                    (anchor, end)
                } else {
                    (end, anchor)
                };
                Some(SelectionRange {
                    start,
                    end,
                    block: false,
                })
            }
            SelectionKind::Block => {
                let (top_line, bot_line) = if anchor.line <= end.line {
                    (anchor.line, end.line)
                } else {
                    (end.line, anchor.line)
                };
                let (left_col, left_side, right_col, right_side) = if anchor.column < end.column
                    || (anchor.column == end.column && anchor.line <= end.line)
                {
                    (anchor.column, sel.anchor_side, end.column, sel.end_side)
                } else {
                    (end.column, sel.end_side, anchor.column, sel.anchor_side)
                };
                if left_col == right_col && left_side == right_side {
                    return None;
                }
                let start_col = if left_side == Side::Right {
                    left_col + 1
                } else {
                    left_col
                };
                let end_col = if right_side == Side::Left {
                    right_col.checked_sub(1)?
                } else {
                    right_col
                };
                if start_col > end_col || start_col >= cols {
                    return None;
                }
                Some(SelectionRange {
                    start: GridPoint::new(top_line, start_col),
                    end: GridPoint::new(bot_line, end_col.min(cols - 1)),
                    block: true,
                })
            }
            SelectionKind::Simple => {
                let ((mut start, s_side), (mut finish, e_side)) = if anchor < end
                    || (anchor == end
                        && matches!((sel.anchor_side, sel.end_side), (Side::Left, Side::Right)))
                {
                    ((anchor, sel.anchor_side), (end, sel.end_side))
                } else {
                    ((end, sel.end_side), (anchor, sel.anchor_side))
                };
                if start == finish && s_side == e_side {
                    return None;
                }
                if s_side == Side::Right {
                    if start.column + 1 < cols {
                        start.column += 1;
                    } else {
                        start.line += 1;
                        start.column = 0;
                    }
                }
                if e_side == Side::Left {
                    if finish.column > 0 {
                        finish.column -= 1;
                    } else {
                        finish.line -= 1;
                        finish.column = cols - 1;
                    }
                }
                if start > finish {
                    return None;
                }
                Some(SelectionRange {
                    start,
                    end: finish,
                    block: false,
                })
            }
        }
    }

    fn make_tracked(&self, point: GridPoint) -> Option<GhosttyTrackedGridRef> {
        let gp = self.to_ghostty_point(point)?;
        let mut tr: GhosttyTrackedGridRef = ptr::null_mut();
        let res = unsafe { ghostty_terminal_grid_ref_track(self.term, gp, &raw mut tr) };
        (res == GHOSTTY_SUCCESS).then_some(tr)
    }

    fn resolve_semantic_bounds(&self, point: GridPoint) -> Option<(GridPoint, GridPoint)> {
        let gp = self.to_ghostty_point(point)?;
        let mut gr = GhosttyGridRef::default();
        if unsafe { ghostty_terminal_grid_ref(self.term, gp, &raw mut gr) } != GHOSTTY_SUCCESS {
            return None;
        }
        let opts = GhosttyTerminalSelectWordOptions::new(gr);
        let mut sel = GhosttySelection::default();
        if unsafe { ghostty_terminal_select_word(self.term, &raw const opts, &raw mut sel) }
            != GHOSTTY_SUCCESS
        {
            return Some((point, point));
        }
        let mut s_pt = GhosttyPointCoordinate::default();
        let mut e_pt = GhosttyPointCoordinate::default();
        unsafe {
            ghostty_terminal_point_from_grid_ref(
                self.term,
                &raw const sel.start,
                GHOSTTY_POINT_TAG_SCREEN,
                &raw mut s_pt,
            );
            ghostty_terminal_point_from_grid_ref(
                self.term,
                &raw const sel.end,
                GHOSTTY_POINT_TAG_SCREEN,
                &raw mut e_pt,
            );
        }
        Some((
            self.screen_coord_to_point(s_pt).unwrap_or(point),
            self.screen_coord_to_point(e_pt).unwrap_or(point),
        ))
    }

    fn resolve_line_bounds(&self, point: GridPoint) -> Option<(GridPoint, GridPoint)> {
        let gp = self.to_ghostty_point(point)?;
        let mut gr = GhosttyGridRef::default();
        if unsafe { ghostty_terminal_grid_ref(self.term, gp, &raw mut gr) } != GHOSTTY_SUCCESS {
            return None;
        }
        let opts = GhosttyTerminalSelectLineOptions::new(gr);
        let mut sel = GhosttySelection::default();
        if unsafe { ghostty_terminal_select_line(self.term, &raw const opts, &raw mut sel) }
            != GHOSTTY_SUCCESS
        {
            return Some((
                GridPoint::new(point.line, 0),
                GridPoint::new(point.line, self.cols().saturating_sub(1)),
            ));
        }
        let mut s_pt = GhosttyPointCoordinate::default();
        let mut e_pt = GhosttyPointCoordinate::default();
        unsafe {
            ghostty_terminal_point_from_grid_ref(
                self.term,
                &raw const sel.start,
                GHOSTTY_POINT_TAG_SCREEN,
                &raw mut s_pt,
            );
            ghostty_terminal_point_from_grid_ref(
                self.term,
                &raw const sel.end,
                GHOSTTY_POINT_TAG_SCREEN,
                &raw mut e_pt,
            );
        }
        Some((
            self.screen_coord_to_point(s_pt).unwrap_or(point),
            self.screen_coord_to_point(e_pt).unwrap_or(point),
        ))
    }

    // ------------------------------------------------------------ 颜色覆盖与关键帧辅助

    fn fill_overrides_from_colors(
        &self,
        out: &mut ColorOverrides,
        colors: &GhosttyRenderStateColors,
    ) {
        for (i, slot) in out.indexed.iter_mut().enumerate() {
            let cur = colors.palette[i];
            *slot = (cur != self.default_palette_rgb[i]).then_some(from_ghostty_rgb(cur));
        }
        let def_fg = to_ghostty_rgb(self.palette.foreground);
        let def_bg = to_ghostty_rgb(self.palette.background);
        let def_cur = to_ghostty_rgb(self.palette.cursor);
        out.foreground =
            (colors.foreground != def_fg).then_some(from_ghostty_rgb(colors.foreground));
        out.background =
            (colors.background != def_bg).then_some(from_ghostty_rgb(colors.background));
        out.cursor = (colors.cursor_has_value && colors.cursor != def_cur)
            .then_some(from_ghostty_rgb(colors.cursor));
    }

    fn read_color_overrides(&self) -> ColorOverrides {
        let mut out = ColorOverrides::default();
        let mut pal = [GhosttyColorRgb::default(); 256];
        let mut fg = GhosttyColorRgb::default();
        let mut bg = GhosttyColorRgb::default();
        let mut cur = GhosttyColorRgb::default();
        unsafe {
            if ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_COLOR_PALETTE,
                pal.as_mut_ptr().cast(),
            ) == GHOSTTY_SUCCESS
            {
                for (i, slot) in out.indexed.iter_mut().enumerate() {
                    *slot =
                        (pal[i] != self.default_palette_rgb[i]).then_some(from_ghostty_rgb(pal[i]));
                }
            }
            if ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_COLOR_FOREGROUND,
                (&raw mut fg).cast(),
            ) == GHOSTTY_SUCCESS
                && fg != to_ghostty_rgb(self.palette.foreground)
            {
                out.foreground = Some(from_ghostty_rgb(fg));
            }
            if ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_COLOR_BACKGROUND,
                (&raw mut bg).cast(),
            ) == GHOSTTY_SUCCESS
                && bg != to_ghostty_rgb(self.palette.background)
            {
                out.background = Some(from_ghostty_rgb(bg));
            }
            if ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_COLOR_CURSOR,
                (&raw mut cur).cast(),
            ) == GHOSTTY_SUCCESS
                && cur != to_ghostty_rgb(self.palette.cursor)
            {
                out.cursor = Some(from_ghostty_rgb(cur));
            }
        }
        out
    }

    /// 克隆一份独立的 `GhosttyTerminal`（用于只读探测 DECSC 与备用屏幕下的主屏幕，不触碰实时终端）。
    fn clone_raw_terminal(&self) -> Option<GhosttyTerminal> {
        let mut snap_ptr: *mut u8 = ptr::null_mut();
        let mut snap_len: usize = 0;
        let res = unsafe {
            ghostty_snapshot_encode_alloc(
                self.term,
                ptr::null(),
                &raw mut snap_ptr,
                &raw mut snap_len,
            )
        };
        if res != GHOSTTY_SUCCESS || snap_ptr.is_null() {
            return None;
        }
        let mut dec: GhosttySnapshotDecoder = ptr::null_mut();
        let mut clone: GhosttyTerminal = ptr::null_mut();
        let ok = unsafe {
            let r1 =
                ghostty_snapshot_decoder_new_buf(ptr::null(), &raw mut dec, snap_ptr, snap_len);
            let r2 = if r1 == GHOSTTY_SUCCESS {
                ghostty_snapshot_decoder_decode(dec, &raw mut clone)
            } else {
                r1
            };
            if !dec.is_null() {
                ghostty_snapshot_decoder_free(dec);
            }
            ghostty_free(ptr::null(), snap_ptr, snap_len);
            r2 == GHOSTTY_SUCCESS && !clone.is_null()
        };
        ok.then_some(clone)
    }

    /// 使用 `GhosttyFormatter(VT)` 读取指定 extras 输出（可选选区）。
    fn format_vt(
        term: GhosttyTerminal,
        extras: u32,
        selection: Option<&GhosttySelection>,
    ) -> String {
        let mut fmt: GhosttyFormatter = ptr::null_mut();
        if unsafe { ghostty_formatter_terminal_new(ptr::null(), &raw mut fmt, term) }
            != GHOSTTY_SUCCESS
        {
            return String::new();
        }
        let emit = GHOSTTY_FORMATTER_FORMAT_VT;
        let trim = false;
        unsafe {
            ghostty_formatter_set(fmt, GHOSTTY_FORMATTER_OPT_EMIT, (&raw const emit).cast());
            ghostty_formatter_set(fmt, GHOSTTY_FORMATTER_OPT_TRIM, (&raw const trim).cast());
            ghostty_formatter_set(
                fmt,
                GHOSTTY_FORMATTER_OPT_EXTRAS,
                (&raw const extras).cast(),
            );
            if let Some(sel) = selection {
                ghostty_formatter_set(
                    fmt,
                    GHOSTTY_FORMATTER_OPT_SELECTION,
                    (sel as *const GhosttySelection).cast(),
                );
            }
        }
        let mut ptr_out: *mut u8 = ptr::null_mut();
        let mut len_out: usize = 0;
        let res = unsafe {
            ghostty_formatter_format_alloc(fmt, ptr::null(), &raw mut ptr_out, &raw mut len_out)
        };
        unsafe {
            ghostty_formatter_free(fmt);
        }
        if res != GHOSTTY_SUCCESS || ptr_out.is_null() || len_out == 0 {
            return String::new();
        }
        let s = unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(ptr_out, len_out)).into_owned()
        };
        unsafe {
            ghostty_free(ptr::null(), ptr_out, len_out);
        }
        s
    }

    /// 提取一行里所有 OSC 8 超链接的 `(uri -> id)` 映射（关键帧用，只在有超链接的行调用）。
    fn row_hyperlink_ids(&self, line: i32, cols: usize) -> Vec<Hyperlink> {
        let Some(p0) = self.to_ghostty_point(GridPoint::new(line, 0)) else {
            return Vec::new();
        };
        let Some(p1) = self.to_ghostty_point(GridPoint::new(line, cols.saturating_sub(1))) else {
            return Vec::new();
        };
        let mut sel = GhosttySelection::default();
        unsafe {
            if ghostty_terminal_grid_ref(self.term, p0, &raw mut sel.start) != GHOSTTY_SUCCESS
                || ghostty_terminal_grid_ref(self.term, p1, &raw mut sel.end) != GHOSTTY_SUCCESS
            {
                return Vec::new();
            }
        }
        let vt = Self::format_vt(self.term, GHOSTTY_FORMATTER_EXTRAS_NONE, Some(&sel));
        parse_all_osc8(&vt)
    }

    /// 测试用：不接界面的内核。
    #[cfg(test)]
    pub(crate) fn for_test(columns: usize, lines: usize, scrollback: usize) -> Self {
        let size = GridSize::new(columns as u16, lines as u16);
        Self::new(scrollback, size, KernelEvents::detached(size))
    }

    /// 测试用：按内容直接填好网格。每行一段，`\n` 结束的行自动换行到下一行，`\r\n` 是真正的换行；
    /// 列数是最长的一行。
    #[cfg(test)]
    pub(crate) fn mock(content: &str) -> Self {
        use unicode_width::UnicodeWidthChar;

        let width = |c: char| c.width().unwrap_or(1);
        let lines: Vec<&str> = content.split('\n').collect();
        let columns = lines
            .iter()
            .map(|line| {
                line.chars()
                    .filter(|&c| c != '\r')
                    .map(width)
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0)
            .max(2);
        let mut kernel = Self::for_test(columns, lines.len().max(1), 100);
        let mut vt = String::new();
        for (index, text) in lines.iter().enumerate() {
            let hard = text.ends_with('\r');
            let clean = text.strip_suffix('\r').unwrap_or(text);
            let is_last = index + 1 == lines.len();
            vt.push_str(clean);
            if !hard && !is_last {
                // 软换行：用空格补齐到行尾，让下一行的第一个字符自然触发自动换行
                let used: usize = clean.chars().map(width).sum();
                for _ in used..columns {
                    vt.push(' ');
                }
            } else if !is_last {
                vt.push_str("\r\n");
            }
        }
        kernel.advance(vt.as_bytes());
        kernel
    }
}

// ============================================================ GridText

impl GridText for GhosttyKernel {
    fn columns(&self) -> usize {
        self.cols()
    }

    fn lines(&self) -> RangeInclusive<i32> {
        -(self.history_size() as i32)..=self.rows() as i32 - 1
    }

    fn wraps(&self, line: i32) -> bool {
        let history = self.history_size();
        let rows = self.rows();
        if line < -(history as i32) || line >= rows as i32 {
            return false;
        }
        // 优先命中扫描窗口（O(1) 数组查表）
        {
            let scan = self.scan.borrow();
            if scan.contains(line) {
                return scan.rows[(line - scan.top_line) as usize].wrap;
            }
        }
        // 活跃屏幕单行查询：直接 O(1) ACTIVE grid_ref，无需拉起扫描窗口
        if line >= 0 {
            let mut gr = GhosttyGridRef::default();
            let mut raw_row: GhosttyRow = 0;
            let mut wrap = false;
            unsafe {
                if ghostty_terminal_grid_ref(
                    self.term,
                    GhosttyPoint::active(0, line as u32),
                    &raw mut gr,
                ) == GHOSTTY_SUCCESS
                    && ghostty_grid_ref_row(&raw const gr, &raw mut raw_row) == GHOSTTY_SUCCESS
                {
                    ghostty_row_get(raw_row, GHOSTTY_ROW_DATA_WRAP, (&raw mut wrap).cast());
                }
            }
            return wrap;
        }
        // 历史行：先让主渲染吸收 term 脏位，再由扫描窗口安全拉取（避免主渲染丢失脏行）
        let raw_hist = self.raw_history();
        let cols = self.cols();
        self.sync_render_before_scan();
        let mut scan = self.scan.borrow_mut();
        scan.load_covering(self.term, line, history, raw_hist, rows, cols);
        if scan.contains(line) {
            scan.rows[(line - scan.top_line) as usize].wrap
        } else {
            false
        }
    }

    fn push_text(
        &self,
        line: i32,
        columns: Range<usize>,
        text: &mut String,
        mut cells: Option<&mut Vec<(usize, GridPoint)>>,
    ) {
        let cols = self.cols();
        let rows = self.rows();
        let history = self.history_size();
        let end = columns.end.min(cols);
        if columns.start >= end || line < -(history as i32) || line >= rows as i32 {
            return;
        }
        let layout = CellLayout::get();

        // 优先命中扫描窗口（O(1) 切片直读）
        {
            let scan = self.scan.borrow();
            if scan.contains(line) {
                push_scan_row(&scan, line, columns.start..end, layout, text, cells);
                return;
            }
        }

        // 活跃屏幕且未处于历史扫描中：直接用 O(1) ACTIVE grid_ref 读取单行，不碰视口也不触发 RenderState
        if line >= 0 {
            let mut grapheme_buf = Vec::new();
            for col in columns.start..end {
                let mut gr = GhosttyGridRef::default();
                let mut raw_cell: GhosttyCell = 0;
                if unsafe {
                    ghostty_terminal_grid_ref(
                        self.term,
                        GhosttyPoint::active(col as u16, line as u32),
                        &raw mut gr,
                    ) != GHOSTTY_SUCCESS
                        || ghostty_grid_ref_cell(&raw const gr, &raw mut raw_cell)
                            != GHOSTTY_SUCCESS
                } {
                    continue;
                }
                let wide = layout.wide.extract(raw_cell) as c_int;
                if wide == GHOSTTY_CELL_WIDE_SPACER_TAIL || wide == GHOSTTY_CELL_WIDE_SPACER_HEAD {
                    continue;
                }
                if let Some(out_cells) = cells.as_deref_mut() {
                    out_cells.push((text.len(), GridPoint::new(line, col)));
                }
                let tag = layout.content_tag.extract(raw_cell) as c_int;
                if tag == GHOSTTY_CELL_CONTENT_CODEPOINT
                    || tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME
                {
                    let cp = layout.content_codepoint.extract(raw_cell) as u32;
                    text.push(if cp == 0 {
                        ' '
                    } else {
                        char::from_u32(cp).unwrap_or(' ')
                    });
                    if tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
                        grapheme_buf.clear();
                        read_grid_ref_zerowidth(&gr, &mut grapheme_buf);
                        text.extend(grapheme_buf.iter().copied());
                    }
                } else {
                    text.push(' ');
                }
            }
            return;
        }

        // 历史行：先让主渲染吸收脏位，再加载扫描窗口
        let raw_hist = self.raw_history();
        self.sync_render_before_scan();
        let mut scan = self.scan.borrow_mut();
        scan.load_covering(self.term, line, history, raw_hist, rows, cols);
        if scan.contains(line) {
            push_scan_row(&scan, line, columns.start..end, layout, text, cells);
        }
    }
}

// ============================================================ Kernel

impl Kernel for GhosttyKernel {
    fn advance(&mut self, bytes: &[u8]) {
        self.feed_with_sync(bytes);
    }

    fn sync_deadline(&self) -> Option<Instant> {
        self.sync_deadline
    }

    fn sync_buffered(&self) -> usize {
        self.sync_buf.len()
    }

    fn stop_sync(&mut self) {
        let flushed = std::mem::take(&mut self.sync_buf);
        self.sync_active = false;
        self.sync_deadline = None;
        self.sync_parse = SyncParseState::Ground;
        if !flushed.is_empty() {
            self.write_vt_tracked(&flushed);
        }
        self.set_mode(GHOSTTY_MODE_SYNCHRONIZED_OUTPUT, false);
    }

    fn sync_now(&mut self) -> usize {
        let buffered = self.sync_buf.len();
        if buffered == 0 {
            return 0;
        }
        let flushed = std::mem::take(&mut self.sync_buf);
        self.write_vt_tracked(&flushed);
        buffered
    }

    fn idle_deadline(&self) -> Option<Instant> {
        let mut state = self.compress.get();
        if !state.supported {
            return None;
        }
        let mut activity = state.last_activity;
        if unsafe { ghostty_terminal_compression_activity(self.term, &raw mut activity) }
            == GHOSTTY_SUCCESS
            && activity != state.last_activity
        {
            state.last_activity = activity;
            state.deadline = Some(Instant::now() + COMPRESS_IDLE_DELAY);
            self.compress.set(state);
        }
        state.deadline
    }

    fn on_idle(&mut self) {
        let mut state = self.compress.get();
        if !state.supported {
            return;
        }
        let mut activity = state.last_activity;
        if unsafe { ghostty_terminal_compression_activity(self.term, &raw mut activity) }
            == GHOSTTY_SUCCESS
            && activity != state.last_activity
        {
            state.last_activity = activity;
            state.deadline = Some(Instant::now() + COMPRESS_IDLE_DELAY);
            self.compress.set(state);
            return;
        }
        let mut result: GhosttyTerminalCompressionResult =
            GHOSTTY_TERMINAL_COMPRESSION_RESULT_COMPLETE;
        let status = unsafe {
            ghostty_terminal_compress(
                self.term,
                GHOSTTY_TERMINAL_COMPRESSION_MODE_INCREMENTAL,
                &raw mut result,
            )
        };
        let _ = unsafe { ghostty_terminal_compression_activity(self.term, &raw mut activity) };
        state.last_activity = activity;
        if status != GHOSTTY_SUCCESS || result == GHOSTTY_TERMINAL_COMPRESSION_RESULT_UNSUPPORTED {
            state.supported = false;
            state.deadline = None;
        } else if result == GHOSTTY_TERMINAL_COMPRESSION_RESULT_PENDING {
            state.deadline = Some(Instant::now() + COMPRESS_STEP_INTERVAL);
        } else {
            state.deadline = None;
        }
        self.compress.set(state);
    }

    fn animation_deadline(&self) -> Option<Instant> {
        self.anim_deadline
    }

    fn tick_animations(&mut self, now: Instant) -> bool {
        let mut graphics: GhosttyKittyGraphics = ptr::null_mut();
        let ok = unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                (&raw mut graphics).cast(),
            ) == GHOSTTY_SUCCESS
                && !graphics.is_null()
        };
        if !ok {
            self.anim_deadline = None;
            return false;
        }
        let had_deadline = self.anim_deadline.is_some();
        self.advance_kitty_animation_at(graphics, now);
        if had_deadline {
            let mut cache = self.render.borrow_mut();
            cache.synced = false;
            cache.images_synced = false;
            return true;
        }
        false
    }

    fn new_session(&mut self) {
        self.sync_buf.clear();
        self.sync_active = false;
        self.sync_deadline = None;
        self.sync_parse = SyncParseState::Ground;
        self.set_mode(GHOSTTY_MODE_SYNCHRONIZED_OUTPUT, false);
        self.set_mode(GHOSTTY_MODE_REPORT_COLOR_SCHEME, false);
        self.set_mode(GHOSTTY_MODE_GRAPHEME_CLUSTER, true);
        // 清空 kitty 键盘协议栈（不清除网格与回滚）
        self.cb.suppress_replies = true;
        unsafe {
            let clear_kitty = b"\x1b[<99u\x1b[=0;1u";
            ghostty_terminal_vt_write(self.term, clear_kitty.as_ptr(), clear_kitty.len());
        }
        self.cb.suppress_replies = false;
        self.invalidate_caches();
    }

    fn inject(&mut self, bytes: &[u8]) {
        self.cb.suppress_replies = true;
        self.write_vt_tracked(bytes);
        self.cb.suppress_replies = false;
    }

    fn take_replies(&mut self) -> Option<String> {
        if self.cb.replies.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.cb.replies))
        }
    }

    fn set_palette(&mut self, palette: &Palette) -> Option<String> {
        let new_theme = Theme::of_background(palette.background);
        let theme_changed = self.cb.theme != new_theme;
        self.cb.theme = new_theme;

        if self.palette != *palette {
            self.palette = palette.clone();
            self.default_palette_rgb = palette_to_ghostty(palette);
            let fg = to_ghostty_rgb(palette.foreground);
            let bg = to_ghostty_rgb(palette.background);
            let cur = to_ghostty_rgb(palette.cursor);
            unsafe {
                ghostty_terminal_set(
                    self.term,
                    GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND,
                    (&raw const fg).cast(),
                );
                ghostty_terminal_set(
                    self.term,
                    GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND,
                    (&raw const bg).cast(),
                );
                ghostty_terminal_set(
                    self.term,
                    GHOSTTY_TERMINAL_OPT_COLOR_CURSOR,
                    (&raw const cur).cast(),
                );
                ghostty_terminal_set(
                    self.term,
                    GHOSTTY_TERMINAL_OPT_COLOR_PALETTE,
                    self.default_palette_rgb.as_ptr().cast(),
                );
            }
            let mut cache = self.render.borrow_mut();
            cache.synced = false;
        }

        (theme_changed && self.theme_reports_enabled()).then(|| new_theme.report())
    }

    fn resize(&mut self, size: GridSize) {
        let cols = size.columns.max(2);
        let rows = size.rows.max(1);
        let cell_w = if size.cell_width > 0 {
            u32::from(size.cell_width)
        } else {
            self.cell_size_px.0
        };
        let cell_h = if size.cell_height > 0 {
            u32::from(size.cell_height)
        } else {
            self.cell_size_px.1
        };
        let grid_changed = usize::from(cols) != self.cols() || usize::from(rows) != self.rows();
        self.cell_size_px = (cell_w, cell_h);
        unsafe {
            let _ = ghostty_terminal_resize(self.term, cols, rows, cell_w, cell_h);
        }
        if grid_changed {
            self.layout_gen += 1;
            self.selection = None;
            if !self.is_alt_screen() {
                let raw = self.raw_history();
                self.retained_history = raw.min(self.scrollback_limit);
                self.reanchor_primary();
            }
        }
        self.invalidate_caches();
    }

    fn scrollback(&self) -> usize {
        self.scrollback_limit
    }

    fn set_scrollback(&mut self, lines: usize) -> bool {
        if self.scrollback_limit == lines {
            return false;
        }
        self.scrollback_limit = lines;
        let phys_lines = ghostty_scrollback_lines(lines);
        unsafe {
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                (&raw const phys_lines).cast(),
            );
        }
        if !self.is_alt_screen() {
            let raw = self.raw_history();
            self.retained_history = self.retained_history.min(lines).min(raw);
            let sb = self.scrollbar();
            let cur_offset = (raw as u64).saturating_sub(sb.offset) as usize;
            let max_offset = self.history_size();
            if cur_offset > max_offset {
                self.set_display_offset(max_offset);
            }
        }
        self.invalidate_caches();
        true
    }

    fn set_default_cursor(&mut self, shape: CursorShape, blinking: bool) -> bool {
        if self.default_cursor == (shape, blinking) {
            return false;
        }
        self.default_cursor = (shape, blinking);
        let style = to_ghostty_cursor_style(shape);
        unsafe {
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE,
                (&raw const style).cast(),
            );
            ghostty_terminal_set(
                self.term,
                GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK,
                (&raw const blinking).cast(),
            );
        }
        let mut cache = self.render.borrow_mut();
        cache.synced = false;
        cache.ensure_synced(self.term);
        cache.last_cursor_shape = from_ghostty_cursor_style(cache.cursor.visual_style);
        cache.last_cursor_blinking = cache.cursor.blinking;
        cache.cursor_dirty = false;
        true
    }

    fn modes(&self) -> TerminalModes {
        let alt_screen = self.is_alt_screen();
        let mut show_cursor = true;
        let mut kitty_bits: u8 = 0;
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_CURSOR_VISIBLE,
                (&raw mut show_cursor).cast(),
            );
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS,
                (&raw mut kitty_bits).cast(),
            );
        }
        let mouse_tracking = if self.get_mode(GHOSTTY_MODE_MOUSE_EVENT_ANY) {
            MouseTracking::Motion
        } else if self.get_mode(GHOSTTY_MODE_MOUSE_EVENT_BUTTON) {
            MouseTracking::Drag
        } else if self.get_mode(GHOSTTY_MODE_MOUSE_EVENT_NORMAL) {
            MouseTracking::Click
        } else {
            MouseTracking::Off
        };
        let mouse_encoding = if self.get_mode(GHOSTTY_MODE_MOUSE_FORMAT_SGR) {
            MouseEncoding::Sgr
        } else if self.get_mode(GHOSTTY_MODE_MOUSE_FORMAT_UTF8) {
            MouseEncoding::Utf8
        } else {
            MouseEncoding::Default
        };
        TerminalModes {
            alt_screen,
            show_cursor,
            app_cursor: self.get_mode(GHOSTTY_MODE_CURSOR_KEYS),
            bracketed_paste: self.get_mode(GHOSTTY_MODE_BRACKETED_PASTE),
            line_feed_new_line: self.get_mode(GHOSTTY_MODE_LINEFEED),
            alternate_scroll: self.get_mode(GHOSTTY_MODE_MOUSE_ALTERNATE_SCROLL),
            mouse_tracking,
            mouse_encoding,
            keyboard: KeyboardFlags::from_bits(u16::from(kitty_bits)),
        }
    }

    fn dimensions(&self) -> GridDimensions {
        let cols = self.cols();
        let rows = self.rows();
        if self.is_alt_screen() {
            return GridDimensions {
                columns: cols,
                screen_lines: rows,
                history_size: 0,
                display_offset: 0,
            };
        }
        let sb = self.scrollbar();
        let raw = sb.total.saturating_sub(sb.len) as usize;
        let history_size = raw.min(self.scrollback_limit).min(self.retained_history);
        let display_offset = (raw as u64)
            .saturating_sub(sb.offset)
            .min(history_size as u64) as usize;
        GridDimensions {
            columns: cols,
            screen_lines: rows,
            history_size,
            display_offset,
        }
    }

    fn cursor_point(&self) -> GridPoint {
        let mut x: u16 = 0;
        let mut y: u16 = 0;
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_CURSOR_X,
                (&raw mut x).cast(),
            );
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_CURSOR_Y,
                (&raw mut y).cast(),
            );
        }
        GridPoint::new(i32::from(y), usize::from(x))
    }

    #[cfg(test)]
    fn cursor_shape(&self) -> CursorShape {
        self.read_cursor_visual().0
    }

    fn cursor_blinking(&self) -> bool {
        self.read_cursor_visual().1
    }

    fn theme_reports_enabled(&self) -> bool {
        self.get_mode(GHOSTTY_MODE_REPORT_COLOR_SCHEME)
    }

    fn hyperlink_at(&self, point: GridPoint) -> Option<String> {
        let gp = self.to_ghostty_point(point)?;
        let mut gr = GhosttyGridRef::default();
        if unsafe { ghostty_terminal_grid_ref(self.term, gp, &raw mut gr) } != GHOSTTY_SUCCESS {
            return None;
        }
        read_grid_ref_hyperlink_uri(&gr)
    }

    fn snapshot(&self, snapshot: &mut GridSnapshot, context: usize) {
        let dims = self.dimensions();
        let columns = dims.columns;
        let screen_lines = dims.screen_lines;
        let history_size = dims.history_size;
        let display_offset = dims.display_offset;

        let max_above = context
            .min(history_size.saturating_sub(display_offset))
            .min(u16::MAX as usize) as u16;
        let max_below = context.min(display_offset).min(u16::MAX as usize) as u16;

        let mut cache = self.render.borrow_mut();
        cache.ensure_rows_decoded(self.term, columns);

        // 按需扩大 overscan：只有在视口首行是上一行软换行延续、或视口末行软换行到下一行时才额外抓取上下文行
        if max_above > 0 || max_below > 0 {
            let vp_start = cache
                .rows
                .iter()
                .position(|r| r.viewport_y == 0)
                .unwrap_or(0);
            let vp_end = (vp_start + screen_lines)
                .min(cache.rows.len())
                .saturating_sub(1);
            let need_above = if cache
                .rows
                .get(vp_start)
                .is_some_and(|r| r.wrap_continuation)
            {
                max_above
            } else {
                0
            };
            let need_below = if cache.rows.get(vp_end).is_some_and(|r| r.wrap) {
                max_below
            } else {
                0
            };
            if need_above > cache.overscan.above || need_below > cache.overscan.below {
                let want = GhosttyRenderStateOverscan {
                    above: need_above,
                    below: need_below,
                };
                unsafe {
                    ghostty_render_state_set(
                        cache.state,
                        GHOSTTY_RENDER_STATE_OPT_OVERSCAN,
                        (&raw const want).cast(),
                    );
                }
                cache.overscan = want;
                cache.synced = false;
                cache.rows_synced = false;
                cache.ensure_rows_decoded(self.term, columns);
            }
        }

        // 计算精确要填入快照的行范围：只沿着自动换行向上/向下扩展（与 AlacrittyKernel 一致）
        let view_top = -(display_offset as i32);
        let vp_start_idx = cache
            .rows
            .iter()
            .position(|r| r.viewport_y == 0)
            .unwrap_or(0);
        let vp_end_idx = (vp_start_idx + screen_lines)
            .min(cache.rows.len())
            .saturating_sub(1);
        let min_line = -(history_size as i32);
        let max_line = screen_lines as i32 - 1;

        let mut start_idx = vp_start_idx;
        while start_idx > 0
            && vp_start_idx - start_idx < context
            && view_top + cache.rows[start_idx - 1].viewport_y >= min_line
            && cache.rows[start_idx - 1].wrap
        {
            start_idx -= 1;
        }
        let mut end_idx = vp_end_idx;
        while end_idx + 1 < cache.rows.len()
            && end_idx - vp_end_idx < context
            && view_top + cache.rows[end_idx].viewport_y < max_line
            && cache.rows[end_idx].wrap
        {
            end_idx += 1;
        }

        snapshot.columns = columns;
        snapshot.screen_lines = screen_lines;
        snapshot.history_size = history_size;
        snapshot.display_offset = display_offset;
        snapshot.cells.clear();
        snapshot.wraps.clear();
        snapshot.graphemes.clear();
        snapshot.zerowidth.clear();
        snapshot.extras.clear();

        if cache.rows.is_empty() || start_idx > end_idx {
            snapshot.top = view_top;
        } else {
            snapshot.top = view_top + cache.rows[start_idx].viewport_y;
            let row_count = end_idx - start_idx + 1;
            let first_cell = cache.rows[start_idx].cells_start;
            let last_cell = cache.rows[end_idx].cells_start + columns;
            snapshot
                .cells
                .extend_from_slice(&cache.cells[first_cell..last_cell]);
            snapshot.wraps.reserve(row_count);
            for (rel_row, row) in cache.rows[start_idx..=end_idx].iter().enumerate() {
                snapshot.wraps.push(row.wrap);
                if row.graphemes_start < row.graphemes_end {
                    let base = rel_row * columns;
                    for &(col, zs, ze) in &cache.graphemes[row.graphemes_start..row.graphemes_end] {
                        let start = snapshot.zerowidth.len() as u32;
                        snapshot
                            .zerowidth
                            .extend_from_slice(&cache.zerowidth[zs as usize..ze as usize]);
                        let end = snapshot.zerowidth.len() as u32;
                        snapshot
                            .graphemes
                            .push((base + usize::from(col), start, end));
                    }
                }
            }
        }

        cache.ensure_images_synced(self.term);
        snapshot.images.clear();
        snapshot.images.extend(cache.placements.iter().cloned());
        snapshot.image_cell_size = self.cell_size_px;
        snapshot.images_generation = cache.placements_gen;

        let rs_cursor = cache.cursor;
        let rs_colors = cache.colors;
        // 同步缓存的光标通知状态（若本帧先调了 snapshot 而不是 cursor_blinking）
        if cache.cursor_dirty {
            let shape = from_ghostty_cursor_style(rs_cursor.visual_style);
            let blinking = rs_cursor.blinking;
            cache.cursor_dirty = false;
            if shape != cache.last_cursor_shape || blinking != cache.last_cursor_blinking {
                cache.last_cursor_shape = shape;
                cache.last_cursor_blinking = blinking;
                if !self.cb.suppress_replies {
                    self.cb.events.cursor_blinking_changed();
                }
            }
        }
        drop(cache);

        // 光标停在宽字符占位格时画在宽字符本身上：视口内直接用 RenderState 提供的 wide_tail，0 次额外 FFI
        let mut cursor_pt = self.cursor_point();
        if cursor_pt.column > 0 {
            if rs_cursor.viewport_has_value {
                if rs_cursor.wide_tail {
                    cursor_pt.column -= 1;
                }
            } else {
                let mut gr = GhosttyGridRef::default();
                let mut raw_cell: GhosttyCell = 0;
                let mut wide: c_int = GHOSTTY_CELL_WIDE_NARROW;
                unsafe {
                    if ghostty_terminal_grid_ref(
                        self.term,
                        GhosttyPoint::active(cursor_pt.column as u16, cursor_pt.line as u32),
                        &raw mut gr,
                    ) == GHOSTTY_SUCCESS
                        && ghostty_grid_ref_cell(&raw const gr, &raw mut raw_cell)
                            == GHOSTTY_SUCCESS
                    {
                        ghostty_cell_get(raw_cell, GHOSTTY_CELL_DATA_WIDE, (&raw mut wide).cast());
                    }
                }
                if wide == GHOSTTY_CELL_WIDE_SPACER_TAIL {
                    cursor_pt.column -= 1;
                }
            }
        }
        snapshot.cursor = Cursor {
            point: cursor_pt,
            shape: from_ghostty_cursor_style(rs_cursor.visual_style),
            visible: rs_cursor.visible,
        };
        snapshot.selection = self.selection_range();
        self.fill_overrides_from_colors(&mut snapshot.colors, &rs_colors);
        snapshot.modes = self.modes();
    }

    fn scroll_display(&mut self, scroll: Scroll) {
        let dims = self.dimensions();
        let target = match scroll {
            Scroll::Delta(lines) => (dims.display_offset as i64 + i64::from(lines))
                .clamp(0, dims.history_size as i64) as usize,
            Scroll::PageUp => dims
                .display_offset
                .saturating_add(dims.screen_lines)
                .min(dims.history_size),
            Scroll::PageDown => dims.display_offset.saturating_sub(dims.screen_lines),
            Scroll::Top => dims.history_size,
            Scroll::Bottom => 0,
            Scroll::Offset(offset) => offset.min(dims.history_size),
        };
        if target != dims.display_offset {
            self.set_display_offset(target);
        }
    }

    fn scroll_to(&mut self, point: GridPoint) {
        let dims = self.dimensions();
        let view_top = -(dims.display_offset as i32);
        let view_bottom = view_top + dims.screen_lines as i32 - 1;
        if point.line < view_top {
            let target = (-point.line).max(0) as usize;
            self.set_display_offset(target);
        } else if point.line > view_bottom {
            let target = (dims.screen_lines as i32 - 1 - point.line).max(0) as usize;
            self.set_display_offset(target);
        }
    }

    fn clear_buffer(&mut self) {
        let cursor = self.cursor_point();
        let cursor_line = cursor.line.max(0) as usize;
        self.set_display_offset(0);
        self.cb.suppress_replies = true;
        if cursor_line > 0 {
            let seq = format!("\x1b[{cursor_line}S\x1b[1;{}H", cursor.column + 1);
            unsafe {
                ghostty_terminal_vt_write(self.term, seq.as_ptr(), seq.len());
            }
            self.scrolled += cursor_line as i64;
        }
        unsafe {
            let clear_saved = b"\x1b[3J";
            ghostty_terminal_vt_write(self.term, clear_saved.as_ptr(), clear_saved.len());
        }
        self.cb.suppress_replies = false;
        self.retained_history = 0;
        self.selection = None;
        if !self.is_alt_screen() {
            self.reanchor_primary();
        }
        self.invalidate_caches();
    }

    fn start_selection(&mut self, kind: SelectionKind, point: GridPoint, side: Side) {
        self.selection = None;
        let (a_pt, a_side, e_pt, e_side) = match kind {
            SelectionKind::Simple | SelectionKind::Block => (point, side, point, side),
            SelectionKind::Semantic => {
                let Some((s, e)) = self.resolve_semantic_bounds(point) else {
                    return;
                };
                (s, Side::Left, e, Side::Right)
            }
            SelectionKind::Lines => {
                let Some((s, e)) = self.resolve_line_bounds(point) else {
                    return;
                };
                (s, Side::Left, e, Side::Right)
            }
        };
        let (Some(anchor), Some(end)) = (self.make_tracked(a_pt), self.make_tracked(e_pt)) else {
            return;
        };
        self.selection = Some(SelectionState {
            kind,
            anchor,
            anchor_side: a_side,
            end,
            end_side: e_side,
        });
    }

    fn update_selection(&mut self, point: GridPoint, side: Side) -> bool {
        let Some(kind) = self.selection.as_ref().map(|s| s.kind) else {
            return false;
        };
        match kind {
            SelectionKind::Simple | SelectionKind::Block => {
                let Some(gp) = self.to_ghostty_point(point) else {
                    return false;
                };
                let sel = self.selection.as_mut().unwrap();
                let res = unsafe { ghostty_tracked_grid_ref_set(sel.end, self.term, gp) };
                if res == GHOSTTY_SUCCESS {
                    sel.end_side = side;
                    true
                } else {
                    false
                }
            }
            SelectionKind::Semantic => {
                let Some(anchor_pt) = self
                    .selection
                    .as_ref()
                    .and_then(|s| self.resolve_tracked(s.anchor))
                else {
                    return false;
                };
                let (Some(a_gp), Some(p_gp)) = (
                    self.to_ghostty_point(anchor_pt),
                    self.to_ghostty_point(point),
                ) else {
                    return false;
                };
                let mut a_ref = GhosttyGridRef::default();
                let mut p_ref = GhosttyGridRef::default();
                if unsafe {
                    ghostty_terminal_grid_ref(self.term, a_gp, &raw mut a_ref) != GHOSTTY_SUCCESS
                        || ghostty_terminal_grid_ref(self.term, p_gp, &raw mut p_ref)
                            != GHOSTTY_SUCCESS
                } {
                    return false;
                }
                let (s_ref, e_ref) = if point >= anchor_pt {
                    (a_ref, p_ref)
                } else {
                    (p_ref, a_ref)
                };
                let opts = GhosttyTerminalSelectWordBetweenOptions::new(s_ref, e_ref);
                let mut found = GhosttySelection::default();
                let target_pt = if unsafe {
                    ghostty_terminal_select_word_between(self.term, &raw const opts, &raw mut found)
                } == GHOSTTY_SUCCESS
                {
                    let pick = if point >= anchor_pt {
                        &raw const found.end
                    } else {
                        &raw const found.start
                    };
                    let mut coord = GhosttyPointCoordinate::default();
                    unsafe {
                        ghostty_terminal_point_from_grid_ref(
                            self.term,
                            pick,
                            GHOSTTY_POINT_TAG_SCREEN,
                            &raw mut coord,
                        );
                    }
                    self.screen_coord_to_point(coord).unwrap_or(point)
                } else {
                    point
                };
                let Some(t_gp) = self.to_ghostty_point(target_pt) else {
                    return false;
                };
                let sel = self.selection.as_mut().unwrap();
                unsafe { ghostty_tracked_grid_ref_set(sel.end, self.term, t_gp) == GHOSTTY_SUCCESS }
            }
            SelectionKind::Lines => {
                let Some((l_start, l_end)) = self.resolve_line_bounds(point) else {
                    return false;
                };
                let Some(anchor_pt) = self
                    .selection
                    .as_ref()
                    .and_then(|s| self.resolve_tracked(s.anchor))
                else {
                    return false;
                };
                let target = if point >= anchor_pt { l_end } else { l_start };
                let Some(t_gp) = self.to_ghostty_point(target) else {
                    return false;
                };
                let sel = self.selection.as_mut().unwrap();
                unsafe { ghostty_tracked_grid_ref_set(sel.end, self.term, t_gp) == GHOSTTY_SUCCESS }
            }
        }
    }

    fn select_all(&mut self) {
        let dims = self.dimensions();
        if dims.columns == 0 || dims.screen_lines == 0 {
            return;
        }
        let top = GridPoint::new(-(dims.history_size as i32), 0);
        let bottom = GridPoint::new(dims.screen_lines as i32 - 1, dims.columns.saturating_sub(1));
        self.start_selection(SelectionKind::Simple, top, Side::Left);
        self.update_selection(bottom, Side::Right);
    }

    fn clear_selection(&mut self) {
        self.selection = None;
    }

    fn selection_is_empty(&self) -> bool {
        self.selection_range().is_none()
    }

    fn selection_text(&self) -> Option<String> {
        let range = self.selection_range()?;
        let start_gp = self.to_ghostty_point(range.start)?;
        let end_gp = self.to_ghostty_point(range.end)?;
        let mut sel = GhosttySelection {
            start: GhosttyGridRef::default(),
            end: GhosttyGridRef::default(),
            rectangle: range.block,
        };
        unsafe {
            if ghostty_terminal_grid_ref(self.term, start_gp, &raw mut sel.start) != GHOSTTY_SUCCESS
                || ghostty_terminal_grid_ref(self.term, end_gp, &raw mut sel.end) != GHOSTTY_SUCCESS
            {
                return None;
            }
        }
        let mut fmt: GhosttyFormatter = ptr::null_mut();
        if unsafe { ghostty_formatter_terminal_new(ptr::null(), &raw mut fmt, self.term) }
            != GHOSTTY_SUCCESS
        {
            return None;
        }
        let emit = GHOSTTY_FORMATTER_FORMAT_PLAIN;
        let unwrap = !range.block;
        let trim = true;
        unsafe {
            ghostty_formatter_set(fmt, GHOSTTY_FORMATTER_OPT_EMIT, (&raw const emit).cast());
            ghostty_formatter_set(
                fmt,
                GHOSTTY_FORMATTER_OPT_UNWRAP,
                (&raw const unwrap).cast(),
            );
            ghostty_formatter_set(fmt, GHOSTTY_FORMATTER_OPT_TRIM, (&raw const trim).cast());
            ghostty_formatter_set(
                fmt,
                GHOSTTY_FORMATTER_OPT_SELECTION,
                (&raw const sel).cast(),
            );
        }
        let mut ptr_out: *mut u8 = ptr::null_mut();
        let mut len_out: usize = 0;
        let res = unsafe {
            ghostty_formatter_format_alloc(fmt, ptr::null(), &raw mut ptr_out, &raw mut len_out)
        };
        unsafe {
            ghostty_formatter_free(fmt);
        }
        if res != GHOSTTY_SUCCESS {
            return None;
        }
        if ptr_out.is_null() || len_out == 0 {
            return Some(String::new());
        }
        let text = unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(ptr_out, len_out)).into_owned()
        };
        unsafe {
            ghostty_free(ptr::null(), ptr_out, len_out);
        }
        Some(text)
    }

    fn mark_cursor(&self) -> Option<GridMark> {
        if self.is_alt_screen() || !self.anchor_active {
            return None;
        }
        let cursor = self.cursor_point();
        Some(GridMark {
            line: i64::from(cursor.line) + self.scrolled,
            column: cursor.column,
            layout: self.layout_gen,
        })
    }

    fn resolve(&self, mark: &GridMark) -> Option<GridPoint> {
        if mark.layout != self.layout_gen || self.is_alt_screen() {
            return None;
        }
        let line = mark.line - self.scrolled;
        let top = -(self.history_size() as i64);
        let bottom = self.rows() as i64;
        (top <= line && line < bottom && mark.column < self.cols())
            .then(|| GridPoint::new(line as i32, mark.column))
    }

    fn scroll_position(&self) -> Option<ScrollPosition> {
        (!self.is_alt_screen() && self.anchor_active).then_some(ScrollPosition {
            scrolled: self.scrolled,
            layout: self.layout_gen,
        })
    }

    fn snapshot_lines(&self, snapshot: &mut GridSnapshot, top: i32, bottom: i32) {
        let dims = self.dimensions();
        let top = top.max(-(dims.history_size as i32));
        let bottom = bottom.min(dims.screen_lines as i32 - 1);
        snapshot.columns = dims.columns;
        snapshot.screen_lines = dims.screen_lines;
        snapshot.history_size = dims.history_size;
        snapshot.display_offset = dims.display_offset;
        snapshot.top = top;
        snapshot.cells.clear();
        snapshot.wraps.clear();
        snapshot.graphemes.clear();
        snapshot.zerowidth.clear();
        snapshot.extras.clear();
        if bottom < top {
            return;
        }
        let rows = (bottom - top + 1) as usize;
        let cols = dims.columns;
        snapshot.cells.reserve(rows * cols);
        snapshot.wraps.reserve(rows);
        let layout = CellLayout::get();

        for line in top..=bottom {
            let base = snapshot.cells.len();
            let Some(p0) = self.to_ghostty_point(GridPoint::new(line, 0)) else {
                snapshot.wraps.push(false);
                snapshot
                    .cells
                    .extend(std::iter::repeat_n(Cell::default(), cols));
                continue;
            };
            let mut gr0 = GhosttyGridRef::default();
            let mut raw_row: GhosttyRow = 0;
            let mut wrap = false;
            let mut row_hyperlink = false;
            unsafe {
                if ghostty_terminal_grid_ref(self.term, p0, &raw mut gr0) == GHOSTTY_SUCCESS
                    && ghostty_grid_ref_row(&raw const gr0, &raw mut raw_row) == GHOSTTY_SUCCESS
                {
                    ghostty_row_get(raw_row, GHOSTTY_ROW_DATA_WRAP, (&raw mut wrap).cast());
                    ghostty_row_get(
                        raw_row,
                        GHOSTTY_ROW_DATA_HYPERLINK,
                        (&raw mut row_hyperlink).cast(),
                    );
                }
            }
            snapshot.wraps.push(wrap);

            // 若整行包含超链接，经 formatter 一次性取得精确的 (id, uri) 列表
            let row_links = if row_hyperlink {
                self.row_hyperlink_ids(line, cols)
            } else {
                Vec::new()
            };

            for col in 0..cols {
                let Some(gp) = self.to_ghostty_point(GridPoint::new(line, col)) else {
                    snapshot.cells.push(Cell::default());
                    continue;
                };
                let mut gr = GhosttyGridRef::default();
                let mut raw_cell: GhosttyCell = 0;
                if unsafe {
                    ghostty_terminal_grid_ref(self.term, gp, &raw mut gr) != GHOSTTY_SUCCESS
                        || ghostty_grid_ref_cell(&raw const gr, &raw mut raw_cell)
                            != GHOSTTY_SUCCESS
                } {
                    snapshot.cells.push(Cell::default());
                    continue;
                }

                let tag = layout.content_tag.extract(raw_cell) as c_int;
                let wide = layout.wide.extract(raw_cell) as c_int;
                let style_id = layout.style_id.extract(raw_cell) as u16;
                let has_link = layout.hyperlink.extract(raw_cell) != 0;

                let mut flags = CellFlags::empty();
                match wide {
                    GHOSTTY_CELL_WIDE_WIDE => flags |= CellFlags::WIDE,
                    GHOSTTY_CELL_WIDE_SPACER_TAIL => flags |= CellFlags::WIDE_SPACER,
                    GHOSTTY_CELL_WIDE_SPACER_HEAD => flags |= CellFlags::LEADING_WIDE_SPACER,
                    _ => {}
                }
                if has_link {
                    flags |= CellFlags::HYPERLINK;
                }

                let mut c = ' ';
                let mut bg_override = None;
                match tag {
                    GHOSTTY_CELL_CONTENT_CODEPOINT => {
                        let cp = layout.content_codepoint.extract(raw_cell) as u32;
                        if cp != 0 {
                            c = char::from_u32(cp).unwrap_or(' ');
                        }
                    }
                    GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME => {
                        let cp = layout.content_codepoint.extract(raw_cell) as u32;
                        if cp != 0 {
                            c = char::from_u32(cp).unwrap_or(' ');
                        }
                        let start = snapshot.zerowidth.len() as u32;
                        read_grid_ref_zerowidth(&gr, &mut snapshot.zerowidth);
                        let end = snapshot.zerowidth.len() as u32;
                        if end > start {
                            flags |= CellFlags::GRAPHEME;
                            snapshot.graphemes.push((base + col, start, end));
                        }
                    }
                    GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE => {
                        bg_override = Some(Color::Indexed(
                            layout.content_palette.extract(raw_cell) as u8,
                        ));
                    }
                    GHOSTTY_CELL_CONTENT_BG_COLOR_RGB => {
                        bg_override = Some(Color::Rgb(Rgb {
                            r: layout.content_rgb_r.extract(raw_cell) as u8,
                            g: layout.content_rgb_g.extract(raw_cell) as u8,
                            b: layout.content_rgb_b.extract(raw_cell) as u8,
                        }));
                    }
                    _ => {}
                }

                let mut extra = CellExtra::default();
                let (fg, bg, style_flags) = if style_id != 0 {
                    let mut st = GhosttyStyle::default();
                    unsafe {
                        ghostty_grid_ref_style(&raw const gr, &raw mut st);
                    }
                    let d = decode_style(&st);
                    extra.underline_color = decode_underline_color(&st.underline_color);
                    (d.fg, d.bg, d.flags)
                } else {
                    (Color::Foreground, Color::Background, CellFlags::empty())
                };

                if has_link && let Some(uri) = read_grid_ref_hyperlink_uri(&gr) {
                    let id = row_links
                        .iter()
                        .find(|h| h.uri == uri)
                        .map(|h| h.id.clone())
                        .unwrap_or_default();
                    extra.hyperlink = Some(Hyperlink { id, uri });
                }

                snapshot.cells.push(Cell {
                    c,
                    fg,
                    bg: bg_override.unwrap_or(bg),
                    flags: flags | style_flags,
                });
                if !extra.is_empty() {
                    snapshot.extras.push((base + col, extra));
                }
            }
        }
    }

    fn cursor_pen(&self) -> (Cell, CellExtra) {
        let mut st = GhosttyStyle::default();
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_CURSOR_SGR_STYLE,
                (&raw mut st).cast(),
            );
        }
        let d = decode_style(&st);
        let cell = Cell {
            c: ' ',
            fg: d.fg,
            bg: d.bg,
            flags: d.flags,
        };
        let vt = Self::format_vt(self.term, GHOSTTY_FORMATTER_EXTRA_HYPERLINK, None);
        let extra = CellExtra {
            underline_color: decode_underline_color(&st.underline_color),
            hyperlink: parse_trailing_cursor_osc8(&vt),
        };
        (cell, extra)
    }

    fn hidden_state(&mut self) -> HiddenState {
        let rows = self.rows();
        let cols = self.cols();
        let cursor = self.cursor_point();
        let mut pending_wrap = false;
        let mut show_cursor = true;
        let mut st = GhosttyStyle::default();
        unsafe {
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP,
                (&raw mut pending_wrap).cast(),
            );
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_CURSOR_VISIBLE,
                (&raw mut show_cursor).cast(),
            );
            ghostty_terminal_get(
                self.term,
                GHOSTTY_TERMINAL_DATA_CURSOR_SGR_STYLE,
                (&raw mut st).cast(),
            );
        }
        let d = decode_style(&st);
        let pen = Cell {
            c: ' ',
            fg: d.fg,
            bg: d.bg,
            flags: d.flags,
        };

        // 经 formatter(VT) 一次性提取滚动区域、制表位、字符集、SO 移位与当前光标的超链接
        let vt = Self::format_vt(
            self.term,
            GHOSTTY_FORMATTER_EXTRA_SCROLLING_REGION
                | GHOSTTY_FORMATTER_EXTRA_TABSTOPS
                | GHOSTTY_FORMATTER_EXTRA_HYPERLINK
                | GHOSTTY_FORMATTER_EXTRA_CHARSETS,
            None,
        );
        let scroll_region = parse_scroll_region(&vt, rows);
        let tabs = parse_tabs(&vt, cols);
        let (charsets, shifted) = parse_charsets_and_shift(&vt);
        let pen_extra = CellExtra {
            underline_color: decode_underline_color(&st.underline_color),
            hyperlink: parse_trailing_cursor_osc8(&vt),
        };

        // 经只读克隆体执行 DECRC（ESC 8）读取 DECSC 存下的光标，完全不改动实时终端
        let saved = self.probe_saved_cursor();

        let cur_visual = self.read_cursor_visual();
        let cursor_style = (cur_visual != self.default_cursor).then_some(cur_visual);
        let colors = self.read_color_overrides();

        HiddenState {
            cursor,
            pending_wrap,
            pen,
            pen_extra,
            saved,
            charsets,
            shifted,
            scroll_region,
            tabs,
            origin: self.get_mode(GHOSTTY_MODE_ORIGIN),
            autowrap: self.get_mode(GHOSTTY_MODE_WRAPAROUND),
            insert: self.get_mode(GHOSTTY_MODE_INSERT),
            line_feed_new_line: self.get_mode(GHOSTTY_MODE_LINEFEED),
            grapheme_cluster: self.get_mode(GHOSTTY_MODE_GRAPHEME_CLUSTER),
            show_cursor,
            cursor_style,
            colors,
        }
    }

    fn with_primary_screen(&mut self, f: &mut dyn FnMut(&Self)) {
        if !self.is_alt_screen() {
            return;
        }
        let Some(clone) = self.clone_raw_terminal() else {
            return;
        };
        // 在克隆体上退出备用屏幕，切回主屏幕（实时终端丝毫不动）
        unsafe {
            let exit_alt = b"\x1b[?1049l";
            ghostty_terminal_vt_write(clone, exit_alt.as_ptr(), exit_alt.len());
        }
        let mut primary = Self::from_raw(
            clone,
            self.scrollback_limit,
            self.cell_size_px,
            self.cb.events.clone(),
        );
        primary.palette = self.palette.clone();
        primary.default_palette_rgb = self.default_palette_rgb;
        primary.default_cursor = self.default_cursor;
        // 同步主屏幕在切入备用屏幕前已累计的滚动计数与可见历史
        let raw = primary.raw_history();
        primary.retained_history = raw.min(self.scrollback_limit);
        primary.layout_gen = self.layout_gen;
        primary.scrolled = self.scrolled;
        // 若主屏幕切入备用屏幕前的同一段输出里有上移还未结清，用当前活着的 anchor 补差值
        if self.anchor_active {
            let mut pt = GhosttyPointCoordinate::default();
            if unsafe {
                ghostty_tracked_grid_ref_point(self.anchor, GHOSTTY_POINT_TAG_SCREEN, &raw mut pt)
            } == GHOSTTY_SUCCESS
                && let Some(delta) = raw.checked_sub(pt.y as usize)
            {
                primary.scrolled += delta as i64;
                primary.retained_history = self
                    .retained_history
                    .saturating_add(delta)
                    .min(self.scrollback_limit)
                    .min(raw);
            }
        }
        f(&primary);
    }
}

impl GhosttyKernel {
    fn probe_saved_cursor(&self) -> SavedCursor {
        let Some(clone) = self.clone_raw_terminal() else {
            return SavedCursor::default();
        };
        unsafe {
            let decrc = b"\x1b8";
            ghostty_terminal_vt_write(clone, decrc.as_ptr(), decrc.len());
        }
        let mut x: u16 = 0;
        let mut y: u16 = 0;
        let mut st = GhosttyStyle::default();
        unsafe {
            ghostty_terminal_get(clone, GHOSTTY_TERMINAL_DATA_CURSOR_X, (&raw mut x).cast());
            ghostty_terminal_get(clone, GHOSTTY_TERMINAL_DATA_CURSOR_Y, (&raw mut y).cast());
            ghostty_terminal_get(
                clone,
                GHOSTTY_TERMINAL_DATA_CURSOR_SGR_STYLE,
                (&raw mut st).cast(),
            );
        }
        let d = decode_style(&st);
        let vt = Self::format_vt(
            clone,
            GHOSTTY_FORMATTER_EXTRA_HYPERLINK | GHOSTTY_FORMATTER_EXTRA_CHARSETS,
            None,
        );
        let (charsets, _) = parse_charsets_and_shift(&vt);
        let hyperlink = parse_trailing_cursor_osc8(&vt);
        unsafe {
            ghostty_terminal_free(clone);
        }
        SavedCursor {
            point: GridPoint::new(i32::from(y), usize::from(x)),
            pen: Cell {
                c: ' ',
                fg: d.fg,
                bg: d.bg,
                flags: d.flags,
            },
            pen_extra: CellExtra {
                underline_color: decode_underline_color(&st.underline_color),
                hyperlink,
            },
            charsets,
        }
    }
}

// ============================================================ 样式、颜色、组合字符与 VT 解析辅助

#[derive(Clone, Copy)]
struct DecodedStyle {
    fg: Color,
    bg: Color,
    flags: CellFlags,
}

impl DecodedStyle {
    const DEFAULT: Self = Self {
        fg: Color::Foreground,
        bg: Color::Background,
        flags: CellFlags::empty(),
    };
}

#[inline]
fn decode_style(st: &GhosttyStyle) -> DecodedStyle {
    let fg = match st.fg_color.tag {
        GHOSTTY_STYLE_COLOR_PALETTE => Color::Indexed(unsafe { st.fg_color.value.palette }),
        GHOSTTY_STYLE_COLOR_RGB => Color::Rgb(from_ghostty_rgb(unsafe { st.fg_color.value.rgb })),
        _ => Color::Foreground,
    };
    let bg = match st.bg_color.tag {
        GHOSTTY_STYLE_COLOR_PALETTE => Color::Indexed(unsafe { st.bg_color.value.palette }),
        GHOSTTY_STYLE_COLOR_RGB => Color::Rgb(from_ghostty_rgb(unsafe { st.bg_color.value.rgb })),
        _ => Color::Background,
    };
    let mut flags = CellFlags::empty();
    if st.flags & GHOSTTY_STYLE_FLAG_BOLD != 0 {
        flags |= CellFlags::BOLD;
    }
    if st.flags & GHOSTTY_STYLE_FLAG_ITALIC != 0 {
        flags |= CellFlags::ITALIC;
    }
    if st.flags & GHOSTTY_STYLE_FLAG_FAINT != 0 {
        flags |= CellFlags::DIM;
    }
    if st.flags & GHOSTTY_STYLE_FLAG_INVERSE != 0 {
        flags |= CellFlags::INVERSE;
    }
    if st.flags & GHOSTTY_STYLE_FLAG_INVISIBLE != 0 {
        flags |= CellFlags::HIDDEN;
    }
    if st.flags & GHOSTTY_STYLE_FLAG_STRIKETHROUGH != 0 {
        flags |= CellFlags::STRIKEOUT;
    }
    match st.underline_style() {
        GHOSTTY_SGR_UNDERLINE_SINGLE => flags |= CellFlags::UNDERLINE,
        GHOSTTY_SGR_UNDERLINE_DOUBLE => flags |= CellFlags::DOUBLE_UNDERLINE,
        GHOSTTY_SGR_UNDERLINE_CURLY => flags |= CellFlags::UNDERCURL,
        GHOSTTY_SGR_UNDERLINE_DOTTED => flags |= CellFlags::DOTTED_UNDERLINE,
        GHOSTTY_SGR_UNDERLINE_DASHED => flags |= CellFlags::DASHED_UNDERLINE,
        _ => {}
    }
    DecodedStyle { fg, bg, flags }
}

#[inline]
fn decode_underline_color(c: &GhosttyStyleColor) -> Option<Color> {
    match c.tag {
        GHOSTTY_STYLE_COLOR_PALETTE => Some(Color::Indexed(unsafe { c.value.palette })),
        GHOSTTY_STYLE_COLOR_RGB => Some(Color::Rgb(from_ghostty_rgb(unsafe { c.value.rgb }))),
        _ => None,
    }
}

#[inline]
fn to_ghostty_rgb(rgb: Rgb) -> GhosttyColorRgb {
    GhosttyColorRgb {
        r: rgb.r,
        g: rgb.g,
        b: rgb.b,
    }
}

#[inline]
fn from_ghostty_rgb(rgb: GhosttyColorRgb) -> Rgb {
    Rgb {
        r: rgb.r,
        g: rgb.g,
        b: rgb.b,
    }
}

fn palette_to_ghostty(palette: &Palette) -> [GhosttyColorRgb; 256] {
    std::array::from_fn(|i| to_ghostty_rgb(palette.indexed(i as u8)))
}

#[inline]
fn to_ghostty_cursor_style(shape: CursorShape) -> GhosttyCursorStyle {
    match shape {
        CursorShape::Block => GHOSTTY_CURSOR_STYLE_BLOCK,
        CursorShape::Bar => GHOSTTY_CURSOR_STYLE_BAR,
        CursorShape::Underline => GHOSTTY_CURSOR_STYLE_UNDERLINE,
    }
}

#[inline]
fn from_ghostty_cursor_style(style: GhosttyCursorStyle) -> CursorShape {
    match style {
        GHOSTTY_CURSOR_STYLE_BAR => CursorShape::Bar,
        GHOSTTY_CURSOR_STYLE_UNDERLINE => CursorShape::Underline,
        _ => CursorShape::Block,
    }
}

fn push_scan_row(
    scan: &ScanWindow,
    line: i32,
    columns: Range<usize>,
    layout: &CellLayout,
    text: &mut String,
    mut cells: Option<&mut Vec<(usize, GridPoint)>>,
) {
    let row_idx = (line - scan.top_line) as usize;
    let row = scan.rows[row_idx];
    if row.cells_ptr.is_null() {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(row.cells_ptr, row.cells_len) };
    let end = columns.end.min(slice.len());
    if columns.start >= end {
        return;
    }
    text.reserve(end - columns.start);
    if cells.is_none() {
        // 无格子映射热路径（全量搜索扫描）：直接写入 UTF-8 缓冲，对 ASCII 与空位快速处理
        let mut raw_slice = &slice[columns.start..end];
        // 若未跨行续接需求之外，尾部 raw_cell == 0 仍需输出空格，但可一次性填充
        let mut trailing_zeros = 0usize;
        while raw_slice.last() == Some(&0) {
            trailing_zeros += 1;
            raw_slice = &raw_slice[..raw_slice.len() - 1];
        }
        for (offset, &raw_cell) in raw_slice.iter().enumerate() {
            if raw_cell == 0 {
                text.push(' ');
                continue;
            }
            let wide = layout.wide.extract(raw_cell) as c_int;
            if wide == GHOSTTY_CELL_WIDE_SPACER_TAIL || wide == GHOSTTY_CELL_WIDE_SPACER_HEAD {
                continue;
            }
            let tag = layout.content_tag.extract(raw_cell) as c_int;
            if tag == GHOSTTY_CELL_CONTENT_CODEPOINT
                || tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME
            {
                let cp = layout.content_codepoint.extract(raw_cell) as u32;
                if cp == 0 {
                    text.push(' ');
                } else if cp < 0x80 {
                    text.push(cp as u8 as char);
                } else {
                    text.push(char::from_u32(cp).unwrap_or(' '));
                }
                if tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
                    text.extend(scan.zerowidth(row_idx, columns.start + offset));
                }
            } else {
                text.push(' ');
            }
        }
        if trailing_zeros > 0 {
            let new_len = text.len() + trailing_zeros;
            // SAFETY: 0x20 是合法单字节 ASCII 空格
            unsafe {
                text.as_mut_vec().resize(new_len, b' ');
            }
        }
        return;
    }
    for (offset, &raw_cell) in slice[columns.start..end].iter().enumerate() {
        if raw_cell == 0 {
            if let Some(out_cells) = cells.as_deref_mut() {
                out_cells.push((text.len(), GridPoint::new(line, columns.start + offset)));
            }
            text.push(' ');
            continue;
        }
        let wide = layout.wide.extract(raw_cell) as c_int;
        if wide == GHOSTTY_CELL_WIDE_SPACER_TAIL || wide == GHOSTTY_CELL_WIDE_SPACER_HEAD {
            continue;
        }
        let col = columns.start + offset;
        if let Some(out_cells) = cells.as_deref_mut() {
            out_cells.push((text.len(), GridPoint::new(line, col)));
        }
        let tag = layout.content_tag.extract(raw_cell) as c_int;
        if tag == GHOSTTY_CELL_CONTENT_CODEPOINT || tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
            let cp = layout.content_codepoint.extract(raw_cell) as u32;
            text.push(if cp == 0 {
                ' '
            } else {
                char::from_u32(cp).unwrap_or(' ')
            });
            if tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
                text.extend(scan.zerowidth(row_idx, col));
            }
        } else {
            text.push(' ');
        }
    }
}

/// 将视口定位到绝对屏幕行 `row`：根据与顶部和底部的距离选择近端路径，避免在大型回滚底部操作时从页表头遍历。
unsafe fn scroll_viewport_to_row_fast(term: GhosttyTerminal, row: usize, raw_history: usize) {
    let from_bottom = raw_history.saturating_sub(row);
    unsafe {
        if from_bottom == 0 {
            ghostty_terminal_scroll_viewport(term, GhosttyTerminalScrollViewport::bottom());
        } else if from_bottom <= row {
            ghostty_terminal_scroll_viewport(term, GhosttyTerminalScrollViewport::bottom());
            ghostty_terminal_scroll_viewport(
                term,
                GhosttyTerminalScrollViewport::delta(-(from_bottom as isize)),
            );
        } else {
            ghostty_terminal_scroll_viewport(term, GhosttyTerminalScrollViewport::row(row));
        }
    }
}

fn params_contain_2026(params: &[u8]) -> bool {
    params.split(|&b| b == b';').any(|p| p == b"2026")
}

fn read_render_cell_zerowidth(cells: GhosttyRenderStateRowCells, col: u16, out: &mut Vec<char>) {
    let mut stack = [0u32; 16];
    let mut buf = GhosttyCodepointBuffer {
        ptr: stack.as_mut_ptr(),
        cap: stack.len(),
        len: 0,
    };
    let res = unsafe {
        ghostty_render_state_row_cells_select(cells, col);
        ghostty_render_state_row_cells_get(
            cells,
            GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
            (&raw mut buf).cast(),
        )
    };
    if res == GHOSTTY_SUCCESS {
        for &cp in &stack[1..buf.len.min(stack.len())] {
            if let Some(ch) = char::from_u32(cp) {
                out.push(ch);
            }
        }
    } else if res == GHOSTTY_OUT_OF_SPACE && buf.len > 1 {
        let mut heap = vec![0u32; buf.len];
        let mut hbuf = GhosttyCodepointBuffer {
            ptr: heap.as_mut_ptr(),
            cap: heap.len(),
            len: 0,
        };
        if unsafe {
            ghostty_render_state_row_cells_get(
                cells,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
                (&raw mut hbuf).cast(),
            )
        } == GHOSTTY_SUCCESS
        {
            for &cp in &heap[1..hbuf.len.min(heap.len())] {
                if let Some(ch) = char::from_u32(cp) {
                    out.push(ch);
                }
            }
        }
    }
}

fn read_grid_ref_zerowidth(gr: &GhosttyGridRef, out: &mut Vec<char>) {
    let mut stack = [0u32; 16];
    let mut written: usize = 0;
    let res = unsafe {
        ghostty_grid_ref_graphemes(gr, stack.as_mut_ptr(), stack.len(), &raw mut written)
    };
    if res == GHOSTTY_SUCCESS {
        for &cp in &stack[1..written.min(stack.len())] {
            if let Some(ch) = char::from_u32(cp) {
                out.push(ch);
            }
        }
    } else if res == GHOSTTY_OUT_OF_SPACE && written > 1 {
        let mut heap = vec![0u32; written];
        let mut n = 0usize;
        if unsafe { ghostty_grid_ref_graphemes(gr, heap.as_mut_ptr(), heap.len(), &raw mut n) }
            == GHOSTTY_SUCCESS
        {
            for &cp in &heap[1..n.min(heap.len())] {
                if let Some(ch) = char::from_u32(cp) {
                    out.push(ch);
                }
            }
        }
    }
}

fn read_grid_ref_hyperlink_uri(gr: &GhosttyGridRef) -> Option<String> {
    let mut stack = [0u8; 256];
    let mut written: usize = 0;
    let res = unsafe {
        ghostty_grid_ref_hyperlink_uri(gr, stack.as_mut_ptr(), stack.len(), &raw mut written)
    };
    if res == GHOSTTY_SUCCESS {
        if written == 0 {
            return None;
        }
        return Some(String::from_utf8_lossy(&stack[..written]).into_owned());
    }
    if res == GHOSTTY_OUT_OF_SPACE && written > 0 {
        let mut heap = vec![0u8; written];
        let mut n = 0usize;
        if unsafe { ghostty_grid_ref_hyperlink_uri(gr, heap.as_mut_ptr(), heap.len(), &raw mut n) }
            == GHOSTTY_SUCCESS
            && n > 0
        {
            return Some(String::from_utf8_lossy(&heap[..n]).into_owned());
        }
    }
    None
}

// ============================================================ 解析 GhosttyFormatter(VT) 尾部额外状态

/// 提取字符串中出现的所有非空 OSC 8 超链接（按出现顺序）。
fn parse_all_osc8(vt: &str) -> Vec<Hyperlink> {
    let mut out = Vec::new();
    let mut rest = vt;
    while let Some(idx) = rest.find("\x1b]8;") {
        rest = &rest[idx + 4..];
        let Some(end) = rest.find("\x1b\\").or_else(|| rest.find('\x07')) else {
            break;
        };
        let payload = &rest[..end];
        if let Some((params, uri)) = payload.split_once(';')
            && !uri.is_empty()
        {
            let id = params
                .split(':')
                .find_map(|kv| kv.strip_prefix("id="))
                .unwrap_or("")
                .to_string();
            out.push(Hyperlink {
                id,
                uri: uri.to_string(),
            });
        }
        rest = &rest[end..];
    }
    out
}

/// 读取 `formatter(VT)` 末尾光标上正在开着的 OSC 8 超链接（若最后一个 OSC 8 是关闭 `\x1b]8;;\x1b\\` 则为 `None`）。
fn parse_trailing_cursor_osc8(vt: &str) -> Option<Hyperlink> {
    let idx = vt.rfind("\x1b]8;")?;
    let rest = &vt[idx + 4..];
    let end = rest.find("\x1b\\").or_else(|| rest.find('\x07'))?;
    let (params, uri) = rest[..end].split_once(';')?;
    if uri.is_empty() {
        return None;
    }
    let id = params
        .split(':')
        .find_map(|kv| kv.strip_prefix("id="))
        .unwrap_or("")
        .to_string();
    Some(Hyperlink {
        id,
        uri: uri.to_string(),
    })
}

/// 从 `formatter(VT)` 尾部解析滚动区域 `\x1b[{top};{bot}r`（没设过时返回 `0..rows`）。
fn parse_scroll_region(vt: &str, rows: usize) -> Range<usize> {
    let mut pos = vt.len();
    while let Some(idx) = vt[..pos].rfind("\x1b[") {
        let rest = &vt[idx + 2..];
        let end = rest
            .bytes()
            .position(|b| !b.is_ascii_digit() && b != b';')
            .unwrap_or(rest.len());
        if rest.as_bytes().get(end) == Some(&b'r') {
            let params = &rest[..end];
            if let Some((t, b)) = params.split_once(';')
                && let (Ok(top), Ok(bot)) = (t.parse::<usize>(), b.parse::<usize>())
                && top >= 1
                && bot <= rows
                && top <= bot
            {
                return (top - 1)..bot;
            }
        }
        pos = idx;
    }
    0..rows
}

/// 从 `formatter(VT)` 头部解析制表位 `\x1b[3g(\x1b[{col1}G\x1bH)*`；与默认相同时返回 `None`。
fn parse_tabs(vt: &str, columns: usize) -> Option<Vec<usize>> {
    let idx = vt.find("\x1b[3g")?;
    let mut rest = &vt[idx + 4..];
    let mut stops = Vec::new();
    while let Some(after_csi) = rest.strip_prefix("\x1b[") {
        let digits = after_csi.bytes().take_while(|b| b.is_ascii_digit()).count();
        let after_num = &after_csi[digits..];
        let Some(after_hts) = after_num.strip_prefix("G\x1bH") else {
            break;
        };
        if let Ok(col1) = after_csi[..digits].parse::<usize>()
            && col1 >= 1
        {
            stops.push(col1 - 1);
        }
        rest = after_hts;
    }
    let last = columns.saturating_sub(1);
    stops.retain(|&c| c < last);
    let mut default = crate::dump::default_tabs(columns);
    default.retain(|&c| c < last);
    (stops != default).then_some(stops)
}

/// 从 `formatter(VT)` 尾部解析 G0–G3 是否为 DEC 画线字符集（`ESC ( 0` 等）及是否处于 SO（G1，`0x0e`）。
fn parse_charsets_and_shift(vt: &str) -> ([bool; 4], bool) {
    let mut charsets = [false; 4];
    let mut shifted = false;
    // 只扫描尾部（最多最后 64 字节即可覆盖全部字符集指令，避免扫进普通屏幕文字）
    let tail_start = vt.len().saturating_sub(64);
    let tail = vt.as_bytes();
    let mut i = tail_start;
    while i < tail.len() {
        if tail[i] == 0x1b && i + 2 < tail.len() {
            let slot = match tail[i + 1] {
                b'(' => Some(0),
                b')' => Some(1),
                b'*' => Some(2),
                b'+' => Some(3),
                _ => None,
            };
            if let Some(s) = slot {
                charsets[s] = tail[i + 2] == b'0';
                i += 3;
                continue;
            }
        } else if tail[i] == 0x0e {
            shifted = true;
        } else if tail[i] == 0x0f {
            shifted = false;
        }
        i += 1;
    }
    (charsets, shifted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::ColorSlot;

    fn snapshot(kernel: &GhosttyKernel, context: usize) -> GridSnapshot {
        let mut snapshot = GridSnapshot::default();
        kernel.snapshot(&mut snapshot, context);
        snapshot
    }

    #[test]
    fn ghostty_snapshot_converts_cells_and_state() {
        let mut kernel = GhosttyKernel::for_test(10, 3, 100);
        kernel.advance(
            "\x1b[1;3;31;48;5;200mA\x1b[0m中e\u{301}\x1b]8;;https://x\x1b\\L\x1b]8;;\x1b\\\x1b[38;2;1;2;3;4:3m!\x1b[0m"
                .as_bytes(),
        );
        kernel.advance(b"\x1b]4;1;rgb:01/02/03\x07\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[5 q");
        kernel.start_selection(SelectionKind::Simple, GridPoint::new(0, 1), Side::Left);
        kernel.update_selection(GridPoint::new(0, 2), Side::Right);
        let s = snapshot(&kernel, 0);
        let at = |column| *s.cell(GridPoint::new(0, column)).unwrap();
        let a = at(0);
        assert_eq!(a.c, 'A');
        assert_eq!(a.fg, Color::Indexed(1));
        assert_eq!(a.bg, Color::Indexed(200));
        assert!(a.flags.contains(CellFlags::BOLD | CellFlags::ITALIC));
        assert!(at(1).is_wide() && at(2).is_spacer());
        assert_eq!(at(1).width(), 2);
        assert!(at(3).flags.contains(CellFlags::GRAPHEME));
        assert_eq!(s.zerowidth(GridPoint::new(0, 3)), &['\u{301}']);
        assert!(at(4).flags.contains(CellFlags::HYPERLINK));
        assert_eq!(
            kernel.hyperlink_at(GridPoint::new(0, 4)).as_deref(),
            Some("https://x")
        );
        let bang = at(5);
        assert_eq!(bang.fg, Color::Rgb(Rgb { r: 1, g: 2, b: 3 }));
        assert!(bang.flags.contains(CellFlags::UNDERCURL));
        assert_eq!(at(6), Cell::default());
        assert_eq!(s.cursor().point, GridPoint::new(0, 6));
        assert_eq!(s.cursor().shape, CursorShape::Bar);
        assert!(s.cursor().visible);
        let selection = s.selection().unwrap();
        assert_eq!(
            (selection.start, selection.end),
            (GridPoint::new(0, 1), GridPoint::new(0, 2))
        );
        assert_eq!(
            s.colors().get(ColorSlot::Indexed(1)),
            Some(Rgb { r: 1, g: 2, b: 3 })
        );
        let modes = s.modes();
        assert!(modes.bracketed_paste && !modes.alt_screen);
        assert_eq!(modes.mouse_tracking, MouseTracking::Drag);
        assert_eq!(modes.mouse_encoding, MouseEncoding::Sgr);
        assert_eq!(kernel.selection_text().as_deref(), Some("中"));
    }

    #[test]
    fn ghostty_snapshot_context_follows_wrapped_lines() {
        let mut kernel = GhosttyKernel::for_test(4, 2, 100);
        kernel.advance(b"0123456789abcdefgh\r\nxy\r\nz");
        kernel.scroll_display(Scroll::Delta(3));
        let s = snapshot(&kernel, 0);
        assert_eq!(s.lines(), -3..=-2);
        let s = snapshot(&kernel, 1);
        assert_eq!(s.lines(), -4..=-1);
        let s = snapshot(&kernel, 10);
        assert_eq!(s.lines(), -5..=-1);
        let mut text = String::new();
        for line in s.lines() {
            s.push_text(line, 0..4, &mut text, None);
        }
        assert_eq!(text.trim_end(), "0123456789abcdefgh");
        assert_eq!(s.line_of_row(0), -3);
        kernel.scroll_display(Scroll::Bottom);
        assert_eq!(snapshot(&kernel, 10).lines(), 0..=1);
    }

    #[test]
    fn ghostty_replies_are_kept_in_order() {
        let mut kernel = GhosttyKernel::for_test(10, 3, 100);
        kernel.set_palette(&Palette::default_dark());
        kernel.advance(b"\x1b]11;?\x07\x1b[c\x1b[?u\x1b[?2031$p");
        let replies = kernel.take_replies().unwrap();
        assert!(
            replies.starts_with("\x1b]11;rgb:1e1e/1e1e/1f1f\x07\x1b[?")
                && replies.ends_with("\x1b[?0u\x1b[?2031;2$y"),
            "{replies:?}"
        );
        assert_eq!(kernel.take_replies(), None);
        kernel.inject(b"\x1b[c");
        assert_eq!(kernel.take_replies(), None);
    }

    #[test]
    fn ghostty_idle_compression_reclaims_memory_and_preserves_history() {
        use termlet_ghostty_sys::{GHOSTTY_TERMINAL_DATA_MEMORY_USAGE, GhosttyTerminalMemoryUsage};

        let mut kernel = GhosttyKernel::for_test(80, 24, 5_000);
        assert_eq!(kernel.idle_deadline(), None);

        let mut payload = String::new();
        for i in 0..3_000 {
            payload.push_str(&format!(
                "line-{i:04} 2027-01-02 INFO worker=termlet status=200 ok\r\n"
            ));
        }
        kernel.advance(payload.as_bytes());
        assert!(kernel.idle_deadline().is_some());

        let mut before = GhosttyTerminalMemoryUsage::default();
        assert_eq!(
            unsafe {
                ghostty_terminal_get(
                    kernel.term,
                    GHOSTTY_TERMINAL_DATA_MEMORY_USAGE,
                    (&raw mut before).cast(),
                )
            },
            GHOSTTY_SUCCESS
        );

        let mut steps = 0;
        while kernel.idle_deadline().is_some() {
            kernel.on_idle();
            steps += 1;
            assert!(steps < 500, "增量压缩未在合理步数内收敛");
        }
        assert!(steps > 0);

        let mut after = GhosttyTerminalMemoryUsage::default();
        assert_eq!(
            unsafe {
                ghostty_terminal_get(
                    kernel.term,
                    GHOSTTY_TERMINAL_DATA_MEMORY_USAGE,
                    (&raw mut after).cast(),
                )
            },
            GHOSTTY_SUCCESS
        );
        if before.compression_supported {
            assert!(
                after.primary_compressed_pages > 0,
                "应至少压缩一页回滚：{after:?}"
            );
            assert!(
                after.primary_resident_bytes < before.primary_resident_bytes,
                "压缩后常驻内存应下降：before={} after={}",
                before.primary_resident_bytes,
                after.primary_resident_bytes
            );
        }

        // 读取压缩过的最早历史行：透明解压，内容完全不丢；且解压后活动变化会重新安排空闲压缩
        let top = *kernel.lines().start();
        let mut line_text = String::new();
        kernel.push_text(top, 0..80, &mut line_text, None);
        assert!(
            line_text.starts_with("line-0000 "),
            "压缩后读取历史首行不符：{line_text:?}"
        );
    }

    fn b64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        let mut i = 0;
        while i < input.len() {
            let b0 = input[i];
            let b1 = input.get(i + 1).copied().unwrap_or(0);
            let b2 = input.get(i + 2).copied().unwrap_or(0);
            out.push(TABLE[(b0 >> 2) as usize] as char);
            out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
            if i + 1 < input.len() {
                out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if i + 2 < input.len() {
                out.push(TABLE[(b2 & 0x3F) as usize] as char);
            } else {
                out.push('=');
            }
            i += 3;
        }
        out
    }

    fn make_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn ghostty_mode_2027_grapheme_clusters_and_toggle() {
        let mut kernel = GhosttyKernel::for_test(40, 6, 100);
        // 默认开启 DEC 2027，DECRQM 应回答 1（set）
        kernel.advance(b"\x1b[?2027$p");
        assert_eq!(kernel.take_replies().as_deref(), Some("\x1b[?2027;1$y"));

        // 组合 emoji、肤色修饰符、ZWJ 家庭、VS16 爱心、键帽、国旗均按单个宽字符字素簇排版
        let cases: &[(&str, usize, bool, &[char])] = &[
            ("👍🏻", 2, true, &['\u{1F3FB}']),
            (
                "👨\u{200D}👩\u{200D}👧\u{200D}👦",
                2,
                true,
                &['\u{200D}', '👩', '\u{200D}', '👧', '\u{200D}', '👦'],
            ),
            ("❤️", 2, true, &['\u{FE0F}']),
            ("❤", 1, false, &[]),
            ("☝🏻", 2, true, &['\u{1F3FB}']),
            ("1\u{FE0F}\u{20E3}", 2, true, &['\u{FE0F}', '\u{20E3}']),
            ("🇨🇳", 2, true, &['🇳']),
            ("e\u{0301}", 1, false, &['\u{0301}']),
        ];
        let mut snap = GridSnapshot::default();
        for &(text, expected_cols, expected_wide, expected_zw) in cases {
            kernel.advance(b"\x1bc");
            kernel.advance(text.as_bytes());
            assert_eq!(kernel.cursor_point().column, expected_cols, "{text:?}");
            kernel.snapshot(&mut snap, 0);
            let cell = snap.cell(GridPoint::new(0, 0)).unwrap();
            assert_eq!(cell.is_wide(), expected_wide, "{text:?}");
            assert_eq!(
                snap.zerowidth(GridPoint::new(0, 0)),
                expected_zw,
                "{text:?}"
            );
        }

        // 程序显式关闭 ?2027l 时退回旧按码点宽度；关键帧保留 ?2027l；new_session 恢复默认开启
        kernel.advance(b"\x1bc\x1b[?2027l\x1b[?2027$p");
        assert_eq!(kernel.take_replies().as_deref(), Some("\x1b[?2027;2$y"));
        kernel.advance("👍🏻".as_bytes());
        assert_eq!(kernel.cursor_point().column, 4);
        assert!(!kernel.hidden_state().grapheme_cluster);

        let dump = crate::dump::checkpoint(&mut kernel, &crate::dump::ShellMarks::default());
        assert!(
            dump.text.contains("\x1b[?2027l"),
            "关键帧应保存关闭的 mode 2027：{:?}",
            dump.text
        );

        kernel.new_session();
        kernel.advance(b"\x1b[?2027$p");
        assert_eq!(kernel.take_replies().as_deref(), Some("\x1b[?2027;1$y"));
    }

    #[test]
    fn ghostty_kitty_graphics_query_formats_png_and_layers() {
        let mut kernel = GhosttyKernel::for_test(40, 12, 100);
        kernel.resize(GridSize {
            columns: 40,
            rows: 12,
            cell_width: 10,
            cell_height: 20,
        });

        // 1. 能力探测 a=q 应返回 OK
        kernel.advance(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");
        assert_eq!(
            kernel.take_replies().as_deref(),
            Some("\x1b_Gi=31;OK\x1b\\")
        );

        // 2. 直传 RGBA（红）+ RGB（绿）+ PNG（蓝，经 decode_png_callback 解码）分处三层
        // BelowBackground (z = -2_000_000_000): 1x1 红色 RGBA (255, 0, 0, 255) -> BGRA (0, 0, 255, 255)
        let red_rgba = b64(&[255, 0, 0, 255]);
        let seq1 = format!("\x1b_Ga=T,f=32,s=1,v=1,i=10,z=-2000000000,c=2,r=1;{red_rgba}\x1b\\");
        kernel.advance(seq1.as_bytes());
        assert_eq!(
            kernel.take_replies().as_deref(),
            Some("\x1b_Gi=10;OK\x1b\\")
        );

        // AboveText (z = 5): 2x2 蓝色半透明 PNG (10, 20, 240, 200) -> BGRA (240, 20, 10, 200)
        // 并分片传输（m=1 / m=0）+ 子矩形裁剪 (x=1, y=1, w=1, h=1)
        let png = make_png(2, 2, [10, 20, 240, 200]);
        let png_b64 = b64(&png);
        // Kitty 协议要求除末片外每个分片的 base64 长度必须是 4 的倍数
        let mid = (png_b64.len() / 2) & !3;
        let part1 = format!(
            "\x1b_Ga=T,f=100,i=11,z=5,x=1,y=1,w=1,h=1,c=3,r=2,m=1;{}\x1b\\",
            &png_b64[..mid]
        );
        let part2 = format!("\x1b_Gm=0;{}\x1b\\", &png_b64[mid..]);
        kernel.advance(part1.as_bytes());
        kernel.advance(part2.as_bytes());
        assert_eq!(
            kernel.take_replies().as_deref(),
            Some("\x1b_Gi=11;OK\x1b\\")
        );

        // BelowText (z = -1): 1x1 绿色 RGB (0, 255, 0) -> BGRA (0, 255, 0, 255)
        let green_rgb = b64(&[0, 255, 0]);
        let seq3 = format!("\x1b_Ga=T,f=24,s=1,v=1,i=12,z=-1,c=1,r=1;{green_rgb}\x1b\\");
        kernel.advance(seq3.as_bytes());
        assert_eq!(
            kernel.take_replies().as_deref(),
            Some("\x1b_Gi=12;OK\x1b\\")
        );

        let mut snap = GridSnapshot::default();
        kernel.snapshot(&mut snap, 0);
        assert_eq!(snap.image_cell_size(), (10, 20));
        assert_eq!(snap.images().len(), 3);

        // 按 (layer, z) 升序：BelowBackground (-2e9) -> BelowText (-1) -> AboveText (5)
        assert_eq!(snap.images()[0].layer, ImageLayer::BelowBackground);
        assert_eq!(snap.images()[0].image.bgra, vec![0, 0, 255, 255]);
        assert_eq!(snap.images()[0].pixel_width, 20);
        assert_eq!(snap.images()[0].pixel_height, 20);

        assert_eq!(snap.images()[1].layer, ImageLayer::BelowText);
        assert_eq!(snap.images()[1].image.bgra, vec![0, 255, 0, 255]);

        let p_png = &snap.images()[2];
        assert_eq!(p_png.layer, ImageLayer::AboveText);
        assert_eq!(p_png.z, 5);
        assert_eq!((p_png.image.width, p_png.image.height), (2, 2));
        assert_eq!(&p_png.image.bgra[..4], &[240, 20, 10, 200]);
        assert_eq!(
            (
                p_png.source_x,
                p_png.source_y,
                p_png.source_width,
                p_png.source_height
            ),
            (1, 1, 1, 1)
        );
        assert_eq!((p_png.pixel_width, p_png.pixel_height), (30, 40));
    }

    #[test]
    fn ghostty_kitty_graphics_scrollback_placeholder_and_delete() {
        let mut kernel = GhosttyKernel::for_test(30, 5, 100);
        kernel.resize(GridSize {
            columns: 30,
            rows: 5,
            cell_width: 10,
            cell_height: 20,
        });

        // 在第 0 行放一张 2 行高的图，随后向下滚动 2 行再滚出视口
        let px = b64(&[200, 100, 50, 255]);
        kernel.advance(format!("\x1b_Ga=T,f=32,s=1,v=1,i=1,c=2,r=2;{px}\x1b\\").as_bytes());
        let mut snap = GridSnapshot::default();
        kernel.snapshot(&mut snap, 0);
        assert_eq!(snap.images().len(), 1);
        assert_eq!(snap.images()[0].viewport_row, 0);

        // 输出 6 行把图片滚出可见区上方
        kernel.advance(b"\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7");
        kernel.snapshot(&mut snap, 0);
        assert!(snap.images().is_empty(), "滚出视口后不应出现在当前帧");

        // 向上滚回顶部后图片重新出现
        kernel.scroll_display(Scroll::Top);
        kernel.snapshot(&mut snap, 0);
        assert_eq!(snap.images().len(), 1);

        // 删除全部图片后列表与像素缓存一并清空
        kernel.scroll_display(Scroll::Bottom);
        kernel.advance(b"\x1b_Ga=d,d=a\x1b\\");
        kernel.snapshot(&mut snap, 0);
        assert!(snap.images().is_empty());
        assert!(kernel.render.borrow().pixel_cache.is_empty());

        // U=1 虚拟占位符图片：输出 U+10EEEE 格子后在 BelowText 层产生放置
        kernel.advance(
            format!(
                "\x1bc\x1b_Ga=T,U=1,f=32,s=1,v=1,i=7,c=2,r=1;{px}\x1b\\\x1b[38;5;7m\u{10EEEE}\u{10EEEE}\x1b[0m"
            )
            .as_bytes(),
        );
        kernel.snapshot(&mut snap, 0);
        assert_eq!(snap.images().len(), 1);
        assert_eq!(snap.images()[0].layer, ImageLayer::BelowText);
    }

    #[test]
    fn ghostty_kitty_graphics_rejects_local_file_medium_and_invalid_png() {
        let mut kernel = GhosttyKernel::for_test(40, 6, 100);

        // 1. 本地文件媒介（t=f）与临时文件媒介（t=t）必须被拒绝，不能读取磁盘文件
        let tmp =
            std::env::temp_dir().join(format!("termlet-kitty-sec-{}.bin", std::process::id()));
        let _ = std::fs::write(&tmp, [255u8, 0, 0, 255]);
        let path_b64 = b64(tmp.to_string_lossy().as_bytes());
        kernel.advance(format!("\x1b_Ga=T,t=f,f=32,s=1,v=1,i=90;{path_b64}\x1b\\").as_bytes());
        let reply = kernel.take_replies().unwrap_or_default();
        assert!(
            !reply.contains(";OK"),
            "本地文件媒介 t=f 必须被拒绝，收到：{reply:?}"
        );
        let _ = std::fs::remove_file(&tmp);

        kernel.advance(format!("\x1b_Ga=T,t=t,f=32,s=1,v=1,i=91;{path_b64}\x1b\\").as_bytes());
        let reply_t = kernel.take_replies().unwrap_or_default();
        assert!(
            !reply_t.contains(";OK"),
            "临时文件媒介 t=t 必须被拒绝，收到：{reply_t:?}"
        );

        // 2. 损坏的 PNG 负载必须安全拒绝、不崩溃也不产生放置
        let bad_png = b64(b"\x89PNG\r\n\x1a\nnot-a-valid-png");
        kernel.advance(format!("\x1b_Ga=T,f=100,i=92;{bad_png}\x1b\\").as_bytes());
        let mut snap = GridSnapshot::default();
        kernel.snapshot(&mut snap, 0);
        assert!(snap.images().is_empty());
    }

    #[test]
    fn ghostty_kitty_graphics_animation_ticks_and_advances_frames() {
        let mut kernel = GhosttyKernel::for_test(40, 6, 100);
        let red = b64(&[255, 0, 0, 255]);
        let green = b64(&[0, 255, 0, 255]);
        // 第 1 帧（红）+ 设第 1 帧时长 40ms + 第 2 帧（绿，40ms）+ 启动动画循环（a=a, s=3, v=1）
        kernel.advance(
            format!(
                "\x1b_Ga=T,f=32,s=1,v=1,i=55;{red}\x1b\\\
                 \x1b_Ga=a,i=55,r=1,z=40\x1b\\\
                 \x1b_Ga=f,f=32,s=1,v=1,i=55,z=40;{green}\x1b\\\
                 \x1b_Ga=a,i=55,s=3,v=1\x1b\\"
            )
            .as_bytes(),
        );
        let mut snap = GridSnapshot::default();
        kernel.snapshot(&mut snap, 0);
        assert_eq!(snap.images().len(), 1);
        let first_gen = snap.images()[0].image.generation;
        assert_eq!(snap.images()[0].image.bgra, vec![0, 0, 255, 255]);

        let deadline = kernel
            .animation_deadline()
            .expect("启动动画后应设置下次切帧截止时间");
        assert!(kernel.tick_animations(deadline + Duration::from_millis(50)));

        kernel.snapshot(&mut snap, 0);
        assert_eq!(snap.images().len(), 1);
        assert_ne!(snap.images()[0].image.generation, first_gen);
        assert_eq!(snap.images()[0].image.bgra, vec![0, 255, 0, 255]);
    }
}

/// 取快照的耗时：`cargo test -p termlet-terminal --release ghostty_snapshot_time -- --ignored --nocapture`
#[cfg(test)]
mod bench {
    use super::*;

    #[test]
    #[ignore = "耗时测量，手动运行"]
    fn ghostty_snapshot_time() {
        let mut kernel = GhosttyKernel::for_test(200, 50, 10_000);
        let words = [
            "status=200",
            "服务启动完成",
            "😀",
            "path=/api/v1",
            "👨‍👩‍👧",
            "ok",
        ];
        let mut text = String::new();
        for i in 0..200 {
            for j in 0..30 {
                let n = (i * 30 + j) % 256;
                let word = words[(i + j) % words.len()];
                text.push_str(&format!("\x1b[1;38;5;{n};48;5;{}m{word} ", 255 - n));
            }
            text.push_str("\x1b[0m\r\n");
        }
        kernel.advance(text.as_bytes());
        let mut snapshot = GridSnapshot::default();
        for context in [0, 50] {
            let frames = 2000;
            let started = Instant::now();
            for _ in 0..frames {
                kernel.snapshot(&mut snapshot, context);
                std::hint::black_box(&snapshot);
            }
            println!(
                "[Ghostty] 200×50 的快照（多取 {context} 行）：每次 {:.1} µs",
                started.elapsed().as_secs_f64() * 1e6 / frames as f64
            );
        }
    }
}
