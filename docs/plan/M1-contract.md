# M1 契约：运行时与工位

- 状态：冻结（2026-12-01）。M1 各会话的任务书都引用本文件；会话之间对接的东西只在这里定义
- 依据：`docs/design/0005-architecture-design.md`（设计）、`docs/plan/M-task-plan.md` §5（工作包）、五个验证项的报告（`docs/experiments/2026-12-01-s*.md`）
- 基线：M0 合并后的 `main`

发现本文有矛盾或漏洞时：停下来，在报告里指出，不要自行选一种解释。本文没有规定的内部实现细节由各会话自己决定，并在报告里说明。

---

## K1 代码布局与归属

| crate / 目录 | 内容 | 归谁 |
|---|---|---|
| `crates/sysemble-api`（新） | 命令行和运行时共用的类型：每个方法的请求与结果、错误码、信封、协议版本；导出 `spec/api/v1.json` 的小程序 | R（波次 1 定稿，之后改动要经主脑） |
| `crates/sysemble-runtime`（新） | 运行时内核。子目录：`server/`（套接字、分发）、`supervisor/`（工位监管、恢复、预算、会话、控制权）、`exec/`、`jobs/`、`oplog/`、`checkpoint/`、`runner/`、`diff/`、`doctor/`、`gc/`、`history/` | R；其中 `runner/`、`diff/` 归 V，`doctor/`、`gc/`、`history/` 归 K |
| `crates/sysemble-testhost`（新） | 不开窗口运行内核的可执行文件，只用于测试 | R |
| `crates/sysemble-guest`（新） | 在 guest 里运行的工具，一个可执行文件多个子命令：`freeze`、`diff`、`inspect`。目标是 arm64 Linux 的静态可执行文件 | V |
| `crates/sysemble-env` | 保留为库：镜像解析、密钥、状态文件、helper 启动、SSH 执行。锁的用法见 K5 | R |
| `crates/sysemble-cli` | 瘦客户端 | K |
| `engine/vm/macos/**` | helper | H |
| `engine/vm/image/**`、`engine/vm/guest/**` | 基础镜像与一次性引导 | A |
| `apps/desktop/**`、`engine/vm/bundle/**`、`skills/**` | App 外壳、打包、skill | T |
| `tools/e2e/**`、`tools/hooks/**`、`tests/**`、`.github/**` | 端到端脚本、钩子、CI | D |
| `docs/**`、`spec/api/v1.json` 的评审 | — | 主脑 |

同一时间一个子目录只有一个会话在写。git 只许只读命令（同 M0 契约 C1）。构建目录和缓存不留在仓库里；Rust 工具链在仓库旁的 `../.tools`。

新增依赖：`serde`、`serde_json`、`schemars`（0.8.x）、`sha2`、`libc` 可以直接用。**不用 `clap`**（2026-12-01 修订）：会话的沙箱写不了仓库旁的 cargo 缓存，下载不了缓存里没有的 crate；命令行的参数解析由 `sysemble-api` 的方法登记表驱动，自己写。确实需要缓存里没有的依赖时，停下来报告。不引入异步运行时。

**波次 1 之后的修订（2026-12-01）**：下文 K3、K4、K11 里标了“修订”的地方，来自 R 在实现骨架时指出的问题；字段名、默认值等契约没写明的细节，以 `crates/sysemble-api` 的类型和导出的 `spec/api/v1.json` 为准。

---

## K2 磁盘布局

根目录由环境变量 `SYSEMBLE_HOME` 决定，默认 `~/Library/Application Support/Sysemble`。测试一律设到 `/tmp` 下。M0 的 `SYSEMBLE_ENVS_DIR` 仍然可用于旧的直连路径，直到 K10 的迁移完成。

```
$SYSEMBLE_HOME/
  run/api.sock            套接字（目录 0700，文件 0600）
  run/app.lock            单实例锁
  images/<名字>-<版本>/    基础镜像
  workspaces/<名字>/
      workspace.json  state.json  ownership.json
      vm-disk.img  checkpoints/<编号>/{disk.img,meta.json}
      control/  ssh/  logs/
  runners/<编号>/          封闭检验机，用完即删
  jobs/<编号>/{job.json,log}
  oplog/<年-月>.jsonl
  keys/runtime_ed25519{,.pub}
  net/leases.json         地址分配表（K6）
```

`workspace.json`（运行时写）在 M0 的 `env.json` 基础上增加：`address`（K6）、`channels`（`repo`: rw|ro|none，`network`: on|off，`credentials`: none）、`session`（创建者）、`created_at`。`state.json` 由 helper 写，字段固定为：`state`、`pid`、`boot_id`、`ready`、`paused`、`stop_reason`、`shutdown_graceful`、`shutdown_ms`。`ownership.json`：`{"owner":"agent"|"user"|"agent_to_user","since":"…","session":"…"}`。

---

## K3 本机协议

- 每个请求一条连接；一行一个 JSON 对象；UTF-8。
- 请求：`{"v":1,"id":"…","method":"…","params":{…},"client":{"cli":"…","session":"…","agent":"…","cwd":"…","actor":"agent"}}`。
- **`client.actor`（修订）**：可省略，缺省为 `agent`。**运行时默认不信任套接字上自报的 `actor`**：不管请求里写什么，一律按 `agent` 处理。只有运行时以“信任调用方自报身份”的配置启动时（只有测试宿主的 `--trust-client-actor` 会这样做）才采用请求里的值。App 的界面在进程内直接调用内核，身份是 `user`，不经过套接字。这样 agent 没法通过套接字冒充用户去执行 `env.takeover`、`env.handback` 或绕过控制权。
- 应答：零到多条 `{"id":"…","event":"stdout"|"stderr"|"progress","data":"…"}`，然后恰好一条 `{"id":"…","result":{…}}` 或 `{"id":"…","error":{"code":"…","message":"…","retryable":bool,"next":"…"}}`。
- 运行时接受连接后用 `getpeereid` 核对对端用户号，不同则直接断开。
- 运行时还没恢复完清单时，对除 `hello` 以外的方法一律返回 `SYSEMBLE_NOT_READY`（可重试）。命令行遇到它每 100 毫秒重试，直到总时限（默认 15 秒）。
- `v` 不认识：`SYSEMBLE_VERSION_MISMATCH`，`next` 里写明双方的版本。
- 事件里的 `data` 是原始输出的片段，每条不超过 64 KiB。

