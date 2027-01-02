//! 端到端测试：起一个测试用的命令行服务（内存中的存储，临时数据目录，通道名由它得出，不碰正在运行的 Termlet），
//! 以子进程运行 `termlet`，核对输出（被捕获时为 JSON）与退出码。界面由一个后台线程模拟。
//! 设置 `TERMLET_TEST_SSH=127.0.0.1:2222`（testing/sshd 的测试容器）时另外连真实 sshd。
//! `termlet mcp` 同样以子进程运行，经标准输入输出收发 JSON-RPC 消息。

use std::io::{BufRead as _, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use termlet_core::audit::{AuditAction, AuditLog, AuditQuery, AuditStatus};
use termlet_core::cli::{ApprovalRequest, CliConfig, CliEvent, CliService};
use termlet_core::db::Database;
use termlet_core::model::{CliAccess, Host, SecretField};
use termlet_core::paths::DataDir;
use termlet_core::secret::SecretString;
use termlet_core::store::{Owner, Position, Store};
use termlet_core::termrun::TerminalOutput;
use termlet_core::vault::{MemoryKeyStore, Vault};

/// 界面怎么回答批准。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Approve {
    Absent,
    Yes,
    No,
    /// 不回答（一直等到超时或请求被取消）
    Hold,
}

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
    /// 连不上时拉起的程序（`TERMLET_APP`）；为空时不拉起
    app: PathBuf,
    store: Arc<Store>,
    audit: Arc<AuditLog>,
    service: Option<CliService>,
    approve: Arc<Mutex<Approve>>,
    /// 按 `Approve::Hold` 留着没有回答的批准请求
    held: Arc<Mutex<Vec<ApprovalRequest>>>,
    terminal_calls: Arc<Mutex<Vec<String>>>,
}

impl Env {
    /// 不启动服务（Termlet 没有运行）。
    fn without_service() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        DataDir::at(&data_dir).prepare().unwrap();
        let db = Database::open_in_memory().unwrap();
        let vault = Vault::open(&db, Box::new(MemoryKeyStore::default())).unwrap();
        let store = Arc::new(Store::open(db, vault).unwrap());
        let audit = Arc::new(AuditLog::new(store.clone()).unwrap());
        Self {
            _dir: dir,
            data_dir,
            app: PathBuf::new(),
            store,
            audit,
            service: None,
            approve: Arc::new(Mutex::new(Approve::Absent)),
            held: Arc::default(),
            terminal_calls: Arc::default(),
        }
    }

    fn new() -> Self {
        let mut env = Self::without_service();
        env.start_service();
        env
    }

    fn start_service(&mut self) {
        let config = CliConfig::new(
            DataDir::at(&self.data_dir),
            self.store.clone(),
            self.audit.clone(),
        );
        let (service, events) = CliService::start(config).unwrap();
        let approve = self.approve.clone();
        let held = self.held.clone();
        let calls = self.terminal_calls.clone();
        // 模拟的界面：批准按设置回答；在终端中执行时输出 "ran <命令>"，退出码 3
        std::thread::spawn(move || {
            while let Ok(event) = events.recv_blocking() {
                match event {
                    CliEvent::Approval(request) => match *approve.lock().unwrap() {
                        Approve::Absent => drop(request),
                        Approve::Yes => request.answer(true),
                        Approve::No => request.answer(false),
                        Approve::Hold => held.lock().unwrap().push(request),
                    },
                    CliEvent::RunInTerminal(request) => {
                        calls.lock().unwrap().push(request.command.clone());
                        let output = format!("ran {}\n", request.command);
                        request.respond(Ok(TerminalOutput {
                            exit_code: 3,
                            output,
                            truncated: false,
                        }));
                    }
                    _ => {}
                }
            }
        });
        self.service = Some(service);
    }

    fn enable(&self) {
        self.store
            .update_local_settings(|s| s.cli.enabled = true)
            .unwrap();
    }

    fn add_host(&self, name: &str, address: &str, port: u16, allowed: bool, password: &str) {
        let id = self
            .store
            .create(
                Host {
                    name: name.into(),
                    address: address.into(),
                    port,
                    username: "termlet".into(),
                    cli: CliAccess {
                        allowed,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                None,
                Position::Last,
            )
            .unwrap();
        self.store
            .set_secret(
                &Owner::host(&id),
                SecretField::Password,
                Some(&SecretString::new(password)),
            )
            .unwrap();
    }

    fn command(&self, args: &[&str], lang: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_termlet"));
        command
            .args(args)
            .env("TERMLET_DATA_DIR", &self.data_dir)
            // 连不上时不拉起任何程序（拉起的测试除外）
            .env("TERMLET_APP", &self.app)
            .env("TERMLET_LANG", lang);
        command
    }

    /// 运行 termlet，返回（退出码，标准输出，标准错误）。
    fn run(&self, args: &[&str], stdin: Option<&str>) -> (i32, String, String) {
        self.run_in(args, stdin, "zh", None)
    }

    fn run_in(
        &self,
        args: &[&str],
        stdin: Option<&str>,
        lang: &str,
        dir: Option<&Path>,
    ) -> (i32, String, String) {
        let mut command = self.command(args, lang);
        command
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = dir {
            command.current_dir(dir);
        }
        let mut child = command.spawn().unwrap();
        if let Some(input) = stdin {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
        }
        let output = child.wait_with_output().unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    fn json(&self, args: &[&str]) -> (i32, Value) {
        let (code, stdout, stderr) = self.run(args, None);
        let value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("不是 JSON（{e}）：{stdout:?} {stderr:?}"));
        (code, value)
    }
}

/// 只接受连接、立即关闭的端口（连接很快失败）。
fn dead_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
        }
    });
    port
}

#[test]
fn version_help_and_usage_errors() {
    let env = Env::without_service();
    let (code, stdout, _) = env.run(&["version"], None);
    assert_eq!((code, stdout.trim()), (0, env!("CARGO_PKG_VERSION")));
    let (code, stdout, _) = env.run_in(&["help"], None, "en", None);
    assert_eq!(code, 0);
    assert!(stdout.contains("Exit codes:"), "{stdout}");
    let (code, value) = env.json(&["exec", "web-1"]);
    assert_eq!(code, 1);
    assert_eq!(value["error"], "usage");
    let (code, value) = env.json(&["upload", "web-1", "no-such-file.txt", "/tmp/"]);
    assert_eq!(code, 1, "上传前检查本机文件");
    assert_eq!(value["error"], "path_not_found");
}

// Termlet 没有运行（不拉起）：退出码 5；在运行但命令行服务没有启动时说明原因
#[test]
fn termlet_not_running() {
    let env = Env::without_service();
    let (code, value) = env.json(&["ls"]);
    assert_eq!(code, 5);
    assert_eq!(value["error"], "connect_failed");
    assert!(
        value["message"]
            .as_str()
            .unwrap()
            .contains("没有找到 Termlet 程序"),
        "{value}"
    );

    // 设置中不允许在 Termlet 没有打开时自动启动：提示先打开 Termlet
    std::fs::write(
        env.data_dir.join("cli-launch.json"),
        r#"{"autoStart":false}"#,
    )
    .unwrap();
    let (code, value) = env.json(&["ls"]);
    assert_eq!(code, 7);
    assert_eq!(value["error"], "app_not_running");
    assert!(
        value["message"]
            .as_str()
            .unwrap()
            .contains("请先打开 Termlet"),
        "{value}"
    );
    std::fs::remove_file(env.data_dir.join("cli-launch.json")).unwrap();

    std::fs::write(
        env.data_dir.join("run").join("cli.unavailable"),
        termlet_proto::endpoint::unavailable_marker_text(std::process::id(), "path too long"),
    )
    .unwrap();
    let (code, value) = env.json(&["ls"]);
    assert_eq!(code, 5);
    let message = value["message"].as_str().unwrap();
    assert!(
        message.contains("命令行服务没有启动") && message.contains("path too long"),
        "{message}"
    );
}

