# M2 契约：检验台

- 状态：**已冻结**（2026-12-03）。经五轮独立复核（`docs/acceptance/A-m2-contract.md`，第五轮结论“可以冻结”）；用户同日授权主脑在确认没有问题后判定冻结。含用户同日确认的“agent 自己看帧”与取帧的裁剪、放大。冻结之后要改本文，须写明改哪一条、为什么，并重新经独立复核；仍标为待验证的事项（S15、三项性能目标）按各自条目里写明的退路处理，不算改契约。**修订 1（2026-12-04，已经独立复核：`docs/acceptance/A-m2a-api-types.md` 第三轮，“可以生效”）**：S18 的结果落定，并补上写类型时发现的几处没写明的规定，逐条见文末 L16
- 依据：`docs/design/0005-architecture-design.md`（2026-12-03 修订）、`docs/design/0006-nodes-stages-and-review.md`（定稿）、`docs/plan/M-task-plan-v2.md` 阶段 C、三项验证的记录（`docs/experiments/2026-12-03-*.md`）、`docs/plan/M1-contract.md`（M1 的规定在 M2 继续有效，除非本文明说改动）
- 基线：`main` 的 `3e7f3a0`
- 编号：本文的条目以 L 开头，M1 契约的条目以 K 开头

发现本文有矛盾或漏洞时：停下来，在报告里指出，不要自行选一种解释。本文没有规定的内部实现细节由各会话自己决定，并在报告里说明。

---

## L1 范围

M2 交付一件事：**把一个镜像启动起来、看它、操作它、按检验定义判定它，并留下证据：agent 不能经工具改它，绕过工具直接改文件会被发现。** agent 与运行时是同一个系统用户，直接改文件拦不住（0005 §12.2）；更强的锚点在 M4。

| 做 | 不做（以及去向） |
|---|---|
| `qemu` 后端的被测机，一次一台 | `vz`、`android` 后端（M5 之前再定，0005 §7.1） |
| 画面文字的第 1、2、5 级来源（串口、文本缓冲区、识别） | 第 3、4 级来源（S16、S17 验证之后另行决定） |
| 键盘与文字的注入 | 鼠标（没有可以验证它的图形目标，随图形界面的工作一起做） |
| 启动阶段的判定 | 多台被测机、虚拟网络、端口可达的断言、链路故障、磁盘写满等（M3） |
| 检验执行器与三值判定 | 矩阵（M3） |
| 封闭判定、证据、进链 | 确认、评审、待确认队列、对比页（M4） |
| 重复执行与断电 | 受保护的基线（M4） |
| 进出被测机、被测机的检查点与差异 | 图形登录界面与桌面上的识别保证（没有测过，0005 §7.3） |
| 节点与来源（0006 的 M2 部分）、只读的树与摘要 | 任务页以外的界面改动 |

---

## L2 代码布局与归属

| 位置 | 内容 | 设计与核心代码 | 实现 |
|---|---|---|---|
| `crates/sysemble-api` | 本文新增的方法、类型、错误码；`spec/api/v1.json` 重新导出 | 主脑 | — |
| `crates/sysemble-runtime/src/target/` | 被测机的管理：定义的校验、状态机、驱动接口 | 主脑（接口与状态机） | 会话 |
| `crates/sysemble-runtime/src/eyes/` | 帧的去重、文本缓冲区的解码、模式判断、识别器接口、给 agent 的文本格式 | 主脑 | 会话（识别的调用） |
| `crates/sysemble-runtime/src/stages/` | 启动阶段的判定 | 主脑 | 会话（迁移规则） |
| `crates/sysemble-runtime/src/check/` | 检验定义的解析与执行、三值判定 | 主脑 | 会话（测试） |
| `crates/sysemble-runtime/src/evidence/` | 证据目录、清单、摘要、进链 | 主脑 | 会话（测试） |
| `crates/sysemble-runtime/src/nodes/` | 节点字段、来源指针、保留规则、树与摘要（0006） | 主脑 | 会话（测试） |
| `crates/sysemble-guest` | 新增子命令 `target`：在虚拟机里起模拟器、管覆盖层、连管理接口、截屏、读文本缓冲区、发按键、读串口、杀进程 | 主脑定命令行与输出 | 会话 |
| `engine/vm/macos` | helper 新增子命令 `recognize`（S8 的原型移入） | — | 会话 |
| `engine/vm/image`、`engine/vm/guest` | 基础镜像加入模拟器与固件（L3） | — | 会话 |
| `engine/rules/boot/` | 启动阶段的规则数据（L7） | 主脑定格式 | 会话 |
| `tools/e2e`、`tests`、`.github` | 真机套件的 M2 段、CI | — | 会话 |

同一时间一个子目录只有一个会话在写。会话只许只读的 git 命令；提交与推送只由专门的会话按主脑给的命令清单执行。M1 的 K1（依赖、构建目录）与 K13（报告写法）照旧。

**模拟器在哪里跑、由谁驱动。** 模拟器跑在一台虚拟机里：自测时是工位，判定时是封闭检验机。宿主上的运行时经 SSH 调用投送进去的 `sysemble-guest target …`，由它在虚拟机里完成全部与模拟器打交道的事，再把串口日志、帧、文本缓冲区取回宿主。两处用的是同一份驱动代码（0005 §8）。`sysemble-guest` 同时要能编译成 x86_64 Linux 的可执行文件，供 CI 直接起模拟器做集成测试。

---

## L3 基础镜像

基础镜像升到 `sysemble-vm:0.5.0`，在 0.4.1 之上只加：`qemu-system-x86`、`qemu-system-arm`、`qemu-utils`、x86_64 与 arm64 的 UEFI 固件包。封闭检验机默认不能出网（K9），所以这些必须在镜像里，不能用时现装。

- 加入之后的镜像体积、包数量、工位启动时间要量出来写进报告；启动时间比 0.4.1 慢 1 秒以上要说明原因。
- 模拟器的版本写进证据（L10）。
- 镜像变了，M1 的真机套件要全部重跑通过。

---

## L4 被测机定义（`target/v1`）

```yaml
apiVersion: sysemble.dev/target/v1
image: out/disk.img          # 必填。磁盘镜像（raw 或 qcow2）或 iso；路径相对于工位的 /work
arch: x86_64                 # 必填。x86_64 | aarch64
firmware: uefi               # uefi | bios；aarch64 只能是 uefi。默认 uefi
cpus: 2                      # 默认 2
memory_mb: 2048              # 默认 2048
display: true                # 默认 true；false 时没有画面，也没有模拟键盘
disks:                       # 额外的盘，按顺序接在主盘后面。默认没有
  - {size_gb: 8}                           # 一块空盘（给安装器用）
  - {image: out/seed.iso, readonly: true}  # 一份只读接入的现成镜像（例如首次启动的配置盘）
boot_timeout_s: 300          # 整个启动的上限，默认 300（L7）
access:                      # 可选；serial 与 ssh 只能写一种
  ssh: {user: dev, password: "…", port: 22}     # port 默认 22；password 与 key 二选一
  # ssh: {user: dev, key: keys/id_ed25519}      # key：私钥文件的路径，相对于工位的 /work
  # serial: {user: root, password: "…"}
```

