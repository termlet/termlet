---
name: termlet
description: Run commands and upload/download files on servers the user has saved in Termlet, via the `termlet` CLI, instead of calling ssh/scp/sftp directly. Use when the user asks to run something on a remote host, check a server, or transfer files to/from a server. 在用户已保存在 termlet 中的服务器上执行命令、上传下载文件时使用，替代直接调用 ssh/scp。
---

# termlet CLI

termlet 是用户的 SSH 客户端。用户已在 termlet 中保存了服务器及其凭据，`termlet` 命令行工具让你通过这些已保存的主机执行命令、传输文件，**凭据始终留在 termlet 内，你看不到也不需要密码**。

需要操作远程服务器时，优先使用 `termlet`，不要直接调用 `ssh`、`scp`、`sftp`。

## 命令

```bash
termlet ls                                  # 列出允许 CLI 访问的主机
termlet ls -q web                           # 按关键词筛选（名称、地址、标签等）
termlet exec <主机> "<命令>"                 # 执行一条远程命令
termlet exec <主机> --stdin                  # 从标准输入读取命令
termlet exec --terminal <主机> "<命令>"      # 在用户已在 Termlet 中打开的这台主机的终端里执行
termlet upload <主机> <本地文件> <远程路径>    # 上传单个文件
termlet download <主机> <远程文件> <本地路径>  # 下载单个文件
termlet exec -g <分组> "<命令>"               # 在一批主机上执行同一条命令（见下文“批量执行”）
termlet exec <主机> --script <本地脚本>         # 把本机脚本交给远程的 shell 执行，不落在服务器上
termlet help                                # 完整用法
```

`<主机>` 可以是 `termlet ls` 返回的 `id`，也可以是主机名称（`name`）。先运行 `termlet ls` 确认可用主机，不要猜测。

示例：

```bash
termlet ls
termlet exec web-1 "uptime"
termlet exec web-1 "cd /var/log && tail -n 100 nginx/error.log"
termlet upload web-1 ./dist/app.tar.gz /tmp/
termlet download web-1 /var/log/nginx/access.log .
```

## 输出格式

标准输出被管道或程序捕获时（你调用时通常就是这种情况），输出 **JSON**；在终端中直接运行时输出可读文本。JSON 字段名与错误码固定为英文。

`termlet ls`（若主机设为“仅在已有终端中执行”，多一个 `"terminalOnly": true`）：

```json
[{"id": "h_1a2b", "name": "web-1", "host": "10.0.0.5", "port": 22, "username": "deploy", "protocol": "SSH"}]
```

`termlet exec`：

```json
{"exitCode": 0, "stdout": "...", "stderr": "...", "truncated": false, "durationMs": 182}
```

`termlet upload` / `termlet download`（`local`、`remote` 是实际写入的完整路径；`protocol` 是 `sftp`，服务器没有 SFTP 时为 `scp`，结果相同）：

```json
{"local": "D:\\work\\app.tar.gz", "remote": "/tmp/app.tar.gz", "bytes": 1048576, "durationMs": 930, "protocol": "sftp"}
```

出错时（退出码非 0，且不是远程命令自身的退出码）：

```json
{"error": "host_not_found", "message": "..."}
```

`error` 是稳定的错误码，可据此判断；`message` 是给人看的说明（跟随系统语言，命中的规则、路径等也在其中），仅供排查。常见错误码：`cli_disabled`、`app_not_running`、`host_not_found`、`command_blocked`、`command_denied`、`app_locked`、`hostkey_unknown`、`proxy_command_unconfirmed`、`auth_failed`、`auth_interaction_required`、`credential_missing`、`path_not_found`、`permission_denied`、`connect_failed`、`vault_locked`、`terminal_not_open`、`terminal_busy`。

## 退出码

