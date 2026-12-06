# M3 核心（多台被测机、check/v2、判定 v2、矩阵）审阅与验收

- 起点：`5a60bd0`；37 个被验文件的指纹 `bf8c4bce2010da63fa9b02e08aeb00df557086fe5bb1ffa542ad91791472ad00`。
- 终点：同一提交；同一指纹。
- 只读审阅；构建目录 `/tmp/acore-target`；没有起虚拟机，没有改被验文件。

## 结论

- **设计：可以作为实现的依据。** 三份设计与契约 N4–N11 对得上；`target.up` 的检查顺序、`targets[].argv` 取第一次启动、`inputs.target_sha256` 的算法在文字上都写清了。
- **代码：不可推送。** 有两处实现与上述设计不符，会让 §8.6 的检查顺序和 N11 的第一次启动命令行失真；其余 M2 兼容、寻址、网络、驱动核对、服务层、执行器、自测与矩阵的主体都成立。

## 设计审阅

### 0008 §8

- **§8.1 编号**：1 到 8 里最小的空闲编号，`main` 不再恒为 1；M2 留下的那一台没有编号，算 1。与 8.1 的理由一致；`roster.rs` 的 `slot_for_new`/`M2_SLOT` 按这个写。
- **§8.6 起一台的顺序**：定义不对 → 单台内存 → 名字占用 → 各台之和 → 第九台 → 网络不存在 → MAC 重复 → `net up`。文字清楚；但代码在“定义不对”之前先读了网络表和别的被测机记录，见代码必须改 1。
- **§8.6 其余**：`target.down --name` 不存在时先清驱动状态再 `NOT_FOUND`；网络在 agent 的 `target.up` 成功之后改记 `agent`，写不成不影响 `up`；屏幕读数按工位/被测机分开。三处都能在服务层找到对应路径。
- **§8.1 端口**：2221 加编号，1 是 2222，8 是 2229；`roster` 的登录端口函数 与 `wire` 的 2222–2229 校验一致。

### 0013 §10

- **§10.1 `Rig`**：`Lone` 把 `check/v1` 原样包成一台，`RigExecutor` 保留旧执行器；与“M2 一个字节不变”一致。
- **§10.2**：`paused` 当作在运行、任何一台意外退出后全部停下、`fault_not_applied` 之后继续；与 N9/N7.3 一致。
- **§10.3**：七种故障、端口断言、气球放回、`clock` 在还没建的那台上记下并在第一次 `boot` 算进启动说明；与 N7/N9 一致。
- **§10.4 第 3 步**：先看定义里的同名被测机/网络是否 agent 的或被动过的，再由 `begin_run` 换掉这次要换的；`saves.rs` 在 checkpoint/restore 时把 `made_by` 改成 agent，和“被动过”对得上。
- **§10.4 第 5 步**：`check.run` 的内存之和、每格 `budget`、结束后留下；代码在 `check_run_v2` 里对无矩阵先拒绝 `BUDGET_EXCEEDED`，有矩阵逐格 `budget`，与 N4/N10 一致。

### 0014 §11–§12

- **§11.1–§11.2**：输入根、各台内存之和、`VerifierRig`、每台一个 `VerifierSite`；与 N9/N11 一致。
- **§11.3**：`targets/<名>/`、按台分帧与串口但合计上限、`StepRecord.frames` 按台、`inputs.target_sha256` 用“名字、制表符、摘要、换行”按名字排序拼起来再取摘要、`targets[].argv` 取第一次启动。**文字成立**；代码的 `argv` 见必须改 2。
- **§12**：矩阵逐格、每格一条证据、`budget`/`cancelled` 的 `not_started`、顶层 `matrix_verdict`、`runs` 为空；与 N10 一致。

## 代码验收

### 1. M2 不退步

- `check/v1` 走 `Lone`，`check/cells.rs` 没有改动；`verify_run_acceptance`、`target_acceptance`、`target_screen_acceptance` 全过。
- M2 的 `targets/<工位>/target.json` 由 `Roster::migrate` 先搬到 `.moving-main/` 再改名为 `main/`；中途停下可由下一次接着做；搬不成就 `remove_old_layout` 当没有。`roster_tests` 覆盖迁移与“main 与旧记录同时存在”。
- **对**。

### 2. 寻址与编号

- 不给 `--name`：`Roster::resolve` 一台返回它、没有返回 `None`、多台 `INVALID_ARGUMENT` 列出名字；给名字不存在由方法答 `NOT_FOUND`。
- 编号：`slot_for_new` 取 1–8 最小空闲，停着的也算；M2 记录没有编号按 1；登录端口函数 2222–2229；第九台 `BUDGET_EXCEEDED`。
- 内存：`beside` 逐台问驱动，问不到按在运行算；`room_for` 用“正在运行之和 + 新的一台 ≤ 工位内存 − 512”；`check` 的 `start_for_check` 同样。
- **注意**：`target.up` 的顺序在代码里不是设计写的顺序，见必须改 1。

### 3. 网络