错误码与退出码用 0005 §4.5 的表，另加一行：`SYSEMBLE_NOT_READY`，可重试，退出码 65。

命令行的 `--json` 输出是一个对象：成功 `{"ok":true,"data":…,"warnings":[…],"job":…}`，失败 `{"ok":false,"error":{…}}`。`SYSEMBLE_USER_IN_CONTROL` 时对象里只有 `ok` 和 `error`。流式方法在 `--json` 下不逐条打印事件，结束时把截断后的 `stdout`、`stderr` 放进 `data`。

---

## K4 方法表（M1）

以 `sysemble-api` 里的 Rust 类型为准；导出的 `spec/api/v1.json` 入库。CI 检查：重新导出的结果与入库的文件一致；命令行的命令树与方法表一一对应。

| 方法 | 命令行 | 要点 |
|---|---|---|
| `hello` | （内部） | 返回 `{protocol, app_version, ready}` |
| `env.up` | `env up [--name N] [--repo DIR] [--file env.yaml] [--cpus] [--memory-mb] [--repo-mode rw\|ro\|none] [--network on\|off] [--wait[=秒]]` | 幂等。不给 `--name` 时取仓库目录名规范化后的结果。默认 4 核、4096 MiB。耗时：返回任务号，`--wait` 时等到就绪 |
| `env.list` | `env list` | 每项：名字、状态、地址、控制权、创建者会话、内存 |
| `env.status` | `env status [N]` | M0 的字段加 K2 新增的 |
| `env.inspect` | `env inspect [N]` | 0005 §6.3 的固定结构 |
| `env.exec` | `env exec [N] [--timeout 秒] [--env K=V]… -- <argv…>` | 流式；命令行的退出码是远端的退出码；两路输出分开（K7） |
| `env.run` | `env run [N] <脚本文件\|->` | 分步标记行：`#@step <名字>`；结果按步给出退出码、截断输出、耗时；某步失败即停 |
| `env.checkpoint` | `env checkpoint [N] [--label L]` | 返回编号、耗时、父检查点 |
| `env.checkpoints` | `env checkpoint list [N]` | 树 |
| `env.restore` | `env restore [N] <编号>` | 会重启工位；输出里写明“内存状态不保留” |
| `env.reset` | `env reset [N]` | 回到创建时的状态 |
| `env.diff` | `env diff [N] [--from <编号>] [--full]` | K9；耗时：返回任务号。（修订：较早的检查点改用 `--from` 选项给出，不再是位置参数） |
| `env.down` | `env down [N]` | 幂等 |
| `env.rm` | `env rm [N]` | 只对已停止或失败的；否则先停 |
| `env.finish` | `env finish [--keep N]…` | 关掉本会话创建的、不在 `--keep` 里的工位；返回各自的处理结果 |
| `env.takeover` / `env.handback` | （App 界面；测试宿主也暴露） | 调用方的 `actor` 必须是 `user` |
| `job.list` / `job.status` / `job.logs` / `job.wait` / `job.cancel` | `job …` | `wait` 超时不取消；`logs` 有 `--tail` |
| `history.query` | `history [--env N] [--method M] [--since T] [--limit K]` | 扫操作记录 |
| `history.verify` | `history verify` | 核对整条链；报告第一处断点 |
| `gc` | `gc [--dry-run]` | 0005 §11.3 |
| `doctor` | `doctor` | 本地部分不经过运行时；运行时在的话再问它要另一半 |
| （本地） | `version`、`skill`、`validate`、`plan` | 不经过运行时 |

`[N]` 省略时：当前会话只有一个工位就用它；否则报 `SYSEMBLE_INVALID_ARGUMENT` 并列出候选。

**只读方法（修订）**：登记表里给每个方法标 `read_only`。只读方法是：`hello`、`env.list`、`env.status`、`env.inspect`、`env.checkpoints`、`job.list`、`job.status`、`job.logs`、`job.wait`、`history.query`、`history.verify`、`doctor`。这一个集合同时决定两件事：控制权不拦它们；操作记录不记它们（K11）。

控制权：工位的 `owner` 是 `user` 或 `agent_to_user` 时，来自 `agent` 的非只读请求一律 `SYSEMBLE_USER_IN_CONTROL`。`env.takeover`、`env.handback` 是两个独立的方法，调用方不是 `user` 时同样返回这个错误码。以任务号为参数的非只读方法（`job.cancel`）要按“任务属于哪个工位”做同样的检查，由工位监管在第二波补上。

`--wait` 是命令行的行为：拿到任务号后由命令行调用 `job.wait`，运行时的参数里没有 `wait`。`env.restore`、`env.reset`、`env.checkpoint`、`env.down` 是同步方法（几秒到十秒），命令行对它们不设方法级的超时。

---

## K5 运行时与 helper

运行时是唯一启动 helper 的一方。M0 那套“每个环境一把文件锁”在运行时路径里不再使用：同一个工位上的操作由运行时内部按工位串行化；整个运行时由 `run/app.lock` 保证单实例。

helper `serve` 新增：

| 参数 / 行为 | 约定 |
|---|---|
| `--control-stdin` | 标准输入是控制通道。每行一个 JSON：`{"cmd":"pause"}`、`{"cmd":"resume"}`、`{"cmd":"stop"}`、`{"cmd":"status"}`。每条命令在标准输出回一行：`{"ok":true,"cmd":"…","ms":N,"state":"…","paused":bool}` 或 `{"ok":false,"cmd":"…","error":"…"}`。读到结束标志：若处于暂停先恢复，请求 guest 正常关机，等 `--shutdown-timeout` 秒，超时强制停止，写 `state.json`，以 0 退出。不带这个参数时行为与 M0 相同 |
| `--shutdown-timeout <秒>` | 默认 10 |
| `--extra-disk <路径>[:ro]` | 可重复；按给出的顺序成为 guest 里的第二、第三……块盘 |
| `--mode env\|runner` | 默认 `env`。`runner` 在 `env` 的内核命令行之外再追加一个记号 `sysemble.runner=1`（`sysemble.mode=env` 保留，复用同一个一次性引导；引导脚本看到 `sysemble.runner=1` 时按 K9 加出站规则） |
| `--no-repo` | 不共享仓库目录，并在内核命令行追加记号 `sysemble.norepo=1`（修订）。一次性引导看到 `sysemble.norepo=1` 或 `sysemble.runner=1` 时跳过 `/work`，不等待 |
| `--memory-mb` 等 | 不变 |