| 退出码 | 含义 |
|---|---|
| 0 | 成功 |
| 1 | 用法错误（参数不对、本地文件不存在等） |
| 2 | 主机不存在（用户没有允许 AI 工具与脚本使用的主机也是这样） |
| 4 | 命令命中危险命令规则：被拦截（`command_blocked`），或在 Termlet 中未获批准（`command_denied`，用户拒绝或等待超时） |
| 5 | 连接或执行失败（网络、认证、指纹、SFTP 等） |
| 6 | Termlet 已锁定（应用锁 `app_locked`，或凭据保险库 `vault_locked`），需要用户在 Termlet 中解锁 |
| 7 | 外部 CLI 已关闭（`cli_disabled`），或 Termlet 没有运行且用户不允许自动启动（`app_not_running`），需要用户在 Termlet 中开启或先打开 Termlet |
| 8 | 批量执行中有主机没有成功（失败、连不上、超时、取消），各台的结果在输出中 |
| 其他 | `exec` 连接成功后，透传远程命令自身的退出码 |

注意：`exec` 的远程命令自身也可能返回 1~7，此时以 JSON 中是否有 `exitCode` 字段（成功执行）还是 `error` 字段（termlet 自身出错）来区分。

## 使用要点

### 每次执行都是无状态的

每次 `termlet exec` 都新建一个连接，执行完即关闭。`cd`、`export`、`source` 等对后续调用**不保留**。需要在同一上下文中执行多步时，用 `&&` 串联在一条命令里：

```bash
termlet exec web-1 "cd /srv/app && git pull && make build"
termlet exec web-1 "export NODE_ENV=production && cd /srv/app && npm run migrate"
```

### 在已打开的终端中执行（`--terminal`）

经堡垒机（JumpServer 等）或 YubiKey 等硬件密钥登录的服务器，往往不适合新建连接（普通 `exec` 每次都新建连接），或者需要的环境只在用户已登录的那个终端里（`sudo -i` 之后、`kubectl exec` 进入的容器等）。这时加 `--terminal`（或用户已将该主机设为“仅在已有终端中执行”，`termlet ls` 中带 `"terminalOnly": true`，此时普通 `termlet exec` 也会自动走这里，绝不新建连接），命令会写进用户在 Termlet 中**已打开**的这台主机的终端（最新打开的那个）执行，用户看得见：

```bash
termlet exec --terminal web-1 "kubectl get pods -n prod"
```

- 与普通 `exec` 不同，命令**继承终端的状态**：在终端的当前目录、当前用户与已导出的环境变量下执行；POSIX shell 中命令在子进程运行（其中的 `cd`、`export` 不改变终端本身），PowerShell 中在当前会话点源执行（目录切换、环境变量与会话变量会保留）。
- 同时支持 **POSIX shell**（bash、sh、zsh 等）与 **PowerShell**（Windows PowerShell 5.1 与 PowerShell 7+）；标准错误并入标准输出（JSON 中 `stderr` 为空，带 `"terminal": true`）。
- 设为 `"terminalOnly": true` 的主机不支持批量执行（会被跳过）与 CLI 传文件（`upload` / `download` 返回 `bad_request`）。
- 终端正在运行程序或全屏程序（`vim`、`top`）时返回 `terminal_busy`；没有打开的终端时返回 `terminal_not_open`。不要替用户打开或关闭程序，请用户回到 shell 提示符后重试。
- 用户为这台主机选择了“使用单独的凭据”（服务器上的低权限账号）时不能使用 `--terminal`，返回 `bad_request`（退出码 1）：终端以用户本人的身份运行，会绕过这道权限限制。去掉 `--terminal` 改用普通 `exec`；普通 `exec` 也不行时，请用户自己在终端中执行。
- 除非主机标了 `"terminalOnly": true`、用户明确要求、或普通 `exec` 连不上（堡垒机），能用普通 `exec` 时优先用它，不打扰用户的终端。

### 输出上限 1MB

stdout、stderr 各最多返回 1MB，超出部分被截断，JSON 中 `truncated` 为 `true`。查看大文件或长日志时先自行过滤：`tail -n 200`、`grep`、`head`、`wc -l` 等。

### 长时间运行的任务

单次 `exec` 会等待命令结束才返回，不要直接运行耗时很长或不会退出的命令（例如 `tail -f`、前台启动服务）。应交给 `nohup` 或 `tmux` 托管，再分次轮询结果：

```bash
termlet exec web-1 "cd /srv/app && nohup ./build.sh > /tmp/build.log 2>&1 & echo started"
termlet exec web-1 "tail -n 50 /tmp/build.log"

termlet exec web-1 "tmux new-session -d -s build 'cd /srv/app && ./build.sh > /tmp/build.log 2>&1'"
termlet exec web-1 "tmux has-session -t build 2>/dev/null && echo running || echo done"
```

