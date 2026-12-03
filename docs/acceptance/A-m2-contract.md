# M2 契约草案独立审阅

- 对象：`docs/plan/M2-contract.md`（草案，357 行），对照 `docs/design/0005-architecture-design.md`、`docs/design/0006-nodes-stages-and-review.md`、`docs/plan/M1-contract.md`、`crates/sysemble-api`、`crates/sysemble-runtime`、`crates/sysemble-guest` 与三份验证记录。
- 只读审阅；没有运行构建、测试或虚拟机。只评价“照着实现会不会卡住、会不会读出两种意思”，不评价方向。
- 结论先行：**改完必须改的条目后可以冻结**。契约的总体结构、五级来源与 M2 只依赖第 1/2/5 级、S7 的样本限制、S8 的样本数都已写对；但三值判定、`target.*` 的失败路径、证据进链的字段、`env.rm` 归档和十一条验收仍有会导致实现分叉或无法验收的缺口。

## 1. 内部矛盾与漏洞

### 1.1 三值判定没有覆盖所有步骤和状态

- **`inconclusive` 的固定 reason 表缺 `no_assert`。** 表里的固定值是 `approximate_only`、`no_access`、`tool_error`、`target_exited`、`verifier_memory`、`cancelled`、`not_run`（`M2-contract.md:235`）；但整体规则 4 要求“没有 assert 的定义”为 `inconclusive`、原因 `no_assert`（`:242`）。实现者要么加一个表外值，要么把 `no_assert` 塞进 `not_run`，两种都违背“固定取值”。必须把 `no_assert` 补进表，并说明它和 `not_run` 的区别。
- **`fault` 步骤没有结果定义。** 六种步骤包括 `fault`（`:207-216`），三种结果适用于“每一步”（`:229`），但 `fault` 的 pass/fail/inconclusive 条件没有写。L11 只说“这一步就是在让它退出”，并说“不产生 `target_exited`”（`:289`）；没有说触发成功是 `pass`、`when_serial` 超时是什么、目标本来没在跑是什么。实现者无法决定这一步写哪一种结果。
- **`fault` 的 `when_serial` 没有超时。** 参数只有 `after_s` / `when_serial`（`:215`、`:285`）；`when_serial` 等不到文字时没有 `timeout`，这步可以无限挂起，也会让 `verify.run` 的 30 秒固定开销目标失效。必须加等待上限和结果。
- **`boot` 的结果没有完整定义。** 结果表只说 `fail` 是“boot 在超时内没有到达任何阶段且进程已退出”（`:234`）；没有说：
  - 超时到了、进程仍在跑，但没有阶段，算什么；
  - 到 `bootloader`/`kernel` 但没到 `login`，`boot` 算 pass 还是等后续 `wait`；
  - 进程在到达一个阶段后退出，算 pass、fail 还是 `target_exited`；
  - `boot` 已经在跑的目标再次出现时是复用、报 `BUSY` 还是重启。
  这几项决定每一步的结果，不能留给实现猜。
- **`wait` 的缺省超时和“目标已经退出”没有写。** 表里有 `timeout` 参数（`:212`），但没有默认值/是否必填；L5 又规定 `target.wait` 超时返回 `SYSEMBLE_TIMEOUT`（`:117`），L9 说 `wait` 超时算 `fail`（`:234`）。这是“方法错误”和“步骤结果”两种语义，需要说明执行器如何把 `SYSEMBLE_TIMEOUT` 映射为 `fail`，以及目标在等待中退出时是不是 `target_exited`。
- **`input` 和 `copy` 没有结果定义。** 六种步骤都应当有 pass/fail/inconclusive，但没有写 `input` 在目标未启动、`copy` 的 access 不可用或源文件不存在时是什么结果。L4 只写“没有 access 时 exec 与 copy 类的步骤一律没有结论”（`:75`），没有覆盖 serial-only 的情况（见 1.2）。
- **`assert` 的几类结果边界没写全。**
  - `stage`（`:224`）只允许 serial/textbuf 依据，但没有说只被 OCR 命中时是 `approximate_only` 还是 `fail`；
  - `exec`（`:225`）没有命令超时；没有 access 时为 `no_access`，但命令超时/工具错误/目标退出如何区分；
  - `file_sha256` 的文件不存在、不可读；
  - `port` 的端口关闭是 `fail` 还是工具错误，和“从检验机看”的转发路径没有定义；
  - `text`（`:223`）在 `display: false` 时的结果。
- **`repeat` 的边界没写。** `repeat: N` 默认 1、上限 100（`:246`），但没有下限/0 值；没有 assert 的 repeat 每次怎么标；取消发生在某次中间时其余次是否 `not_run`；每次的新覆盖层从哪个镜像生成。实现者会分别把 0 当“不跑/报错/等价 1”。
- **“取消”没有落到步骤结果。** L8 说 `verify.run` 被 `job.cancel` 取消时证据照写、整体 `inconclusive/cancelled`（`:183`）；L9 的 `inconclusive` 表有 `cancelled`（`:235`），但没有说当前正在执行的这一步写什么、后面的步骤是否统一 `not_run`。这会影响证据里的步骤表和“整体判定”。

### 1.2 `access` 的口令、串口与 exec/copy 互相矛盾

- L4 写 `access` 是“工具进出被测机的唯一办法”，并允许 `serial` 或 `ssh` 二选一（`:75-78`）。但 `target.exec`、`target.copy` 和 `assert exec/file_sha256` 都需要命令或文件传输；**串口登录本身不提供这两条通道**。如果 `access` 只给 `serial`，这些方法/断言是 `no_access`、`tool_error` 还是另有串口 shell？没有规定。实现者要么给 serial 硬加一个 shell，要么在“有 access”的情况下返回 `no_access`，两种解释都成立。
- `ssh` 的注释说“密码与私钥路径二选一”（`:77`），但 YAML 示例只有 `user/password/port`，没有 `key`/`identity` 字段。**私钥路径没有可填的位置**。
- `access` 的口令会进证据（`:83`），而 `target.yaml` 全文进证据（`:259`），`evidence.get` 又是只读方法（`:107`）；这等于把口令放在 agent 能读的证据里。L4 只说“不要用真实口令”，没有说证据目录/`evidence.get` 的访问限制。操作记录只记 `params_sha256`（`:275`），这条路径不泄露明文；但任务日志、步骤输出、`target.copy`/`exec` 的输出和错误消息没有要求脱敏，仍可能把口令带出去（见第 6 节）。
- `target.copy` 的 CLI 写 `--to|--from …`（`:102`），没有说源/目的、方向、主机侧路径还是被测机路径、文件大小/超时、`--from` 是取回还是反向。实现者会做出至少两种 CLI。

### 1.3 `target.*` 的失败路径只写了成功路径

L5 的方法表（`:93-113`）只定义了少数失败：

- `target.up`：只写“已存在返回 BUSY”（`:93`）；没有说目标进程起不来、镜像不存在、驱动握手失败、校验失败时的结果和清理。
- `target.down`：只写“停掉并清理”（`:95`），没有说已经停止时是否幂等、`--keep` 与失败清理的关系。
- `target.status`/`ui`/`frame`/`serial`：没有目标、没有帧、偏移越界、输出路径不可写时的错误。
- `target.input`：目标没启动、`display:false`、键名未知时的错误。
- `target.exec`：没有 access、serial-only、命令超时、目标退出、stdout 截断；L4 只把“没有 access 的步骤”写成没有结论，没有覆盖方法本身。
- `target.copy`：见 1.2。
- `target.checkpoint`/`restore`：只写“只在被测机停着时可用”（`:103`），没有说运行时返回什么错误、`restore` 的检查点不存在/不是本目标的。
- `target.diff`：写“两个保存点之间的差异”（`:104`），但 CLI 只有 `--from <保存点>`（`:104`）；第二个点是谁、是否永远与当前目标比较、`--from` 是否允许等于当前，都没有说。
- `evidence.list/get/verify`：没有“编号不存在”“证据目录缺失”“没有参数时是否全量”的错误。
- `env.tree`/`summary`：没有不存在工位/`archived` 工位的返回。
- `env.checkpoint --stage`：没有 stage 名不合规时的错误。
- `env.up --from`：没有来源工位/检查点不存在、来源不是该工位、预算不足时的错误。
- `env.rm`：没有已经 `archived`、正在跑、被多个引用时的返回（`removed` 是布尔，还是 archived 状态？）。
- `target.wait` 的方法超时与 L9 步骤失败的关系（见 1.1）。

