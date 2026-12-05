# M2-5 验收：封闭判定与证据

- 日期：2026-12-05
- 开始：HEAD `7096df8`；指纹 **`115291f2390ce056`**；工作区 **49 行**。符。
- 验收对象：`target/reports/tasks/m25-files.txt` 的 46 个文件；契约 L8、L10、L12、L5（含修订 10、11）；设计 0014；第一轮真机记录与原始输出。
- 独立验收：反证临时改的源码都已改回；最后一次指纹与开始相同。
- 记录里不出现模型、工具、厂商的名字。

## 结论

**三处必须改。**

- **结束帧的“已经取过”标志在取帧失败时也被置真**：设计修订 11 说“最后一步刚取过就不再取”，实现是“最后一步试过就不再取”；取帧失败时既没有那一帧，也不会在结束时再试，只留一条限制。
- **`env.rm` 与 `verify.run` 的封存之间没有互斥**：`env.rm` 先停工位、再读一次“被证据引用”，然后按这个快照删检查点；这期间正在第三段的判定可以封存一份引用该检查点的证据。`AtLine` 的缓存让窗口更大。
- **两步之间被测机重启时的串口缺口没有记进“限制”**：PROGRESS 已承认收不到，但证据里没有任何一条说明，读证据的人会以为串口是完整的。

其余 19 条符合，或只有建议。

## 22 条

### 1. 取输入的每一步

**符合。**

- `artifacts::look` 与 `Store::take` 都用同一套加固打开：从共享根起每一级不跟随符号链接、只接受目录；最后一级 `O_NOFOLLOW | O_NONBLOCK`，只接受普通文件且链接数为 1。符号链接、管道、设备、目录、不存在都被拒；管道不会卡住（测试 `what_is_not_a_regular_file_is_refused_without_waiting`）。
- “看一眼”与“取”之间文件被换掉：取的是取时打开的那一份，摘要对这一份算；`look` 只看大小，不作为证据。文件被换成符号链接/非普通文件 → `NOT_FOUND`，任务失败、无证据；换成另一份普通文件 → 取到新的那一份，证据摘要也是新的那一份。**摘要是对存下的字节算的，不是对旧路径算的。**
- 根目录本身可以被记录成一条链接：`open_root` 明确允许，理由与读 `.git` 相同（根由用户在宿主上选，工作区换不掉它）。根以下全部不跟随。

### 2. 上限与时限

**符合；数字在代码里各就各位。**

- 64 GiB：`IMAGE_MAX_BYTES`，主盘与每块现成盘各一条，第一段 `look` 时拒绝，第二段 `take` 再拒一次；64 KiB：私钥；64 MiB：`copy` 的 `src`；600 秒：`TAKE_TIME_LIMIT`，`take` 每读一块问一次 `!cancelled && elapsed < 600`。
- 变长：只取打开那一刻的长度，`copy_keeping_holes` 不越过 `length`；变短：读到短处为止，摘要与大小都是短的这一份。
- 被叫停：`Leftover` 在 `Drop` 里删 `incoming/` 的半份；`Stopped` 不留下文件。空间不够：`NoSpace`，消息写需要多少、有多少，任务 `INTERNAL`，没有证据。
- 启动时 `sweep_incoming` 清空 `incoming/` 和 `laid-out/`；测试 `what_an_interrupted_take_left_is_swept_and_the_store_is_counted`。**对。**

### 3. 布置给检验机的目录

**符合。**

- `lay_out` 先建目录，每个路径逐级建父目录，优先 `hard_link` 到 `sha256/<摘要>`，不能硬链接时 `copy` 并设 0444；同一路径被命名两次时，内容相同（同一 inode）就跳过，不同就报错。
- 只读共享挡住检验机里的写入；检验机里的 root 改不到产物库里的 inode。被测机启动代码的覆盖层在检验机自己的 `state_dir`，不写 `/work`。
- 任务结束 `RemovedOnDrop` 删 `laid-out/<任务号>`；运行时被杀，下次启动 `sweep_incoming` 删整个 `laid-out/`。**不会留。**

