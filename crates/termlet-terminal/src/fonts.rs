//! 终端字体：内置 JetBrains Mono（SIL OFL 1.1，许可文本随安装包分发），中日韩文字与符号由系统字体后备，
//! 按 emoji 显示的字符用系统的彩色 emoji 字体。

use std::borrow::Cow;

use gpui_kit::{App, FontFallbacks};
use unicode_properties::{EmojiStatus, UnicodeEmoji};

/// 内置字体的家族名。
pub const DEFAULT_FAMILY: &str = "JetBrains Mono";

/// 系统的彩色 emoji 字体。按 emoji 显示的字符（见 [`shows_as_emoji`]）直接用它：Windows 的后备字体中 Segoe UI Symbol
/// 排在前面（✔ ★ 等符号按文字显示），它也有 emoji 的黑白字形，经后备字体就画成了黑白的。
pub const EMOJI_FAMILY: &str = if cfg!(windows) {
    "Segoe UI Emoji"
} else if cfg!(target_os = "macos") {
    "Apple Color Emoji"
} else {
    "Noto Color Emoji"
};

/// 格子里的字符是否按 emoji 显示（用 [`EMOJI_FAMILY`]）：
/// - 紧跟 U+FE0E（VS15）时强制按文字显示；
/// - 紧跟 U+FE0F（VS16）的 emoji 字符（如 ❤️、☀️、1️⃣）按 emoji 显示；
/// - 区域指示符成对组成国旗（如 🇨🇳）、emoji 肤色修饰符（如 👍🏻、☝🏻）、键帽组合符 U+20E3、ZWJ 序列（如 👨‍👩‍👧‍👦）
///   按 emoji 显示；
/// - 其余仅默认按 emoji 显示的字符（Emoji_Presentation=Yes）走彩色字体；✔ ★ ☀ 等符号照旧用终端字体与后备字体。
///
/// `extra` 是格子中 `c` 后面的组合字符切片。
pub fn shows_as_emoji(c: char, extra: &[char]) -> bool {
    match extra.first().copied() {
        Some('\u{FE0E}') => return false,
        Some('\u{FE0F}') => return c.is_emoji_char(),
        // 国旗：两个区域指示符（U+1F1E6..=U+1F1FF）组成一个宽字符字素簇
        Some('\u{1F1E6}'..='\u{1F1FF}') if matches!(c, '\u{1F1E6}'..='\u{1F1FF}') => return true,
        // 肤色修饰符（如 ☝🏻 = U+261D + U+1F3FB，主码点本身非默认 EmojiPresentation）
        Some('\u{1F3FB}'..='\u{1F3FF}') if c.is_emoji_char() => return true,
        _ => {}
    }
    if !extra.is_empty()
        && c.is_emoji_char()
        && extra.iter().any(|&ch| ch == '\u{200D}' || ch == '\u{20E3}')
    {
        return true;
    }
    // 默认按 emoji 显示的字符从 U+231A（⌚）起，之前的（ASCII、拉丁字母等）不用查表
    c >= '\u{231A}'
        && matches!(
            c.emoji_status(),
            EmojiStatus::EmojiPresentation
                | EmojiStatus::EmojiPresentationAndModifierBase
                | EmojiStatus::EmojiPresentationAndEmojiComponent
                | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
        )
}

/// JetBrains Mono 的许可文本（随安装包放在 licenses 目录下）。
pub const LICENSE: &str = include_str!("../assets/fonts/JetBrainsMono-OFL.txt");

/// 把内置字体注册到 GPUI 的文字系统（启动时调用一次）。
pub fn register(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf")),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMono-BoldItalic.ttf"
        )),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("注册内置终端字体失败：{e}");
    }
}

/// 中日韩共用的汉字优先用哪种语言的字形（按界面语言）：日文界面的汉字用日文字体，不显示成中文的字形。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CjkPreference {
    #[default]
    Chinese,
    Japanese,
    Korean,
}

/// 后备字体：主字体没有的字符（中文、日文、韩文、符号、表情）按顺序在这些字体中查找；汉字优先用中文字体。
pub fn default_fallbacks() -> FontFallbacks {
    fallbacks(CjkPreference::Chinese)
}

/// 后备字体：先是等宽字体，再是中日韩字体（`prefer` 那种语言的排在前面），最后是符号与表情。
pub fn fallbacks(prefer: CjkPreference) -> FontFallbacks {
    FontFallbacks::from_fonts(
        fallback_names(prefer)
            .into_iter()
            .map(str::to_string)
            .collect(),
    )
}