- `networks_up` 在起被测机前逐网 `net up`，带 `attach` 照登记；`networks_for_check` 在 `begin_target_call` 锁里重建并写 `networks.json`。
- 同网络 MAC 重复由 `Target::interfaces` 对 `placement.beside` 检查，`INVALID_ARGUMENT`。
- agent 的 `target.up` 成功后 `adopt_networks` 把 check 网络改记为 agent；写失败不影响成功。
- `networks_for_check` 的“换掉”按 `users_of` 与 `made_by` 区分；与 N9 的“被 agent 接上过算动过”对得上。
- **对**；但 `target.up` 读网络表在解析定义之前，见必须改 1。

### 4. 驱动接口与核对

- `wire.rs` 对 `link` 数 `netem` 行并对照方向（`to`/`from` 一、`both` 两、`clear` 零）；`disk-error` 的盘号与开关；`balloon` 的上限；`clock_offset`；`probe` 的四种结果与耗时上界；`status` 的 `paused_reason`、`balloon_mb`、`disk_errors`、`links`。不合都是 `Malformed`，原文不进消息。
- `net_up` 的桥名、探针地址、工位地址、`created` 逐项核对；`net_down` 的 veth `@` 处理在 `net.rs` 的服务端，宿主只收结果。
- `target_m3_pair.rs` 用真工具与真模拟器，标了 `#[ignore]`；本机没有对应模拟器，没有跑。替身测试与 `wire.rs` 的单测全过。
- **对**。

### 5. 服务层

- `link_change`、`disk_error`、`balloon`、`clock_change` 的前置检查与回答：不在运行 `TARGET_EXITED`、运行中拨表 `BUSY`、`v1` 不支持、写错误盘可写、气球 128–memory；`applied` 带 boot，boot 变了或停机清掉；`status` 的 `interfaces`/`balloon`/`disk_errors`/`paused_reason` 来源与 §8.6 一致。
- **`clock_offset_ms`**：代码对所有 `launch_version >= 2` 返回 `Some(record.clock_offset_ms)`，没有设过时钟的 v2 是 `Some(0)`；`TargetStatusResult` 的注释写“没有设过时钟时是 null”。这不是这次的主路径，列为建议/待确认；如果按注释，应区分“没设过”和“设成 0”。
- **对**（除上面这一处注释与行为的口径）。

### 6. 执行器

- 七种故障与端口断言对 N9 表；`fault_not_applied` 继续、气球放回、前后实际大小进 `FaultRecord.released`；一台意外退出全部停；`paused` 当作在运行。
- `clock` 在未建的那台上由 `Placement.clocks` 记下，第一次 `boot` 时 `up_placed` 折进启动说明。
- `v2_tests.rs` 覆盖这些路径；`check/v1` 的旧测试不改。
- **对**。

### 7. 自测

- `check_run_v2` 开始前读各台定义、静态规则、文件、agent 同名目标/网络、单次自测；无矩阵时内存之和放不下直接 `BUDGET_EXCEEDED`；有矩阵时逐格，放不下的 `not_started:"budget"`。
- `WorkspaceRig::begin_run` 先 `target down` 本定义的台子，再 `net down` 本定义的网络，然后按定义建；`networks_for_check` 的第一次执行还会清掉没人用的 check 网络。
- 结束时各台与网络留在最后的样子。
- **对**。

### 8. 判定

- `read_definitions` 与 `verdict_of` 拆开后，`verify.run` 仍走同一流程；`below` 对 `verify.run` 为空，`Tag` 的二分标注为空；证据目录 v1 保持顶层 `target.yaml`、`frames/`、`serial/`，v2 走 `targets/<名>/`。
- 证据：`targets`、`networks`、`matrix`；`inputs.target_sha256` 按名字排序的 `<名>\t<摘要>\n` 摘要；`targets[].emulator`/`interfaces`/`clock_offset_ms`。
- 矩阵：每格一台检验机、一条证据；`budget` 无证据；`cancelled` 后面的格子 `not_started`；顶层 `runs` 为空、`cells` 有行；`evidence.list --job` 找回。
- **`targets[].argv`**：见必须改 2。
- 其余**对**。

## 必须改

1. **`target.up` 的检查顺序与 0008 §8.6 不一致**
   - 设计：定义写得不对（`INVALID_ARGUMENT`）→ 单台内存 → 名字占用 → 各台之和 → 第九台 → 网络不存在 → MAC 重复 → `net up`。
   - 代码 `supervisor/targets.rs:750-795`：先读 `roster.networks()`（765），再 `beside()`（770，遍历其它目标记录并问驱动），最后才在 `service.rs:541` 解析定义。工作区里有读不了的 `networks.json` 或另一台的坏记录时，会先报 `INTERNAL`，而不是先生效的“定义不对”。
   - 修法：在 `target_up` 里先读并解析定义，再读网络表、问其它台；其余顺序保持。加一条测试：同一定义既坏、网络表也坏，答案是定义那条 `INVALID_ARGUMENT`。