### 4. `verify_run` 的拒绝

**符合；错误码与登记表基本一致。**

- 次序：工位不存在/归档/无共享目录 → 两份定义 → 文件 `look`（不在/不是普通文件/符号链接/两个名字 → `NOT_FOUND`；太大 → `INVALID_ARGUMENT`）→ 内存预算 → 判定名额/比较占用的名额。都在起任务之前回答。
- **用户接管**不在 `verify_run` 里写：dispatch 对非只读方法统一走 `check_control`，`verify.run` 的 `read_only: false`、`target_param: "env"`，所以 agent 被拒、用户/系统不受拦。**对。**
- 登记表的错误码包含 `INVALID_ARGUMENT`、`NOT_FOUND`、`BUSY`、`BUDGET_EXCEEDED`、`PROTECTED`、`GUEST_UNREACHABLE`、`USER_IN_CONTROL`、`TIMEOUT`、`CANCELLED`、`INTERNAL`；代码会返回的都在其中。**没有多、没有少。**

### 5. 检验机起来之前的失败

**符合；每一条都销毁、不占名额。**

- 文件又不见/变成不合格：`NOT_FOUND`；超时：`TIMEOUT`；空间不够：`INTERNAL`；保存点打不成：记一条限制，继续；检验机起不来、挂载失败、镜像长度对不上：`GUEST_UNREACHABLE`；取消：`CANCELLED`。
- 状态：这些都在 `judge` 的前半，返回 `Err` → 任务 `failed`（取消时由 `run_verdict` 转成 `cancelled`、无结果）；没有证据目录，暂存目录没有建，`laid-out` 由 `RemovedOnDrop` 删，检验机 `Runner` 的 `Drop`/`destroy` 清理，名额由 `Guard` 在闭包被丢弃时归还。
- 起任务失败（线程起不来）由 `spawn_host_judged` 的失败路径写 `failed` 并清理，`check_run` 同款。**没有发现留下东西或占位不还的路径。**

### 6. 起来之后与“被取消”的三种

**符合。**

- 第三段一开始建暂存；执行器结束后销毁检验机、写两份定义、封存、登记。执行器自己的结果、取消、检验机中途没了，都走到这里；证据写不成 → 删半截、`INTERNAL`、不登记。
- 起来之前取消：`cancelled`、无结果、无证据；等的一步取消：`cancelled`、有结果、有证据；命令执行当中取消：命令照结果、下一步 `cancelled`、有结果、有证据。与 L8、0013 修订 9 第 5 项一致。

### 7. `VerifierSite`

**符合。**

- 它的记录在 `runners/<编号>/host/target`，驱动是 `GuestDriver`，密钥是 `Runner` 自己那把；它没有工位名，`target.*` 只按工位名寻址，`env.list` 不列。**agent 够不到。**
- 同一工位同时自测与判定：自测用 `targets/<工位>`，判定用 `runners/<编号>`；驱动、帧、串口、记录都分开。判定不占工位名额，自测的 `Slots` 也不与判定共用。**不互相踩。**

### 8. 从被测机带出来的文件

**符合。**

- `copy` 的 `from` 经 `out_path` 拿到检验机控制目录里的随机名字，不写回共享目录；`brought_out` 用 `take_out` 取回，核对字节数与摘要，再写 `steps/<序号>/files/<dst>`。
- `Staging::place` 只接受普通相对路径：空、绝对、`..`、`.`、空组件都拒绝；`dst` 来自检验定义，`problems` 已经按 L4 校验。**没有路径能写到证据目录之外。**
- 自测的 `out_path` 仍写工位 `/work/<dst>`；判定这一支与它分开。

### 9. 多记的东西

**有一处必须改，一处已知缺口建议补。**

