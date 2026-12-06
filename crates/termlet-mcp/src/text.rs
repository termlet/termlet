//! 命令行工具与 MCP 服务共用的、给人（与 AI）看的文本：中英文对照、错误码的说明、证书快过期的提醒、字节数与用时的
//! 写法、上传前对本机文件的检查。
//!
//! 只有简体中文与英文（[`Lang`]）：命令行工具按自己的语言设置选，应用内的 HTTP 服务按界面语言映射（简体、繁体中文用
//! 中文，其余用英文）。

use std::io;

use termlet_proto::{
    BatchHostResult, BatchStatus, BatchSummary, ErrorCode, ExpiringCertificate, Lang,
};

/// 一条中英文对照的文本。
#[derive(Clone, Copy, Debug)]
pub struct Msg {
    pub zh: &'static str,
    pub en: &'static str,
}

impl Msg {
    pub fn get(self, lang: Lang) -> &'static str {
        lang.pick(self.zh, self.en)
    }

    /// 依次把文本中的 `{}` 换成参数。
    pub fn fill(self, lang: Lang, args: &[&dyn std::fmt::Display]) -> String {
        let mut out = String::new();
        let mut rest = self.get(lang);
        let mut args = args.iter();
        while let Some(i) = rest.find("{}") {
            out.push_str(&rest[..i]);
            if let Some(arg) = args.next() {
                out.push_str(&arg.to_string());
            }
            rest = &rest[i + 2..];
        }
        out.push_str(rest);
        out
    }
}

macro_rules! msg {
    ($name:ident, $zh:expr, $en:expr) => {
        pub const $name: Msg = Msg { zh: $zh, en: $en };
    };
}

/// 命令行工具自己产生的用法错误的错误码（不经过 Termlet）。
pub const CODE_USAGE: &str = "usage";

/// 局域网中的客户端没用过的传输链接已到上限，不再给新的（不交给 Termlet，只在 MCP 的结果中）。
pub const CODE_TOO_MANY_LINKS: &str = "too_many_links";

msg!(
    UPLOAD_IS_DIR,
    "{} 是目录，目前只支持上传单个文件；可先打包（如 tar czf dir.tar.gz dir）再上传",
    "{} is a directory; only single files can be uploaded for now. Archive it first (e.g. tar czf dir.tar.gz dir)"
);
msg!(
    UPLOAD_NOT_REGULAR,
    "{} 不是普通文件",
    "{} is not a regular file"
);
// 本机路径的 WSL 写法换不了（见 `local_path`）：两个参数都是这个路径
msg!(
    WSL_PATH,
    "{} 是 WSL 中的路径，当前目录不在 WSL 中时 Windows 上的 termlet 打不开：改用相对路径、先进入 WSL 中的目录，或写成 \"$(wslpath -w {})\"",
    "{} is a path inside WSL, which termlet on Windows can't open while the current directory is outside WSL: use a relative path, cd into a directory inside WSL first, or write it as \"$(wslpath -w {})\""
);
// 同上，MCP 的 local_path（只收绝对路径）
msg!(
    MCP_WSL_PATH,
    "{} 是 WSL 中的路径，Termlet 不知道它在哪个发行版中：请给出 Windows 的路径，即在 WSL 中运行 wslpath -w {} 的结果（如 \\\\wsl.localhost\\Ubuntu\\…）；/mnt/c/… 可以直接写",
    "{} is a path inside WSL and Termlet can't tell which distro it's in: give the Windows path instead, which is what wslpath -w {} prints in WSL (such as \\\\wsl.localhost\\Ubuntu\\…); /mnt/c/… works as is"
);

