//! PowerShell（Windows PowerShell 5.1 与 PowerShell 7+ `pwsh`）在已打开的终端中执行命令的协议。
//!
//! 设计要点：
//! - **穿透 ConPTY 的动态拼接哨兵**：旧版 Windows Server ConPTY 可能过滤私有 OSC 序列，因此改用纯 ASCII
//!   动态拼接哨兵（`__TL_P_<nonce>_2__`、`__TL_B_<nonce>__`、`__TL_E_<nonce>_<code >__`）。输入行中把前缀拆成
//!   `"__TL_"+"B_..."`，回显里永远不会出现完整哨兵，只有真正执行后才会输出。
//! - **清草稿行**：探测前发 `Ctrl+Home`（`ESC [ 1 ; 5 H`，`BackwardDeleteLine`）与 `Ctrl+End`
//!   （`ESC [ 1 ; 5 F`，`ForwardDeleteLine`）：同一批字节里发 `ESC + 空格` 会被 ConPTY 解码成 `Alt+Space`
//!   而清不掉草稿，而这两条 CSI 序列不怕 TCP 粘包、在 PSReadLine Windows 模式与原生 Windows Console 中都能
//!   清掉光标前后的草稿，且在 Emacs 模式与 POSIX readline 下无害、不发 `Ctrl+C` 以免误杀前台程序。
//! - **当前会话内点源执行**：命令统一规范化换行为 `\n`、末尾追加 `$__tl_ok=$?` 后做 UTF-8 Base64 编码，
//!   通过 `. ([ScriptBlock]::Create(...)) | Out-Host` 在当前会话内点源执行——彻底免疫引号、`$变量`、反引号、
//!   中文与多行转义问题，完整保留当前目录、环境变量、会话变量与提权状态，并让 `Out-Host` 同步刷完表格输出后再写结束哨兵。
//! - **退出码**：执行前清零 `$global:LASTEXITCODE`，`catch` 捕获终止异常（含语法错误），最后按
//!   `异常(1) > 非零 $LASTEXITCODE > cmdlet 非终止失败(!$__tl_ok → 1) > 0` 归集并清理临时变量。

use super::{ANSI, EndMatch, MAX_LINE, TerminalError};

pub(super) fn probe_mark(nonce: &str) -> Vec<u8> {
    format!("__TL_P_{nonce}_2__").into_bytes()
}

pub(super) fn begin_mark(nonce: &str) -> Vec<u8> {
    format!("__TL_B_{nonce}__").into_bytes()
}

pub(super) fn end_prefix(nonce: &str) -> Vec<u8> {
    format!("__TL_E_{nonce}_").into_bytes()
}

/// 解析结束标记前缀之后的 `<退出码>__`。
pub(super) fn parse_end(rest: &[u8]) -> EndMatch {
    let close = rest.windows(2).position(|w| w == b"__");
    if close.is_none() && rest.len() < 16 {
        return EndMatch::Incomplete;
    }
    let code = close
        .and_then(|j| std::str::from_utf8(&rest[..j]).ok())
        .and_then(|t| t.parse::<i32>().ok())
        .unwrap_or(-1);
    EndMatch::Complete(code)
}

/// 探测行：先用 Ctrl+Home + Ctrl+End 清掉光标前后可能残留的输入草稿，再让 PowerShell 计算 `(1+1)` 输出完整哨兵。
pub(super) fn probe_line(nonce: &str) -> String {
    format!("\x1b[1;5H\x1b[1;5F [Console]::Write(\"`n__TL_\"+\"P_{nonce}_\"+(1+1)+\"__`n\")\r")
}

/// 执行行：UTF-8 Base64 编码后在当前 PowerShell 会话内点源执行。
pub(super) fn exec_line(nonce: &str, command: &str) -> Result<String, TerminalError> {
    // 末尾追加 `$__tl_ok=$?` 在脚本块内部捕获 cmdlet 的非终止错误（外层 `| Out-Host` 会把 `$?` 重置为 `$true`）
    let wrapped = format!("{}\n$__tl_ok=$?", command.replace("\r\n", "\n"));
    let b64 = data_encoding::BASE64.encode(wrapped.as_bytes());
    let line = format!(
        " $global:LASTEXITCODE=0;$__tl_e=0;$__tl_ok=$true;[Console]::Write(\"`n__TL_\"+\"B_{nonce}__`n\");try{{. ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64}'))))|Out-Host}}catch{{[Console]::WriteLine(($_|Out-String -Width 4096).TrimEnd());$__tl_e=1}};$__tl_c=if($__tl_e -ne 0){{$__tl_e}}elseif($LASTEXITCODE -is [int] -and $LASTEXITCODE -ne 0){{$LASTEXITCODE}}elseif(-not $__tl_ok){{1}}else{{0}};[Console]::Write(\"`n__TL_\"+\"E_{nonce}_\"+$__tl_c+\"__`n\");Remove-Variable __tl_e,__tl_ok,__tl_c -ErrorAction SilentlyContinue\r"
    );
    if line.len() > MAX_LINE {
        return Err(TerminalError::TooLong);
    }
    Ok(line)
}

