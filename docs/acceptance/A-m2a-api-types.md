# M2-A 接口类型独立复核

对象：`crates/sysemble-api/src/methods/target.rs`、`check.rs`、`evidence.rs`、`error.rs`、`spec/api/v1.json`、`tests/spec_contract.rs`，以及 `docs/plan/M2-contract.md` L4–L11。只读核对；另外在 `/tmp` 的副本里跑了五项改坏试验；源文件未改，也没有起虚拟机。平台检查报告已出现，基线 `cargo test -p sysemble-api` 为 **66 passed / 0 failed**；全工作区报告为 623 passed（比预期多 6，失败仍为 0）。

## 一、类型与契约逐条对照

### 1. L4 被测机定义、校验与脱敏

**对得上的部分：**

- `TargetDefinition` 有 `apiVersion`、`image`、`arch`、`firmware`、`cpus`、`memory_mb`、`display`、`disks`、`boot_timeout_s`、`access`；默认值方法给出 2 CPU、2048 MiB、`uefi`、显示开、300 秒（`target.rs:193-217`）。
- `TargetDisk` 的空盘/现成镜像二选一、现成镜像必须 `readonly: true`、空盘不能再写 `readonly`，都由 `problems` 检查（`:255-284`）。
- `aarch64` 只能 `uefi`、`access` 的 ssh/serial 二选一、ssh 的 password/key 二选一、空用户名、空密钥路径、端口 0 都有检查（`:237-315`）。
- `memory_problem` 按宿主内存减 512 MiB 计算，并把宿主内存、保留量、可用上限三个数都写进消息（`:319-330`）；与 L4 一致。
- `redacted` 把 ssh 密码和串口密码改成 `<redacted>`，保留私钥路径；私钥路径被 `referenced_files` 收进清单（`:332-364`）。
- 路径判定：工位 `/work` 一侧拒绝空、绝对路径、`..`、NUL；被测机一侧要求绝对路径、拒绝 NUL（`:181-191`）。
- `TargetDisk`、`SshLogin`、`SerialLogin`、`TargetAccess`、`TargetDefinition` 都有 `deny_unknown_fields`；L4 的未知字段被拒。

**契约没有逐字写、类型却已经强制的值：**

- `cpus` 限 1–8（`:240-242`）；契约只写默认 2。
- `memory_mb` 最低 128（`:243-248`）；契约只写默认 2048 和“不超过宿主内存减 512”。
- `boot_timeout_s` 限 1–3600（`:249-254`）；契约只写默认 300。
- 空盘 `size_gb` 限 1–1024 GiB（`:259-261`）。
- `TargetSerialParams.tail` 限 1–10000（`:835`）。
- 所有步骤的 `timeout` 限 1–3600（`check.rs:261-268`）；契约只给默认值，L11 只给 `after_s` 上限 3600。
- 这些不是“字段类型细节”，是会改变合法输入的取值范围；见第二节第 (3) 条。

**契约写了、类型里没有的：**

- L4 说 ssh 端口默认 22；`SshLogin.port` 是 `Option<u16>`，没有默认方法，`problems` 只在 `Some(0)` 时拒绝。默认 22 只能由运行时补；类型本身没有体现。字段细节可以留给运行时，但应写明。
- L4 说口令是必填的字符串；串口和 ssh 的空口令在 `problems` 里没有被拒绝。若空口令应当无效，这是一个漏检；若允许，契约要说明。
- L4/L5 说 `target.up`、`check.run`、`verify.run` 的 `file` 以及检验定义里的 `target` 都相对于工位 `/work`；`CheckRunParams::semantic_checks` 检查了 `file`（`check.rs:809-816`），`CheckDefinition.problems` 检查了 `target`（`:308-313`），但 `TargetUpParams` 没有对应的语义检查，`file` 可以带绝对路径或 `..`（`target.rs:594-609`）。这是本包里唯一一条“契约说了路径规则，参数类型没有卡住”的入口。
- `copy` 的方向与路径由 `copy_direction` 检查（`:987-1032`），但没有任何测试直接覆盖它；见第三节。
- L9 的解析拒绝里有一条“`copy` 的 `src` 超过 64 MiB”。`CheckDefinition::problems` 注释自己说文件大小要靠运行时看（`check.rs:296-299`），所以类型层没有、也不可能检查；这必须由开始执行前的预检保证。契约写的是“解析时拒绝”，实现层面是“开始前预检”，两者要在文档里统一，否则验收会按解析测试去查。

**类型里有、契约没写的：**

- `TargetStatusResult` 多出 `access` 与 `checkpoints`（`:691-695`）；L5 只要状态、退出码/时间、阶段、显示模式、最后一帧。多给只读信息不改变语义，但属于字段扩展。
- `TargetUpResult`、`TargetDownResult`、`TargetWaitResult.waited_ms`、`TargetUiResult.mode/note`、`TargetFrameResult.width/height`、`TargetExecResult.channel/dropped`、`TargetCopyResult.sha256`、`TargetDiffResult.job` 都是 L5 未逐字写出的结果字段。L5 开头允许“字段细节以类型为准”，这些可以按字段细节接受，但 `EvidenceManifest` 的 `protection` 允许 `self_test` 这一点不同（见 L10）。

### 2. L5 方法表

