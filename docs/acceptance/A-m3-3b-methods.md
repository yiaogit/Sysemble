# M3-3b（宿主一侧的六个方法）独立验收

- 起点：`79911cc`；14 个被验文件的指纹 `f6a9443cd0153be38e58d73c54d1d983e2f6a51ec11fe166efb6e25d274fe507`。
- 终点：同一提交；同一指纹。
- 构建目录 `/tmp/a33b-target`；没有起虚拟机；只写了本记录。

## 结论

**不可推送。** 六个方法的骨架、错误码、只读/长任务登记和大部分 N8 规则都在，测试也全过；但有三处实现问题（`target.list` 的坏记录、`target.fault` 的组合、`net.rm` 的写锁）和一处验收缺口（N8 失败表与方向/attach 等大量行没有测试）。

## 与 N8 失败表

| 情况 | 实现 | 测试 |
|---|---|---|
| 多台没给 `--name` | `addressed`/`resolve`，`INVALID_ARGUMENT` 列出名字 | `target.status` 测了；`target.link`/`fault` 没单独测 |
| 点名的被测机不存在 | `NOT_FOUND` | `target.link` 的 `missing` 测了 |
| 名字已占用 | M2 的 `up` 已有 | 不在本包新增 |
| 定义网络不存在 | M2/核心的 `up` 已有 | 不在本包 |
| 内存之和放不下 | M2/核心的 `up` 已有 | 不在本包 |
| 被测机不在运行 | `link`/`fault disk`/`fault memory` 的 `TARGET_EXITED` | **没有测试** |
| 被测机在运行而 `fault clock` | `BUSY`、`next` 指向 `down --keep` | **没有测试** |
| 没接这个网络 | `link` 的 `INVALID_ARGUMENT` | 测了（`wan`） |
| 盘序号不存在/只读/光盘 | `fault disk` 的 `INVALID_ARGUMENT` | 测了（`1`） |
| 气球 `--mb` 越界 | `fault memory` 的 `INVALID_ARGUMENT` | 测了（4096） |
| 气球超时 | `TIMEOUT`、带实际大小、请求保留 | 测了 |
| 网络名/子网/前缀/重叠/attach 路由 | `net.create` 的 `INVALID_ARGUMENT` | 只测了同名不同子网；**第五个、前缀、管理网重叠、attach 路由都没测** |
| 还有人接着网络 | `net.rm` 的 `BUSY` 列出使用者 | 测了 |
| 网络名不合规 | `net.create` 的 `INVALID_ARGUMENT` | **没有测试** |
| 网络不存在 | `net.rm` 的 `NOT_FOUND` | 测了 |
| 工位不存在/归档 | `net.*` 的 `NOT_FOUND`/`PROTECTED`；`net.list` 照常 | **没有测试** |
| 工位不在 ready | `net.create` 的 `BUSY` | **没有测试** |
| 工位启动/恢复 | `net.rm` 的 `BUSY` | **没有测试** |
| 用户接管 | `net.create`/`net.rm` 的 `USER_IN_CONTROL`；`net.list` 照常 | `net.create` 测了；`net.rm`、`net.list` 没测 |

## 逐项

### `target.list`

- 只读、用户接管时照常回答：测试覆盖。
- ready 时逐台问驱动：代码会问；驱动错误时退回记录状态。
- **工位停着/不 ready**：用记录状态；未归档工位可列。
- **坏记录**：`targets.rs:830-835` 在 `record` 读不了时返回 `INTERNAL`，整个列表失败。M2 的规矩是“记录读不了就当作没有”，不应让一台坏记录挡住其它台。**必须改。**
- **测试缺口**：没有“一台记录坏、其它台仍列出”的用例。

### `target.link`

- 三个方向、`clear`、`unplug`、`plug` 的实现都在 `Target::link_change`；本包测试只做了默认方向的 `delay_ms=100` 和 `clear`/`unplug`/`plug`，**没有 `to`/`from`/`both` 三个方向**，也**没有“不在运行 → `TARGET_EXITED`”**。
- 回执是接口现在样子；`action()` 的“至少一个条件”“互斥”都在。
- **测试缺口**：三个方向、不运行两种；加上后 N8 的那两行才算有覆盖。

### `target.fault`

