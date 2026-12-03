# README 新图与新文字的事实核对

- 范围：`README.md`、`README.es.md`、`README.zh-CN.md` 的新增段落，以及 `docs/assets/readme/build.py` 的 `ARCH`、`CKPT`、`CTRL` 文字表与 `RECORD_LINES`。
- 只读核对；没有运行构建、测试或虚拟机的命令。
- 结论先行：**有条件通过**。部件图总体属实；检查点图有一处恢复语义和一处 `env diff` 表述过宽；控制图有一处“只有你”与代码中的受信系统身份不一致，且记录图把只读查询也说成“每次操作”，对 `history verify` 的完整性能力说过头。详见文末。

## 逐条结论

| 编号 | 结论 | 依据 |
|---|---|---|
| A1 | **属实** | CLI 走 `UnixStream::connect`（`crates/sysemble-cli/src/client.rs:215`）；服务端用 `getpeereid`/`SO_PEERCRED` 取对端有效 uid，只允许与自身 uid 相同（`server/connection.rs:21-30`、`server/peer.rs:17-54`）。 |
| A2 | **属实** | App 在自己的进程里启动 runtime（`apps/desktop/src-tauri/src/host/mod.rs:146-185`）；App 的查询/动作走 `DesktopApp::call` → `RuntimeHandle::call_in_process`，不打开套接字（`host/mod.rs:250-252`、`server/mod.rs:253-265`）。 |
| A3 | **属实** | 六个模块都存在：`supervisor`（含 budget）、`jobs`、`control`、`oplog`、`supervisor/budget.rs`、`gc`；见 `crates/sysemble-runtime/src/lib.rs:13-25`、`supervisor/mod.rs:4-13`。 |
| A4 | **属实** | 每个运行中的工位由 `Helper` 启动并持有一个 helper 进程（`supervisor/helper.rs:107-165`）；runner 也各自启动 helper，语义仍是“一台虚拟机一个”。 |
| A5 | **属实** | 引导脚本写入 `<user> ALL=(ALL) NOPASSWD:ALL`（`engine/vm/guest/sysemble-bootstrap:824-838`）；环境模式固定把仓库挂到 `/work`（`crates/sysemble-env/src/envfile.rs:6-8/53`，宿主侧 `engine/vm/macos/Sources/sysemble-vm/VZVM.swift:216`）；执行经 SSH（`exec/ssh.rs:59-88`）。 |
| A6 | **属实（限定）** | 没有 `env.verify`/证据/判定命令，封闭检验机作为“判定机”确实未实现；图中标为计划中是对的（`docs/design/0005-nodes-stages-and-review.md:361-385`，`crates/sysemble-api/src/registry.rs` 无 verify 方法）。注意：`runner` 已存在，用于 `env diff` 的验证机（`crates/sysemble-runtime/src/runner/mod.rs:5-10`），它不是这里的“判定封闭检验机”。 |
| A7 | **属实** | 两条入口最终都是同一个 runtime：App 走 `call_in_process`（`host/mod.rs:250-252`），CLI 走本地套接字（`client.rs:215`）；App 的 snapshot 用同一 `env.list`/`env.status`/`job.list`/`history.query`（`host/dashboard.rs:124-177`）。 |
| B1 | **基本属实** | 运行中工位先 `start_freeze` + `wait_frozen`（`supervisor/mod.rs:2144-2175`），再 helper `pause`（`:2177-2185`），再 `clone_disk`（`:2193`），随后 `resume`（`:2231`）和 `finish_thaw`（`:2240-2247`）。克隆在宿主上优先 `clonefile`，失败才回退为普通复制（`supervisor/checkpoint.rs:34-63`）；因此“写时复制”在 fallback 路径上不是保证，正文应按正常路径表述。 |
| B2 | **基本属实（近似值）** | `docs/acceptance/M1.md:60` 的检查点中位是 263 ms（同文件 `:44`、`:515`、`:623`、`:678` 为 257–265 ms）；恢复值见 `:44` 的 6047 ms、`:515` 的 6.7 s、`:623` 的 6.6 s、`:678` 的 7.5 s。最新一次完整真机 R22 中位是 399 ms（同文件 `:1085`），所以“约 260 ms”是历史近似，不应读成保证。 |
| B3 | **部分属实** | 运行中的工位恢复：先 `stop_workspace`（`supervisor/mod.rs:2415-2417`），换盘（`:2423-2442`），再 `run_up`（`:2445-2450`）；`memory_preserved=false`（`:2467`）。但**已停止的工位恢复只换盘、不重启**（`:2451-2453`），图中“恢复后工位会重新开机”缺少“原本在运行”的条件。`env reset` 回到基础镜像的盘（`:2524-2545`），不保留内存；这条是磁盘语义，不是整个记录。 |
| B4 | **属实** | 检查点克隆的是 `paths.helper_disk()`（`supervisor/mod.rs:2193`）；仓库是宿主的独立挂载，不在该盘里；图注和 README 的“mounted repository lives outside the disk”相符。 |
| B5 | **部分属实** | `env diff` 的 baseline 是 `--from` 指定的检查点，省略时为 head 检查点，再省略为基础镜像；target 是**当前工位盘的临时快照**，不是由调用方给出的第二个检查点（`crates/sysemble-runtime/src/diff/mod.rs:5-8`、`:274-319`）。只有在当前盘恰好等于第二个检查点时，才可以把它理解为“两个检查点之间”。图中箭头和 README 的 “between two checkpoints”（`README.md:35` 等）说过宽了。 |
| C1 | **部分属实** | 正常 agent 路径不能改控制权：`env.takeover`/`env.handback` 的 `requires_user` 为真（`crates/sysemble-api/src/registry.rs:959-987`），socket 的 actor 未受信时固定为 `Agent`（`server/mod.rs:238-243`）。`agent_to_user` 只在 `OwnershipRecord::owner()` 里被解析（`supervisor/record.rs:167-181`），runtime 没有用它写入的路径。**但** `check_control` 在检查 `requires_user` 之前对 `Actor::System` 直接放行（`control.rs:46-77`），而 takeover/handback 处理器没有额外的 actor 校验（`server/dispatch.rs:241-249`）；受信系统身份因此可以切换。它不是正常 agent 路径，但“only you”不是代码不变量。 |
| C2 | **属实** | Agent 的只读请求不拦；只读集合是 `hello`、`env.list`、`env.status`、`env.inspect`、`env.checkpoints`、`job.list`、`job.status`、`job.logs`、`job.wait`、`history.query`、`history.verify`、`doctor`（`docs/plan/M1-contract.md:107`）。非只读的 Agent 请求在 user/agent_to_user 名下返回 `SYSEMBLE_USER_IN_CONTROL`（`control.rs:79-87`）；已在运行的命令不被 takeover 阻挡（`supervisor/mod.rs:685-729`，只检查独占锁）。 |
| C3 | **属实** | `env.exec`、`env.run`、`env.checkpoint`、`env.restore`、`env.up`、`env.down` 都不是 `requires_user`（`crates/sysemble-api/src/registry.rs` 对应条目；`env.up/down/checkpoint/restore` 见其 `read_only: false` 与 `requires_user: false`），Agent 在 agent 控制下可以使用。 |
| C4 | **部分属实** | 每行确有 actor/method/prev/hash（`oplog/mod.rs:48-60`、`:243-269`），`prev` 等于上一行的 `hash`（首行 64 个零，跨月接续，`read.rs:79-175`）。但记录的是**每个非只读请求**，只读查询不记（`server/dispatch.rs:311-315`、`crates/sysemble-api/src/registry.rs:1104-1131` 的 `history.query`/`history.verify` 为 `read_only: true`）。所以“Every operation/每次操作”不准确。 |
| C5 | **属实** | 记录里的 actor 是 `agent`/`user`/`system`（`oplog/mod.rs:246-247`），方法名就是注册表名；`RECORD_LINES` 的 `agent · env.exec`、`agent · env.checkpoint`、`user · env.takeover` 都是真实写法（`build.py:499-503`）。App 的 takeover 走 `DesktopApp::call` → `InProcessIdentity::User`（`host/mod.rs:250-252`、`server/mod.rs:112-123`），记录即为 actor=user、method=env.takeover。 |
| D1 | **部分一致** | 三语的字段集合一致，主要语义一致；但西班牙语 `CTRL.only` 写的是“solo tú decides”（只有你决定），英文/中文是“only you can switch/只有你能切换”（`build.py:451/471/490`）；如果修正 C1，这个标题也要一起改。其余数字、步骤和“每次操作”等过宽表述在三语中一致，但一致地过宽，见 C4/B5。 |