- `target.rs` 覆盖 12 个 `target.*` 方法的参数/结果：up、down、status、wait、ui、frame、serial、input、exec、copy、checkpoint、restore、diff；`check.rs` 覆盖 check.run/verify.run 的参数、`CheckResult` 与 `CheckRunStarted`；`evidence.rs` 覆盖 list/get/verify 与清单类型。名字与 L5 一致。
- `target.checkpoint` 复用 `TargetQueryParams`，与 `status`/`ui` 一样只需要工位名；符合“只含工位名的参数类型”。
- `target.frame.region` 是字符串 `x,y,宽,高`（`target.rs:788-794`），并带 `Region::parse/fits`；与命令行的 `--region` 一致。
- `target.exec.argv` 的注释明确“一项原样给 shell，多项逐项加引号”（`:921-923`）；契约没有写这一条，见第二节第 (5) 条。
- `target.copy` 的两个方向、绝对/相对路径、`copy_direction` 的语义与 L5 一致。
- 方法没有登记进 `registry.rs`：`METHODS` 里没有 target/check/evidence；因此命令行与指南不会列出。主脑说明的原因（登记必须连同处理函数）成立；这包不是“可用方法”的交付。
- `ErrorCode::SysembleTargetExited` 已加入枚举、`ALL`、字符串、退出码 78、不可重试（`error.rs:50,73,96,131`）；`spec_contract.rs:79` 有对应行；导出文件与测试一致。L5 只写“新增一个”，没有写 78/不可重试；见第二节第 (2) 条。
- `TARGET_EXITED` 的 `next` 字段是 `ErrorBody` 的 `Option<String>`；L5 说每个错误都带 `next`，但“总能给出下一步”只能由每个处理函数保证，类型没有强制非空。这是既有 M1 结构，不是本包新增的漏洞。

### 3. L6、L7

- `TextSource` 只有 serial、textbuf、ocr；`is_exact` 只有 ocr 为假（`target.rs:409-425`），与 L6 的精确性一致。
- `DisplayMode` 为 text/graphics/none；`Stage` 六段且有序；`ScreenCell` 九格；`InputSink` keyboard/serial；`FrameInfo` 摘要、尺寸、时间；`Region` 裁剪与边界检查；`TargetUiResult` 的 60 行上限由 `UI_MAX_LINES` 表达，结果有 `omitted_lines`。
- `target.serial` 的结果有去掉控制序列的文字与偏移；`target.input` 结果只表示发出；`target.exec` 结果两路输出、截断字节数、耗时、通道；都与 L5/L6 对得上。
- 键名表：`NAMED_KEYS` 是函数键、方向键、F1–F12 等；`is_key_name` 允许单个小写字母/数字，或按 `ctrl-`、`alt-`、`shift-` 顺序的前缀（`:531-587`）。L6 说“完整的表在 sysemble-api”，所以这是字段细节，不是契约改动。
- 唯一一个类型没写死、要靠运行时的点：L6 说文本模式 25 行、输出不超过 60 行、识别超时 5 秒、帧间隔 1 秒、帧保留 50 张；这些常量/行为没有在结果类型里表达，属于执行器细节。

### 4. L9 检验定义与三值判定

**L9 第三张表（方法的错误 → 步骤结果）逐行核对：**

| L9 行 | `outcome_of_error` | 判断 |
|---|---|---|
| `TIMEOUT`：wait、copy、assert exec、assert file_sha256、fault when_serial → fail | `Wait/CopyInto/CopyOutOf/AssertExec/AssertFileSha256/FaultWhenSerial` → `FAIL`（`check.rs:595-602`） | 一致 |
| `NOT_FOUND`：copy 的 from、assert file_sha256 → fail | `CopyOutOf`、`AssertFileSha256` → `FAIL`（`:603-605`） | 一致 |
| `INVALID_ARGUMENT` 没有 access/通道做不了 → inconclusive/no_access | 只在 `CopyInto/CopyOutOf/AssertExec/AssertFileSha256` 且 `InvalidArgument::NoAccess`（`:606-610`） | 一致 |
| `GUEST_UNREACHABLE` 同上 | 同样四个动作 → `NoAccess`（`:611-613`） | 一致 |
| `TARGET_EXITED`：wait、input、copy、fault、assert text/exec/file → target_exited | 表列动作全部 → `TargetExited`；另加 `Boot`（`:614-629`） | 与“boot 特殊行”一致 |
| `INVALID_ARGUMENT` 取出的文件超过 64 MiB → tool_error | 没有专门动作，落到“其余” → `ToolError`（`:631`） | 一致；只在 copy from 会实际发生 |
| 其余任何错误 → tool_error | 默认 `ToolError` | 一致 |
| 任何步骤 `CANCELLED` → cancelled | `SysembleCancelled` 全局返回 `Cancelled`（`:630`） | 与整体判定相容 |
| boot 的 `TARGET_EXITED` → target_exited | `Boot` 在 target-exited 列表（`:617`） | 与 L9 boot 行一致 |

**结论：第三张表的两处表外处理（boot 的 `TARGET_EXITED`、任何步骤的 `CANCELLED`）都与前两张表和整体判定相容。** 没有发现行级反例。

**一次执行的整体判定：**

- `run_outcome` 先空表 → `NotRun`；有 fail → fail；否则第一个 inconclusive 的 reason；否则有 assert → pass，没有 assert → `NoAssert`（`:646-664`）。与四条整体判定一致。
- `Tally::verdict`：有 fail → fail；否则有 inconclusive 或 pass 为 0 → inconclusive；否则 pass（`:686-710`）。与重复的汇总一致；零次重复也落到 inconclusive。
- **唯一不符：`Reason::stops_the_run` 把 `NotRun` 也算成“停止后续步骤”（`:507-517`）。** L9 第 3 条只写 `target_exited`、`verifier_memory`、`cancelled` 三种之后不再执行；`runs_after` 也把 `NotRun` 返回 false（`:669-675`），测试还专门把 `NotRun` 断言成 false（`:1264-1271`）。`NotRun` 只会在已经停止之后产生，所以“后面的步骤不再执行”这个传播结果本身不错；但函数和测试把契约写成了四种，而不是三种。要么去掉 `NotRun` 的判断，由执行器不再调用它；要么把 L9 改成四种并说明 `NotRun` 只是传播态。这是**必须处理的契约/代码不一致**，不是纯字段细节。

**解析时就拒绝的规则：**

