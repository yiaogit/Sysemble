# M2-4 验收：检验执行器与 `check.run`

- 日期：2026-12-05
- 开始：HEAD `28e7a77`；指纹 **`d0e1fadd89ca62b8`**；工作区 **38 行**。符。
- 验收对象：`target/reports/tasks/m24-files.txt` 的 36 个文件；设计 0013 与契约 L9、L11、L5（含修订 9）；真机三轮与原始输出。
- 独立验收：反证临时改的源码都已改回；最后一次指纹与开始相同。
- 记录里不出现模型、工具、厂商的名字。

## 结论

**两处必须改。**

- **取消把已经做出来的 `fail` 盖成 `cancelled`**：`mod.rs` 的 `execute` 在一步返回之后只要看到取消标志，就把这一步的任何结果换成 `cancelled`，包括 `fail`；整体会从“不通过”变成“没有结论”，违反 L9 第 2 条“已经有 `fail` 就是 `fail`”。
- **起任务失败会留下一条没有线程的排队任务**：`check_run` 在 `spawn_host_judged` 返回错误时没有清掉已插入的任务记录；`checks` 表没有留，但任务表里多一个永远 `queued` 的记录。

其余 15 条符合，或只有不改变做法的建议。

## 逐条

### 1. `steps.rs` 与 L9 两张表、108 条测试

**符合，测试覆盖超过契约的格子数。**

- 两张结果表：六种步骤 × 三 =18，五种断言 × 三 =15，共 **33 格**；其中 `boot` 的 fail、`input` 的 fail、`assert serial` 的 inconclusive 是契约的“—/不会”，代码也没有产出，**3 格不适用**；有内容的 **30 格**。
- `cells.rs` **108 条**不是一格一条，而是一格可能有多个变体（默认时限、给定值、停机、识别、截断、超时、取消、重复等）；30 格每种结果都有至少一条。没有发现契约有而测试完全没有的格子。
- 逐格对：`boot` 三种入口与两种失败；`wait` 三源、超时、目标退出；`input` 键盘/串口/组键；`copy` 五种不成/超时/无通道；`fault` 两种触发/超时/目标退出/取消；五种断言各自 pass/fail/inconclusive；`repeat` 与整体判定。**对。**

### 2. 执行器自己的规则

**没有发现没有依据的规则；每一处都能指回 L9 或修订 9。**

- `boot` 已在运行什么都不做：L9 `boot` 的 pass 一句。
- `fault` 触发前先看目标在运行：L9 `fault` 的 inconclusive“这一步开始时没在运行”。
- `when_serial` 命中后再看一次：L9“触发之前它自己退出了”。
- `assert text` 图形模式一律近似：L9 `text` 的 inconclusive。
- `assert stage` 先 `status` 再看记录：L9 `stage` 的“已到达”与修订 6 的依据要求。
- 输出截断而期望涉及标准输出 → `tool_error`：修订 9。
- `wait` 由识别满足只记 limitation，不改变 pass：L9 `wait`“来自哪一级来源都算”。
- **没有一处是执行器自己发明的结果。**

### 3. 取消：有一处不符合

**两步之间取消、重复当中取消都符合；一步当中取消不符合。**

- 两步之间：下一步记 `cancelled`，后面 `not_run`，与 L9 第 2 条一致。**对。**
- 重复当中：没开始的各次记 `not_run`，已有结果保留。**对。**
- **一步当中**：`mod.rs` 210–216 行在 `hands.step` 返回后检查取消，只要取消标志为真且结果不是 `cancelled`，就整个换成 `Done::cancelled()`——**包括 `fail`**。如果这一步本来已经 `fail`，整体会从 `fail` 变成 `inconclusive`，违反 L9 第 2 条“已经有 `fail` 就是 `fail`”。**必须**改成：已经 `fail` 的结果保持 `fail`，只有还没有判定的步骤才记 `cancelled`；取消标记与 `fail` 同时出现时，`fail` 优先。
- **没有测试**：`cells.rs` 的取消测试只覆盖“正在等/正在执行、本来还没结果”的情形，没有“先 fail 再取消”。**这是必须改的测试缺口。**

### 4. `fault` 的两种触发

**符合。**