`state.json` 的 `paused` 随暂停和恢复更新。helper 启动、就绪、停止时各写一次。

验收指标（H 的测试要量）：父进程退出后 2 秒内 helper 退出且 guest 走了正常关机；暂停加恢复各在 100 毫秒内返回。

**按 H 的实现定下的细节（2026-12-01，M1-2 审阅后）**——运行时一侧（R）按这些写，真实格式以 `engine/vm/macos/README.md` 的 “Control channel” 一节为准：

- 带 `--control-stdin` 时，标准输出是逐行的 JSON：每行恰好一个对象，且恰好带 `cmd`（命令的应答）或 `event`（生命周期事件）之一。事件有两种：`{"event":"ready",…}`（M0 就绪对象的全部字段）和 `{"event":"teardown","reason":"…","graceful":bool,"ms":N,"state":"stopped","paused":false}`（最终的 `state.json` 写完之后恰好一行）。给人看的日志全部走标准错误。
- 应答里的 `state` 是 helper 的生命周期状态（`starting`、`running`、`stopped`，与 `state.json` 的 `state` 相同）；暂停只体现在 `paused`，`state.json` 在暂停期间保持 `state=running, paused=true`。`status` 的应答多一个 `ready`。
- `stop_reason` 的取值：`stdin-eof`、`stop-command`、`sigterm`、`sigint`；失败时为 `null`，原因在 `error`。
- 收尾一旦开始（`stop`、结束标志、信号），之后到达的命令不再应答。运行时发出 `stop` 或关闭标准输入之后只等 `teardown` 事件或进程退出，不再发命令。
- `state.json` 除 K2 的八个字段外，暂时保留 M0 的 `guest_ip`、`ssh_port`、`serial_log`、`started_at`、`error`（`sysemble-env` 的直连路径还在读）；第三波删掉直连路径时再清理。
- `--shutdown-timeout` 必须是正整数；`--repo` 与 `--no-repo` 互斥；额外的盘只接受普通文件，结尾的 `:ro` 表示只读。
- helper 被强杀时 `state.json` 会停在 `state=running` 加一个已经不存在的 `pid`：运行时据此判定“异常退出”（K2 的 `boot_id` 用来区分重启前后的同一个进程号）。
- 实测（M4，0.3.0 镜像）：暂停往返约 15 毫秒，恢复约 13 毫秒；父进程正常退出或被强杀后 helper 约 0.8 秒内退出且 guest 正常关机；guest 不响应时在 `--shutdown-timeout` 加 1 秒内强制停止。

---

## K6 地址

多台虚拟机并存时不能靠 guest 自己向宿主要地址（M0 真机验证和 S6 都遇到了冲突）。

- 运行时维护 `net/leases.json`：工位或检验机的标识 → 地址。地址从 `192.168.64.200`–`192.168.64.249` 里取（实际网段以宿主网桥为准，取它的 .200–.249）。分配前先探测该地址是否有主机应答，有就跳过。
- 启动前，运行时在控制目录里写文件 `net`，三行：`address=<地址>/24`、`gateway=<网关>`、`dns=<网关>`。
- 一次性引导（A）：`net` 存在且合法时，用静态配置（systemd-networkd），不发起地址请求；不存在时行为与 M0 相同。`ip.txt` 照常写。`net` 不合法时写 `failed`。
- 运行时连接时一律核对主机公钥（控制目录里的 `host_ed25519.pub`），对不上按 `SYSEMBLE_GUEST_UNREACHABLE` 处理，不连。

---

## K7 执行

- 运行时为每个工位保持一条 SSH 主连接，后续命令复用。
- **不分配终端**，两路输出分开。M0 为了“断连即终止”用了终端，代价是两路合流；M1 换成下面的做法：远端命令放进自己的进程组，旁边起一个只读标准输入的看门狗；连接断开或运行时主动关闭标准输入时，看门狗向进程组发 TERM，5 秒后发 KILL。因此 `env.exec` 不转发标准输入。超时由运行时计时，到点关闭标准输入。
- 验收：M0 端到端的 E10、E11 两项在新做法下仍然通过，并且新增一项“标准输出和标准错误分别到达各自的流”。
- 环境变量名沿用 M0 的校验。
- M0 独立验收的遗留（`docs/acceptance/P2-a.md` 非阻塞问题第 3 条）：guest 在 `/work` 里新建的文件，宿主上属主正确但属组不是用户的主组。R 在做 `exec` 时查明原因；能在运行时或引导里修就修并加一条真机检查，修不了就把现象和原因写进报告。
- 工位每次开机就绪后、每次从暂停恢复后，运行时给 guest 对一次时（`sudo date -u -s @<秒>`）。
- 有命令在执行或任务在运行时，运行时持有“不要休眠”的系统断言。

---

## K8 后台任务与检查点

**任务。** 编号 `j` 加 10 位小写字母数字。在工位里执行的任务用临时的系统服务单元承载：单元名 `sysemble-job-<编号>`，输出写到 guest 的 `/var/tmp/sysemble-jobs/<编号>.{out,err}`，结束码由单元的结果得到。运行时重启后按单元名重新取状态。`job.cancel` 停止单元。任务日志每路保留头 256 KiB 和尾 1 MiB。宿主侧的任务（克隆、差异的编排）重启后标为 `interrupted`。

`env.exec` 不是任务，随连接结束；需要脱离连接的长命令，命令行提供 `env exec --detach`，它创建任务并返回任务号。

**检查点。** 流程按 0005 §6.4：guest 里运行一次性的 `sysemble-guest freeze --thaw-after-ms 3000`（冻结根文件系统，打印一行 `frozen`，到时自己解冻并退出；收到标准输入的结束标志也立刻解冻）→ 运行时读到 `frozen` → helper `pause` → 克隆磁盘 → helper `resume` → 关闭它的标准输入让它解冻 → 对时。任何一步失败都要保证：虚拟机已恢复、文件系统已解冻、半成品目录已删除。