- 已覆盖：未知步骤/未知断言（serde 拒绝）、缺参数（wait/input/copy/fault/assert 的 exactly-one 检查）、`repeat` 1–100、`display:false` 的画面类步骤、串口 `input` 的 key、第一步不是 boot、空 steps、`target` 路径、`apiVersion`、断言 file_sha256 的绝对路径与小写 64 位、exec 空命令、非 exec 的 `expect_*`/`timeout`、fault 的 `timeout` 只与 `when_serial` 同用、fault 的 after_s/ when_serial 二选一（`check.rs:300-468`）。
- **漏了一条：`copy` 的 `src` 超过 64 MiB。** `problems` 只检查方向/路径，不检查文件大小；类型注释把大小推给运行时。L9 把这条列在“解析时就拒绝”，因此要么在执行器开始前的预检里返回 `INVALID_ARGUMENT` 并写清“解析”实际是“开始前”，要么修改 L9 的措辞。不能既写“解析时”又没有这一层。
- **多拒的：** `CheckDefinition.problems` 还拒绝了 `copy` 的超时范围、`wait`/`assert`/`fault` 的超时超出 1–3600、`assert exec` 空字符串、`file_sha256` 的路径/摘要格式；这些在 L9 的解析段没有逐字列，但多数能从步骤参数表推出。超时上限是真正的契约扩展（第 (3) 条）。
- `display:false` 时 `input` 只拒绝键盘；串口 `type` 仍允许；与 L6 一致。
- 没有断言的定义不拒绝，整体判 `no_assert`；与 L9 规则 4 一致。

### 5. L10 证据

- `EvidenceManifest` 覆盖：id、创建时间、任务、工位、输入（文件摘要/大小、检验定义摘要、被测机定义原文摘要、基础镜像、运行时版本、模拟器版本/机型/加速/架构）、环境 `simulated`、保护级别、可选来源、整体判定/原因/汇总/每次运行、限制、上一条证据（`evidence.rs:150-176`）。没有本证据自己的摘要，符合 L10。
- `evidence_listing` 按相对路径字节序排序，每行“SHA-256 + 两个空格 + 路径 + 换行”，再让调用方对整段做摘要（`:42-53`）；测试覆盖排序、两空格、空输入、改文件/改名/加文件（`:289-327`）。
- `evidence_seal_summary` 精确为 `verdict=… workspace=…`；`EVIDENCE_SEAL_METHOD` 为 `evidence.seal`（`:17-19`、`:55-64`）。
- `EvidenceInputs.files` 的 `InputRole` 有 image/disk/key/copy_src；`target_sha256` 注释明确是脱敏前的原文摘要，`target.yaml` 本身是脱敏副本（`:106-120`）。与 L4/L10 一致。
- **类型缺口：** `EvidenceManifest.protection` 用 `Protection`，而 `Protection` 同时有 `self_test`（`check.rs:716-724`）。L10 说 manifest 的 protection **总是 `sealed`**；类型允许写 `self_test`，只能靠运行时保证。建议用一个只能为 sealed 的清单字段类型，或至少加注释/测试拒绝 self_test 的清单。
- `EvidenceGetResult` 有 manifest、文件列表、链上摘要、宿主目录；`EvidenceSummary` 有列表行；`EvidenceVerifyResult` 有 checked。字段比 L10 简，但 L10 说“字段名以类型为准”；不构成冲突。
- **没有测试**覆盖 `EvidenceGetResult`/`EvidenceSummary`/`EvidenceVerifyResult` 的序列化，也没有测试 `EvidenceManifest` 的 `protection` 只能是 sealed；见第三节。

### 6. L11、错误码与导出

- `PowerCut` 的 `after_s` 与 `when_serial` 二选一、`timeout` 只与 when_serial 同用（`check.rs:388-413`）；`after_s` 超过 3600 被拒。与 L11 一致。
- `SYSEMBLE_TARGET_EXITED` 的 78 与不可重试是接口层的可观察值；L5 只说新增，没有写数值。见第二节第 (2) 条。
- 导出文件包含全部 18 个错误码，但 `METHODS` 里没有 target/check/evidence，因此指南不会描述这些方法；`spec/api/v1.json` 也不会列出它们。**不会向 agent 描述一个可调用的能力**；错误码表里多一行 `SYSEMBLE_TARGET_EXITED`，但它没有挂在任何方法上，读接口的人只能看到“存在这个错误码”，看不到 target.* 的命令。`ErrorCode::ALL`、`spec_contract`、导出摘要三者一致。这一点可以接受；建议在方法登记那一包再加“方法—错误码”的关联测试。

## 二、九个契约未逐字写明的决定

| # | 决定 | 判断 |
|---|---|---|
| 1 | 所有 `/work` 路径相对、拒绝绝对与 `..`；被测机路径绝对；file_sha256 也绝对 | **实际改了契约**：L4 只明说 image/key，L5 只明说 copy，L9 的 `target`/file_sha256 没逐字说。`TargetUpParams.file` 还没有语义检查。应把“全部路径”写进 L4/L5/L9，并给 `TargetUpParams` 补检查；不能只靠模块注释。 |
| 2 | `SYSEMBLE_TARGET_EXITED` 退出码 78、不可重试 | **字段细节**（错误码对象的字段），但它是 agent 可见的 CLI 退出码；应写进 L5 的错误码段或 0005 §4.5，不应只留在代码里。 |
| 3 | cpus 1–8；memory 最低 128；boot/各类 timeout 1–3600；空盘 1–1024 GiB；serial tail 1–10000 | **实际改了契约**：这些都是可导致 `INVALID_ARGUMENT` 的新范围，L4/L5/L9 没有。必须写回契约；否则“字段细节以类型为准”会被用来悄悄收紧可接受输入。 |
| 4 | `NAMED_KEYS` 的键名表、单字母/数字、修饰键顺序 | **字段细节**：L6 明说完整表在 `sysemble-api`；类型就是那张表。 |
| 5 | `target.exec` 一项原样、多项逐项加引号 | **实际改了契约**：L5 只写 `-- <命令>`，没有说多项如何拼接。这是可观察的命令语义，必须写进 L5 或 L6。 |
| 6 | input 的 key 一项或一组；expect_*/timeout 只与 exec；fault timeout 只与 when_serial；空定义拒绝 | **字段细节**：L9 步骤参数表已给出这些组合，解析拒绝段也覆盖“缺参数/配置矛盾”；空 steps 由“第一步必须是 boot”推出。 |
| 7 | 未执行的一次 inconclusive/not_run；not_run 后不执行；零次重复 inconclusive | **契约已写**：L9 第 3、4 条和重复段有；`run_outcome([])`、`Tally::verdict` 与之一致。**但 `Reason::stops_the_run` 多算了 NotRun，见第一节第 4 条。** |
| 8 | region 参数是 `x,y,宽,高` 字符串；status 结果带保存点列表与 access；checkpoint 复用只含工位名的参数 | **字段细节**：region 是命令行语法；status/checkpoint 的字段由 L5 开头允许“类型为准”；多出的只读字段不改变语义。 |
| 9 | 错误码先加进导出文件，方法还没登记 | **不构成能力描述**：指南只遍历 `METHODS`，`target/check/evidence` 都不在表里；导出只多一个全局错误码，没有方法名/参数/CLI。agent 看不到可调用的 target.*。 |