// 运行结果
msg!(
    NO_HOSTS,
    "没有允许 CLI 访问的主机。请在 Termlet 中编辑主机，勾选“允许 AI 工具与脚本使用这台主机”。",
    "No hosts allow CLI access. Edit a host in Termlet and turn on “Allow AI tools and scripts to use this host”."
);
msg!(UPLOADED, "已上传 {} → {}（{}）", "Uploaded {} → {} ({})");
msg!(
    DOWNLOADED,
    "已下载 {} → {}（{}）",
    "Downloaded {} → {} ({})"
);
msg!(
    VIA_SCP,
    "服务器没有 SFTP，已改用 SCP 传输（不能断点续传，失败后要从头再传）",
    "The server has no SFTP, so the file went over SCP instead (no resuming; a failed transfer starts over)"
);
msg!(
    CERT_EXPIRING,
    "登录用的证书将于 {} 过期（还剩约 {} 分钟），过期后无法再连接这台主机，请及时重新签发。",
    "The certificate used to log in expires at {} (about {} min left). After that you won't be able to connect to this host, so get a new one issued in time."
);
msg!(
    JUMP_CERT_EXPIRING,
    "跳板机 {} 登录用的证书将于 {} 过期（还剩约 {} 分钟），过期后无法再经它连接，请及时重新签发。",
    "The certificate used to log in to the jump host {} expires at {} (about {} min left). After that you won't be able to connect through it, so get a new one issued in time."
);
msg!(SECONDS, "{} 秒", "{}s");
msg!(
    PROTOCOL,
    "Termlet 的回答不符合协议: {}",
    "unexpected answer from Termlet: {}"
);