// 外部 CLI 默认关闭：退出码 7 并说明在哪里开启；开启后可用
#[test]
fn disabled_by_default() {
    let env = Env::new();
    let (code, value) = env.json(&["ls"]);
    assert_eq!(code, 7);
    assert_eq!(value["error"], "cli_disabled");
    assert!(
        value["message"]
            .as_str()
            .unwrap()
            .contains("「AI 与自动化」"),
        "{value}"
    );
    let (code, stdout, stderr) = env.run_in(&["ls"], None, "en", None);
    assert_eq!(code, 7);
    assert!(stdout.contains("Settings → AI & automation"), "{stdout}");
    assert!(stderr.is_empty(), "JSON 模式不写标准错误：{stderr}");

    env.enable();
    let (code, value) = env.json(&["ls"]);
    assert_eq!((code, value), (0, serde_json::json!([])));
}

#[test]
fn hosts_errors_and_exit_codes() {
    let env = Env::new();
    env.enable();
    let port = dead_port();
    env.add_host("web-1", "127.0.0.1", port, true, "pw");
    env.add_host("db", "127.0.0.1", port, false, "pw");

    let (code, value) = env.json(&["ls"]);
    assert_eq!(code, 0);
    let hosts = value.as_array().unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0]["name"], "web-1");
    assert_eq!(hosts[0]["port"], port);
    assert_eq!(hosts[0]["protocol"], "SSH");
    assert!(hosts[0]["id"].as_str().unwrap().starts_with("h_"));
    let (_, value) = env.json(&["ls", "-q", "nothing"]);
    assert_eq!(value, serde_json::json!([]));

    let (code, value) = env.json(&["exec", "web-1", "sudo reboot"]);
    assert_eq!(code, 4, "命中危险命令规则（没有窗口可以询问）");
    assert_eq!(value["error"], "command_blocked");
    assert!(
        value["message"].as_str().unwrap().contains("power"),
        "{value}"
    );
    // 没允许的主机与不存在的一样（0.3.8 之前是 3）
    assert_eq!(env.json(&["exec", "db", "uptime"]).0, 2);
    assert_eq!(env.json(&["exec", "nope", "uptime"]).0, 2);
    let (code, value) = env.json(&["exec", "web-1", "uptime"]);
    assert_eq!(code, 5);
    assert_eq!(value["error"], "connect_failed");

    env.service.as_ref().unwrap().set_app_locked(true);
    let (code, value) = env.json(&["exec", "web-1", "uptime"]);
    assert_eq!(code, 6);
    assert_eq!(value["error"], "app_locked");
    env.service.as_ref().unwrap().set_app_locked(false);

    // 审计：调用方是祖先进程（测试程序、cargo）
    let entries = env.audit.list(&AuditQuery::default()).unwrap();
    assert_eq!(entries.len(), 5);
    let blocked = entries
        .iter()
        .find(|e| e.status == AuditStatus::Blocked)
        .unwrap();
    assert_eq!(blocked.detail, "sudo reboot");
    assert!(
        blocked.caller.to_lowercase().contains("cargo"),
        "调用方：{}",
        blocked.caller
    );
}

// exec --terminal 与批准：远程命令的退出码透传；拒绝为 4；--stdin
#[test]
fn terminal_approval_and_stdin() {
    let env = Env::new();
    env.enable();
    env.add_host("web-1", "127.0.0.1", dead_port(), true, "pw");

    let (code, value) = env.json(&["exec", "--terminal", "web-1", "echo hi"]);
    assert_eq!(code, 3, "透传远程命令的退出码");
    assert_eq!(value["exitCode"], 3);
    assert_eq!(value["stdout"], "ran echo hi\n");
    assert_eq!(value["stderr"], "");

    *env.approve.lock().unwrap() = Approve::No;
    let (code, value) = env.json(&["exec", "web-1", "--terminal", "reboot"]);
    assert_eq!(code, 4);
    assert_eq!(value["error"], "command_denied");
    *env.approve.lock().unwrap() = Approve::Yes;
    let (code, value) = env.json(&["exec", "--terminal", "web-1", "reboot"]);
    assert_eq!((code, value["stdout"].as_str()), (3, Some("ran reboot\n")));

    let script = "echo \"$HOME\" | awk '{print $1}' > /dev/null\n";
    let (code, _, _) = env.run(&["exec", "--terminal", "web-1", "--stdin"], Some(script));
    assert_eq!(code, 3);
    assert_eq!(env.terminal_calls.lock().unwrap().last().unwrap(), script);

    let statuses: Vec<(AuditAction, AuditStatus)> = env
        .audit
        .list(&AuditQuery::default())
        .unwrap()
        .iter()
        .rev()
        .map(|e| (e.action, e.status))
        .collect();
    assert_eq!(
        statuses,
        [
            (AuditAction::Terminal, AuditStatus::Ok),
            (AuditAction::Terminal, AuditStatus::Denied),
            (AuditAction::Terminal, AuditStatus::Approved),
            (AuditAction::Terminal, AuditStatus::Ok),
        ]
    );
}

#[test]
fn skill_install_into_directory() {
    let env = Env::without_service();
    let dir = tempfile::tempdir().unwrap();
    let (code, value) = env.json(&[
        "skill",
        "install",
        "--dir",
        &dir.path().display().to_string(),
    ]);
    assert_eq!(code, 0);
    let path = PathBuf::from(value["path"].as_str().unwrap());
    assert_eq!(path, dir.path().join("termlet").join("SKILL.md"));
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .starts_with("---\nname: termlet")
    );
    let (code, stdout, _) = env.run(&["skill"], None);
    assert_eq!(code, 0);
    assert!(stdout.contains("termlet exec"));
}

/// `TERMLET_TEST_SSH` 指定的测试用 sshd（地址，端口）；没有设置时为 `None`。
fn test_ssh() -> Option<(String, u16)> {
    let value = std::env::var("TERMLET_TEST_SSH").ok()?;
    let (host, port) = value.rsplit_once(':')?;
    Some((host.to_string(), port.parse().ok()?))
}

/// 在"界面"中连一次第一台主机、确认它的指纹（命令行不能询问）。
fn accept_host_key(env: &Env) {
    use termlet_core::ssh::{self, Answer, ConnectOptions, Prompter};
    let store = env.store.clone();
    termlet_core::runtime::runtime().block_on(async move {
        let id = store.list::<Host>()[0].id.clone();
        let plan = ssh::plan_for_host(&store, &id).unwrap();
        let prompter: Prompter = Arc::new(|_| Box::pin(async { Answer::AcceptHostKey }));
        let c = ssh::connect(store, &plan, prompter, &ConnectOptions::default())
            .await
            .unwrap();
        c.disconnect().await;
    });
}