## 三、测试覆盖与五处改坏试验

### 已覆盖的规则

- **target.rs**：最小定义与默认值；契约示例；未知字段；字段级 problems（apiVersion、image 绝对/`..`、aarch64+bios、cpus 0、memory 64、boot 0、空盘二选一、现成镜像 readonly 缺失/false、access 二选一、ssh password/key 二选一、key 绝对）；memory_problem 三个数；ssh/串口密码脱敏与私钥保留；阶段顺序/命名；TextSource 精确性；Region 解析与边界；键名（含修饰键）。
- **check.rs**：契约示例；未知步骤/断言；空/缺参数/矛盾参数；repeat 0/101；display:false 的四类画面步骤；串口 key；parse 的 file_sha256 路径/摘要；exec 无期望时默认 exit 0；referenced_files；L9 第三张表逐行（timeout/notfound/noaccess/guest unreachable/file too large/target exited/其余）；`run_outcome` 的全部四种；`runs_after` 的各 reason；`Tally::verdict`（含零次）；wire names。
- **evidence.rs**：证据编号；清单排序/两空格/顺序无关/空；改文件/改名/加文件；seal summary；manifest 往返（含 origin、limitations、previous 为空、无自身 digest）；三个 params 的示例。
- **spec_contract.rs**：18 个错误码逐行；导出与检入文件一致；指南首末行与所有 CLI 方法；K14 的 CLI 元数据。

### 没覆盖的规则

- **路径**：`is_work_relative_path`/`is_target_absolute_path` 的边界没有直接测试；`copy_direction` 没有测试；`TargetUpParams.file` 没有语义检查或测试；`TargetCopyParams.semantic_checks`/`TargetInputParams.semantic_checks`/`TargetWaitParams.semantic_checks` 没有测试。
- **取值上限**：cpus 9、memory 128 边界、boot 3601、空盘 0/1025、serial tail 0/10001、各类 timeout 0/3601 都没有测试。部分问题只测了低端（cpus 0、boot 0）。
- **方法语义**：`target.exec` 一项/多项 argv 没有测试；`TargetSerialParams` 的 `since` 越界没有；`TargetFrameParams` 的 scale 范围没有；`TargetRestoreParams`/`TargetDiffParams` 的 checkpoint 正则没有。
- **check 解析**：copy src 64 MiB（无法在纯类型测试）；fault timeout 与 after_s 同用；非 exec 的 timeout；exec 空字符串；incoming/outgoing copy 的 from/dst；空 when_serial；空 key 数组；target 路径；apiVersion；wait/copy/assert 的超时上限。
- **结果类型**：`StepRecord`/`RunRecord`/`CheckResult` 没有往返测试；`EvidenceSummary`/`EvidenceGetResult`/`EvidenceVerifyResult` 没有；`EvidenceManifest.protection=self_test` 没有拒绝测试；`RunRecord` 的零步/`Tally` 的 wire 形式没有。
- **证据清单**：重复路径、路径中的换行、非法摘要长度没有测试；正常证据目录名是受控的，风险较低。
- **脱敏**：`TargetDefinition` 的 `Debug` 仍会打印 `password` 字段；没有测试“任何日志/Debug 都不出现口令”。类型本身没有 custom Debug。L4 的承诺是“工具产生的东西里不出现”，这要靠调用方，不是靠 `redacted()` 一个方法。

### 五处改坏试验（在 `/tmp` 副本里）

| 改坏 | 结果 |
|---|---|
| `outcome_of_error` 的 `Wait` 从 TIMEOUT 的 fail 列表删掉 | `a_timeout_is_a_fail_where_the_table_says_so` 失败（65/1） |
| `run_outcome` 去掉 `has_assert` 分支，永远 pass | `the_verdict_of_one_execution` 失败（65/1） |
| `runs_after` 对任何 inconclusive 都返回 false | `which_steps_still_run` 失败（65/1） |
| 脱敏漏掉串口密码 | `redaction_replaces_passwords_and_nothing_else` 失败（65/1） |
| `evidence_listing` 不排序 | `the_listing_sorts_by_bytes_and_uses_two_spaces` 失败（65/1） |

五项都被现有测试抓住，说明这些核心规则不是空转。没有覆盖的规则见上，主要是路径/上限/argv/结果类型的边界。

## 四、S18：串口执行命令

### (a) 与冻结契约是否相容