// MCP 的工具结果中给 AI 看的说明
msg!(MCP_ARG_MISSING, "缺少参数 {}", "missing argument: {}");
msg!(
    MCP_ARG_STRING,
    "参数 {} 必须是字符串",
    "argument {} must be a string"
);
msg!(
    MCP_ARG_BOOL,
    "参数 {} 必须是 true 或 false",
    "argument {} must be true or false"
);
msg!(
    MCP_ARG_EMPTY,
    "参数 {} 不能为空",
    "argument {} must not be empty"
);
msg!(
    MCP_ARG_UNKNOWN,
    "不认识的参数 {}（这个工具的参数：{}）",
    "unknown argument {} (this tool takes: {})"
);
msg!(
    MCP_NOT_ABSOLUTE,
    "{} 必须是这台电脑上的绝对路径：{}",
    "{} must be an absolute path on this computer: {}"
);
msg!(
    MCP_COMMAND_TOO_LARGE,
    "命令超过 1MB，未执行；较大的脚本请先用 upload_file 上传到服务器再执行",
    "the command exceeds 1MB; nothing was run. Upload larger scripts with upload_file first, then run them"
);
// 局域网中的客户端没有传文件的工具：同样的说明不提 upload_file / download_file
msg!(
    MCP_COMMAND_TOO_LARGE_LAN,
    "命令超过 1MB，未执行；较大的脚本请拆成几段，分几次用 heredoc 写到服务器上的文件里再执行",
    "the command exceeds 1MB; nothing was run. Split larger scripts into parts, write them to a file on the server with a few heredocs, then run it"
);
msg!(
    MCP_HOST_NOT_FOUND,
    "找不到主机（只能使用允许 AI 工具与脚本使用的 SSH 主机），请先调用 list_hosts 查看可用的主机",
    "host not found (only SSH hosts allowed for AI tools and scripts can be used); call list_hosts to see the available hosts"
);
// 局域网中的客户端传文件：一次性传输链接，用 curl 收发
msg!(
    MCP_LINK_FULL_PATH,
    "{} 要写服务器上文件的完整路径（含文件名），不能以 / 结尾",
    "{} must be the full path of the file on the server, including its name (not ending with /)"
);
msg!(
    MCP_UPLOAD_LINK,
    "上传链接已准备好：{}（主机 {}），还没有传任何内容。只能用一次，{} 分钟内有效，只能从你这台电脑使用。在你的电脑上运行（文件经 Termlet 直接写到服务器，不经过对话）：",
    "Upload link ready for {} on {}; nothing has been uploaded yet. It works once, within {} minutes, and only from your computer. Run this on your computer (the file goes through Termlet straight to the server, not through this conversation):"
);
msg!(
    MCP_DOWNLOAD_LINK,
    "下载链接已准备好：{}（主机 {}，{}）。只能用一次，{} 分钟内有效，只能从你这台电脑使用。在你的电脑上运行（文件经 Termlet 直接从服务器取回，不经过对话）：",
    "Download link ready for {} on {} ({}). It works once, within {} minutes, and only from your computer. Run this on your computer (the file comes through Termlet straight from the server, not through this conversation):"
);
msg!(
    MCP_LINK_POWERSHELL,
    "在 Windows 的 PowerShell 中把 curl 写成 curl.exe（那里的 curl 是 Invoke-WebRequest 的别名）。",
    "In Windows PowerShell, type curl.exe instead of curl (curl there is an alias of Invoke-WebRequest)."
);
msg!(
    MCP_UPLOAD_LINK_AFTER,
    "curl 早于 7.76 时没有 --fail-with-body，改用 --fail。服务器上已有的同名文件会被覆盖。curl 会打印 Termlet 的结果；退出码不是 0 表示没有上传成功，服务器上的文件保持原样。要重试时再调用 upload_file 取一个新链接。",
    "With curl older than 7.76, use --fail instead of --fail-with-body. An existing file at that path is overwritten. curl prints Termlet's result; a non-zero exit code means the upload failed and the file on the server is unchanged. To try again, call upload_file for a new link."
);
msg!(
    MCP_DOWNLOAD_LINK_AFTER,
    "退出码不是 0 表示没有下载完整。要重试时再调用 download_file 取一个新链接（它会重新检查文件，出了问题会说明）。",
    "A non-zero exit code means the file didn't arrive in full. To try again, call download_file for a new link (it checks the file again and says what's wrong)."
);
msg!(
    MCP_TOO_MANY_LINKS,
    "没用过的传输链接已有 {} 个，不能再给新的：先用掉它们，或等它们过期（{} 分钟）",
    "there are already {} unused transfer links, so no new one can be made: use them, or wait for them to expire ({} minutes)"
);
msg!(MCP_EXIT, "退出码 {}，用时 {}", "exit code {}, took {}");
msg!(
    MCP_EXIT_APPROVED,
    "退出码 {}，用时 {}（另等待用户批准 {}）",
    "exit code {}, took {} (plus {} waiting for the user's approval)"
);
msg!(MCP_NO_OUTPUT, "（没有输出）", "(no output)");
msg!(MCP_PROGRESS, "已运行 {} 秒", "running for {}s");
msg!(
    MCP_CLIPPED,
    "[termlet] 输出较长，只返回了开头与结尾（合计约 {} KB）。需要完整的输出时，把它重定向到服务器上的文件再分段读取（head、tail、grep 等），或用 download_file 下载。",
    "[termlet] The output was long, so only its beginning and end are shown (about {} KB in total). For the full output, redirect it to a file on the server and read it in parts (head, tail, grep and so on), or fetch it with download_file."
);
msg!(
    MCP_CLIPPED_LAN,
    "[termlet] 输出较长，只返回了开头与结尾（合计约 {} KB）。需要其余部分时，在命令中用 head、tail、grep 等只取需要的部分，或把输出写到服务器上的文件里再分段读取。",
    "[termlet] The output was long, so only its beginning and end are shown (about {} KB in total). For the rest, use head, tail, grep and so on in the command to take only the part you need, or write the output to a file on the server and read it in parts."
);
msg!(
    MCP_APP_TRUNCATED,
    "[termlet] 标准输出或标准错误超过 {} 字节，超出的部分没有返回。",
    "[termlet] stdout or stderr exceeded {} bytes; the rest was not returned."
);
msg!(
    MCP_ARG_STRING_LIST,
    "参数 {} 必须是字符串的数组",
    "argument {} must be an array of strings"
);
msg!(
    MCP_ARG_SECONDS,
    "参数 {} 必须是正整数（秒）",
    "argument {} must be a positive integer (seconds)"
);
msg!(
    MCP_NO_HOSTS_SELECTED,
    "没有选择主机：给出 hosts、groups、tags 之一，或 all 为 true",
    "no hosts selected: give hosts, groups or tags, or set all to true"
);
msg!(
    MCP_MORE_GROUPS,
    "……还有 {} 组不同的输出没有列出",
    "... {} more groups with different output are not listed"
);
msg!(
    MCP_BATCH_CLIPPED,
    "[termlet] 有的输出较长，只返回了开头与结尾。需要完整的输出时，对那几台主机用 run_command，把输出写到服务器上的文件再分段读取。",
    "[termlet] Some output was long, so only its beginning and end are shown. For the full output, use run_command on those hosts and write the output to a file on the server to read it in parts."
);

