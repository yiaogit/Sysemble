# M3-1（接口类型与 check/v2 静态规则）独立验收

- 基线：`4e1629c`；16 个文件按清单核对，指纹 `e2498ac7d2955a2f461c990924e42faf499006391ff891297faefda3f944245e`，与任务给的相同。
- 只读审阅；没有改其他文件，没有起虚拟机，没有下载或安装。

## 结论

**不可以推送。** 类型与静态规则的绝大部分与 N4–N13 对得上，`check/v2` 的 15 个新测试都过，旧证据也能读；但有两处必须改：N4 的 `paused_reason` 没有进 `target.status` 的结果类型，N11 的矩阵证据字段名从契约的 `values` 变成了 `settings`。

## 与契约不符／必须改

### 1. N4：`target.status` 的 `paused_reason` 没有类型

- 契约 N4 第 101 行、N7.2 第 170 行：宿主存储满时 `target.status` 的 `state` 是 `paused`，带 `paused_reason`（`io_error`）。
- API 的 `target.rs:730` 有 `TargetState::Paused`，但 `TargetStatusResult`（同文件 985–1002）只有 `state`、`exit_code`、`stopped_at`、`started_at`、`stages`、`display_mode`、`last_frame_at`、`access`、`checkpoints`，**没有 `paused_reason`**。全文件查 `paused_reason` 也没有。
- 影响：M3-3 实现 `target.status` 时没有字段可填，只能临时加一个契约没写名字的字段，或把 `io_error` 塞进 `detail`；M3-4 的执行器也无法按契约读它。必须加 `paused_reason: Option<PausedReason>`（或等价的枚举），并只在 `paused` 时给 `io_error`。

### 2. N11：矩阵证据的字段名是 `settings`，契约写的是 `values`

- 契约 N11 第 326 行：矩阵证据是 `{"job": …, "cell": k, "cells": n, "values": {…}}`。
- API 的 `evidence.rs:234-239` 的 `MatrixLabel` 是 `job`、`cell`、`cells`、**`settings: Vec<MatrixSetting>`**；序列化出来是 `settings`，不是 `values`，而且形状是数组，不是对象。
- 影响：M3-11 写出的证据清单与契约的字段名/形状不一致；验收按 N11 读 `values` 会读不到。必须把字段改名为 `values`，并用一个按 `<target>.<field>` 索引的对象（或在契约里明确改成 `settings` 数组；两者只能选一个）。

## 六条命令

| # | 命令 | 结果 |
|---|---|---|
| 1 | 格式化检查 | **通过**，退出 0，没有输出。 |
| 2 | 全工作区静态检查（警告即错误） | **通过**，退出 0，`Finished dev profile`。 |
| 3 | 全工作区测试 | **通过**，1280 passed / 0 failed / 3 ignored；`check_v2_tests` 的 15 个都在。 |
| 4 | 桌面端检查 | **通过**，退出 0，`Finished dev profile`。 |
| 5 | 定义校验脚本 | **失败（环境不具备）**：缺依赖的提示。宿主上没有这两个解释器依赖，任务禁止安装，所以这一步**做不到**，不是定义或代码失败。 |
| 6 | 导出并与版本控制比较 | 导出退出 0，写 `spec/api/v1.json`；再导出一次前后摘要都是 `cb42c366707a80623274926edd8d70a3f246a23ed090fcc6076c5fdc60e07498`，**导出是幂等的**。但版本控制里的差异统计是 **385 insertions, 13 deletions**，不是任务期望的 0。 |

第 6 条的差异需要说明：`spec/api/v1.json` 是这次 16 个改动文件之一，**还没有提交**；导出后与工作区那份相同，才是幂等；与 HEAD 的差异正是 M3-1 要加的 385 行、13 行。任务写的“导出的与提交的相同”在这个未提交状态下无法成立。若要求相对 HEAD 为零，必须先把这 16 个文件提交（或把 spec 一起提交）后再跑；这不是导出漂移。

## 逐条核对

### N4 `target/v2`