- `after_s`：从这一步开始计时，按 `FAULT_LOOK` 睡、每次看取消与目标是否还在；取消 → `cancelled`，目标自己退出 → `target_exited`，到时 → 断电。**对。**
- `when_serial`：先看已存日志（已经出现立即），否则每轮等；命中后再看一次目标是否还在；不在 → `target_exited`，在 → 断电。**对。**
- 断电后必须确认目标已停，仍运行 → `tool_error`；没有漏掉的路径。

### 5. 执行器反证

**三条都红，改回全绿。**

| 改坏 | 测试 | 结果 |
|---|---|---|
| 图形模式识别到就算 pass | `assert_text_in_graphics_mode_with_the_text_is_approximate` | 第 893 行红 |
| `fail` 之后继续执行 | `a_fail_stops_the_steps_after_it` | 第 1274 行红（第二步也成 fail） |
| 输出截断照常比较 | `assert_exec_truncated_stdout_with_an_output_expectation_is_tool_error` | 第 1035 行红 |

### 6. `check_run` 的七步与“不开始”

**符合；`check_run_acceptance` 覆盖了主要情形。**

- 不存在/未就绪、定义与目标定义读不了、`target` 路径不对、目标内存超限、`problems`、引用文件不存在/不可读/目录/不是普通文件/`src` 超过 64 MiB、agent 的目标、同一工位第二次 —— 都在起任务之前回答，工位里已有的东西不动。**对。**
- 测试覆盖：不合法定义、引用文件、`src` 太大、agent 的目标、第二次自测；**没有单独覆盖“目标定义本身解析失败”和“内存超限”**，但它们是同一段的早返回，建议补，不是必须。

### 7. 归属：`saves_prepare` 在准备时改

**同意这个改动。**

- `saves_prepare` 在“被测机调用”锁里把 `made_by` 改成 agent，然后才放开锁做复制；理由是复制不占锁，成功之后再改会晚。
- 坏情形：agent 的 `checkpoint`/`restore` 失败，目标仍被记成 agent，下一次自测 `BUSY`，agent 要 `target down`。这是**一次多余的拒绝**，不是数据丢失；比“复制期间自测把它换掉”安全。**同意。**
- 没有发现因此把自测的保存点误清或把 agent 的保存点清掉的路径。

### 8. 自测的台子

**基本符合。**

- `status`、`remove`、`start_new`、`start_again`、`cut_power`、`wait`、`input`、`exec`/`put`/`get`/`sha256`、`serial_has` 都落到 `target.*` 背后的同一套函数；没有绕过 `target.*` 的检查。
- `status` 把所有 `NOT_FOUND` 当成“没有被测机”：**工位本身不存在/不可用**时也会得到 `None`。这时下一步 `start_new` 会拿到同一个 `NOT_FOUND`，记成 `tool_error`，不会误判成“没有目标就算通过”；**可以接受**，但建议把“工位没有”与“这台没有”分开，消息会更准。
- `serial_has` 把 `TARGET_EXITED` 当成“没有”：串口在被测机停着时仍能答；只有“没有这台”才 `TARGET_EXITED`，那时 `assert serial` 按“没出现过”判 `fail`，与 L9 的 `serial` 只有 pass/fail 一致。**对。**

### 9. `about_of`

**基本符合，有一处需要盯。**

- `NoAccess` → `NoAccess`；`ReadRefused`/`WriteRefused` → `TargetFile`；`SourceMissing`/`DestinationMissing` → `WorkspaceFile`；`Invalid` 且是“取出来” → `FileTooLarge`；其余 `Other`。与 §2.1 逐种写死一致。
- **“取出来”的 `Invalid` 不一定都是文件太大**：如果 `dst` 不是合法的 `/work` 相对路径，`work_path` 也会给 `Invalid`，会被标成 `FileTooLarge`，结果仍是 `tool_error`；只是原因名字不对。**建议**在 `Refusal` 里再分一种，或让 `problems` 保证这种路径到不了台子。不是必须，因为最终结果不变。

### 10. 同一时间一次

**查表到登记没有空隙；起任务失败会留下一条排队任务。**

- `check_run` 一直握着 `checks` 锁，查表、`spawn_host_judged`、插入；任务线程一开始先等同一把锁，`Running` 的 `Drop` 在成功、失败、取消、线程崩溃时都删表项。**没有空隙，也没有死锁。**
- **`spawn_host_judged` 返回错误**（线程起不来）：任务记录在 `spawn_host_job` 里已经插入，`checks` 表没有插入；`check_run` 返回错误，但任务表里留下一条永远 `queued` 的记录。**必须**在 `spawn_host_job` 失败时删掉记录/取消表项，或先起线程再插记录。**这是第二处必须改。**
- 第二次自测被拒绝的测试在 `a_cancelled...` 里；**对。**