**不相容。** L4 原文是“若在固定的被测镜像上 20 次里有任何一次取错退出码或输出，就取消这一格”；第一版协议 20 轮里有 3 条输出被控制台消息插入（a1 第 4、a2 第 7、b2 第 17，另有补充 c1 第 3 不计入），设计自己的判断表也写“按契约原话算不成立”。主脑没有先取消、也没有先把契约改成“第二版协议”并复核，而是直接开始 S18b；这一步不符合冻结契约的程序。**S18b 可以作为探索性验证，但不能被当作 M2 串口 exec 的验收依据，也不能让第一版的 3/280 失败自动作废。** 正确顺序只有两种：

1. 现在取消这一格：`serial` 只剩登录，`exec` 一律 `no_access`；以后要恢复，另提契约修改并重新复核。
2. 先修改 L4/D-M2-4，明确“第一版作废，第二版协议是新的验证对象，S18b 是新的验收”，重新复核后再把 S18b 当验收；不能在冻结文本不变的情况下直接换协议。

### (b) 第二版协议能看出的洞

看设计里的 shell：

```
_st=; printf '\n%s-%s\n' <T> B; _so=$( (
<命令原文>
) 2>&1 </dev/null; _sr=$?; printf x; exit "$_sr" ); _sr=$?; _so=${_so%x}; _sc=$(printf '%s' "$_so" | cksum); _st=<T>; printf '\n%s-%s %s\n' <T> S "$_sc"; printf '%s' "$_so"; printf '\n%s-%s %s\n' <T> E "$_sr"
```

- **变量残留：** `_st=;` 在每条命令开始时清空，`_so`/`_sr`/`_sc` 会被后续赋值覆盖；命令在 `( ... )` 子 shell 与命令替换里跑，**不能改外层的 `_so/_sr/_st`**。正常路径没有“上一条的 `_st` 被当成本条”的问题。真正的残留是**上一条命令的 S/输出/E 还留在串口缓冲区**时，下一条已经开始；协议没有规定“开始下一条前必须排空/丢弃旧 token”。随机 `<T>/<U>` 能让工具识别旧行，但如果驱动没有把旧 token 全部过滤掉，旧输出仍可能被拼到新命令的窗口里。设计应明确“只接受当前 token，开始下一条前排空并在 1 秒安静后再发”。
- **命令原文是裸的：** `<命令原文>` 直接嵌在 `( ... )` 里。命令里如果有不配对的 `)`、here-doc、函数定义或 `exit` 之外的 shell 结构，可能破坏包装；这 14 条固定命令没事，但 `target.exec` 的契约是任意命令。需要写清“串口 exec 只接受能安全嵌入这个包装的命令”，否则这是洞。
- **NUL 丢字节：** shell 变量存不了 NUL；`_so` 与 `cksum` 都是在对丢失 NUL 之后的文本算。工具与脚本会“校验通过”，但输出已经不是命令的原始字节。设计已经写了这条限制，**但 L4 不能再说串口 exec 的输出是完整的**；只能保证文本、无 NUL。
- **`cksum` 不是密码学校验：** CRC32 加字节数能发现常见的插入，但没有抗碰撞保证；它证明的是“两段文本的 cksum 相同”，不是“没有被篡改”。对偶然的内核消息足够，对恶意目标不够；目标自己算 cksum，目标可以伪造。
- **`cksum` 本身要有：** 最小被测系统可能只有 POSIX shell，没有 `cksum`（它不是 shell 内建）。设计假定被测机有它；契约的“串口只要求 POSIX shell”没有包含这一条。S18 镜像有，但这是实现前提，不是协议能保证的。
- **大输出占内存：** 整个 `_so` 收在被测机的 shell 变量里；大输出会慢/占内存，只能靠时限。设计已写；这不是“正确性”洞，是能力上限。
- **重打/探询会不会拿上一条结果：** `_st` 在开始时被清空；探询在命令还在跑时打印的是空/旧 `<T>`，工具要求 `<T>` 才能接受，所以不会把上一条当本条。重打使用当前 `_st/_so/_sc`；如果下一条已经开始，旧的重打会带旧 `<T>`，必须由驱动按“只接受当前 token”丢弃。设计没有把这一条写成强制；这是最需要补的。
- **探询的 `_sr`：** 探询行用 `$_sr`；命令还在跑时 `_sr` 可能是上一条的退出码，但 `_st` 已空，工具应拒绝；命令结束后 `_sr` 是当前退出码。这一条与“只接受 `<T>`”绑定，单看 `_sr` 不安全。
- **`printf '%s'` 和 sentinel x：** 末尾先打 x 再去掉，能保住命令替换吃掉的末尾换行；如果命令输出末字节就是 x，`${_so%x}` 去掉的是 sentinel，保留原 x。这个技巧本身对文本是对的。
- **命令 stdout/stderr 合并：** 与串口 exec 的“两路合一”一致；`</dev/null` 改变了需要 stdin 的命令语义，设计应写明。

### (c) 如果 S18b 成立，L4 与 D-M2-4 怎么写

- **L4 第 96 行**不能再写“没做过实验、20 次任何一次错就取消”；应改成“串口 exec 使用第二版协议：命令输出先在被测机内收好，算 cksum 与字节数，带随机标记 S/E 打印；对不上先重打，等不到 E 先探询；最多重打 3 次；只保证文本、无 NUL、输出受内存/时限约束；copy/file_sha256 仍 no_access”。
- **D-M2-4**应改成“串口上执行命令用第二版协议，S18b 成立；第一版失败记录保留；不是‘没验证就写成可行’”；并把限制写进 0005 §7.2。
- **这是契约改动，要重新复核。** 它改变了 L4 的验收条件、可观察输出语义（NUL/编码/重打/探询）和 D-M2-4 的决定，不是字段细节。即使 S18b 通过，也应先由用户确认这次修改，再作为 M2 的新基线；不能把 S18b 结果直接覆盖冻结文本。
- **如果 S18b 不成立**：按 L4 取消这一格，serial 只保留登录，exec 一律 no_access；不要试第三种协议，除非再次修改契约并复核。

## 五、结论