- `TargetDefinition`（target.rs 199–235）有 `networks: Vec<TargetNic>`、`clock: Option<TargetClock>`，默认空/缺省；`target/v1` 里出现它们时 `problems`（453–464）分别拒绝。**对。**
- `TargetNic.name` 守工位名；`mac` 默认 `default_mac`（target.rs 267–274）：`52:54:00` + SHA-256(`<被测机名>/<网络名>`) 前 3 字节。**对。**
- `is_unicast_mac`（278–286）：六组两位十六进制、首字节最低位 0。**对。**
- `TargetClock`（255–262）：`start` 与 `offset_s` 二选一；`problems`（500–522）检查 RFC 3339 UTC、1970–2099、偏移绝对值不超过 100 年。**对。**
- `TargetState::Paused` 有；**`paused_reason` 没有**，见必须改 1。
- `TargetDefinition::disk_is_writable`（417–425）：0 是主盘（不是 CD 时可写），k 是第 k 块空盘；**对 N7.2**。

### N5 子网与两个保留地址

- `Ipv4Subnet::parse`（net.rs 43–75）：CIDR、前缀 16–29、必须是网络地址；`workspace_address = broadcast - 1`、`probe_address = broadcast - 2`（84–95），`is_target_address` 排除网络、广播、这两个地址。**与 N5“最高给工位、次高给探针”对。**
- `NetworkSpec` 只有 `subnet`；`Networks` 名字由 map 键承担，名字规则在 `problems_with` 里查。**对。**
- `MadeBy` 有 `Agent`/`Check`；`net.create`/`net.rm`/`net.list` 的参数与结果类型有；**但它们还没有登记**（M3-3），符合任务说明。

### N6 链路条件

- `LinkConditions`（net.rs 335–345）：`delay_ms`、`jitter_ms`、`loss_pct`、`direction`；`is_empty` 只看前三个，`problems` 要求至少一个，`jitter <= delay`，`delay <= 10000`。**与 N6 对。**
- `LossPercent` 只接受 0–100、最多一位小数；**与 N6 的百分比口径一致。**
- `LinkFault`（check.rs 169–184）有 `clear`；`clear` 与条件互斥在 `fault_problems`（1294–1305）里检查。**对。**
- `InterfaceStatus` 有 `net`、`mac`、`unplugged`、`conditions`；**对 N6 的读回。**

### N7 故障参数

- `DiskErrorFault`（209–216）：`disk`、`clear`；`disk_is_writable` 判主盘/空盘；**对 N7.2。**
- `MemoryFault`（221–237）：`mb`、`clear`、`timeout`；默认 `BALLOON_DEFAULT_TIMEOUT_S = 120`（target.rs 1586）；`BALLOON_TOLERANCE_MB = 16`（1589）；`mb >= 128`、不超过目标（含矩阵格）在 `fault_problems` 1321–1353。**对 N7.3。**
- `ClockFault`（243–251）：`to`/`by_s`；范围与 100 年在 `fault_problems` 1355–1377；位置在 1379–1394。**对 N7.4。**
- 断电仍只在 `PowerCut`；`FaultStep` 七种；`kind()` 要求恰好一种。**对 N7.5。**

### N9 `check/v2` 静态规则

- `CheckDefinition`（594–614）有 `targets`、`networks`、`matrix`；`check/v1` 出现它们时 `problems_with`（871–881）拒绝。**对。**
- `TARGETS_MAX=8`、`NETWORKS_MAX=4`、`MATRIX_CELLS_MAX=64`、`MATRIX_RUNS_MAX=256`、`MATRIX_VALUES_MAX=16`、`REPEAT_MAX=100`；`matrix_problems` 检查 64 格与 256 次（1214–1227）。**对 N10。**
- 第一步：`check/v2` 跳过开头的 `clock`，第一个非 `clock` 必须是 `boot`；只有 `clock` 也被拒（892–914）。**与 N9 对 M2 L9 的修订对。**
- `clock` 的位置：`fault_problems` 1384–1390 要求“第一次 boot 前，或本台 `power_cut` 后、下一次 boot 前”；`power_cut` 后置 `cut_since_boot`。**对。**
- `target`：多台时每步必须点名；少写、写错、端口断言写 `target` 都有确定的错（919–956、923–927）。**对。**
- `fault_not_applied`：`Reason::FaultNotApplied` 存在；`Outcome` 换算（1569–1572）只对 `FaultMemory` 的 `TIMEOUT` 给这个 reason，不停下。**对 N9/N7.3。**
- `assert port`：`PortCheck`（337–348）有 `net`、`address`、`port`、`expect`、`timeout`；地址必须是目标可用地址（1108–1130）。**对 N9。**
- 七种故障、`check/v1` 只有 `power_cut`、其余故障在 v2（1000–1012）。**对。**