- 输出、帧、串口、模拟器信息的写入失败都走 `limitation`，不改 `result`；帧上限 2000/512 MiB 在 `keep_frames` 里按“总帧数、总字节”把关，到了只在限制里记一条。**对。**
- **必须改的“结束帧”**：`step_ended` 在 `outcome != Pass` 时调 `look_once_more`，但无论它返回真还是假，都把 `looked` 置真。`run_ended` 看到 `looked` 真就不再取。取帧失败的那一次既没有帧，也没有第二次机会；修订 11 说的是“刚取过”，不是“刚试过”。**改成 `looked = seen`。**
- **已知缺口**：两步之间被测机被重新启动，上一步结束到重启之间的串口输出收不到。这可以接受（不影响判定），但**必须**在“限制”里记一条“某次启动的串口可能缺了重启前的一小段”；现在没有任何记录，读证据的人会以为串口完整。

### 10. 口令

**符合。**

- `target.yaml` 经 `target.redacted()` 写，口令值换成 `<redacted>`；`check.yaml` 原样，它里面的口令是用户自己写的，不是工具产生；`manifest` 只记两份定义的摘要，不记原文。
- 每一步的 `params` 来自定义，工具不往里加口令；`detail` 与 `stdout`/`stderr` 是被测系统自己的输出，照原样存；串口/帧同理。**没有发现工具把口令写进证据的路径。**
- 测试 `a_verdict_runs...` 遍历证据目录，断言没有口令原文。**对。**

### 11. 认内存不足

**符合。**

- `emulator_killed_for_memory` 逐行看：同一行有 `out of memory`、有 `Killed process`/`Kill process`，进程名以模拟器的固定前缀开头；不区分大小写，已覆盖 `Out of memory: Killed`、老的 `Kill`、`Memory cgroup out of memory` 三种写法。别的进程被杀不算。
- 什么时候看：台子只在“被测机没在运行而这一步需要它在运行”的两种情形调 `out_of_memory`；看不了（检验机已经没了、命令失败）返回 `None`，照原结果 `tool_error`/`target_exited`，不会错成 `verifier_memory`。
- 与 L8 逐字对：有记录才是 `verifier_memory`，之后不再执行，不自动重试。**对。**

### 12. 封存次序与编号

**符合。**

- 暂存 → 写清单 → 设只读 → 改名 → 算摘要 → 登记；每一处失败由 `Staging` 的 `Drop` 删暂存，改名之后由 `seal_failing` 删 `e<N>`，登记失败也删。
- 编号在一把锁里取：链上登记的最大号与目录里现有最大号取大者加一；没有登记的目录也占号，所以不会撞上。已登记的号即使目录被删也不会再给（测试 `a_registered_number_is_never_given_again_even_when_its_directory_is_gone`）。
- “上一条”取 `registrations` 的最后一条；清单里写它的编号与摘要；第一条为空。**对。**

### 13. 读的三个方法

**符合。**

- `list` 从链上 `evidence.seal` 行出发，按登记先后；目录不在/清单读不了照样列，`problem` 分别是“目录不在”“清单读不了”，其余字段来自清单或链上 summary。
- `get` 只对登记过的回答：没登记 → `NOT_FOUND`；登记了而目录不在/清单读不了 → `INTEGRITY`；文件摘要现算；`digest` 是链上那个。
- `verify` 重算目录摘要与链上 `params_sha256` 比；目录不在、摘要不等、目录读不通都是 `INTEGRITY`，消息写编号与哪一种；没有编号且没有登记 → 成功、空 `checked`。
- 操作记录读不通：`list`/`get` → `INTERNAL`（不是空），`verify` → `INTEGRITY`。**对。**

### 14. 启动清理与修订 11 第 1 项

**原判断对，新规则方向对；没有发现新的删除错误，但 Q17 的竞态与它无关。**

- 原来的“删编号大于链上最大登记号”在记录丢失/被换新时确实会删光全部目录：链读得通、最大号为零，所有 `eN` 都“大于零”。**判断对。**
- 新规则：读得通且找得到发起它的那次判定的任务号（`verify.run` 行）才删；目录的清单任务号与目录名对得上。记录被换新/丢失时找不到那一行，一个都不删；**安全。**
- 可能留下：清单读不了、清单任务号不在记录里的未登记目录会一直留着；新编号取“链最大与目录最大”的较大者，所以不会重用，`evidence.verify` 也不认它。**只占空间，不破坏链。**
- 一个实现细节：`sweep` 用 `oplog.verify().ok` 判“读得通”，最后一行不完整算读不通；与修订 11 一致。**同意。**