`meta.json`：`{"id":"c3","label":"…","parent":"c2"|null,"created_at":"…","base":{"ref":"…","disk_sha256":"…"},"clean":true,"ms":{"freeze":N,"pause":N,"clone":N,"total":N}}`。编号 `c` 加递增整数。验收：总耗时中位数不超过 0.5 秒；用检查点另起一台，文件系统检查干净。

`env.reset`：删除 `vm-disk.img`，从基础镜像重新克隆；保留 `workspace.json`（名字、地址、网卡地址、通道）；主机密钥会变，运行时相应更新。检查点保留。

工具的投送：运行时在工位或检验机每次开机后的第一次使用前，把 `sysemble-guest` 拷到 guest 的 `/run/sysemble-tools/`，按摘要判断是否需要重拷。`sysemble-guest` 的构建产物约定放在 `target/guest/aarch64/sysemble-guest`；怎么交叉构建由 V 决定并写成 `tools/build-guest.sh`（D 的目录，V 可以写这一个文件）。

---

## K9 封闭检验机与差异

**检验机。** 用 helper 的 `--mode runner --no-repo` 起，磁盘是基础镜像的克隆，放在 `runners/<编号>/`。只有运行时的密钥（`keys/runtime_ed25519`）被写进它的 `authorized_keys`。用完销毁并删除目录。运行时重启时发现残留的检验机目录一律删除。

一次性引导在 `runner` 模式下（A）：照常建用户、起 sshd；另外加一条出站规则——除本网段之外的出站一律丢弃。验收：检验机里访问外网失败，宿主经 SSH 连它成功。

M1 里检验机只用于差异。接口在 `runner/` 里定为：起一台（可带若干只读的额外的盘）→ 在里面执行命令并取回输出 → 销毁。

**差异。** `env.diff` 的步骤：没有给编号时先做一个临时检查点 → 起检验机，把“较早的检查点”和“较晚的检查点”两块盘只读接入 → 投送 `sysemble-guest` → `sysemble-guest diff --old <设备> --new <设备> --json`（它自己以只读、不回放日志的方式挂载）→ 取回结果 → 销毁检验机 → 临时检查点删除。

`sysemble-guest diff` 以 S9 的原型（`engine/vm/spikes/s9-diff/`）为起点重写成产品代码，要求：

- 输出结构：`{"files":{"added":[…],"removed":[…],"modified":[…]},"packages":{"manager":"dpkg"|"apk"|null,"installed":[…],"removed":[…],"changed":[…]},"services":{"manager":…,"enabled":[…],"disabled":[…]},"accounts":{"users_added":[…],…},"skipped":[…说明…],"stats":{…}}`。
- 比较大小、修改时间、状态变更时间、权限、属主、类型、符号链接目标；有出入的才算摘要。`--full` 时全量算摘要。
- 属于软件包的文件变化折叠进 `packages`。
- 默认排除表是一个数据文件，随工具发布；`--exclude-file` 可替换。
- 认不出的包管理器或服务管理器：对应字段为 `null`，并在 `skipped` 里说明。
- 命令行的文本输出不超过 60 行，超出的写明省略了多少项；`--json` 给全量。

验收（M1 的独立验收会重做）：在工位里装一个包、改一个配置文件、启用一个服务之后，`env diff` 恰好报出这三处；“什么都没做”时报空；差异的计算部分不超过 1 秒，`env diff` 端到端不超过 15 秒（主要是起检验机的时间）。

---

## K10 命令行的迁移与 App

- `sysemble env up/status/down` 改为经运行时。`env up --file env.yaml` 继续接受 M0 的 `env.yaml`。**分两步迁移（修订）**：第二波里命令行先加上客户端和全部新命令，`env up/status/down` 暂时仍走 M0 的直连实现，保证推送前钩子的端到端脚本一直可用；第三波在 `tools/e2e/runtime_real.sh` 真机通过之后，把这三条切到运行时，删除直连实现和 `tools/e2e/env_real.sh`，钩子改跑新脚本。直连实现不留开关。
- 命令行连不上套接字时：在 `SYSEMBLE_APP` 指定的路径（默认 `/Applications/Sysemble.app`，其次是命令行自身所在的 App 包）上执行后台拉起，然后按 K3 等待。环境变量 `SYSEMBLE_NO_AUTOSTART=1` 时不拉起，直接报 `SYSEMBLE_APP_NOT_RUNNING`。测试用 `SYSEMBLE_HOME` 指向临时目录并自己启动测试宿主。
- App（T）：把 `sysemble-runtime` 装进 Tauri 进程；启动参数 `--background` 不创建窗口；关窗常驻菜单栏；自己的菜单把退出快捷键接到自己的处理函数，有运行中的工位或任务时先确认；最小窗口列出工位、状态、控制权，提供接管、交还、停止。App 包内含命令行、helper、`sysemble-guest`、基础镜像（或首次启动时安装到 `images/`）；启动时在 `~/.local/bin/sysemble` 放链接、按 0004 §15 第 2 条的规则安装入口 skill。
- 入口 skill 的内容固定为一句话加一条命令：运行 `sysemble skill` 并照做。`sysemble skill` 的输出首行 `sysemble skill v<版本>`，末行 `<!-- sysemble-skill-end -->`。

---

## K11 操作记录

`oplog/<年-月>.jsonl`，每个非只读的请求一行（只读方法的集合见 K4；修订）。`seq` 跨文件全局递增。`history.query` 和 `history.verify` 的实现放在 `oplog/` 里，归 R。

```json
{"seq":1,"ts":"2026-12-01T00:00:00.000Z","session":"…","actor":"agent"|"user"|"system","method":"…","target":"…","params_sha256":"…","summary":"…","result":"ok"|"<错误码>","duration_ms":0,"job":null,"prev":"<上一行的 hash，首行为 64 个 0>","hash":"<本行去掉 hash 字段后、键按字典序、无多余空白的 JSON 的 sha256>"}
```

`summary` 是不含敏感内容的一句话（例如 `exec: make test`，命令行超过 200 字符截断）；不记命令的输出。跨月时新文件的首行 `prev` 接上月末行的 `hash`。写入要在请求返回之前落盘。`history.verify` 逐行重算。

---

## K12 测试的分层