### N10 矩阵

- `MatrixAxes` 保留定义里的键顺序；`matrix_cells`（704–737）按键、按值展开，先变的后展开；`MatrixSetting` 是 `target`/`field`/`value`。**对 N10 的格子顺序。**
- `MATRIX_FIELDS` 是 `image`、`firmware`、`cpus`、`memory_mb`；`matrix_problems` 检查键名、值范围、`targets` 是否存在、只有一台时可省 `<target>.`；**对 N10。**
- `MatrixCellResult`（1776–1787）有 `cell`、`settings`、`verdict`、`reason`、`tally`、`evidence`、`not_started`；**对 N10 的结果。**
- **`MatrixLabel` 的 `settings` 与 N11 的 `values` 不符**，见必须改 2。

### N11 证据

- `EvidenceManifest`（162–197）新增 `targets`、`networks`、`matrix`、`bisect`，都有默认值；旧清单没有这些字段也能读。**对兼容。**
- `TargetRecord`（202–213）有名字、定义摘要、`emulator`、`argv`、`clock_offset_ms`、`interfaces`；`InterfaceRecord` 有 `net`、`mac`；`NetworkRecord` 有 `name`、`subnet`。**对 N11 的被测机/网络。**
- `StepRecord`（1704–1735）新增 `target`、`fault`、`probe`，都有默认/可选；`FaultRecord` 有 `kind`、`readback`、`released`；`BalloonRelease` 有 `at`、`before_mb`、`after_mb`；`ProbeRecord` 有网络、地址、端口、结果、耗时。**对 N11 的步骤/放回/端口。**
- `BisectLabel` 有 `job`、`commit`、`commit_source`。**对 N13/N11。**
- **`MatrixLabel` 字段名/形状不符**，见必须改 2。

### N13 二分

- `BisectRunParams`（bisect.rs 39–58）有 `env`、`good`、`bad`、`build`、`file`、`repeat`、`build_timeout`；`file` 相对 `/work`，`repeat` 1–100，`build_timeout` 1–86400、默认 3600；**对 N13。**
- `BisectStep`（96–111）有 `commit`、`subject`、`build_exit`、`build_ms`、`build_output_tail`、`evidence`、`verdict`、`reason`、`class`；**对。**
- `BisectStatus` 有 `found`、`ambiguous`、`endpoints_invalid`、`cancelled`；`BisectResult` 有 `status`、`first_bad`、`last_good`、`remaining`、`candidates`、`steps`、`leftover`；**对。**
- `BISECT_CANDIDATES_MAX=10000`、`BISECT_VERDICTS_MAX=64`、`BISECT_BUILD_OUTPUT_MAX=64 KiB`、`BISECT_DIR` 指向工具目录下的 `bisect`；**对。**

## 兼容性

