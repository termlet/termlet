//! 在已打开的终端中执行一条命令并取回输出与退出码：`termlet exec --terminal`（堡垒机或硬件密钥主机不能新建连接，
//! 命令写进用户看得见的终端里执行）、MCP `run_command(terminal: true)` 以及撰写栏的“执行并对比”都用它。
//!
//! 同时支持 **POSIX shell**（bash、sh、zsh、dash、ash 等，见 [`posix`]）与 **PowerShell**（Windows PowerShell 5.1
//! 与 PowerShell 7+ `pwsh`，见 [`powershell`]）：
//!
//! 1. 先按 [`ShellKind`] 提示顺序探测：优先向最可能匹配的 shell 发探测行（POSIX 走不可见的 `OSC 6973`，
//!    PowerShell 走穿透 ConPTY 的动态拼接 ASCII 哨兵 `__TL_P_..._2__`）；首选无回应或命中对方错误特征时自动回退
//!    探测另一种，总等待不超过 [`PROBE_WAIT`]，都无回应时按终端忙处理（正在运行别的程序或是不支持的 shell）。
//! 2. 探测通过后发送对应 shell 的执行行：
//!    - POSIX：经 `printf` 八进制转义交给 `bash` / `sh` 子进程执行，标准输入为 `/dev/null`，标准错误并入输出；
//!    - PowerShell：经 UTF-8 Base64 编码后在当前会话内点源执行（保留当前目录、环境变量、会话变量与提权状态），
//!      精确归集 `$LASTEXITCODE`、cmdlet `$?` 与异常退出码。
//! 3. 截取 B 与 E 之间的输出，去掉控制序列，换行统一为 `\n`。
//!
//! # 界面怎么用
//!
//! 1. 找到目标终端（这台主机最新打开、已连接的 SSH 终端）。没有时返回 [`TerminalError::NotOpen`]；终端在运行全屏程序
//!    （备用屏幕）、正在传输文件、还在重连、或其中已有一次执行时返回 [`TerminalError::Busy`]。
//! 2. `let run = TermRun::with_hint(limit, preferred_shell)`，把 [`TermRun::feed`] 接到终端的输出旁路（解析线程上每批输出调用一次，很轻）。
//! 3. `run.execute(write, command, encoding, canceled, closed).await`：内部在核心的运行时上执行，返回的 future 可以在
//!    GPUI 的任务里直接 `await`。`write` 把字节写进终端的输入（与用户打字相同的路径），返回 `false` 表示写不进去；
//!    `canceled` 在调用方不再等待时完成（命令行工具退出：向终端发送 Ctrl+C），`closed` 在终端关闭时完成。
//! 4. 结束后从输出旁路上去掉它，并可用 [`TermRun::shell`] 缓存本次识别到的 shell 类型以加速下一次执行。

mod posix;
mod powershell;

use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use regex::Regex;
use tokio::sync::watch;

use crate::charset::InputEncoder;
use crate::model::Encoding;

pub use powershell::looks_like_prompt as looks_like_powershell_prompt;

/// 等待探测标记的总最长时间（首选与回退合计）。
pub const PROBE_WAIT: Duration = Duration::from_secs(5);

/// 输入行的最大长度（bash、dash 与 PowerShell 交互行编辑能接受的范围）。
pub const MAX_LINE: usize = 4000;

/// 没有指定输出上限时，B 标记之后最多保留的字节数。
const MAX_RUN_OUTPUT: usize = 16 << 20;

/// 要从输出中去掉的控制序列：CSI、OSC、其他两字节的 ESC 序列。
static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]")
        .expect("控制序列的正则")
});

/// 终端中正在运行的 shell 类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    /// bash、sh、zsh、dash、ash 等 POSIX shell
    Posix,
    /// Windows PowerShell 5.1 或 PowerShell 7+ (`pwsh`)
    PowerShell,
}

impl ShellKind {
    fn other(self) -> Self {
        match self {
            ShellKind::Posix => ShellKind::PowerShell,
            ShellKind::PowerShell => ShellKind::Posix,
        }
    }
}

/// 结束标记后缀的解析状态。
pub(super) enum EndMatch {
    /// 结束分隔符还没到齐，等下一批输出再扫
    Incomplete,
    /// 结束标记已完整，携带解析出的退出码（无法解析时为 -1）
    Complete(i32),
}

/// 执行的结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalOutput {
    /// 退出码；结束标记中的退出码读不出来时为 -1
    pub exit_code: i32,
    /// 标准输出与标准错误（并在一起），去掉了控制序列，换行为 `\n`
    pub output: String,
    pub truncated: bool,
}

/// 不能在终端中执行的原因。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TerminalError {
    /// 这台主机没有在 Termlet 中打开的终端
    #[error("这台主机没有在 Termlet 中打开的终端")]
    NotOpen,
    /// 终端不在等待输入（正在运行程序、全屏程序或文件传输）
    #[error("终端正忙（正在运行程序或全屏程序），请回到 shell 提示符后重试")]
    Busy,
    /// 执行中终端被关闭
    #[error("终端已关闭")]
    Closed,
    /// 命令转义或编码后超过 [`MAX_LINE`]
    #[error("命令太长，不能在终端中执行（请改用脚本文件）")]
    TooLong,
    /// 调用方不再等待（已向终端发送 Ctrl+C）
    #[error("已取消")]
    Canceled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// 等探测标记
    Probe,
    /// 等 B 标记
    Begin,
    /// 等 E 标记
    Body,
    Done,
}