- **命令**：平铺选项是任务书允许的退路；报告写明了确切形式。
- **恰好一种故障**：`targets.rs:914-926` 的 `kinds`/`clock_kinds` 大体对，但**`--clear` 加 `--memory-mb`** 被当成一种（`memory_mb` 计数 1，`clear` 的额外项因 memory 存在而为 0），进入内存分支后 `if params.clear` 使用完整 `memory_mb`，把用户给的 `--memory-mb` **静默忽略**。这应当是两种动作，拒绝。
- **`--timeout` 加 `--disk-error` 或 `--clock-*`**：`timeout` 被接受并忽略；按 N8，`timeout` 只属于内存。应拒绝。
- **`--clear` 加 `--clock-*`**：`kinds` 会变成 2（clock 1 + clear 1），已拒绝；这一项对。
- **气球**：到位、超时带实际大小、请求保留、`clear` 都测了；`clear` 的回执 `target_mb=memory_mb` 是类型上唯一能表示“放回全部”的方式，可接受。
- **等待期间占着“被测机调用”锁**：`with_target` 整个闭包持锁，最长 120 秒；期间 `target.status`、`target.ui` 等也会拿到 `BUSY`。M2 的 `target.up` 也持锁，N8 没有要求内存等待期间让出；**记为“可接受但要知道”**，不列必须改。
- **测试缺口**：`clock_to`（只测了 `clock_by_s`）、运行中 `clock` 的 `BUSY`、`disk`/`memory` 不在运行的 `TARGET_EXITED`、`--clear`+`--memory`、`--timeout`+非内存。

### `net.*`

- `net.create`：名字/子网用 `NetworkBook::refusal`；第五个 `BUDGET_EXCEEDED`；`--attach` 读工位路由并拒绝重叠；先登记再 `net_up`，失败撤登记并试 `net_down`；写登记在 `begin_target_call` 锁里。**实现方向对。**
- `net.rm`：`users_of` 非空 `BUSY` 列出；**归档由 `resolve_for_operation` 拒绝（`PROTECTED`）**；启动/恢复等状态 `BUSY`；ready 时先 `net_down`（`running` → `BUSY`）再删。**但工位停着时 `save_networks` 在 `begin_target_call` 之外执行（`nets.rs:169-199`）**，与任务书“登记的写都在被测机调用锁里”不符；同时停着的工位在另一个 `target.*` 调用改 `networks.json` 时没有互斥。**必须改。**
- `net.list`：`resolve_existing`，停着/归档都回答；用户、使用者来自 `users_of`。
- **测试缺口**：第五个、子网前缀、管理网/网络重叠、attach 路由重叠、网络名不合规、归档、创建/恢复中、`net.rm` 的 `USER_IN_CONTROL`、`net.list` 归档。
- **`net create` usage 顺序**：报显示 `[<N>] --subnet <CIDR> [--attach] <网>`；实际解析仍接受 `net create dev lan --subnet ...`。测试没有直接从命令行解析这一行；建议加一个 CLI 解析用例。
- **`--loss`**：`registry_cli.rs` 把字符串转为 JSON 数字；实现方向对，测试里没有覆盖 0.5 这类小数。

### 提示里的 `--name`

- `reach.rs:408-439`、`saves.rs:84`/`218`、`screen.rs:198`、`wait.rs:374` 都用了 `store.name_option()`；`main` 为空选项，M2 输出不变；非 `main` 带 `--name`。**对。**
- 没有专门的测试检查这些消息里的 `--name`；建议加一条。

### 登记与命令行

- 六个方法都有 `read_only`/`long_running` 标记；`target.list`、`net.list` 只读；错误清单与实际返回码大体一致。
- `target.fault` 的 usage 是平铺选项；`net create` 的位置参数顺序在 usage 里显示得容易误读，但解析可用。
- **测试缺口**：`--help` 的 usage 行没有断言；`net create <工位> <网> --subnet` 没有从命令行解析的测试。

### 不越界

- 接口的 `target.rs` 的差异 只有 `TargetLinkParams`/`TargetFaultParams` 的 `MethodParams` 实现，没有改字段与类型。
- `acceptance_runtime.rs` 只把新方法从未实现名单里拿掉。
- M3 核心的既有文件没有被改坏（`supervisor/targets.rs` 是加方法；`spec` 是导出；`target.rs` 只加 trait 实现）。
- **对。**

## 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1346 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

## 必须改