/// 错误码对应的说明（Termlet 返回的错误码；命令行工具自己的错误码由它另外补上）。
pub fn human(code: &str) -> Option<Msg> {
    use ErrorCode::*;
    let (zh, en) = match ErrorCode::parse(code)? {
        // 没允许的主机与不存在的一样（0.3.8 起），说明对两者相同
        HostNotFound => (
            "找不到主机（只能使用允许 AI 工具与脚本使用的 SSH 主机），请先运行 termlet ls 查看可用主机",
            "host not found (only SSH hosts allowed for AI tools and scripts can be used); run termlet ls to see available hosts",
        ),
        // 0.3.8 起的 Termlet 不再返回，较早的版本仍会
        HostNotAllowed => (
            "该主机未允许 CLI 访问，请在 Termlet 中编辑这台主机，勾选“允许 AI 工具与脚本使用这台主机”",
            "this host does not allow CLI access; edit it in Termlet and turn on “Allow AI tools and scripts to use this host”",
        ),
        CommandBlocked => (
            "命令命中危险命令规则被拦截，可在 Termlet 设置中的「AI 与自动化」中查看规则",
            "command blocked by a dangerous-command rule; see the rules under Settings → AI & automation in Termlet",
        ),
        CommandDenied => (
            "命令命中危险命令规则，未获得批准（在 Termlet 中被拒绝或等待超时），不要尝试绕过，请让用户在终端中手动执行",
            "command matches a dangerous-command rule and was not approved in Termlet (denied or timed out); do not try to bypass it, ask the user to run it manually",
        ),
        AppLocked => (
            "Termlet 已锁定，请先在 Termlet 中解锁",
            "Termlet is locked; unlock it in Termlet first",
        ),
        CliDisabled => (
            "AI 工具与脚本的访问已关闭，请在 Termlet 设置中的「AI 与自动化」中开启",
            "Access from AI tools and scripts is turned off; turn it on in Termlet under Settings → AI & automation",
        ),
        AppNotRunning => ("Termlet 没有运行", "Termlet is not running"),
        ConnectFailed => ("连接或执行失败", "connection or execution failed"),
        BadRequest => ("请求无效", "invalid request"),
        VaultLocked => (
            "Termlet 的凭据已锁定，请先在 Termlet 中输入主密码",
            "Termlet credentials are locked; enter the master password in Termlet first",
        ),
        VaultNeedsSetup => (
            "系统钥匙串不可用，请先在 Termlet 中设置主密码",
            "the system keychain is unavailable; set a master password in Termlet first",
        ),
        VaultKeyLost => (
            "系统钥匙串中的主密钥丢失，已保存的凭据无法解密，请在 Termlet 中重新录入",
            "the master key in the system keychain is missing and saved credentials cannot be decrypted; re-enter them in Termlet",
        ),
        CredentialMissing => (
            "主机还没有凭据，请先在 Termlet 中编辑主机",
            "the host has no credentials; edit the host in Termlet first",
        ),
        HostKeyUnknown => (
            "尚未确认该主机的指纹，请先在 Termlet 中连接一次并确认",
            "the host key has not been confirmed; connect once in Termlet and accept it first",
        ),
        HostKeyMismatch => (
            "主机指纹与记录不一致，可能存在中间人攻击，已拒绝连接。如确认服务器已重装，请在 Termlet 中连接该主机，按提示删除旧记录",
            "the host key does not match the recorded one (possible man-in-the-middle attack); connection refused. If the server was reinstalled, connect to it in Termlet and remove the old record when prompted",
        ),
        HostKeyRejected => ("主机指纹被拒绝", "the host key was rejected"),
        AuthFailed => (
            "认证失败，请检查用户名与凭据",
            "authentication failed; check the username and credentials",
        ),
        AuthInteractionRequired => (
            "该主机需要输入验证码等交互认证，CLI 无法完成，请在 Termlet 中使用",
            "this host requires interactive authentication (e.g. a verification code) that the CLI cannot complete; use Termlet instead",
        ),
        ProxyCommandUnconfirmed => (
            "该主机经代理命令连接，这条命令还没有在这台电脑上确认过，请先在 Termlet 中连接一次并允许执行",
            "this host connects through a proxy command that hasn't been confirmed on this computer; connect once in Termlet and allow it first",
        ),
        KeyPassphraseRequired => (
            "私钥已加密但没有保存私钥密码，请在 Termlet 中编辑主机或改用密钥库中的密钥",
            "the private key is encrypted but no passphrase is saved; edit the host in Termlet or use a key from the key library",
        ),
        KeyWrongPassphrase => (
            "保存的私钥密码不正确，请在 Termlet 中编辑主机",
            "the saved key passphrase is incorrect; edit the host in Termlet",
        ),
        KeyInvalid => (
            "私钥内容无效或已损坏",
            "the private key is invalid or corrupted",
        ),
        KeyUnsupported => (
            "不支持的私钥格式或算法",
            "unsupported private key format or algorithm",
        ),
        AlgorithmMismatch => (
            "与服务器没有共同的加密算法，请在 Termlet 中为主机勾选「兼容旧设备」",
            "no common encryption algorithm with the server; enable \"Legacy devices\" for the host in Termlet",
        ),
        TerminalNotOpen => (
            "这台主机没有在 Termlet 中打开的终端，请先在 Termlet 中打开",
            "this host has no terminal open in Termlet; open one in Termlet first",
        ),
        TerminalBusy => (
            "终端正忙（正在运行程序或全屏程序），请回到 shell 提示符后重试",
            "the terminal is busy (a program or full-screen app is running); return to the shell prompt and try again",
        ),
        PathNotFound => ("路径不存在", "path not found"),
        PathExists => ("路径已存在", "path already exists"),
        PermissionDenied => ("没有权限", "permission denied"),
        SftpUnavailable => (
            "服务器上不能使用 SFTP，也不能改用 SCP，无法传输文件",
            "neither SFTP nor SCP can be used on the server; cannot transfer files",
        ),
        ProtocolMismatch => (
            "termlet 与 Termlet 的版本不一致，请重新安装 Termlet",
            "termlet and Termlet versions do not match; reinstall Termlet",
        ),
        Internal => (
            "Termlet 内部错误，请查看 Termlet 日志",
            "internal Termlet error; check the Termlet logs",
        ),
        NotFound => ("要找的记录不存在", "not found"),
        Canceled => ("已取消", "canceled"),
    };
    Some(Msg { zh, en })
}