- 启动一律在主盘镜像之上加一层覆盖，原始镜像不被写入（0005 §7.2）。`disks` 里的现成镜像只能只读接入。
- `image` 是 iso 时从光驱启动。
- 校验不过返回 `SYSEMBLE_INVALID_ARGUMENT`，消息指出是哪个字段。`memory_mb` 超过所在虚拟机内存减 512 时同样拒绝，并给出两个数；“所在虚拟机”自测时是工位，判定时是检验机（它的内存按 L8 随被测机取，所以判定时这一条总是满足）。板级机型、多网卡、多台不在 `target/v1` 里。
- 被测机的网络是模拟器自带的用户态网络，只为 `access.ssh` 做一条端口转发；别的端口在 M2 里从外面够不到。
- **取值范围**（修订 1）：`cpus` 1 到 8；`memory_mb` 不小于 128；`boot_timeout_s` 1 到 3600；空盘的 `size_gb` 1 到 1024；`access.ssh.port` 1 到 65535。`access.serial.password` 可以是空的（没有口令的账号）。
- **路径**（修订 1）：本文里凡是指向工位里的文件的路径——这里的 `image`、`disks` 里的 `image`、`access.ssh.key`，L5 各方法的 `--file`、`--src`、`--dst`，L9 检验定义里的 `target` 与 `copy` 的 `src`、`dst`——一律相对于工位的 `/work`，写绝对路径或带 `..` 的都按 `SYSEMBLE_INVALID_ARGUMENT` 拒绝。指向被测机里面的路径（`copy` 的 `to`、`from`，`file_sha256` 的 `path`）必须是绝对路径。

**`access` 是工具进出被测机的唯一办法。** 工具不往被测机里装任何东西（0005 准则 1）。两种通道能做的事不同：

| | `ssh` | `serial` |
|---|---|---|
| 前提 | 被测机里有 SSH 服务，登录后是 POSIX shell | 串口上有登录提示，登录后是 POSIX shell |
| `exec` | 能；标准输出与标准错误分开 | **不能**（修订 1：S18 不成立，取消），结果是“没有结论”，原因 `no_access` |
| `copy`、`file_sha256` | 能（经同一条 SSH 连接读写文件，不要求被测机里有别的程序） | **不能**，结果是“没有结论”，原因 `no_access` |

串口上的 `exec` 做过验证了（S18，`docs/experiments/2026-12-04-s18-serial-exec.md`）：20 轮 280 条命令，退出码全对，但有 3 条的输出被内核打到控制台的消息插了进去。按本条原来写的规则——“有任何一次取错退出码或输出，就取消这一格”——**这一格取消**（修订 1）：`access.serial` 在 M2 里只用于登录。通道是串口时，`target.exec` 这个方法返回 `SYSEMBLE_INVALID_ARGUMENT`（L5 的失败表：“这种通道做不了这件事”）；检验定义里的 `assert exec` 这一步相应地是“没有结论”、`no_access`（L9 的第三张表）。只有串口的被测机仍然可以启动、等阶段、读串口与画面、往串口送文字、做 `serial`、`text`、`stage` 三种断言，只是不能在里面执行命令。

改进的做法（先把输出收在被测机里、跑完再打出并带校验和、对不上就重打）已有设计和一次探索性的试验，记录在同一份文件里。它不是本文的一部分：要把这一格加回来，须另作一次契约修订，写明新的协议与它的限制（只保证文本、需要被测机里有 `cksum`、受内存与时限约束），并有它自己的 20 轮验证与独立复核。

**口令。** 工具自己产生的东西里不出现 `access` 的口令和私钥内容：任务日志、错误消息、`target.status`、证据里各步骤的参数都不带；证据里存的 `target.yaml` 把 `password` 的值换成 `<redacted>`，私钥只记路径与摘要，清单里另记原文的摘要。被测机自己显示或输出的内容（串口、画面、命令输出）原样记录，工具不改；`check.yaml` 也原样进证据。证据对 agent 可读。所以检验用的镜像不要用真实的口令，检验定义里不要写真实的秘密。

---

## L5 方法表（M2 新增与改动）

名字是契约的一部分；参数与结果的字段以 `crates/sysemble-api` 的类型和导出的 `spec/api/v1.json` 为准（结果里可以有下表没有提到的字段，例如 `target.status` 带保存点列表与通道）。各处的 `--timeout` 是 1 到 3600 秒，`target.serial --tail` 是 1 到 10000 行（修订 1）。只读一栏为“是”的方法，在用户接管期间仍然回答（K4 的规则不变）。

| 方法 | 命令行 | 作用 | 只读 | 长任务 |
|---|---|---|---|---|
| `target.up` | `sysemble target up <工位> [--file target.yaml]` | 在一台工位里起一台被测机（自测用），同一台工位里同时只有一台。带 `--file`：新建；不带：把已停止的那一台在原来的覆盖层上再次启动 | 否 | 否 |
| `target.status` | `sysemble target status <工位>` | `running` 或 `stopped`（附退出码与时间）、已到的启动阶段、显示模式、最后一帧的时间 | 是 | 否 |
| `target.down` | `sysemble target down <工位> [--keep]` | 停掉被测机并清掉覆盖层、保存点、帧与日志；`--keep` 只停掉，其余保留，状态为 `stopped`。停掉的做法与断电相同：立即结束模拟器，不通知被测系统；要干净关机，先在被测机里自己关机，等 `status` 变为 `stopped`。没有被测机时照样成功 | 否 | 否 |
| `target.wait` | `sysemble target wait <工位> --serial <文字> \| --text <文字> \| --stage <阶段> --timeout <秒>` | 等到条件成立或超时（L6、L7） | 是 | 否 |
| `target.ui` | `sysemble target ui <工位>` | 当前画面的文字（L6） | 是 | 否 |
| `target.frame` | `sysemble target frame <工位> --out <路径> [--region <x>,<y>,<宽>,<高>] [--scale <1–4>]` | 取当前画面的图片（PNG），可以只取一块、可以整数倍放大（L6）。方法返回图片本身；写到 `--out` 是命令行在调用方一侧做的，运行时的状态不变 | 是 | 否 |
| `target.serial` | `sysemble target serial <工位> --since <偏移> --tail <行数>` | 串口日志（已去掉终端控制序列） | 是 | 否 |
| `target.input` | `sysemble target input <工位> --type <文字> \| --key <键名>… [--to keyboard\|serial]` | 注入文字或按键；默认送到模拟键盘，`--to serial` 送到串口（只支持 `--type`） | 否 | 否 |
| `target.exec` | `sysemble target exec <工位> [--timeout <秒>] -- <命令>` | 经 `access.ssh` 在被测机里执行命令；默认 60 秒；两路输出各截到 64 KiB 并注明。`--` 之后只有一项时，原样交给被测机的 shell（可以写管道与重定向）；有多项时，每一项加引号后用空格连起来再交给 shell（每一项是一个参数）（修订 1） | 否 | 否 |
| `target.copy` | `sysemble target copy <工位> --to <被测机里的绝对路径> --src <工位 /work 下的路径>`；`… --from <被测机里的绝对路径> --dst <工位 /work 下的路径>` | 经 `access.ssh` 送进或取出一个文件；不超过 64 MiB；默认 60 秒 | 否 | 否 |
| `target.checkpoint` / `target.restore` | `sysemble target checkpoint <工位>`；`sysemble target restore <工位> <保存点>` | 被测机覆盖层的保存点，编号 `t1`、`t2`…；只在 `stopped` 时可用；随 `target.down`（不带 `--keep`）一起清掉 | 否 | 否 |
| `target.diff` | `sysemble target diff <工位> --from <保存点> [--to <保存点>]` | 从 `--from` 到 `--to` 的差异；不给 `--to` 时是到覆盖层当前内容。只在 `stopped` 时可用。复用 K9 的比较程序；认不出的分区或文件系统记进 `skipped` | 否 | 是 |
| `check.run` | `sysemble check run <工位> --file check.yaml` | **自测**：在工位里执行检验定义。结果的保护级别是“自测”，不产生进链的证据 | 否 | 是 |
| `verify.run` | `sysemble verify <工位> --file check.yaml` | **判定**：在封闭检验机里执行同一份检验定义，产生证据（L8、L10） | 否 | 是 |
| `evidence.list` / `evidence.get` | `sysemble evidence list`；`sysemble evidence show <编号>` | 证据清单；一条证据的清单内容、文件列表（大小与摘要）、链上登记的摘要、证据目录在宿主上的路径。文件的内容由调用方直接从那个目录读 | 是 | 否 |
| `evidence.verify` | `sysemble evidence verify [<编号>]` | 核对证据目录与链上登记的摘要是否一致；不给编号时核对全部 | 是 | 否 |
| `env.tree` | `sysemble env tree <工位>` | 这台工位所在的整棵树（L12） | 是 | 否 |
| `summary` | `sysemble summary` | 给 agent 的一次性文字概况（L12）。与 `gc`、`doctor` 一样不带前缀，因为它不属于某一台工位 | 是 | 否 |
| `env.checkpoint`（改） | `… --stage <环节名>` | 打里程碑 | 否 | 否 |
| `env.up`（改） | `… --from <工位>:<检查点>` | 从节点另起一台 | 否 | 是 |
| `env.rm`（改） | — | 被引用的检查点保留，工位变为“已归档”（L12） | 否 | 否 |
| `env.list`（改） | `… --all` | 默认不列已归档的工位 | 是 | 否 |
| `env.restore`（改） | — | 回执多出节点记录的仓库提交号（L12） | 否 | 否 |
| `gc`（改） | — | 不删被证据引用的、或是别的工位来源的检查点（L12） | 否 | 否 |