| 层 | 用什么 | 进 CI |
|---|---|---|
| 单元 | 各 crate 自己的测试；helper 和 SSH 用替身 | 是 |
| 协议与内核 | `sysemble-testhost` 加一个假的 helper（一个按 K5 说话的脚本）和假的 SSH 执行端；覆盖 K3、K4 每个方法至少一条成功一条失败 | 是 |
| 真机 | `tools/e2e/runtime_real.sh`：经测试宿主走真实的 helper 和虚拟机；检查项编号 `R01` 起，覆盖任务计划 §5.3 的验收 2–9 | 否；挂推送前钩子 |
| App | 能自动化的部分经套接字；菜单栏图标、无窗口闪现等列成人眼确认清单 | 否 |

每个会话的报告都要有“验收条目 → 测试名”的对照表。

---

## K13 报告的写法（2026-12-01 起）

会话的完整报告写进仓库里的 `target/reports/<任务编号>.md`（`target/` 不入库），直接回复只留十几行：结论、验收通过与否的计数、需要主脑决定的事项、报告文件的路径。

---

## K14 第二波审阅后的定案（2026-12-01）

与前文冲突时以本节为准。

**磁盘。** 工位的磁盘文件名用 helper 的命名 `vm-disk.img`，不再有 `disk.img` 这个名字，也不要用符号链接凑（克隆遇到符号链接容易克隆错对象）。检查点目录里仍叫 `disk.img`。

**默认值只在运行时一处。** 命令行**不发送**用户没有给出的参数；登记表里的 `default` 只用于帮助文本。`env.up` 的 `cpus`、`memory_mb`、`repo_mode`、`network` 在接口里是可选的，取值顺序：命令行显式给出 > `env.yaml` > 内置默认（4、4096、rw、on）。`name` 由运行时从 `repo`（没给就用 `client.cwd`）的目录名规范化得到。

**位置参数的绑定。** 一条命令的位置参数里，必填的从右往左绑定，可选的 `[N]` 从左往右绑定：`env run build.sh` 是脚本，`env run dev build.sh` 是工位加脚本，`env restore c1`、`env restore dev c1` 同理。除 `[N]` 之外不再有第二个可选的位置参数。帮助里的用法行照这个规则写。

**命令行的 `--json` 信封。** 成功：`{"ok":true,"data":…,"warnings":[…],"job":…}`。失败：`{"ok":false,"error":{…}}`，另外允许两个可选字段：`job`（`--wait` 超时时放任务号）和 `data`（仅 `doctor`：逐项检查结果）。硬停（`SYSEMBLE_USER_IN_CONTROL`）时只有 `ok` 和 `error`，没有任何别的字段。`ok` 与退出码永远一致：`ok:true` 当且仅当退出码为 0（`env exec` 例外：命令送达即 `ok:true`，退出码是远端的）。

- `doctor` 有检查项没过：`ok:false`，错误码 `SYSEMBLE_HOST_UNSUPPORTED`（退出 71），`error.message` 列出没过的项，`data` 里是全部检查项。
- `SYSEMBLE_NOT_READY` 重试到时限后，最终仍报 `SYSEMBLE_NOT_READY`（65）。命令行自己拉起了 App 而它在时限内没有就绪，报 `SYSEMBLE_APP_NOT_RUNNING`。
- `SYSEMBLE_APP` 指向不存在的路径：直接报错，不回退到别的位置。
- `env exec --json`：`data` 里是 `exit_code`、`duration_ms`、`stdout`、`stderr`、`stdout_dropped_bytes`、`stderr_dropped_bytes`；每路保留**最后** 256 KiB（出错信息通常在末尾；与 `env.run` 每步的截断方式一致），在字符边界截断。
- 硬停的文本输出逐字固定为三行，写到标准错误，标准输出为空：

  ```
  error: SYSEMBLE_USER_IN_CONTROL
  用户正在控制这个工位，不要重试、不要绕行。
  等用户明确说继续。
  ```

- `skill --json` 保留（`data.guide` 是原文）。请求超过协议的单行上限时命令行在发送前就报 64。
- `retryable` 只由错误码决定；运行时与命令行都不另行计算。

**断网的工位（`--network off`）。** helper 增加 `--egress on|off`（默认 `on`）；`off` 时在内核命令行追加 `sysemble.egress=off`，一次性引导看到它就加与验证机相同的出站丢弃规则（验证机模式自带这条规则，不需要再给这个参数）。运行时在工位的 `network` 为 `off` 时给 helper 传 `--egress off`。helper 与镜像一侧在第三波补上；在此之前真机上 `--network off` 不可用，测试用的假 helper 要接受并记录这个参数。

**地址探测。** 判断候选地址是否有主机应答：`ping` 一次（1 秒超时）或 22 端口能连上，任一成立就认为已被占用。

**执行。** `env.exec` 不给 `--timeout` 就没有时限。`env.run` 每步输出保留最后 256 KiB。`job.logs --tail N` 的单位是每路最后 N 行。地址用尽报 `SYSEMBLE_BUDGET_EXCEEDED`。`env.inspect` 的必需项缺失报 `SYSEMBLE_INTERNAL`，可选的列表缺失按空列表。工位内任务的 `target` 写工位名，任务号在 `job` 字段。

**主机公钥。** 首次就绪时把 guest 的主机公钥记进 `workspace.json`（`host_public_key`），之后控制目录里的公钥与记录不符即 `SYSEMBLE_GUEST_UNREACHABLE`。`env.reset`、`env.restore` 之后主机公钥会变，由运行时在这两个操作里更新记录。

**`env.up` 的幂等分支**必须先确认 helper 还活着（进程在、`boot_id` 相符、控制通道的 `status` 有应答）；不在了就把记录改成已停止，再按正常流程启动。

**宿主侧任务的取消。** 宿主侧任务（`env.up`、差异的编排）带取消标记：`job.cancel` 置位后，编排在下一个步骤边界停下并做清理（已经起来的 helper 要停掉、租约按规则处理），最终状态 `cancelled`。

**`sysemble-guest` 的位置。** 运行时按这个顺序找投送用的二进制：配置项（测试宿主用环境变量 `SYSEMBLE_GUEST_TOOL`）> App 包的资源目录 > 仓库里的 `target/guest/aarch64/sysemble-guest`（开发时）。找不到时，需要它的方法（检查点、差异）报 `SYSEMBLE_INTERNAL`，消息写明缺什么、怎么构建。