### 15. 修订 11 第 2 项与结束帧

**同意“最后一步刚取过就不再取”；实现要改一处。**

- 两次取帧之间没有发生任何事，取到的是同一幅画面；不取省一次调用，也避免同一条限制记两遍。**方向对。**
- **实现错在“取过”的判断**：`step_ended` 里 `looked` 被无条件置真，`look_once_more` 失败时并没有帧；`run_ended` 因此不再试。**必须**把 `looked` 设为 `look_once_more` 的返回值，只有真的取到才算“刚取过”。
- 关于 K14 的那段说明（`evidence verify [<编号>]` 是唯一一个不带工位选择子而有一个可选位置参数的方法）**同意**：它只有一个可选位置参数，绑定没有歧义；测试写明这个例外即可。

### 16. `Known`、`Unknown`、`NotAsked`

**符合。**

- `Known`：只认传入的登记号；**登记了而目录不在的，不算引用、也不报 unreadable**——这是契约修订 10 第 4 项的写法，**同意**：没有目录就没有可读的清单，不能凭链上 summary 编一个节点。
- `Unknown`：记录读不通，读所有像证据的目录，并标 `unreadable`；`NotAsked`：没有记录可问（例如没有运行时的回收），读所有目录，不标 unreadable，只会多留。
- 三种情形与 L12“被证据引用”逐句对。**对。**

### 17. `AtLine` 与 `env.rm`

**有一个真实的竞态，必须改。**

构造：

1. 判定 V 在第三段，已经给工位 `dev` 打了自动保存点 `c1`，还没有封存。
2. `env.rm dev` 开始：先停 `dev`，然后 `evidence_links()` 在操作记录第 L 行算一次；此时没有 V 的 `evidence.seal`，缓存的答案是“没有证据引用 `c1`”。
3. V 封存 `e1`，清单来源 `dev:c1`，操作记录涨到 L+1。
4. `env.rm` 仍用第 L 行的缓存做 `rm_plan`；没有引用，删掉 `dev` 和 `c1`。
5. `e1` 已登记，但它指向的检查点没了。

`AtLine` 的“日志长一行就失效”只在**下一次**调用时生效；`env.rm` 已经拿到旧答案。**必须**在删除前重新核对（再读一次 `last_seq`/`evidence_links`），或让“取引用 + 删除”与 `evidence.seal` 共用一把锁。**否则会删掉被证据指着的检查点。**

### 18. `summary`、`gc`、`doctor`

**符合。**

- `summary` 第四部分取“最近一次不是 pass 的判定”，内容是哪一步、`reason`、串口最后几行；没有就写没有。
- `gc` 的 `artifacts` 一行报文件数、字节数、占用，写“不自动回收，手工删 `artifacts/sha256/` 不影响证据核对”；`gc` 不删证据。
- `doctor` 的 `runtime-artifacts` 同样只报大小与文件数，`ok: true`，不改任何东西。与 D-M2-26 一致。

### 19. 自测

**没有发现行为变化。**

- `WorkspaceSite` + `SiteBench` 是原来 `WorkspaceBench` 的同一套 `Target` 调用；三个新钩子默认空，`StepRecord.frames` 仍为空；`cells.rs` 108 条、`check::tests` 13 条全过。
- `Slots` 用 `Guard` 的 `Drop` 归还，包含“任务函数没被调用就被关掉”的路径（测试 `a_job_whose_function_never_ran_gives_the_place_back_all_the_same`）；同一工位第二次返回 `BUSY` 带任务号。**对。**

### 20. 任务与工位

**符合。**