// 连真实 sshd：执行、上传、下载（本机路径按当前目录解析）
#[test]
fn real_server() {
    let Some((address, port)) = test_ssh() else {
        eprintln!("没有设置 TERMLET_TEST_SSH，跳过");
        return;
    };
    let env = Env::new();
    env.enable();
    env.add_host("e2e", &address, port, true, "termlet-e2e");

    let (code, value) = env.json(&["exec", "e2e", "true"]);
    assert_eq!(
        (code, value["error"].as_str()),
        (5, Some("hostkey_unknown"))
    );
    accept_host_key(&env);

    let (code, value) = env.json(&["exec", "e2e", "echo hi; exit 42"]);
    assert_eq!((code, value["stdout"].as_str()), (42, Some("hi\n")));

    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("up.txt"), "payload").unwrap();
    let remote = format!("/tmp/termlet-e2e-{}", std::process::id());
    assert_eq!(
        env.json(&["exec", "e2e", &format!("mkdir -p {remote}")]).0,
        0
    );
    let (code, stdout, stderr) = env.run_in(
        &["upload", "e2e", "up.txt", &format!("{remote}/")],
        None,
        "zh",
        Some(work.path()),
    );
    assert_eq!(code, 0, "{stdout} {stderr}");
    let up: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(up["remote"], format!("{remote}/up.txt"));
    assert_eq!(up["bytes"], 7);
    std::fs::create_dir(work.path().join("out")).unwrap();
    let (code, stdout, _) = env.run_in(
        &["download", "e2e", &format!("{remote}/up.txt"), "out"],
        None,
        "zh",
        Some(work.path()),
    );
    assert_eq!(code, 0, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(work.path().join("out").join("up.txt")).unwrap(),
        "payload"
    );
    let (code, value) = env.json(&[
        "download",
        "e2e",
        "/nope/x",
        &work.path().display().to_string(),
    ]);
    assert_eq!((code, value["error"].as_str()), (5, Some("path_not_found")));
    assert_eq!(env.json(&["exec", "e2e", &format!("rm -r {remote}")]).0, 0);
}

// ---------------------------------------------------------------- termlet mcp

/// `termlet mcp` 子进程：一行一条 JSON-RPC 消息。
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<Value>,
    next_id: i64,
    /// 等别的回答时收到的消息
    stray: Vec<Value>,
}

/// 新版本（2026-07-28）请求的 `_meta`。
fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "e2e-modern", "version": "1" },
    })
}

impl Env {
    fn mcp(&self, lang: &str) -> Mcp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_termlet"))
            .arg("mcp")
            .env("TERMLET_DATA_DIR", &self.data_dir)
            .env("TERMLET_APP", &self.app)
            .env("TERMLET_LANG", lang)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let message: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("标准输出中只能有 JSON-RPC 消息（{e}）：{line}"));
                if tx.send(message).is_err() {
                    break;
                }
            }
        });
        Mcp {
            stdin: child.stdin.take(),
            child,
            lines,
            next_id: 1,
            stray: Vec::new(),
        }
    }
}

impl Mcp {
    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
    }

    /// 发一个请求，返回它的 ID（不等回答）。
    fn start(&mut self, method: &str, params: Value) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    /// 等这个 ID 的回答（最多 60 秒），其间收到的别的消息留在 `stray` 中。
    fn wait(&mut self, id: i64) -> Value {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|e| panic!("等不到 ID {id} 的回答：{e}"));
            if message["id"] == id {
                return message;
            }
            self.stray.push(message);
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.start(method, params);
        self.wait(id)
    }

    /// 旧版本的握手。
    fn initialize(&mut self) {
        let reply = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "e2e-test", "version": "1" },
            }),
        );
        assert_eq!(reply["result"]["protocolVersion"], "2025-11-25", "{reply}");
        self.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    }

    /// 调用工具，返回（是否出错，文本，structuredContent）。
    fn call(&mut self, name: &str, arguments: Value) -> (bool, String, Value) {
        let reply = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        let result = &reply["result"];
        assert!(result.is_object(), "{reply}");
        (
            result["isError"] == true,
            result["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            result["structuredContent"].clone(),
        )
    }
}

impl Drop for Mcp {
    // 关闭标准输入：服务应当立即退出
    fn drop(&mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !std::thread::panicking() {
            panic!("关闭标准输入后 termlet mcp 没有退出");
        }
    }
}

/// 轮询直到条件成立（最多 10 秒）。
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "等待超时：{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// 新版本（每个请求带 _meta）与旧版本（initialize 握手）都能用；列工具不需要 Termlet；关闭标准输入后退出
#[test]
fn mcp_handshake_and_tools() {
    let env = Env::without_service();
    let mut mcp = env.mcp("en");
    let discover = mcp.request("server/discover", json!({ "_meta": modern_meta() }));
    assert_eq!(
        discover["result"]["supportedVersions"],
        json!(["2026-07-28"]),
        "{discover}"
    );
    let list = mcp.request("tools/list", json!({ "_meta": modern_meta() }));
    assert_eq!(list["result"]["resultType"], "complete");
    mcp.initialize();
    let list = mcp.request("tools/list", json!({}));
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "list_hosts",
            "run_command",
            "run_command_on_hosts",
            "upload_file",
            "download_file"
        ]
    );
    let unknown = mcp.request("tools/call", json!({ "name": "nope", "arguments": {} }));
    assert_eq!(unknown["error"]["code"], -32602);
    assert!(mcp.stray.is_empty(), "{:?}", mcp.stray);
}

// Termlet 没有运行（不拉起）：工具结果说明原因；设置中不允许自动启动时提示先打开 Termlet
#[test]
fn mcp_when_termlet_is_not_running() {
    let env = Env::without_service();
    let mut mcp = env.mcp("zh");
    mcp.initialize();
    let (error, text, structured) = mcp.call("list_hosts", json!({}));
    assert!(error);
    assert_eq!(structured["error"], "connect_failed");
    assert!(text.contains("没有找到 Termlet 程序"), "{text}");
    std::fs::write(
        env.data_dir.join("cli-launch.json"),
        r#"{"autoStart":false}"#,
    )
    .unwrap();
    let (error, text, structured) =
        mcp.call("run_command", json!({ "host": "web", "command": "uptime" }));
    assert!(error);
    assert_eq!(structured["error"], "app_not_running");
    assert!(text.contains("请先打开 Termlet"), "{text}");
}

// ---------------------------------------------------------------- 拉起 Termlet

/// 连不上时拉起的假 Termlet（批处理）：被拉起时在旁边写下当前目录（`cwd`）、`TERMLET_DATA_DIR`（`datadir`）与
/// `launched`，`keep` 删掉后退出。只在 Windows 上测：那里拉起的进程会继承调用方可继承的句柄；其他系统上子进程的
/// 0–2 换成了 /dev/null，别的描述符随 exec 关闭。
#[cfg(windows)]
struct FakeApp {
    dir: PathBuf,
}

#[cfg(windows)]
impl FakeApp {
    fn install(env: &mut Env) -> Self {
        let dir = env.data_dir.parent().unwrap().to_path_buf();
        let app = dir.join("fake-termlet.cmd");
        std::fs::write(
            &app,
            "@echo off\r\n\
             cd> \"%~dp0cwd\"\r\n\
             echo %TERMLET_DATA_DIR%> \"%~dp0datadir\"\r\n\
             echo launched> \"%~dp0launched\"\r\n\
             :wait\r\n\
             if not exist \"%~dp0keep\" exit /b 0\r\n\
             ping -n 2 127.0.0.1 > nul\r\n\
             goto wait\r\n",
        )
        .unwrap();
        std::fs::write(dir.join("keep"), "").unwrap();
        env.app = app;
        env.enable();
        Self { dir }
    }

    /// 等 termlet 拉起它，再启动命令行服务（termlet 正等着服务就绪）。
    fn serve_once_launched(&self, env: &mut Env) {
        let launched = self.dir.join("launched");
        wait_for("termlet 拉起 Termlet", || launched.exists());
        env.start_service();
        // 当前目录是程序所在的目录（不沿用调用方的），数据目录是解析好的绝对路径
        let read = |name: &str| std::fs::read_to_string(self.dir.join(name)).unwrap();
        let cwd = read("cwd");
        assert!(
            cwd.trim()
                .eq_ignore_ascii_case(&self.dir.display().to_string()),
            "{cwd:?}"
        );
        assert_eq!(read("datadir").trim(), env.data_dir.display().to_string());
    }
}