1. **`target.list` 一条坏记录让整个列表 `INTERNAL`**（`supervisor/targets.rs:830-835`），违反 M2“记录读不了就当作没有”。
2. **`target.fault` 的参数组合**：`--clear` + `--memory-mb` 被接受且静默忽略 `--memory-mb`；`--timeout` 与 `--disk-error`/`--clock-*` 同用被接受并忽略。应拒绝并给 `INVALID_ARGUMENT`。
3. **`net.rm` 在工位停着时写 `networks.json` 不在“被测机调用”锁里**（`supervisor/nets.rs:169-199`），与任务书“登记的写都在锁里”不符。
4. **N8 失败表与已列规则缺测试**：至少补 `target.link` 三个方向与不运行、`fault clock` 运行中 BUSY、`fault disk/memory` 不运行、第五个网络、网络名/前缀/管理网/attach 路由、归档、启动/恢复中的 `net.rm`、`net.rm` 的用户接管、`target.list` 的坏记录；以及 `--loss` 小数与 `net create <工位> <网> --subnet` 的 CLI 解析。

## 建议

- `target.fault` 平铺选项虽然被任务书允许，但 `--clear` 与 `--memory-mb` 的语义容易误读；建议把 `clear` 的可用组合写进 usage 与帮助，并在参数检查里明确。
- 内存等待期间持锁 120 秒；如果以后要让 `target.status` 在此期间可用，可以把轮询放到锁外，或把 `target.status` 改成只读快照。
- 补一条 `target.list`/`net.list` 在用户接管下的独立断言（现在只有 `target.list`/`net.list` 在读，`net.rm` 未测）。

## 第二轮

- 起点与终点指纹都是 `aa407009bdb05cbac3fed1c5ca3f7d7f1fee17595805b176252cd2ee553a7b5a`（15 个文件）。
- 构建目录 `/tmp/a33b2-target`；只写了本记录。

### 结论

**不可推送。** 第一轮 4 条与主脑的第 5 条都改到位，行为测试也补齐了；还剩两处验收缺口：`target fault` 的逐项帮助仍写“`--memory-mb` 配 `--clear`”，与新的“六种组合”相反；`--clock-to` 的成功路径与 `net.rm` 在启动/恢复中的 `BUSY` 没有直接测试。

### 第一轮 4 条与第 5 条

1. **`target.list` 坏记录：到位。** `targets.rs:830-835` 对 `record` 读不出来的那一台 `continue`；测试 `bad_target_record_is_skipped_and_net_validation_and_takeover_follow_n8` 写坏 `a/target.json`，列表只返回 `b`。
2. **`target.fault` 六种组合：到位。** `targets.rs:914-935` 显式检查：
   - `--clear` + `--memory-mb` → `INVALID_ARGUMENT`；
   - `--timeout` 与 `--disk-error`/`--clock-*` → 拒绝；
   - `--clear` + `--clock-*`、两个时钟、空参数、两种以上 → 拒绝。
   测试 `link_directions_and_stopped_targets_and_fault_combinations` 覆盖七种拒绝组合，原有气球/时钟测试保留。
3. **`net.rm` 的写锁：到位。** `nets.rs:167-170` 在任何状态分支之前取 `reserve_shared` 与 `begin_target_call`；停着删登记也在锁里。测试 `net_rm_removes_a_registration_when_the_workspace_is_stopped` 覆盖。
4. **补测试：大部分到位。** 新增 9 个测试，覆盖 `to`/`from`/`both`、`TARGET_EXITED`、`clock_by` 运行中 `BUSY`、`clock_to` 的**拒绝**、`disk`/`memory` 不运行、第五个网络、网络名/前缀/管理网/attach 路由、归档、用户接管、坏记录、`--loss 2.5`、`net create` 的 CLI 解析、提示里的 `--name`。
5. **内存等待不占锁：到位。** `targets.rs:944-1000` 先一次短 `with_target` 发请求；每一次 `balloon(None)` 各自一次短 `with_target`；两次读数之间不持锁；最后一次短调用取 `status`。超时/容差/`TARGET_EXITED` 不变。测试 `target_fault_memory_does_not_hold_the_target_call_lock_while_waiting` 在等待期间用另一连接 `target.status` 成功。

### 剩余问题