**错误码。** 能复用的都复用：`NOT_FOUND`、`BUSY`、`TIMEOUT`、`INVALID_ARGUMENT`、`NOT_READY`、`GUEST_UNREACHABLE`、`BUDGET_EXCEEDED`、`INTEGRITY`（证据与链不符）、`PROTECTED`（删除被引用的检查点）、`HOST_UNSUPPORTED`。新增一个：`SYSEMBLE_TARGET_EXITED`（被测机没有在运行，附退出码与最后 20 行串口日志）；它不可重试，命令行的退出码是 78（修订 1）。每个错误照旧带 `next`，告诉 agent 下一步能做什么。

**失败时返回什么。** 工位不存在、不在 `ready` 状态时，全部 `target.*` 与 `check.run`、`verify.run` 沿用 M1 的 `NOT_FOUND`、`NOT_READY`。其余：

| 情况 | 涉及的方法 | 返回 |
|---|---|---|
| 这台工位里没有被测机 | `status` `wait` `ui` `frame` `serial` `input` `exec` `copy` `checkpoint` `restore` `diff`；不带 `--file` 的 `up` | `NOT_FOUND` |
| 已经有一台被测机 | 带 `--file` 的 `up`；不带 `--file` 而它正在运行 | `BUSY`，`next` 指向 `target down` |
| 定义不合法、镜像文件不存在 | `up` | `INVALID_ARGUMENT`、`NOT_FOUND` |
| 模拟器起不来，或 20 秒内管理接口没有应答 | `up` | `TARGET_EXITED`，附模拟器标准错误的最后 20 行；不留下覆盖层与半截状态 |
| 被测机处于 `stopped` | `wait` `ui` `frame` `input` `exec` `copy` | `TARGET_EXITED`。`status` 与 `serial` 照常回答 |
| 被测机正在运行 | `checkpoint` `restore` `diff` | `BUSY`，`next` 指向 `target down --keep` |
| 保存点不存在 | `restore` `diff` | `NOT_FOUND` |
| 定义里 `display: false` | `ui` `frame`；送到键盘的 `input`；`wait --text` | `INVALID_ARGUMENT` |
| 还没有取到第一帧 | `ui` `frame` | `NOT_READY` |
| 键名不认识 | `input` | `INVALID_ARGUMENT`，指出是哪个 |
| `--region` 超出画面，或 `--scale` 不是 1 到 4 的整数 | `frame` | `INVALID_ARGUMENT`，给出画面的尺寸 |
| `--since` 超过日志末尾 | `serial` | 成功，内容为空，带当前的偏移 |
| 定义里没有 `access`，或这种通道做不了这件事（上表） | `exec` `copy` | `INVALID_ARGUMENT`，消息说明缺什么 |
| 登录不上 | `exec` `copy` | `GUEST_UNREACHABLE` |
| 超过时限 | `wait` `exec` `copy` | `TIMEOUT` |
| 做到一半被测机退出 | `wait` `exec` `copy` | `TARGET_EXITED` |
| 文件不存在或读不了；超过 64 MiB | `copy` | `NOT_FOUND`；`INVALID_ARGUMENT` |
| 编号不存在 | `evidence.get` `evidence.verify <编号>` | `NOT_FOUND` |
| 摘要不一致，或链上登记了而目录不在 | `evidence.verify` | `INTEGRITY`，列出不一致的编号 |
| 工位不存在 | `env.tree` | `NOT_FOUND`；已归档的工位照常回答 |
| 环节名不合规 | `env.checkpoint --stage` | `INVALID_ARGUMENT` |
| 来源的工位或检查点不存在；预算不够；与 `--file` 同用 | `env.up --from` | `NOT_FOUND`；`BUDGET_EXCEEDED`；`INVALID_ARGUMENT` |

**`wait` 的时限与现场。** `--timeout` 可以不给：等阶段时默认取定义里的 `boot_timeout_s`，等文字时默认 60 秒。超时返回 `SYSEMBLE_TIMEOUT`，并在错误里带上：已到的启动阶段、最后 20 行串口日志、当前画面的文字和它的来源级别。agent 不必再调三次去拼现场。

---

## L6 眼和手

**来源级别**（0005 §7.3）。M2 实现第 1、2、5 级，每条返回的文字都带 `source`：

| `source` | 含义 | 精确 |
|---|---|---|
| `serial` | 串口日志 | 是 |
| `textbuf` | 显存的文本缓冲区 | 是 |
| `ocr` | 宿主上的文字识别 | 否 |

**模式判断。** 每次取画面时：截屏的尺寸是 720×400，并且文本缓冲区解出的 25 行里有非空内容，判为文本模式，用 `textbuf`；否则判为图形模式，用 `ocr`。`target.status` 报告当前模式。实现时若找到模拟器直接报告显示模式的办法，可以替换这条判断，并在报告里写明。

**`target.ui` 的输出。**

- 文本模式：25 行原文，保留行内的空格，去掉行尾空白；不报告光标。
- 图形模式：识别到的每一行，带行的大致位置（上、中、下与左、中、右九格之一）和一个只在画面变化前有效的编号。
- 两种模式都带：`source`、帧的摘要、帧的尺寸、取帧的时间。输出不超过 60 行，超出的写明省略了多少。

**`--text` 的匹配规则。**

- `textbuf`：逐行的子串匹配，区分大小写，空格原样。
- `ocr`：先把连续的空白压成一个再做子串匹配，区分大小写。不做模糊匹配、不做易混字符的归并。
- 命中时返回：命中的那一行、`source`、帧的摘要。

**`--serial` 的匹配规则。** 在最近一次启动的串口日志里做子串匹配，从这次启动的开头算起：等之前已经出现过的文字，立即成立。区分大小写，在去掉控制序列之后的文字上比。

**帧。** 取帧间隔默认 1 秒；与上一帧摘要相同就不保存、不重复识别。帧存 PNG。自测时放在 `targets/<编号>/frames/`，保留最近 50 张；判定时全部进证据。

**agent 自己看帧。** 能看图的 agent 可以用 `target.frame` 取图自己看；这是三种来源之外的另一条路，工具只递图，不内置任何看图的模型，也不知道 agent 看到了什么。agent 那一侧通常会先把图缩小再给模型，小字会糊，所以 `target.frame` 可以只取一块（`--region`，单位是帧的像素）并整数倍放大（`--scale`，1 到 4，最近邻、不做平滑）。顺序固定：先按 `--region` 裁剪（不给就是整帧），再把裁出的那一块放大；得到的图宽是“块的宽 × 倍数”，高是“块的高 × 倍数”。回执带整帧的摘要与尺寸、取的是哪一块、放大了几倍。agent 自己看到的东西只用于它决定下一步做什么，**不进判定**：判定只由执行器按 L9 做，依据只有精确的来源（串口、文本缓冲区、经 `access` 取得的结果）。判定时的帧都在证据里，agent 与人事后都可以看。