#[cfg(windows)]
impl Drop for FakeApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.dir.join("keep"));
    }
}

// Termlet 没有运行时由 termlet 拉起：拉起的程序还在运行，调用方照样马上读到输出结束。之前它继承了 termlet 的
// 标准输入输出，读管道直到结束的调用方（AI 工具捕获输出、`$(…)`）要等它退出（无窗口的 Termlet 10 分钟没有请求后）。
// 拉起的 Termlet 在程序所在的目录中运行，相对的 TERMLET_DATA_DIR 换成绝对路径交给它
#[cfg(windows)]
#[test]
fn launched_termlet_does_not_hold_the_callers_pipes() {
    for (args, want, relative) in [
        (&["ls"][..], 0, false),
        (&["exec", "no-such-host", "true"], 2, false),
        (&["ls"], 0, true),
    ] {
        let mut env = Env::without_service();
        let app = FakeApp::install(&mut env);
        let mut command = env.command(args, "zh");
        if relative {
            let caller = env.data_dir.parent().unwrap().join("caller");
            std::fs::create_dir(&caller).unwrap();
            command
                .current_dir(&caller)
                .env("TERMLET_DATA_DIR", Path::new("..").join("data"));
        }
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, done) = mpsc::channel();
        std::thread::spawn(move || drop(tx.send(child.wait_with_output())));
        app.serve_once_launched(&mut env);
        let output = done
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{args:?}：拉起的程序还在运行，读不到 termlet 的输出结束"))
            .unwrap();
        assert_eq!(output.status.code(), Some(want), "{args:?} {output:?}");
    }
}

// 同上，`termlet mcp` 拉起 Termlet：关闭标准输入后它退出，输出随之结束
#[cfg(windows)]
#[test]
fn mcp_launched_termlet_does_not_hold_the_pipes() {
    let mut env = Env::without_service();
    let app = FakeApp::install(&mut env);
    let mut mcp = env.mcp("zh");
    mcp.initialize();
    let id = mcp.start(
        "tools/call",
        json!({ "name": "list_hosts", "arguments": {} }),
    );
    app.serve_once_launched(&mut env);
    let reply = mcp.wait(id);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    drop(mcp.stdin.take());
    match mcp.lines.recv_timeout(Duration::from_secs(10)) {
        Err(mpsc::RecvTimeoutError::Disconnected) => {}
        other => panic!("拉起的程序还在运行，读不到 termlet mcp 的输出结束：{other:?}"),
    }
}

// 与命令行工具走同一套：外部 CLI 的开关、按主机授权、危险命令的拦截与批准、在终端中执行、审计
// （调用方前面是 mcp:<客户端名>）
#[test]
fn mcp_goes_through_the_cli_service() {
    let env = Env::new();
    env.add_host("web-1", "127.0.0.1", dead_port(), true, "pw");
    env.add_host("db", "127.0.0.1", dead_port(), false, "pw");
    let mut mcp = env.mcp("zh");
    mcp.initialize();

    let (error, text, structured) = mcp.call("list_hosts", json!({}));
    assert!(error, "外部 CLI 默认关闭");
    assert_eq!(structured["error"], "cli_disabled");
    assert!(text.contains("「AI 与自动化」"), "{text}");
    env.enable();
    let (error, _, structured) = mcp.call("list_hosts", json!({}));
    assert!(!error);
    let hosts = structured["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1, "只列出允许命令行访问的主机");
    assert_eq!(hosts[0]["name"], "web-1");

    // 没允许的主机与不存在的一样
    let (error, text, structured) =
        mcp.call("run_command", json!({ "host": "db", "command": "ls" }));
    assert!(error);
    assert_eq!(structured["error"], "host_not_found");
    let (_, nope_text, _) = mcp.call("run_command", json!({ "host": "nope", "command": "ls" }));
    assert_eq!(text.replace("db", "nope"), nope_text);
    // 没有窗口可以询问：拦截
    let (error, text, structured) = mcp.call(
        "run_command",
        json!({ "host": "web-1", "command": "sudo reboot" }),
    );
    assert!(error);
    assert_eq!(structured["error"], "command_blocked");
    assert!(text.contains("power"), "{text}");
    *env.approve.lock().unwrap() = Approve::No;
    let (error, text, structured) = mcp.call(
        "run_command",
        json!({ "host": "web-1", "command": "reboot", "terminal": true }),
    );
    assert!(error);
    assert_eq!(structured["error"], "command_denied");
    assert!(text.contains("不要尝试绕过"), "{text}");
    *env.approve.lock().unwrap() = Approve::Yes;
    let (error, text, _) = mcp.call(
        "run_command",
        json!({ "host": "web-1", "command": "reboot", "terminal": true }),
    );
    assert!(!error, "{text}");
    assert!(
        text.starts_with("退出码 3，") && text.contains("--- output ---\nran reboot\n"),
        "{text}"
    );
    assert_eq!(env.terminal_calls.lock().unwrap().as_slice(), ["reboot"]);
    let (error, _, structured) = mcp.call(
        "run_command",
        json!({ "host": "web-1", "command": "uptime" }),
    );
    assert!(error);
    assert_eq!(structured["error"], "connect_failed");
    // 新版本的请求同样经过 Termlet 的检查
    *env.approve.lock().unwrap() = Approve::Absent;
    let reply = mcp.request(
        "tools/call",
        json!({
            "name": "run_command",
            "arguments": { "host": "web-1", "command": "shutdown -h now" },
            "_meta": modern_meta(),
        }),
    );
    assert_eq!(reply["result"]["resultType"], "complete");
    assert_eq!(
        reply["result"]["structuredContent"]["error"],
        "command_blocked"
    );

    let entries = env.audit.list(&AuditQuery::default()).unwrap();
    let statuses: Vec<(AuditAction, AuditStatus)> =
        entries.iter().rev().map(|e| (e.action, e.status)).collect();
    assert_eq!(
        statuses,
        [
            (AuditAction::Exec, AuditStatus::Failed),
            (AuditAction::Exec, AuditStatus::Failed),
            (AuditAction::Exec, AuditStatus::Blocked),
            (AuditAction::Terminal, AuditStatus::Denied),
            (AuditAction::Terminal, AuditStatus::Approved),
            (AuditAction::Exec, AuditStatus::Failed),
            (AuditAction::Exec, AuditStatus::Blocked),
        ]
    );
    // 审计日志（只在 Termlet 界面中看）写明是没允许的主机
    let first: Vec<(&str, &str)> = entries
        .iter()
        .rev()
        .take(2)
        .map(|e| (e.host_name.as_str(), e.error_code.as_str()))
        .collect();
    assert_eq!(
        first,
        [("db", "host_not_allowed"), ("nope", "host_not_found")]
    );
    // 最新的一条是新版本的请求（客户端名在 _meta 中）
    assert!(
        entries[0].caller.starts_with("mcp:e2e-modern < "),
        "{}",
        entries[0].caller
    );
    for entry in &entries[1..] {
        assert!(
            entry.caller.starts_with("mcp:e2e-test < "),
            "调用方：{}",
            entry.caller
        );
        assert!(
            entry.caller.to_lowercase().contains("cargo"),
            "{}",
            entry.caller
        );
    }
}

// 取消：等待批准时 AI 工具取消了调用——连接关闭，Termlet 不再等批准、审计记为已取消，被取消的调用不再回答
#[test]
fn mcp_cancel_closes_the_request() {
    let env = Env::new();
    env.enable();
    env.add_host("web-1", "127.0.0.1", dead_port(), true, "pw");
    *env.approve.lock().unwrap() = Approve::Hold;
    let mut mcp = env.mcp("en");
    mcp.initialize();
    let id = mcp.start(
        "tools/call",
        json!({ "name": "run_command", "arguments": { "host": "web-1", "command": "reboot" } }),
    );
    wait_for("批准请求到达界面", || {
        env.held.lock().unwrap().len() == 1
    });
    mcp.send(&json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": id, "reason": "user pressed Esc" },
    }));
    wait_for("审计记为已取消", || {
        env.audit
            .list(&AuditQuery::default())
            .unwrap()
            .iter()
            .any(|e| e.error_code == "canceled")
    });
    let pong = mcp.request("ping", json!({}));
    assert_eq!(pong["result"], json!({}));
    assert!(
        mcp.stray.iter().all(|m| m["id"] != id),
        "被取消的调用不再回答：{:?}",
        mcp.stray
    );
}