### 1.4 L1 的“agent 改不了证据”与设计冲突

L1 说 M2 要“留下 agent 改不了的证据”（`M2-contract.md:14`）。0005 §12.2 明确说 agent 与 runtime 是同一个系统用户，agent 直接改 `evidence/` 或 `oplog/` 下的文件操作系统不会拦，链只能让改动被发现（`0005:520-524`）。L10 也重复了“改动能发现、不能防止”（`M2-contract.md:277`）。因此 L1 这句话是**事实错误**，应改成“agent 不能通过工具改；直接改会被链发现，但同用户改文件不能阻止”，或明确“M4 才有更强锚点”。

## 2. 与设计的一致性

### 2.1 设计里 M2 的内容

- 0006 §5 的 M2 六行（`0006:104-109`）在 L12 都有对应：`env.checkpoint --stage`、`env.up --from`、`env.rm` 保留引用、`env.tree`、`summary`、`verify` 自动关联节点（L8 第 1 步）。这一块基本对齐。
- 0005 §7.6 断电：L11 有 `fault`、杀模拟器、保留覆盖层、S15 验收；对齐。缺的是 `fault` 步骤的结果和 `when_serial` 超时（见 1.1）。
- 0005 §7.7 重复：L9 `repeat`；对齐。矩阵被 L1 排除（`:21`），0005 也没把它放进 M2；对齐。
- 0005 §9.1 六种步骤与断言种类：L9 六种步骤、六类断言；对齐。设计没有把 `port` 的“从检验机看”转发路径写清，L9 也没有补。
- 0005 §9.3 证据内容：L10 的 manifest 有输入、环境、保护级别、来源、步骤、整体、限制；**但设计要求的“链：上一条证据的摘要、本条摘要”（`0005:453-460`）在 L10 的 manifest 字段里没有对应项**。这是漏设计内容。
- 0005 §11.2 证据摘要作为专门的行：L10 有 `evidence.seal` 的想法，但没有给出 `OplogEntry` 所需的证据编号/摘要字段（见第 3 节）。
- 0005 §11.3 `gc` 不删被证据引用的检查点：L12 只改 `env.rm`，没有提 `gc`。`gc` 仍可能删掉被引用/被来源的检查点，和设计冲突。
- 0005 §7.3 五级来源：L6 明确“M2 实现第 1、2、5 级”，`source` 只有 `serial/textbuf/ocr`，与“第 3、4 级未验证、M2 不依赖”一致（`0005:315-345`）。这一项对齐。
- 0005 §7.1 `vz` 不进 M2、L1 不做；一致。
- 0005 §7.4 阶段：L7 名字/顺序与设计一致；`boot_timeout_s` 和 300 秒默认一致。
- 0005 §8 封闭检验机：L8 的“产物库、只读接入、运行时密钥、任何退出销毁”与设计一致；L8 还新增了“检验机内存 = 被测机内存 + 1 GiB”和 `verifier_memory`，设计 §8 已写但 L14 没登记为决定（见第 5 节）。

### 2.2 契约新增、设计没有的规定

以下需要回写 0005/0006，否则设计不是唯一来源：

1. **`target.*` 方法族、`check.run`/`verify.run`、`evidence.list/get/verify`、`env.tree`/`summary`** 的方法名与只读/长任务字段（`M2-contract.md:93-113`）。0006 §5 只说“名字在 M2-0 的契约里定”，但这已经是新接口面。
2. **`target.ui`/`frame`/`serial` 的 60 行/50 帧/1 秒/5 秒 OCR 超时**（`:133-151`）。设计只说“按行给出文字和大致位置”，没有这些数量。
3. **模式判断固定为 720×400 + 非空文本缓冲区**（`:131`）。设计只说“尺寸是文本模式尺寸 + 非空”，没有固定数值。
4. **`access` 的 serial/ssh 二选一、口令进证据**（`:75-83`）。设计没有定义 `access` 的传输层。
5. **`verify.run` 自动保存点、一次只跑一个、`verifier_memory`**（`:169-186`）。0006 §4 有自动保存点；一次只跑一个和内存规则是契约新增。
6. **`evidence.seal` 的 `actor=system`、操作记录专门行**（`:275`）。设计 §11.2 只说“证据的摘要作为专门的行”，没有 `method`/`actor`/字段。
7. **`env.rm` 的 `archived` 状态、`env.list --all`、不占预算**（`:300`）。0006 只说“已归档、不占预算”，契约把它具体化为新状态/新过滤。
8. **L13 的三条性能目标**（`:333`）。设计没有这些数字。
9. **`repeat` 上限 100**、`target.checkpoint/restore` 只在停止时可用、`target.diff` 复用 K9 比较程序（`:104`、`:246`）。设计 §9.1/§6.5 没有这些具体限制。
10. **`check.run` 自测不产生进链证据、保护级别自测**（`:186`）。设计 §9.1 有自测/封闭；契约把它写成两个方法/证据行为。
11. **L4 的 `disks`、`boot_timeout_s`、`access` 字段**（`:65-83`）比设计 §7.2 的定义更具体。
12. **L9 的 `no_assert` 规则、`wait` 超时算 fail、`assert text` 只被 OCR 满足为 inconclusive**（`:234-244`）。设计 §9.2 只说三值，没有这些具体映射。

## 3. 与现有代码和 M1 契约的一致性

### 3.1 错误码、方法名、只读

- L5 复用的 `NOT_FOUND`、`BUSY`、`TIMEOUT`、`INVALID_ARGUMENT`、`BUDGET_EXCEEDED`、`INTEGRITY`、`PROTECTED`、`HOST_UNSUPPORTED` 都在 `crates/sysemble-api/src/error.rs:14-48`，`TARGET_EXITED` 是唯一新增项；这一点一致。
- 方法命名：现有 registry 是 `env.*`、`job.*`、`history.*`、`hello/gc/doctor`（`registry.rs:617-1161`）；`target.*`、`evidence.*` 和 `check.run`/`verify.run` 是新命名空间，`summary` 像 `gc/doctor` 一样的全局名，整体没有冲突。需要说明的是 `summary` 没有命名空间，是否有意如此。
- 只读一栏与 K4 的“只读集合同时决定控制权不拦、操作记录不记”相容：`target.status/wait/ui/frame/serial`、`evidence.list/get/verify`、`env.tree`、`summary` 标为是（`:94-110`）；`target.wait` 虽然可能长，但没有改变状态。`target.frame` 会写 `--out` 文件，是否算 K4 的只读需要说明；它不改运行时状态，按现状可以算只读，但应写明“只写用户指定的输出文件”。

### 3.2 L8 对封闭检验机的假设

- `runner/mod.rs:5-15` 说明 runner 用 `--mode runner --no-repo`、只认 runtime 的 key、额外盘只读、任何退出路径删除目录/lease；`runner/mod.rs:237-281` 写 `repo: None`、`mode: runner`、`egress_off: false`，但 `--mode runner` 已在内核命令行追加 `sysemble.runner=1`，一次性引导的 runner 规则会限制出站（`engine/vm/guest/sysemble-bootstrap:646-729`）。所以“默认不出网、只认运行时密钥、可带只读额外盘、任何退出路径销毁”与现状一致。
- 需要补：**L8 说 `target.*` 不能指向检验机里的被测机（`:181`），但契约没有给“指向检验机目标”的任何入口或名称，也没有定义如何拒绝**。验收第 5 条（`:325`）要求“`target.*` 指向检验机里的被测机被拒绝”，照字面没有可执行的 API 路径，容易变成恒真/无法执行。要么定义 `target` 标识，要么把这条改成“不存在这样的入口”。
- `runner` 当前 `max_concurrent=1`（`runner/mod.rs:58-60`、`:73`），与 L8 的“一次只运行一次判定”一致；但 `verify.run` 还需要与 `target.up` 的自测目标、其他 runner 的差异任务共享并发/预算，契约没有说。

### 3.3 L10 进链与操作记录结构