### 11. 接入反证

**两条都红，改回全绿。**

| 改坏 | 测试 | 结果 |
|---|---|---|
| agent 建的目标也换掉 | `a_target_the_agent_made_or_took_up_is_not_replaced` | 第 278 行红（拿到任务号，期望 `BUSY`） |
| 第二次自测不拒绝 | `a_cancelled_run_ends_cancelled_with_what_it_had_done` | 第 323 行红（拿到任务号，期望 `BUSY`） |

### 12. `spawn_host_judged`

**符合设计 §3.5 的表。**

- 取消：只置标志、返回 `running`；任务函数看到后停，线程收尾时才写 `cancelled`+取消错误+结果、无退出码。**对。**
- 工位恢复/重置：`interrupt_env` 立即写 `interrupted`+错误，同时置标志；结果丢弃。**与表一致。**
- 运行时退出：`recover` 写 `interrupted`，无结果。**对。**
- 原来的 `spawn_host` 只是把 `runner` 包成 `Judged{exit_code:0, stopped_on_request:false}`，成功/失败/取消的行为不变。**对。**

### 13. 表项次序

**符合。**

- 任务线程先 `finish` 写终态，再 `release_awake`、`persist_logs`，最后删取消表里的项；**先终态后删表**。**对。**
- 两次取消：第二次看到记录仍 `running`，只再置一次标志、返回 `running`；不会盖状态。**对。**
- 取消与收尾同时：`finish` 是唯一写终态的入口，先到者写；后到者看到终态不再改。**没有覆盖。**

### 14. `wire::probed` 与分组

**符合。**

- 回答条数必须等于询问数、顺序和路径逐项相同；`kind` 只接受四种；`file` 必须带 `bytes` 与 `readable`。**对。**
- `asked_together`：正好 64 个时第一组是 64；单个路径最多 4096 字节（L4 上限），不可能单独超过 16 KiB；`bytes + len > 16 KiB` 前先切组，下一组从该路径开始。**边界对。**
- 16 KiB 里算的是路径字节，不含 JSON 包装；留的余量足够。**对。**

### 15. 工位工具 `probe`

**基本符合，有一个竞态但不改变“只读”。**

- `--work-root` 先 `canonicalize`，所以根本身是链接也会解析到真实目录。
- 每个中间组件若是链接，`canonicalize` 后用 `Path::starts_with` 判断是否仍在根下；`starts_with` 按路径组件比较，`/work/foobar` 不会被当成 `/work/foo`。最后一项是链接时解析后再 `classify`。**没有“中间目录指外面”的绕过。**
- 仍是只读：`File::open` 只用来判断可读，不读内容、不写。
- 竞态：`canonicalize` 之后到 `metadata`/`File::open` 之间，agent 可以把某个目录换成指向外面的链接；这时可能读到根外的**元数据/可读性**。内容不返回，影响很小；**建议**在最终打开时用不跟随链接的逐级打开，或接受这一点并写明。不是必须。

### 16. 命令行

**符合。**

- `check run --wait` 的文本与 §4 对：第一行整体判定与合计，每次一段，每步序号/种类/结果/说明，超过 5 次只展开不是 pass 的；最多 60 行。
- 退出码仍走原来的分流，只在前面多“有结果先打”：正常 pass/fail/inconclusive 用 0/1/2；取消有结果先打、再按取消错误退出；中断没有结果只报错。**对。**
- `--json` 的失败信封带 `data`：只有“没有退出码而有 result”的任务会走这一支，目前只有被判定的取消任务；旧的比较/差异失败没有 result，不受影响。**对。**

### 17. 真机三轮

**符合；两处旧问题确实好了。**

- A 全通过、B 不通过、C 没有登录办法、D 拒绝与别人的被测机、E 取消、F 重复与看到文字就断电：记录与原始输出一致。
- 第一轮 E5 的 `job wait --json` 没有 result；第二轮 JSON 好了，但不带 `--json` 的 `job wait` 仍空；第三轮两者都先打出结果，再按取消错误退出。**原始输出确认两处都已修。**
- `wait stage=login` 两次都由识别满足，限制里记了两条：**正常**，因为云镜像的文本模式没有精确来源；这是记录里已经写明的 limitation，不是悄悄通过。**值得记一笔，记录已记。**
- 没有发现被轻轻带过的地方；“与期望不同”的三处都写了。

