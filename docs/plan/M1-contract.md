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

新增依赖：`clap`（派生）、`serde`、`serde_json`、`schemars`、`sha2` 可以直接用；其他依赖要在报告里说明理由。不引入异步运行时。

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
      disk.img  checkpoints/<编号>/{disk.img,meta.json}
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
- 请求：`{"v":1,"id":"…","method":"…","params":{…},"client":{"cli":"…","session":"…","agent":"…","cwd":"…"}}`。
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
| `env.diff` | `env diff [N] [<编号>] [--full]` | K9；耗时：返回任务号 |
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

控制权：工位的 `owner` 是 `user` 时，除 `env.list`、`env.status`、`job.*` 的只读方法、`history.*` 之外，来自 `actor: agent` 的请求一律 `SYSEMBLE_USER_IN_CONTROL`。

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
| `--no-repo` | 不共享仓库目录 |
| `--memory-mb` 等 | 不变 |

`state.json` 的 `paused` 随暂停和恢复更新。helper 启动、就绪、停止时各写一次。

验收指标（H 的测试要量）：父进程退出后 2 秒内 helper 退出且 guest 走了正常关机；暂停加恢复各在 100 毫秒内返回。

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
- 工位每次开机就绪后、每次从暂停恢复后，运行时给 guest 对一次时（`sudo date -u -s @<秒>`）。
- 有命令在执行或任务在运行时，运行时持有“不要休眠”的系统断言。

---

## K8 后台任务与检查点

**任务。** 编号 `j` 加 10 位小写字母数字。在工位里执行的任务用临时的系统服务单元承载：单元名 `sysemble-job-<编号>`，输出写到 guest 的 `/var/tmp/sysemble-jobs/<编号>.{out,err}`，结束码由单元的结果得到。运行时重启后按单元名重新取状态。`job.cancel` 停止单元。任务日志每路保留头 256 KiB 和尾 1 MiB。宿主侧的任务（克隆、差异的编排）重启后标为 `interrupted`。

`env.exec` 不是任务，随连接结束；需要脱离连接的长命令，命令行提供 `env exec --detach`，它创建任务并返回任务号。

**检查点。** 流程按 0005 §6.4：guest 里运行一次性的 `sysemble-guest freeze --thaw-after-ms 3000`（冻结根文件系统，打印一行 `frozen`，到时自己解冻并退出；收到标准输入的结束标志也立刻解冻）→ 运行时读到 `frozen` → helper `pause` → 克隆磁盘 → helper `resume` → 关闭它的标准输入让它解冻 → 对时。任何一步失败都要保证：虚拟机已恢复、文件系统已解冻、半成品目录已删除。

`meta.json`：`{"id":"c3","label":"…","parent":"c2"|null,"created_at":"…","base":{"ref":"…","disk_sha256":"…"},"clean":true,"ms":{"freeze":N,"pause":N,"clone":N,"total":N}}`。编号 `c` 加递增整数。验收：总耗时中位数不超过 0.5 秒；用检查点另起一台，文件系统检查干净。

`env.reset`：删除 `disk.img`，从基础镜像重新克隆；保留 `workspace.json`（名字、地址、网卡地址、通道）；主机密钥会变，运行时相应更新。检查点保留。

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

- `sysemble env up/status/down` 改为经运行时。M0 的直连路径整体移除（不保留开关）。`env up --file env.yaml` 继续接受 M0 的 `env.yaml`。
- 命令行连不上套接字时：在 `SYSEMBLE_APP` 指定的路径（默认 `/Applications/Sysemble.app`，其次是命令行自身所在的 App 包）上执行后台拉起，然后按 K3 等待。环境变量 `SYSEMBLE_NO_AUTOSTART=1` 时不拉起，直接报 `SYSEMBLE_APP_NOT_RUNNING`。测试用 `SYSEMBLE_HOME` 指向临时目录并自己启动测试宿主。
- App（T）：把 `sysemble-runtime` 装进 Tauri 进程；启动参数 `--background` 不创建窗口；关窗常驻菜单栏；自己的菜单把退出快捷键接到自己的处理函数，有运行中的工位或任务时先确认；最小窗口列出工位、状态、控制权，提供接管、交还、停止。App 包内含命令行、helper、`sysemble-guest`、基础镜像（或首次启动时安装到 `images/`）；启动时在 `~/.local/bin/sysemble` 放链接、按 0004 §15 第 2 条的规则安装入口 skill。
- 入口 skill 的内容固定为一句话加一条命令：运行 `sysemble skill` 并照做。`sysemble skill` 的输出首行 `sysemble skill v<版本>`，末行 `<!-- sysemble-skill-end -->`。

---

## K11 操作记录

`oplog/<年-月>.jsonl`，每个请求一行（`hello` 和 `job.status`、`job.logs`、`env.list`、`env.status` 这类只读轮询不记）：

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