- `OplogEntry` 目前只有 `session/actor/method/target/params_sha256/summary/result/duration_ms/job`（`oplog/mod.rs:50-61`），**没有证据编号、整体判定、证据摘要字段**。L10 要求“专门的一行（method `evidence.seal`、actor `system`、带证据编号、整体判定、这个摘要）”（`M2-contract.md:275`），但 `OplogEntry` 没有地方放这三项。可选做法只有：
  - 把证据编号/判定/摘要塞进 `summary` 或 `params_sha256`，但 `evidence.verify` 要解析人类可读字符串，格式未定；
  - 给 `OplogEntry` 增加专门字段（会影响 `HistoryRecord`、`history.query`、JSONL、测试和 M1 链格式）。
  契约当前两者都没选，照字面不能实现 `evidence.verify` 的“与链上登记比较”。
- `actor=system` 本身与 `Actor` 的 `as_str()` 相容（`envelope.rs:36-37`），`Oplog.append` 是公开的（`oplog/mod.rs:218`），`evidence.seal` 不在 registry 也可以直接 append；但 `evidence.seal` 作为操作记录行需要 `seq/prev/hash` 和 `target` 语义，契约没有定义 `target` 填什么（工位？证据 id？空串？）。
- 设计 §9.3 还要求 manifest 里有“上一条证据摘要、本条摘要”（`0005:453-460`）；L10 的 manifest 字段清单（`:265-273`）没有这一项。需要补，且要说明它与 `evidence.seal` 行的摘要是什么关系。

### 3.4 L12 对现有 API 和测试的影响

- **`EnvState` 没有 `archived`**（`crates/sysemble-api/src/methods/mod.rs:58-66`）；L12 要求 archived（`M2-contract.md:300`），必须加枚举值并更新所有穷举匹配、CLI 格式、`env.list`/`env.status` 输出和测试。
- **`EnvListParams` 是空结构**（`env.rs:72-78`），没有 `--all`；L12 要求默认不列 archived、`--all` 才列（`:300`），必须增加参数和结果说明。
- **`EnvRmResult` 只有 `env/removed`**（`env.rs:590-595`）；archived 时返回什么（`removed:false`？`state:"archived"`？）没定义。
- **`EnvUpParams` 没有 `--from`**（`env.rs:22-47`）；L12 要加来源。
- **`EnvCheckpointParams` 没有 `--stage`**（`env.rs:378-386`）；L12 要加。
- **`EnvRestoreResult` 没有仓库提交号**（`env.rs:464-472`）；L12 要求回执给出节点记录的提交号（`:298`）。
- **`env.rm` 当前无条件 `stop_workspace` + `remove_dir_all` + 释放 lease**（`supervisor/mod.rs:742-765`）；L12 要改成“引用时只删活盘/运行状态、保留检查点和记录、状态 archived、不占预算”。会直接影响 `checkpoint_acceptance.rs:486`（`env_rm_deletes_checkpoints`）和其他 `env.rm` 测试。
- **`env.finish`** 只 stop，不删除（`supervisor/mod.rs:767-856`），与 archived 不冲突；但 `gc` 仍会删检查点（`0005:501`），L12 没有要求 `gc` 尊重引用/来源，这是设计 §11.3 的冲突。
- **`sysemble-guest` 的构建脚本只安装 aarch64 musl 目标**（`tools/build-guest.sh:71-81`），而 L2 要求它能编译成 x86_64 Linux（`M2-contract.md:49`）。Rust 代码本身没有架构硬编码，技术上可编译；但当前构建/CI 没有 x86_64 目标，必须加。
- `sysemble-guest` 的 main 目前只派发 `freeze`/`diff`（`crates/sysemble-guest/src/main.rs:28-45`），L2 的 `target` 子命令是新增，需扩展 help/exit code/测试。

## 4. 验收是否可执行

### 4.1 十一条逐条

1. **启动与阶段（`:321`）**：写了“故意损坏的镜像停在预期的阶段”，但没有说损坏方式、预期阶段、镜像来源/摘要；独立验收无法重建同一故障。**缺前提。**
2. **精确读屏（`:322`）**：要“往登录前提示里写入已知内容”，没有说用哪种镜像/如何写（issue、cloud-init、target.input 之前）；无法照字面准备。**缺前提。**
3. **图形画面（`:323`）**：要“安装小镜像”，但 L13 只固定了 x86_64 云镜像（`:317`）；安装小镜像的来源、版本、摘要、从哪里取都没有写。**缺前提。**
4. **三值判定（`:324`）**：三份检验定义和“只有 wait 没有 assert”的定义没有给出文件/内容；可以手写，但结果取决于定义，验收方需要预先给出固定定义。**可执行性弱。**
5. **封闭（`:325`）**：要“判定进行中改动工位里的那个镜像文件”并“`target.*` 指向检验机里的被测机被拒绝”。前一半可以构造；后一半没有目标标识/入口（见 3.2），容易恒真。**有恒真风险，缺前提。**
6. **证据与链（`:326`）**：`evidence.verify` 通过、改任意文件后 `INTEGRITY`、`history verify` 看到 `evidence.seal`；这些可以实现，但依赖 3.3 的 seal 字段和 manifest 链，当前不可执行。**依赖未定义结构。**
7. **断电（`:327`）**：引用 L11 的 S15 验收，但 L11 只写“持续写序号文件并定期落盘、20 次”，没有给出写入器、落盘方式、如何判定最后序号范围；S15 本身仍是待验证项。**缺前提。**
8. **重复（`:328`）**：`--repeat 5` 可测，但“其中一次被故意弄成不通过”没有注入方式；必须指定用哪一步/哪种故障制造那一次失败。**缺前提。**
9. **预算（`:329`）**：要“检验机放不下”，但没有给出目标内存、工位内存、预算配置的组合；照字面可以构造多大？**缺前提。**
10. **节点（`:330`）**：需要 `archived` 状态、`env.tree`、`summary`、`env.restore` 提交号，这些在代码里还没有（见 3.4），当前不可执行。
11. **不退步（`:331`）**：M1 真机套件在新镜像上全过，照字面可执行；但需要先完成 0.5.0 镜像和 M1 套件重跑。

### 4.2 哪一条可能恒真/哪一条缺前提

- **可能恒真**：第 5 条的“`target.*` 指向检验机被拒绝”如果没有定义指向方式，就无法失败；第 2 条的“精确读屏”如果实现直接用同一个文本缓冲区生成期望，也可能变成自证——验收方必须自己写已知内容，不是读回。
- **缺前提**：第 1 条（损坏镜像）、第 2 条（写入内容）、第 3 条（安装镜像）、第 5 条（目标标识）、第 7 条（S15 写入器）、第 8 条（故意失败）、第 9 条（预算组合）、第 10 条（archived 实现）。
- **性能目标（`:333`）**：文本 `target.ui` ≤1 秒、图形 ≤3 秒、`verify.run` 固定开销 ≤30 秒。S8b 的直接读为 0.569 ms、OCR 0.18–0.32 秒，S2 取帧中位 0.1 秒；但没有任何 **端到端** 的 `target.ui`/`verify.run` 计时，M1 R37 的 10.6 秒是差异，不是 verify。不能把组件数字当成端到端实测；这三条应标成“待测目标”，或在实现后按同一台机器量一次再写死。
- **独立验收可重做**：第 11 条可以；其余需要固定 fixture/命令。

## 5. 范围与决定清单

- L1 的“不做”与后文大体一致：不做确认/评审/对比页（L12 的 tree/summary 不是确认页）、不做基线（L10 只提 M4）、不做矩阵（L9 只有 repeat）、不做鼠标（L5/L9 没有 mouse）、不做多台/虚拟网络（L9 的 `port` 需要澄清是否只是端口转发）。
- **L1 的“agent 改不了证据”与设计 §12.2 冲突**（见 1.4），这是范围声明里最重要的事实错误。
- **L14 的九项决定漏列契约实际做出的决定**，至少缺：
  1. `access` 的 serial/ssh 二选一，以及“口令进证据”的处理（L4）；
  2. 只做第 1、2、5 级来源、模式判断固定 720×400、OCR 5 秒超时（L6）；
  3. `verify.run` 自动保存点、检验机内存 = 被测机 + 1 GiB、一次只跑一次（L8）；
  4. `evidence.seal` 的 `actor=system`、操作记录专门行、证据 manifest 链（L10）；
  5. 断电杀模拟器、覆盖层保留、S15 的 20 次验收（L11）；
  6. `env.rm` 的 `archived` 状态、`env.list --all`、不占预算（L12）；
  7. `env.up --from`、`env.checkpoint --stage`、`env.restore` 提交号（L12）；
  8. `repeat` 上限 100、`target.checkpoint/restore` 只在停止时（L9/L5）；
  9. `target.ui`/`verify.run` 的性能目标（L13）。
  这些不是都能在 0005 找到；L14 是“本文做出的、需要用户知道的决定”，必须补全。

