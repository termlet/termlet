//! POSIX shell（bash、sh、zsh、dash、ash 等）在已打开的终端中执行命令的协议。
//!
//! 标记使用终端不显示的私有 OSC 序列（`ESC ] 6973 ; …… BEL`）：回显的命令行中也有标记文字，
//! 但其中是字面的 `\033` 而非 ESC 字节，不会被误认。

use super::{EndMatch, MAX_LINE, TerminalError};

fn mark(nonce: &str, kind: &str) -> Vec<u8> {
    format!("\x1b]6973;{kind};{nonce}").into_bytes()
}

/// 探测标记：带 `$((1+1))` 的结果，只有 POSIX shell 会输出 `;2`。
pub(super) fn probe_mark(nonce: &str) -> Vec<u8> {
    let mut m = mark(nonce, "P");
    m.extend_from_slice(b";2\x07");
    m
}

pub(super) fn begin_mark(nonce: &str) -> Vec<u8> {
    let mut m = mark(nonce, "B");
    m.push(0x07);
    m
}

pub(super) fn end_prefix(nonce: &str) -> Vec<u8> {
    mark(nonce, "E")
}

/// 解析结束标记前缀之后的 `;<退出码> BEL`。
pub(super) fn parse_end(rest: &[u8]) -> EndMatch {
    let bel = rest.iter().position(|&b| b == 0x07);
    if bel.is_none() && rest.len() < 16 {
        return EndMatch::Incomplete;
    }
    let mut code = -1;
    if let Some(j) = bel
        && j > 1
        && rest[0] == b';'
        && let Some(n) = std::str::from_utf8(&rest[1..j])
            .ok()
            .and_then(|t| t.parse().ok())
    {
        code = n;
    }
    EndMatch::Complete(code)
}

/// 探测行：先清掉输入行中可能残留的内容（Ctrl+U），再以空格开头避免进历史；
/// 用 POSIX 标准 `case 1 in 1) ...;; esac` 包一层：POSIX shell 零开销执行，而 Windows PowerShell 5.1 的
/// PSReadLine（Windows 模式）会把 `\x15` 当字面字符插入行首——`if :; then` 紧跟在 `\x15` 后会被当成普通参数，
/// 退化成 `\x15` / `then` / `fi` 三次慢速模块自动扫描；`case` 中的 `1)` 与 `;;` 即使前面有 `\x15` 也会在
/// PowerShell 5.1 / 7+ 解析期立刻报 `ParserError`（`IncompleteInput = false`），零命令查找、毫秒级触发回退。
pub(super) fn probe_line(nonce: &str) -> String {
    format!("\x15 case 1 in 1) printf '\\033]6973;P;{nonce};%d\\007' $((1+1));; esac\r")
}

/// 执行行；`command` 是按终端的编码编码后的字节。
pub(super) fn exec_line(nonce: &str, command: &[u8]) -> Result<String, TerminalError> {
    let line = format!(
        " printf '\\033]6973;B;{nonce}\\007'; \"$(command -v bash || command -v sh)\" -c \"$(printf '{}')\" </dev/null 2>&1; printf '\\033]6973;E;{nonce};%d\\007' $?\r",
        shell_quote(command)
    );
    if line.len() > MAX_LINE {
        return Err(TerminalError::TooLong);
    }
    Ok(line)
}

/// 把命令写成 printf 的格式串（放在单引号中）：字母、数字与少数安全的字符原样，其余字节写成 `\ooo`，
/// 避免引号、反斜杠、`%` 与非 ASCII 字符在交互式 shell 与 printf 中被解释。
pub(super) fn shell_quote(command: &[u8]) -> String {
    let mut out = String::with_capacity(command.len());
    for &c in command {
        if c.is_ascii_alphanumeric() || b" ./-_=:,+@#".contains(&c) {
            out.push(c as char);
        } else {
            out.push_str(&format!("\\{c:03o}"));
        }
    }
    out
}