// 连真实 sshd：执行（退出码、两路输出、长输出截断）、上传、下载
#[test]
fn mcp_real_server() {
    let Some((address, port)) = test_ssh() else {
        eprintln!("没有设置 TERMLET_TEST_SSH，跳过");
        return;
    };
    let env = Env::new();
    env.enable();
    env.add_host("e2e", &address, port, true, "termlet-e2e");
    let mut mcp = env.mcp("en");
    mcp.initialize();
    let (error, _, structured) =
        mcp.call("run_command", json!({ "host": "e2e", "command": "true" }));
    assert!(error);
    assert_eq!(structured["error"], "hostkey_unknown");
    accept_host_key(&env);

    let (error, text, _) = mcp.call(
        "run_command",
        json!({ "host": "e2e", "command": "echo hi; echo oops >&2; exit 42" }),
    );
    assert!(!error, "退出码不为 0 不算工具出错：{text}");
    assert!(text.starts_with("exit code 42, took "), "{text}");
    assert!(
        text.contains("--- stdout ---\nhi\n--- stderr ---\noops\n"),
        "{text}"
    );
    // 约 590KB 的输出：只返回开头与结尾，并说明怎么看完整的输出
    let (error, text, _) = mcp.call(
        "run_command",
        json!({ "host": "e2e", "command": "seq 1 100000" }),
    );
    assert!(!error);
    assert!(text.len() < 34 * 1024, "{}", text.len());
    assert!(
        text.contains("\n1\n2\n3\n") && text.contains("\n100000\n"),
        "保留开头与结尾"
    );
    assert!(text.contains("bytes omitted") && text.contains("redirect it to a file"));

    let work = tempfile::tempdir().unwrap();
    let local = work.path().join("up.txt");
    std::fs::write(&local, "payload").unwrap();
    let remote = format!("/tmp/termlet-mcp-e2e-{}", std::process::id());
    let (error, _, _) = mcp.call(
        "run_command",
        json!({ "host": "e2e", "command": format!("mkdir -p {remote}") }),
    );
    assert!(!error);
    let (error, text, structured) = mcp.call(
        "upload_file",
        json!({
            "host": "e2e",
            "local_path": local.display().to_string(),
            "remote_path": format!("{remote}/"),
        }),
    );
    assert!(!error, "{text}");
    assert_eq!(structured["remote"], format!("{remote}/up.txt"));
    assert_eq!(structured["bytes"], 7);
    assert!(text.starts_with("Uploaded 7 B"), "{text}");
    let out = work.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let (error, text, structured) = mcp.call(
        "download_file",
        json!({
            "host": "e2e",
            "remote_path": format!("{remote}/up.txt"),
            "local_path": out.display().to_string(),
        }),
    );
    assert!(!error, "{text}");
    assert_eq!(structured["bytes"], 7);
    assert_eq!(
        std::fs::read_to_string(out.join("up.txt")).unwrap(),
        "payload"
    );
    let (error, _, structured) = mcp.call(
        "download_file",
        json!({ "host": "e2e", "remote_path": "/nope/x", "local_path": out.display().to_string() }),
    );
    assert!(error);
    assert_eq!(structured["error"], "path_not_found");
    let (error, _, _) = mcp.call(
        "run_command",
        json!({ "host": "e2e", "command": format!("rm -r {remote}") }),
    );
    assert!(!error);
}

// ---------------------------------------------------------------- 批量执行

impl Env {
    /// 建一个分组，返回它的 ID。
    fn add_group(&self, name: &str, parent: Option<&str>) -> String {
        self.store
            .create(
                termlet_core::model::Group {
                    name: name.into(),
                    ..Default::default()
                },
                parent.map(str::to_string),
                Position::Last,
            )
            .unwrap()
            .to_string()
    }

    /// 在分组中加一台主机（带标签）。
    fn add_host_in(
        &self,
        name: &str,
        address: &str,
        port: u16,
        allowed: bool,
        group: &str,
        tags: &[&str],
    ) {
        let id = self
            .store
            .create(
                Host {
                    name: name.into(),
                    address: address.into(),
                    port,
                    username: "termlet".into(),
                    tags: tags.iter().map(|t| t.to_string()).collect(),
                    cli: CliAccess {
                        allowed,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Some(group.to_string()),
                Position::Last,
            )
            .unwrap();
        self.store
            .set_secret(
                &Owner::host(&id),
                SecretField::Password,
                Some(&SecretString::new("termlet-e2e")),
            )
            .unwrap();
    }
}

fn names_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["name"].as_str().unwrap().to_string())
        .collect()
}