fn fallback_names(prefer: CjkPreference) -> Vec<&'static str> {
    let (mono, chinese, japanese, korean, symbols): (&[&str], &[&str], &[&str], &[&str], &[&str]) =
        if cfg!(windows) {
            (
                &["Cascadia Mono", "Consolas"],
                &["Microsoft YaHei UI", "Microsoft YaHei", "SimSun"],
                &["Yu Gothic UI", "Meiryo"],
                &["Malgun Gothic"],
                &["Segoe UI Symbol", EMOJI_FAMILY],
            )
        } else if cfg!(target_os = "macos") {
            (
                &["Menlo"],
                &["PingFang SC"],
                &["Hiragino Sans"],
                &["Apple SD Gothic Neo"],
                &[EMOJI_FAMILY],
            )
        } else {
            (
                &["DejaVu Sans Mono"],
                &["Noto Sans Mono CJK SC", "Noto Sans CJK SC"],
                &["Noto Sans Mono CJK JP", "Noto Sans CJK JP"],
                &["Noto Sans Mono CJK KR", "Noto Sans CJK KR"],
                &[EMOJI_FAMILY],
            )
        };
    let cjk: [&[&str]; 3] = match prefer {
        CjkPreference::Chinese => [chinese, japanese, korean],
        CjkPreference::Japanese => [japanese, chinese, korean],
        CjkPreference::Korean => [korean, chinese, japanese],
    };
    let mut names = mono.to_vec();
    for group in cjk {
        names.extend_from_slice(group);
    }
    names.extend_from_slice(symbols);
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    // 默认按 emoji 显示的（含肤色、ZWJ 序列的第一个字符）用彩色字体，后面跟着别的组合字符也一样
    #[test]
    fn emoji_presentation_uses_color_font() {
        for c in "🐮📣😀👍🏻✅⌚🦀".chars() {
            assert!(shows_as_emoji(c, &[]), "{c:?}");
            assert!(shows_as_emoji(c, &['\u{200D}']), "{c:?}");
        }
        // 非默认 EmojiPresentation 但跟肤色修饰符（☝🏻）、国旗（🇨🇳）、键帽（1️⃣ / 1⃣）、ZWJ（❤️‍🔥）也走彩色字体
        assert!(shows_as_emoji('\u{261D}', &['\u{1F3FB}']));
        assert!(shows_as_emoji('\u{1F1E8}', &['\u{1F1F3}']));
        assert!(shows_as_emoji('1', &['\u{FE0F}', '\u{20E3}']));
        assert!(shows_as_emoji('1', &['\u{20E3}']));
        assert!(shows_as_emoji('\u{2764}', &['\u{200D}', '\u{1F525}']));
    }

    #[test]
    fn variation_selectors_choose_presentation() {
        // 默认按文字显示的 emoji 字符（含数字键帽的数字、#）后面跟着 U+FE0F 时按 emoji 显示
        for c in "❤☀✔1#".chars() {
            assert!(shows_as_emoji(c, &['\u{FE0F}']), "{c:?}");
        }
        // 跟着 U+FE0E 的按文字显示
        for c in "😀⌚❤".chars() {
            assert!(!shows_as_emoji(c, &['\u{FE0E}']), "{c:?}");
        }
        // 不是 emoji 的字符跟着 U+FE0F 也不换字体
        for c in "a中★".chars() {
            assert!(!shows_as_emoji(c, &['\u{FE0F}']), "{c:?}");
        }
    }

    // 默认按文字显示的符号、中日韩文字、ASCII 与制表线照旧用终端字体与后备字体，后面跟着组合字符也一样
    #[test]
    fn text_presentation_keeps_text_fonts() {
        for c in "✔★☀↑❤☺©™中あ한a1#*─█".chars() {
            assert!(!shows_as_emoji(c, &[]), "{c:?}");
            assert!(!shows_as_emoji(c, &['\u{301}']), "{c:?}");
        }
    }

    // 优先的那种语言的字体排在其他中日韩字体之前，等宽字体始终在最前、符号与表情在最后，一个也不少
    #[test]
    fn preferred_cjk_fonts_come_first() {
        let chinese = fallback_names(CjkPreference::Chinese);
        for prefer in [CjkPreference::Japanese, CjkPreference::Korean] {
            let names = fallback_names(prefer);
            let mut sorted = names.clone();
            sorted.sort_unstable();
            let mut expected = chinese.clone();
            expected.sort_unstable();
            assert_eq!(sorted, expected);
            assert_eq!(names.first(), chinese.first());
            assert_eq!(names.last(), chinese.last());
        }
        let position = |names: &[&str], font: &str| names.iter().position(|n| *n == font).unwrap();
        let (zh, ja, ko) = if cfg!(windows) {
            ("Microsoft YaHei UI", "Yu Gothic UI", "Malgun Gothic")
        } else if cfg!(target_os = "macos") {
            ("PingFang SC", "Hiragino Sans", "Apple SD Gothic Neo")
        } else {
            ("Noto Sans CJK SC", "Noto Sans CJK JP", "Noto Sans CJK KR")
        };
        assert!(position(&chinese, zh) < position(&chinese, ja));
        let japanese = fallback_names(CjkPreference::Japanese);
        assert!(position(&japanese, ja) < position(&japanese, zh));
        let korean = fallback_names(CjkPreference::Korean);
        assert!(position(&korean, ko) < position(&korean, zh));
    }
}