## 6. 安全与诚实标注

- **`agent 改不了证据`**：与设计 §12.2 冲突，见 1.4。应改成“agent 不能经工具改；直接改文件会被链发现，但不能阻止”。
- **口令泄露**：L4 明确口令进证据（`M2-contract.md:83`）；`target.yaml` 全文进 evidence（`:259`），`evidence.get` 只读（`:107`），agent 能读。操作记录只放 `params_sha256`（`:275`），不泄露明文；但：
  - `target.exec`/`target.copy` 的 stdout/stderr 可能打印口令；
  - `target.input` 输入的口令可能进入原始串口日志/证据；
  - 错误消息可能回显 `target.yaml` 字段；
  - `check.yaml` 全文进证据（`:258`），也可能含口令。
  契约只警告“不要用真实口令”，没有要求 `target.exec`/`copy` 输出、原始串口、错误消息脱敏，也没有限制 `evidence.get`。这是必须补的安全边界。
- **没有验证过却写成确定可行**：
  - `target.ui`/`verify.run` 的 1/3/30 秒性能目标没有端到端实测；
  - `verify.run` 的“差异在工位运行时计算”有 M1 R37 的 `env diff --from` 支撑，但 S7 只跑了替身（这一点在 0006 已限定，契约 L8 也写了）；
  - `target.checkpoint/restore`、`target.exec/copy` 的 serial/ssh 组合没有实验；
  - `S15` 断电仍未验证，L11 用“S15 验收”而没有把它标成待验证；
  - `target.ui` OCR 的图形登录/oracle 样本没有测过，L1 已排除“图形登录保证”，但 L9 `assert text` 仍可能用到图形画面，需明确只对试过的引导菜单承诺。
- **诚实标注**：S7/S8/S2 的样本限制（单宿主、单镜像、单字体、两张菜单、`footprint`、无图形登录、`launchctl` 未试）已经在设计/contract 中部分写入；契约 L13 的验收仍需把这些写进验收前提。

## 必须改

1. **L1 的“agent 改不了证据”改为“工具改不了；同用户直接改能发现但不能阻止”**（`M2-contract.md:14`；`0005:520-524`）。
2. **补全 `access` 的传输语义**：serial 只能做登录/输入还是也能 exec/copy；ssh 私钥路径字段；没有 access/serial-only 时 `target.exec/copy` 和断言的结果（`M2-contract.md:75-83`、`:225`）。
3. **给 `target.*` 补失败路径**：up 起不来、down 已停止、status/ui/frame/serial 没有目标、input 无显示、exec/copy 无 access/超时/目标退出、checkpoint/restore 在跑、diff 的第二个点（`:93-113`）。
4. **补三值判定边界**：`no_assert` 进固定 reason 表；`fault` 的 pass/fail/inconclusive；`when_serial` 超时；`boot` 成功/超时/进程仍活着；`wait` 缺省超时和 target_exited；input/copy 的结果；`assert stage` 的 OCR、exec 超时、file/port 边界；repeat 0/取消（`:207-248`）。
5. **补齐 L10 的封存结构**：`evidence.seal` 在 `OplogEntry`/`HistoryRecord` 中的证据编号、判定、摘要字段；manifest 的“上一条证据摘要、本条摘要”；`evidence.verify` 的查找/全量语义（`:265-279`；`0005:453-460`；`oplog/mod.rs:50-61`）。
6. **补 L12 的 API/状态改动**：`EnvState::Archived`、`EnvListParams --all`、`EnvRmResult` 的 archived、`EnvUpParams --from`、`EnvCheckpointParams --stage`、`EnvRestoreResult` 提交号；改 `env.rm` 的现有删除行为并更新 M1 测试；让 `gc` 不删被引用/来源检查点；明确 `env.finish` 不受影响（`:297-304`；`env.rs:22/72/378/464/592`；`supervisor/mod.rs:742-765`）。
7. **L13 的验收 fixtures 和前提**：损坏镜像的构造/预期阶段；登录前已知内容的写入方式；安装小镜像的来源/摘要；`target.*` 指向检验机的入口；S15 写入器；人为失败注入；预算组合；archived 的预期；三份定义（`:321-331`）。
8. **L14 补全决定清单**（见第 5 节九项），或把未列的决定移到显式的“设计/实验”引用中。
9. **L8/S5 的目标指向**：定义“检验机里的被测机”目标标识或删除验收第 5 条的后半；否则可能恒真（`:181`、`:325`）。
10. **L2 的 x86_64 Linux guest**：当前构建脚本只做 aarch64 musl（`tools/build-guest.sh:71-81`），需要新增 x86_64 目标、CI 与 `target` 子命令的集成测试（`:49`）。
11. **性能目标标注为待测**：没有端到端 `target.ui`/`verify.run` 计时；加实测依据或明确“实现后验收时量”（`:333`）。
12. **安全脱敏**：`target.exec/copy` 输出、原始串口、错误消息、`check.yaml`/`target.yaml` 证据读取；至少规定口令不进任务日志/错误消息，`evidence.get` 的访问策略（`:83`、`:107`、`:258-259`）。

## 建议

- 用一张“每个方法 × 成功/失败/不存在/取消”的表补 L5，而不是散在各段。
- 给 `target.diff` 明确第二个点：是当前目标，还是 `--to`；避免“两个保存点”和单 `--from` 两种读法。
- 给 `target.copy` 明确 `to/from` 的方向、路径和超时。
- `target.frame` 的 `--out` 写文件是否算只读，建议写清。
- `verify.run` 的验证机启动失败/证据写失败也应有证据或明确“不产生证据”。
- 给 `no_assert` 一个单独的整体 reason，不要复用 `not_run`。
- 把 `fault` 的 `after_s`/`when_serial` 写成一个有超时的子状态机。
- 给 L13 的性能目标附上 S8b/S2/M1 的组件来源，避免把组件耗时当端到端。
- 给 `env.rm` 的 `archived` 加一条 M1 回归：无引用仍删除，有引用只归档；`env.list` 默认/`--all` 两种。
- 给 `env.tree` 的“每条分支最近 5 个节点”写清“前沿”定义和省略计数。
- 检查 `summary` 40 行/`target.ui` 60 行在中文/宽字符下的截断规则。

## 总结论

**改完必须改的条目后可以冻结。** 契约的总体方向、五级来源与 M2 只依赖第 1/2/5 级、S7/S8/S2 的样本限制、M1 runner 的既有关闭/密钥/只读盘/销毁行为都基本对齐；但 L1 的“agent 改不了证据”、L4 的 access 口令/通道、L5 的失败路径、L9 的三值边界、L10 的 seal 字段与 manifest 链、L12 的 archived/API、L13 的验收 fixtures 和 L14 的决定清单，都是会让实现分叉或无法验收的必须改项。修正后可冻结。

## 第二轮复核

对象：`docs/plan/M2-contract.md` 第 2 稿（467 行，sha256 前 12 位 `24eb7e6ea7f8`）与 `docs/design/0005-architecture-design.md`（sha256 前 12 位 `97286d77de78`）。只读核对；没有运行构建、测试或虚拟机。