## 记录校验能发现和不能发现什么

- **能发现**：单行内容被改动但 `hash` 未重算（hash mismatch）；中间行被删/重排或跨月衔接断开（prev mismatch）；空行、非法 JSON、缺少 `prev`/`hash`、记录形状不合法；报告**第一处**断点（`oplog/read.rs:79-175`）。
- **不能发现**：**末尾整行/整个尾部文件被截掉**——没有外部 head、长度或签名，剩下的链仍然自洽；也无从知道应有多少行/文件。**只改最后一行的内容并重算该行 hash** 时没有下一条 `prev` 可比，校验会通过。把整条链所有 hash 重算、或删掉整个尾部月份文件，同样无法发现（没有签名/外部锚点）。此外 verify 不检查 `seq` 连续性和时间单调性，只重算记录内容与 prev/hash 链。
- 因此图中的“Change one line and chain breaks”只对“改内容但不重算 hash”的普通编辑成立；把“check that it is intact”（`README.md:37`）当成完整性/抗篡改保证说过头了。它证明的是**链自洽**，不是记录没有被删尾或整体重写。

## 必须改的措辞

1. **`CTRL` 的 “Every operation/每次操作”**（`build.py:442-443`、`:452`、`:462-463`、`:472`、`:482`、`:491`；`README.md:37`、`README.es.md:37`、`README.zh-CN.md:37`）应改成“每个改变状态的请求/每个非只读操作”，或明确写出只读查询不记录。否则与 `should_record` 和只读集合冲突。
2. **`CTRL.notes` 的 “Change one line and chain breaks” / “check intact”**（`build.py:455`、`:475`、`:494`；`README.md:37` 等）应限定为“不重算 hash 的单行改动”；同时说明 verify 发现不了末尾截断、最后一行重算 hash、整链重写，并建议把它叫作链自洽检查而不是完整性保证。
3. **`CKPT.diff` 的 “between two checkpoints”**（`build.py:321`、`:344`、`:366`；`README.md:35` 等三语表格）应改成“since a checkpoint / from a checkpoint to the current disk”；当前 `env diff` 的 target 是当前盘，不是调用方给出的第二个检查点。
4. **`CKPT.notes` 的“恢复后工位会重新开机”**（`build.py:329`、`:352`、`:374`）应加“如果恢复时它原本在运行”；已停止工位恢复只换盘、保持停止（`supervisor/mod.rs:2451-2453`）。
5. **`CTRL.only` 的 “only you can switch”**（`build.py:451`、`:471`、`:490`；`README.md:69` 等）需要二选一：把 `requires_user` 检查放到 `Actor::System` 放行之前，或把文字限定为“只有 App 里的用户（正常路径）能切换”。西班牙语 `solo tú decides` 也应与另外两种语言一致。
6. **D1 的西班牙语 `only` 标题**（`build.py:471`）与 C1 一起改；否则它是三语中唯一明显的语义偏移。