1. **`target fault` 的逐项帮助与六种组合相反。**
   - `TargetFaultParams` 的 `--memory-mb` 帮助仍写“配 `--clear` 放回全部内存”；`--clear` 帮助仍写“撤销 disk-error 或 memory（与对应选项同用）”。
   - 但实现只接受 `--clear` 单独（放回内存）或与 `--disk-error` 同用；`--clear` + `--memory-mb` 被拒。用户照帮助做会得到 `INVALID_ARGUMENT`。
   - 任务第 3 条要求帮助写出六种可用组合；顶层 description 写对了，逐项帮助没跟上。**必须改。**
2. **`target.fault --clock-to` 的成功路径没有测试。**
   - 测试里只有 `clock_to` 的“两种时钟同给 → 拒绝”；没有“停着时 `--clock-to` 成功、`status.clock_offset_ms` 是目标时间与真实时间之差”。
   - 任务第 4 条明确要 `fault --clock-to`；**必须补**。
3. **`net.rm` 在工位启动/恢复中的 `BUSY` 没有直接测试。**
   - 实现按 `record.state` 的 `creating`/`starting`/`restoring` 返回 `BUSY`；报告也承认“尚未直接构造”。
   - 任务第 4 条要求这一行；**必须补**一个替身/状态注入的用例，或明确说明为什么不能构造并加一个单元测试覆盖状态匹配。

### 回归

- 全工作区 **1354 passed / 0 failed / 4 ignored**；第一轮的 list/link/fault/net 路径都仍过。
- 格式化、全工作区静态检查、接口导出都比对通过。
- M3 核心与接口类型未被改坏；`target.rs` 仍只加 `MethodParams`。

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1354 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

1. **`target fault` 的 `--memory-mb` 与 `--clear` 逐项帮助仍写“可以同用”，与实现的六种组合相反**（`registry.rs:840-886`）。
2. **`target.fault --clock-to` 的成功路径没有测试**（任务第 4 条）。
3. **`net.rm` 在工位启动/恢复中的 `BUSY` 没有直接测试**（任务第 4 条）。

### 建议

- 内存等待已经拆成短调用；如果 `target.status` 在等待期间也要读气球实际值，`status` 的 `balloon.actual_mb` 会随每次短调用更新，已够用。
- `net.rm` 的启动/恢复测试可以用与现有归档测试相同的替身状态注入，不必改核心状态机。
- 顶层 `target fault` description 的六种组合可以直接作为逐项帮助的引用，减少两处再次漂移。

## 第三轮

- 起点与终点指纹都是 `80d6f5892923b8d92ac20ba902edf9cb468ef14a362b22e7e00b4e2eeb9b62fb`（15 个文件）。
- 构建目录 `/tmp/a33c-target`；只写了本记录。

### 结论

**不可推送。** 帮助文字与 `net.rm` 启动/恢复测试都到位；但 `target.fault --clock-to` 的**成功路径测试仍然不存在**，与补做说明不符。

### 1. `target fault --help`

构建目录里的二进制、临时数据目录下的原文（已去掉命令名）：

```text
对被测机制造存储写错误、内存压力或拨表。

只接受这六种组合：`--disk-error <序号>`；`--disk-error <序号> --clear`；`--memory-mb <MiB> [--timeout <秒>]`；`--clear [--timeout <秒>]`（放回内存）；`--clock-to <时间>`；`--clock-by <秒>`。其余组合为 `SYSEMBLE_INVALID_ARGUMENT`。磁盘和内存故障要求被测机在运行；拨表只在其停止时可行。

usage: <工具> target fault [<N>] [--name <被测机>] [--disk-error <序号>] [--memory-mb <MiB>] [--clock-to <UTC 时间>] [--clock-by <秒>] [--clear] [--timeout <秒>]

  --disk-error <序号>          …组合见 target fault 总说明
  --memory-mb <MiB>           把气球收到这么多 MiB
  --clock-to <UTC 时间>       下次启动时硬件时钟读到这个 RFC 3339 时间
  --clock-by <秒>             在现有偏移上加这么多秒，可以是负的
  --clear                     单独给：放回全部内存；与 --disk-error 同给：撤掉那块盘的写错误 (false)
  --timeout <秒>              气球到位的时限，1–3600 秒 (120)
```

- 总说明逐字列出六种组合；`--memory-mb` 不再提 `--clear`；`--clear` 写清“单独”与“与 disk-error 同给”；`--timeout` 只写气球。
- **没有一句会把人引到被拒的组合。** 帮助文字**到位。**