- `OUTLIVES_ITS_WORKSPACE` 只列 `verify.run`；`env.rm`/恢复/重置的 `interrupt_env` 跳过它；`job.cancel` 仍能取消它。`env rm` 之后证据的来源可以是已归档/已删工位的名字与检查点，证据本身仍可核对。
- “取消而没有结果”只对 `stopped_on_request` 且 `result` 为 null 的判定生效（起来之前取消）；别的宿主任务走原来的失败/取消分支，不受影响。**对。**

### 21. 命令行

**符合。**

- `verify --wait` 的文本与 §5 对：判定行、每次执行、每一步、输入、限制、证据路径；`evidence list/show/verify` 的文本与任务书一致。
- 不带秒数的 `--wait` 对 `check.run`、`verify.run` 等到任务结束，别的长任务仍按原来的默认 60 秒。
- `--json` 仍是一个信封；取消时带 `data`；`evidence` 的 `--json` 原样。**没有被动到。**

### 22. 反证

**六处都红，改回全绿。**

| 改坏 | 测试 | 红在哪 |
|---|---|---|
| a 让有两个名字的文件照样取 | `a_file_with_a_second_name_is_refused_under_either_name` | `artifacts/tests.rs:237` |
| b 去掉“名额被比较占着”的检查 | `the_one_validation_machine_is_a_verdicts_or_a_comparisons_never_both` | 期望 `BUSY`，拿到任务号 |
| c 起来之前取消仍往下走 | `cancelled_before_the_verifier_is_up_is_cancelled_with_nothing_to_show` | `verify_run_acceptance.rs:823`（拿到 `e1`） |
| d `out_path` 写回 `/work/<dst>` | `a_verdict_runs_in_the_verifier_and_leaves_registered_evidence` | `verify_run_acceptance.rs:304` |
| e `get` 不查登记 | `evidence_that_was_changed_or_is_gone_is_found_out` | `verify_run_acceptance.rs:526`（`INTEGRITY` 对 `NOT_FOUND`） |
| f `Known` 把没有登记的目录也算上 | `only_what_is_registered_counts_in_the_order_it_was_registered` | `nodes/evidence.rs:371` |

另做了两处自选的反证，都没有测试变红，**是发现，不是通过**：

- **g 结束帧的 `looked` 无条件置真**：没有测试覆盖“最后一步不是 pass 且取帧失败”，所以这一处不会红；这是第 15 条必须改的地方。
- **h `AtLine` 的 `last_seq` 与 `env.rm` 之间没有重新核对**：没有测试构造“判定封存与 `env.rm` 并发”，所以不会红；这是第 17 条必须改的地方。

## 必须改

1. **`supervisor/verdicts.rs` 的 `step_ended`**：`looked` 只在 `look_once_more` 真的取到帧时为真；现在无条件置真，取帧失败时 `run_ended` 不再试。**必须**改，并加“最后一步不是 pass、取帧失败”的测试。
2. **`supervisor/mod.rs` 的 `env.rm`**：`evidence_links()` 的快照与删除之间没有互斥；判定可以在这中间封存引用该检查点的证据。**必须**在删除前重新核对 `last_seq`/引用，或与 `evidence.seal` 用同一把锁。
3. **两步之间重启的串口缺口**：PROGRESS 已承认收不到，但证据的“限制”里没有一条说明。**必须**记一条“某次启动的串口可能缺了重启前的一小段”，否则读证据的人会以为完整。

## 建议

- 在 `AtLine` 的注释里写明“只用于展示，不用于删除判断”。
- `evidence.get` 对 2000 帧/512 MiB 一次算摘要，建议加总字节上限或分页。
- `run_ended` 的额外帧不在任何 `StepRecord.frames` 里，建议在清单里单列“结束时的一帧”。

## 修订 11

- **第 1 项：同意。** 原规则会在记录被换新时删光证据目录，新规则“记录读得通且找得到发起它的任务号”安全；留下的未登记目录只占空间，不重用编号、不影响 `evidence.verify`。
- **第 2 项：同意方向，但实现要改。** “最后一步刚取过”应只指真的取到；现在的 `looked` 无条件置真，见第 15 条。
- **K14 例外：同意。** `evidence verify [<编号>]` 只有一个可选位置参数，绑定没有歧义。