**测试不许靠固定的等待。** “等某件事发生”一律写成带上限的轮询（上限给足，例如 20 秒），不要写成“睡固定的几秒再断言”——并行负载下后者会偶发失败（第二波里 `behavior_14_exec_timeout_kills_the_group` 和测试宿主的一条验收各失败过一次）。

---

## K15 第三波审阅后的定案（2026-12-01）

与前文冲突时以本节为准。

**基础镜像的位置（修订 K2 的实现）。** 镜像引用 `sysemble-vm:0.4.0` 对应目录 `$SYSEMBLE_HOME/images/sysemble-vm-0.4.0/`（名字、连字符、版本）。运行时自己完成这个映射，查找顺序：配置里显式给出的镜像目录（测试宿主的环境变量、开发时的 `SYSEMBLE_VM_IMAGE_DIR`）> `$SYSEMBLE_HOME/images/<名字>-<版本>/` > App 包的资源目录 > 仓库里的 `engine/vm/image/build/`（仅当它的清单 `ref` 与请求一致）。宿主（App、测试宿主）不再各自用符号链接凑目录结构。

**监管器对外的只读接口**（给 `doctor`、`gc`、App 用；名字固定，R 实现，使用方不要再各自复制逻辑）：

- `Supervisor::settings() -> SupervisorSettings`：helper 路径、默认镜像引用、预算上限（数量、内存）。
- `Supervisor::resolve_image(reference: Option<&str>)`：按上面的顺序解析镜像，返回目录与清单，或带原因的错误。
- `Supervisor::guest_tool_path() -> Option<PathBuf>`：按 K14 的顺序。
- `Supervisor::workspace_busy(name) -> bool`：这个工位此刻是否被某个操作占着。
- `Supervisor::remove_stale_leases(names) -> usize`：经内存里的租约表删除并落盘（`gc` 不直接改 `net/leases.json`）。

**`RuntimeHandle::shutdown()`** 是阻塞且幂等的：同时调用的第二方等到第一次停止完成才返回。

**`doctor`。** “宿主网络”一项：读不到虚拟机网段（macOS 上没有虚拟机在跑时那个网桥本来就不存在）算通过，说明里写会用的默认网段。原则：一台刚装好、还没起过工位的机器上 `doctor` 必须全部通过。`probe` 报告的 `supported` 必须是 `true`。

**`gc`。** `GcKind` 增加 `lease`、`temp`、`workspace_dir`、`socket`，不再都归到 `artifact`。任务日志的保留期是运行时的配置项（默认 30 天），环境变量 `SYSEMBLE_JOB_RETENTION_DAYS` 覆盖。“正在创建”的判据维持 K 的做法（有进行中的 `env.up` 任务，或目录创建不足 60 秒）。

**命令行拉起 App。** `version` 是本地命令，不拉起 App（自动拉起只发生在需要运行时的命令上）。命令行自己的环境里设了 `SYSEMBLE_HOME` 时，拉起命令是 `open -g -a <App> --env SYSEMBLE_HOME=<值> --args --background`；没设就不带 `--env`。不传递别的变量。

**App。** 第一次启动时把包内的基础镜像安装到 `$SYSEMBLE_HOME/images/<名字>-<版本>/`（校验摘要）；安装位置与各组件的查找都以 `SYSEMBLE_HOME` 为根，不再有只认 `HOME` 的旧路径；开发与测试用的环境变量只保留一套（与测试宿主同名的那套），旧名字删掉。M1 的包内自带镜像；经网络下载、签名、公证是 M4。

**缺 `sysemble-guest` 时** `env.up` 正常，检查点与差异报错并写明缺什么——符合预期。

---

## K16 第一次真机集成（M1-15）之后的定案（2026-12-01）

与前文冲突时以本节为准。来源：`target/reports/M1-15.md` 的问题清单。

**SSH 主连接的套接字路径。** 不放在工位目录里（默认根目录下必然超过 Unix 套接字 104 字节的上限，而且 ssh 建立时还会在后面加约 17 个字符的临时后缀）。放在 `/tmp/sysemble-<用户编号>/` 下，文件名是工位标识的 8 位摘要；这个目录由运行时创建为 0700，使用前核对：是目录不是链接、属主是自己、权限是 0700，不符就拒绝使用并报错。整条路径不超过 60 个字符。

**客户端断开。** 运行时必须主动察觉连接断开（对端关闭或挂断），不能依赖“写事件失败”——没有输出的命令永远不会写。察觉后：停掉远端进程组、释放工位的占用。同样适用于所有流式或长时间的同步方法。

**`sysemble-guest` 的投送位置（修订 K8、K14）。** Debian 的 `/run` 以 `noexec` 挂载。运行时在投送前执行等价于“`/run/sysemble-tools` 不是挂载点时，在其上挂一个允许执行的小 tmpfs（16 MiB，0755）”的步骤，再拷入并核对摘要，最后以 `--version` 试运行一次确认可执行。不依赖镜像。

**控制权检查在解析目标之后。** 任何以工位为目标的非只读方法，省略工位名时先按 K4 的规则解析出目标，再做控制权检查。不允许存在“省略选择器就绕过接管”的路径。对所有方法做一次审计。

**后台任务。**
- 日志路径、单元名都从同一份任务记录里取，不各自拼接。
- 命令型任务（`env exec --detach`）的结束码必须是命令真实的退出码；单元不要在读到结果之前被回收。
- 任务的终态：`succeeded`（退出码 0）、`failed`（命令退出码非 0，或工具自身出错——后者带结构化的 `error`）、`cancelled`、`interrupted`（后两者也带 `error`，错误码用新增的 `SYSEMBLE_CANCELLED`，消息里区分“被取消”与“因运行时重启或恢复、重置而中断”）。
- 命令行的 `job wait` 与 `--wait`（K14 的“`ok` 与退出码一致”在这里的具体化）：命令型任务正常结束（不论退出码）→ `ok:true`，`data` 里有 `exit_code`，进程退出码就是它（与 `env exec` 相同）；其余情况任务不是 `succeeded` → `ok:false`，输出任务记录里的 `error`，退出码按错误码。`env up --wait` 起不来必须是非 0。

**状态要反映 helper 的死活。** `env.status`、`env.list` 返回前对声称在运行的工位做一次存活确认（进程在、`boot_id` 相符）；不在了就把记录改成 `failed`、原因写明“helper 意外退出”，再返回。这是只读方法对记录做的唯一一种修正。