**M2-A 不能提交。** 类型覆盖面大、核心规则测试能卡住五处改坏，但有以下必须改：

1. **`Reason::stops_the_run` 多算了 `NotRun`。** L9 第 3 条只列 target_exited/verifier_memory/cancelled；代码和测试把 NotRun 也算成“停止后续”。去掉该判断（由执行器不再调用）或把 L9 改成四种并说明 NotRun 是传播态；不能让契约与测试各说一套。
2. **把新增取值范围写回契约。** cpus 1–8、memory 最低 128、boot/各类 timeout 1–3600、空盘 1–1024 GiB、serial tail 1–10000，都是新的 `INVALID_ARGUMENT` 条件，L4/L5/L9 没有。否则“字段细节以类型为准”被用来收紧契约。
3. **把 `target.exec` 的 argv 语义写进契约。** 一项原样交给 shell、多项逐项加引号，是可观察的命令行为；L5 只写 `-- <命令>`。
4. **`copy.src` 超过 64 MiB 的拒绝位置要统一。** L9 写“解析时拒绝”，`CheckDefinition::problems` 无法看文件大小，只能由开始前预检做；要么在预检里保证并改 L9 的措辞，要么在解析层加文件系统参数。不能留下“解析拒绝”却没有实现的空白。
5. **`TargetUpParams.file` 的路径规则要落到类型/参数检查。** 模块注释和 L4/L5 说 `/work` 相对、拒绝绝对与 `..`，但 `TargetUpParams` 没有 `semantic_checks`；补上，与 `CheckRunParams.file` 一致。
6. **补关键测试。** 至少：`copy_direction` 两条方向的绝对/相对/`..`；`TargetUpParams.file`；cpus/memory/boot/disk/tail 的上下边界；`target.exec` 一项/多项 argv；`CheckDefinition` 的 fault timeout/空 exec/copy from；`CheckResult`/`StepRecord`/`RunRecord` 与 `EvidenceSummary`/`EvidenceGetResult`/`EvidenceVerifyResult` 的往返；`EvidenceManifest.protection` 只能是 sealed。
7. **S18 的程序问题。** 第一版 20 轮已经出现 3 条输出错误，按当前 L4 必须先取消或先修改契约并复核；S18b 只能作为新协议的新验证，不能直接算作兑现了冻结条款。第二版协议的 NUL、cksum 抗碰撞、`cksum` 可用性、裸命令嵌入、旧 token/旧输出排空都要写清；S18b 通过后 L4/D-M2-4/0005 §7.2 一起改，并重新复核。

**建议：**

- `SYSEMBLE_TARGET_EXITED` 的 78/不可重试写进 L5 或 0005 §4.5；目前只存在于代码与导出。
- `TargetStatusResult.access/checkpoints`、`TargetUpResult` 等 L5 未逐字写出的结果字段，按“字段细节以类型为准”保留，但在 L5 补一句“结果字段以类型为准”，避免验收按表逐字段。
- `EvidenceManifest.protection` 用只能 sealed 的字段类型；`TargetDefinition` 加自定义 `Debug`，避免口令进日志。
- 方法登记那一包再加“方法—错误码—命令行”的联合测试；现在 `SYSEMBLE_TARGET_EXITED` 先出现在错误码表但没有任何方法挂它，不构成能力描述，可是容易让读者误以为 target.* 已可用。
- 平台检查报告的 623（预期 617，+6）与 API 66 一致；+6 不是失败，但应在提交说明里写明是新测试数。

**能否提交：** 类型文件可以继续作为未登记的内部类型存在，但**在必须改 1–6 完成前不要作为 M2-A 的交付提交**；S18 的串口 exec 格子也不能按“已验证”处理。等这些契约/路径/测试问题修完，M2-A 的类型部分可以提交；S18b 的结果和契约改动另走一次复核。

## 第二轮复核（修订 1 与七条必须改）

对象：`docs/plan/M2-contract.md` 的修订 1、`docs/design/0005-architecture-design.md` §7.2/§16、`docs/plan/M-task-plan.md` §4/§6.1，以及 `target.rs`/`check.rs`/`evidence.rs` 的更新。只读核对；API 测试 **74 passed / 0 failed**；没有起虚拟机，也没有改源文件。

### 一、七条是否已解决

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | `Reason::stops_the_run` 只含 `TargetExited`、`VerifierMemory`、`Cancelled`（`check.rs:507-516`）；`runs_after` 单独把 `NotRun` 当作传播态（`:666-679`）；L9 第 3 条补了“not_run 是停下之后的记法”；新增 `a_run_walked_step_by_step`（`:1429-1463`）覆盖 fail/no_access/target_exited 三种走法。 |
| 2 | **已解决** | 修订 1 的 L4 取值范围、L5 的 `--timeout`/`--tail`、L9 的步骤超时与 `after_s` 已写；类型与测试同步（`target.rs:1475-1512`、`check.rs:1040-1057`）。 |
| 3 | **已解决** | L5 `target.exec` 写明一项原样、多项逐项加引号；D-M2-25。类型只保留 `argv` 至少一项，实际拼接归运行时；主脑说明属实，这个 crate 不能测运行时拼接。 |
| 4 | **部分解决** | L9 的“开始之前”已加入 `copy src` 超过 64 MiB 的检查，解析段删掉了它；**但 L9 第 315 行仍写“超过 64 MiB 在解析时拒绝”**，与修订后的开始前预检直接矛盾。见第二节。 |
| 5 | **已解决** | `TargetUpParams::semantic_checks` 检查 `/work` 相对路径（`target.rs:643-650`），测试含绝对、`..`、空（`:1515-1523`）。 |
| 6 | **已解决** | 新增范围边界、copy 两方向/路径、fault 时限、空命令、结果往返、`Sealed` 证据、`Debug` 不带口令、`port()` 默认 22、串口空口令；API 74 项通过。`target.exec` 一项/多项只测了“至少一项”，这是运行时责任，可以接受但要在运行时包补测。 |
| 7 | **已解决** | L4 取消串口 exec，`serial` 只用于登录；D-M2-4 改为“验证过、不成立、已取消”；S18b 明确为探索性、不是契约依据；0005 §7.2/§16 与任务计划 §4/§6.1 同步。 |