## 检查

| 检查 | 结果 |
|---|---|
| 格式 | 通过 |
| 静态检查（全部目标，警告即错） | 通过 |
| 完整工作区测试（不中途停） | **1254 通过 / 0 失败 / 3 忽略** |
| 接口导出与接口文件比较 | 逐字节一致（0） |

## 真机

- 记录 A–F 与原始输出一致；第一轮 E5 的两条 JSON 问题、第二轮剩下的文本问题，第三轮都已修；没有被轻轻带过的地方。
- 真机第一轮跑的是指纹 `56bca2cb768a4572`，之后只改了一处“不通过步骤名下没有列帧”与两条新测试，记录已写明；这一处与本轮代码一致。

## 结束

- HEAD 仍 **`7096df8`**；工作区 **50 行**（只多本记录）；指纹仍 **`115291f2390ce056`**。
- 反证改过的 `artifacts/mod.rs`、`supervisor/verdicts.rs`、`nodes/evidence.rs`、`evidence/mod.rs` 都已恢复；最后一次指纹与开始相同。

## 没能核对

- 没有起虚拟机，真机只读记录；`verify` 在真实检验机上的只读共享与 `/work` 挂载没有重跑。
- 没有做“判定封存与 `env.rm` 并发”的复现实验，Q17 是按代码路径与时序推出来的。

## 复看（第二轮）

- 开始：HEAD `7096df8`；指纹 **`52aecc8f55a59af4`**；工作区 **50 行**。符。
- 只看上一轮三处必须改、随之改的文字、修订 11 与真机第二轮；没有改源码。
- 反证后源码都已恢复，指纹与开始相同。

### 四处

1. **“看过了”只指看到了：改对了。** `step_ended` 现在 `looked = seen`；`look_once_more` 不再先问状态，先看定义里有没有显示，再直接取帧；`TARGET_EXITED`/`NOT_FOUND` 不算失败、不记限制，别的失败记一条。撤销 `looked = seen`，`a_look_that_failed_is_not_a_look_taken_the_end_of_the_execution_looks_again` 第 1059 行红；改回绿。

2. **判定进行中删工位：论证基本成立，但有一个洞。** `temporary_checkpoint` 走 `checkpoint_with` 的 `reserve_workspace_kind`，与 `env.rm` 的 `try_exclusive` 是同一把独占预约；`SpokenFor` 在保存点之前置、证据登记之后才清，所以“`env.rm` 要么看到判定在进行，要么看到证据已登记，要么保存点没打成”这条链是对的。提前返回、运行时重启、另一台工位的判定也都不误归档。
   **洞在 `rm_plan` 的早返回**：`kept`（工位现有检查点）为空时它直接 `Remove`，**没有看 `references_unknown`**。判定刚起、还没有打保存点、工位本来也没有检查点时，`env.rm` 会按“有引用”传进去，却仍然整体删除。契约修订 11 第 3 项说的是“按有引用办（归档、保留检查点）”；这里没有做到。撤销 `verdict_under_way` 的检查，`a_workspace_is_not_removed_while_a_verdict_of_it_is_under_way` 第 1085 行红；但“没有检查点”的那种情形测试没覆盖。

3. **串口缺口：补得对，但还剩一个窗口。** `Bench::step_began`/`Site::step_began` 多了步骤种类；同一次执行里每个 `boot` 之前 `keep_serial`，正好覆盖“命令返回后被测机自己关机、下一步又启动”的那一段。第一次执行的第一步不取是对的（前面没有这次判定的启动）；重复执行的第一步不取，是因为上一次 `run_ended` 已经取到末尾。
   但 **`run_ended` 之后、下一次执行的第一步之前** 如果被测机还写了串口，新的第一次 `boot` 因为 `same_execution == false` 不再取，重启会丢掉。这个窗口很小，但仍是缺口；**要么第一次 `boot` 也取一次，要么记一条限制**。撤销 `step_began` 里的 `keep_serial`，`what_a_boot_wrote_after_the_last_step_is_fetched_before_the_next_boot_discards_it` 第 1169 行红。