**只读的仓库共享。** helper 增加 `--repo-ro`（与 `--repo` 连用）：共享以只读方式提供，由宿主一侧强制，guest 里写入失败。运行时在 `repo_mode` 为 `ro` 时传它。

**地址的复用。** 分配改为轮转：从上次分配的下一个地址开始找空闲的，而不是每次从 `.200` 找起（刚释放的地址在宿主的邻居缓存里还指向旧网卡地址，立刻复用会连不上）；游标记在 `net/leases.json` 里。就绪等待里对“SSH 连不上”做带上限的重试。镜像一侧在配置静态地址后主动广播一次自己的地址（下一版镜像）。

**`/work` 里新建文件的属组**：宿主上新文件的属组继承所在目录的属组（macOS 的规则），不是 guest 进程的组。这是预期行为，不是缺陷；测试的期望值改为“属主是宿主用户、属组等于仓库目录的属组”。此前记录的“属组不对”问题就此关闭。

**`env exec` 的输出**：不带 `--json` 时两路输出完整、原样、不截断（5 MiB 也一样）；`--json` 时每路保留最后 256 KiB。两种都要有真机检查。

**出网规则（下一版镜像，与 helper 的 `--egress off` 一起）。** `sysemble.egress=off`：除宿主（网关地址）之外的出站一律丢弃，DNS 一并挡掉。验证机（`sysemble.runner=1`）更严：出站只放行到宿主的已建立连接的回包，入站只收来自宿主地址的 SSH；同一网桥上的其他虚拟机连不到它，它也连不到别的虚拟机。

**输出里的非 UTF-8 字节（K16 补充，07:40）。** 现状是运行时把输出有损地转成字符串，非法字节在到达命令行之前就被替换了。改为：

- 流式事件 `stdout`、`stderr`：每条事件恰好带 `data`（这一块是合法 UTF-8 时，字符串）或 `data_b64`（否则，原始字节的标准 base64，带填充）之一。运行时不把一个多字节字符拆到两条 `data` 里：块尾不完整的 UTF-8 序列（至多 3 个字节）留到下一块；流结束时剩下的不完整字节用 `data_b64` 发出。
- 结果里的输出字段（`env.run` 每步的 `stdout`/`stderr`、`job.logs` 的两路、命令行 `env exec --json` 的两路）：`stdout`/`stderr` 仍是字符串（非法字节按替换字符呈现）；只有当原始内容不是合法 UTF-8 时，另带 `stdout_b64`/`stderr_b64`（截断后的那一段原始字节）。
- 命令行不带 `--json` 时把原始字节原样写出（`data` 按字节、`data_b64` 解码后）。
- base64 的编解码各自手写（不引入新的 crate），两侧各有往返测试，并用同一组固定样例互相核对。

**连接的半关闭。** 客户端在收到结果之前不得关闭自己的写端；运行时把“对端关闭（含只关写端）”一律当作客户端断开。测试用的小工具（脚本、`nc`）要遵守这一条。

**任务结果的分辨（R 的设计，认可）。** `exit_code` 有值 → 命令型任务的命令已经跑完（`state` 为 `succeeded` 或 `failed`，后者附带的 `error` 只是说明）；`exit_code` 为空且 `error` 非空 → 工具出错、被取消或被中断。`SYSEMBLE_CANCELLED` 的退出码是 77。

### K16 补充（2026-12-01 10:02 UTC）：冻结互斥

真机查明：`env diff` 的临时快照与 `env checkpoint` 并发冻结同一文件系统，第二次 FIFREEZE 得到 EBUSY（报告 `target/reports/M1-9-freeze.md`）。约定：

- 任何会冻结工位文件系统的操作（正式检查点、差异的临时快照）必须持有监管器的工位保留；冻结、克隆、解冻全部在保留内完成，随后立刻释放（差异起验证机、比较都在保留之外）。
- 监管器公开 `Supervisor::reserve_workspace(&self, env: &str, wait: Duration) -> Result<Reservation, ApiError>`：在 `wait` 内有界轮询取得保留，超时返回 `SYSEMBLE_BUSY`（消息里写明占用它的操作种类）。`env.checkpoint` 与差异的临时快照都用 `wait = 3 秒`——短暂的内部快照不应让紧随其后的请求失败；`env.restore`、`env.reset`、`env.down`、`env.rm` 维持原有的立即 `SYSEMBLE_BUSY`。
- 执行端启动冻结工具时保留标准错误；工具在打印 `frozen` 前退出时，错误消息带上退出码与标准错误的末尾（不超过 512 字节）。guest 工具不做“已冻结时重试”。

### K16 补充（2026-12-01 10:19 UTC）：取消只影响被取消的命令

取消、超时、客户端断开只清理那一条命令的进程组，不得关闭工位的 SSH 主连接（会切断同一工位上无关的命令）。做法：包装脚本把用户命令的进程组号记到运行时生成的执行编号文件（`/run/sysemble-exec/<id>.pgid`），清理时经主连接另开短会话对该进程组 TERM →（有界等待 ≤2 秒）→ KILL；标准输入结束的看门狗保留为第二道保障。用户命令自己 `setsid` 逃出进程组属于已知限制。

### K16 补充（2026-12-01 15:02 UTC）：同一工位上的命令可以并行

真机重跑（`target/reports/M1-15d.md`）暴露：`env.exec` 持有整工位的独占保留，第二条并行命令立刻 `SYSEMBLE_BUSY`。agent 并行发起工具调用是常态，这不可接受。约定把工位保留分成两类：

- **共享**：`env.exec`、`env.run`、`inspect`（以及其他只在 guest 里跑命令、不改变工位盘与生命周期的操作）。同一工位可同时持有多份共享保留，上限 8（留出 SSH 主连接的会话余量）；超过上限返回 `SYSEMBLE_BUSY`，消息写明“并行命令数已达上限 8”。
- **独占**：`env.checkpoint`、差异的临时快照（两者等待最多 3 秒）、`env.restore`、`env.reset`、`env.down`、`env.rm`、`env.up`（后五者立即返回）。有任何共享或独占保留在时取不到独占保留，返回 `SYSEMBLE_BUSY`，消息写明占用方的种类与数量；有独占保留在时取不到共享保留。
- 第 117 行“按工位串行化”据此收窄为：改变工位盘或生命周期的操作彼此串行，并与正在运行的命令互斥；命令之间不互斥。
- 一条命令的取消、超时、断开只影响它自己（见上一条补充）。