### 12 条必须改的状态

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | L1 已改成“agent 不能经工具改；直接改文件会被发现，拦不住”（`M2-contract.md:14`），与 0005 §12.2 的“同一系统用户、链只能发现”一致（`0005:520-524`）。 |
| 2 | **部分解决** | `access` 已有 ssh/serial 二选一、能力表、S18 和口令边界（`M2-contract.md:77-97`），S18 标为待验证；但 YAML 的 `ssh` 仍没有 `key` 字段（`:78` 的注释提到 key，示例只有 password/port），`copy/file_sha256` 的 serial/no-access 结果在 L4 是“没有结论、no_access”，在 L5 失败表却是 `INVALID_ARGUMENT`（`:93`、`:149`），实现者无法决定方法错误如何映射到步骤结果。 |
| 3 | **部分解决** | L5 新增失败表（`:134-158`），补了 up/down/diff/copy/stopped/running 等；但 `target.wait` 在 stopped 时返回 `TARGET_EXITED`（`:142`），与 L9 `wait` 的“条件成立，来自哪一级来源都算”（`:258`）冲突；`target.copy` 的 64 MiB 上限（`:116`）没有出现在 L9 `copy` 的 fail/inconclusive 格子（`:260`）；L5 的 `TIMEOUT`/`INVALID_ARGUMENT`/`NOT_FOUND` 与 L9 的 `fail`/`no_access` 没有映射规则。 |
| 4 | **部分解决** | L9 已改成逐格表（`:255-274`），`no_assert` 已进 reason 表且限定只出现在整体（`:289`），重复/取消/继续规则也写了（`:293-302`）。此外，`fault` 的 `when_serial` 超时算 `fail`（`:261`）在 0005 §9.2 的“等待...超时”里可以读成已覆盖，但没有点名；建议在 0005 写明；`wait` 在 stopped 的语义与 L5 冲突；`assert exec/file_sha256` 在“目标已 stopped”时没有格子（`:270-274`）；`copy` 的 64 MiB 上限和 L5 不一致。 |
| 5 | **部分解决** | L10 的现有字段方案确实可行：`OplogEntry` 的 `params_sha256` 只是字符串，没有被代码校验成参数摘要，改放证据目录摘要不会破坏 `history.verify`；`history.query` 按 `method` 过滤可以直接查到 `evidence.seal`（`oplog/read.rs:35-48`、`oplog/mod.rs:50-61`、`:218-313`）。`manifest` 已加上一条证据、摘要算法写死（`M2-contract.md:332-334`）。但 L10 仍写 `target.yaml` 是“全文”（`:315`），而 L4 明确说证据里的 `target.yaml` 把 `password` 换成 `<redacted>`、私钥只记路径与摘要（`:97`），0005 §9.3 也写“口令的值换成占位”（`0005:475`）。这是直接矛盾。 |
| 6 | **已解决** | L12 现在列了 `EnvState` 加 `archived`、`EnvListParams all`、`EnvRmResult archived/kept_checkpoints`、`EnvUpParams from`、`EnvCheckpointParams stage`、`EnvCheckpointResult`/列表条目、`EnvRestoreResult` 提交号，以及 `env.rm`、`gc`、M1 测试的改法（`M2-contract.md:380-392`）。现有 `EnvState`、`EnvListParams`、`EnvRmResult`、`EnvUpParams`、`EnvCheckpointParams`、`EnvRestoreResult` 和 `env.rm` 的当前形态与它的描述一致（`methods/mod.rs:58-66`、`env.rs:22/72/378/464/592`、`supervisor/mod.rs:742-765`）。实现尚未开始是正常的。 |
| 7 | **部分解决** | 固定材料表（`:407-416`）补了云镜像/配置盘/issue/空盘/安装镜像/四份定义；#1 空盘、#2 配置盘、#3 安装镜像、#4 三值/无断言、#7 S15、#8 真机重复+单元替身都可执行。仍缺 #5 的“检验机地址从哪里来”：契约只说 `env.list --all` 不列检验机、用工作区 SSH 私钥连检验机地址被拒绝（`:424`），但没有公开的检验机地址来源；照字面测试无法拿到地址。另外 #10 依赖的 `archived`/tree/summary 仍未实现。 |
| 8 | **部分解决** | L14 扩到 18 项（`:440-459`），覆盖 access、S18、口令、OCR/模式/5 秒、boot/wait/exec/copy 默认、inconclusive 继续、证据、断电、archived、checkpoint/repeat、性能。仍漏了契约里对使用者可见的新决定：`target.up` 不带 `--file` 在已停止时复用覆盖层、`target.down --keep`、`target.diff --to`、`target.ui` 60 行/帧保留 50 张、`target.copy` 64 MiB、`target.exec` 64 KiB 截断、`target.checkpoint` 的 `t1` 编号；这些不在 0005/0006 的既有决定里，至少在 L14 或 L5 的注释里应能看出。 |
| 9 | **已解决** | L8 已明确 `target.*` 只按工位名寻址、检验机没有名字（`M2-contract.md:224`），“名额与 env.diff 共用、M1 是 1 个”（`:227`）与 `runner` 的 `active_table` 全局名额、`max_concurrent=1`（`runner/mod.rs:128-150`、`:172`）一致；`env.diff` 也是 `Runner::start`（`diff/mod.rs:141`），所以共用属实。 |
| 10 | **已解决** | L13 已写 `sysemble-guest` 现在只构建 aarch64、M2 要加 x86_64 Linux 构建目标（`M2-contract.md:405`），与 `tools/build-guest.sh:71-81` 的现状一致。 |
| 11 | **已解决** | 性能目标已标“还没有量过”，并列出部件数字与端到端差距（`:432`），不再把组件数字当验收依据。 |
| 12 | **部分解决** | L4 已写口令边界：工具产生的东西不出现、被测机输出原样记录、证据对 agent 可读（`:97`）。但 L10 `target.yaml` 全文与 L4 的 `<redacted>` 冲突（见第 5 条）；`check.yaml` 原样进证据（`:97`）意味着检验定义里的秘密仍会暴露；`target.exec/copy` 的输出和原始串口也没有脱敏规则。证据可读这个边界本身是诚实的（与 0005 §12.2 一致），但没有把“工具自己产生”的路径列全。 |

### 新发现的问题

#### 必须改

1. **L10 的 `target.yaml` 全文与 L4/0005 的 `<redacted>` 矛盾。** L10 `:315` 说全文，L4 `:97` 说口令换 `<redacted>`、私钥只记路径与摘要，0005 §9.3 `:475` 说占位。实现者会做出两份不同的证据格式。应统一为“`target.yaml` 是口令占位版、原文摘要进 manifest”。
2. **`ssh` 的 `key` 字段仍缺。** L4 `:78` 的注释和正文都说 password 与 key 二选一，但 YAML 示例只有 `password`/`port`，没有可填私钥路径的字段；S18 的 serial 也不影响这一点。实现者只能自己发明字段名。
3. **L5 失败表与 L9 结果表之间缺少映射。** 至少这些对不上：
   - `target.copy`/`target.exec` 无 access：L5 `:149` 是 `INVALID_ARGUMENT`，L9 `:260`、`:273-274` 是 `no_access`；
   - `target.wait`/`exec`/`copy` 超时：L5 `:151` 是 `TIMEOUT`，L9 `:258`、`:260`、`:273` 是 `fail`；
   - `target.copy` 源文件不存在：L5 `:153` 是 `NOT_FOUND`，L9 `:260` 是 `fail`；
   - `target.copy` 超过 64 MiB：L5 `:116` 是 `INVALID_ARGUMENT`，L9 没有这一格；
   - `target.wait` 在 stopped：L5 `:142` 是 `TARGET_EXITED`，L9 `:258` 的 pass 条件没有“必须 running”；
   - `target.exec`/`file_sha256` 在 stopped：L5 `:142` 是 `TARGET_EXITED`，L9 `:273-274` 没有这一格。
   应在 L9 增加“方法错误到步骤结果”的明确映射，或让 L5 的返回与 L9 的格子逐项一致。
4. **L13 第 5 条缺少检验机地址来源。** 契约要求“用工作区的 SSH 私钥连检验机地址被拒绝”（`:424`），但 `target.*` 只按工位名、检验机没有名字（`:224`），`env.list --all` 不列它，也没有别的公开地址。测试照字面无法拿到地址；应给测试一个明确的地址来源（例如测试宿主内部接口）或删掉这半条。
5. **L14 仍漏了使用者可见的 L5 决定。** 至少 `target.up` 无 `--file` 的“停止后复用覆盖层”（`:107`）、`target.down --keep`（`:109`）、`target.diff --to`（`:118`）、`target.ui` 60 行/帧留 50 张（`:180`、`:188`）、`target.copy` 64 MiB（`:116`）、`target.exec` 64 KiB（`:115`）、`target.checkpoint` 的 `t1` 编号（`:117`）没有进 L14；如果它们属于“设计已定”，至少要引用 0005 的具体小节，否则 L14 的“本文做出的决定”不完整。

#### 建议