/// 判断终端光标所在行是否像 PowerShell 的默认提示符（如 `PS C:\Users\a>`、`PS /home/a>`、`[srv]: PS C:\>`、`PS>`）。
/// 只用作“优先探测哪一种 shell”的提示，不匹配时仍会通过探测回退识别（例如自定义 Starship / Oh-My-Posh 提示符）。
pub fn looks_like_prompt(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || !trimmed.ends_with('>') {
        return false;
    }
    // 去掉末尾的 `>`（支持嵌套提示符 `>>`）
    let body = trimmed.trim_end_matches('>');
    if body == "PS" || body.starts_with("PS ") {
        return true;
    }
    // Enter-PSSession 远程提示符：`[hostname]: PS C:\Users\...>`
    body.starts_with('[') && body.contains("]: PS ")
}

/// 清理 PowerShell（含 Windows ConPTY 渲染）的原始输出：
/// - ConPTY 在未滚屏时常用光标定位 `CSI row;col H`（或 `f`）换到下一行，而不是发 `\r\n`；
/// - ConPTY 也常用 `CSI n C` 代替连续空格；
/// - 其余控制序列按常规去除，再去掉我们自己写在 B 之后与 E 之前的各一个换行。
pub(super) fn clean_output(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut last_row: Option<u32> = None;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            // 解析一个 CSI 序列：`ESC [ <params> <intermediates> <final>`
            let start = i;
            let mut j = i + 2;
            while j < bytes.len() && (0x30..=0x3f).contains(&bytes[j]) {
                j += 1;
            }
            let params_end = j;
            while j < bytes.len() && (0x20..=0x2f).contains(&bytes[j]) {
                j += 1;
            }
            if j < bytes.len() && (0x40..=0x7e).contains(&bytes[j]) {
                let params = &text[start + 2..params_end];
                let final_byte = bytes[j];
                i = j + 1;
                match final_byte {
                    // CUP / HVP：`CSI row;col H` —— ConPTY 换到不同行时补一个换行（除非前面已有换行）
                    b'H' | b'f' => {
                        let (row, col) = parse_row_col(params);
                        let row_changed = last_row.is_none_or(|prev| prev != row);
                        last_row = Some(row);
                        if row_changed && !out.is_empty() && !out.ends_with('\n') && col == 1 {
                            out.push('\n');
                        }
                    }
                    // CNL / CUD：`CSI n E` / `CSI n B` —— 向下移动行
                    b'E' => {
                        let n = params.parse::<u32>().unwrap_or(1).max(1);
                        if let Some(r) = last_row {
                            last_row = Some(r.saturating_add(n));
                        }
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                    // CUF：`CSI n C` —— ConPTY 用光标右移跳过空白格（如表格列间空格）
                    b'C' => {
                        let n = params.parse::<usize>().unwrap_or(1).clamp(1, 256);
                        for _ in 0..n {
                            out.push(' ');
                        }
                    }
                    _ => {}
                }
                continue;
            }
        }
        // 非 CSI 或不完整序列：按完整 UTF-8 字符推进
        let ch = text[i..].chars().next().unwrap();
        if ch == '\n' {
            if let Some(r) = last_row {
                last_row = Some(r.saturating_add(1));
            }
            out.push('\n');
        } else if ch != '\r' {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    // 去掉其余非 CSI 的 ESC 序列（如 OSC 标题、两字节 ESC）
    let cleaned = ANSI.replace_all(&out, "");
    // 去掉 B 哨兵自带的一个前导换行与 E 哨兵自带的一个尾随换行（只各去一个，保留命令本身的输出换行）
    let s = cleaned.strip_prefix('\n').unwrap_or(&cleaned);
    let s = s.strip_suffix('\n').unwrap_or(s);
    s.to_string()
}

fn parse_row_col(params: &str) -> (u32, u32) {
    let mut parts = params.split(';');
    let row = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(1);
    let col = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(1);
    (row, col)
}