### 2. `--clock-to` 的成功路径：还没有测试

- 全仓搜索只有 `clock_to` 的**拒绝**用例（`clock_to` 与 `clock_by` 同给、`clock_to` 与 `clear` 同给），以及 `change.rs`/`service_m3_tests.rs` 里对 `ClockChange::To` 的单元调用。
- `target/reports/m3-3b/report.md` 的“补做二”说在 `target_list_link_and_faults_answer_through_the_socket` 里把目标停掉后调用 `clock_to`、用 `parse_utc_seconds` 算期望值并断言误差 ≤5 秒；**实际文件里没有这段**（`m3_methods_acceptance.rs` 没有 `parse_utc_seconds`，也没有成功调用 `clock_to` 后读 `status.clock_offset_ms` 的断言）。
- 任务第 2 条要求“`--clock-to` 的成功路径测试真的存在、断言的是该断言的”。**必须补。**

### 3. `net.rm` 启动/恢复中的 `BUSY`：到位

- 新测试 `net_rm_is_busy_while_the_workspace_is_creating_starting_or_restoring` 用“停运行时、改记录、再起”的办法注入 `creating`、`starting`、`restoring` 三种状态，经套接字调用 `net.rm`，三次都是 `SYSEMBLE_BUSY`。
- 实现 `nets.rs:185-193` 在这三个状态返回 `BUSY`；测试看到的是该断言。**对。**

### 4. 回归

- 全工作区 **1355 passed / 0 failed / 4 ignored**；第一、二轮成立项仍过。
- 格式化、全工作区静态检查、接口导出比对通过。
- M3 核心与接口类型未被改坏；`target.rs` 仍只加 `MethodParams`。

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1355 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

1. **`target.fault --clock-to` 的成功路径测试不存在**：报告里描述的那段测试没有落到 `m3_methods_acceptance.rs`；需要补“停着时调用 `--clock-to`，读回 `status.clock_offset_ms`，与目标时间减当前真实时间的误差 ≤ 一个明确的门限”。

### 建议

- 这条补上后，`--clock-to` 与 `--clock-by` 两条时钟路径就都有成功覆盖。
- 建议把成功用例写成独立测试函数，不要只塞进已有的长测试，失败时更容易定位。

## 第四轮

- 起点与终点指纹都是 `d3997f7b75ba2ab6c5ac50a16a65e7e945212122f4ead6c81fb2a12844b45c9e`（15 个文件）。
- 构建目录 `/tmp/a33d-target`；只写了本记录。

### 结论

**可以推送。没有必须改的。**

### 测试核对

测试文件的 539–580 行有 `fault_clock_to_on_a_stopped_target_sets_the_offset_to_that_time`：

- 建工位、起一台、`target.down --keep` 停下；
- `let to = "2030-01-01T00:00:00Z"`，用接口的 `parse_utc_seconds` 算 `target_ms`；
- 在调用前后各取一次真实时间 `before`/`after`，调 `target.fault` 的 `clock_to`；
- 读 `target.status`，确认 `state == stopped`，取 `clock_offset_ms`；
- 断言 `target_ms - after - 1000 <= offset <= target_ms - before + 1000`，即“目标时间减调用时刻”的误差上限 1 秒；
- 再断言调用回答里的 `clock_offset_ms` 与 status 的偏移相差不超过 1000 ms。

**会在实现错时失败**：

- 把 `clock_to` 那一支改成什么也不做，`status.clock_offset_ms` 会是 `null`，`as_i64().unwrap_or_else(panic)` 直接失败；即使回答回退成 0，范围断言也会因为 2030 年与当前时间差而失败。
- 把偏移算成“加”而不是“减”、或算错秒/毫秒，范围断言同样失败。
- 只看“回答成功”不够，这个测试同时核对了 status 与回答两个值。

### 回归与检查

- 全工作区 **1356 passed / 0 failed / 4 ignored**（比第三轮多这条测试）；第三轮及更早成立项仍过。
- `target fault --help` 仍是第三轮核对的六种组合文本；`net.rm` 启动/恢复测试仍在。
- 没有发现新的代码或帮助问题。

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1356 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

**没有。**

### 建议

- 无需再改。若以后 `clock_offset_ms` 改成“与真实时间相同就报 null”，这条测试在 2030 年的目标上仍会得到非零偏移，语义不变。