- **旧证据**：`EvidenceManifest` 的四个新字段都有 `#[serde(default)]`，旧清单能读；`StepRecord` 的三个新字段也都有默认；`EvidenceSummary.problem` 有默认；旧证据测试（`evidence.rs` 475–481）通过。
- **`check/v1` 的执行行为**：运行时 `check/` 的 v1 执行器不变；`check.run`/`verify.run` 遇到 `check/v2` 当场以 `INVALID_ARGUMENT` 拒绝，直到 M3-4。**没有改 v1 的执行路径。**
- **消息变了的**（错误码仍是 `INVALID_ARGUMENT`）：
  - `target/v1` 的 `apiVersion` 不在两个值里：从“expected `…/v1`”变成“expected `…/v1` or `…/v2`”（target.rs 446–451）。
  - `check/v1` 的 `apiVersion` 不在两个值里：从“expected `…/check/v1`”变成“expected `…/check/v1` or `…/check/v2`”（check.rs 764–769）。
  - `target/v1` 里出现 `networks`、`clock`：过去是 `deny_unknown_fields` 的“unknown field”，现在是 `problems` 的“only a `…/v2` definition may have …”（target.rs 453–464）。
  - `check/v1` 里出现 `targets`、`networks`、`matrix`：同上，从 unknown field 变成“only in `…/check/v2`”（check.rs 871–881）。
  - `check/v1` 的 `assert.port`：从 unknown field 变成“only in `…/check/v2`”（check.rs 1108–1112）。
  - `check/v1` 的 `fault.link`/`unplug`/`plug`/`disk_error`/`memory`/`clock`：从 unknown field 变成“only `power_cut` in `…/check/v1`”（check.rs 1000–1012）。
- 这些变化只改错误消息，不改错误码；对只依赖 `INVALID_ARGUMENT` 的调用者兼容。**有一个行为变化**：原来这些字段在反序列化时就失败，现在先被读入、再由静态规则拒绝；错误消息的字段路径更具体。如果 M2 的某个测试断言了旧原文，需要按上表更新（我在仓库里没有看到这类断言）。

## 代码自己定的、契约没写的

- `Ipv4Subnet::parse` 要求地址是网络地址（host bits 必须为 0）；契约 N5 只说“IPv4 子网（CIDR）”，没有说是否允许写主机地址。建议在 N5 补一句“写网络地址”，否则实现者可能把 `10.80.0.1/24` 当合法。
- `LossPercent` 只接受最多一位小数；契约 N6 只写百分比，没有限制小数位。建议在 N6 明确。
- `LinkConditions::problems` 要求 `jitter_ms <= delay_ms`；契约 N6 的“抖动”没有写这个不等式。建议补一句。
- `MatrixLabel` 用 `settings`；**这不是“代码自己定”，而是与 N11 的 `values` 冲突**，见必须改 2。
- `TargetStatusResult` 没有 `paused_reason`；**这也是与 N4 冲突**，见必须改 1。

## 确认没问题

- **N4 的 target/v2 字段、默认 MAC、单播检查、时钟两种写法/范围、`disk_is_writable`**：都对。
- **N5 的子网解析、前缀 16–29、最高/次高保留、目标可用地址**：都对。
- **N6 的四个字段、至少一个、`clear` 互斥、`jitter <= delay`、`LossPercent` 范围、`InterfaceStatus`**：都对。
- **N7 的七种故障、`disk` 可写、内存范围/默认 120/16 MiB、时钟范围/位置、断电**：都对。
- **N9 的 `targets`/`networks`/`matrix`、`target` 规则、第一步、`clock` 位置、`fault_not_applied`、端口断言、七种故障**：都对；15 个测试覆盖。
- **N10 的 64 格/256 次/16 值/4 字段/格子顺序/结果类型**：都对。
- **N11 的 target/network/step/fault/released/probe/bisect 字段**：除 `MatrixLabel` 外都对。
- **N13 的参数、结果、状态、候选/判定/构建输出上限**：都对。
- **旧证据读得出；`check/v1` 执行路径未变；`check/v2` 在 M3-4 前被拒绝**：都对。

## 必须改

1. **N4：`target.status` 的结果类型缺 `paused_reason`。**
2. **N11：矩阵证据的 `MatrixLabel` 用 `settings`，契约要 `values`。**

## 建议