2. **`targets[].argv` 不是第一次启动的命令行**
   - 设计 0014 §11.3：`targets[].argv` 是该台第一次启动时的命令行。
   - 代码 `supervisor/verdicts.rs:1750-1758` 在每次 `start` 后都写 `kept.emulator = record.emulator`；`note_emulator`（1597）只在空时写，但 `start` 绕过了它。一次检验里 `power_cut` 后再 `boot`，第二次的 `argv`（`-rtc base=` 的值已不同）会覆盖第一次。
   - 修法：`start` 里也只在 `kept.emulator.is_none()` 时写，或记住第一次 boot 的编号；加一条“先 boot 一次、断电、再 boot，证据里 `targets[].argv` 仍是第一次”的测试。

## 建议

- `clock_offset_ms`：`target/service.rs:820` 对没有设过时钟的 v2 返回 `Some(0)`，`target.rs:1025` 的注释写“没有设过时钟时是 null”。要么改注释、要么在记录里加“是否设过”的标记；现在测试 `service_m3_tests.rs:208` 断言 `Some(0)`，与注释相反。
- `targets[].inputs.target_sha256` 的聚合算法已在设计中写清；建议在清单测试里直接断言一个两台的排序/换行结果，不只依赖实现。
- `check_run_v2` 的“无矩阵内存之和”在方法里拒绝，有矩阵逐格 `budget`；这一点与 N4/N10 对，建议在 N9 再写一句，避免以后被当成两种行为。
- `WireStatus` 的 `links` 与 `disk_errors` 没有查重复项；如果驱动重复报同一接口/盘，宿主会保留重复。建议加去重校验。

## 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1340 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

**做不到**：`target_m3_pair.rs` 的真模拟器用例是 x86_64-only，本机没有对应模拟器；只读审阅了它的代码，替身与单测全过。

## 第二轮

- 起点与终点指纹都是 `e5320688e0875c2c4e500228c1f09d8e25fdfc0f3e27ac2023e3586988901836`（37 个文件）。
- 构建目录 `/tmp/acore2-target`；只写了本记录。

### 结论

- **设计：可以作为实现的依据。** 三份设计没有为本轮改动而改坏。
- **代码：可以推送。** 两条必须改与采纳的三条建议都到位；第一轮成立的部分没有被改坏。

### 两条必须改

1. **`target.up` 的检查顺序：到位。**
   - `service.rs:535-552` 新增 `before_placing`：解析定义 → 单台内存 → 名字占用。
   - `supervisor/targets.rs:765-790` 在 `target_up` 里先读定义并调用 `before_placing`，之后才读 `networks`、`beside`、编号、`net up`。
   - 新测试 `tests/m3_targets_acceptance.rs:303-323`：网络表是 `not a list of networks` 时，坏定义与单台内存超出仍先答 `INVALID_ARGUMENT`，定义正确才遇到网络表的 `INTERNAL`。**对。**
   - 一个很小的残留：`target_driver` 仍在读定义之前建立（`targets.rs:765`）；它只负责工具/交换目录，失败会是 `INTERNAL`。如果要求“定义永远排第一”，可以把建立移到 `before_placing` 之后；本轮测试覆盖的是网络表与别的记录，**不列为必须改**，列为建议。
2. **`targets[].argv` 第一次启动：到位。**
   - `verdicts.rs:1750-1758` 的 `VerifierSite::start` 现在调用 `note_emulator`，只在 `kept.emulator.is_none()` 时写。
   - 替身驱动的命令行加了 `instance=<实例>`；新测试 `m3_verify_run_acceptance.rs:153-198` 用 `repeat: 2` 让第二次执行重新起两台，断言证据里 `server` 的命令行不等于最后一次。**代码路径对。**
   - 测试只断言“不等于最后”，没有直接断言“等于第一次”；代码已经只在空时写，建议把断言改成 `assert_eq!(kept, first)`，更直接。

### 建议

- **`clock_offset_ms`：到位。** `service.rs:834` 改成 `launch_version >= 2 && record.clock_offset_ms != 0` 才给出偏移；接口注释同步为“与真实时间相同（没设过，或偏移 0）时是 null，且命令行没有 `-rtc base`”；`service_m3_tests.rs:208` 断言 `None`。
- **`inputs.target_sha256`：到位。** `verdicts.rs:1084-1090` 的 `targets_sha256` 自己按名字排序，测试 `1988-2005` 给两种输入顺序，结果相同且等于按名字排序的 `<名>\t<摘要>\n` 拼接的摘要。
- **重复项：到位。** `target/wire.rs` 的 `status` 解析对重复的 `disk_errors` 和重复的 `links.nic` 都报 `Malformed`；测试覆盖两处。
- **N9 那条不动**：按任务书的说明，现行写法是读法，不是缺口；接受。

### 回归

- 全工作区测试 **1343 passed / 0 failed / 4 ignored**；比第一轮多 3 条（顺序、argv、clock/重复相关），没有旧测试失败。
- M2 的 `check/v1`、目标迁移、寻址、网络、驱动核对、服务层、执行器、自测、判定与矩阵的既有路径都在这次全量里通过；`check/cells.rs` 仍未被改。
- `targets[].argv` 的真模拟器用例仍未跑（本机没有对应模拟器）；只审阅了测试与替身路径。

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1343 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

**没有。**

### 一句话

**可以推送。**