// 选主机（分组含子分组、标签取交集、列表、排除）、--list、选不出主机与整批拦截的退出码、连不上的计数与退出码 8、
// 审计每台一条带同一批的 ID；没允许的主机与不存在的一样（不出现在结果中，点名、排除时报主机不存在）
#[test]
fn batch_selection_and_errors() {
    let env = Env::new();
    env.enable();
    let port = dead_port();
    let prod = env.add_group("生产", None);
    let web = env.add_group("web", Some(&prod));
    env.add_host_in("web-1", "127.0.0.1", port, true, &web, &["nginx"]);
    env.add_host_in("web-2", "127.0.0.1", port, true, &web, &["nginx"]);
    env.add_host_in("db-1", "127.0.0.1", port, true, &prod, &["mysql"]);
    env.add_host_in("db-2", "127.0.0.1", port, false, &prod, &["mysql"]);

    let (code, value) = env.json(&["exec", "-g", "生产", "--list"]);
    assert_eq!(code, 0);
    assert_eq!(
        names_of(&value["hosts"]),
        ["db-1", "web-1", "web-2"],
        "含子分组"
    );
    assert!(names_of(&value["skipped"]).is_empty(), "{value}");
    assert!(
        !value.to_string().contains("db-2"),
        "没允许的不出现：{value}"
    );
    let (_, value) = env.json(&["exec", "-g", "生产", "-t", "NGINX", "--list"]);
    assert_eq!(
        names_of(&value["hosts"]),
        ["web-1", "web-2"],
        "分组与标签取交集"
    );
    let (_, value) = env.json(&[
        "exec",
        "-g",
        "生产/web",
        "-H",
        "db-1",
        "-x",
        "web-2",
        "--list",
    ]);
    assert_eq!(
        names_of(&value["hosts"]),
        ["db-1", "web-1"],
        "路径、列表与排除"
    );
    let (_, value) = env.json(&["exec", "--all", "--list"]);
    assert_eq!(names_of(&value["hosts"]).len(), 3);
    assert!(!value.to_string().contains("db-2"), "{value}");

    // 选不出主机：找不到的分组、只剩没允许的为 2（不列主机名）；点名、排除没允许的与不存在的一样；
    // 单台不能用批量的选项为 1
    let (code, value) = env.json(&["exec", "-g", "测试", "uptime"]);
    assert_eq!((code, value["error"].as_str()), (2, Some("host_not_found")));
    let (code, value) = env.json(&["exec", "-t", "mysql", "-x", "db-1", "uptime"]);
    assert_eq!((code, value["error"].as_str()), (2, Some("host_not_found")));
    assert!(!value.to_string().contains("db-2"), "{value}");
    for (hidden, missing) in [
        (
            vec!["exec", "-H", "db-2", "uptime"],
            vec!["exec", "-H", "nope", "uptime"],
        ),
        (
            vec!["exec", "-H", "db-2", "--list"],
            vec!["exec", "-H", "nope", "--list"],
        ),
        (
            vec!["exec", "--all", "-x", "db-2", "uptime"],
            vec!["exec", "--all", "-x", "nope", "uptime"],
        ),
        (
            vec!["exec", "db-2", "uptime"],
            vec!["exec", "nope", "uptime"],
        ),
    ] {
        let (code, value) = env.json(&hidden);
        assert_eq!((code, value["error"].as_str()), (2, Some("host_not_found")));
        let (missing_code, missing_value) = env.json(&missing);
        assert_eq!(code, missing_code);
        assert_eq!(
            value.to_string().replace("db-2", "nope"),
            missing_value.to_string(),
            "没允许的与不存在的结果相同"
        );
    }
    assert_eq!(
        env.json(&["exec", "web-1", "--timeout", "5", "uptime"]).0,
        1
    );

    // 整批被拦截（没有窗口可以询问）：退出码 4，审计每台一条
    let (code, value) = env.json(&["exec", "-t", "nginx", "sudo reboot"]);
    assert_eq!(
        (code, value["error"].as_str()),
        (4, Some("command_blocked"))
    );

    // 全部连不上：退出码 8；没允许的 db-2 不在结果中
    let (code, value) = env.json(&["exec", "-g", "生产", "-j", "2", "uptime"]);
    assert_eq!(code, 8, "{value}");
    assert_eq!(value["summary"]["total"], 3);
    assert_eq!(value["summary"]["unreachable"], 3);
    assert_eq!(value["summary"]["skipped"], 0);
    assert_eq!(names_of(&value["hosts"]), ["db-1", "web-1", "web-2"]);
    assert!(!value.to_string().contains("db-2"), "{value}");
    let statuses: Vec<&str> = value["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["unreachable", "unreachable", "unreachable"]);
    assert_eq!(value["hosts"][0]["error"]["code"], "connect_failed");
    let batch = value["batch"].as_str().unwrap().to_string();
    assert!(batch.starts_with("b_"));

    // --json-lines：每台一行，最后一行是汇总；没允许的不出现
    let (code, stdout, _) = env.run(&["exec", "-g", "生产", "--json-lines", "uptime"], None);
    assert_eq!(code, 8);
    assert!(!stdout.contains("db-2"), "{stdout}");
    let lines: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[3]["summary"]["unreachable"], 3);
    assert_eq!(lines[3]["summary"]["skipped"], 0);

    let entries = env
        .audit
        .list(&AuditQuery {
            batch: batch.clone(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(entries.len(), 3, "开始了的每台一条（未允许的没有）");
    assert!(
        entries
            .iter()
            .all(|e| e.status == AuditStatus::Failed && e.error_code == "connect_failed")
    );
    let blocked = env
        .audit
        .list(&AuditQuery {
            status: Some(AuditStatus::Blocked),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(blocked.len(), 2, "拦截时每台一条");
    assert!(
        blocked
            .iter()
            .all(|e| !e.batch.is_empty() && e.detail == "sudo reboot")
    );
}

// 连真实 sshd：两台连同一个容器、一台连不上；合并相同的输出、退出码 8、--script 带参数、--input、超时、出错即停、
// 结果目录与只重跑没成功的、批量上传与下载
#[test]
fn batch_real_server() {
    let Some((address, port)) = test_ssh() else {
        eprintln!("没有设置 TERMLET_TEST_SSH，跳过");
        return;
    };
    let env = Env::new();
    env.enable();
    let group = env.add_group("e2e", None);
    env.add_host_in("e2e-a", &address, port, true, &group, &["web"]);
    accept_host_key(&env);
    env.add_host_in("e2e-b", &address, port, true, &group, &["web"]);
    env.add_host_in("e2e-dead", "127.0.0.1", dead_port(), true, &group, &[]);

    let (code, value) = env.json(&["exec", "-t", "web", "echo same; exit 3"]);
    assert_eq!(code, 8, "退出码不是 0 算没成功：{value}");
    assert_eq!(value["summary"]["failed"], 2);
    assert_eq!(value["hosts"][0]["exitCode"], 3);
    assert_eq!(value["hosts"][1]["stdout"], "same\n");

    // --script：按 #! 选 shell，参数照传；--input：文件是标准输入
    let work = tempfile::tempdir().unwrap();
    let script = work.path().join("s.sh");
    std::fs::write(&script, "#!/bin/sh\necho \"arg=$1 $2\"\n").unwrap();
    let script = script.display().to_string();
    let (code, value) = env.json(&[
        "exec", "-t", "web", "--script", &script, "--", "a b", "it's",
    ]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["hosts"][0]["stdout"], "arg=a b it's\n");
    let input = work.path().join("in.txt");
    std::fs::write(&input, "line1\nline2\n").unwrap();
    let input = input.display().to_string();
    let (code, value) = env.json(&["exec", "e2e-a", "--input", &input, "wc -l"]);
    assert_eq!(
        (code, value["stdout"].as_str().map(str::trim)),
        (0, Some("2"))
    );

    // 超时：SIGTERM，状态 timeout；出错即停：第一台失败后不再开始
    let (code, value) = env.json(&["exec", "-t", "web", "--timeout", "1", "sleep 30"]);
    assert_eq!(code, 8);
    assert_eq!(value["summary"]["timeout"], 2, "{value}");
    let (code, value) = env.json(&["exec", "-t", "web", "-j", "1", "--max-fail", "1", "exit 1"]);
    assert_eq!(code, 8);
    assert_eq!(value["summary"]["failed"], 1, "{value}");
    assert_eq!(value["summary"]["skipped"], 1, "{value}");

    // 结果目录：每台的输出、summary.json、retry.txt；-H @retry.txt 只重跑没成功的
    let out = work.path().join("out");
    let (code, _, _) = env.run(
        &[
            "exec",
            "-g",
            "e2e",
            "--output-dir",
            &out.display().to_string(),
            "echo ok",
        ],
        None,
    );
    assert_eq!(code, 8);
    assert_eq!(
        std::fs::read_to_string(out.join("e2e-a.out")).unwrap(),
        "ok\n"
    );
    assert!(out.join("summary.json").exists());
    let retry = std::fs::read_to_string(out.join("retry.txt")).unwrap();
    assert!(
        retry.contains("# e2e-dead") && !retry.contains("# e2e-a"),
        "{retry}"
    );
    let (_, value) = env.json(&[
        "exec",
        "-H",
        &format!("@{}", out.join("retry.txt").display()),
        "--list",
    ]);
    assert_eq!(names_of(&value["hosts"]), ["e2e-dead"]);

    // 批量上传、下载：每台放进以主机名命名的子目录
    let remote = format!("/tmp/termlet-batch-{}", std::process::id());
    std::fs::write(work.path().join("up.txt"), "payload").unwrap();
    assert_eq!(
        env.json(&["exec", "e2e-a", &format!("mkdir -p {remote}")])
            .0,
        0
    );
    let (code, stdout, _) = env.run_in(
        &["upload", "-t", "web", "up.txt", &format!("{remote}/")],
        None,
        "zh",
        Some(work.path()),
    );
    assert_eq!(code, 0, "{stdout}");
    let up: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(up["hosts"][0]["remote"], format!("{remote}/up.txt"));
    let (code, stdout, _) = env.run_in(
        &["download", "-t", "web", &format!("{remote}/up.txt"), "got"],
        None,
        "zh",
        Some(work.path()),
    );
    assert_eq!(code, 0, "{stdout}");
    for host in ["e2e-a", "e2e-b"] {
        assert_eq!(
            std::fs::read_to_string(work.path().join("got").join(host).join("up.txt")).unwrap(),
            "payload"
        );
    }
    assert_eq!(
        env.json(&["exec", "e2e-a", &format!("rm -r {remote}")]).0,
        0
    );
}

// MCP 的 run_command_on_hosts：经同一套检查，结果按输出合并
#[test]
fn mcp_run_command_on_hosts() {
    let env = Env::new();
    env.enable();
    let group = env.add_group("生产", None);
    let port = dead_port();
    env.add_host_in("web-1", "127.0.0.1", port, true, &group, &[]);
    env.add_host_in("web-2", "127.0.0.1", port, false, &group, &[]);
    let mut mcp = env.mcp("zh");
    mcp.initialize();
    let (error, text, structured) =
        mcp.call("run_command_on_hosts", json!({ "command": "uptime" }));
    assert!(error);
    assert_eq!(structured["error"], "bad_request");
    assert!(text.contains("没有选择主机"), "{text}");
    let (error, text, _) = mcp.call(
        "run_command_on_hosts",
        json!({ "groups": ["生产"], "command": "uptime", "timeout_seconds": 5 }),
    );
    assert!(!error, "整批执行了就不是工具错误：{text}");
    assert!(text.starts_with("1 台主机：成功 0，连不上 1"), "{text}");
    assert!(text.contains("web-1：连不上（"), "{text}");
    assert!(!text.contains("web-2"), "没允许的不出现：{text}");
    // 点名没允许的：与不存在的一样
    let mut named = |host: &str| {
        mcp.call(
            "run_command_on_hosts",
            json!({ "groups": ["生产"], "hosts": [host], "command": "uptime" }),
        )
    };
    let (error, text, structured) = named("web-2");
    assert!(error);
    assert_eq!(structured["error"], "host_not_found");
    assert!(text.contains("list_hosts"), "{text}");
    assert_eq!(text.replace("web-2", "nope"), named("nope").1);
    let (error, _, structured) = mcp.call(
        "run_command_on_hosts",
        json!({ "hosts": ["web-1"], "command": "sudo reboot" }),
    );
    assert!(error);
    assert_eq!(structured["error"], "command_blocked");
    let entries = env.audit.list(&AuditQuery::default()).unwrap();
    assert!(!entries.is_empty());
    assert!(
        entries
            .iter()
            .all(|e| e.caller.starts_with("mcp:e2e-test < ") && !e.batch.is_empty())
    );
}

// 主机设为“仅在已有终端中执行”：CLI（ls / exec / upload / download / batch）与 MCP（list_hosts / run_command）全链路验证
#[test]
fn terminal_only_host_cli_and_mcp_e2e() {
    let env = Env::new();
    env.enable();
    let port = dead_port();
    env.add_host("plain", "127.0.0.1", port, true, "pw");
    env.store
        .create(
            Host {
                name: "yubi".into(),
                address: "127.0.0.1".into(),
                port,
                username: "ops".into(),
                cli: CliAccess {
                    allowed: true,
                    terminal_only: true,
                    credential: None,
                },
                ..Default::default()
            },
            None,
            Position::Last,
        )
        .unwrap();

    // 1. termlet ls JSON：yubi 带 terminalOnly: true，plain 不带
    let (code, hosts) = env.json(&["ls"]);
    assert_eq!(code, 0);
    let list = hosts.as_array().unwrap();
    let yubi = list.iter().find(|h| h["name"] == "yubi").unwrap();
    let plain = list.iter().find(|h| h["name"] == "plain").unwrap();
    assert_eq!(yubi["terminalOnly"], true);
    assert!(plain.get("terminalOnly").is_none());

    // 2. termlet exec yubi "whoami"（不传 --terminal）：自动走已有终端，绝不连 dead_port
    let (code, result) = env.json(&["exec", "yubi", "whoami"]);
    assert_eq!(code, 3);
    assert_eq!(result["exitCode"], 3);
    assert_eq!(result["stdout"], "ran whoami\n");
    assert_eq!(result["terminal"], true);
    assert_eq!(*env.terminal_calls.lock().unwrap(), vec!["whoami"]);
    let entries = env.audit.list(&AuditQuery::default()).unwrap();
    assert_eq!(entries[0].action, AuditAction::Terminal);

    // 3. upload / download 拒绝且不新建连接
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let local = tmp.path().display().to_string();
    for args in [
        vec!["upload", "yubi", local.as_str(), "/tmp/a.txt"],
        vec!["download", "yubi", "/tmp/a.txt", local.as_str()],
    ] {
        let (code, err) = env.json(&args);
        assert_eq!(code, 1, "{args:?}: {err}");
        assert_eq!(err["error"], "bad_request");
        assert!(
            err["message"]
                .as_str()
                .unwrap()
                .contains("仅在已有终端中执行"),
            "{err}"
        );
    }

    // 4. 批量：--all --list 跳过 yubi；仅选 yubi 时报 bad_request
    let (code, resolved) = env.json(&["exec", "--all", "--list"]);
    assert_eq!(code, 0);
    assert_eq!(names_of(&resolved["hosts"]), ["plain"]);
    assert_eq!(names_of(&resolved["skipped"]), ["yubi"]);
    let (code, err) = env.json(&["exec", "-H", "yubi", "uptime"]);
    assert_eq!(code, 1);
    assert_eq!(err["error"], "bad_request");
    assert!(err["message"].as_str().unwrap().contains("yubi"), "{err}");

    // 5. MCP（stdio）：list_hosts 暴露 terminalOnly，run_command 不传 terminal 也自动走终端且标为 --- output ---
    let mut mcp = env.mcp("zh");
    mcp.initialize();
    let (error, _, structured) = mcp.call("list_hosts", json!({}));
    assert!(!error);
    let yubi = structured["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["name"] == "yubi")
        .unwrap();
    assert_eq!(yubi["terminalOnly"], true);

    let (error, text, _) = mcp.call(
        "run_command",
        json!({ "host": "yubi", "command": "hostname" }),
    );
    assert!(!error, "{text}");
    assert!(text.contains("--- output ---\nran hostname\n"), "{text}");
    let (error, _, structured) = mcp.call(
        "run_command_on_hosts",
        json!({ "hosts": ["yubi"], "command": "uptime" }),
    );
    assert!(error);
    assert_eq!(structured["error"], "bad_request");
}

// Windows 端到端全链路：termlet CLI 与 termlet mcp → CliService → TermRun → 真实 ConPTY Windows PowerShell
#[cfg(windows)]
#[test]
fn cli_and_mcp_real_powershell_terminal_e2e() {
    use termlet_core::localpty::{self, PtyLaunch};
    use termlet_core::model::Encoding;
    use termlet_core::termrun::{ShellKind, TermRun};
    use termlet_io::{GridSize, IoEvent};

    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    DataDir::at(&data_dir).prepare().unwrap();
    let db = Database::open_in_memory().unwrap();
    let vault = Vault::open(&db, Box::new(MemoryKeyStore::default())).unwrap();
    let store = Arc::new(Store::open(db, vault).unwrap());
    let audit = Arc::new(AuditLog::new(store.clone()).unwrap());
    store
        .update_local_settings(|s| s.cli.enabled = true)
        .unwrap();
    store
        .create(
            Host {
                name: "win-ps".into(),
                address: "127.0.0.1".into(),
                port: dead_port(),
                username: "admin".into(),
                cli: CliAccess {
                    allowed: true,
                    terminal_only: true,
                    credential: None,
                },
                ..Default::default()
            },
            None,
            Position::Last,
        )
        .unwrap();

    // 启动真实 Windows PowerShell ConPTY 会话
    let io = localpty::spawn(
        PtyLaunch {
            program: PathBuf::from("powershell.exe"),
            args: vec!["-NoLogo".into(), "-NoProfile".into()],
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
    .expect("启动 powershell.exe 失败");
    let pty_input = io.input.clone();
    let input_for_dsr = io.input.clone();
    let active_run: Arc<Mutex<Option<Arc<TermRun>>>> = Arc::default();
    let active_reader = active_run.clone();
    let (prompt_tx, prompt_rx) = mpsc::channel::<()>();
    let boot_log: Arc<Mutex<Vec<u8>>> = Arc::default();
    let boot_for_reader = boot_log.clone();
    let output_rx = io.output;
    let reader = std::thread::spawn(move || {
        let mut saw_prompt = false;
        let mut boot = Vec::new();
        let mut dsr_tail = Vec::new();
        while let Ok(ev) = output_rx.recv_blocking() {
            match ev {
                IoEvent::Output(bytes) => {
                    dsr_tail.extend_from_slice(&bytes);
                    // ConPTY 1.25 启动时会查询光标位置（DSR: ESC[6n）与设备属性（DA1: ESC[c），需及时应答
                    if dsr_tail.windows(4).any(|w| w == b"\x1b[6n") {
                        input_for_dsr.write(b"\x1b[1;1R");
                    }
                    if dsr_tail.windows(3).any(|w| w == b"\x1b[c") {
                        input_for_dsr.write(b"\x1b[?1;0c");
                    }
                    if dsr_tail.len() > 3 {
                        let drop_len = dsr_tail.len() - 3;
                        dsr_tail.drain(..drop_len);
                    }
                    if !saw_prompt {
                        boot.extend_from_slice(&bytes);
                        *boot_for_reader.lock().unwrap() = boot.clone();
                        let text = strip_conpty_vt(&boot);
                        if text.contains("PS ") && text.contains('>') {
                            saw_prompt = true;
                            let _ = prompt_tx.send(());
                        }
                    }
                    if let Some(run) = active_reader.lock().unwrap().as_ref() {
                        run.feed(&bytes);
                    }
                }
                IoEvent::Closed(_) => break,
            }
        }
    });
    prompt_rx
        .recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|e| {
            let raw = String::from_utf8_lossy(&boot_log.lock().unwrap()).into_owned();
            panic!("powershell.exe 未出现提示符 ({e:?})，收到：{raw:?}")
        });
    std::thread::sleep(Duration::from_millis(300));

    let config = CliConfig::new(DataDir::at(&data_dir), store.clone(), audit.clone());
    let (service, events) = CliService::start(config).unwrap();
    let input_for_events = pty_input.clone();
    let active_for_events = active_run.clone();
    let bridge = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut cached: Option<ShellKind> = Some(ShellKind::PowerShell);
        while let Ok(event) = events.recv_blocking() {
            if let CliEvent::RunInTerminal(request) = event {
                let run = TermRun::with_hint(request.limit, cached);
                *active_for_events.lock().unwrap() = Some(run.clone());
                let writer = input_for_events.clone();
                let canceled = request.canceled();
                let result = rt.block_on(run.execute(
                    move |bytes| {
                        writer.write(bytes);
                        true
                    },
                    &request.command,
                    Encoding::Utf8,
                    canceled,
                    std::future::pending(),
                ));
                *active_for_events.lock().unwrap() = None;
                if let Some(kind) = run.shell() {
                    cached = Some(kind);
                }
                request.respond(result);
            }
        }
    });

    let env = Env {
        _dir: dir,
        data_dir,
        app: PathBuf::new(),
        store,
        audit,
        service: Some(service),
        approve: Arc::new(Mutex::new(Approve::Absent)),
        held: Arc::default(),
        terminal_calls: Arc::default(),
    };

    // 1. CLI exec（不传 --terminal，靠 terminal_only 自动路由到 PowerShell 终端）：设置目录与环境变量
    let work = tempfile::tempdir().unwrap();
    let work_path = work.path().to_string_lossy().replace('\'', "''");
    let (code, res) = env.json(&[
        "exec",
        "win-ps",
        &format!("Set-Location '{work_path}'; $env:TERMLET_E2E_PS = 'from_cli'; Write-Output '你好 PowerShell'"),
    ]);
    assert_eq!(code, 0, "{res}");
    assert_eq!(res["terminal"], true);
    assert!(
        res["stdout"].as_str().unwrap().contains("你好 PowerShell"),
        "{res}"
    );

    // 2. MCP stdio run_command（同一 PowerShell 会话）：验证目录与环境变量已保留、退出码 9 透传、cmdlet 失败退出码 1
    let mut mcp = env.mcp("zh");
    mcp.initialize();
    let (error, text, _) = mcp.call(
        "run_command",
        json!({
            "host": "win-ps",
            "command": "Write-Output \"$((Get-Location).Path)|$($env:TERMLET_E2E_PS)\""
        }),
    );
    assert!(!error, "{text}");
    let leaf = work
        .path()
        .canonicalize()
        .unwrap_or_else(|_| work.path().to_path_buf())
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        text.contains("--- output ---") && text.contains(&leaf) && text.contains("|from_cli"),
        "{text}"
    );

    let (error, text, _) = mcp.call(
        "run_command",
        json!({
            "host": "win-ps",
            "command": "cmd /c \"exit 9\"",
            "terminal": true
        }),
    );
    assert!(!error, "{text}");
    assert!(text.contains("退出码 9"), "{text}");

    let (error, text, _) = mcp.call(
        "run_command",
        json!({
            "host": "win-ps",
            "command": "Get-Item 'C:\\nonexistent_termlet_mcp_e2e_12345'"
        }),
    );
    assert!(!error, "{text}");
    assert!(text.contains("退出码 1"), "{text}");

    drop(mcp);
    drop(env);
    pty_input.write(b"exit\r");
    pty_input.close();
    let _ = bridge.join();
    let _ = reader.join();
}

#[cfg(windows)]
fn strip_conpty_vt(raw: &[u8]) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == 0x1b && i + 1 < raw.len() {
            match raw[i + 1] {
                b'[' => {
                    let params_start = i + 2;
                    let mut j = params_start;
                    while j < raw.len() && !(0x40..=0x7e).contains(&raw[j]) {
                        j += 1;
                    }
                    if j < raw.len() {
                        match raw[j] {
                            b'C' => {
                                let n = std::str::from_utf8(&raw[params_start..j])
                                    .ok()
                                    .and_then(|s| s.parse::<usize>().ok())
                                    .unwrap_or(1)
                                    .min(64);
                                out.extend(std::iter::repeat_n(b' ', n));
                            }
                            b'H' | b'f' => out.push(b'\n'),
                            _ => {}
                        }
                        i = j + 1;
                        continue;
                    }
                    break;
                }
                b']' => {
                    let mut j = i + 2;
                    while j < raw.len() {
                        if raw[j] == 0x07 {
                            j += 1;
                            break;
                        }
                        if raw[j] == 0x1b && j + 1 < raw.len() && raw[j + 1] == b'\\' {
                            j += 2;
                            break;
                        }
                        j += 1;
                    }
                    i = j;
                    continue;
                }
                _ => {
                    i += 2;
                    continue;
                }
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