- 第 6 条命令的“0 差异”在当前未提交状态下做不到；要么把 16 个文件提交后再跑，要么把验收写成“导出前后工作区文件不变”（我这次两次导出的摘要相同）。
- 第 5 条的定义校验脚本缺两个依赖；宿主不能装，建议验收环境预置，或在脚本里给出“缺依赖”的明确退出码/说明。现在只写缺依赖，没有说明是环境问题还是定义问题。
- 给 `Ipv4Subnet::parse`、`LossPercent`、`jitter <= delay` 补上契约文字，见上。

## 第二轮

- 清单换成 `target/reports/tasks/m31-files-2.txt`：18 个文件；指纹 `fc98231163b2d78e87591d0badce34e3b4e4c8fba70738e4a58754fa37a13090`，与任务给的相同。基线仍是 `4e1629c`。
- 只读审阅；没有改其他文件，没有起虚拟机，没有下载或安装。

### 结论

**可以推送。**

### 两条必须改

1. **N4 的状态字段：改到位。**
   - `PausedReason`（target.rs 1019–1025）现在只有 `io_error`，JSON 是 `io_error`。
   - `TargetStatusResult`（target.rs 985–1017）新增 `paused_reason: Option<PausedReason>`（1002–1004），并加上 N8 要的 `interfaces`（1005–1007）、`disk_errors`（1008–1010）、`balloon`（1011–1013）、`clock_offset_ms`（1014–1016）。
   - 五个字段都有 `#[serde(default, skip_serializing_if = …)]`：`None`/空向量不输出。M2 的被测机这几个字段都是空的，所以 `target.status` 的 JSON 逐字不变；`target/service.rs`、`check/fake.rs` 两处构造都填了空值，编译与测试通过。
   - 契约 N4 第 101 行、N7.2 第 170 行要求 `paused` 带 `paused_reason`，现在有类型、有取值、有默认空值；M3-3 只需填实际值。
2. **N11 的矩阵证据：改到位。**
   - `MatrixLabel`（evidence.rs 231–240）现在是 `job`、`cell`、`cells`、**`values: BTreeMap<String, MatrixValue>`**；序列化出来是对象，键是 `<被测机名>.<字段>`。
   - `MatrixLabel::of`（242–260）把 `MatrixSetting` 转成这个对象；只有一台被测机时也写全 `<名>.<字段>`，与 N11 第 326 行和任务说明一致。
   - `MatrixLabel` 的 `values` 是对象而不是数组；旧 `settings` 字段已不存在。

### 三条命令与导出

| 项 | 结果 |
|---|---|
| 格式化检查 | **通过**，退出 0。 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0，`Finished dev profile`。 |
| 全工作区测试 | **通过**，**1281 passed / 0 failed / 3 ignored**（比第一轮多 1 个，矩阵证据的 `values` 测试）。 |
| 导出对比（与工作区，不是 HEAD） | **通过**。导出前摘要 `73b306da513ab063ccfd44e09e482154cf5737631022f15962ebc504dbdf22a2`，导出后相同；`export-api` 退出 0，工作区里那份就是导出结果。 |

第一轮末尾说的“0 差异”在未提交状态下做不到，这一轮按任务更正为与工作区比较；结果一致。

### 其余

- **N4–N13 的其余类型与规则**与第一轮确认的一致；这一轮只改了状态结果字段与矩阵证据字段，没有动 `check/v2` 的静态规则、N5 的子网、N6 的链路条件、N7 的故障参数、N10 的矩阵展开、N13 的二分参数。
- **兼容**：M2 的状态输出逐字不变（新字段为空时不输出）；旧证据的新字段仍有默认值；`check/v1` 的执行路径与错误码未变；错误消息的变化与第一轮“兼容性”表所列相同，这一轮没有新增变化。
- **代码自己定的**：`Ipv4Subnet::parse` 要求网络地址、`LossPercent` 最多一位小数、`jitter_ms <= delay_ms`，与第一轮建议相同；契约 N5/N6 的文字已由主脑在进度里记录/表里写明，这里不再列为必须改。
- **第一轮的环境问题**：定义校验仍缺两个依赖，宿主不装；这一轮任务只要求三条命令与导出，不影响结论。导出与工作区一致，没有额外文件被改。

### 必须改

**没有。**

### 一句话

**可以推送。**