- 在 0005 §9.2 点名 `fault` 的 `when_serial` 超时也属于“不通过”，避免它和“等待超时”只靠泛指覆盖。
- 给 L4 的 `target.yaml` 增加明确的 `ssh.key` 示例，并说明 `key` 相对 `/work` 还是绝对路径。
- 在 L9 增加“方法错误映射表”：`INVALID_ARGUMENT`（缺 access/serial 不能做）→ `no_access`，`TIMEOUT` → 对应步骤的 `fail`，`NOT_FOUND`（copy 源文件）→ `copy` 的 `fail`，`TARGET_EXITED` → `target_exited`；`target.copy` 的 64 MiB 超限写进 L9 的 `copy` fail 或解析拒绝。
- 给 L9 的 `assert exec/file_sha256` 增加“目标已 stopped”一行（预期 `target_exited`），并给 `wait` 的 pass 条件加“被测机必须在运行”（或把 stopped 的 wait 明确为 `target_exited`）。
- 给 L13 #5 增加检验机地址的测试钩子，或把“用工作区私钥连检验机地址被拒绝”改成“`target.*` 只能按工位名寻址，检验机没有名字”这一可执行的负向检查。
- 给 `evidence.get` 明确：它返回的是清单/文件列表还是文件内容；若是文件内容，口令占位版和 `check.yaml` 原样之间的边界要写清。
- 给 L13 #9 补一句“`target.memory_mb` 的上限按实际运行它的虚拟机算：`target.up` 是工位，`verify.run` 是检验机”，避免读者把 4096 工位 / 6144 被测机的组合误判为 L4 校验失败。
- 给 `L14` 补 `target.up/down`、`target.diff --to`、`target.ui` 60/帧 50、`target.copy` 64 MiB、`target.exec` 64 KiB、`target.checkpoint` t 编号等使用可见项，或把这些标为“实现细节，不影响调用者”。

### 结论

**还不能冻结（列出必须改的条目）：**

1. 统一 L10 的 `target.yaml` 全文与 L4/0005 的口令占位。
2. 补 `ssh.key` 字段。
3. 补 L5 与 L9 的方法错误→步骤结果映射，以及 stopped 的 `wait`/`exec`/`file_sha256`、64 MiB、超时、源文件不存在。
4. 给 L13 #5 一个可执行的检验机地址来源，或删掉该半条。
5. 补 L14 缺的 L5 使用可见决定。

## 第三轮复核

对象：`docs/plan/M2-contract.md` 第 3 稿（490 行，sha256 前 12 位 `aaa4f1efadb1`）与 `docs/design/0005-architecture-design.md`（sha256 前 12 位 `212cd708b6b8`）。只读核对；没有运行构建、测试或虚拟机。

### 第二轮的 5 条

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | L10 `:333` 已写 `target.yaml` 口令换 `<redacted>`、其余原样、原文摘要进清单；L4 `:98` 与 0005 §9.3 `:475` 同口径。 |
| 2 | **已解决** | L4 `:79` 增加了 `ssh.key` 示例，并写明相对工位的 `/work`；`:78` 的 password/key 二选一现在有可填字段。 |
| 3 | **部分解决** | L9 已加“方法错误→步骤结果”表（`:297-309`），覆盖 no_access、超时、目标退出、取出的文件超 64 MiB、`assert exec/file` 停着、`wait` 停着等；但 `copy` 的 **`to` 方向源文件不存在/不可读**仍不在 L9 `copy` 的 fail 格子（`:266`）也不在映射表（`:299-307`）里。L5 `:155` 对 `target.copy` 的“文件不存在或读不了”会返回 `NOT_FOUND`；L9 映射表只把 `NOT_FOUND` 放在 `copy` 的 `from` 与 `assert file_sha256`（`:302`），所以 `copy: {to, src}` 的源缺失会落到“其余任何错误 → tool_error”，既不是 fail 也不是预期的 `no_access`/源缺失语义。`L8:235` 只保证 verify 的 `copy.src` 在第 2 步登记；`check.run` 不登记，仍需这一格。 |
| 4 | **部分解决** | L13 #5 已指定从 `net/leases.json` 读（`:442`），路径真实存在：租约表落在 `net/leases.json`，键是租约 id（`leases.rs:121-131`、`:143`）。但**检验机的租约 id 是 runner 的 id**（`runner/mod.rs:244` 用 `&self.id` 分配，`:344` 的 `lease_id` 也是 `self.id`，id 形如 `r<millis>-<seq>`，`:584`）；L13 只说“从 net/leases.json 读”，没有说按什么键认出检验机，也没有说可以先用新出现的 `runners/<id>` 目录找 id。照字面测试仍然无法区分工位租约和检验机租约。 |
| 5 | **已解决** | L14 已增加 D-M2-19（running/stopped、`--keep`、再次启动、`t` 编号、`diff --to`）与 D-M2-20（60 行、50 帧、64 MiB、64 KiB）（`:478-479`），L5 的相应用法也有依据（`:107-119`）。 |

### 新增的三处

#### L6 “agent 自己看帧”

- **实现口径基本完整**：L5 `:113` 有 `--region`/`--scale`，失败表 `:149` 有超出画面/非法倍率；L6 `:194` 说明“工具只递图、看图组件不内置、agent 看到的不进判定”；L14 D-M2-21 `:480` 与 0005 §7.3 `:346` 同义。`--scale` 限定整数 1–4、最近邻，`--region` 用帧像素，回执带整帧摘要/尺寸/取块，这些都能实现。
- **但验收没有这一项。** L13 的十一条（`:438-448`）没有 `target.frame`，也没有 `--region`/`--scale` 的尺寸、裁剪像素、非法区域/倍率测试；L13 的协议层说“每个方法至少成功/失败各一条”（`:420`），但 `target.frame` 的新参数和“只递图/不进判定”没有被具体验收。新功能没有可失败的验收，等于默认它能工作。
- **可能的分叉**：`--region` 是相对整帧还是相对当前缩放后的图；`--scale` 是在裁剪后放大还是整帧放大再裁剪；输出 PNG 的尺寸是否等于 `region` 的宽高乘 `scale`。L6 只说“单位是帧的像素”和“整数倍放大”，没有说顺序/输出尺寸；实现者会做出两种图。L5 `:113` 的 `--out` 由命令行写，但方法返回图片；输出尺寸的约定仍缺。

#### L6 “--serial 从本次启动开头匹配”

- **L6/L11 一致**：L6 `:190` 说从最近一次启动的日志开头算、之前已出现就立即成立；L11 `:376` 的 `when_serial` 明确同一条规则，`timeout` 默认 300；L14 D-M2-22 `:481` 一致。
- **和 L9 的 wait/assert 表一致**：L9 `:264` 的 `wait` 只要求条件成立；`:276` 的 `assert serial` 也是“最近一次启动以来”，停着也能判。没有把“旧日志”误判成新事件的问题——这是明确的产品决定。
- **但缺验收**：L13 没有“文字在 wait 之前已经出现，wait 立即成功”的检查，也没有“`fault.when_serial` 在步骤开始前已出现就立即触发”的检查；L13 #7 的 S15 用的是定时断电，不覆盖这一点。L13 #1 的 `wait --stage` 也不覆盖 `--serial`。
- **可能的分叉**：串口日志的“最近一次启动”边界是 `boot` 步骤、模拟器进程启动，还是第一次收到串口字节？目标重启/`target.down --keep` 后旧日志是否清空？L6 只说“这次启动的开头”，L13 没有测试。

#### L15 “两帧之间哪里变了”不在 M2

- **与 L1 不冲突**：L1 `:25` 不做对比页，L15 `:490` 把“两帧之间画面哪里变了”放到 M2 之外；`target.diff`（`:119`）是磁盘差异，不是画面差异。没有把它当作已实现能力。
- **但需要说明**：`target.frame` 可以取多帧，agent 自己看（`:194`），这和“工具不做两帧差异”是两件事；L15 的否定只约束工具，不约束 agent。如果 L15 想表达“M2 不提供画面差异 API”，应写“不提供工具生成的画面差异”，否则读者可能把 agent 自己看图理解成支持。

### 与 0005 的一致性

- 0005 §7.2 `:310-316` 已写 `access`、SSH/串口能力、S18、口令边界、只读 `disks`、`boot_timeout_s`、用户态网络；与 L4 一致。**但 0005 的 `ssh` 示例仍只有 `password`（`:311`），没有 `key` 字段**，L4 已加；设计应补示例，否则读者会以为 key 只是契约里的说法。
- 0005 §7.3 `:320-350` 已写五级、第 1/2/5 级、样本数、agent 看帧；与 L6 主体一致。**但 0005 §7.3 没有写 `target.frame` 的 `--region`/`--scale`**，也没有写 `--serial` 的“从启动开头算”规则；这两条是契约新增，设计只写了 agent 看帧和 `wait --serial`。如果设计要作为唯一来源，应补上这两句或明确“数量与参数以契约为准”。
- 0005 §9.1 `:445` 已去掉端口断言、加 `boot`/`wait` 说明；§9.2 `:455` 已把“断电步骤等触发文字等到超时”列入不通过；§9.3 `:470-481` 有 `target.yaml` 占位、`steps`、上一条证据；§11.2 `:513` 有 `evidence.seal` 现有字段。与契约 L9/L10 一致。
- 0005 §16 `:628` 的 S18、`:610-630` 的 S16/S17 状态一致；S18 仍待验证，没有写成确定可行。