执行记录目录 `/run/sysemble-exec` 由运行时以 root 创建（与 `/run/sysemble-tools` 同一步，每次开机/恢复后幂等地做；执行前若不存在则补建），权限 1733（粘滞、任何用户可建不可列），包装脚本以执行用户写入自己的记录；清理时以**运行该命令的用户身份**发信号。命令的标准错误里不得出现包装脚本自己的任何输出。

SSH 选项里的路径（`UserKnownHostsFile`、`ControlPath`、`IdentityFile` 等）必须能承受空格与其他特殊字符：按 OpenSSH 配置语法加双引号并转义，或改用不含特殊字符的短路径。

### K16 补充（2026-12-01 15:24 UTC）：接管不被运行中的命令挡住

`env.takeover` 与 `env.handback` 只与独占操作互斥（进行中则立即 `SYSEMBLE_BUSY`），与正在运行的命令不互斥，也不计入并行上限。接管成功时已在运行的命令与后台作业继续跑完；接管之后新发起的非只读命令照常硬停。所有权检查与取得共享保留之间不得有让新命令在接管生效后溜进去的窗口。`env.finish` 遇到有命令在跑的工位：该工位记为跳过并写明原因，其余工位照常处理。

### K10 补充（2026-12-02 00:58 UTC）：切换的九项决定

依据命令行会话的核对（`target/reports/M1-K10-plan.md`）：

1. **先补检查再删旧脚本。** `tools/e2e/env_real.sh` 的 17 项里只有 2 项被 `runtime_real.sh` 完整覆盖。先在 `runtime_real.sh` 补齐其余 15 项（登录目录四行、uid/gid 映射、双向属主、免密 sudo、guest 无常驻 sysemble 进程、guest 无编译工具链、示例脚本、停机后磁盘保留与 inode 不变、就绪期间 SIGINT、镜像摘要守卫、控制目录地址在网桥子网内、sshd 的 persourcepenalties、`env up --file env.yaml`、status 的字段断言），真机通过后才删除 `env_real.sh`。
2. **`env up` 不再有 `--image-dir`。** 镜像只按 K15 的顺序解析。
3. **保留两个开发覆盖变量**：`SYSEMBLE_VM_IMAGE_DIR`（K15 原文）与 `SYSEMBLE_VM_HELPER`（与之对称）。两者只在运行时的解析处各读一次；命令行与 `doctor` 不自己读，一律用运行时解析出的结果；`doctor` 在覆盖生效时注明“正在使用开发覆盖”。此前把它们列为“旧名”是主脑的笔误，以本条为准。
4. **删除**：`SYSEMBLE_ENV_VIA_RUNTIME`、`SYSEMBLE_ENVS_DIR`、`SYSEMBLE_ENGINE_VM_ROOT`，不留兼容。
5. `validate`、`plan`、`stages` 继续是本地命令；`legacy.rs` 改名为 `spec_commands.rs`，只留这三条。
6. 退出码一律按 API：找不到 68、参数错误 64、超时 70；`env status` 查到已停止的工位是查询成功（退出 0）。
7. `sysemble-env` 瘦身而不删除：保留 `envfile`、`image`、`network`、`keys`、`launcher`、`process`、`error`；删除 `manager`、`state`、`exec` 与 `examples/ssh_exec.rs`。
8. 历史文档（`docs/acceptance/P2-a.md`、`docs/plan/P1-e4-*`、`docs/plan/P2-env-*`、`docs/reviews/*`）只在开头加一行“历史记录：其中的直连命令与环境变量已被 M1 的运行时取代”，不逐句改写。`README.md`、`docs/HANDOVER.md`、`examples/env-basic/README.md` 与帮助文字按现状改写。
9. 不因删除测试而丢覆盖：核对报告 §2.2 标了“补”的每一行，都要在同一批改动里补上运行时路径的测试。

### K10 补充（2026-12-02 01:55 UTC）：镜像变更守卫与等待中断

**镜像变更守卫（M0 的 E15，运行时路径上缺失，必须补）。** 工位的盘在创建时从基础镜像克隆，之后每次启动仍用镜像目录里的内核与 initrd。若同一个镜像引用解析到的内容变了（清单里的 `disk.sha256` 与工位记录的 `image.disk_sha256` 不同），`env up` 一个**已存在**的工位必须在启动 helper 之前拒绝：错误码 `SYSEMBLE_INVALID_ARGUMENT`（64，与“配置变更被拒”同类），消息写明工位创建时的摘要、现在的摘要，以及两条出路——`sysemble env reset <名字>`（用现在的镜像重建它的盘）或 `sysemble env rm <名字>`。不启动 helper，不改工位状态。`env reset` 是出路，本身不受此守卫限制（它会把记录更新为新摘要）。新建工位不做整盘哈希（成本过高）；镜像安装时的校验由安装方负责。

**`--wait` 被 Ctrl-C 打断只是停止等待。** 命令行以 130 退出；宿主作业不因等待方断开而取消，继续运行到终态（成功，或带原因的失败）。作业进行期间对同一工位的独占操作（如 `env down`）返回 `SYSEMBLE_BUSY`，消息写明占用它的作业编号与“可用 `sysemble job cancel <编号>` 取消”。非 JSON 模式下，`--wait` 开始等待时在标准错误输出一行：作业编号，以及“Ctrl-C 只停止等待，作业会继续”。

### K16 补充（2026-12-02 04:04 UTC）：只读状态查询总能回答

`env.status` 与 `env.list` 只读查询在 helper 暂时无响应时仍返回成功：返回记录中最近的状态，并在结果的可选 `warnings` 数组（`env.list` 为结果级、空时省略）说明“helper 暂时无响应，状态来自最近一次记录”；不得把工位改成 failed、不得丢弃 helper 句柄。只有 helper 进程确实退出或控制通道确实关闭时才转 failed。会改变工位的操作（`env.exec`、幂等 `env.up` 等）遇到同样的暂时无响应仍返回可重试的 `SYSEMBLE_BUSY`。启动流程里，helper 句柄的登记与“记录写成 ready”对状态查询原子可见。
