//! 深浅色切换通知（DEC 私有模式 2031，contour 提出，kitty、Ghostty、foot 等支持；
//! <https://contour-terminal.org/vt-extensions/color-palette-update-notifications/>）。
//!
//! 程序用 `CSI ? 2031 h` 开启、`CSI ? 2031 l` 关闭。开启后终端配色的背景在深浅之间变了时（界面切换浅色 / 深色、
//! 换配色）终端主动发 `CSI ? 997 ; 1 n`（深色）或 `CSI ? 997 ; 2 n`（浅色），Claude Code、Neovim 等据此跟着切换。
//! 不论是否开启，`CSI ? 996 n` 都回答当前的深浅，`CSI ? 2031 $ p`（DECRQM）回答是否开启。协议状态与查询应答由
//! `libghostty-vt` 内核原生维护，这里按终端配色的背景相对亮度判断深浅（与界面主题无关；程序用 OSC 11 改过的背景不算）。

use crate::colors::Rgb;

/// 终端配色的深浅。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    /// 按背景的相对亮度（WCAG）判断：白字比黑字在它上面更清楚的是深色。
    pub fn of_background(background: Rgb) -> Self {
        let channel = |c: u8| {
            let v = f64::from(c) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance = 0.2126 * channel(background.r)
            + 0.7152 * channel(background.g)
            + 0.0722 * channel(background.b);
        // 与白色的对比度（1.05 / (L + 0.05)）大于与黑色的（(L + 0.05) / 0.05）
        if 1.05 / (luminance + 0.05) > (luminance + 0.05) / 0.05 {
            Theme::Dark
        } else {
            Theme::Light
        }
    }

    /// 通知与查询的回答：`CSI ? 997 ; 1 n`（深色）或 `CSI ? 997 ; 2 n`（浅色）。
    pub fn report(self) -> String {
        let code = match self {
            Theme::Dark => 1,
            Theme::Light => 2,
        };
        format!("\x1b[?997;{code}n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(hex: u32) -> Rgb {
        Rgb {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
        }
    }

    #[test]
    fn theme_by_background_luminance() {
        for dark in [0x000000, 0x1e1e1e, 0x282c34, 0x002b36, 0x1e1e2e, 0x5a5a5a] {
            assert_eq!(Theme::of_background(rgb(dark)), Theme::Dark, "{dark:06x}");
        }
        for light in [0xffffff, 0xfdf6e3, 0xeff1f5, 0xfafafa, 0xa0a0a0] {
            assert_eq!(
                Theme::of_background(rgb(light)),
                Theme::Light,
                "{light:06x}"
            );
        }
        assert_eq!(Theme::Dark.report(), "\x1b[?997;1n");
        assert_eq!(Theme::Light.report(), "\x1b[?997;2n");
    }
}