4. **屏幕没变时帧记在谁名下：改对了。** `name_the_latest_frame` 把已经存过的那一帧重新记到当前步骤名下；撤销它，`a_screen_that_has_not_changed_is_kept_once_and_named_by_each_step_that_saw_it` 第 1001 行红。改回绿。

### 文字与修订 11

- **第 2 项现在说准了**：正文与原因都写“取到过”，实现是 `looked = seen`。**同意。**
- **第 3 项方向对，但还不能标“已生效”**：契约要求“按有引用办（归档、保留检查点）”，而 `rm_plan` 在“没有现有检查点”时仍整体删除。要么改 `rm_plan` 让 `references_unknown` 先于空表判断，要么把契约改成“有检查点时归档，没有时整体删除”；前者更贴合第 3 项的理由。
- **设计 0014 §1.3、§1.6 与契约一致**；PROGRESS 末节记录了这四处，没有遗漏。

### 真机第二轮

- `a1`（不通过）与 `b1`（通过，含 `copy`、`file_sha256`、断电、重启）与记录一致；`b-verify` 是 `ok: e1 e2`。
- `c1`：判定起后打出 `save point c3`、`verifier ready`，此时链上还没有 `evidence.seal`；`c2` 的 `env.rm` 给出 `removed:false, archived:true`、保留 c1/c2/c3，**正是第 2 项要的行为**；`c3` 取消后 `c3-wait` 给出 `inconclusive (cancelled)`、证据 e3；`c4` 的 `evidence show` 显示 `origin: dev c3`，`c4-verify` 是 `ok: e1 e2 e3`；`c5` 再删仍是归档，保留三个检查点。**与记录一致。**
- `d-doctor` 的 `runtime-artifacts` 报 3 个文件、356057116 字节；与设计 §1.8 一致。**没有被轻轻带过的地方。**

### 反证

| # | 撤销 | 测试 | 红在哪 |
|---|---|---|---|
| 1 | `looked = seen` 改回 `true` | `a_look_that_failed_is_not_a_look_taken_the_end_of_the_execution_looks_again` | 第 1059 行 |
| 2 | 不看 `verdict_under_way_of` | `a_workspace_is_not_removed_while_a_verdict_of_it_is_under_way` | 第 1085 行 |
| 3 | `step_began` 里不 `keep_serial` | `what_a_boot_wrote_after_the_last_step_is_fetched_before_the_next_boot_discards_it` | 第 1169 行 |
| 4 | 不调 `name_the_latest_frame` | `a_screen_that_has_not_changed_is_kept_once_and_named_by_each_step_that_saw_it` | 第 1001 行 |

另自选一处：**`rm_plan` 在 `kept` 为空时先返回 `Remove`**。没有测试构造“判定进行中、工位还没有检查点”，所以不会红；这是第 2 处必须改的地方。

### 检查

| 检查 | 结果 |
|---|---|
| 格式 | 通过 |
| 静态检查（全部目标，警告即错） | 通过 |
| 完整工作区测试（不中途停） | **1257 通过 / 0 失败 / 3 忽略** |
| 接口导出与接口文件比较 | 逐字节一致（0） |

### 必须改

1. **`nodes/keep.rs` 的 `rm_plan`**：`kept` 为空时不能先返回 `Remove`；`references_unknown` 为真时应归档（即使没有检查点），否则契约修订 11 第 3 项在“判定刚开始、还没有保存点”时没有生效。
2. **串口在 `run_ended` 之后、下一次执行第一次 `boot` 之前的窗口**：要么第一次 `boot` 也 `keep_serial`，要么在限制里记一条；现在两边都没有。

### 一句话

**还要改；两处都补上后，修订 11 可以标为已生效，也可以提交。**

## 第三次看