## 建议

- **B2**：把“约 260 ms”写成“约 0.26–0.4 s（多次中位 257–399 ms）”或引用具体一次；正文的“约 7 s”可以保留，恢复实测约 6–8.5 s。
- **A6**：请在文字中补一句：`runner` 已是 `env diff` 使用的验证机（`runner/mod.rs:5-10`），但它不产生判定/证据；避免读者把“尚未实现”误解为“没有任何验证机”。
- **C4**：若要把记录写成更强的审计承诺，需要在链尾加入外部锚点/签名或固定 head；当前实现没有，README 不应暗示它能发现删尾和整体重写。
- **A5**：图中“agent 有 root”与“仓库在 /work”是环境模式；若画的是 runner 模式，需要另标，不要把 runner 也算作有仓库的工位。

## 总结论

**有条件通过。** 部件图 A1–A7 全部有代码依据（A6 需按“判定用封闭检验机”限定）；检查点图 B1 基本属实（fallback 非写时复制）、B4 属实，B2 是近似，B3、B5 有过宽表述；控制图 C2/C3/C5 属实，C1 的“only you”与受信系统身份不一致，C4 把只读查询和链完整性说过头；D1 除西班牙语 `only` 外一致。修正上述第 1–6 条措辞（C1 也可改代码）后可视为通过。