### 新发现的问题

#### 必须改

1. **`copy: {to, src}` 的源文件缺失/不可读仍没有 L9 格子。** L5 `:155` 给 `target.copy` 的“文件不存在或读不了”返回 `NOT_FOUND`；L9 `:266` 的 `copy` fail 只写“被测机里的文件不存在或读不了”，L9 映射 `:302` 的 `NOT_FOUND` 只覆盖 `copy` 的 `from` 与 `assert file_sha256`。`check.run` 不登记 `src`，`copy` 的 `to` 源缺失会按“其余任何错误”变成 `tool_error`，而不是 fail。必须补：`copy` 的 `to` 源不存在/不可读 → `fail`（或明确解析期拒绝），并进映射表。
2. **L13 #5 的检验机租约键没写。** `net/leases.json` 的 `leases` 是“租约 id → 地址”的映射（`leases.rs:121-131`、`:143`），检验机的租约 id 就是 runner 的 `self.id`（`runner/mod.rs:244`、`:344`；id 形如 `r<millis>-<seq>`，`:584`）。L13 `:442` 只说从 `net/leases.json` 读，没有说“先用新出现的 `runners/<id>` 目录找到 id，再按这个 id 取地址”；验收方仍无法区分工位租约与检验机租约。
3. **新功能缺可失败的验收。** `target.frame`（裁剪/放大、PNG 尺寸、非法区域/倍率）和 `--serial` 的“从启动开头算 / 已出现立即成立 / `fault.when_serial` 预出现立即触发”在 L13 都没有检查；L13 的协议层“每个方法成功/失败各一条”不足以覆盖这些语义。至少要在单元层或协议层补：裁剪+放大的输出尺寸/像素、非法 region/scale、预出现的 wait serial、预出现的 when_serial、`target.down --keep` 后再次 `target.up`、`target.checkpoint`/`target.diff` 的正常与 stopped/running 边界。否则这些新能力只能在真机上靠运气验收。

#### 建议

- 给 0005 §7.2 的 `ssh` 示例补 `key: keys/id_ed25519`，与 L4 一致；给 §7.3 补 `--region`/`--scale` 和 `--serial` 从启动开头算的规则，或明确“以契约为准”。
- 明确 `--region` 与 `--scale` 的顺序：先裁剪再放大、输出尺寸 = region 宽高 × scale，裁到帧边界时是否拒绝而不是截断；把这一句写进 L6/L13 的 frame 测试。
- 给 `target.frame` 的 `--out` 和返回图片的关系补一句：方法返回 PNG 字节，`--out` 只是命令行写文件；两者都不改运行时状态。
- 给 L13 #5 的租约读取补一个具体命令：用 `runners/` 下新出现的 id 读 `net/leases.json` 的 `leases[id]`，并在测试结束时确认该租约被删除。
- 给 `fault.when_serial` 的“步骤开始前已出现”写一个单元测试，避免它和“普通 wait 从启动开头算”混淆。
- 给 L15 补“agent 自己看多帧”与“工具不提供画面 diff”的区分，避免读者以为 L6 的取帧就是 M2 的画面差异能力。

### 结论

**还不能冻结（列出必须改的条目）：**

1. L9 `copy` 的 `to` 源文件缺失/不可读补 fail 格子并进映射表。
2. L13 #5 写明检验机租约的键：先用 `runners/<id>` 找 runner id，再取 `leases[id]`。
3. L13 补 `target.frame` 裁剪/放大/非法参数、`--serial` 从启动开头/预出现、`fault.when_serial` 预出现的可失败验收。

## 第四轮复核

对象：`docs/plan/M2-contract.md` 第 4 稿（495 行，sha256 前 12 位 `f750c77facf5`）与 `docs/design/0005-architecture-design.md`（sha256 前 12 位 `e5181a5b5dfe`）。只读核对；没有运行构建、测试或虚拟机。

### 第三轮的 3 条

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | L9 开头新增“开始之前先查引用的文件”：`check.run` 与 `verify.run` 在开始前确认主盘、`disks` 现成镜像、私钥、每个 `copy.src` 存在且可读；缺一个返回 `SYSEMBLE_NOT_FOUND`、指出字段、不开始、无证据（`M2-contract.md:257`）。这避免了把“定义里的文件不在”误记成被测系统 `fail`；开始后才消失的按“其余任何错误” `tool_error`（`:293`、`:309`），是清楚的选择，不再有分叉。L5 的 `target.copy` 直接调用仍返回 `NOT_FOUND`（`:155`），与步骤层的预检不冲突。 |
| 2 | **已解决** | L13 #5 写明 `runners/` 下新出现的目录名就是检验机编号，地址是 `net/leases.json` 的 `leases[编号]`（`:444`）。代码里租约 id 是 runner 的 `self.id`（`runner/mod.rs:244`、`:344`），id 形如 `r<millis>-<seq>`（`:584`），`leases` 就是 id→地址映射（`leases.rs:121-131`、`:143`）；这一点现在可执行。 |
| 3 | **部分解决** | L13 新增 #12、#13、#14（`:451-453`），且 #12 的 `target.down` 已写成立即结束模拟器（L5 `:110`），#12 的停/起/保存点/差异链路、#14 的串口从启动开头匹配都可照字面构造。**但 #13 的 commands 少了 `--out`**：L5 `:113` 把 `--out <路径>` 写成必填，L13 `:452` 的 `target.frame --region 0,0,360,200 --scale 2` 没有 `--out`，按契约无法照字面执行；补上输出路径后才能说这 3 条全部解决。 |

### 新增的三处

#### L6 “agent 自己看帧”

- **说明完整**：工具只递图、看图组件不内置、agent 看到的不进判定（`:194`）；`--region`/`--scale` 在 L5 `:113`，D-M2-21 在 `:485`，0005 §7.3 `:346` 同义。取帧的输出与判定隔离是诚实的。
- **测试仍缺 `--out`**：L13 #13 `:452` 没有 `--out`，而 L5 `:113` 是必填；另外 #13 只检查 720×400 与 2×2 块，没有检查 `--region` 越界时的错误类型与消息、`--scale 1` 的恒等输出；这些可在同一测试里补，但 `--out` 是照字面执行的前提。
- **需要一个不变量**：`--region` 先裁剪后放大，输出尺寸 = region 宽高 × scale；L6 `:194` 只说“只取一块并整数倍放大”，没有写顺序，L13 #13 的 2×2 块断言隐含了顺序，但没有把它写成契约。若实现先放大再裁剪，同一测试可能得到不同像素布局。
- **0005 §7.3 `:346`** 只写“可以只取一块并整数倍放大”，没有 `--region`/`--scale` 的数值和顺序；契约已细，设计不必重复，但应明确“以契约为准”或补一句。

#### L6 “--serial 从本次启动开头匹配”

- **说明完整**：L6 `:190` 从最近一次启动的日志开头算、之前已出现立即成立；L11 `:376` 的 `when_serial` 明确同一条规则；L14 D-M2-22 `:486` 一致；0005 §7.3 `:348` 也写了这条。
- **验收可执行**：L13 #14 `:453` 在登录后 `target.wait --serial "Linux version" --timeout 1` 应立即成功；同一段 `fault` 的 `when_serial` 也应立即触发、结果 `pass`、随后被测机停着。这个测试能失败（如果实现从“当前偏移”而非启动开头算，1 秒内不会命中）。
- **可能的边界**：`target.down --keep` 后再次 `target.up` 时“最近一次启动”从哪一刻算——模拟器进程启动、`boot` 步骤开始，还是第一行串口字节？L6 没有写，L13 也没有测试。`fault.when_serial` 在步骤开始前已有同样成立，但若模拟器重启后旧日志保留，边界会不同；建议补一句“每次启动清空匹配起点”。

