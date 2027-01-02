//! `libghostty-vt`（C ABI 1.1.0，MIT）的薄 FFI 绑定。
//!
//! 所有结构体与枚举严格对照官方 `include/ghostty/vt/*.h`（C 枚举底层类型为 `c_int`）。

#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_void};

// ============================================================ types.h / allocator.h

pub type GhosttyResult = c_int;
pub const GHOSTTY_SUCCESS: GhosttyResult = 0;
pub const GHOSTTY_OUT_OF_MEMORY: GhosttyResult = -1;
pub const GHOSTTY_INVALID_VALUE: GhosttyResult = -2;
pub const GHOSTTY_OUT_OF_SPACE: GhosttyResult = -3;
pub const GHOSTTY_NO_VALUE: GhosttyResult = -4;
pub const GHOSTTY_IO_ERROR: GhosttyResult = -5;
pub const GHOSTTY_LIMIT_EXCEEDED: GhosttyResult = -6;
pub const GHOSTTY_REJECTED: GhosttyResult = -7;
pub const GHOSTTY_UNSUPPORTED: GhosttyResult = -8;

pub type GhosttyTerminal = *mut c_void;
pub type GhosttyKittyGraphics = *mut c_void;
pub type GhosttyKittyGraphicsImage = *const c_void;
pub type GhosttyRenderState = *mut c_void;
pub type GhosttyRenderStateRowIterator = *mut c_void;
pub type GhosttyRenderStateRowCells = *mut c_void;
pub type GhosttyRenderStateImageIterator = *mut c_void;
pub type GhosttySearch = *mut c_void;
pub type GhosttyFormatter = *mut c_void;
pub type GhosttyTrackedGridRef = *mut c_void;
pub type GhosttySnapshotDecoder = *mut c_void;
pub type GhosttyAllocator = c_void;