struct State {
    /// 正在首选探测的 shell（用于识别明显不匹配的报错，提前触发回退）
    probing: ShellKind,
    /// 是否已经切到回退探测（回退后不再触发快速失败）
    fallback_sent: bool,
    /// 探测确认后的 shell 类型
    shell: Option<ShellKind>,
    /// B 标记之后最多保留的字节数，超过的丢弃（之后只找 E 标记）
    keep: usize,
    /// 要在其中找标记的输出：找探测、B 标记时只留末尾可能是标记开头的部分；找到 B 之后是它之后的输出
    buf: Vec<u8>,
    /// buf 中已找过标记的长度：下次从它往前留出标记长度的位置找起，跨段的标记也能找到
    scanned: usize,
    exit: i32,
    out: Vec<u8>,
    truncated: bool,
}

/// 进行中的一次执行：输出旁路把输出交给 [`TermRun::feed`]，找到标记时通知等待的一方。
///
/// 输出可能很多（例如 cat 一个大文件），而 `feed` 在解析线程上同步执行：缓存有上限，每段输出只扫描新增的部分。
pub struct TermRun {
    nonce: String,
    limit: usize,
    preferred: ShellKind,
    state: Mutex<State>,
    phase: watch::Sender<Phase>,
    mismatch: watch::Sender<bool>,
    probe_wait: Duration,
}

impl TermRun {
    /// 新的一次执行（优先探测 POSIX shell，无回应时回退 PowerShell）；输出最多返回 `limit` 字节（0 表示不限，按 16MB）。
    pub fn new(limit: usize) -> Arc<Self> {
        Self::with_hint(limit, None)
    }

    /// 带首选 shell 提示的新执行（如由终端提示符、上次缓存或系统识别得出，避免在 PowerShell 里盲发 POSIX 探测）。
    pub fn with_hint(limit: usize, preferred: Option<ShellKind>) -> Arc<Self> {
        Self::with_nonce(
            &crate::id::random_token(6),
            limit,
            PROBE_WAIT,
            preferred.unwrap_or(ShellKind::Posix),
        )
    }

    fn with_nonce(
        nonce: &str,
        limit: usize,
        probe_wait: Duration,
        preferred: ShellKind,
    ) -> Arc<Self> {
        // 去掉控制序列之后通常会变短，最后再按 limit 截断
        let keep = if limit == 0 {
            MAX_RUN_OUTPUT
        } else {
            limit.saturating_mul(2)
        };
        Arc::new(Self {
            nonce: nonce.to_string(),
            limit,
            preferred,
            state: Mutex::new(State {
                probing: preferred,
                fallback_sent: false,
                shell: None,
                keep,
                buf: Vec::new(),
                scanned: 0,
                exit: -1,
                out: Vec::new(),
                truncated: false,
            }),
            phase: watch::channel(Phase::Probe).0,
            mismatch: watch::channel(false).0,
            probe_wait,
        })
    }