**识别。** 运行时以子进程调用 helper 的 `recognize <png>`，输出 JSON（每行文字、位置框、置信度）。固定用“准确”档、关闭语言纠正；结果为空或明显不全（行数少于 2）时放大 2 倍（最近邻）再试一次。单张超过 5 秒算失败，这一次取画面的 `source` 记为 `ocr`、文字为空，并带上原因。

**输入。** 送到键盘时，`--type` 逐字符转成按键；送到串口时原样写入字节。`--key` 接受键名（`enter`、`esc`、`tab`、`up`、`down`、`f1`–`f12`、`ctrl-alt-del` 等，完整的表在 `sysemble-api`）。回执只表示已发出，不表示被测机收到了。两次按键之间默认间隔 50 毫秒。

**串口。** 日志在返回和比较之前去掉终端控制序列；原始字节另存一份进证据。

---

## L7 启动阶段

阶段的名字是固定的，顺序只进不退：

`firmware` → `bootloader` → `kernel` → `initrd` → `init` → `login`

- **规则是数据**，放在 `engine/rules/boot/*.yaml`。每条规则：到达哪个阶段、看哪个来源（`serial` 或 `screen`）、匹配什么（字面量或正则）、适用于哪一类（引导器 `grub`/`systemd-boot`/`u-boot`/`isolinux`；初始化系统 `systemd`/`openrc`/`busybox`）。第一批规则从 `tools/boot-check.sh` 的匹配串迁移。
- 任何一条规则命中就算到达；跳过的中间阶段记为“未观察到”，不算失败。
- 认不出的系统退化为两个阶段：`kernel` 之前、`kernel` 之后。
- **来自 `ocr` 的规则命中只用于报告进度，不作为 `assert: {stage: …}` 的通过依据**（L9）。
- **超时。** 整个启动的上限取被测机定义的 `boot_timeout_s`（默认 300 秒）。超时的回执写明停在哪个阶段，并带串口的最后 20 行（同 L5）。依据是 S7：纯软件模拟下到登录的时间随镜像从二三十秒到约 150 秒不等。

---

## L8 封闭判定

`verify.run` 的流程（0005 §8，0006 规则 3）：

1. 工位在运行时，先给它打一个自动保存点；打不了不影响后面，只是证据没有关联节点。
2. 把检验定义引用的镜像登记进产物库，算出摘要。此后的一切都针对这个摘要。
3. 按预算起一台封闭检验机（K9），内存取 **被测机的 `memory_mb` 加 1024，且不少于 2048**。超出预算返回 `SYSEMBLE_BUDGET_EXCEEDED`，列出占用者。
4. 镜像以只读方式接入检验机；投送 `sysemble-guest`；在检验机里按检验定义执行（L9）。
5. 运行时收回串口日志、帧、每一步的结果，写成证据并进链（L10）；销毁检验机。任何退出路径都要销毁，包括取消、超时、运行时正常退出。

规定：

- **agent 进不去。** 检验机只认运行时的密钥。`target.*` 只按工位名寻址，检验机不是工位、没有名字，所以没有任何方法能指到检验机里的被测机；`env.list` 也不列它。检验进行中，agent 能看到的只有任务的状态和已完成步骤的结果。
- **检验机内存的规则是起点，不是量出来的边界**（S7）。检验机里的被测机没能启动、且检验机的内核日志里有内存不足的记录时，这一次判定的结果是“没有结论”，原因写 `verifier_memory`，回执建议加大余量；运行时不自行重试。
- **取消。** `job.cancel` 取消一次判定时，证据照样写下来，整体结果是“没有结论”，原因 `cancelled`。
- 同一时间只运行一次判定；第二次返回 `SYSEMBLE_BUSY` 并给出正在运行的任务号。封闭检验机的名额与 `env.diff` 共用（M1 是 1 个），被差异任务占着时同样返回 `SYSEMBLE_BUSY`。工位里有没有自测的被测机不影响判定，两者在不同的虚拟机里。
- **什么时候有证据。** 检验机起来之前的失败（预算、名额、镜像登记不了、检验机起不来）不产生证据，任务以对应的错误结束。检验机起来之后，无论怎样结束都写证据。证据写到一半失败时删掉半截目录、不登记，任务以 `SYSEMBLE_INTERNAL` 结束。
- 检验定义引用的文件（主盘镜像、`disks` 里的现成镜像、私钥、`copy` 步骤的 `src`）都在第 2 步一起登记进产物库；有一个不存在就返回 `SYSEMBLE_NOT_FOUND`，不开始。

`check.run`（自测）走同样的执行器，区别只有三处：模拟器跑在工位里；不登记产物库、不产生进链的证据，结果只放在任务的结果里；保护级别标为“自测”。

---

## L9 检验定义与三值判定（`check/v1`）

```yaml
apiVersion: sysemble.dev/check/v1
target: target.yaml
steps:
  - boot: {}
  - wait: {stage: login}
  - assert: {exec: "systemctl is-system-running", expect_exit: 0}
  - fault: {power_cut: {when_serial: "Applying update", timeout: 120}}
  - boot: {}
  - wait: {stage: login}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
repeat: 1
```

**开始之前先查引用的文件。** `check.run` 与 `verify.run` 都在开始前确认定义引用的每个文件存在且可读（主盘镜像、`disks` 里的现成镜像、私钥、每个 `copy` 的 `src`）；有一个不在就返回 `SYSEMBLE_NOT_FOUND`、指出是哪个，不开始执行，也没有证据。所以“要送进去的文件不存在”不会成为某一步的结果；开始之后它才消失的，那一步按“其余任何错误”算。同一次检查里也看每个 `copy` 的 `src` 的大小：超过 64 MiB 返回 `SYSEMBLE_INVALID_ARGUMENT`，同样不开始（修订 1：这一条原来写在下一段“解析时”里，但大小要看到文件才知道）。

**解析时就拒绝的**（`SYSEMBLE_INVALID_ARGUMENT`，不开始执行，也没有证据）：不认识的步骤或断言；缺参数；`repeat` 不是 1 到 100 的整数；`display: false` 而定义里有画面类的步骤（`wait`/`assert` 的 `text`、送到键盘的 `input`）；送到串口的 `input` 用了 `key`；第一步不是 `boot`，或者一步都没有；不合 L4 路径规定的路径；不认识的键名。修订 1 写明的几条：各步骤的 `timeout` 是 1 到 3600 秒，`after_s` 是 0 到 3600；`fault` 的 `timeout` 只能与 `when_serial` 同用；`assert` 的 `expect_exit`、`expect_stdout`、`expect_stdout_contains`、`timeout` 只能与 `exec` 同用；`input` 的 `key` 可以写一个键名或一组。

**步骤**只有六种。结果只有三种：`pass` 通过、`fail` 不通过、`inconclusive` 没有结论（必须带 `reason`）。

| 步骤 | 参数 | `pass` | `fail` | `inconclusive` |
|---|---|---|---|---|
| `boot` | — | 被测机在运行：没在运行就启动它，模拟器的管理接口在 20 秒内应答；已经在运行则什么也不做。**不等任何启动阶段**，等阶段用 `wait` | 不会 | 模拟器起不来：`target_exited` |
| `wait` | `serial` / `text` / `stage` 之一；`timeout`（默认：阶段取 `boot_timeout_s`，文字 60 秒） | 被测机在运行，且条件成立，来自哪一级来源都算。**只用于同步，不是断言** | 超时 | 这一步开始时被测机没在运行，或等的时候它退出：`target_exited` |
| `input` | `type` 或 `key`；`to`（`keyboard` 默认，或 `serial`） | 已发出 | 不会 | 被测机没在运行：`target_exited` |
| `copy` | `{to, src}` 或 `{from, dst}`（含义同 `target.copy`）；`timeout` 默认 60 秒 | 传完 | 被测机里的文件不存在或读不了；超时 | 没有 `access` 或通道是串口、登录不上：`no_access`；被测机没在运行或传的时候退出：`target_exited`；取出的文件超过 64 MiB：`tool_error` |
| `fault` | `power_cut: {after_s}` 或 `{when_serial, timeout}`（L11） | 模拟器的进程已确认不在 | `when_serial` 等到超时也没出现 | 这一步开始时被测机没在运行，或触发之前它自己退出了：`target_exited` |
| `assert` | 见下表 | 见下表 | 见下表 | 见下表 |