## 必须改

1. **取消把 `fail` 盖成 `cancelled`**（`check/mod.rs:210-216`）：一步返回后只要取消标志为真就无条件替换结果。**必须**改成 `fail` 优先；补一条“步骤先 fail、随后取消”的测试。
2. **`spawn_host_judged` 失败留下排队任务**（`jobs/mod.rs` 的 `spawn_host_job`）：记录先插入，线程起不来时 `check_run` 返回错误但记录永远 `queued`。**必须**在失败路径删记录/取消表项，或调换插入与起线程的次序。

## 建议

- `WorkspaceBench::status` 把“工位没有”与“这台没有”分开，消息更准。
- `about_of` 对“取出来”的 `Invalid` 再分“文件太大”与“路径不合规”。
- `probe` 的 canonicalize→open 竞态写明或改成逐级不跟随。
- `check_run` 测试补“目标定义解析失败”“内存超限”。

## 检查

| 检查 | 结果 |
|---|---|
| 格式 | 通过 |
| 静态检查（全部目标，警告即错） | 通过 |
| 完整工作区测试 | **1178 通过 / 0 失败 / 3 忽略** |
| `cells` | **108 通过 / 0 失败** |
| `check_run_acceptance` | **5 通过 / 0 失败** |
| 接口导出与接口文件比较 | 逐字节一致（0） |

## 反证记录

| # | 改了什么 | 测试 | 结果 | 改回 |
|---|---|---|---|---|
| 1 | 图形模式识别到就算 pass | `assert_text_in_graphics_mode_with_the_text_is_approximate` | 第 893 行红 | 是 |
| 2 | `fail` 后继续执行 | `a_fail_stops_the_steps_after_it` | 第 1274 行红 | 是 |
| 3 | 截断照常比较 | `assert_exec_truncated_stdout_with_an_output_expectation_is_tool_error` | 第 1035 行红 | 是 |
| 4 | agent 的目标也换掉 | `a_target_the_agent_made_or_took_up_is_not_replaced` | 第 278 行红 | 是 |
| 5 | 第二次自测不拒绝 | `a_cancelled_run_ends_cancelled_with_what_it_had_done` | 第 323 行红 | 是 |

改回后 `cells` 108、`check_run_acceptance` 5 全绿。

## 开始与结束

- 开始：HEAD `28e7a77`；工作区 38 行；指纹 **`d0e1fadd89ca62b8`**。
- 结束：HEAD `28e7a77`；工作区 39 行（只多本记录）；指纹 **`d0e1fadd89ca62b8`**。
- 反证改过的三个源文件都已恢复；最后一次指纹与开始相同。

## 没能核对

- 工位工具的 `probe` 只在宿主侧读；工具那 13 条测试在另一套系统上编译，本机没有跑。
- 真机只读记录，没有重跑；两处旧问题的修复靠原始输出确认。

## 复核（2026-12-05）

- 开始：HEAD `28e7a77`；指纹 **`c14d58af1e66daf3`**；工作区 **39 行**。符。
- 只复核上一轮的两处必须改、四条建议、真机第四轮；没有改源码，反证后都已恢复。
- 只在本文件末尾追加。

### 结论

**两处都改对了；第一处改宽的那一半同意。**

**还有一处必须改：契约 L9 的 `cancelled` 原因定义还是“执行到这一步时被取消”，没有覆盖“在开始之前被取消”。** 代码现在把“取消在最后一步之后、下一步之前”记成 `cancelled`，说明 `cancelled before this step began`；原因表的字与这一步对不上。改完这一行就可以提交。

### 1. 取消不再盖掉 `fail`

**符合，反证四条都红。**

把去掉的那段放回去（一步返回后已取消且结果不是 `cancelled` 就换成 `cancelled`），`check::tests` 的 13 条里 **4 条红**：