## 复核（2026-12-03）

### 1–9 逐条

| 项 | 结论 | 依据 |
|---|---|---|
| 1. 记录措辞 | **部分属实** | `CTRL` 的 `desc`、`record` 已从“每次操作”改为“每个会改动东西的请求”（`build.py:449`、`:459`、`:470`、`:480`、`:490`、`:499`），图注对应；但 `README` 仍写 “one sentence per operation”（`README.md:63`、`README.es.md:63`、`README.zh-CN.md:63`），且英文/西班牙文仍是“changes/cambia”（实际发生），中文是“会改动”（可能发生）：失败的 `env.checkpoint`、不产生输出的 `env.exec` 也会记录，所以“只记录实际改动了东西的请求”仍不准确。应统一为“每个非只读请求/每个可能改动东西的请求”。 |
| 2. `history verify` 图注与限制 | **部分属实** | `CTRL.notes` 的“A line changed or removed in the middle...”/“中间有一行被改动或删掉”（`build.py:462`、`:483`、`:502`）对**单个中间行**成立，包括只重算该行 hash：下一行的 `prev` 仍指向旧 hash，`verify` 会在 `oplog/read.rs:79-175` 报 prev mismatch。但如果攻击者同时重算**后续所有行**的 hash/prev（从中间起的后缀重写），它不会被发现；最后一行改内容并重算 hash 也不会（没有下一行可比）。README 新增限制只写“末尾截断/整份重写”（`README.md:107` 等），没有明确覆盖“后缀重写/最后一行重算 hash”，图注的绝对说法仍有漏洞。 |
| 3. `env diff` 措辞 | **属实** | 三语 `CKPT.desc` 已改为“since the second checkpoint”/“desde el segundo...”/“自第二个检查点以来”（`build.py:317`、`:340`、`:363`）；README 表格改为“since a checkpoint”（`README.md:35` 等）。代码的 baseline 是 `--from`/head/基础镜像，target 是当前盘快照（`diff/mod.rs:5-8`、`:274-319`）；图中箭头放在检查点 2→故障段，语义成立。 |
| 4. 恢复/reset 措辞 | **属实** | `CKPT.notes` 已从“会重新开机”改为“running processes do not survive a restore/原先运行的进程不会还在”（`build.py:329`、`:352`、`:374`）；代码只重启原本 ready 的工位，停止的工位保持停止（`supervisor/mod.rs:2415-2453`）。`env reset` 的标签改为“让磁盘回到这里”，与 `reset` 克隆基础盘一致（`supervisor/mod.rs:2524-2545`）。 |
| 5. 控制权“只能在 App 里操作” | **基本属实（默认/正式 App）** | 默认 `RuntimeConfig::trust_client_actor=false`，套接字请求一律按 `Actor::Agent`（`server/mod.rs:44-46`、`:238-243`）；只有 testhost 的 `--trust-client-actor` 会打开它（`crates/sysemble-testhost/src/main.rs:78/149`），正式 App 没有这个设置；App 走 `InProcessIdentity::User`（`host/mod.rs:250-252`）。但 `check_control` 仍先放行 `Actor::System`（`control.rs:46-77`），所以“任何非 App 身份都不行”仍不是硬不变量；按本轮约定留作后续，不列为必须改。 |
| 6. 封闭检验机 | **属实** | `Runner` 每 job 创建、正常/错误/取消后销毁（`runner/mod.rs:1-15`、`:170-225`；`diff/mod.rs:214-218`）；只写入 runtime 自己的 key（`:237-252`），不挂仓库（`repo: None`、`mode: runner`，`:263-281`）；`env diff` 在其中执行并解析 `sysemble-guest diff`（`diff/mod.rs:149-207`）。判定/证据仍未实现，图中 “verdicts ... planned” 属实。 |
| 7. 检查点耗时 | **属实** | 三语图与 README 已改为 0.26–0.4 s（`build.py:320/343/366`；`README.md:44` 等），与 M1 的 257–399 ms 相符（`docs/acceptance/M1.md:60`、`:515`、`:623`、`:678`、`:1085`）。 |
| 8. APFS 写时复制 | **属实（正常路径）** | README 已限定“copy-on-write on APFS/con copia en escritura en APFS/在 APFS 上是写时复制”（`README.md:48` 等）；代码优先 `clonefile`，失败回退为普通复制（`supervisor/checkpoint.rs:34-63`）。回退路径不是写时复制，图内 `cloned` 标签仍只写“copy-on-write”，建议在图中补“on APFS”，但不构成正文错误。 |
| 9. 磁盘可存档/回退 | **属实** | 新条目 “disk can be saved and rewound/…/磁盘可以存档和回退”（`build.py:204`、`:223`、`:241`）对应 checkpoint/restore 的磁盘克隆与换盘（`supervisor/mod.rs:2144-2247`、`:2415-2453`）。 |