    /// 本次执行探测到的 shell 类型（尚未通过探测时为 `None`）。
    pub fn shell(&self) -> Option<ShellKind> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).shell
    }

    fn probe_line_for(&self, kind: ShellKind) -> String {
        match kind {
            ShellKind::Posix => posix::probe_line(&self.nonce),
            ShellKind::PowerShell => powershell::probe_line(&self.nonce),
        }
    }

    fn exec_line_for(
        &self,
        kind: ShellKind,
        command: &str,
        encoded: &[u8],
    ) -> Result<String, TerminalError> {
        match kind {
            ShellKind::Posix => posix::exec_line(&self.nonce, encoded),
            ShellKind::PowerShell => powershell::exec_line(&self.nonce, command),
        }
    }

    /// 终端的一段输出（远端的输出解码成 UTF-8 之后）。在终端的解析线程上调用。
    pub fn feed(&self, chunk: &[u8]) {
        let mut phase = *self.phase.borrow();
        if phase == Phase::Done {
            return;
        }
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.buf.extend_from_slice(chunk);
        if phase == Phase::Probe {
            let posix_mark = posix::probe_mark(&self.nonce);
            let ps_mark = powershell::probe_mark(&self.nonce);
            // 两种探测标记彼此不相交：无论哪一种先到达都能立即识别（高延迟链路上回退期间仍接住迟到的首选应答）
            let detected = if find_bytes(&s.buf, s.scanned, &posix_mark).is_some() {
                Some(ShellKind::Posix)
            } else if find_bytes(&s.buf, s.scanned, &ps_mark).is_some() {
                Some(ShellKind::PowerShell)
            } else {
                None
            };
            if let Some(kind) = detected {
                s.shell = Some(kind);
                s.buf.clear();
                s.scanned = 0;
                drop(s);
                self.phase.send_replace(Phase::Begin);
                return;
            }
            // 首选探测收到明显属于对方 shell 的报错特征时，立即通知回退，不必干等超时
            if !s.fallback_sent && probe_mismatch(s.probing, &s.buf) {
                s.fallback_sent = true;
                let tail = posix_mark.len().max(ps_mark.len()) - 1;
                keep_tail(&mut s, tail);
                drop(s);
                self.mismatch.send_replace(true);
                return;
            }
            let tail = posix_mark.len().max(ps_mark.len()).max(32) - 1;
            keep_tail(&mut s, tail);
            return;
        }
        let shell = s.shell.unwrap_or(ShellKind::Posix);
        if phase == Phase::Begin {
            let mark = match shell {
                ShellKind::Posix => posix::begin_mark(&self.nonce),
                ShellKind::PowerShell => powershell::begin_mark(&self.nonce),
            };
            let Some(i) = find(&mut s, &mark) else {
                keep_tail(&mut s, mark.len() - 1);
                return;
            };
            let rest = s.buf.split_off(i + mark.len());
            s.buf = rest;
            s.scanned = 0;
            phase = Phase::Body;
            self.phase.send_replace(Phase::Body);
        }
        debug_assert_eq!(phase, Phase::Body);
        let end = match shell {
            ShellKind::Posix => posix::end_prefix(&self.nonce),
            ShellKind::PowerShell => powershell::end_prefix(&self.nonce),
        };
        let Some(i) = find(&mut s, &end) else {
            // 超过上限的输出丢弃：留下前 keep 字节，加上末尾可能是 E 标记开头的部分
            let tail = end.len() - 1;
            if s.buf.len() > s.keep + tail {
                let keep = s.keep;
                let len = s.buf.len();
                s.buf.drain(keep..len - tail);
                s.scanned = s.buf.len();
                s.truncated = true;
            }
            return;
        };
        let rest = &s.buf[i + end.len()..];
        let matched = match shell {
            ShellKind::Posix => posix::parse_end(rest),
            ShellKind::PowerShell => powershell::parse_end(rest),
        };
        let code = match matched {
            EndMatch::Incomplete => {
                s.scanned = i;
                return;
            }
            EndMatch::Complete(code) => code,
        };
        s.exit = code;
        let keep = s.keep;
        s.out = s.buf[..i.min(keep)].to_vec();
        s.truncated = s.truncated || i > keep;
        drop(s);
        self.phase.send_replace(Phase::Done);
    }

    /// 在终端中执行 `command`（见模块说明）。内部在核心的运行时上执行。
    pub fn execute(
        self: &Arc<Self>,
        write: impl Fn(&[u8]) -> bool + Send + 'static,
        command: &str,
        encoding: Encoding,
        canceled: impl Future<Output = ()> + Send + 'static,
        closed: impl Future<Output = ()> + Send + 'static,
    ) -> impl Future<Output = Result<TerminalOutput, TerminalError>> + Send + 'static {
        let run = self.clone();
        let command = command.to_string();
        let encoded = InputEncoder::new(encoding).encode(command.as_bytes());
        let posix_line = self.exec_line_for(ShellKind::Posix, &command, &encoded);
        let ps_line = self.exec_line_for(ShellKind::PowerShell, &command, &encoded);
        let task = crate::runtime::spawn(async move {
            // 两种 shell 都放不下时直接报太长，不惊动终端
            if posix_line.is_err() && ps_line.is_err() {
                return Err(TerminalError::TooLong);
            }
            run.drive(write, posix_line, ps_line, canceled, closed)
                .await
        });
        async move { task.await.unwrap_or(Err(TerminalError::Closed)) }
    }

    async fn drive(
        &self,
        write: impl Fn(&[u8]) -> bool,
        posix_line: Result<String, TerminalError>,
        ps_line: Result<String, TerminalError>,
        canceled: impl Future<Output = ()>,
        closed: impl Future<Output = ()>,
    ) -> Result<TerminalOutput, TerminalError> {
        tokio::pin!(canceled, closed);
        let mut phase = self.phase.subscribe();
        let mut mismatch = self.mismatch.subscribe();
        let first = self.preferred;
        let second = first.other();
        // 输入写不进去（远端长时间不接收输入）时按终端忙处理
        if !write(self.probe_line_for(first).as_bytes()) {
            return Err(TerminalError::Busy);
        }
        // 先等首选 shell（约占总探测时限的 40%，默认 2 秒），超时或收到明确报错时回退探测另一种
        let first_wait = (self.probe_wait * 2 / 5).max(Duration::from_millis(20));
        let deadline = tokio::time::Instant::now() + self.probe_wait;
        let first_done = tokio::select! {
            probed = tokio::time::timeout(first_wait, phase.wait_for(|p| *p != Phase::Probe)) => {
                matches!(probed, Ok(Ok(_)))
            }
            _ = mismatch.wait_for(|m| *m) => false,
            _ = &mut closed => return Err(TerminalError::Closed),
            _ = &mut canceled => return Err(TerminalError::Canceled),
        };
        if !first_done && *phase.borrow() == Phase::Probe {
            {
                let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                s.probing = second;
                s.fallback_sent = true;
            }
            if !write(self.probe_line_for(second).as_bytes()) {
                return Err(TerminalError::Busy);
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            tokio::select! {
                probed = tokio::time::timeout(remaining, phase.wait_for(|p| *p != Phase::Probe)) => {
                    if !matches!(probed, Ok(Ok(_))) {
                        return Err(TerminalError::Busy);
                    }
                }
                _ = &mut closed => return Err(TerminalError::Closed),
                _ = &mut canceled => return Err(TerminalError::Canceled),
            }
        }
        let shell = self.shell().unwrap_or(ShellKind::Posix);
        let line = match shell {
            ShellKind::Posix => posix_line?,
            ShellKind::PowerShell => ps_line?,
        };
        if !write(line.as_bytes()) {
            return Err(TerminalError::Busy);
        }
        tokio::select! {
            done = phase.wait_for(|p| *p == Phase::Done) => {
                if done.is_err() {
                    return Err(TerminalError::Closed);
                }
            }
            _ = &mut closed => return Err(TerminalError::Closed),
            _ = &mut canceled => {
                // 调用方不再等待：中断终端中的命令
                write(&[0x03]);
                return Err(TerminalError::Canceled);
            }
        }
        Ok(self.result())
    }

    /// 去掉控制序列、统一换行，按上限截断。
    fn result(&self) -> TerminalOutput {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut output = match s.shell {
            Some(ShellKind::PowerShell) => powershell::clean_output(&s.out),
            _ => {
                let text = String::from_utf8_lossy(&s.out);
                let text = ANSI.replace_all(&text, "");
                text.replace("\r\n", "\n")
            }
        };
        let mut truncated = s.truncated;
        if self.limit > 0 && output.len() > self.limit {
            let mut end = self.limit;
            while !output.is_char_boundary(end) {
                end -= 1;
            }
            output.truncate(end);
            truncated = true;
        }
        TerminalOutput {
            exit_code: s.exit,
            output,
            truncated,
        }
    }
}