### 危险命令会被拦截

Termlet 内置并允许用户自定义危险命令规则（例如 `rm -rf /`、`mkfs`、`shutdown` 等）。多行脚本（包括 `--stdin`）的每一行，以及 `;`、`&&`、`|`、`if … then`、`do`、`{ … }`、`!`、`case` 分支（`stop) …`）之后的每条命令都会检查，`sudo`、`timeout 5` 等前缀之后也一样。检查按行进行、不解析 shell 语法：多行引号字符串或 heredoc 正文中位于行首的词同样算作命令（例如提交说明的某一行以 `reboot` 开头），引号或注释中 `;`、`&&` 之后的词也一样（例如 `echo 'a; reboot'`），会被误拦；这时同样不要改写命令，向用户说明情况，请用户批准或自己执行。命中规则时：

- 用户开着 Termlet 时，Termlet 会弹窗请用户批准，命令会等待最多 60 秒；批准后正常执行，拒绝或超时返回退出码 **4**（错误码 `command_denied`）。
- Termlet 没有打开窗口、等待期间窗口都被关闭，或用户设置为直接拦截时，命令不会执行，返回退出码 **4**（错误码 `command_blocked`）。
- 等待批准期间 Termlet 被锁定时立即返回退出码 **6**（错误码 `app_locked`），命令不会执行。

`message` 中是命中的规则。

**不要尝试改写、编码或拆分命令来绕过拦截。** 应向用户说明要执行的命令和原因，请用户自己在终端中手动执行。规则可在 Termlet 设置中的「AI 与自动化」中查看。所有 CLI 调用都会记入审计日志。

### 引号与 `--stdin`

命令作为一个参数传入，整体用引号包住。命令里包含引号、`$`、反引号等，本地 shell 转义变得复杂时，改用 `--stdin` 从标准输入传入命令，避免本地 shell 先展开：

```bash
termlet exec web-1 --stdin <<'EOF'
awk -F: '$3 >= 1000 {print $1}' /etc/passwd
echo "home is $HOME"
EOF
```

注意 heredoc 定界符要加引号（`<<'EOF'`），否则 `$HOME` 会在本地被展开。标准输入最多 1MB，超出时报错（退出码 1）且不会执行；更大的脚本先用 `termlet upload` 传到服务器再执行。

### 批量执行

同一条命令要在多台主机上执行时，不要逐台调用 `termlet exec`，把 `<主机>` 换成选主机的选项，一次执行完：

```bash
termlet exec -g web --list                     # 先看会选中哪些主机
termlet exec -g web "systemctl is-active nginx" # 分组（含子分组，同名分组写路径 生产/web）
termlet exec -t prod -g web "df -h /"          # 标签与分组取交集
termlet exec -H web-1,web-2 --timeout 30 "uptime"
termlet exec --all -x db-1 "uname -r"          # 全部允许的主机，排除 db-1
termlet upload -g web ./app.conf /etc/app/     # 批量上传；批量下载时本地路径是目录，每台一个子目录
```

- 同时最多 10 台（`-j` 可改，最多 64）；`--timeout <秒>` 给每台命令限时（不含连接），`--max-fail <数量>` 失败达到台数后不再开始新的主机。
- JSON 输出：`{"batch": "...", "hosts": [...], "summary": {...}}`。`hosts` 中每台有 `id`、`name`、`status`，执行的还有 `exitCode`、`stdout`、`stderr`，没成功的有 `error`（错误码与单台相同）。`status` 是 `ok`、`failed`（执行了但退出码不是 0，或连上后出错）、`unreachable`（没连上、没登录）、`timeout`、`canceled`、`skipped`（没执行：达到 `--max-fail` 或已取消）之一。
- 有主机没成功时退出码是 **8**；全部成功是 0。远程命令自身的退出码在各台的 `exitCode` 中。
- 命中危险命令规则时整批只请用户批准一次；只选允许 AI 工具与脚本使用的 SSH 主机。

### 本机脚本（`--script`）与输入文件（`--input`）