判定时 `copy` 的 `from` 取出的文件进证据（`steps/<序号>/files/<dst>`），不回到工位。

**断言的种类**（端口可达的断言随虚拟网络一起放到 M3）

| 写法 | `pass` | `fail` | `inconclusive` |
|---|---|---|---|
| `serial: <文字>` | 最近一次启动以来的串口日志里出现过。被测机停着时也能判 | 没出现过 | — |
| `text: <文字>` | 文本模式下，当前画面上有（来源 `textbuf`） | 文本模式下，当前画面上没有 | 图形模式下无论识别到与否：`approximate_only`；被测机没在运行：`target_exited` |
| `stage: <阶段>` | 最近一次启动已到达该阶段，且有 `serial` 或 `textbuf` 上的规则命中作依据 | 没有到达 | 只有 `ocr` 上的规则命中：`approximate_only` |
| `exec: <命令>` 加 `expect_exit` / `expect_stdout` / `expect_stdout_contains`；`timeout` 默认 60 秒 | 命令执行完，且每个给出的期望都成立。一个期望都不写时等同 `expect_exit: 0` | 有期望不成立；超时 | 没有 `access` 或通道是串口（修订 1）、登录不上：`no_access`；被测机没在运行或执行中退出：`target_exited` |
| `file_sha256: {path, sha256}` | 文件的摘要相同 | 摘要不同；文件不存在或读不了 | 没有 `access` 或通道是串口、登录不上：`no_access`；被测机没在运行：`target_exited` |

`expect_stdout` 是去掉末尾一个换行后的整体相等；`expect_stdout_contains` 是子串。（原来这里还有一句讲通道是串口时比较什么；串口上不再执行命令，那一句随修订 1 删去。）

**`reason` 的取值固定**，不许出现表外的值：

| `reason` | 含义 | 出现在 |
|---|---|---|
| `approximate_only` | 只有近似的来源可用 | 步骤 |
| `no_access` | 定义里没有能做这件事的 `access`，或登录不上 | 步骤 |
| `target_exited` | 被测机没在运行，而这一步需要它在运行（`fault` 让它退出不算） | 步骤 |
| `tool_error` | 工具自己的错误：上面各格都不属于的任何失败 | 步骤 |
| `verifier_memory` | 检验机内存不足（L8） | 步骤 |
| `cancelled` | 执行到这一步时被取消 | 步骤 |
| `not_run` | 这一步没有执行：前面有一步不通过，或已被取消 | 步骤 |
| `no_assert` | 整份定义里一个 `assert` 都没有 | 只出现在整体 |

**方法的错误怎么变成步骤的结果。** 执行器做每一步用的就是 L5 的同名能力，拿到错误后按下表换算；上面两张结果表与这张表说的是同一件事，有出入时以这张表为准并报告矛盾。

| L5 的错误 | 出现在哪些步骤 | 步骤的结果 |
|---|---|---|
| `TIMEOUT` | `wait`、`copy`、`assert exec`、`assert file_sha256`、`fault` 的 `when_serial` | `fail` |
| `NOT_FOUND`（被测机里的文件不存在或读不了） | `copy` 的 `from`、`assert file_sha256` | `fail` |
| `INVALID_ARGUMENT`（没有 `access`，或这种通道做不了） | `copy`、`assert exec`、`assert file_sha256` | `inconclusive`、`no_access` |
| `GUEST_UNREACHABLE` | 同上 | `inconclusive`、`no_access` |
| `TARGET_EXITED` | `wait`、`input`、`copy`、`fault`、`assert text`、`assert exec`、`assert file_sha256` | `inconclusive`、`target_exited` |
| `INVALID_ARGUMENT`（取出的文件超过 64 MiB） | `copy` 的 `from` | `inconclusive`、`tool_error` |
| 其余任何错误 | 任何步骤 | `inconclusive`、`tool_error` |

`assert serial` 与 `assert stage` 只看已经存下的日志与已到的阶段，被测机停着时照常给出 `pass` 或 `fail`，不会是 `target_exited`。送进被测机的文件（`copy` 的 `src`）在开始之前的检查里就知道大小，超过 64 MiB 在那时拒绝，不开始执行（修订 1）。

**一次执行的整体判定**

1. 有任何一步 `fail` → 整体 `fail`。第一个 `fail` 之后的步骤不再执行，记为 `inconclusive`、`not_run`。
2. 被取消：正在执行的那一步记 `cancelled`，后面的记 `not_run`；整体按第 1、3 条算（已经有 `fail` 就是 `fail`，否则 `inconclusive`）。
3. 没有 `fail`，但有任何一步 `inconclusive` → 整体 `inconclusive`，整体的 `reason` 取第一个没有结论的步骤的 `reason`。出现 `inconclusive` 的步骤之后**继续执行**后面的步骤，只有 `target_exited`、`verifier_memory`、`cancelled` 之后不再执行（后面的记 `not_run`）。`not_run` 本身不是第四种“停下来的原因”，它是停下之后那些步骤的记法；一步既然记了 `not_run`，它后面的也都是 `not_run`。
4. 全部 `pass` → 整体 `pass`；但一个 `assert` 都没有的定义，全部 `pass` 时整体是 `inconclusive`、`no_assert`：只同步、不断言，不能算通过。

**近似的依据怎么算。** `wait` 被 `ocr` 满足时算 `pass`，因为它只是同步。`assert` 不认 `ocr`：识别到了不算通过，没识别到也不算不通过——识别会漏字，漏掉不能证明没有。M2 对识别只在试过的两类画面（安装器的引导菜单）上有实测，别的图形画面上 `wait --text` 可能等不到。

**重复。** `repeat: N` 把整份检验定义从头执行 N 次，每次都从登记的镜像新建覆盖层；某一次不通过不影响后面的照常执行。结果给出 N 次各自的整体判定和汇总（通过、不通过、没有结论各几次）。总的判定：全部通过才是 `pass`，有任何一次不通过是 `fail`，否则 `inconclusive`。被取消时，没有开始的那几次各记为 `inconclusive`、`not_run`。命令行的 `--repeat N` 覆盖定义里的值。

**工具不评价检验定义写得好不好**（0005 §9.1）。证据里记检验定义的全文和摘要，是否充分由人判断。

---

## L10 证据

一次 `verify.run` 一个目录 `evidence/<编号>/`，写完即设为只读：

```
manifest.json
check.yaml          检验定义的全文（原样）
target.yaml         被测机定义：口令的值换成 <redacted>，其余原样；原文的摘要在清单里（L4）
frames/             全部不重复的帧，按序号命名
serial/             每次启动一份：去掉控制序列的日志，和原始字节
steps/              每一步的输出片段（命令的标准输出与标准错误，截断到 64 KiB 并注明）
```

证据的编号是 `e1`、`e2`…，全局递增，不重用。`frames/`、`serial/`、`steps/` 在重复执行时各多一层 `run-<次序>/`。

`manifest.json` 的内容（字段名以 `sysemble-api` 为准）：