### 两件抽查

- **SVG 数量/结尾/元数据**：18 个 SVG 全部存在；逐个用 `tail` 检查，均以 `</svg>` 结尾；逐个 `grep '<metadata'`，均无匹配。抽查 `architecture.en.dark.svg`（“Closed machine / created for one job / no repository mounted / computes env diff / Planned / verdicts on what the agent built”）、`checkpoints.es.light.svg`（“desde el segundo punto de control”、“0,26–0,4”、“no sobreviven”）和 `control.zh.dark.svg`（“只能在 App 里操作”），与当前 `ARCH/CKPT/CTRL` 文字表一致；英文控制图只有 “only from the app”，没有旧的 “only you can switch”。
- **README 图片路径**：三份 README 共提取 18 个 `src`/`srcset` 路径，全部 `os.path.isfile` 为真，无缺失。

### 仍然必须改

1. **C4 的“每个实际改动/每个操作”仍有未改处**：三份 README 第 63 行仍是“一次操作一句话/one sentence per operation/una frase por operación”，与只读请求不记录冲突；英文/西班牙文 `CTRL` 的 “changes/cambia” 也应按中文“会改动”的意图统一为“每个非只读请求/每个可能改动的请求”。这包括 `README.md:37/63`、`README.es.md:37/63`、`README.zh-CN.md:37/63`，以及 `build.py:449/459/470/480/490/499`。
2. **`history verify` 的限制需要补“后缀重写/最后一行重算 hash”**：单个中间行（含重算该行 hash）会被下一行 `prev` 抓住，但上述两种修改能避开；`README.md:107` 等只写了末尾截断/整份重写，图注 `build.py:462/483/502` 的绝对说法应加限定，或把限制补全。
3. **D1 随 #1#2 统一三语**：中文“会改动”与英/西“changes/cambia”的时态/情态不一致；控制图 alt、README 表格和正文三处都要用同一含义。

### 建议

- **B1**：把图中 `cloned` 标签从“copy-on-write”改为“copy-on-write on APFS / clone (fallback: copy)”，与正文的 APFS 限定一致。
- **B2**：保留 0.26–0.4 s 的范围，不要把它写成单点承诺；最新一次中位 399 ms。
- **C1**：本轮按约定保留 `Actor::System` 的 `requires_user` 绕过；若要长期维持“只能在 App 里”，建议把 `requires_user` 检查提前，消除这一例外。
- **A6**：继续保持“runner 已用于 `env diff`、判定/证据仍计划中”的区分；本轮已改对。

### 总结论