/// 错误的可读说明：错误码的说明 + 服务端的补充说明（如命中的规则）。
pub fn human_text(lang: Lang, code: &str, message: &str) -> String {
    let text = human(code)
        .map(|m| m.get(lang).to_string())
        .unwrap_or_else(|| code.to_string());
    if message.is_empty() {
        text
    } else if code == CODE_USAGE {
        message.to_string()
    } else {
        format!("{text}: {message}")
    }
}

/// 登录用的证书快过期的提醒，每张证书一句（写法与 Termlet 终端里的提醒相同）。命令行的可读文本模式写在标准错误，
/// MCP 写进结果。
pub fn expiring_notes(certificates: &[ExpiringCertificate], lang: Lang) -> Vec<String> {
    certificates
        .iter()
        .map(|c| {
            let time = to_minute(&c.expires_at);
            match &c.jump {
                Some(jump) => JUMP_CERT_EXPIRING.fill(lang, &[jump, &time, &c.minutes_left]),
                None => CERT_EXPIRING.fill(lang, &[&time, &c.minutes_left]),
            }
        })
        .collect()
}

/// 应用给的失效时间（本地时间的 RFC 3339，`2026-11-19T20:30:00+08:00`）写到分钟：`2026-11-19 20:30`；认不出的原样。
fn to_minute(rfc3339: &str) -> String {
    match (rfc3339.get(..10), rfc3339.get(10..11), rfc3339.get(11..16)) {
        (Some(date), Some("T"), Some(time)) => format!("{date} {time}"),
        _ => rfc3339.to_string(),
    }
}

/// 以 1024 为进位格式化字节数，如 `512 B`、`12.3 MB`。
pub fn format_bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut value = n as f64;
    let mut unit = "";
    for u in ["KB", "MB", "GB", "TB"] {
        value /= 1024.0;
        unit = u;
        if value < 1024.0 {
            break;
        }
    }
    format!("{value:.1} {unit}")
}

pub fn format_duration(ms: u64, lang: Lang) -> String {
    SECONDS.fill(lang, &[&format!("{:.1}", ms as f64 / 1000.0)])
}