- **输入**：登记进产物库的每个文件的摘要与大小；检验定义、被测机定义原文各自的摘要；基础镜像的摘要；运行时的版本；模拟器的版本、机型、加速方式。
- **环境标注**：`simulated`（目前只有这一种）。
- **保护级别**：`sealed`。
- **来源**（可选，0006 §3）：`{"workspace": …, "checkpoint": …, "stage": …}`。
- **每一步**：种类、参数、结果、`reason`、起止时间、依据的来源级别、相关的帧序号和日志的字节范围。
- **整体判定**与重复的汇总。
- **限制**：这一次判定里用到的近似来源、没能取得的东西，逐条列出。
- **上一条证据**：`{"id": …, "digest": …}`，取链上最近一条登记；第一条为空。本条自己的摘要不写在清单里（清单是被摘要的内容之一），只登记在链上。

**摘要怎么算。** 列出证据目录下的全部文件，相对路径按字节序排序；每个文件一行 `<该文件的 SHA-256，十六进制><两个空格><相对路径>\n`；对这些行连起来的内容再算一次 SHA-256，就是这条证据的摘要。

**进链。** 摘要作为操作记录里的一行登记。**不改 M1 的记录格式**，用现有的字段：

| 字段 | 值 |
|---|---|
| `method` | `evidence.seal` |
| `actor` / `session` | `system` / `system` |
| `target` | 证据的编号 |
| `params_sha256` | 这条证据的摘要 |
| `summary` | `verdict=<pass\|fail\|inconclusive> workspace=<工位名>` |
| `result` | `ok` |
| `job` | 这次判定的任务号 |

`evidence.seal` 不是对外的方法，只由运行时在写完证据后追加。`evidence.verify` 从链上找到 `method` 为 `evidence.seal`、`target` 为该编号的那一行，重新计算目录的摘要并与 `params_sha256` 比较；不一致、或登记在而目录不在，返回 `SYSEMBLE_INTEGRITY`。整体判定以清单里的为准，`summary` 只给人看。

**这条链能证明什么、不能证明什么**与 M1 的操作记录相同（README 的已知限制）：证据被改动而链没有同步重写时能发现；记录的末尾连同证据一起被截掉发现不了。受保护的基线和更强的锚点在 M4。

**回收。** `gc` 不自动删除证据（0005 §11.3）。

---

## L11 断电

`fault: {power_cut: …}` 的含义固定为：**立即杀掉模拟器的进程，不给被测系统任何通知。** 两种触发：`after_s: <秒>`（从这一步开始计时，不超过 3600），`when_serial: <文字>`（匹配规则同 L6 的 `--serial`：这段文字在这次启动的串口日志里出现的那一刻，这一步开始前已经出现过就立即触发；`timeout` 默认 300 秒，到时还没出现则这一步 `fail`）。之后被测机处于“已停止”，要再用 `boot` 步骤启动；覆盖层保留，下一次启动看到的是断电那一刻磁盘上已有的内容。

- 磁盘缓存的设置要保证“被测系统没有落盘的数据会丢、已经落盘的不会丢”，具体取值由 S15 定并写回 0005 §7.6。
- **断电是否逼真还没有验证（S15），是 M2 第一批工作里要先做的一项。** 做法固定：被测机里跑仓库里的一个脚本（`tools/e2e/fixtures/seq-writer.sh`，经 `copy` 送进去），每 0.1 秒往文件追加一个递增的序号，每 10 个序号执行一次 `sync`，每次 `sync` 返回后把刚落盘的序号打到串口；随机 5 到 20 秒后断电；再启动后读出文件里最后一个序号 n。成立的条件：n 不小于串口上最后一次报告的已落盘序号，且不大于它加 10。连续 20 次没有一次例外才算成立；不成立就调整磁盘缓存的设置重做，仍不成立则回到主脑。
- 断电不产生“被测机意外退出”的 `inconclusive`：这一步就是在让它退出。

---

## L12 节点与来源（0006 的 M2 部分）

数据与规则以 0006 §3、§4 为准，这里只定名字和输出。

- **里程碑。** `env.checkpoint --stage <环节名>` 写入 `kind: milestone` 与 `stage`；不带 `--stage` 的是 `manual`；`verify.run` 自动打的是 `auto`。环节名的规则同工位名（`^[a-z][a-z0-9-]{0,31}$`）。
- **仓库提交号。** 打点时记下仓库的提交号与是否有未提交的改动；仓库不是 git 仓库时为空。`env.restore` 的回执写明：恢复的是磁盘，仓库没有回退，并给出那个节点记录的提交号。
- **另起一台。** `env.up --from <工位>:<检查点>`：新工位的磁盘是那个检查点的写时复制克隆，`workspace.json` 写入 `origin`。受预算约束。
- **删除。** `env.rm` 遇到被证据引用、或是别的工位来源的检查点：先照 M1 停掉工位，只删活盘和运行状态，保留检查点与记录，工位状态变为 `archived`，不占预算，`env.list` 默认不列（`--all` 才列）。没有任何引用时照旧整体删除。
  - 已归档的工位：`env.status`、`env.checkpoints`、`env.tree` 照常回答；其余改动类的方法返回 `SYSEMBLE_NOT_READY`；名字仍被占着，同名的 `env.up` 返回 M1 的“已存在”错误；不能再启动，要用就 `env.up --from` 另起一台。对它再次 `env.rm`：引用还在则结果不变，引用都没有了就整体删除。
  - M2 没有删除证据的办法，所以被证据引用的工位归档之后会一直留着，占的是检查点的磁盘。管理它们是 M4 的事。
- **回收。** `gc` 不删被证据引用的、或是别的工位来源的检查点（0005 §11.3）；`--dry-run` 里把它们列为“保留”及原因。`env.finish` 不变。
- **`env.tree`** 的输出：节点的列表，每个节点带编号、所属工位、父节点、`kind`、`stage`、创建时间、仓库提交号、关联的证据编号与整体判定、是不是某台工位当前所在的位置。命令行的文本输出只画前沿（每条分支最近的 5 个节点），其余写明省略了多少；`--json` 给全量。
- **`summary`** 的输出是纯文字，不超过 40 行：活着的工位与预算的占用、每台工位当前所在的节点与最近一个里程碑、正在运行的任务、最近一次不是 `pass` 的判定（哪一步、`reason`、串口最后几行）。不含建议。

**对现有接口类型的改动**（都在 `crates/sysemble-api`，只加不删）：

| 类型 | 改动 |
|---|---|
| `EnvState` | 加 `archived` |
| `EnvListParams` | 加 `all`（默认否） |
| `EnvRmResult` | 加 `archived`（布尔）与 `kept_checkpoints`（列表）；`removed` 只在整体删除时为真 |
| `EnvUpParams` | 加 `from`（`<工位>:<检查点>`）；资源配置取来源工位的，不能与 `--file` 同用 |
| `EnvCheckpointParams` | 加 `stage` |
| `EnvCheckpointResult`、检查点列表的条目 | 加 `kind`、`stage`、`repo_commit`、`repo_dirty` |
| `EnvRestoreResult` | 加 `repo_commit`、`repo_dirty` 与一句固定的说明 |

改动会碰到 M1 的检查点、启动、删除、回收四条路径。M1 里断言“删除工位会删掉检查点”的测试保留，前提改为“没有引用”；另加“有引用时只归档”的对照。完成后 M1 的真机套件要全部重跑通过。

---

## L13 测试的分层与验收

| 层 | 用什么 | 进 CI |
|---|---|---|
| 单元 | 检验执行器、三值判定、文本缓冲区解码、阶段规则、证据摘要、节点规则，全部用替身驱动 | 是 |
| 驱动集成 | x86_64 Linux 上直接起模拟器，跑 `sysemble-guest target` 的每个子命令 | 是 |
| 协议与内核 | `sysemble-testhost` 加假的驱动，覆盖 L5 每个方法至少一条成功一条失败 | 是 |
| 真机 | `tools/e2e/runtime_real.sh` 新增 M2 段（编号 `R60` 起），在 Apple 芯片上走完整链路 | 否；挂推送前钩子 |

