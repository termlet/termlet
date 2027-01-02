//! kitty 键盘协议（<https://sw.kovidgoyal.net/kitty/keyboard-protocol/>）中由程序设置的渐进增强标志。
//!
//! 标志栈（主屏幕与备用屏幕各一个栈、压栈 / 出栈 / 修改 / 查询 / RIS 清空）由 `libghostty-vt` 内核原生维护；
//! 引擎经 [`crate::grid::TerminalModes::keyboard`] 把当前所在屏幕生效的 [`KeyboardFlags`] 暴露给视图，
//! 视图按它编码按键（见 [`crate::keys::encode_key`]）。

use std::ops::BitOr;

/// 渐进增强标志。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyboardFlags(u8);

impl KeyboardFlags {
    /// 不开启（旧的编码）
    pub const NONE: Self = Self(0);
    /// 0b1：消歧义转义码（Esc、带 Ctrl / Alt 的键等改用 `CSI u`）
    pub const DISAMBIGUATE: Self = Self(0b1);
    /// 0b10：报告按住重复与松开
    pub const REPORT_EVENTS: Self = Self(0b10);
    /// 0b100：同时报告按下 Shift 时的键
    pub const REPORT_ALTERNATES: Self = Self(0b100);
    /// 0b1000：所有的键（包括输入文字的键与回车、Tab、退格）都用转义码报告
    pub const REPORT_ALL_KEYS: Self = Self(0b1000);
    /// 0b10000：转义码中带上按键输入的文字（与 [`Self::REPORT_ALL_KEYS`] 一起用）
    pub const REPORT_TEXT: Self = Self(0b1_0000);
    const KNOWN: u16 = 0b1_1111;

    /// 程序给的数值，不认识的位忽略。
    pub fn from_bits(bits: u16) -> Self {
        Self((bits & Self::KNOWN) as u8)
    }

    pub fn bits(self) -> u8 {
        self.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for KeyboardFlags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_unknown_bits_and_combines_flags() {
        assert!(KeyboardFlags::NONE.is_empty());
        assert_eq!(KeyboardFlags::from_bits(0xff).bits(), 0b1_1111);
        let combined = KeyboardFlags::DISAMBIGUATE | KeyboardFlags::REPORT_EVENTS;
        assert!(combined.contains(KeyboardFlags::DISAMBIGUATE));
        assert!(combined.contains(KeyboardFlags::REPORT_EVENTS));
        assert!(!combined.contains(KeyboardFlags::REPORT_TEXT));
    }
}