/// 本机要上传的文件的问题：（错误码，说明）；是普通文件时为 `None`。命令行工具与 MCP 服务共用（应用内的 HTTP 服务
/// 与命令行工具以同一用户运行，检查的是同一个文件）。
pub fn upload_source_problem(local: &str, lang: Lang) -> Option<(&'static str, String)> {
    match std::fs::metadata(local) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Some((ErrorCode::PathNotFound.as_str(), local.to_string()))
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            Some((ErrorCode::PermissionDenied.as_str(), local.to_string()))
        }
        Err(e) => Some((CODE_USAGE, e.to_string())),
        Ok(meta) if meta.is_dir() => Some((CODE_USAGE, UPLOAD_IS_DIR.fill(lang, &[&local]))),
        Ok(meta) if !meta.is_file() => Some((CODE_USAGE, UPLOAD_NOT_REGULAR.fill(lang, &[&local]))),
        Ok(_) => None,
    }
}

// ---------------------------------------------------------------- 批量执行

msg!(BATCH_OK, "成功", "succeeded");
msg!(BATCH_FAILED, "失败", "failed");
msg!(BATCH_UNREACHABLE, "连不上", "unreachable");
msg!(BATCH_TIMEOUT, "超时", "timed out");
msg!(BATCH_CANCELED, "已取消", "canceled");
msg!(BATCH_SKIPPED, "未执行", "not run");
msg!(BATCH_OTHER, "未知", "unknown");
msg!(BATCH_HOSTS, "{} 台主机", "{} hosts");

/// 台数：`3 台主机`、`3 hosts`（英文 1 台时用单数）。
pub fn hosts_count(n: impl Into<u64>, lang: Lang) -> String {
    let n = n.into();
    match (lang, n) {
        (Lang::En, 1) => "1 host".to_string(),
        _ => BATCH_HOSTS.fill(lang, &[&n]),
    }
}
msg!(BATCH_EXIT, "退出码 {}", "exit code {}");
msg!(
    BATCH_UNSUCCESSFUL,
    "没有成功（{} 台）",
    "Didn't succeed ({})"
);
msg!(BATCH_SUMMARY_TOOK, "用时 {}", "took {}");
msg!(
    BATCH_SUMMARY_WAITED,
    "用时 {}，另等待批准 {}",
    "took {}, plus {} waiting for approval"
);

/// 批量执行中一台主机的状态（与界面的名词表相同）。
pub fn batch_status(status: BatchStatus, lang: Lang) -> &'static str {
    match status {
        BatchStatus::Ok => BATCH_OK,
        BatchStatus::Failed => BATCH_FAILED,
        BatchStatus::Unreachable => BATCH_UNREACHABLE,
        BatchStatus::Timeout => BATCH_TIMEOUT,
        BatchStatus::Canceled => BATCH_CANCELED,
        BatchStatus::Skipped => BATCH_SKIPPED,
        BatchStatus::Other => BATCH_OTHER,
    }
    .get(lang)
}

/// 汇总一行：`12 台主机：成功 9，失败 1，连不上 1，未执行 1`（成功总是写，其余只写不为 0 的）。
pub fn batch_summary(summary: &BatchSummary, lang: Lang) -> String {
    let mut parts = vec![format!(
        "{} {}",
        batch_status(BatchStatus::Ok, lang),
        summary.ok
    )];
    for (status, count) in [
        (BatchStatus::Failed, summary.failed),
        (BatchStatus::Unreachable, summary.unreachable),
        (BatchStatus::Timeout, summary.timeout),
        (BatchStatus::Canceled, summary.canceled),
        (BatchStatus::Skipped, summary.skipped),
    ] {
        if count > 0 {
            parts.push(format!("{} {count}", batch_status(status, lang)));
        }
    }
    let total = hosts_count(summary.total, lang);
    match lang {
        Lang::Zh => format!("{total}：{}", parts.join("，")),
        Lang::En => format!("{total}: {}", parts.join(", ")),
    }
}

/// 用时（等了批准的另写等了多久）。
pub fn batch_took(duration_ms: u64, approval_wait_ms: Option<u64>, lang: Lang) -> String {
    let took = format_duration(duration_ms, lang);
    match approval_wait_ms {
        Some(waited) => BATCH_SUMMARY_WAITED.fill(lang, &[&took, &format_duration(waited, lang)]),
        None => BATCH_SUMMARY_TOOK.fill(lang, &[&took]),
    }
}