### 二、修订 1 逐行与内部一致性

**L16 七行与 diff 对照：**

- 第 1 行（L4 通道表/其后一段、L5 `target.exec`、L9 串口输出句、D-M2-4）：diff 有；**L4 表格/段落、L5 exec、L9 `expect_stdout` 那句、D-M2-4** 都对。
- 第 2 行（L4 取值范围）：diff 有；cpus、memory、boot、size_gb、port、串口空口令都对。
- 第 3 行（L4 路径、D-M2-23）：diff 有；`--file`、`--src`、`--dst`、检验定义的 `target`、copy 的 src/dst、被测机绝对路径都对。
- 第 4 行（L5 exec、D-M2-25）：diff 有。
- 第 5 行（L5 开头/错误码、D-M2-24）：diff 有；`--timeout`/`--tail`、错误码 78/不可重试、结果可有未列字段都对。
- 第 6 行（L9 开始前/解析）：diff 有；**但 L9 第 315 行仍是旧句子**，所以这一行“从解析挪到开始前”只改了一半。
- 第 7 行（L9 整体判定第 3 条）：diff 有；与类型一致。

**L16 表里没列、但 diff 里有的改动：** 没有发现“改了却没列”的独立条目；L5 `target.exec` 同时出现在第 1、4 行，是同一行的两个改动点，不算漏列。**L16 的“没有改 L9 三张表”在修 L9 第 315 行之前是真的；但一旦按下面第 2 条改 `assert exec` 行，L16 必须同步说明。**

**改过之后仍互相矛盾/残留旧说法：**

1. **L9 第 315 行**：“送进被测机的文件（`copy` 的 `src`）在登记时就知道大小，超过 64 MiB 在解析时拒绝。” 与第 261 行“开始之前……同一次检查里看大小”矛盾，也与 L16 第 6 行矛盾。必须改成“在开始前的登记/预检里拒绝”，或删掉。
2. **L9 的 `assert exec` 行**（第 285 行）在 `inconclusive` 只写“没有 `access`、登录不上”，没有像 `copy`/`file_sha256` 那样写“通道是串口”。L4 已取消串口 exec，这类步骤应落到 `no_access`；第三张表的 `INVALID_ARGUMENT`（这种通道做不了）能推出来，但这一步的结果表本身缺了这半句，读者容易按“没有 access”理解成定义里完全没写 access。**建议补“或通道是串口”并让 L16 记录。**
3. **L4 第 98 行**：“经它的 `exec` 一律是‘没有结论’、`no_access`”。L5 的方法错误表写 `target.exec` 在“这种通道做不了”时返回 `INVALID_ARGUMENT`；L9 再把它变成 `no_access`。两处说的是不同层（方法错误 vs 步骤结果），但第 98 行没有限定“作为检验步骤”；应写成“作为检验步骤的 exec”。否则和 L5 的方法返回直接读起来矛盾。
4. **`L16` 第 6 行**现在与第 315 行不一致；修 315 后才能算准确。
5. **L13 验收 14 条**：逐条看，**没有一条依赖串口上执行命令**。第 4 条的 `pass/fail/inconclusive` 用的是 SSH 的 `exec` 或“去掉 access”；第 12 条“经 exec 建文件”也是 SSH；第 14 条只用 `wait --serial` 与 `fault when_serial`。**L16 说验收 14 条未改是准确的**；串口取消不影响这些条目。
6. **`target.exec` 结果类型**仍有 `channel: AccessChannel`，允许 `serial`；而 L4 已取消串口 exec。实际运行时只会是 `ssh`，类型上的 `serial` 是历史遗留的宽取值。不影响契约文字，但建议注释“M2 只可能是 ssh”，或后续在运行时保证。

### 三、类型与修订后的契约

- **范围**：cpus 1–8、memory≥128、boot 1–3600、size_gb 1–1024、port 1–65535、tail 1–10000、步骤 timeout 1–3600、`after_s` 0–3600，类型与测试一致；`after_s=0` 现在被允许（`check.rs:1040-1043`）。
- **路径**：`TargetUpParams.file`、`CheckRunParams.file`、`CheckDefinition.target`、copy 两方向、file_sha256 绝对路径都与 L4 一致；`TargetDefinition` 的 image/key、disks 的 image 仍在 `problems` 中。`copy src` 的大小不在类型层，L9 已把它移到开始前预检，运行时必须补这条。
- **串口口令**：`SerialLogin.password: String` 允许空；`Debug` 不打印口令；`SshLogin::port()` 默认 22；`SshLogin`/`SerialLogin` 的 `Debug` 只显示 `<redacted>`/用户；测试覆盖。
- **证据**：`Sealed` 是单取值枚举，`EvidenceManifest.protection: Sealed`；`self_test` 的 manifest 解析失败，测试覆盖；L10 的 sealed 现在由类型保证。
- **`Reason`/`runs_after`**：三因停止、`NotRun` 传播与 L9 一致；`a_run_walked_step_by_step` 覆盖。**L9 第 315 行修好后，类型与文字一致。**
- **`target.exec` 一项/多项**：类型只保证 `argv` 非空；实际拼接是运行时的事。主脑没有夸大，测试也只测了至少一项；这不算 M2-A 的缺口，但运行时包必须补“一项原样、多项加引号”的测试。

### 四、0005 与任务计划