**有条件通过。** 3、4、6–9 已改好；5 在默认配置和正式 App 下成立（系统身份例外按约定留作后续）；1、2 仍有未覆盖之处，A1–A7 的部件图事实仍成立。记录措辞仍把只读查询和失败的/无副作用的非只读请求混在一起，`history verify` 的绝对表述没有覆盖后缀重写和最后一行重算 hash，三语在这一点上也不完全一致。完成上述三条必须改后可通过。

## 二次复核（2026-12-03）

### 三条

| 项 | 结论 | 依据 |
|---|---|---|
| 1. 记录范围 | **属实，三语同义** | `CTRL.desc`/`record` 已统一为“Every request except read-only ones / Cada petición, salvo las de solo lectura / 除只读请求外，每个请求”（`build.py:449`、`:459`、`:470`、`:480`、`:490`、`:499`）；README 表格与 alt 相同（`README.md:37/69`、`README.es.md:37/69`、`README.zh-CN.md:37/69`），第 63 行也改为“one sentence per recorded request / una frase por petición registrada / 一条记录一句话”。`should_record` 确实只排除只读方法（`server/dispatch.rs:311-315`），失败的请求也仍会记录，因此“除只读请求外”是准确的。 |
| 2. `history verify` 说法 | **部分属实** | 对**中间一行**（有后续行）成立：单独改动该行或其 hash，下一行 `prev` 接不上；单独删掉该行，下一行 `prev` 也接不上（`oplog/read.rs:115-150`）。但图注“Changing or removing a line means rewriting every line after it; otherwise…”（`build.py:462`、`:483`、`:502`）没有排除**最后一行**：最后一行改内容并重算 hash、或删掉最后一行，都没有下一行可比，不会报（README 第 107 行自己承认）。此外，改动中间行时若只重算后续行、不重算**该行自身 hash**，verify 仍会报 hash mismatch；README 的“unless every later line was rewritten”没有把这一必要条件说全。 |
| 3. 三语统一 | **属实（但共享第 2 条的缺口）** | 三条修改的英/西/中文字面一致：“except read-only ones / salvo las de solo lectura / 除只读请求外”；“every line after it / todas las siguientes / 后面的每一行”；“one sentence per recorded request / una frase por petición registrada / 一条记录一句话”。三语没有互相矛盾；第 2 条的最后一行/自身 hash 缺口在三语中同样存在，需要一起补。 |

### 残留检查

- 在 `README.md`、`README.es.md`、`README.zh-CN.md` 与 `docs/assets/readme/build.py` 中 grep `per operation`、`por operación`、`一次操作`、`changes something`、`cambia algo`、`会改动`、`every operation`、`in the middle`：**全部无匹配**。
- 18 个 `docs/assets/readme/*.svg` 也 grep 上述旧串：**无匹配**；全部 18 个文件以 `</svg>` 结尾，`<metadata` 为 0。
- 控制权图抽查：`control.en.dark.svg` 有 `except read-only ones`、`only from the app`、`rewriting every line after it`；`control.es.light.svg` 有 `salvo las de solo lectura`、`solo desde la app`、`reescribir todas las siguientes`；`control.zh.dark.svg` 有 `除只读请求外`、`只能在 App 里操作`、`后面的每一行`；均与当前 `build.py` 表一致。
- 三份 README 共 18 个 `src`/`srcset` 图片路径全部存在。

### 仍然必须改

1. **图注要给最后一行留出例外**：`build.py:462/483/502` 的“a line changed or removed”应限定为“有后续行的中间行”，或明确写“最后一行改写/尾部截断不在内”；否则与 `README.md:107` 的已知限制自相矛盾。三语同步。
2. **README 的已知限制标题和正文要补自身 hash**：`README.md:107` 的标题“The record shows edits, not truncation” / `README.es.md:107` 的“El registro delata ediciones, no recortes” / `README.zh-CN.md:107` 的“记录能发现改动，发现不了截断”都把“改写最后一行/从某行起重写”排除在“发现”之外，但标题仍说能发现改动；正文的“unless every later line was rewritten to match”还应加“并且被改行自身的 hash 也重算”。三语同步。

### 建议