/// 探测阶段收到了明显来自另一种 shell 的错误输出，可立刻切到回退探测而不必干等超时。
fn probe_mismatch(probing: ShellKind, buf: &[u8]) -> bool {
    let contains = |needle: &[u8]| buf.windows(needle.len()).any(|w| w == needle);
    match probing {
        // 发 POSIX `case 1 in 1) printf ...;; esac` 给 PowerShell 时，PS 5.1 / 7 都会在解析期迅速报 ParserError
        ShellKind::Posix => {
            contains(b"FullyQualifiedErrorId")
                || contains(b"ParserError")
                || contains(b"CommandNotFoundException")
                || contains(b"UnexpectedToken")
        }
        // 发 PowerShell `[Console]::Write(...)` 给 POSIX shell 时，bash / sh / zsh 都会报语法错或未找到命令
        ShellKind::PowerShell => contains(b"syntax error") || contains(b"parse error"),
    }
}

fn find_bytes(buf: &[u8], scanned: usize, mark: &[u8]) -> Option<usize> {
    let from = scanned.saturating_sub(mark.len().saturating_sub(1));
    buf.get(from..)?
        .windows(mark.len())
        .position(|w| w == mark)
        .map(|i| from + i)
}

/// 在 buf 还没找过的部分中找 mark；找不到时记下已找过的位置。
fn find(s: &mut State, mark: &[u8]) -> Option<usize> {
    if let Some(i) = find_bytes(&s.buf, s.scanned, mark) {
        return Some(i);
    }
    s.scanned = s.buf.len();
    None
}