多行的脚本放在本机时，用 `--script` 交给远程的 shell（按首行的 `#!` 选 bash、sh 等，没有时用 sh），`--` 之后是脚本的参数；脚本经标准输入传过去，不留在服务器上：

```bash
termlet exec web-1 --script ./check.sh -- --verbose
termlet exec -g web --script ./check.sh         # 批量也能用
termlet exec web-1 --input ./nginx.conf "sudo tee /etc/nginx/nginx.conf > /dev/null"
```

`--input <文件>` 把本机文件原样作为远程命令的标准输入（其他解释器也用它：`--input x.py "python3 -"`）。两者都只收 UTF-8 文本，与 `--stdin` 一样最多 1MB；`--script` 的脚本同样按危险命令规则检查，`--input` 的文件是数据、不检查。

### 文件传输

- V1 只支持**单个文件**。需要传目录时先打包：远程 `tar czf /tmp/x.tar.gz dir` 后下载，或本地打包后上传再远程解压。
- 语义与 scp 相同：上传时远程路径是已存在的目录（或以 `/` 结尾）则放入该目录，否则作为目标文件名；下载时本地路径是 `.` 或已存在的目录则放入该目录，否则作为目标文件名。**已存在的同名文件会被覆盖。**
- 本地路径可以是相对路径，按当前目录解析。

### 在 WSL 中

WSL 中没有 `termlet` 命令时用 `termlet.exe`（Windows 上的同一个程序，命令、输出与退出码相同），上文的 `termlet` 都换成 `termlet.exe`。本机路径（上传、下载、`--script`、`--input`）：

- 相对路径与 `/mnt/c/...` 可以直接写；
- WSL 中的绝对路径（`/home/...`、`/tmp/...`）在当前目录也在 WSL 中时可以直接写；当前目录在 `/mnt/...` 下时写成 `"$(wslpath -w /home/...)"`，否则报用法错误（退出码 1）；
- 结果中的 `local` 是 Windows 的写法（`\\wsl.localhost\<发行版>\...`、`C:\...`）。

## 常见问题

| 错误码 | 原因与处理 |
|---|---|
| `cli_disabled`（7） | 用户没有开启外部 CLI（默认关闭）。请用户在 Termlet 设置中的「AI 与自动化」中勾选"允许 AI 工具与脚本访问"，不要尝试其他方式连接 |
| `app_not_running`（7） | Termlet 没有运行，且用户设置了不自动启动。请用户先打开 Termlet，不要尝试自己启动它或用其他方式连接 |
| `host_not_found`（2） | 主机名写错，或用户没有允许 AI 工具与脚本使用这台主机（两种情况的结果相同）。运行 `termlet ls` 查看可用主机；要用的主机不在其中时，请用户在 Termlet 中编辑主机，勾选"允许 AI 工具与脚本使用这台主机"，不要尝试其他方式连接 |
| `command_blocked`（4） | 命中危险命令规则。不要绕过，请用户在终端中手动执行 |
| `hostkey_unknown`（5） | 首次连接该主机需要确认指纹，CLI 无法弹窗。请用户先在 Termlet 桌面端连接一次并确认指纹 |
| `proxy_command_unconfirmed`（5） | 主机经代理命令（ProxyCommand）连接，这条命令还没有在这台电脑上确认过，CLI 不能替用户允许执行本机程序。请用户先在 Termlet 桌面端连接一次该主机并允许 |
| `hostkey_mismatch`（5） | 主机指纹与记录不一致，可能存在中间人攻击。停止操作并告知用户 |
| `auth_interaction_required`（5） | 服务器要求验证码等交互认证，CLI 无法完成。请用户在 Termlet 桌面端中操作 |
| `auth_failed` / `credential_missing`（5） | 凭据错误或缺失。请用户在 Termlet 中编辑主机凭据 |
| `vault_locked`（6） | Termlet 凭据已锁定。请用户打开 Termlet 输入主密码 |
| `terminal_not_open`（5） | 使用了 `--terminal`，但这台主机没有在 Termlet 中打开的终端。请用户先在 Termlet 中打开 |
| `terminal_busy`（5） | 使用了 `--terminal`，但终端正在运行程序。请用户回到 shell 提示符后重试 |

`termlet ls` 返回空列表时，说明用户还没有为任何主机开启 CLI 访问，请用户在 termlet 中开启。