pub type GhosttyCell = u64;
pub type GhosttyRow = u64;
pub type GhosttyStyleId = u16;
pub type GhosttyColorPaletteIndex = u8;
pub type GhosttyStyleFlags = u16;
pub type GhosttyMode = u16;
pub type GhosttyFormatterExtras = u32;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyString {
    pub ptr: *const u8,
    pub len: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyBuffer {
    pub ptr: *mut u8,
    pub cap: usize,
    pub len: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyCodepointBuffer {
    pub ptr: *mut u32,
    pub cap: usize,
    pub len: usize,
}

pub type GhosttyFormatterFormat = c_int;
pub const GHOSTTY_FORMATTER_FORMAT_PLAIN: GhosttyFormatterFormat = 0;
pub const GHOSTTY_FORMATTER_FORMAT_VT: GhosttyFormatterFormat = 1;
pub const GHOSTTY_FORMATTER_FORMAT_HTML: GhosttyFormatterFormat = 2;

pub type GhosttyCursorStyle = c_int;
pub const GHOSTTY_CURSOR_STYLE_BAR: GhosttyCursorStyle = 0;
pub const GHOSTTY_CURSOR_STYLE_BLOCK: GhosttyCursorStyle = 1;
pub const GHOSTTY_CURSOR_STYLE_UNDERLINE: GhosttyCursorStyle = 2;
pub const GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW: GhosttyCursorStyle = 3;

// ============================================================ io.h

pub type GhosttyWriterFn =
    unsafe extern "C" fn(userdata: *mut c_void, data: *const u8, len: usize) -> bool;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyWriter {
    pub write: GhosttyWriterFn,
    pub userdata: *mut c_void,
}

// ============================================================ color.h

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GhosttyColorRgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

// ============================================================ style.h / sgr.h

pub type GhosttyStyleColorTag = c_int;
pub const GHOSTTY_STYLE_COLOR_NONE: u8 = 0;
pub const GHOSTTY_STYLE_COLOR_PALETTE: u8 = 1;
pub const GHOSTTY_STYLE_COLOR_RGB: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
pub union GhosttyStyleColorValue {
    pub palette: GhosttyColorPaletteIndex,
    pub rgb: GhosttyColorRgb,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyStyleColor {
    pub tag: u8,
    pub value: GhosttyStyleColorValue,
}

pub const GHOSTTY_STYLE_FLAG_BOLD: GhosttyStyleFlags = 1 << 0;
pub const GHOSTTY_STYLE_FLAG_ITALIC: GhosttyStyleFlags = 1 << 1;
pub const GHOSTTY_STYLE_FLAG_FAINT: GhosttyStyleFlags = 1 << 2;
pub const GHOSTTY_STYLE_FLAG_BLINK: GhosttyStyleFlags = 1 << 3;
pub const GHOSTTY_STYLE_FLAG_INVERSE: GhosttyStyleFlags = 1 << 4;
pub const GHOSTTY_STYLE_FLAG_INVISIBLE: GhosttyStyleFlags = 1 << 5;
pub const GHOSTTY_STYLE_FLAG_STRIKETHROUGH: GhosttyStyleFlags = 1 << 6;
pub const GHOSTTY_STYLE_FLAG_OVERLINE: GhosttyStyleFlags = 1 << 7;
pub const GHOSTTY_STYLE_UNDERLINE_SHIFT: u32 = 8;
pub const GHOSTTY_STYLE_UNDERLINE_MASK: GhosttyStyleFlags = 0x7 << 8;

pub const GHOSTTY_SGR_UNDERLINE_NONE: u16 = 0;
pub const GHOSTTY_SGR_UNDERLINE_SINGLE: u16 = 1;
pub const GHOSTTY_SGR_UNDERLINE_DOUBLE: u16 = 2;
pub const GHOSTTY_SGR_UNDERLINE_CURLY: u16 = 3;
pub const GHOSTTY_SGR_UNDERLINE_DOTTED: u16 = 4;
pub const GHOSTTY_SGR_UNDERLINE_DASHED: u16 = 5;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyStyle {
    pub fg_color: GhosttyStyleColor,
    pub bg_color: GhosttyStyleColor,
    pub underline_color: GhosttyStyleColor,
    pub flags: GhosttyStyleFlags,
    pub reserved: u16,
}

impl Default for GhosttyStyle {
    fn default() -> Self {
        // 全零即默认样式（style.h 保证）
        unsafe { std::mem::zeroed() }
    }
}

impl GhosttyStyle {
    #[inline]
    pub const fn underline_style(&self) -> u16 {
        (self.flags & GHOSTTY_STYLE_UNDERLINE_MASK) >> GHOSTTY_STYLE_UNDERLINE_SHIFT
    }
}

// ============================================================ modes.h

#[inline]
pub const fn ghostty_mode_new(value: u16, ansi: bool) -> GhosttyMode {
    (value & 0x7FFF) | ((ansi as u16) << 15)
}

pub const GHOSTTY_MODE_INSERT: GhosttyMode = ghostty_mode_new(4, true);
pub const GHOSTTY_MODE_LINEFEED: GhosttyMode = ghostty_mode_new(20, true);
pub const GHOSTTY_MODE_CURSOR_KEYS: GhosttyMode = ghostty_mode_new(1, false);
pub const GHOSTTY_MODE_ORIGIN: GhosttyMode = ghostty_mode_new(6, false);
pub const GHOSTTY_MODE_WRAPAROUND: GhosttyMode = ghostty_mode_new(7, false);
pub const GHOSTTY_MODE_CURSOR_BLINKING: GhosttyMode = ghostty_mode_new(12, false);
pub const GHOSTTY_MODE_CURSOR_VISIBLE: GhosttyMode = ghostty_mode_new(25, false);
pub const GHOSTTY_MODE_MOUSE_EVENT_NORMAL: GhosttyMode = ghostty_mode_new(1000, false);
pub const GHOSTTY_MODE_MOUSE_EVENT_BUTTON: GhosttyMode = ghostty_mode_new(1002, false);
pub const GHOSTTY_MODE_MOUSE_EVENT_ANY: GhosttyMode = ghostty_mode_new(1003, false);
pub const GHOSTTY_MODE_MOUSE_FORMAT_UTF8: GhosttyMode = ghostty_mode_new(1005, false);
pub const GHOSTTY_MODE_MOUSE_FORMAT_SGR: GhosttyMode = ghostty_mode_new(1006, false);
pub const GHOSTTY_MODE_MOUSE_ALTERNATE_SCROLL: GhosttyMode = ghostty_mode_new(1007, false);
pub const GHOSTTY_MODE_BRACKETED_PASTE: GhosttyMode = ghostty_mode_new(2004, false);
pub const GHOSTTY_MODE_SYNCHRONIZED_OUTPUT: GhosttyMode = ghostty_mode_new(2026, false);
pub const GHOSTTY_MODE_GRAPHEME_CLUSTER: GhosttyMode = ghostty_mode_new(2027, false);
pub const GHOSTTY_MODE_REPORT_COLOR_SCHEME: GhosttyMode = ghostty_mode_new(2031, false);

// ============================================================ sys.h

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttySysImage {
    pub width: u32,
    pub height: u32,
    pub data: *mut u8,
    pub data_len: usize,
}

pub type GhosttySysDecodePngFn = unsafe extern "C" fn(
    userdata: *mut c_void,
    allocator: *const GhosttyAllocator,
    data: *const u8,
    data_len: usize,
    out: *mut GhosttySysImage,
) -> bool;

pub type GhosttySysOption = c_int;
pub const GHOSTTY_SYS_OPT_USERDATA: GhosttySysOption = 1;
pub const GHOSTTY_SYS_OPT_DECODE_PNG: GhosttySysOption = 2;

// ============================================================ device.h / size_report.h

pub type GhosttyColorScheme = c_int;
pub const GHOSTTY_COLOR_SCHEME_LIGHT: GhosttyColorScheme = 0;
pub const GHOSTTY_COLOR_SCHEME_DARK: GhosttyColorScheme = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GhosttySizeReportSize {
    pub rows: u16,
    pub columns: u16,
    pub cell_width: u32,
    pub cell_height: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyDeviceAttributesPrimary {
    pub conformance_level: u16,
    pub features: [u16; 64],
    pub num_features: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyDeviceAttributesSecondary {
    pub device_type: u16,
    pub firmware_version: u16,
    pub rom_cartridge: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyDeviceAttributesTertiary {
    pub unit_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyDeviceAttributes {
    pub primary: GhosttyDeviceAttributesPrimary,
    pub secondary: GhosttyDeviceAttributesSecondary,
    pub tertiary: GhosttyDeviceAttributesTertiary,
}

// ============================================================ point.h / grid_ref.h / screen.h

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GhosttyPointCoordinate {
    pub x: u16,
    pub y: u32,
}

pub type GhosttyPointTag = c_int;
pub const GHOSTTY_POINT_TAG_ACTIVE: GhosttyPointTag = 0;
pub const GHOSTTY_POINT_TAG_VIEWPORT: GhosttyPointTag = 1;
pub const GHOSTTY_POINT_TAG_SCREEN: GhosttyPointTag = 2;
pub const GHOSTTY_POINT_TAG_HISTORY: GhosttyPointTag = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub union GhosttyPointValue {
    pub coordinate: GhosttyPointCoordinate,
    pub _padding: [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyPoint {
    pub tag: GhosttyPointTag,
    pub value: GhosttyPointValue,
}

impl GhosttyPoint {
    #[inline]
    pub const fn new(tag: GhosttyPointTag, x: u16, y: u32) -> Self {
        Self {
            tag,
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate { x, y },
            },
        }
    }

    #[inline]
    pub const fn active(x: u16, y: u32) -> Self {
        Self::new(GHOSTTY_POINT_TAG_ACTIVE, x, y)
    }

    #[inline]
    pub const fn viewport(x: u16, y: u32) -> Self {
        Self::new(GHOSTTY_POINT_TAG_VIEWPORT, x, y)
    }

    #[inline]
    pub const fn screen(x: u16, y: u32) -> Self {
        Self::new(GHOSTTY_POINT_TAG_SCREEN, x, y)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyGridRef {
    pub node: *mut c_void,
    pub x: u16,
    pub y: u16,
}

impl Default for GhosttyGridRef {
    fn default() -> Self {
        Self {
            node: std::ptr::null_mut(),
            x: 0,
            y: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyCellsView {
    pub ptr: *const GhosttyCell,
    pub len: usize,
}

pub type GhosttyCellContentTag = c_int;
pub const GHOSTTY_CELL_CONTENT_CODEPOINT: GhosttyCellContentTag = 0;
pub const GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME: GhosttyCellContentTag = 1;
pub const GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE: GhosttyCellContentTag = 2;
pub const GHOSTTY_CELL_CONTENT_BG_COLOR_RGB: GhosttyCellContentTag = 3;

pub type GhosttyCellWide = c_int;
pub const GHOSTTY_CELL_WIDE_NARROW: GhosttyCellWide = 0;
pub const GHOSTTY_CELL_WIDE_WIDE: GhosttyCellWide = 1;
pub const GHOSTTY_CELL_WIDE_SPACER_TAIL: GhosttyCellWide = 2;
pub const GHOSTTY_CELL_WIDE_SPACER_HEAD: GhosttyCellWide = 3;

pub type GhosttyCellData = c_int;
pub const GHOSTTY_CELL_DATA_CODEPOINT: GhosttyCellData = 1;
pub const GHOSTTY_CELL_DATA_CONTENT_TAG: GhosttyCellData = 2;
pub const GHOSTTY_CELL_DATA_WIDE: GhosttyCellData = 3;
pub const GHOSTTY_CELL_DATA_HAS_TEXT: GhosttyCellData = 4;
pub const GHOSTTY_CELL_DATA_HAS_STYLING: GhosttyCellData = 5;
pub const GHOSTTY_CELL_DATA_STYLE_ID: GhosttyCellData = 6;
pub const GHOSTTY_CELL_DATA_HAS_HYPERLINK: GhosttyCellData = 7;
pub const GHOSTTY_CELL_DATA_COLOR_PALETTE: GhosttyCellData = 10;
pub const GHOSTTY_CELL_DATA_COLOR_RGB: GhosttyCellData = 11;

pub type GhosttyRowData = c_int;
pub const GHOSTTY_ROW_DATA_WRAP: GhosttyRowData = 1;
pub const GHOSTTY_ROW_DATA_WRAP_CONTINUATION: GhosttyRowData = 2;
pub const GHOSTTY_ROW_DATA_GRAPHEME: GhosttyRowData = 3;
pub const GHOSTTY_ROW_DATA_STYLED: GhosttyRowData = 4;
pub const GHOSTTY_ROW_DATA_HYPERLINK: GhosttyRowData = 5;
pub const GHOSTTY_ROW_DATA_DIRTY: GhosttyRowData = 8;

// ============================================================ selection.h

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GhosttySelection {
    pub start: GhosttyGridRef,
    pub end: GhosttyGridRef,
    pub rectangle: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyTerminalSelectWordOptions {
    pub size: usize,
    pub ref_: GhosttyGridRef,
    pub boundary_codepoints: *const u32,
    pub boundary_codepoints_len: usize,
}

impl GhosttyTerminalSelectWordOptions {
    pub fn new(ref_: GhosttyGridRef) -> Self {
        Self {
            size: std::mem::size_of::<Self>(),
            ref_,
            boundary_codepoints: std::ptr::null(),
            boundary_codepoints_len: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyTerminalSelectWordBetweenOptions {
    pub size: usize,
    pub start: GhosttyGridRef,
    pub end: GhosttyGridRef,
    pub boundary_codepoints: *const u32,
    pub boundary_codepoints_len: usize,
}

impl GhosttyTerminalSelectWordBetweenOptions {
    pub fn new(start: GhosttyGridRef, end: GhosttyGridRef) -> Self {
        Self {
            size: std::mem::size_of::<Self>(),
            start,
            end,
            boundary_codepoints: std::ptr::null(),
            boundary_codepoints_len: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyTerminalSelectLineOptions {
    pub size: usize,
    pub ref_: GhosttyGridRef,
    pub whitespace: *const u32,
    pub whitespace_len: usize,
    pub semantic_prompt_boundary: bool,
}

impl GhosttyTerminalSelectLineOptions {
    pub fn new(ref_: GhosttyGridRef) -> Self {
        Self {
            size: std::mem::size_of::<Self>(),
            ref_,
            whitespace: std::ptr::null(),
            whitespace_len: 0,
            semantic_prompt_boundary: false,
        }
    }
}

pub type GhosttySelectionOrder = c_int;
pub const GHOSTTY_SELECTION_ORDER_FORWARD: GhosttySelectionOrder = 0;
pub const GHOSTTY_SELECTION_ORDER_REVERSE: GhosttySelectionOrder = 1;

// ============================================================ formatter.h

pub const GHOSTTY_FORMATTER_EXTRA_PALETTE: GhosttyFormatterExtras = 1 << 0;
pub const GHOSTTY_FORMATTER_EXTRA_MODES: GhosttyFormatterExtras = 1 << 1;
pub const GHOSTTY_FORMATTER_EXTRA_SCROLLING_REGION: GhosttyFormatterExtras = 1 << 2;
pub const GHOSTTY_FORMATTER_EXTRA_TABSTOPS: GhosttyFormatterExtras = 1 << 3;
pub const GHOSTTY_FORMATTER_EXTRA_PWD: GhosttyFormatterExtras = 1 << 4;
pub const GHOSTTY_FORMATTER_EXTRA_KEYBOARD: GhosttyFormatterExtras = 1 << 5;
pub const GHOSTTY_FORMATTER_EXTRA_CURSOR: GhosttyFormatterExtras = 1 << 6;
pub const GHOSTTY_FORMATTER_EXTRA_STYLE: GhosttyFormatterExtras = 1 << 7;
pub const GHOSTTY_FORMATTER_EXTRA_HYPERLINK: GhosttyFormatterExtras = 1 << 8;
pub const GHOSTTY_FORMATTER_EXTRA_PROTECTION: GhosttyFormatterExtras = 1 << 9;
pub const GHOSTTY_FORMATTER_EXTRA_KITTY_KEYBOARD: GhosttyFormatterExtras = 1 << 10;
pub const GHOSTTY_FORMATTER_EXTRA_CHARSETS: GhosttyFormatterExtras = 1 << 11;
pub const GHOSTTY_FORMATTER_EXTRAS_NONE: GhosttyFormatterExtras = 0;
pub const GHOSTTY_FORMATTER_EXTRAS_ALL: GhosttyFormatterExtras = 0xFFF;

pub type GhosttyFormatterOption = c_int;
pub const GHOSTTY_FORMATTER_OPT_EMIT: GhosttyFormatterOption = 1;
pub const GHOSTTY_FORMATTER_OPT_UNWRAP: GhosttyFormatterOption = 2;
pub const GHOSTTY_FORMATTER_OPT_TRIM: GhosttyFormatterOption = 3;
pub const GHOSTTY_FORMATTER_OPT_SELECTION: GhosttyFormatterOption = 4;
pub const GHOSTTY_FORMATTER_OPT_EXTRAS: GhosttyFormatterOption = 5;

// ============================================================ build_info.h

pub type GhosttyBuildInfo = c_int;
pub const GHOSTTY_BUILD_INFO_SIMD: GhosttyBuildInfo = 1;
pub const GHOSTTY_BUILD_INFO_KITTY_GRAPHICS: GhosttyBuildInfo = 2;
pub const GHOSTTY_BUILD_INFO_TMUX_CONTROL_MODE: GhosttyBuildInfo = 3;
pub const GHOSTTY_BUILD_INFO_OPTIMIZE: GhosttyBuildInfo = 4;
pub const GHOSTTY_BUILD_INFO_VERSION_STRING: GhosttyBuildInfo = 5;
pub const GHOSTTY_BUILD_INFO_VERSION_MAJOR: GhosttyBuildInfo = 6;
pub const GHOSTTY_BUILD_INFO_VERSION_MINOR: GhosttyBuildInfo = 7;
pub const GHOSTTY_BUILD_INFO_VERSION_PATCH: GhosttyBuildInfo = 8;
pub const GHOSTTY_BUILD_INFO_FEATURE_SNAPSHOT: GhosttyBuildInfo = 11;
pub const GHOSTTY_BUILD_INFO_FEATURE_FORMATTER: GhosttyBuildInfo = 12;
pub const GHOSTTY_BUILD_INFO_FEATURE_SELECTION: GhosttyBuildInfo = 13;
pub const GHOSTTY_BUILD_INFO_FEATURE_SEARCH: GhosttyBuildInfo = 14;
pub const GHOSTTY_BUILD_INFO_FEATURE_RENDER_STATE: GhosttyBuildInfo = 15;
pub const GHOSTTY_BUILD_INFO_FEATURE_INPUT_ENCODE: GhosttyBuildInfo = 16;
pub const GHOSTTY_BUILD_INFO_FEATURE_COLOR: GhosttyBuildInfo = 17;
pub const GHOSTTY_BUILD_INFO_FEATURE_GRID_INTROSPECTION: GhosttyBuildInfo = 18;

// ============================================================ terminal.h

pub type GhosttyTerminalCompressionMode = c_int;
pub const GHOSTTY_TERMINAL_COMPRESSION_MODE_INCREMENTAL: GhosttyTerminalCompressionMode = 0;
pub const GHOSTTY_TERMINAL_COMPRESSION_MODE_FULL: GhosttyTerminalCompressionMode = 1;

pub type GhosttyTerminalCompressionResult = c_int;
pub const GHOSTTY_TERMINAL_COMPRESSION_RESULT_UNSUPPORTED: GhosttyTerminalCompressionResult = 0;
pub const GHOSTTY_TERMINAL_COMPRESSION_RESULT_PENDING: GhosttyTerminalCompressionResult = 1;
pub const GHOSTTY_TERMINAL_COMPRESSION_RESULT_COMPLETE: GhosttyTerminalCompressionResult = 2;

pub type GhosttyTerminalScrollViewportTag = c_int;
pub const GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP: GhosttyTerminalScrollViewportTag = 0;
pub const GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM: GhosttyTerminalScrollViewportTag = 1;
pub const GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA: GhosttyTerminalScrollViewportTag = 2;
pub const GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW: GhosttyTerminalScrollViewportTag = 3;
pub const GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA_PROMPT: GhosttyTerminalScrollViewportTag = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub union GhosttyTerminalScrollViewportValue {
    pub delta: isize,
    pub row: usize,
    pub delta_prompt: isize,
    pub _padding: [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyTerminalScrollViewport {
    pub tag: GhosttyTerminalScrollViewportTag,
    pub value: GhosttyTerminalScrollViewportValue,
}

impl GhosttyTerminalScrollViewport {
    pub const fn top() -> Self {
        Self {
            tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP,
            value: GhosttyTerminalScrollViewportValue { _padding: [0; 2] },
        }
    }

    pub const fn bottom() -> Self {
        Self {
            tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM,
            value: GhosttyTerminalScrollViewportValue { _padding: [0; 2] },
        }
    }

    pub const fn delta(delta: isize) -> Self {
        Self {
            tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA,
            value: GhosttyTerminalScrollViewportValue { delta },
        }
    }

    pub const fn row(row: usize) -> Self {
        Self {
            tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
            value: GhosttyTerminalScrollViewportValue { row },
        }
    }
}

pub type GhosttyTerminalScreen = c_int;
pub const GHOSTTY_TERMINAL_SCREEN_PRIMARY: GhosttyTerminalScreen = 0;
pub const GHOSTTY_TERMINAL_SCREEN_ALTERNATE: GhosttyTerminalScreen = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GhosttyTerminalScrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyTerminalMemoryUsage {
    pub size: usize,
    pub compression_supported: bool,
    pub primary_pages: u64,
    pub primary_virtual_bytes: u64,
    pub primary_resident_bytes: u64,
    pub primary_compressed_pages: u64,
    pub primary_compressed_bytes: u64,
    pub primary_image_bytes: u64,
    pub alternate_pages: u64,
    pub alternate_virtual_bytes: u64,
    pub alternate_resident_bytes: u64,
    pub alternate_compressed_pages: u64,
    pub alternate_compressed_bytes: u64,
    pub alternate_image_bytes: u64,
}

impl Default for GhosttyTerminalMemoryUsage {
    fn default() -> Self {
        Self {
            size: std::mem::size_of::<Self>(),
            compression_supported: false,
            primary_pages: 0,
            primary_virtual_bytes: 0,
            primary_resident_bytes: 0,
            primary_compressed_pages: 0,
            primary_compressed_bytes: 0,
            primary_image_bytes: 0,
            alternate_pages: 0,
            alternate_virtual_bytes: 0,
            alternate_resident_bytes: 0,
            alternate_compressed_pages: 0,
            alternate_compressed_bytes: 0,
            alternate_image_bytes: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyTerminalModeConfig {
    pub mode: GhosttyMode,
    pub value: bool,
}

pub type GhosttyClipboardLocation = c_int;
pub const GHOSTTY_CLIPBOARD_LOCATION_STANDARD: GhosttyClipboardLocation = 0;
pub const GHOSTTY_CLIPBOARD_LOCATION_SELECTION: GhosttyClipboardLocation = 1;
pub const GHOSTTY_CLIPBOARD_LOCATION_PRIMARY: GhosttyClipboardLocation = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyClipboardContent {
    pub mime: GhosttyString,
    pub data: GhosttyString,
}

pub type GhosttyClipboardWriteResult = c_int;
pub const GHOSTTY_CLIPBOARD_WRITE_RESULT_SUCCESS: GhosttyClipboardWriteResult = 0;
pub const GHOSTTY_CLIPBOARD_WRITE_RESULT_DENIED: GhosttyClipboardWriteResult = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyClipboardWriteReply {
    pub size: usize,
    pub result: GhosttyClipboardWriteResult,
    pub remember: bool,
}

pub type GhosttyClipboardWriteReplyFn = unsafe extern "C" fn(
    write: *const GhosttyClipboardWrite,
    reply: *const GhosttyClipboardWriteReply,
);

#[repr(C)]
pub struct GhosttyClipboardWrite {
    pub location: GhosttyClipboardLocation,
    pub contents: *const GhosttyClipboardContent,
    pub contents_len: usize,
    pub name: GhosttyString,
    pub granted: bool,
    pub can_remember: bool,
    pub ctx: *const c_void,
    pub reply: Option<GhosttyClipboardWriteReplyFn>,
}

// 回调函数类型
pub type GhosttyTerminalBellFn =
    unsafe extern "C" fn(terminal: GhosttyTerminal, userdata: *mut c_void);
pub type GhosttyTerminalResetFn =
    unsafe extern "C" fn(terminal: GhosttyTerminal, userdata: *mut c_void);
pub type GhosttyTerminalTitleChangedFn =
    unsafe extern "C" fn(terminal: GhosttyTerminal, userdata: *mut c_void);
pub type GhosttyTerminalRenderHoldFn =
    unsafe extern "C" fn(terminal: GhosttyTerminal, userdata: *mut c_void, held: bool);
pub type GhosttyTerminalWritePtyFn = unsafe extern "C" fn(
    terminal: GhosttyTerminal,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
);
pub type GhosttyTerminalColorSchemeFn = unsafe extern "C" fn(
    terminal: GhosttyTerminal,
    userdata: *mut c_void,
    out_scheme: *mut GhosttyColorScheme,
) -> bool;
pub type GhosttyTerminalDeviceAttributesFn = unsafe extern "C" fn(
    terminal: GhosttyTerminal,
    userdata: *mut c_void,
    out_attrs: *mut GhosttyDeviceAttributes,
) -> bool;
pub type GhosttyTerminalSizeFn = unsafe extern "C" fn(
    terminal: GhosttyTerminal,
    userdata: *mut c_void,
    out_size: *mut GhosttySizeReportSize,
) -> bool;
pub type GhosttyTerminalClipboardWriteFn = unsafe extern "C" fn(
    terminal: GhosttyTerminal,
    userdata: *mut c_void,
    write: *const GhosttyClipboardWrite,
);

pub type GhosttyTerminalOption = c_int;
pub const GHOSTTY_TERMINAL_OPT_USERDATA: GhosttyTerminalOption = 1;
pub const GHOSTTY_TERMINAL_OPT_WRITE_PTY: GhosttyTerminalOption = 2;
pub const GHOSTTY_TERMINAL_OPT_BELL: GhosttyTerminalOption = 3;
pub const GHOSTTY_TERMINAL_OPT_ENQUIRY: GhosttyTerminalOption = 4;
pub const GHOSTTY_TERMINAL_OPT_XTVERSION: GhosttyTerminalOption = 5;
pub const GHOSTTY_TERMINAL_OPT_TITLE_CHANGED: GhosttyTerminalOption = 6;
pub const GHOSTTY_TERMINAL_OPT_SIZE: GhosttyTerminalOption = 7;
pub const GHOSTTY_TERMINAL_OPT_COLOR_SCHEME: GhosttyTerminalOption = 8;
pub const GHOSTTY_TERMINAL_OPT_DEVICE_ATTRIBUTES: GhosttyTerminalOption = 9;
pub const GHOSTTY_TERMINAL_OPT_TITLE: GhosttyTerminalOption = 10;
pub const GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND: GhosttyTerminalOption = 12;
pub const GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND: GhosttyTerminalOption = 13;
pub const GHOSTTY_TERMINAL_OPT_COLOR_CURSOR: GhosttyTerminalOption = 14;
pub const GHOSTTY_TERMINAL_OPT_COLOR_PALETTE: GhosttyTerminalOption = 15;
pub const GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT: GhosttyTerminalOption = 16;
pub const GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_FILE: GhosttyTerminalOption = 17;
pub const GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_TEMP_FILE: GhosttyTerminalOption = 18;
pub const GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_SHARED_MEM: GhosttyTerminalOption = 19;
pub const GHOSTTY_TERMINAL_OPT_SELECTION: GhosttyTerminalOption = 22;
pub const GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE: GhosttyTerminalOption = 23;
pub const GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK: GhosttyTerminalOption = 24;
pub const GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE: GhosttyTerminalOption = 27;
pub const GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES: GhosttyTerminalOption = 28;
pub const GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES: GhosttyTerminalOption = 29;
pub const GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES: GhosttyTerminalOption = 32;
pub const GHOSTTY_TERMINAL_OPT_MODE_DEFAULT: GhosttyTerminalOption = 34;
pub const GHOSTTY_TERMINAL_OPT_MODE: GhosttyTerminalOption = 35;
pub const GHOSTTY_TERMINAL_OPT_TERMINFO_NAME: GhosttyTerminalOption = 38;
pub const GHOSTTY_TERMINAL_OPT_RESIZE_PULL_SCROLLBACK: GhosttyTerminalOption = 41;
pub const GHOSTTY_TERMINAL_OPT_RENDER_HOLD: GhosttyTerminalOption = 42;
pub const GHOSTTY_TERMINAL_OPT_RESET: GhosttyTerminalOption = 44;

pub type GhosttyTerminalData = c_int;
pub const GHOSTTY_TERMINAL_DATA_COLS: GhosttyTerminalData = 1;
pub const GHOSTTY_TERMINAL_DATA_ROWS: GhosttyTerminalData = 2;
pub const GHOSTTY_TERMINAL_DATA_CURSOR_X: GhosttyTerminalData = 3;
pub const GHOSTTY_TERMINAL_DATA_CURSOR_Y: GhosttyTerminalData = 4;
pub const GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP: GhosttyTerminalData = 5;
pub const GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN: GhosttyTerminalData = 6;
pub const GHOSTTY_TERMINAL_DATA_CURSOR_VISIBLE: GhosttyTerminalData = 7;
pub const GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS: GhosttyTerminalData = 8;
pub const GHOSTTY_TERMINAL_DATA_SCROLLBAR: GhosttyTerminalData = 9;
pub const GHOSTTY_TERMINAL_DATA_CURSOR_SGR_STYLE: GhosttyTerminalData = 10;
pub const GHOSTTY_TERMINAL_DATA_TITLE: GhosttyTerminalData = 12;
pub const GHOSTTY_TERMINAL_DATA_TOTAL_ROWS: GhosttyTerminalData = 14;
pub const GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS: GhosttyTerminalData = 15;
pub const GHOSTTY_TERMINAL_DATA_COLOR_FOREGROUND: GhosttyTerminalData = 18;
pub const GHOSTTY_TERMINAL_DATA_COLOR_BACKGROUND: GhosttyTerminalData = 19;
pub const GHOSTTY_TERMINAL_DATA_COLOR_CURSOR: GhosttyTerminalData = 20;
pub const GHOSTTY_TERMINAL_DATA_COLOR_PALETTE: GhosttyTerminalData = 21;
pub const GHOSTTY_TERMINAL_DATA_COLOR_FOREGROUND_DEFAULT: GhosttyTerminalData = 22;
pub const GHOSTTY_TERMINAL_DATA_COLOR_BACKGROUND_DEFAULT: GhosttyTerminalData = 23;
pub const GHOSTTY_TERMINAL_DATA_COLOR_CURSOR_DEFAULT: GhosttyTerminalData = 24;
pub const GHOSTTY_TERMINAL_DATA_COLOR_PALETTE_DEFAULT: GhosttyTerminalData = 25;
pub const GHOSTTY_TERMINAL_DATA_KITTY_IMAGE_STORAGE_LIMIT: GhosttyTerminalData = 26;
pub const GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS: GhosttyTerminalData = 30;
pub const GHOSTTY_TERMINAL_DATA_SELECTION: GhosttyTerminalData = 31;
pub const GHOSTTY_TERMINAL_DATA_VIEWPORT_ACTIVE: GhosttyTerminalData = 32;
pub const GHOSTTY_TERMINAL_DATA_SCROLLBACK_MAX_BYTES: GhosttyTerminalData = 34;
pub const GHOSTTY_TERMINAL_DATA_SCROLLBACK_MAX_LINES: GhosttyTerminalData = 35;
pub const GHOSTTY_TERMINAL_DATA_MODE: GhosttyTerminalData = 37;
pub const GHOSTTY_TERMINAL_DATA_VT_GROUND: GhosttyTerminalData = 38;
pub const GHOSTTY_TERMINAL_DATA_MEMORY_USAGE: GhosttyTerminalData = 42;

// ============================================================ render.h

pub type GhosttyRenderStateDirty = c_int;
pub const GHOSTTY_RENDER_STATE_DIRTY_FALSE: GhosttyRenderStateDirty = 0;
pub const GHOSTTY_RENDER_STATE_DIRTY_PARTIAL: GhosttyRenderStateDirty = 1;
pub const GHOSTTY_RENDER_STATE_DIRTY_FULL: GhosttyRenderStateDirty = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GhosttyRenderStateRowId {
    pub bits: [u64; 2],
}

impl GhosttyRenderStateRowId {
    #[inline]
    pub const fn is_valid(self) -> bool {
        self.bits[0] != 0 || self.bits[1] != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GhosttyRenderStateOverscan {
    pub above: u16,
    pub below: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GhosttyRenderStateCursor {
    pub size: usize,
    pub viewport_has_value: bool,
    pub viewport_x: u16,
    pub viewport_y: u16,
    pub wide_tail: bool,
    pub visible: bool,
    pub blinking: bool,
    pub password_input: bool,
    pub visual_style: GhosttyCursorStyle,
}

impl Default for GhosttyRenderStateCursor {
    fn default() -> Self {
        Self {
            size: std::mem::size_of::<Self>(),
            viewport_has_value: false,
            viewport_x: 0,
            viewport_y: 0,
            wide_tail: false,
            visible: false,
            blinking: false,
            password_input: false,
            visual_style: GHOSTTY_CURSOR_STYLE_BLOCK,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GhosttyRenderStateColors {
    pub size: usize,
    pub background: GhosttyColorRgb,
    pub foreground: GhosttyColorRgb,
    pub cursor: GhosttyColorRgb,
    pub cursor_has_value: bool,
    pub palette: [GhosttyColorRgb; 256],
}

impl Default for GhosttyRenderStateColors {
    fn default() -> Self {
        Self {
            size: std::mem::size_of::<Self>(),
            background: GhosttyColorRgb::default(),
            foreground: GhosttyColorRgb::default(),
            cursor: GhosttyColorRgb::default(),
            cursor_has_value: false,
            palette: [GhosttyColorRgb::default(); 256],
        }
    }
}

pub type GhosttyRenderStateData = c_int;
pub const GHOSTTY_RENDER_STATE_DATA_COLS: GhosttyRenderStateData = 1;
pub const GHOSTTY_RENDER_STATE_DATA_ROWS: GhosttyRenderStateData = 2;
pub const GHOSTTY_RENDER_STATE_DATA_DIRTY: GhosttyRenderStateData = 3;
pub const GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR: GhosttyRenderStateData = 4;
pub const GHOSTTY_RENDER_STATE_DATA_CURSOR_VISUAL_STYLE: GhosttyRenderStateData = 10;
pub const GHOSTTY_RENDER_STATE_DATA_CURSOR_VISIBLE: GhosttyRenderStateData = 11;
pub const GHOSTTY_RENDER_STATE_DATA_CURSOR_BLINKING: GhosttyRenderStateData = 12;
pub const GHOSTTY_RENDER_STATE_DATA_CURSOR: GhosttyRenderStateData = 18;
pub const GHOSTTY_RENDER_STATE_DATA_COLORS: GhosttyRenderStateData = 19;
pub const GHOSTTY_RENDER_STATE_DATA_OVERSCAN: GhosttyRenderStateData = 20;
pub const GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR: GhosttyRenderStateData = 22;
pub const GHOSTTY_RENDER_STATE_DATA_IMAGE_PLACEMENTS_GENERATION: GhosttyRenderStateData = 23;

pub type GhosttyImageLayer = c_int;
pub const GHOSTTY_IMAGE_LAYER_BELOW_BACKGROUND: GhosttyImageLayer = 0;
pub const GHOSTTY_IMAGE_LAYER_BELOW_TEXT: GhosttyImageLayer = 1;
pub const GHOSTTY_IMAGE_LAYER_ABOVE_TEXT: GhosttyImageLayer = 2;

pub type GhosttyImageProtocol = c_int;
pub const GHOSTTY_IMAGE_PROTOCOL_KITTY: GhosttyImageProtocol = 0;

pub type GhosttyRenderStateImageData = c_int;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_PROTOCOL: GhosttyRenderStateImageData = 1;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID: GhosttyRenderStateImageData = 2;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_GENERATION: GhosttyRenderStateImageData = 3;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_LAYER: GhosttyRenderStateImageData = 4;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_Z: GhosttyRenderStateImageData = 5;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL: GhosttyRenderStateImageData = 6;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW: GhosttyRenderStateImageData = 7;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_GRID_COLS: GhosttyRenderStateImageData = 8;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_GRID_ROWS: GhosttyRenderStateImageData = 9;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_X: GhosttyRenderStateImageData = 10;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_Y: GhosttyRenderStateImageData = 11;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_WIDTH: GhosttyRenderStateImageData = 12;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_HEIGHT: GhosttyRenderStateImageData = 13;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_X: GhosttyRenderStateImageData = 14;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y: GhosttyRenderStateImageData = 15;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_WIDTH: GhosttyRenderStateImageData = 16;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_HEIGHT: GhosttyRenderStateImageData = 17;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_KITTY_PLACEMENT_ID: GhosttyRenderStateImageData = 18;
pub const GHOSTTY_RENDER_STATE_IMAGE_DATA_KITTY_KIND: GhosttyRenderStateImageData = 19;

// ============================================================ kitty_graphics.h

pub type GhosttyKittyGraphicsData = c_int;
pub const GHOSTTY_KITTY_GRAPHICS_DATA_GENERATION: GhosttyKittyGraphicsData = 2;

pub type GhosttyKittyImageFormat = c_int;
pub const GHOSTTY_KITTY_IMAGE_FORMAT_RGB: GhosttyKittyImageFormat = 0;
pub const GHOSTTY_KITTY_IMAGE_FORMAT_RGBA: GhosttyKittyImageFormat = 1;
pub const GHOSTTY_KITTY_IMAGE_FORMAT_PNG: GhosttyKittyImageFormat = 2;
pub const GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA: GhosttyKittyImageFormat = 3;
pub const GHOSTTY_KITTY_IMAGE_FORMAT_GRAY: GhosttyKittyImageFormat = 4;

pub type GhosttyKittyGraphicsImageData = c_int;
pub const GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_ID: GhosttyKittyGraphicsImageData = 1;
pub const GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_WIDTH: GhosttyKittyGraphicsImageData = 3;
pub const GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_HEIGHT: GhosttyKittyGraphicsImageData = 4;
pub const GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_FORMAT: GhosttyKittyGraphicsImageData = 5;
pub const GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS: GhosttyKittyGraphicsImageData = 7;
pub const GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_GENERATION: GhosttyKittyGraphicsImageData = 9;

pub type GhosttyRenderStateOption = c_int;
pub const GHOSTTY_RENDER_STATE_OPT_DIRTY: GhosttyRenderStateOption = 1;
pub const GHOSTTY_RENDER_STATE_OPT_OVERSCAN: GhosttyRenderStateOption = 2;

pub type GhosttyRenderStateRowData = c_int;
pub const GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY: GhosttyRenderStateRowData = 1;
pub const GHOSTTY_RENDER_STATE_ROW_DATA_RAW: GhosttyRenderStateRowData = 2;
pub const GHOSTTY_RENDER_STATE_ROW_DATA_CELLS: GhosttyRenderStateRowData = 3;
pub const GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION: GhosttyRenderStateRowData = 4;
pub const GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW: GhosttyRenderStateRowData = 5;
pub const GHOSTTY_RENDER_STATE_ROW_DATA_VIEWPORT_Y: GhosttyRenderStateRowData = 6;
pub const GHOSTTY_RENDER_STATE_ROW_DATA_ID: GhosttyRenderStateRowData = 7;

pub type GhosttyRenderStateRowCellsData = c_int;
pub const GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW: GhosttyRenderStateRowCellsData = 1;
pub const GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE: GhosttyRenderStateRowCellsData = 2;
pub const GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN: GhosttyRenderStateRowCellsData = 3;
pub const GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF: GhosttyRenderStateRowCellsData = 4;
pub const GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_HAS_STYLING: GhosttyRenderStateRowCellsData = 8;
pub const GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8: GhosttyRenderStateRowCellsData = 9;

// ============================================================ search.h

pub type GhosttySearchOption = c_int;
pub const GHOSTTY_SEARCH_OPT_NEEDLE: GhosttySearchOption = 1;

pub type GhosttySearchData = c_int;
pub const GHOSTTY_SEARCH_DATA_TOTAL_MATCHES: GhosttySearchData = 3;

// ============================================================ extern "C"

unsafe extern "C" {
    pub fn ghostty_version() -> *const c_char;
    pub fn ghostty_type_json() -> *const c_char;
    pub fn ghostty_build_info(data: GhosttyBuildInfo, out: *mut c_void) -> GhosttyResult;
    pub fn ghostty_alloc(allocator: *const GhosttyAllocator, len: usize) -> *mut u8;
    pub fn ghostty_free(allocator: *const GhosttyAllocator, ptr: *mut u8, len: usize);

    // sys.h
    pub fn ghostty_sys_set(option: GhosttySysOption, value: *const c_void) -> GhosttyResult;

    // unicode.h
    pub fn ghostty_unicode_codepoint_width(cp: u32) -> u8;
    pub fn ghostty_unicode_grapheme_width(cps: *const u32, len: usize, width: *mut u8) -> usize;

    // terminal.h
    pub fn ghostty_terminal_new(
        allocator: *const GhosttyAllocator,
        terminal: *mut GhosttyTerminal,
        cols: u16,
        rows: u16,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_free(terminal: GhosttyTerminal);
    pub fn ghostty_terminal_reset(terminal: GhosttyTerminal);
    pub fn ghostty_terminal_resize(
        terminal: GhosttyTerminal,
        cols: u16,
        rows: u16,
        cell_width_px: u32,
        cell_height_px: u32,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_set(
        terminal: GhosttyTerminal,
        option: GhosttyTerminalOption,
        value: *const c_void,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_get(
        terminal: GhosttyTerminal,
        data: GhosttyTerminalData,
        out: *mut c_void,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_vt_write(terminal: GhosttyTerminal, data: *const u8, len: usize);
    pub fn ghostty_terminal_scroll_viewport(
        terminal: GhosttyTerminal,
        behavior: GhosttyTerminalScrollViewport,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_compression_activity(
        terminal: GhosttyTerminal,
        out_activity: *mut u64,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_compress(
        terminal: GhosttyTerminal,
        mode: GhosttyTerminalCompressionMode,
        out_result: *mut GhosttyTerminalCompressionResult,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_grid_ref(
        terminal: GhosttyTerminal,
        point: GhosttyPoint,
        out_ref: *mut GhosttyGridRef,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_grid_ref_track(
        terminal: GhosttyTerminal,
        point: GhosttyPoint,
        out_ref: *mut GhosttyTrackedGridRef,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_point_from_grid_ref(
        terminal: GhosttyTerminal,
        ref_: *const GhosttyGridRef,
        tag: GhosttyPointTag,
        out: *mut GhosttyPointCoordinate,
    ) -> GhosttyResult;

    // grid_ref.h / grid_ref_tracked.h
    pub fn ghostty_grid_ref_cell(
        ref_: *const GhosttyGridRef,
        out_cell: *mut GhosttyCell,
    ) -> GhosttyResult;
    pub fn ghostty_grid_ref_row(
        ref_: *const GhosttyGridRef,
        out_row: *mut GhosttyRow,
    ) -> GhosttyResult;
    pub fn ghostty_grid_ref_graphemes(
        ref_: *const GhosttyGridRef,
        buf: *mut u32,
        buf_len: usize,
        out_written: *mut usize,
    ) -> GhosttyResult;
    pub fn ghostty_grid_ref_hyperlink_uri(
        ref_: *const GhosttyGridRef,
        buf: *mut u8,
        buf_len: usize,
        out_written: *mut usize,
    ) -> GhosttyResult;
    pub fn ghostty_grid_ref_style(
        ref_: *const GhosttyGridRef,
        out_style: *mut GhosttyStyle,
    ) -> GhosttyResult;

    pub fn ghostty_tracked_grid_ref_free(ref_: GhosttyTrackedGridRef);
    pub fn ghostty_tracked_grid_ref_has_value(ref_: GhosttyTrackedGridRef) -> bool;
    pub fn ghostty_tracked_grid_ref_point(
        ref_: GhosttyTrackedGridRef,
        tag: GhosttyPointTag,
        out_point: *mut GhosttyPointCoordinate,
    ) -> GhosttyResult;
    pub fn ghostty_tracked_grid_ref_set(
        ref_: GhosttyTrackedGridRef,
        terminal: GhosttyTerminal,
        point: GhosttyPoint,
    ) -> GhosttyResult;
    pub fn ghostty_tracked_grid_ref_snapshot(
        ref_: GhosttyTrackedGridRef,
        out_ref: *mut GhosttyGridRef,
    ) -> GhosttyResult;

    // screen.h
    pub fn ghostty_cell_get(
        cell: GhosttyCell,
        data: GhosttyCellData,
        out: *mut c_void,
    ) -> GhosttyResult;
    pub fn ghostty_row_get(
        row: GhosttyRow,
        data: GhosttyRowData,
        out: *mut c_void,
    ) -> GhosttyResult;

    // selection.h
    pub fn ghostty_terminal_select_word(
        terminal: GhosttyTerminal,
        options: *const GhosttyTerminalSelectWordOptions,
        out_selection: *mut GhosttySelection,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_select_word_between(
        terminal: GhosttyTerminal,
        options: *const GhosttyTerminalSelectWordBetweenOptions,
        out_selection: *mut GhosttySelection,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_select_line(
        terminal: GhosttyTerminal,
        options: *const GhosttyTerminalSelectLineOptions,
        out_selection: *mut GhosttySelection,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_select_all(
        terminal: GhosttyTerminal,
        out_selection: *mut GhosttySelection,
    ) -> GhosttyResult;
    pub fn ghostty_terminal_selection_ordered(
        terminal: GhosttyTerminal,
        selection: *const GhosttySelection,
        desired: GhosttySelectionOrder,
        out_selection: *mut GhosttySelection,
    ) -> GhosttyResult;

    // formatter.h
    pub fn ghostty_formatter_terminal_new(
        allocator: *const GhosttyAllocator,
        formatter: *mut GhosttyFormatter,
        terminal: GhosttyTerminal,
    ) -> GhosttyResult;
    pub fn ghostty_formatter_set(
        formatter: GhosttyFormatter,
        option: GhosttyFormatterOption,
        value: *const c_void,
    ) -> GhosttyResult;
    pub fn ghostty_formatter_format(
        formatter: GhosttyFormatter,
        writer: GhosttyWriter,
    ) -> GhosttyResult;
    pub fn ghostty_formatter_format_alloc(
        formatter: GhosttyFormatter,
        allocator: *const GhosttyAllocator,
        out_ptr: *mut *mut u8,
        out_len: *mut usize,
    ) -> GhosttyResult;
    pub fn ghostty_formatter_free(formatter: GhosttyFormatter);

    // snapshot.h
    pub fn ghostty_snapshot_encode_alloc(
        terminal: GhosttyTerminal,
        allocator: *const GhosttyAllocator,
        out_ptr: *mut *mut u8,
        out_len: *mut usize,
    ) -> GhosttyResult;
    pub fn ghostty_snapshot_decoder_new_buf(
        allocator: *const GhosttyAllocator,
        decoder: *mut GhosttySnapshotDecoder,
        ptr: *const u8,
        len: usize,
    ) -> GhosttyResult;
    pub fn ghostty_snapshot_decoder_decode(
        decoder: GhosttySnapshotDecoder,
        terminal: *mut GhosttyTerminal,
    ) -> GhosttyResult;
    pub fn ghostty_snapshot_decoder_free(decoder: GhosttySnapshotDecoder);

    // render.h
    pub fn ghostty_render_state_new(
        allocator: *const GhosttyAllocator,
        state: *mut GhosttyRenderState,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_free(state: GhosttyRenderState);
    pub fn ghostty_render_state_update(
        state: GhosttyRenderState,
        terminal: GhosttyTerminal,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_clean(state: GhosttyRenderState) -> GhosttyResult;
    pub fn ghostty_render_state_get(
        state: GhosttyRenderState,
        data: GhosttyRenderStateData,
        out: *mut c_void,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_set(
        state: GhosttyRenderState,
        option: GhosttyRenderStateOption,
        value: *const c_void,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_row_iterator_new(
        allocator: *const GhosttyAllocator,
        out_iterator: *mut GhosttyRenderStateRowIterator,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_row_iterator_free(iterator: GhosttyRenderStateRowIterator);
    pub fn ghostty_render_state_row_iterator_next(iterator: GhosttyRenderStateRowIterator) -> bool;
    pub fn ghostty_render_state_row_get(
        iterator: GhosttyRenderStateRowIterator,
        data: GhosttyRenderStateRowData,
        out: *mut c_void,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_row_cells_new(
        allocator: *const GhosttyAllocator,
        out_cells: *mut GhosttyRenderStateRowCells,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_row_cells_free(cells: GhosttyRenderStateRowCells);
    pub fn ghostty_render_state_row_cells_next(cells: GhosttyRenderStateRowCells) -> bool;
    pub fn ghostty_render_state_row_cells_select(
        cells: GhosttyRenderStateRowCells,
        x: u16,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_row_cells_get(
        cells: GhosttyRenderStateRowCells,
        data: GhosttyRenderStateRowCellsData,
        out: *mut c_void,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_image_iterator_new(
        allocator: *const GhosttyAllocator,
        out_iterator: *mut GhosttyRenderStateImageIterator,
    ) -> GhosttyResult;
    pub fn ghostty_render_state_image_iterator_free(iterator: GhosttyRenderStateImageIterator);
    pub fn ghostty_render_state_image_iterator_next(
        iterator: GhosttyRenderStateImageIterator,
    ) -> bool;
    pub fn ghostty_render_state_image_get(
        iterator: GhosttyRenderStateImageIterator,
        data: GhosttyRenderStateImageData,
        out: *mut c_void,
    ) -> GhosttyResult;

    // kitty_graphics.h
    pub fn ghostty_kitty_graphics_get(
        graphics: GhosttyKittyGraphics,
        data: GhosttyKittyGraphicsData,
        out: *mut c_void,
    ) -> GhosttyResult;
    pub fn ghostty_kitty_graphics_animation_tick(
        graphics: GhosttyKittyGraphics,
        now_ms: u64,
        next_ms: *mut u64,
    ) -> GhosttyResult;
    pub fn ghostty_kitty_graphics_image(
        graphics: GhosttyKittyGraphics,
        image_id: u32,
    ) -> GhosttyKittyGraphicsImage;
    pub fn ghostty_kitty_graphics_image_get(
        image: GhosttyKittyGraphicsImage,
        data: GhosttyKittyGraphicsImageData,
        out: *mut c_void,
    ) -> GhosttyResult;

    // search.h
    pub fn ghostty_search_new(
        allocator: *const GhosttyAllocator,
        out_search: *mut GhosttySearch,
        terminal: GhosttyTerminal,
    ) -> GhosttyResult;
    pub fn ghostty_search_free(search: GhosttySearch);
    pub fn ghostty_search_set(
        search: GhosttySearch,
        option: GhosttySearchOption,
        value: *const c_void,
    ) -> GhosttyResult;
    pub fn ghostty_search_run(search: GhosttySearch) -> GhosttyResult;
    pub fn ghostty_search_get(
        search: GhosttySearch,
        data: GhosttySearchData,
        out: *mut c_void,
    ) -> GhosttyResult;
}

// ============================================================ Unicode 宽度辅助（mode 2027）

/// 按 `libghostty-vt` 的 mode 2027（字素簇）规则计算字符串在终端网格中所占的列数。
///
/// 纯函数、无副作用、线程安全；与终端写入相同字符串时的列宽完全一致（用于输入法预编辑框宽度等）。
pub fn grapheme_display_width(s: &str) -> usize {
    if s.is_empty() {
        return 0;
    }
    let mut stack = [0u32; 64];
    let mut heap = Vec::new();
    let cps: &[u32] = if s.len() <= stack.len() {
        let mut n = 0;
        for c in s.chars() {
            stack[n] = c as u32;
            n += 1;
        }
        &stack[..n]
    } else {
        heap.extend(s.chars().map(|c| c as u32));
        &heap
    };
    let mut total = 0usize;
    let mut i = 0usize;
    while i < cps.len() {
        let mut width: u8 = 0;
        let consumed = unsafe {
            ghostty_unicode_grapheme_width(cps.as_ptr().add(i), cps.len() - i, &raw mut width)
        };
        if consumed == 0 {
            break;
        }
        total += usize::from(width);
        i += consumed;
    }
    total
}

// ============================================================ 运行时位布局解码（来自 ghostty_type_json）

/// 由 `ghostty_type_json()` 在运行时解析出的 `GhosttyCell` / `GhosttyRow` 位段描述。
///
/// 官方头文件 `screen.h` 约定禁止硬编码位偏移，必须按运行时清单解析；解析一次缓存进 `OnceLock`，
/// 之后解码一个 `GhosttyCell` 只需几次位移掩码（无 FFI 调用开销）。
#[derive(Clone, Copy, Debug)]
pub struct BitField {
    pub lsb: u32,
    pub mask: u64,
}

impl BitField {
    #[inline]
    pub const fn extract(self, bits: u64) -> u64 {
        (bits >> self.lsb) & self.mask
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CellLayout {
    pub content_tag: BitField,
    pub content_codepoint: BitField,
    pub content_palette: BitField,
    pub content_rgb_r: BitField,
    pub content_rgb_g: BitField,
    pub content_rgb_b: BitField,
    pub style_id: BitField,
    pub wide: BitField,
    pub hyperlink: BitField,
}

impl CellLayout {
    /// 获取当前链接的 `libghostty-vt` 构建的 `GhosttyCell` 位布局（进程内只解析一次）。
    pub fn get() -> &'static Self {
        static CACHE: std::sync::OnceLock<CellLayout> = std::sync::OnceLock::new();
        CACHE.get_or_init(|| {
            let json = unsafe {
                std::ffi::CStr::from_ptr(ghostty_type_json())
                    .to_str()
                    .expect("ghostty_type_json 应为有效 UTF-8")
            };
            parse_cell_layout(json).expect("解析 ghostty_type_json 中的 GhosttyCell 失败")
        })
    }
}

/// 在 JSON 字符串中提取 `"key":{...}` 的对象切片（不含外层大括号）。
fn find_json_object<'a>(haystack: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let idx = haystack.find(&needle)?;
    let rest = haystack[idx + needle.len()..].trim_start();
    if !rest.starts_with('{') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escape = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&rest[1..i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_json_u32(obj: &str, key: &str) -> Option<u32> {
    let needle = format!("\"{key}\":");
    let idx = obj.find(&needle)?;
    let rest = obj[idx + needle.len()..].trim_start();
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    rest[..digits_len].parse().ok()
}

fn parse_bitfield(parent: &str, name: &str, base_lsb: u32) -> Option<BitField> {
    let obj = find_json_object(parent, name)?;
    let lsb = base_lsb + find_json_u32(obj, "lsb")?;
    let width = find_json_u32(obj, "width")?;
    let mask = if width >= 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    };
    Some(BitField { lsb, mask })
}

fn parse_cell_layout(json: &str) -> Option<CellLayout> {
    let types = find_json_object(json, "types")?;
    let cell_obj = find_json_object(types, "GhosttyCell")?;
    let cell_bits = find_json_object(cell_obj, "bits")?;

    let content_tag = parse_bitfield(cell_bits, "content_tag", 0)?;
    let content_obj = find_json_object(cell_bits, "content")?;
    let content_lsb = find_json_u32(content_obj, "lsb")?;
    let content_arms = find_json_object(content_obj, "arms")?;

    let cp_arm = find_json_object(content_arms, "CODEPOINT")?;
    let cp_bits = find_json_object(cp_arm, "bits")?;
    let content_codepoint = parse_bitfield(cp_bits, "codepoint", content_lsb)?;

    let pal_arm = find_json_object(content_arms, "BG_COLOR_PALETTE")?;
    let pal_bits = find_json_object(pal_arm, "bits")?;
    let content_palette = parse_bitfield(pal_bits, "index", content_lsb)?;

    let rgb_arm = find_json_object(content_arms, "BG_COLOR_RGB")?;
    let rgb_bits = find_json_object(rgb_arm, "bits")?;
    let content_rgb_r = parse_bitfield(rgb_bits, "r", content_lsb)?;
    let content_rgb_g = parse_bitfield(rgb_bits, "g", content_lsb)?;
    let content_rgb_b = parse_bitfield(rgb_bits, "b", content_lsb)?;

    let style_id = parse_bitfield(cell_bits, "style_id", 0)?;
    let wide = parse_bitfield(cell_bits, "wide", 0)?;
    let hyperlink = parse_bitfield(cell_bits, "hyperlink", 0)?;

    Some(CellLayout {
        content_tag,
        content_codepoint,
        content_palette,
        content_rgb_r,
        content_rgb_g,
        content_rgb_b,
        style_id,
        wide,
        hyperlink,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::mem::size_of;
    use std::ptr;
    use std::time::Instant;

    #[test]
    fn abi_frozen_struct_sizes() {
        assert_eq!(size_of::<GhosttyColorRgb>(), 3);
        assert_eq!(size_of::<GhosttyStyleColor>(), 4);
        assert_eq!(size_of::<GhosttyStyle>(), 16);
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<GhosttyGridRef>(), 16);
            assert_eq!(size_of::<GhosttySelection>(), 40);
            assert_eq!(size_of::<GhosttyClipboardWrite>(), 64);
            assert_eq!(size_of::<GhosttySysImage>(), 24);
        }
    }

    #[test]
    fn build_info_supports_kitty_graphics_and_grapheme_widths() {
        let mut kitty_graphics = false;
        assert_eq!(
            unsafe {
                ghostty_build_info(
                    GHOSTTY_BUILD_INFO_KITTY_GRAPHICS,
                    (&raw mut kitty_graphics).cast(),
                )
            },
            GHOSTTY_SUCCESS
        );
        assert!(kitty_graphics, "libghostty-vt 应启用 Kitty 图形协议支持");

        assert_eq!(grapheme_display_width(""), 0);
        assert_eq!(grapheme_display_width("abc"), 3);
        assert_eq!(grapheme_display_width("中文"), 4);
        assert_eq!(grapheme_display_width("👍🏻"), 2);
        assert_eq!(grapheme_display_width("👨‍👩‍👧‍👦"), 2);
        assert_eq!(grapheme_display_width("❤️"), 2);
        assert_eq!(grapheme_display_width("❤"), 1);
        assert_eq!(grapheme_display_width("☝🏻"), 2);
        assert_eq!(grapheme_display_width("1️⃣"), 2);
        assert_eq!(grapheme_display_width("🇨🇳"), 2);
        assert_eq!(grapheme_display_width("e\u{0301}"), 1);
    }

    #[test]
    fn smoke_version_build_info_and_utf8_cjk() {
        unsafe {
            let ver = CStr::from_ptr(ghostty_version()).to_str().unwrap();
            assert!(ver.starts_with("1.1."), "unexpected version: {ver}");

            let mut simd = false;
            assert_eq!(
                ghostty_build_info(GHOSTTY_BUILD_INFO_SIMD, (&raw mut simd).cast()),
                GHOSTTY_SUCCESS
            );
            let mut opt: c_int = -1;
            assert_eq!(
                ghostty_build_info(GHOSTTY_BUILD_INFO_OPTIMIZE, (&raw mut opt).cast()),
                GHOSTTY_SUCCESS
            );
            println!("libghostty-vt {ver} | simd={simd} optimize={opt}");

            let mut term: GhosttyTerminal = ptr::null_mut();
            assert_eq!(
                ghostty_terminal_new(ptr::null(), &raw mut term, 80, 24),
                GHOSTTY_SUCCESS
            );
            let sample = "\x1b[32m你好世界\x1b[0m 👨‍👩‍👧‍👦 café 日本語 한글 🚀\r\n".repeat(200);
            ghostty_terminal_vt_write(term, sample.as_ptr(), sample.len());

            let split = "中文测试边界😀".as_bytes();
            for b in split {
                ghostty_terminal_vt_write(term, b, 1);
            }
            ghostty_terminal_free(term);
        }
    }

    #[test]
    fn packed_cell_and_row_layout_matches_c_getters() {
        unsafe {
            let json = CStr::from_ptr(ghostty_type_json()).to_str().unwrap();
            let types = find_json_object(json, "types").unwrap();
            println!(
                "GhosttyCell json = {{{}}}",
                find_json_object(types, "GhosttyCell").unwrap_or("MISSING")
            );
            println!(
                "GhosttyRow json = {{{}}}",
                find_json_object(types, "GhosttyRow").unwrap_or("MISSING")
            );

            let layout = CellLayout::get();

            let mut term: GhosttyTerminal = ptr::null_mut();
            assert_eq!(
                ghostty_terminal_new(ptr::null(), &raw mut term, 12, 4),
                GHOSTTY_SUCCESS
            );
            let data = concat!(
                "\x1b[1;31mA\x1b[0m中e\u{301}",
                "\x1b]8;id=doc;https://a.example\x07L\x1b]8;;\x07",
                "\x1b[48;5;200m \x1b[48;2;1;2;3m \x1b[0m123456"
            );
            ghostty_terminal_vt_write(term, data.as_ptr(), data.len());

            for y in 0..2u32 {
                for x in 0..12u16 {
                    let mut gr = GhosttyGridRef::default();
                    assert_eq!(
                        ghostty_terminal_grid_ref(term, GhosttyPoint::active(x, y), &raw mut gr),
                        GHOSTTY_SUCCESS
                    );
                    let mut cell: GhosttyCell = 0;
                    assert_eq!(
                        ghostty_grid_ref_cell(&raw const gr, &raw mut cell),
                        GHOSTTY_SUCCESS
                    );

                    let mut tag: GhosttyCellContentTag = 0;
                    let mut cp: u32 = 0;
                    let mut wide: GhosttyCellWide = 0;
                    let mut style_id: GhosttyStyleId = 0;
                    let mut has_link = false;
                    ghostty_cell_get(cell, GHOSTTY_CELL_DATA_CONTENT_TAG, (&raw mut tag).cast());
                    ghostty_cell_get(cell, GHOSTTY_CELL_DATA_CODEPOINT, (&raw mut cp).cast());
                    ghostty_cell_get(cell, GHOSTTY_CELL_DATA_WIDE, (&raw mut wide).cast());
                    ghostty_cell_get(cell, GHOSTTY_CELL_DATA_STYLE_ID, (&raw mut style_id).cast());
                    ghostty_cell_get(
                        cell,
                        GHOSTTY_CELL_DATA_HAS_HYPERLINK,
                        (&raw mut has_link).cast(),
                    );

                    assert_eq!(layout.content_tag.extract(cell) as c_int, tag);
                    assert_eq!(layout.wide.extract(cell) as c_int, wide);
                    assert_eq!(layout.style_id.extract(cell) as u16, style_id);
                    assert_eq!(layout.hyperlink.extract(cell) != 0, has_link);
                    if tag == GHOSTTY_CELL_CONTENT_CODEPOINT
                        || tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME
                    {
                        assert_eq!(layout.content_codepoint.extract(cell) as u32, cp);
                    } else if tag == GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE {
                        let mut pal: u8 = 0;
                        ghostty_cell_get(
                            cell,
                            GHOSTTY_CELL_DATA_COLOR_PALETTE,
                            (&raw mut pal).cast(),
                        );
                        assert_eq!(layout.content_palette.extract(cell) as u8, pal);
                    } else if tag == GHOSTTY_CELL_CONTENT_BG_COLOR_RGB {
                        let mut rgb = GhosttyColorRgb::default();
                        ghostty_cell_get(cell, GHOSTTY_CELL_DATA_COLOR_RGB, (&raw mut rgb).cast());
                        assert_eq!(layout.content_rgb_r.extract(cell) as u8, rgb.r);
                        assert_eq!(layout.content_rgb_g.extract(cell) as u8, rgb.g);
                        assert_eq!(layout.content_rgb_b.extract(cell) as u8, rgb.b);
                    }
                }
            }
            ghostty_terminal_free(term);
        }
    }

    #[test]
    fn probe_formatter_snapshot_and_default_cursor() {
        unsafe {
            let mut term: GhosttyTerminal = ptr::null_mut();
            assert_eq!(
                ghostty_terminal_new(ptr::null(), &raw mut term, 12, 6),
                GHOSTTY_SUCCESS
            );
            // 1. 测试 DEFAULT_CURSOR_STYLE / BLINK 是否立即更新未覆盖的光标
            let bar = GHOSTTY_CURSOR_STYLE_BAR;
            let blink = true;
            assert_eq!(
                ghostty_terminal_set(
                    term,
                    GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE,
                    (&raw const bar).cast()
                ),
                GHOSTTY_SUCCESS
            );
            assert_eq!(
                ghostty_terminal_set(
                    term,
                    GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK,
                    (&raw const blink).cast()
                ),
                GHOSTTY_SUCCESS
            );
            let mut rs: GhosttyRenderState = ptr::null_mut();
            ghostty_render_state_new(ptr::null(), &raw mut rs);
            ghostty_render_state_update(rs, term);
            let mut cur = GhosttyRenderStateCursor::default();
            ghostty_render_state_get(rs, GHOSTTY_RENDER_STATE_DATA_CURSOR, (&raw mut cur).cast());
            println!(
                "after OPT_DEFAULT(bar, blink=true): style={} blinking={}",
                cur.visual_style, cur.blinking
            );

            ghostty_terminal_vt_write(term, b"\x1b[4 q".as_ptr(), 5);
            ghostty_render_state_update(rs, term);
            ghostty_render_state_get(rs, GHOSTTY_RENDER_STATE_DATA_CURSOR, (&raw mut cur).cast());
            println!(
                "after CSI 4 q: style={} blinking={}",
                cur.visual_style, cur.blinking
            );

            let block = GHOSTTY_CURSOR_STYLE_BLOCK;
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE,
                (&raw const block).cast(),
            );
            ghostty_render_state_update(rs, term);
            ghostty_render_state_get(rs, GHOSTTY_RENDER_STATE_DATA_CURSOR, (&raw mut cur).cast());
            println!(
                "after OPT_DEFAULT(block) while overridden: style={} blinking={}",
                cur.visual_style, cur.blinking
            );

            ghostty_terminal_vt_write(term, b"\x1b[0 q".as_ptr(), 5);
            ghostty_render_state_update(rs, term);
            ghostty_render_state_get(rs, GHOSTTY_RENDER_STATE_DATA_CURSOR, (&raw mut cur).cast());
            println!(
                "after CSI 0 q: style={} blinking={}",
                cur.visual_style, cur.blinking
            );

            // 2. 测试 formatter VT + EXTRAS_ALL + snapshot clone
            let seq = concat!(
                "header\r\n",
                "\x1b[2;4r\x1b[?6h\x1b[2;3H\x1b[31m\x1b7\x1b[0;1m",
                "\x1b)0\x1b+0\x0e",
                "\x1b[3g\x1b[1;4H\x1bH\x1b[1;7H\x1bH\x1b[4h",
                "\x1b]8;id=doc;https://b.example\x07two\x1b]8;;\x07",
                "\x1b]8;id=open;https://c.example\x07"
            );
            ghostty_terminal_reset(term);
            ghostty_terminal_vt_write(term, seq.as_ptr(), seq.len());

            let mut fmt: GhosttyFormatter = ptr::null_mut();
            ghostty_formatter_terminal_new(ptr::null(), &raw mut fmt, term);
            let emit = GHOSTTY_FORMATTER_FORMAT_VT;
            let extras = GHOSTTY_FORMATTER_EXTRAS_ALL;
            ghostty_formatter_set(fmt, GHOSTTY_FORMATTER_OPT_EMIT, (&raw const emit).cast());
            ghostty_formatter_set(
                fmt,
                GHOSTTY_FORMATTER_OPT_EXTRAS,
                (&raw const extras).cast(),
            );
            let mut out_ptr: *mut u8 = ptr::null_mut();
            let mut out_len: usize = 0;
            assert_eq!(
                ghostty_formatter_format_alloc(
                    fmt,
                    ptr::null(),
                    &raw mut out_ptr,
                    &raw mut out_len
                ),
                GHOSTTY_SUCCESS
            );
            let vt =
                String::from_utf8_lossy(std::slice::from_raw_parts(out_ptr, out_len)).into_owned();
            ghostty_free(ptr::null(), out_ptr, out_len);
            println!("formatter VT = {vt:?}");

            // Snapshot clone + DECRC
            let mut snap_ptr: *mut u8 = ptr::null_mut();
            let mut snap_len: usize = 0;
            assert_eq!(
                ghostty_snapshot_encode_alloc(
                    term,
                    ptr::null(),
                    &raw mut snap_ptr,
                    &raw mut snap_len
                ),
                GHOSTTY_SUCCESS
            );
            let mut dec: GhosttySnapshotDecoder = ptr::null_mut();
            assert_eq!(
                ghostty_snapshot_decoder_new_buf(ptr::null(), &raw mut dec, snap_ptr, snap_len),
                GHOSTTY_SUCCESS
            );
            let mut clone: GhosttyTerminal = ptr::null_mut();
            assert_eq!(
                ghostty_snapshot_decoder_decode(dec, &raw mut clone),
                GHOSTTY_SUCCESS
            );
            ghostty_snapshot_decoder_free(dec);
            ghostty_free(ptr::null(), snap_ptr, snap_len);

            ghostty_terminal_vt_write(clone, b"\x1b8".as_ptr(), 2);
            let mut cx: u16 = 0;
            let mut cy: u16 = 0;
            let mut style = GhosttyStyle::default();
            ghostty_terminal_get(clone, GHOSTTY_TERMINAL_DATA_CURSOR_X, (&raw mut cx).cast());
            ghostty_terminal_get(clone, GHOSTTY_TERMINAL_DATA_CURSOR_Y, (&raw mut cy).cast());
            ghostty_terminal_get(
                clone,
                GHOSTTY_TERMINAL_DATA_CURSOR_SGR_STYLE,
                (&raw mut style).cast(),
            );
            println!(
                "clone after DECRC: cursor=({cy},{cx}) fg_tag={} fg_pal={}",
                style.fg_color.tag, style.fg_color.value.palette
            );

            ghostty_formatter_free(fmt);
            ghostty_render_state_free(rs);
            ghostty_terminal_free(clone);
            ghostty_terminal_free(term);
        }
    }

    #[test]
    fn probe_row_id_on_scroll_and_overwrite() {
        unsafe {
            let mut term: GhosttyTerminal = ptr::null_mut();
            let mut rs: GhosttyRenderState = ptr::null_mut();
            let mut iter: GhosttyRenderStateRowIterator = ptr::null_mut();
            ghostty_terminal_new(ptr::null(), &raw mut term, 20, 4);
            ghostty_render_state_new(ptr::null(), &raw mut rs);
            ghostty_render_state_row_iterator_new(ptr::null(), &raw mut iter);

            let dump = |label: &str,
                        term: GhosttyTerminal,
                        rs: GhosttyRenderState,
                        mut iter: GhosttyRenderStateRowIterator| {
                ghostty_render_state_update(rs, term);
                let mut gdirty: GhosttyRenderStateDirty = 0;
                ghostty_render_state_get(
                    rs,
                    GHOSTTY_RENDER_STATE_DATA_DIRTY,
                    (&raw mut gdirty).cast(),
                );
                ghostty_render_state_get(
                    rs,
                    GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                    (&raw mut iter).cast(),
                );
                println!("=== {label} (global_dirty={gdirty}) ===");
                let mut idx = 0;
                while ghostty_render_state_row_iterator_next(iter) {
                    let mut id = GhosttyRenderStateRowId::default();
                    let mut dirty = false;
                    ghostty_render_state_row_get(
                        iter,
                        GHOSTTY_RENDER_STATE_ROW_DATA_ID,
                        (&raw mut id).cast(),
                    );
                    ghostty_render_state_row_get(
                        iter,
                        GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY,
                        (&raw mut dirty).cast(),
                    );
                    println!(
                        "  row {idx}: id=({:#x},{:#x}) dirty={dirty}",
                        id.bits[0], id.bits[1]
                    );
                    idx += 1;
                }
                ghostty_render_state_clean(rs);
            };

            let s1 = b"L0\r\nL1\r\nL2\r\nL3";
            ghostty_terminal_vt_write(term, s1.as_ptr(), s1.len());
            dump("initial", term, rs, iter);

            // 滚屏 1 行：L1->row0, L2->row1, L3->row2, L4->row3
            let s2 = b"\r\nL4";
            ghostty_terminal_vt_write(term, s2.as_ptr(), s2.len());
            dump("after scroll 1 line", term, rs, iter);

            // 原地改写 row 1 的一个字
            let s3 = b"\x1b[2;1HXX";
            ghostty_terminal_vt_write(term, s3.as_ptr(), s3.len());
            dump("after overwrite row 1", term, rs, iter);

            ghostty_render_state_row_iterator_free(iter);
            ghostty_render_state_free(rs);
            ghostty_terminal_free(term);
        }
    }

    #[test]
    #[ignore = "Phase 0/1 基准对比，手动运行"]
    fn probe_100k_text_read_speed() {
        unsafe {
            let mut term: GhosttyTerminal = ptr::null_mut();
            assert_eq!(
                ghostty_terminal_new(ptr::null(), &raw mut term, 200, 50),
                GHOSTTY_SUCCESS
            );
            let unlimited = usize::MAX;
            let max_lines: usize = 100_000;
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
                (&raw const unlimited).cast(),
            );
            ghostty_terminal_set(
                term,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                (&raw const max_lines).cast(),
            );

            let big: String = (0..100_050)
                .map(|i| {
                    format!(
                        "\x1b[32m2026-10-15 12:00:00\x1b[0m INFO 服务启动完成 request_id={i:016x} path=/api/v1/hosts status=200 {}\r\n",
                        "x".repeat(100)
                    )
                })
                .collect();
            ghostty_terminal_vt_write(term, big.as_ptr(), big.len());

            // Method 1: GhosttyFormatter PLAIN (unwrap=false, trim=true)
            let mut fmt: GhosttyFormatter = ptr::null_mut();
            ghostty_formatter_terminal_new(ptr::null(), &raw mut fmt, term);
            let emit = GHOSTTY_FORMATTER_FORMAT_PLAIN;
            let unwrap_flag = false;
            let trim = true;
            ghostty_formatter_set(fmt, GHOSTTY_FORMATTER_OPT_EMIT, (&raw const emit).cast());
            ghostty_formatter_set(
                fmt,
                GHOSTTY_FORMATTER_OPT_UNWRAP,
                (&raw const unwrap_flag).cast(),
            );
            ghostty_formatter_set(fmt, GHOSTTY_FORMATTER_OPT_TRIM, (&raw const trim).cast());

            let t0 = Instant::now();
            let mut ptr_out: *mut u8 = ptr::null_mut();
            let mut len_out: usize = 0;
            assert_eq!(
                ghostty_formatter_format_alloc(
                    fmt,
                    ptr::null(),
                    &raw mut ptr_out,
                    &raw mut len_out
                ),
                GHOSTTY_SUCCESS
            );
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("GhosttyFormatter PLAIN 100k lines: {len_out} bytes in {ms:.1} ms");
            ghostty_free(ptr::null(), ptr_out, len_out);

            // Method 2: RenderState chunked overscan (4096 rows per chunk)
            let layout = CellLayout::get();
            let mut rs: GhosttyRenderState = ptr::null_mut();
            let mut row_iter: GhosttyRenderStateRowIterator = ptr::null_mut();
            ghostty_render_state_new(ptr::null(), &raw mut rs);
            ghostty_render_state_row_iterator_new(ptr::null(), &raw mut row_iter);
            let overscan = GhosttyRenderStateOverscan {
                above: 4096,
                below: 0,
            };
            ghostty_render_state_set(
                rs,
                GHOSTTY_RENDER_STATE_OPT_OVERSCAN,
                (&raw const overscan).cast(),
            );
            let mut sb = GhosttyTerminalScrollbar::default();
            ghostty_terminal_get(term, GHOSTTY_TERMINAL_DATA_SCROLLBAR, (&raw mut sb).cast());
            let raw_hist = (sb.total - sb.len) as usize;
            let t1 = Instant::now();
            let mut total_bytes = 0usize;
            let mut row_cursor = raw_hist;
            let mut line_buf = String::with_capacity(256);
            loop {
                let bhv = GhosttyTerminalScrollViewport::row(row_cursor);
                ghostty_terminal_scroll_viewport(term, bhv);
                ghostty_render_state_update(rs, term);
                ghostty_render_state_get(
                    rs,
                    GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                    (&raw mut row_iter).cast(),
                );
                while ghostty_render_state_row_iterator_next(row_iter) {
                    let mut view = GhosttyCellsView {
                        ptr: ptr::null(),
                        len: 0,
                    };
                    ghostty_render_state_row_get(
                        row_iter,
                        GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW,
                        (&raw mut view).cast(),
                    );
                    let slice = std::slice::from_raw_parts(view.ptr, view.len);
                    line_buf.clear();
                    for &c in slice {
                        let wide = layout.wide.extract(c) as c_int;
                        if wide == GHOSTTY_CELL_WIDE_SPACER_TAIL
                            || wide == GHOSTTY_CELL_WIDE_SPACER_HEAD
                        {
                            continue;
                        }
                        let tag = layout.content_tag.extract(c) as c_int;
                        if tag == GHOSTTY_CELL_CONTENT_CODEPOINT
                            || tag == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME
                        {
                            let cp = layout.content_codepoint.extract(c) as u32;
                            if let Some(ch) = char::from_u32(if cp == 0 { b' ' as u32 } else { cp })
                            {
                                line_buf.push(ch);
                            }
                        } else {
                            line_buf.push(' ');
                        }
                    }
                    total_bytes += line_buf.trim_end_matches(' ').len();
                }
                if row_cursor == 0 {
                    break;
                }
                row_cursor = row_cursor.saturating_sub(4096);
            }
            ghostty_terminal_scroll_viewport(term, GhosttyTerminalScrollViewport::bottom());
            let ms2 = t1.elapsed().as_secs_f64() * 1000.0;
            println!(
                "RenderState chunked 4096 overscan 100k lines: {total_bytes} bytes in {ms2:.1} ms"
            );

            ghostty_render_state_row_iterator_free(row_iter);
            ghostty_render_state_free(rs);
            ghostty_formatter_free(fmt);
            ghostty_terminal_free(term);
        }
    }
}