`sysemble-guest` 现在只构建 aarch64 的版本（`tools/build-guest.sh`）。M2 要加 x86_64 Linux 的构建目标，CI 用它跑“驱动集成”这一层；`target` 子命令的帮助、退出码、测试随之补齐。

**固定的材料**（清单与摘要放在 `tools/e2e/fixtures/m2/manifest.json`，按摘要校验后缓存；缓存没有且下载不了时，M2 段整体 `SKIP` 并说明，不算通过）：

| 名字 | 是什么 | 怎么来 |
|---|---|---|
| 云镜像 | Debian 12 genericcloud amd64，sha256 `7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008`（S7 用的那一份） | 下载地址要用带日期的固定目录，不用 `latest`；由实现的会话按摘要找到并写进清单，找不到同摘要的就换一份带日期的并改这里的摘要 |
| 配置盘 | 首次启动的配置盘（NoCloud）：设一个测试用户与口令、开口令登录、把 `issue.txt` 写成登录前提示 | 仓库里的 `tools/e2e/fixtures/m2/seed/` 生成，作为 `disks` 里的只读镜像接入 |
| `issue.txt` | 登录前提示的已知内容：含 `0O1lI5S`、行首的 `#` 和 `$`、用空格对齐的两列、孤立的短数字；不含反斜杠（登录程序会展开它） | 仓库里的文件；验收时拿它与读回的文字比，不许拿读回的文字当期望 |
| 空盘 | 64 MiB 全零的 raw 文件 | 现场 `truncate` |
| 安装小镜像 | Debian 12 网络安装小镜像（S8b 用的那一份），摘要写进清单 | 同云镜像的规则 |
| 检验定义 | `pass.yaml`、`fail.yaml`、`inconclusive.yaml`、`no-assert.yaml` | 仓库里的 `tools/e2e/fixtures/m2/checks/`，内容见下 |

**M2 的验收条目**（独立验收会全部重做）：

1. **启动与阶段。** 云镜像加配置盘在工位里启动，`wait --stage login` 成功，`target.status` 报告经过的阶段。空盘上 `wait --stage bootloader --timeout 60` 返回 `SYSEMBLE_TIMEOUT`，错误里写明已到的阶段（`firmware` 或一个都没观察到）和串口的最后 20 行（可以是空的）。
2. **精确读屏。** 云镜像到登录提示后，`target.ui` 返回的文字里，`issue.txt` 的每一行都逐字符出现，`source` 是 `textbuf`。
3. **图形画面。** 安装小镜像的引导菜单上，`target.wait --text "Install"` 命中，`source` 是 `ocr`；同一画面上的 `assert: {text: "Install"}` 结果是 `inconclusive`、`approximate_only`。
4. **三值判定。** `pass.yaml`（启动、等到登录、`exec: "true"`）得到 `pass`；`fail.yaml`（同上，断言 `exec: "false"`）得到 `fail`，其后的步骤是 `not_run`；`inconclusive.yaml`（去掉 `access` 的同一份）得到 `inconclusive`、`no_access`；`no-assert.yaml`（只有 `boot` 和 `wait`）得到 `inconclusive`、`no_assert`。四份的证据里步骤结果与 `reason` 都符合 L9。
5. **封闭。** 判定进行中改动工位里的那个镜像文件，证据里的镜像摘要仍是登记时的摘要，判定结果不变。判定进行中 `env.list --all` 不列检验机；判定进行中数据目录的 `runners/` 下新出现的那个目录的名字就是检验机的编号，它的地址是 `net/leases.json` 里 `leases` 下以这个编号为键的值（agent 与运行时是同一个用户，读得到）；用工位的 SSH 私钥连这个地址被拒绝。
6. **证据与链。** `evidence.verify` 通过；往证据目录里任何一个文件追加一个字节（先去掉只读）之后返回 `SYSEMBLE_INTEGRITY`；`history verify` 通过，`history query --method evidence.seal` 能看到对应的一行。
7. **断电。** L11 的 S15 做法连续 20 次成立。
8. **重复。** 真机上：`pass.yaml --repeat 3` 给出 3 次各自的判定和汇总，总的判定 `pass`，证据里有三份各自的帧与日志；`fail.yaml --repeat 2` 两次都执行了、都是 `fail`，总的判定 `fail`。每次重复都是新的覆盖层，被测机自己记不住是第几次，所以“只有其中一次不通过”在真机上造不出来，由单元层用替身驱动覆盖：5 次里第 3 次不通过时，5 次都执行、汇总是 4 比 1、总的判定 `fail`。
9. **预算。** 取一个让检验机放不下的 `memory_mb`（在 16 GiB 的验收机上，工位 4096 时取 6144，检验机要 7168，两者之和超过默认预算；这个 `memory_mb` 在判定时不触发 L4 的上限，因为检验机的内存随它取），`verify.run` 返回 `SYSEMBLE_BUDGET_EXCEEDED` 并列出占用者；`runners/` 下没有留下目录，也没有证据。
10. **节点。** 打里程碑；从节点另起一台；对被证据引用的工位 `env.rm` 后它是 `archived`、`env.list` 不列而 `--all` 列；没有引用的工位 `env.rm` 后整体删除；`gc --dry-run` 把被引用的检查点列为保留；`env.tree` 与 `summary` 的输出符合 L12；`env.restore` 的回执说明仓库没有回退并给出提交号。
11. **不退步。** M1 真机套件的全部检查项在新镜像上通过。
12. **自测时的停、起、保存点与差异。** 云镜像到登录后，依次：`target.checkpoint` 返回 `SYSEMBLE_BUSY`；`target.down --keep` 后 `status` 是 `stopped`；`target.checkpoint` 得到 `t1`；不带定义文件的 `target.up` 再次启动；经 `exec` 建一个文件并 `sync`；`target.down --keep`；`target.diff --from t1` 列出这个文件（云镜像的根分区必须认得出，不许记进 `skipped`）；`target.restore t1` 后再启动，这个文件不在；`target.down` 之后 `status` 返回 `SYSEMBLE_NOT_FOUND`。
13. **取帧的裁剪与放大。** 文本模式的 720×400 画面上，`target.frame --out <路径> --region 0,0,360,200 --scale 2` 得到 720×400 的 PNG，它的每个 2×2 小块都等于整帧左上四分之一里对应的那个像素；带 `--out` 的 `--region 700,0,100,100` 与 `--scale 5` 都返回 `SYSEMBLE_INVALID_ARGUMENT`，不写出文件。
14. **串口文字从启动开头算起。** 到登录之后，`target.wait --serial "Linux version" --timeout 1` 立即成功；一份在等到登录之后才写 `fault: {power_cut: {when_serial: "Linux version"}}` 的检验定义，这一步立即触发、结果是 `pass`，随后被测机是停着的。

**性能目标——还没有量过。** 现有的数字都是单个部件的（读文本缓冲区约 0.6 毫秒、识别 0.2 到 0.3 秒、取一帧约 0.1 秒），不是端到端的。目标是：文本模式下 `target.ui` 端到端不超过 1 秒；图形模式不超过 3 秒；`verify.run` 的固定开销（不含被测机自己的启动与检验步骤）不超过 30 秒。实现后在验收用的那台机器上量，写进验收记录；达不到时回到主脑，不许只改数字。

---

## L14 本文做出的、需要用户知道的决定

设计（0005、0006）里已经定下的不重复列；这里只列本文新做的、或把设计具体化到会影响使用的。