#### L15 “两帧之间哪里变了”

- **范围清楚**：L15 `:495` 否定的是“由工具给出的画面差异报告”，并明确 agent 自己取多帧来比不受影响。`target.diff`（`:119`）是磁盘差异，不是画面差异；L1 `:23` 不做对比页；三者不冲突。
- **没有把未做的东西写成已做**：L15 是排除项，不声称能力；`target.frame` 只提供取帧（`:194`），没有提供 diff API。合理。

### 与 0005 的一致性

- 0005 §7.2 `:310-316` 现在有 `ssh` 的 `key` 说明（`:311`），与 L4 `:79` 一致；`access` 的串口/SSH 能力、S18、口令边界、只读 `disks`、`boot_timeout_s` 与 L4 一致。
- 0005 §7.3 `:348` 已写 `--serial` 从启动开头算、已出现立即成立，与 L6 `:190`、L11 `:376`、D-M2-22 `:486` 一致；§7.3 `:346` 有 agent 看帧，但没有 `--region`/`--scale` 的数值和顺序，L5/L6 已细化，建议在设计中明确“以契约为准”或补一句。
- 0005 §9.2 `:456` 已把“断电步骤等它的触发文字等到超时”列入“不通过”，与 L9 `fault` 的 `when_serial` 超时 `fail`（`:269`）一致；§9.3 `:476` 的 `target.yaml` 口令占位与 L4 `:98`、L10 `:333` 一致；§11.2 `:514` 的 `evidence.seal` 现有字段与 L10 一致。
- 0005 没有写 `target.down` 的“立即结束模拟器”（L5 `:110`）与 `target.frame` 的 `--out`/`--region`/`--scale`；前者属于 target 方法行为，后者属于契约参数。建议设计中至少补上 `target.down` 与断电同义、`target.frame` 的裁剪/放大参数，避免设计读者只看到“agent 自己看帧”却不知道具体能力。

### 新发现的问题

#### 必须改

1. **L13 #13 的 `target.frame` 命令缺 `--out`。** L5 `:113` 规定 `--out <路径>` 必填；L13 `:452` 的命令没有它，按字面无法调用，也无法得到 PNG 做 720×400/2×2 断言。补一个输出路径即可。
2. **L6/L13 没有写 `--region` 与 `--scale` 的顺序和输出尺寸。** L6 `:194` 只说裁剪+放大，L13 `:452` 的 2×2 块断言隐含“先裁剪再放大、输出 = region 宽高 × scale”。如果实现先放大再裁剪，测试可能得到不同的像素布局；这是实现分叉，不是措辞问题。应在 L6 写死顺序和尺寸公式，L13 按它测。

#### 建议

- 给 L6 `--serial` 补“每次启动清空匹配起点；`target.down --keep` 后再次 `target.up` 从新启动算”的说明，并在 L13 #14 补一次重启后的预出现测试。
- 给 0005 §7.3 补 `target.frame` 的 `--region`/`--scale` 参数或“以契约为准”；给 §7.2 补 `target.down` 与断电同义，避免设计与契约的说法只在契约里。
- 给 L15 补“工具不提供画面 diff API；agent 自己取多帧比较不受限”的明确句，当前 `:495` 已足够，但可再收紧。
- 给 L13 #13 的 2×2 像素比较写清 PNG 解码方式（RGBA/RGB、alpha 是否参与），否则“像素相同”仍有实现分叉。
- 给 L13 #13 补 `--scale 1` 的恒等输出、`--region` 边界正好等于 720×400、`--out` 不可写的错误类型；这些是边界覆盖，不是冻结前提。
- 给 L13 #12 的 `target.diff` 补一条 `--to t1` 的反向比较，确认 `--to` 与 `--from` 方向；当前 #12 只测了 `--from t1` 到当前。

### 结论

**还不能冻结（列出必须改的条目）：**

1. L13 #13 的 `target.frame` 补必填的 `--out <路径>`。
2. L6/L13 写明 `--region` 先裁剪、`--scale` 后放大，输出尺寸 = region 宽高 × scale。

## 第五轮复核

对象：`docs/plan/M2-contract.md` 第 5 稿（sha256 前 12 位 `5c996e6c1e9a`）；0005 未变（`e5181a5b5dfe`）。只读核对；没有运行构建、测试或虚拟机。

### 第四轮的 2 条

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | L13 #13 的两条 `target.frame` 命令都带了 `--out`（`:452`），并写明 `--region 700,0,100,100` 与 `--scale 5` 返回 `INVALID_ARGUMENT` 且不写出文件；L5 `:113` 的必填 `--out` 现在一致。 |
| 2 | **已解决** | L6 `:194` 写死“先按 `--region` 裁剪（不给就是整帧），再把裁出的块放大；宽 = 块的宽 × 倍数，高 = 块的高 × 倍数”，回执多带放大了几倍；L13 `:452` 的 720×400 与 2×2 块断言与这套顺序一致。 |

### 三处改动的新检查

- **`target.frame --out`**：L5 `:113` 说方法返回图片、`--out` 由命令行在调用方一侧写；L13 `:452` 使用 `--out` 得到 PNG，拒绝时不写文件。没有把“方法返回图片”和“命令行写文件”混成两种成功路径。
- **顺序与尺寸**：L6 `:194` 的顺序/尺寸与 L13 `:452` 的 2×2 断言一致；`--scale` 1–4、最近邻、`--region` 单位是帧像素；没有新的读法。`--region` 越界或 `--scale` 非法时 L5 `:149` 返回 `INVALID_ARGUMENT`，L13 `:452` 检查不写文件，和 `--out` 的成功路径不冲突。
- **`L13 #13`** 现在可以照字面执行，也能失败：若实现先放大再裁剪，或输出尺寸不等于 720×400，2×2 断言会失败；若非法参数仍写出文件，L13 也会失败。
- **没有引入新矛盾**：L15 `:495` 只否定“工具给出的画面差异报告”，不否定 agent 看多帧；L6 `:194` 的取帧与 L9 判定隔离；S18/S15/性能仍是待验证并写了退路。

### 0005 与契约

0005 没有变，仍与契约一致：§7.3 `:348` 的 `--serial` 从启动开头算；§7.3 `:346` 的 agent 看帧；§9.2 `:456` 的断电触发文字超时属于不通过；§9.3 `:476` 的 `target.yaml` 口令占位；§11.2 `:514` 的 `evidence.seal` 现有字段。L6 的五级来源、L9 的逐格表、L10 的封存结构没有新的不一致。

### 仍标为待验证 / 还没有量过的事项

| 事项 | 契约位置 | 当前状态 | 不成立时契约写明的退路 |
|---|---|---|---|
| S15：断电是否逼真（未落盘数据丢失、已落盘保留） | L11 `:380-382`，D-M2-15 `:479` | **未验证**，M2 第一批先做；20 次验收 | 先调整磁盘缓存设置重做；仍不成立则回到主脑 |
| S18：串口登录后执行命令并取回退出码/输出 | L4 `:96`，D-M2-4 `:468` | **未验证**，M2 第一批先做；20 次不出错 | 取消串口 exec；串口只剩登录；`exec` 一律 `no_access`；回写本文与 0005 |
| 三项性能目标（文本 ui ≤1 s、图形 ≤3 s、verify 固定开销 ≤30 s） | L13 `:455`，D-M2-18 `:482` | **还没有量过**，只有部件数字 | 实现后在验收机器上量；达不到时回到主脑，不许只改数字 |
| 第 3、4 级来源（S16/S17） | L1 `:19`；0005 §7.3 | **不在 M2**：S16 在 M2 内做但不挡契约，S17 在 M5 前 | 不实现；第 3、4 级来源以后另定，M2 只依赖第 1、2、5 级 |
| 串口 exec 的 S18 不成立时 | L4 `:96` | 已有明确退路（见上） | 取消该格并回写设计/契约 |
| S15 不成立时 | L11 `:381` | 已有明确退路（见上） | 调缓存重做；仍不成回主脑 |

### 结论

**可以冻结。** 第四轮的两条必须改都已解决；`target.frame` 的 `--out`、裁剪/放大顺序与输出尺寸、拒绝时不写文件、720×400 的 2×2 断言现在能照字面执行且能失败；没有发现新的实现分叉或不可验收项。S15、S18、性能目标仍明确标注为未验证/未量，并各自写了退路；第 3、4 级来源不在 M2。冻结时按上表过目即可。