- 开始：HEAD `7096df8`；指纹 **`1fc4d727360e0e1d`**；工作区 **51 行**。符。
- 只看复看时那两处（都改的是文字）、修订 11 与检查；没有改源码。
- 记录里不出现模型、工具、厂商的名字。

### 第一处：`rm_plan` 空检查点

**理由成立，不列为必须改；但测试有一个缺口。**

1. **“有检查点的”是原文的限定，同意。** L12 从修订 3 起一直写“对一台有检查点的工位”，修订 11 第 3 项沿用这一句；现在把“没有检查点的照常删除”写进契约、设计和 `rm_plan` 注释，是把原文的限定补明，不是改规则。**同意。**
2. **第 2 点的论证没有漏洞。** `temporary_checkpoint` 走 `checkpoint_with` 的 `reserve_workspace_kind`，与 `env.rm` 的 `try_exclusive` 是同一把独占预约；`env.rm` 从拿到它到删完都持有。因此：
   - 保存点已经打完：检查点已发布，`kept` 非空，`env.rm` 归档；
   - 保存点还没开始：它拿不到预约，等 `env.rm` 删完工位后已经没有记录，保存点失败，证据的来源只有工位名；
   - 保存点正在打：它持有预约，`env.rm` 根本拿不到 `try_exclusive`，不会进入这段。
   没有一种次序能让 `env.rm` 读到“没有检查点”之后、判定又发布一个检查点并把它的名字写进证据。**没有漏洞。**
3. **空归档没有意义，同意。** 没有检查点的工位归档后什么也不留，只多一条记录；整体删除与“按有引用办”的理由（不删被证据指着的检查点）不冲突。

**测试缺口（建议，不是必须）**：新加的 `a_workspace_with_no_checkpoints_has_nothing_to_keep_even_with_a_verdict_under_way` 先把工位停了，再起判定，所以它验证的是“停着的工位没有可打的保存点”，没有验证“运行中、还没有打保存点、`env.rm` 恰好在这时进来”。后者靠的是上面的独占预约论证，代码路径是对的；补一条运行中的测试会更稳。

### 第二处：执行结束之后的串口

**理由成立，同意。**

- 一次执行的记录以这次执行结束为界；`run_ended` 之后被测机再打印的东西不属于这次执行，也不属于下一次（下一次从 `boot` 重新开始，之前会清掉旧日志）。最后一次执行结束之后、检验机销毁之前的输出同样不属于任何一次执行。**不记限制是对的。**
- 上一轮补的是**一次执行之内**两步之间的缺口；那一段属于这次执行，必须收。两者不是同一件事。
- 没有“应该记在哪一次执行名下”的答案；硬记一条“永远相同的限制”只会让限制一栏失去意义。**同意不改。**

### 修订 11

**三项都可以标“已生效”。**

- 第 1 项（未登记目录的清理）与第 2 项（“取到过”）文字已对准实现；第 3 项现在把“有检查点的工位”写明，`rm_plan` 的空表行为与之一致，独占预约的论证成立。
- 第 3 项的实际保护是“有检查点、判定还在进行”的工位；没有检查点时没有可丢的东西，判定之后也打不成保存点。**同意生效。**

### 检查

| 检查 | 结果 |
|---|---|
| 格式 | 通过 |
| 静态检查（全部目标，警告即错） | 通过 |
| 完整工作区测试（不中途停） | **1258 通过 / 0 失败 / 3 忽略** |
| 接口导出与接口文件比较 | 逐字节一致（0） |

### 还有没有必须改

**没有。** 只建议补一条“运行中、没有检查点、判定进行中删工位”的测试；代码与文字都已对得上。

### 一句话

**可以提交；修订 11 可以标为已生效。**

## 开始与结束

- 开始：HEAD `7096df8`；工作区 51 行；指纹 **`1fc4d727360e0e1d`**。
- 结束：HEAD `7096df8`；工作区 51 行；指纹 **`1fc4d727360e0e1d`**。
- 没有改源码、设计、契约；只在本文件末尾追加。