/// 输出相同的一组的标题：`web-1, web-2, web-3（3 台主机，退出码 0）`；主机多时只列前 `shown` 台。
pub fn batch_group_title(
    names: &[&str],
    exit_code: Option<i32>,
    shown: usize,
    lang: Lang,
) -> String {
    let mut list = names
        .iter()
        .take(shown)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > shown {
        list.push_str(", …");
    }
    let count = hosts_count(names.len() as u64, lang);
    let detail = match exit_code {
        Some(code) => match lang {
            Lang::Zh => format!("{count}，{}", BATCH_EXIT.fill(lang, &[&code])),
            Lang::En => format!("{count}, {}", BATCH_EXIT.fill(lang, &[&code])),
        },
        None => count,
    };
    match lang {
        Lang::Zh => format!("{list}（{detail}）"),
        Lang::En => format!("{list} ({detail})"),
    }
}

/// 没有成功的一台：`web-9：连不上（connect_failed：Connection refused）`。退出码不是 0 的不在这里（在输出的分组中）。
/// 没有执行的（不是 SSH 主机、达到失败的上限）原因就是说明本身，不再加上错误码的通用说明。
pub fn batch_problem(result: &BatchHostResult, lang: Lang) -> String {
    let status = batch_status(result.status, lang);
    let reason = match &result.error {
        Some(error) if result.status == BatchStatus::Skipped && !error.message.is_empty() => {
            error.message.clone()
        }
        Some(error) => human_text(lang, &error.code, &error.message),
        None => String::new(),
    };
    match (lang, reason.is_empty()) {
        (_, true) => format!("{}: {status}", result.name),
        (Lang::Zh, false) => format!("{}：{status}（{reason}）", result.name),
        (Lang::En, false) => format!("{}: {status} ({reason})", result.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 每个错误码都有中英文说明
    #[test]
    fn every_code_has_both_languages() {
        for code in ErrorCode::ALL {
            let m = human(code.as_str()).unwrap_or_else(|| panic!("{code} 没有说明"));
            assert!(!m.zh.is_empty() && !m.en.is_empty(), "{code}");
        }
        assert!(human("something_new").is_none());
    }

    #[test]
    fn unknown_codes_are_shown_as_is() {
        assert_eq!(human_text(Lang::Zh, "brand_new", ""), "brand_new");
        assert_eq!(human_text(Lang::Zh, "brand_new", "x"), "brand_new: x");
        assert_eq!(
            human_text(Lang::Zh, "cli_disabled", ""),
            human("cli_disabled").unwrap().zh
        );
        assert_eq!(human_text(Lang::En, CODE_USAGE, "bad"), "bad");
    }

    // 没有成功的一台：没有执行的只写说明（不是 SSH 主机），连不上的写错误码的说明与补充
    #[test]
    fn batch_problems_explain_the_reason_once() {
        let skipped = BatchHostResult {
            name: "sw-1".into(),
            status: BatchStatus::Skipped,
            error: Some(termlet_proto::ErrorBody::new(
                ErrorCode::HostNotAllowed,
                "不是 SSH 主机",
            )),
            ..Default::default()
        };
        assert_eq!(
            batch_problem(&skipped, Lang::Zh),
            "sw-1：未执行（不是 SSH 主机）"
        );
        let unallowed = BatchHostResult {
            error: Some(termlet_proto::ErrorBody::new(ErrorCode::HostNotAllowed, "")),
            ..skipped.clone()
        };
        assert!(batch_problem(&unallowed, Lang::Zh).contains("允许"));
        let unreachable = BatchHostResult {
            name: "web-3".into(),
            status: BatchStatus::Unreachable,
            error: Some(termlet_proto::ErrorBody::new(
                ErrorCode::AuthFailed,
                "termlet@web-3",
            )),
            ..Default::default()
        };
        let text = batch_problem(&unreachable, Lang::Zh);
        assert!(
            text.starts_with("web-3：连不上（") && text.contains("termlet@web-3"),
            "{text}"
        );
    }

    // 快过期的证书：写到分钟的失效时间、还剩几分钟，跳板机的写明哪一台
    #[test]
    fn expiring_certificate_notes() {
        let certificates = [
            ExpiringCertificate {
                jump: Some("bastion".into()),
                expires_at: "2026-11-19T20:30:00+08:00".into(),
                minutes_left: 25,
            },
            ExpiringCertificate {
                jump: None,
                expires_at: "2026-11-19T20:40:59-05:00".into(),
                minutes_left: 1,
            },
        ];
        assert_eq!(
            expiring_notes(&certificates, Lang::Zh),
            [
                "跳板机 bastion 登录用的证书将于 2026-11-19 20:30 过期（还剩约 25 分钟），过期后无法再经它连接，请及时重新签发。",
                "登录用的证书将于 2026-11-19 20:40 过期（还剩约 1 分钟），过期后无法再连接这台主机，请及时重新签发。",
            ]
        );
        let en = expiring_notes(&certificates, Lang::En);
        assert!(
            en[0].starts_with(
                "The certificate used to log in to the jump host bastion expires at 2026-11-19 20:30 (about 25 min left)."
            ),
            "{en:?}"
        );
        assert_eq!(to_minute("soon"), "soon", "认不出的原样");
    }

    #[test]
    fn formats_bytes() {
        for (n, want) in [
            (0, "0 B"),
            (512, "512 B"),
            (1024, "1.0 KB"),
            (1536, "1.5 KB"),
            (12_900_000, "12.3 MB"),
            (5 * 1024 * 1024 * 1024, "5.0 GB"),
        ] {
            assert_eq!(format_bytes(n), want, "{n}");
        }
    }

    #[test]
    fn formats_duration() {
        assert_eq!(format_duration(1234, Lang::Zh), "1.2 秒");
        assert_eq!(format_duration(1234, Lang::En), "1.2s");
    }

    #[test]
    fn fills_placeholders() {
        assert_eq!(
            UPLOADED.fill(Lang::En, &[&"1 B", &"/tmp", &"0.1s"]),
            "Uploaded 1 B → /tmp (0.1s)"
        );
        // 参数不够时空着
        assert_eq!(MCP_EXIT.fill(Lang::Zh, &[&3]), "退出码 3，用时 ");
    }

    #[test]
    fn upload_source_problems() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "hi").unwrap();
        assert_eq!(
            upload_source_problem(&file.display().to_string(), Lang::Zh),
            None
        );
        let missing = tmp.path().join("missing").display().to_string();
        assert_eq!(
            upload_source_problem(&missing, Lang::Zh),
            Some(("path_not_found", missing.clone()))
        );
        let dir = tmp.path().display().to_string();
        let (code, message) = upload_source_problem(&dir, Lang::Zh).unwrap();
        assert_eq!(code, CODE_USAGE);
        assert!(message.contains("只支持上传单个文件"), "{message}");
    }

    #[test]
    fn batch_wording() {
        let summary = BatchSummary {
            total: 12,
            ok: 9,
            failed: 1,
            unreachable: 1,
            skipped: 1,
            ..Default::default()
        };
        assert_eq!(
            batch_summary(&summary, Lang::Zh),
            "12 台主机：成功 9，失败 1，连不上 1，未执行 1"
        );
        assert_eq!(
            batch_summary(&summary, Lang::En),
            "12 hosts: succeeded 9, failed 1, unreachable 1, not run 1"
        );
        assert_eq!(
            batch_group_title(&["a", "b", "c"], Some(0), 2, Lang::Zh),
            "a, b, …（3 台主机，退出码 0）"
        );
        assert_eq!(
            batch_group_title(&["a"], Some(3), 8, Lang::En),
            "a (1 host, exit code 3)"
        );
        let unreachable = BatchHostResult {
            name: "web-9".into(),
            status: BatchStatus::Unreachable,
            error: Some(termlet_proto::ErrorBody::new(
                ErrorCode::ConnectFailed,
                "refused",
            )),
            ..Default::default()
        };
        let text = batch_problem(&unreachable, Lang::Zh);
        assert!(
            text.starts_with("web-9：连不上（") && text.contains("refused"),
            "{text}"
        );
        assert_eq!(
            batch_took(1500, Some(2000), Lang::Zh),
            "用时 1.5 秒，另等待批准 2.0 秒"
        );
    }
}