/// 只留 buf 末尾的 n 个字节（可能是标记的开头）。
fn keep_tail(s: &mut State, n: usize) {
    if s.buf.len() > n {
        let len = s.buf.len();
        s.buf.drain(..len - n);
        s.scanned = s.buf.len();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use super::*;

    /// 模拟终端中的 POSIX shell：看到探测行时输出 P 标记，看到执行行时回显后输出 B、output、E 标记。
    struct FakeShell {
        input: Arc<StdMutex<Vec<u8>>>,
    }

    impl FakeShell {
        fn new() -> Self {
            Self {
                input: Arc::default(),
            }
        }

        fn writer(&self) -> impl Fn(&[u8]) -> bool + Send + 'static {
            let input = self.input.clone();
            move |bytes| {
                input.lock().unwrap().extend_from_slice(bytes);
                true
            }
        }

        fn input(&self) -> String {
            String::from_utf8_lossy(&self.input.lock().unwrap()).into_owned()
        }

        /// 在后台回应：`respond_probe` 为假时不回应探测（终端忙）。
        fn answer(&self, run: &Arc<TermRun>, respond_probe: bool, output: &'static str, code: i32) {
            let input = self.input.clone();
            let run = run.clone();
            let nonce = run.nonce.clone();
            std::thread::spawn(move || {
                let mut probed = false;
                for _ in 0..500 {
                    let text = String::from_utf8_lossy(&input.lock().unwrap()).into_owned();
                    if !probed && respond_probe && text.contains(&format!("6973;P;{nonce};%d")) {
                        probed = true;
                        run.feed(format!("printf ...\r\n\x1b]6973;P;{nonce};2\x07$ ").as_bytes());
                    } else if probed && text.contains(&format!("6973;B;{nonce}")) {
                        // 回显的命令行中也有标记的文字（没有 ESC），不应被当成标记
                        run.feed(
                            format!(" printf '\\033]6973;B;{nonce}\\007'; ...\r\n").as_bytes(),
                        );
                        run.feed(format!("\x1b]6973;B;{nonce}\x07{output}").as_bytes());
                        run.feed(format!("\x1b]6973;E;{nonce};{code}\x07$ ").as_bytes());
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
        }

        /// 模拟终端中的 PowerShell：看到 PowerShell 探测行时回显（带拼接符）并输出完整哨兵；
        /// 若先收到 POSIX 探测行，可选返回 PowerShell 的 ParserError 触发快速回退。
        fn answer_powershell(
            &self,
            run: &Arc<TermRun>,
            emit_posix_error: bool,
            output: &'static str,
            code: i32,
        ) {
            let input = self.input.clone();
            let run = run.clone();
            let nonce = run.nonce.clone();
            std::thread::spawn(move || {
                let mut sent_err = false;
                let mut probed = false;
                for _ in 0..500 {
                    let text = String::from_utf8_lossy(&input.lock().unwrap()).into_owned();
                    if !probed
                        && emit_posix_error
                        && !sent_err
                        && text.contains(&format!("6973;P;{nonce};%d"))
                    {
                        sent_err = true;
                        run.feed(b"ParserError: UnexpectedToken\r\nPS C:\\> ");
                    }
                    if !probed && text.contains(&format!("\"P_{nonce}_\"")) {
                        probed = true;
                        // 模拟回显带 `"+"` 拼接，随后输出真正的哨兵
                        run.feed(
                            format!(
                                "[Console]::Write(\"`n__TL_\"+\"P_{nonce}_\"+(1+1)+\"__`n\")\r\n\r\n__TL_P_{nonce}_2__\r\nPS C:\\> "
                            )
                            .as_bytes(),
                        );
                    } else if probed && text.contains(&format!("\"B_{nonce}__`n\"")) {
                        run.feed(
                            format!(
                                "[Console]::Write(\"`n__TL_\"+\"B_{nonce}__`n\"); ...\r\n\r\n__TL_B_{nonce}__\r\n{output}\r\n__TL_E_{nonce}_{code}__\r\nPS C:\\> "
                            )
                            .as_bytes(),
                        );
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
        }
    }

    fn pending() -> impl Future<Output = ()> + Send + 'static {
        std::future::pending()
    }

    // 先探测再执行，截取标记之间的输出（去掉控制序列、换行统一），带退出码；命令经八进制转义
    #[tokio::test]
    async fn runs_command_between_markers() {
        let shell = FakeShell::new();
        let run = TermRun::new(0);
        shell.answer(&run, true, "\x1b[31mred\x1b[0m\r\n中文\r\n", 3);
        let result = run
            .execute(
                shell.writer(),
                r#"echo "it's 100%""#,
                Encoding::Utf8,
                pending(),
                pending(),
            )
            .await
            .unwrap();
        assert_eq!(run.shell(), Some(ShellKind::Posix));
        assert_eq!(
            result,
            TerminalOutput {
                exit_code: 3,
                output: "red\n中文\n".into(),
                truncated: false
            }
        );
        let input = shell.input();
        assert!(input.starts_with("\x15 case 1 in 1) printf"), "{input:?}");
        assert!(input.contains(r"echo \042it\047s 100\045\042"), "{input:?}");

        // 输出截断
        let shell = FakeShell::new();
        let run = TermRun::new(4);
        shell.answer(&run, true, "0123456789", 0);
        let result = run
            .execute(
                shell.writer(),
                "seq 10",
                Encoding::Utf8,
                pending(),
                pending(),
            )
            .await
            .unwrap();
        assert_eq!((result.output.as_str(), result.truncated), ("0123", true));
    }

    // PowerShell 提示优先时直接发 PowerShell 探测（不发 POSIX 探测，零红字）；无提示时先探 POSIX、收到报错后立刻回退 PowerShell
    #[tokio::test]
    async fn runs_command_in_fake_powershell_direct_and_fallback() {
        // 1. 有 PowerShell 提示：直接发 PowerShell 探测，绝不发 printf
        let shell = FakeShell::new();
        let run = TermRun::with_hint(0, Some(ShellKind::PowerShell));
        shell.answer_powershell(&run, false, "\x1b[32mok\x1b[0m\r\n中文\r\n", 7);
        let result = run
            .execute(
                shell.writer(),
                "Write-Output '中文'",
                Encoding::Utf8,
                pending(),
                pending(),
            )
            .await
            .unwrap();
        assert_eq!(run.shell(), Some(ShellKind::PowerShell));
        assert_eq!(
            result,
            TerminalOutput {
                exit_code: 7,
                output: "ok\n中文\n".into(),
                truncated: false
            }
        );
        let input = shell.input();
        assert!(
            input.starts_with("\x1b[1;5H\x1b[1;5F [Console]::Write"),
            "{input:?}"
        );
        assert!(!input.contains("6973;P;"), "不应发送 POSIX 探测：{input:?}");

        // 2. 无提示（先探 POSIX）：收到 PowerShell 的 ParserError 后快速回退到 PowerShell 并成功
        let shell = FakeShell::new();
        let run = TermRun::with_nonce("psfb01", 0, Duration::from_secs(5), ShellKind::Posix);
        shell.answer_powershell(&run, true, "fallback ok\r\n", 0);
        let started = std::time::Instant::now();
        let result = run
            .execute(
                shell.writer(),
                "Get-Date",
                Encoding::Utf8,
                pending(),
                pending(),
            )
            .await
            .unwrap();
        assert_eq!(run.shell(), Some(ShellKind::PowerShell));
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.output, "fallback ok\n");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "命中 ParserError 应快速回退，不应干等超时：{:?}",
            started.elapsed()
        );
    }

    // 终端的编码不是 UTF-8 时，POSIX 命令先编码再转义（GBK 的"中"是 D6 D0）；PowerShell 走 UTF-8 Base64 不受影响
    #[test]
    fn command_is_encoded_for_the_terminal() {
        let run = TermRun::with_nonce("abc", 0, PROBE_WAIT, ShellKind::Posix);
        let encoded = InputEncoder::new(Encoding::Gb18030).encode("echo 中".as_bytes());
        assert!(
            run.exec_line_for(ShellKind::Posix, "echo 中", &encoded)
                .unwrap()
                .contains(r"echo \326\320")
        );
        let long = vec![b'"'; MAX_LINE];
        assert_eq!(
            run.exec_line_for(ShellKind::Posix, "", &long),
            Err(TerminalError::TooLong)
        );
        let long_ps = "x".repeat(MAX_LINE);
        assert_eq!(
            run.exec_line_for(ShellKind::PowerShell, &long_ps, &[]),
            Err(TerminalError::TooLong)
        );
    }

    // PowerShell 提示符识别：标准本地/远程提示符命中，POSIX 与 cmd.exe 不误判
    #[test]
    fn powershell_prompt_detection() {
        for yes in [
            r"PS C:\Users\Admin>",
            r"PS C:\Users\Admin> ",
            "PS /home/alice>",
            "PS>",
            "PS C:\\>>",
            r"[win-srv01]: PS C:\Users\Admin\Documents>",
        ] {
            assert!(
                looks_like_powershell_prompt(yes),
                "应识别为 PowerShell: {yes}"
            );
        }
        for no in [
            "",
            "alice@web:~$",
            "root@web:/# ",
            r"C:\Users\Admin>",
            "mysql>",
            "PS1=foo",
        ] {
            assert!(
                !looks_like_powershell_prompt(no),
                "不应误判为 PowerShell: {no}"
            );
        }
    }

    // ConPTY 光标定位换行与空格压缩（CSI row;col H 与 CSI n C）在 PowerShell 输出清洗中被正确还原
    #[test]
    fn conpty_cursor_moves_are_preserved_as_newlines_and_spaces() {
        let raw = b"\x1b[5;1Hcol1\x1b[3Ccol2\x1b[6;1Hline2\x1b[7;1H";
        assert_eq!(powershell::clean_output(raw), "col1   col2\nline2");
        let simple = b"\r\nhello\r\n\r\n";
        assert_eq!(powershell::clean_output(simple), "hello\n");
    }

    // 没有回应探测时报终端忙；执行中被取消时向终端发送 Ctrl+C
    #[tokio::test]
    async fn busy_and_canceled() {
        let shell = FakeShell::new();
        let run = TermRun::with_nonce("n1", 0, Duration::from_millis(100), ShellKind::Posix);
        shell.answer(&run, false, "", 0);
        let result = run
            .execute(shell.writer(), "ls", Encoding::Utf8, pending(), pending())
            .await;
        assert_eq!(result, Err(TerminalError::Busy));

        // 执行中被取消：发送 Ctrl+C
        let shell = FakeShell::new();
        let run = TermRun::with_nonce("n2", 0, Duration::from_secs(5), ShellKind::Posix);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let input = shell.input.clone();
        let feeder = run.clone();
        std::thread::spawn(move || {
            for _ in 0..500 {
                let text = String::from_utf8_lossy(&input.lock().unwrap()).into_owned();
                if text.contains("6973;B;n2") {
                    let _ = cancel_tx.send(());
                    return;
                }
                if text.contains("6973;P;n2") {
                    feeder.feed(b"\x1b]6973;P;n2;2\x07");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let result = run
            .execute(
                shell.writer(),
                "sleep 100",
                Encoding::Utf8,
                async {
                    let _ = cancel_rx.await;
                },
                pending(),
            )
            .await;
        assert_eq!(result, Err(TerminalError::Canceled));
        assert!(shell.input().ends_with('\x03'), "取消时应发送 Ctrl+C");

        // 终端关闭
        let shell = FakeShell::new();
        let run = TermRun::new(0);
        let result = run
            .execute(shell.writer(), "ls", Encoding::Utf8, pending(), async {})
            .await;
        assert_eq!(result, Err(TerminalError::Closed));

        // 写不进去
        let run = TermRun::new(0);
        let result = run
            .execute(|_: &[u8]| false, "ls", Encoding::Utf8, pending(), pending())
            .await;
        assert_eq!(result, Err(TerminalError::Busy));
    }

    // 转义的结果经 printf 还原为原来的命令（本机有 bash 时用它验证）
    #[test]
    fn shell_quote_round_trips_through_printf() {
        let Some(bash) = find_bash() else {
            eprintln!("没有 bash，跳过");
            return;
        };
        for cmd in [
            r#"echo "it's" $HOME 100% \n"#,
            "多行\n命令\t`x`",
            "a;b|c&d>e<f(g){h}[i]*?~!^",
        ] {
            let out = std::process::Command::new(&bash)
                .arg("-c")
                .arg(format!("printf '{}'", posix::shell_quote(cmd.as_bytes())))
                .output()
                .unwrap();
            assert!(out.status.success());
            assert_eq!(String::from_utf8_lossy(&out.stdout), cmd);
        }
    }

    fn find_bash() -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .flat_map(|dir| [dir.join("bash.exe"), dir.join("bash")])
            .filter(|p| p.is_file())
            // System32 的 bash.exe 是 WSL 的入口，不一定装了发行版
            .find(|p| {
                !p.to_string_lossy()
                    .to_lowercase()
                    .contains("windows\\system32")
            })
    }

    // 输出很多时缓存有上限；每段输出只扫描新增的部分，跨段的标记照样找到（POSIX 与 PowerShell 均验证）
    #[test]
    fn bounded_output_and_split_marks() {
        let run = TermRun::with_nonce("abc123", 1000, PROBE_WAIT, ShellKind::Posix);
        let feed_bytes = |run: &Arc<TermRun>, text: &[u8]| {
            // 拆成单字节送入：每个标记都跨段
            for b in text {
                run.feed(std::slice::from_ref(b));
            }
        };
        feed_bytes(&run, b"noise \x1b]6973;P;abc123;2\x07");
        assert_eq!(*run.phase.borrow(), Phase::Begin, "应找到探测标记");
        feed_bytes(&run, b"echo ...\r\n\x1b]6973;B;abc123\x07");
        let chunk = b"0123456789".repeat(100);
        for _ in 0..5000 {
            run.feed(&chunk);
            let len = run.state.lock().unwrap().buf.len();
            assert!(
                len <= 2 * 1000 + chunk.len() + 64,
                "缓存应有上限，实际 {len}"
            );
        }
        feed_bytes(&run, b"tail\x1b]6973;E;abc123;7\x07$ ");
        assert_eq!(*run.phase.borrow(), Phase::Done, "应找到结束标记");
        {
            let s = run.state.lock().unwrap();
            assert_eq!(s.exit, 7);
            assert_eq!(s.out.len(), 2000);
            assert!(s.truncated && s.out.starts_with(&chunk));
        }
        assert_eq!(run.result().output.len(), 1000);

        // 没有超过上限：完整保留
        let run = TermRun::with_nonce("abc123", 1000, PROBE_WAIT, ShellKind::Posix);
        run.feed(b"\x1b]6973;P;abc123;2\x07");
        run.feed(b"\x1b]6973;B;abc123\x07short\x1b]6973;E;abc123;0\x07");
        let result = run.result();
        assert_eq!(
            (result.output.as_str(), result.truncated, result.exit_code),
            ("short", false, 0)
        );

        // PowerShell 同样按单字节分片扫描且保持有界缓存
        let run = TermRun::with_nonce("ps1234", 1000, PROBE_WAIT, ShellKind::PowerShell);
        feed_bytes(
            &run,
            b"echo __TL_\"+\"P_ps1234_2__\r\n__TL_P_ps1234_2__\r\n",
        );
        assert_eq!(*run.phase.borrow(), Phase::Begin);
        assert_eq!(run.shell(), Some(ShellKind::PowerShell));
        feed_bytes(&run, b"echo __TL_\"+\"B_ps1234__\r\n__TL_B_ps1234__\r\n");
        feed_bytes(&run, b"hello ps\r\n\r\n__TL_E_ps1234_42__\r\n");
        assert_eq!(*run.phase.borrow(), Phase::Done);
        let result = run.result();
        assert_eq!(
            (result.output.as_str(), result.truncated, result.exit_code),
            ("hello ps\n", false, 42)
        );
    }

    // Windows 本机真实 ConPTY + PowerShell（Windows PowerShell 5.1 与 pwsh）端到端测试：
    // 验证会话状态保留（Set-Location / $env: / 变量）、中文多行与引号、原生非零退出码、cmdlet 失败、throw 异常与取消
    #[cfg(windows)]
    #[test]
    fn real_windows_powershell_conpty_e2e() {
        use crate::localpty::{self, PtyLaunch};
        use termlet_io::{GridSize, IoEvent};

        let mut shells: Vec<(&str, std::path::PathBuf, Vec<String>)> = vec![(
            "powershell.exe",
            std::path::PathBuf::from("powershell.exe"),
            vec!["-NoLogo".into(), "-NoProfile".into()],
        )];
        if let Some(pwsh) = find_in_path("pwsh.exe") {
            shells.push((
                "pwsh.exe",
                pwsh,
                vec!["-NoLogo".into(), "-NoProfile".into()],
            ));
        }

        for (label, program, args) in shells {
            let io = localpty::spawn(
                PtyLaunch {
                    program,
                    args,
                    cwd: None,
                    env: None,
                },
                GridSize {
                    columns: 120,
                    rows: 30,
                    cell_width: 0,
                    cell_height: 0,
                },
            )
            .unwrap_or_else(|e| panic!("启动 {label} 失败: {e}"));
            let input = io.input.clone();
            let input_for_dsr = io.input.clone();
            let active_run: Arc<StdMutex<Option<Arc<TermRun>>>> = Arc::default();
            let active_for_reader = active_run.clone();
            let (prompt_tx, prompt_rx) = std::sync::mpsc::channel::<()>();
            let boot_log: Arc<StdMutex<Vec<u8>>> = Arc::default();
            let boot_for_reader = boot_log.clone();
            let output_rx = io.output;
            let reader = std::thread::spawn(move || {
                let mut saw_prompt = false;
                let mut boot = Vec::new();
                let mut dsr_tail = Vec::new();
                while let Ok(ev) = output_rx.recv_blocking() {
                    match ev {
                        IoEvent::Output(bytes) => {
                            // ConPTY / PSReadLine 启动时会发 DSR（ESC [ 6 n）查光标位置，终端引擎平时会自动回复；
                            // 测试中无终端引擎，跨分片扫描并直接回复 ESC [ 1 ; 1 R
                            dsr_tail.extend_from_slice(&bytes);
                            if dsr_tail.windows(4).any(|w| w == b"\x1b[6n") {
                                input_for_dsr.write(b"\x1b[1;1R");
                            }
                            if dsr_tail.len() > 3 {
                                let drop_len = dsr_tail.len() - 3;
                                dsr_tail.drain(..drop_len);
                            }
                            if !saw_prompt {
                                boot.extend_from_slice(&bytes);
                                *boot_for_reader.lock().unwrap() = boot.clone();
                                let clean = powershell::clean_output(&boot);
                                if clean.contains("PS ") && clean.contains('>') {
                                    saw_prompt = true;
                                    let _ = prompt_tx.send(());
                                }
                            }
                            if let Some(run) = active_for_reader.lock().unwrap().as_ref() {
                                run.feed(&bytes);
                            }
                        }
                        IoEvent::Closed(_) => break,
                    }
                }
            });
            prompt_rx
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|_| {
                    let raw = String::from_utf8_lossy(&boot_log.lock().unwrap()).into_owned();
                    panic!("{label} 启动后未出现提示符，收到：{raw:?}")
                });
            // 留一小段让 PSReadLine 初始化完
            std::thread::sleep(Duration::from_millis(300));

            let exec_ps = |cmd: &str, preferred: Option<ShellKind>| {
                let run = TermRun::with_hint(0, preferred);
                *active_run.lock().unwrap() = Some(run.clone());
                let writer = input.clone();
                let res = crate::testkit::block_on(run.execute(
                    move |bytes| {
                        writer.write(bytes);
                        true
                    },
                    cmd,
                    Encoding::Utf8,
                    pending(),
                    pending(),
                ));
                *active_run.lock().unwrap() = None;
                (res, run.shell())
            };

            // 1. 首次调用（带 PowerShell 提示）：中文、引号、多行脚本
            let (res, kind) = exec_ps(
                "Write-Output \"hello '世界'\"\nWrite-Output 'line2'",
                Some(ShellKind::PowerShell),
            );
            let out = res.unwrap_or_else(|e| panic!("{label} 基础执行失败: {e:?}"));
            assert_eq!(kind, Some(ShellKind::PowerShell), "{label}");
            assert_eq!(out.exit_code, 0, "{label}: {out:?}");
            assert!(
                out.output.contains("hello '世界'") && out.output.contains("line2"),
                "{label}: {out:?}"
            );

            // 2. 跨调用保留状态：Set-Location、环境变量、会话变量
            let tmp = tempfile::tempdir().unwrap();
            let dir_str = tmp.path().to_string_lossy().replace('\'', "''");
            let (res, _) = exec_ps(
                &format!(
                    "Set-Location '{dir_str}'; $env:TERMLET_PS_E2E = 'kept'; $tl_session_v = 42"
                ),
                Some(ShellKind::PowerShell),
            );
            assert_eq!(res.unwrap().exit_code, 0, "{label}");
            let (res, _) = exec_ps(
                "Write-Output \"$((Get-Location).Path)|$($env:TERMLET_PS_E2E)|$tl_session_v\"",
                Some(ShellKind::PowerShell),
            );
            let out = res.unwrap();
            assert_eq!(out.exit_code, 0, "{label}: {out:?}");
            let expected_dir = tmp
                .path()
                .canonicalize()
                .unwrap_or_else(|_| tmp.path().to_path_buf());
            let expected_leaf = expected_dir.file_name().unwrap().to_string_lossy();
            assert!(
                out.output.contains(expected_leaf.as_ref()) && out.output.contains("|kept|42"),
                "{label} 应保留目录、环境变量与会话变量：{out:?}"
            );

            // 3. 原生外部命令非零退出码
            let (res, _) = exec_ps(
                "cmd /c \"echo native_out & echo native_err 1>&2 & exit 7\"",
                Some(ShellKind::PowerShell),
            );
            let out = res.unwrap();
            assert_eq!(out.exit_code, 7, "{label}: {out:?}");
            assert!(
                out.output.contains("native_out") && out.output.contains("native_err"),
                "{label}: {out:?}"
            );

            // 4. PowerShell cmdlet 非终止错误（$? = $false → exit_code = 1）
            let (res, _) = exec_ps(
                "Get-Item 'C:\\nonexistent_termlet_e2e_987654'",
                Some(ShellKind::PowerShell),
            );
            let out = res.unwrap();
            assert_eq!(out.exit_code, 1, "{label}: {out:?}");

            // 5. throw 终止异常（catch → exit_code = 1）
            let (res, _) = exec_ps("throw 'termlet_boom'", Some(ShellKind::PowerShell));
            let out = res.unwrap();
            assert_eq!(out.exit_code, 1, "{label}: {out:?}");
            assert!(out.output.contains("termlet_boom"), "{label}: {out:?}");

            // 6. 无提示自动探测（先探 POSIX 后自动回退 PowerShell；解析期直接报错，不触发慢速模块扫描）
            let (res, kind) = exec_ps("Write-Output 'auto_detected'", None);
            let out = res.unwrap_or_else(|e| panic!("{label} 自动探测失败: {e:?}"));
            assert_eq!(kind, Some(ShellKind::PowerShell), "{label}");
            assert_eq!(out.exit_code, 0, "{label}: {out:?}");
            assert!(out.output.contains("auto_detected"), "{label}: {out:?}");

            // 6b. 提示符上残留草稿（且光标不在行尾）时，Ctrl+Home + Ctrl+End 应清掉整行草稿而非把它当命令执行
            input.write(b"termlet_draft_garbage\x1b[D\x1b[D");
            std::thread::sleep(Duration::from_millis(150));
            let (res, kind) = exec_ps("Write-Output 'after_draft'", Some(ShellKind::PowerShell));
            let out = res.unwrap_or_else(|e| panic!("{label} 清草稿后执行失败: {e:?}"));
            assert_eq!(kind, Some(ShellKind::PowerShell), "{label}");
            assert_eq!(out.exit_code, 0, "{label}: {out:?}");
            assert!(out.output.contains("after_draft"), "{label}: {out:?}");
            assert!(
                !out.output.contains("termlet_draft_garbage"),
                "{label} 草稿不应被执行：{out:?}"
            );

            // 7. 取消执行（Start-Sleep 中途取消：立即返回 Canceled 并写出 Ctrl+C 0x03；之后会话恢复可继续执行）
            // 注：nextest 等测试运行器在 Windows 上以 CREATE_NEW_PROCESS_GROUP 启动子进程，会继承忽略 CTRL_C_EVENT，
            // 所以这里用 1.5s 短睡眠，既能验证立即取消并发送 0x03，也不依赖测试运行器的进程组 Ctrl+C 继承。
            let (sleeping_tx, sleeping_rx) = tokio::sync::oneshot::channel::<()>();
            let sleeping_tx = Arc::new(StdMutex::new(Some(sleeping_tx)));
            let sent_ctrl_c = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let sent_ctrl_c_writer = sent_ctrl_c.clone();
            let run = TermRun::with_hint(0, Some(ShellKind::PowerShell));
            *active_run.lock().unwrap() = Some(run.clone());
            let watch_run = run.clone();
            let watch_tx = sleeping_tx.clone();
            std::thread::spawn(move || {
                for _ in 0..400 {
                    let has_marker = {
                        let s = watch_run.state.lock().unwrap();
                        s.buf.windows(12).any(|w| w == b"TERMLET_WAIT")
                    };
                    if has_marker {
                        if let Some(tx) = watch_tx.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            });
            let writer = input.clone();
            let canceled = crate::testkit::block_on(run.execute(
                move |bytes| {
                    if bytes == [0x03] {
                        sent_ctrl_c_writer.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    writer.write(bytes);
                    true
                },
                "[Console]::WriteLine('TERMLET_WAIT'); Start-Sleep -Milliseconds 1500",
                Encoding::Utf8,
                async {
                    let _ = tokio::time::timeout(Duration::from_secs(10), sleeping_rx).await;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                },
                pending(),
            ));
            *active_run.lock().unwrap() = None;
            assert_eq!(canceled, Err(TerminalError::Canceled), "{label}");
            assert!(
                sent_ctrl_c.load(std::sync::atomic::Ordering::SeqCst),
                "{label} 取消时应向终端发送 0x03"
            );
            // 等短睡眠或中断结束回到提示符，再验证下一条命令照常执行
            std::thread::sleep(Duration::from_millis(1800));
            let (res, _) = exec_ps("Write-Output 'after_cancel'", Some(ShellKind::PowerShell));
            let out = res.unwrap_or_else(|e| panic!("{label} 取消后恢复失败: {e:?}"));
            assert_eq!(out.exit_code, 0, "{label}: {out:?}");
            assert!(out.output.contains("after_cancel"), "{label}: {out:?}");

            input.write(b"exit\r");
            input.close();
            let _ = reader.join();
        }
    }

    #[cfg(windows)]
    fn find_in_path(exe: &str) -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|dir| dir.join(exe))
            .find(|p| p.is_file())
    }
}

#[test]
fn review_posix_leading_newline_is_data() {
    let run = TermRun::with_nonce("abc123", 1000, PROBE_WAIT, ShellKind::Posix);
    run.feed(b"\x1b]6973;P;abc123;2\x07");
    run.feed(b"\x1b]6973;B;abc123\x07\r\nabc\r\n\x1b]6973;E;abc123;0\x07");
    assert_eq!(*run.phase.borrow(), Phase::Done);
    assert_eq!(run.result().output, "\nabc\n");
}