- 第 1 条（记录范围）已准确，保持 `should_record` 的“非只读”定义，不要退回“实际发生改动”。
- 第 3 条已一致；修正第 2 条时只需三语同步，不必改动第 1 条的句式。
- 之前提的图内 `cloned` 标签加“on APFS”、`Actor::System` 的 `requires_user` 例外，仍属建议，不是本轮必须改。

### 总结论

**有条件通过。** 第 1 条属实且三语同义；第 3 条字面一致；但第 2 条仍有两处事实缺口：最后一行/尾部不在图注的“otherwise reports”范围内（README 自己已承认），以及“后续行都重写”没有包含被改行自身 hash。补上这两处（三语同步）后可通过。

## 三次复核（2026-12-03）

### 两处与三语

| 项 | 结论 | 依据 |
|---|---|---|
| 1. 控制权图两行图注 | **属实，三语同义** | `CTRL.notes` 已改为“Each line carries the digest ... / Cada línea lleva el hash ... / 每一行都带着上一行的摘要 ...”（`build.py:461-462`、`:482-483`、`:501-502`）：第一行说明有下一行的行改/删后与下一行接不上；第二行明确说 `history verify` 发现不了截短和“从某一行到末尾”的重写。对中间行（包括只重算该行 hash）和删除中间行，`oplog/read.rs:115-150` 的 `prev` 检查会报；最后一行/后缀重写/截短则被第二行正确排除。 |
| 2. README 已知限制 | **属实，三语同义** | `README.md:107`、`README.es.md:107`、`README.zh-CN.md:107` 已改成“有后续行且后续未动时才找得到；发现不了截短、从某行到末尾的重写（含只重写最后一行）；只读请求不记录”。这与 `oplog/read.rs:79-175` 的实际行为一致：无外部 head/长度锚点，尾部截断和自洽的后缀重写不会被发现；改/删中间行且后续未动会被发现。 |
| 3. 三语一致 | **属实** | 两处修改的英/西/中文字面同义：`except read-only ones` / `salvo las de solo lectura` / `除只读请求外`；`cannot see a record cut short` / `No detecta un registro recortado` / `记录被截短`；`rewritten from some line to the end` / `reescrito desde cierta línea hasta el final` / `从某一行起一直重写到末尾`。没有语言多说或说少。 |

### 残留检查

- `README.md`、`README.es.md`、`README.zh-CN.md` 和 `docs/assets/readme/build.py` 中 grep `per operation`、`por operación`、`一次操作`、`changes something`、`cambia algo`、`会改动`、`every operation`、`in the middle`：**无匹配**。
- 18 个 SVG 同样 grep 上述旧串：**无匹配**；18 个文件均以 `</svg>` 结尾，均无 `<metadata>`。
- 三张控制权图抽查：`control.en.dark.svg` 有 “digest of the line before it”“cannot see a record cut short”“rewritten from some line to the end”；`control.es.light.svg` 有 “Cada línea lleva el hash de la anterior”“No detecta un registro recortado”“desde cierta línea hasta el final”；`control.zh.dark.svg` 有 “每一行都带着上一行的摘要”“记录被截短”“从某一行起一直重写到末尾”；均与当前 `build.py` 一致。
- 三份 README 的 18 个图片路径全部存在。

### 仍然必须改

**没有。**

### 建议

- `README.md:107` 等第一句可加“有后续行”限定（“finds a changed or removed line **that has a later line**, when those later lines were left alone”），避免“最后一行也适用”的语用歧义；第二句已经写明最后一行，所以只是澄清。
- 可在“发现不了”的列表里补一句“追加一条自洽的伪造记录也发现不了”，因为 `history verify` 没有外部 head/签名；当前文字没有声称能发现追加，不算错误，但补上更完整。
- 图中的“changed ... no longer fits the next one”可补“自身摘要也不再匹配”：只改内容不更新该行 hash 时，下一行 prev 实际上仍然接得上，是自身 hash 检查报错；这不影响校验结论，但解释更准确。

### 总结论

**通过。** 两处文字与 `oplog/read.rs` 的实际行为一致；三语同义；旧说法无残留；三张控制权 SVG 与文字表一致，18 个 SVG 的结尾/元数据检查均通过。剩余三项只是澄清或补充性建议。