- `a_step_that_failed_while_the_cancel_came_stays_a_fail` 第 322 行（左 `Cancelled`，右 `Fail`）；
- `a_step_that_passed_while_the_cancel_came_stays_a_pass_and_the_next_one_is_cancelled` 第 358 行；
- `a_step_without_a_conclusion_keeps_its_own_reason_when_the_cancel_came_meanwhile` 第 406 行（`NoAccess` 被换成 `Cancelled`）；
- `a_cancel_during_the_last_step_leaves_that_execution_as_it_ended` 第 435 行（`Pass` 被换成 `Cancelled`）。

改回后 13 条全绿。原来的 `a_cancelled_run...` 端到端也会因第 2 步从 `pass` 变 `cancelled` 而红，但这次只跑了单元四条；设计改了预期，方向对。

### 2. 改宽的那一半：同意

**同意，逐种看没有“取消造成的假结果”。**

- `wait`：取消时 `wanted` 变假，台子回 `NotWanted` → `cancelled`；如果同一刻正好超时，回 `Timeout` → `fail`，这确实是“等到时限”，不是取消伪造的。**对。**
- `fault`：在等 `when_serial` 时取消 → `cancelled`；`after_s` 的计时中取消 → `cancelled`；如果断电已经发生，回 `pass`，这是真的断电。**对。**
- `copy`：命令不能从中间打断；送/取到一半取消，它仍会做到自己的结果（成功、超时或拒绝），这个结果是真的；部分文件可能留下，下一步记 `cancelled`。**对。**
- `exec`、`input`、`boot`、`assert serial/text/stage/file_sha256`：没有“被取消”分支，交回的就是实际做完的结果；下一步 `cancelled`。**对。**
- `input` 如果只送出了一部分就取消，台子仍回 success → 这一步 `pass`；L9 `input` 的 pass 是“已发出”，不是“全部被接收”，**可以接受**，但建议在说明里写“部分发出”的可见性。

**没有发现必须改的假结果。**

### 3. L9 第 2 条、修订 9 第 5 项与实现

**规则本身一致；原因表有一处没改。**

- L9 第 2 条：等的一步 `cancelled`；执行命令/送取文件照结果；下一步 `cancelled`；再后 `not_run`；有 `fail` 仍是 `fail`。代码与之一致。
- 原因表 `not_run`“前面有一步不通过，或已被取消”覆盖了取消之后的步骤；**对。**
- 原因表 `cancelled` 仍写“执行到这一步时被取消”，而代码/设计现在把“在下一步开始之前被取消”也记 `cancelled`（说明 `cancelled before this step began`）。**字面不符，必须改**成“这一步该执行时已经被取消——正在执行中，或在开始之前”。
- L5“被取消的任务没有退出码、带结果”与“取消来得太晚、任务照常成功”不矛盾：后者不是 `cancelled` 任务。
- 修订 9 第 3 项退出码 0/1/2 与第 5 项：对；取消太晚的任务带 0/1/2 之一，状态 `succeeded`，调用方看到“取消请求已收，但事情已经做完”，**合理**。

### 4. 原有端到端测试的期望

**是规则变了的必要改动，不是把断言改松。**

原来“命令执行当中取消 → 第 2 步 cancelled”是旧规则；现在第 2 步命令真的做完且 `exit 0`，记 `pass`，第 3 步 `cancelled`，任务仍 `cancelled`、仍带结果。断言仍检查了三步的具体结果与整体 `cancelled`，没有变松。

### 5. 起线程失败

**符合，反证变红。**

- 失败时：任务记录写 `failed`、带内部错误；取消表与日志表的那一项删掉；`checks` 表在 `check_run` 里本来就没插入；`check_run` 返回错误；同一个工位之后可以再起自测。**对。**
- 测试用“换掉起线程的函数”制造失败，检验了 `spawn_host_job_on` 的收尾路径；**没有**检验真实操作系统线程创建失败（那一条只能靠同一段代码，注入点就是它）。**可以接受。**
- 反证：删掉 `cancels/logs` 清理与写 `failed` 的那几行，`a_job_whose_thread_cannot_be_started_is_closed_not_left_queued` 第 1200 行红（`Queued` 对 `Failed`）；改回绿。

### 6. 原有 `spawn_host`

**线程起得来时行为没有变。** 它只是把原来的 `runner` 包成“退出码 0、`stopped_on_request: false`”的 judged 结果；成功/失败、取消立刻终态、结果/无结果都与原来相同。**对。**

### 7. 真机第四轮

**记录对；两次取消都在第 3 步的起止之间。**