| # | 决定 | 理由 |
|---|---|---|
| D-M2-1 | 断言只被识别满足时是“没有结论”，不是通过；识别没找到也不算不通过 | 识别是近似的，漏字和认错都有实测（S8）；判定只认精确的依据 |
| D-M2-2 | `wait` 只用于同步，可以被识别满足；没有任何断言的检验不能算通过 | 把“等到了”和“断言成立”分开 |
| D-M2-3 | 工具进出被测机只经定义里的 `access`（SSH 或串口，二选一），不往被测机里装东西；传文件与文件摘要只有 SSH 能做 | 不规定被造的系统长什么样；串口上传文件要假设被测机里有别的程序 |
| D-M2-4 | 串口上执行命令：验证过（S18），不成立，已取消；`access.serial` 只用于登录（修订 1） | 20 轮里有 3 条输出被控制台消息插入；判定不能建立在可能被弄脏的输出上 |
| D-M2-5 | 口令：工具自己产生的东西里不出现；被测机自己输出的原样记录；证据对 agent 可读 | 工具不改被测机的输出；所以检验镜像不要用真实口令 |
| D-M2-6 | 鼠标不进 M2；端口可达的断言从 M2 挪到 M3 | 前者没有可以验证它的图形目标；后者在用户态网络下分不清端口开与关，要等虚拟网络 |
| D-M2-7 | 基础镜像加入模拟器与固件，升到 0.5.0 | 封闭检验机不能出网，用时现装做不到 |
| D-M2-8 | 文字识别做成 helper 的一个子命令；M2 只用第 1、2、5 级来源；文本模式按“720×400 且文本缓冲区非空”判断；单张识别 5 秒算失败 | 少一个要签名和分发的可执行文件；其余来自 S8 的实测 |
| D-M2-9 | 自测与判定分成两个方法；自测不产生进链的证据 | 避免把自测的结果当成判定引用 |
| D-M2-10 | 同一台工位里同时只有一台被测机；同一时间只运行一次判定，名额与差异任务共用 | 多台与并行属于 M3；16 GiB 的宿主上预算也放不下 |
| D-M2-11 | 判定前自动给工位打保存点；检验机内存取被测机内存加 1 GiB、不少于 2 GiB；内存不足时结果是“没有结论”，不自动重试 | 0006 规则 3；内存规则是 S7 给的起点，不是量出来的边界 |
| D-M2-12 | `boot` 步骤只保证被测机在运行，不等启动阶段；整个启动的默认上限 300 秒；等文字、执行命令、传文件默认 60 秒 | 让每一步只有一种读法；300 秒来自 S7 |
| D-M2-13 | 一步没有结论之后继续执行后面的步骤（被测机退出、内存不足、取消除外）；一步不通过之后不再执行 | 没有结论多半是缺通道，后面的步骤仍能给出信息；不通过之后的状态已不可信 |
| D-M2-14 | 证据的摘要登记在操作记录里，用现有字段，不改 M1 的记录格式；证据清单里记上一条证据的摘要 | 不动已经验收过的链 |
| D-M2-15 | 断电就是立即杀掉模拟器；是否逼真先验证（S15），做法与通过条件写死 | 0005 §7.6 |
| D-M2-16 | 删除带引用的工位只归档；M2 没有删除证据的办法，归档的工位会一直留着；回收不删被引用的检查点 | 0006 规则 4；证据要能回到它所依据的状态 |
| D-M2-17 | 被测机的保存点只在它停着时能打，随被测机一起清掉；重复执行最多 100 次 | 运行中的磁盘不一致；上限防止一份定义占住检验机 |
| D-M2-18 | 三项性能目标是目标，还没有量过 | 现有数字都是单个部件的 |
| D-M2-19 | 自测时被测机有“运行中”“已停止”两种状态：`target.down --keep` 只停不清，`target.up` 不带定义文件是在原来的覆盖层上再次启动；被测机的保存点编号 `t1`、`t2`…；`target.diff` 可以比两个保存点，也可以比保存点与当前 | 断电、重启、比较前后都要求“停着但东西还在” |
| D-M2-20 | 几个上限：`target.ui` 最多 60 行；自测时帧留最近 50 张；传文件不超过 64 MiB；命令的两路输出各截到 64 KiB | 给 agent 的东西要短；防止一次调用拖垮检验机 |
| D-M2-21 | agent 可以取帧自己看，取帧可以裁剪与整数倍放大；工具不内置看图的模型；agent 看到的不进判定 | 用户 2026-12-03 确认。能看图的 agent 自己看更灵活；判定只认精确的来源 |
| D-M2-22 | 等串口文字从这次启动的开头算起，已经出现过就立即成立 | 否则文字在两步之间出现时会等到超时 |
| D-M2-23 | 指向工位里的文件的路径一律相对于 `/work`，不许绝对路径与 `..`；指向被测机里的路径必须是绝对路径（修订 1） | 检验要能在封闭检验机里原样重做，引用的文件必须都在被登记的那棵目录里 |
| D-M2-24 | 各项取值范围与时限的上下界（修订 1，见 L4、L5、L9） | 接口的参数校验需要确定的边界；原文没有写 |
| D-M2-25 | `target.exec` 的命令：一项原样交给 shell，多项逐项加引号（修订 1） | 两种常见用法都要有确定的含义 |

---

## L15 不在本文范围

- 各工作包的切分、波次与会话分配（任务计划）。
- 界面：M2 只有任务页的只读的树（U4），由主脑单独设计。
- 0005 里标为 M3 及以后的全部内容。
- 由工具给出“两帧之间画面哪里变了”的报告：有用，但不在 M2，去向待定。agent 自己取多帧来比不受影响。

---

## L16 修订记录

冻结之后的改动都记在这里。每一次修订须经独立复核；复核之前，改动的条目按“待复核”对待。

### 修订 1（2026-12-04，已生效）

起因有两件：验证项 S18 出了结果；主脑按本文写接口类型时，独立复核指出有几处类型里的规定本文没有写（`docs/acceptance/A-m2a-api-types.md`）。修订本身经同一份复核文件的第二、三轮核对，第三轮结论“可以生效”。

| # | 改了哪一条 | 改成什么 | 为什么 |
|---|---|---|---|
| 1 | L4 的通道表与其后一段；L5 `target.exec`；L9 断言表里 `exec` 一行的“没有结论”一格（补“或通道是串口”）与关于串口输出的一句；D-M2-4 | 串口上执行命令这一格取消，`access.serial` 只用于登录 | S18：20 轮里退出码全对，3 条输出被控制台消息插入。按本文原来写的规则就是取消，这里只是把结果落到文字上 |
| 2 | L4 新增“取值范围” | `cpus`、`memory_mb`、`boot_timeout_s`、`size_gb`、端口的范围；串口口令可以为空 | 原文没有写，类型里必须有 |
| 3 | L4 新增“路径”；D-M2-23 | 工位里的路径一律相对于 `/work`；被测机里的路径必须是绝对路径 | 原文只对个别字段写了“相对于 `/work`”，`--file`、检验定义里的 `target` 等没有写 |
| 4 | L5 `target.exec`；D-M2-25 | 命令是一项还是多项时各自的含义 | 原文没有写 |
| 5 | L5 开头与错误码一段；D-M2-24 | `--timeout` 与 `--tail` 的范围；新错误码不可重试、退出码 78；结果可以有表里没提的字段 | 原文没有写 |
| 6 | L9“开始之前先查引用的文件”“解析时就拒绝的”，以及第三张表之后讲 `copy` 的 `src` 的那一句 | `copy` 的 `src` 超过 64 MiB 从“解析时”挪到“开始之前”；“解析时”补上时限的范围、哪些字段只能与哪些同用、`key` 可以写一组、没有步骤的定义被拒绝 | 文件大小要看到文件才知道；其余原文没有写 |
| 7 | L9“一次执行的整体判定”第 3 条 | 说明 `not_run` 不是第四种停下来的原因 | 类型里一度把它算了进去，复核指出与本条不符；类型已改回三种 |

没有改的：方法的名字、三种结果、`reason` 的取值、L9 的步骤表与错误换算表（断言表只改了上面第 1 行说的那一格）、证据的格式与摘要的算法、验收的 14 条——其中没有一条依赖在串口上执行命令。验收第 4 条里 `inconclusive.yaml` 的做法（去掉 `access`）不受影响。