- **0005 §7.2** 已改为“SSH 能执行命令/传文件/摘要；串口只用于登录”，并保留“改进做法是探索性的，要加回来须另作修订”；**§16 的 S18 状态改为“做完，不成立”**。两处对得上。
- **任务计划 §4** 的 S18 行改为“做完，不成立；修订 1 取消串口执行命令”；**§6.1 的 M2-7** 改为“exec/copy/文件摘要只经 SSH；串口只登录”。这两处同步到位。
- **但 `M-task-plan.md` 的实际未提交 diff 远不止两行**：还包含角色表、状态、M2 工作包/波次、M2-C、风险表等 v2 合并内容（约 143 行）。这些不在 L16 的七行里。若它们已在之前单独复核/合并，没问题；若本次只应改 §4/§6.1 两行，则这是超出任务描述的改动，提交前要确认。`M-task-plan-v2.md` 已标“并入 M-task-plan.md，不再维护”，方向对。
- **0005 没有残留的“串口两路输出”旧话**；仅 §7.2 的 S18 历史说明和 §16 的状态行提到串口执行，均已说明“取消”。

### 五、结论

**修订 1 不能按当前文字生效；M2-A 类型包本身可以提交，但应与修订 1 的下列修正一起提交。**

**仍须改：**

1. **L9 第 315 行**的“超过 64 MiB 在解析时拒绝”改为“开始前登记/预检时拒绝”，与第 261 行和 L16 第 6 行一致。
2. **L9 `assert exec` 行**的 inconclusive 补“或通道是串口”；L16 相应说明（这会使 L16 “L9 三张表未改”不再准确，需调整）。
3. **L4 第 98 行**的“经它的 exec 一律没有结论/no_access”限定为“作为检验步骤的 exec”，与 L5 方法返回 `INVALID_ARGUMENT` 区分。
4. **`M-task-plan.md` 的改动范围**：确认那 143 行 v2 合并是否已另行复核；若本次只应改 §4/§6.1，提交时要把这部分拆清楚。
5. **`target.exec` 的 `channel` 类型**：M2 只可能是 ssh；加注释或运行时约束（建议，不阻塞）。

**结论：** 七条必须改中 1、2、3、5、6、7 已解决；第 4 条只改了一半。修订 1 的 L16 与 diff 基本吻合，但 L9 第 315 行和 `assert exec` 行仍是旧说法；这两处修完后，修订 1 可以生效，M2-A 类型包可以提交。S18 已按契约取消，S18b 只作探索性记录，这个处置合规；`target.exec` 的实际拼接和 `copy src` 的预检属于运行时包，M2-A 只需保留类型与契约边界。

## 第三轮复核

对象：`docs/plan/M2-contract.md` 的 L4、L9、L16，以及 `TargetExecResult` 的注释。只读核对；API 测试 74 项通过；没有起虚拟机，没有改源文件。

### 五条

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | L9 第 315 行已改为“送进被测机的文件（`copy` 的 `src`）在开始之前的检查里就知道大小，超过 64 MiB 在那时拒绝，不开始执行（修订 1）”。与第 261 行、L16 第 6 行一致，旧“解析时”说法已消失。 |
| 2 | **已解决** | L9 断言表 `exec` 行的“没有结论”一格已补“或通道是串口（修订 1）”；L16 第 1 行把断言表这一格列进改动；“没有改的”一句改为“L9 的步骤表与错误换算表（断言表只改了这一格）”，并写明验收 14 条没有一条依赖串口执行命令。 |
| 3 | **已解决** | L4 第 98 行已区分：通道是串口时 `target.exec` 方法返回 `SYSEMBLE_INVALID_ARGUMENT`，检验定义里的 `assert exec` 这一步是“没有结论”、`no_access`。与 L5 失败表、L9 第三张表一致。 |
| 4 | **接受，未发现契约矛盾** | `M-task-plan.md` 的 143 行是 v2 并入主计划，与修订 1 无关，提交时拆开；计划不是契约，本轮只核对 S18/M2-7 两处与契约不矛盾，其余内容不复核。 |
| 5 | **已解决** | `TargetExecResult.channel` 注释已写明“M2 里只会是 `ssh`：串口上不执行命令（契约 L4，修订 1）”。 |

### 残留检查

- **L4 表格**里串口 `exec` 一格仍写“结果是‘没有结论’、`no_access`”；这是**检验步骤**的结果，下一段第 98 行已把方法与步骤分开，**不矛盾**。L5 方法错误表仍写 `target.exec` 在通道做不了时返回 `INVALID_ARGUMENT`，两者层次不同。
- **L9 的 `assert exec` 行**、**`file_sha256` 行**、**`copy` 行** 现在都写了“通道是串口”的结果；第三张表的 `INVALID_ARGUMENT` 行仍覆盖。
- **L9 第 315 行**与**第 261 行**一致；L16 第 6 行准确。
- **L16** 的“没有改”现在准确：L9 的步骤表与错误换算表未改，断言表只改了 `exec` 的“没有结论”一格；验收 14 条未改，也不依赖串口执行命令。
- **L13 验收 14 条**逐条看过：第 4 条用 SSH 的 exec 或“去掉 access”，第 12 条用 SSH exec，第 14 条只用 `wait --serial` 与 `fault when_serial`；没有一条依赖串口上执行命令。
- **0005 §7.2/§16** 与任务计划 §4/§6.1 已同步；`M-task-plan.md` 其余 v2 内容按第 4 条处理。
- **M2-A** 类型与修订后的契约一致；`target.exec` 的实际拼接、`copy src` 的预检属于运行时包，不是 M2-A 的缺口。API 74 项、`spec_contract` 均通过。
- **S18** 已按契约取消，S18b 只作探索性记录，这个处置保持合规。

### 结论

**修订 1 可以生效。** 五条都已解决；没有发现残留的契约内部矛盾。可以把状态行里的“待独立复核”改掉。

**M2-A 可以提交。** 类型包没有剩余的代码必须改；`target.exec` 的一项/多项拼接和 `copy src` 的 64 MiB 预检留给运行时包。提交时按第 4 条把 v2 计划合并与修订 1 拆开即可。