- 通过：第 3 步 `11:12:18.185Z`–`11:12:59.384Z`，取消 `11:12:29.744Z`；第 3 步 pass、第 4 步 `cancelled`（`cancelled before this step began`）、第 5 步 `not_run`；任务 `cancelled`、无退出码、带结果；文本/JSON 都先打结果再报错，rc 77。**对。**
- 不通过：第 3 步 `11:13:33.247Z`–`11:14:14.541Z`，取消 `11:13:50.312Z`；第 3 步 `fail`、第 4 步 `not_run`；任务 `succeeded`、退出码 1、无错误。**对。**
- 两条都在第 3 步中间，不是边界；原始输出与记录一致。

### 8. 还有哪句是旧说法

**有一处：契约 L9 的 `cancelled` 原因定义。**

- 设计 §1.6、§2.2、§3.5、§4、§6、§9 已改成“在等/执行照结果/下一步 cancelled/太晚仍成功”，没有旧说法。
- L9 第 2 条已改；`not_run` 的定义也覆盖了“已被取消”。
- **只剩原因表 `cancelled` 的“执行到这一步时被取消”**，与“下一步开始前”不符。**必须改。**

### 必须改

1. **L9 原因表 `cancelled` 的定义**：从“执行到这一步时被取消”改成“这一步该执行时已经被取消——正在执行中，或在开始之前”；否则代码里 `cancelled before this step began` 的步骤没有对应的原因说明。

### 建议

- `input` 部分发出时在说明里写“部分发出”，不是必须。
- 起线程失败的测试可以补一句“它替换的是真实路径的哪一段”。

### 检查

| 检查 | 结果 |
|---|---|
| 格式 | 通过 |
| 静态检查（全部目标，警告即错） | 通过 |
| 完整工作区测试 | **1185 通过 / 0 失败 / 3 忽略** |
| `check::tests` | 13 通过 / 0 失败 |
| 接口导出与接口文件比较 | 逐字节一致（0） |

### 结束

- HEAD 仍 **`28e7a77`**；工作区 **39 行**（只在本记录末尾追加）；指纹仍 **`c14d58af1e66daf3`**。
- 反证改过的 `mod.rs`、`jobs/mod.rs` 已恢复；最后一次指纹与开始相同。

## 原因表一行（2026-12-05）

- 开始：HEAD `28e7a77`；指纹 **`c850c5556c1dd409`**；工作区 **39 行**。符。
- 只看原因表 `cancelled` 一行、接口里的同一条注释、测试里 `no_thread` 的说明。

### 三处

1. **契约 L9 原因表：对上了。** `cancelled` 现在写“这一步该执行时已经被取消：正在等的时候被取消而停下（`wait`、`fault`），或者还没有开始就已被取消”。与 L9 第 2 条“在等的一步停下、执行命令/送取文件照结果、下一步 cancelled”一致；与 `not_run`“前面有一步不通过，或已被取消”也能接上：`cancelled` 是停下点，后面的是 `not_run`。实现里两种说明 `cancelled while this step was running` 与 `cancelled before this step began` 正好对应这两半。**对。**

2. **接口注释：对上了。** `Reason::Cancelled` 的注释是“The run was cancelled by the time this step was due: it was waiting and stopped, or it had not begun.”，与原因表同义；只是注释，接口文件没有字段变化。

3. **`no_thread` 的说明：没有。** 任务说在这里写明了“换掉的是哪一个调用、没有检验到什么”，但代码里 `no_thread` 函数上方只有测试自己的 “taken on trust” 一行，没有写它替换的是 `start_thread`，也没有写真实操作系统线程创建失败没有被单独覆盖。**这一句建议补**，不改变行为。

### 检查

| 检查 | 结果 |
|---|---|
| 格式 | 通过 |
| 静态检查（全部目标，警告即错） | 通过 |
| 完整工作区测试 | **1185 通过 / 0 失败 / 3 忽略** |
| 接口导出与接口文件比较 | 逐字节一致（0） |

### 结论

**没有必须改的；`cancelled` 一行与 L9 第 2 条、`not_run`、实现都对得上。** 只有 `no_thread` 的说明没写，是建议，不影响行为。

**可以提交。**

- 结束：HEAD `28e7a77`；工作区 **39 行**（只在本记录末尾追加）；指纹 **`c850c5556c1dd409`**。
- 没有改源码、设计、契约；只在本文件末尾追加。
