# M3-8 二分、断电后再起、场景等待 验收

- 起点与终点：`18b50d2`；23 个被验文件指纹都是 `b27398cfb569d885672aa0b7426bbd8be7d9c1c0fb6e050b210ec9db87d798d1`。
- 构建目录 `/tmp/a38-target`；长检查第三次在 `target/reports/m3-10-long3/`。
- 只写了本记录；没有改被验文件。

## 结论

**不可推送。** 核心、工位一侧、登记、场景等待和长检查都已经立住；但有一处清理时的用户接管会被当成 `leftover` 而不是 `USER_IN_CONTROL`，以及一处“命令解释器只在两处”的定稿冲突。

## 契约与设计

- **N13 的步骤**：前提顺序、`.git` 目录、固定定义、解析两端、对调拒绝、第一父提交线、10000 上限、先验两端、`endpoints_invalid`、跳过、`found`/`ambiguous`、64 次、取消时的 `remaining`，代码与 0015 一致。
- **提交号**：工位报来的每个提交号过 `commit_id`；此后只作标签与一个 argv 参数，不拼路径、不进命令解释器；`rev-parse` 带 `--end-of-options`；版本控制命令都带 `safe.directory=*`。
- **L12**：运行时只在宿主上 `has_git_dir` 看目录，不在宿主上对共享目录执行版本控制命令；准备、解析、第一条父线、检出、构建、删除都在工位里。
- **输入根**：`plan.below` 是共享目录下的二分源码目录，每个输入经 `artifacts::look`；文件不在/改名/超限 → 跳过，原因附在 `build_output_tail` 最后一行。
- **名额/预算**：任务开头只算工位与检验机，永远放不下 → `BUDGET_EXCEEDED`；每一步等判定名额、比较、内存，排队不报 `BUSY`。
- **结果**：`found` 0、`endpoints_invalid` 1、`ambiguous` 2、取消照给；`first_bad`/`last_good`/`remaining` 与 0015 §8 一致。
- **对。**

## 核心

- **`Search`**：中点、跳过后的交替、`lo`/`hi` 单调、`tried` 不重复、64 次只数 `judged`、两端的四种组合、`Found`/`Ambiguous`/`EndpointsInvalid` 都与 §6 一致；测试覆盖 n=1/2/3/7/64/1000 和 limit。
- **`Search` 的 n=10000 没有单独一行**；上限本身由 `first_parent_line` 的 10001 拦截，但 0015 §10 写了 n=10000。**建议补**，不列必须改。
- **`Search::record`** 对未请求的步 panic；这是调用者的错，合理。
- **`Ending::Ambiguous` 的 `first_bad` 是 remaining 的起点**，与接口注释一致。
- **`bisect_steps`**：准备、解析、`is_ancestor`、第一条父线、父提交检查、`Search` 循环；步号、提交、归类、范围进度都对。
- **`bisect_step`**：说明 → 检出 → 构建 → 看输入 → 等检验机 → 判定 → 归类；检出失败/构建失败/超时/输入不能用都跳过，构建跳过不计数；取消在构建/等待/判定三条路都结束为 `cancelled`。
- **清理**：正常、错误、取消都 `remove`；用户接管时跳过并写 `leftover`。**但见必须改 1。**

## 工位一侧

- **每个方法开头** `admit_shared(..., "bisect.run", actor)`；用户接管时 `WorkError::UserInControl`，不执行命令。
- **准备**：`mkdir`、写 `.gitignore`、删旧目录、`clone --shared --no-checkout`；重复准备会删除旧源码目录。
- **解析/祖先/第一父线/父提交/说明**：都经执行器，提交号经过校验；`--end-of-options`、`safe.directory=*` 都在。
- **检出**：`checkout --force --detach` 后 `clean -ffdxq`；失败回 `Ok(Err(版本控制命令的话))`，**检出失败标准错误也拿到**。
- **构建**：受管单元 `<任务号>-<序号>`；二分提交环境变量；标准错误并进标准输出；每秒看状态与 `stop()`；超时/取消都停单元；输出只留末尾 64 KiB；进入前保持唤醒，结束或出错都放掉。
- **删除**：`rm -rf` 这个任务的二分目录；失败成为 `leftover`。
- **控制检查**：单测覆盖每个方法在用户接管时都拒绝且不执行任何命令。

## 测试

- **17 条套接字测试** + **4 条工位单测**，覆盖：
  - `found` 第 5 个、第 6 个构建坏仍 `found` 且第 6 个 `skipped`；
  - 原样对调 → `INVALID_ARGUMENT`、无判定无证据；好的给第 5 个 → `endpoints_invalid`、两条证据；
  - 矩阵、`.git` 是文件/链接、好的不在第一父线、10000 上限、永远放不下；
  - 构建超时、输入不在、删除失败 `leftover`；
  - 三条取消（构建中、等检验机、判定中），`remaining` 与证据断言；
  - 中途接管（不调删除、消息有步数与 `evidence list --job`）、第二个二分 `BUSY`；
  - `check/v2` 的判别断言、每一步证据的 `bisect.commit`、`evidence.verify`、`evidence.list --job`。
- **三条取消各连跑 10 次，30/30 通过**（每次 3 passed，0 failed，约 6 秒）。
- **仍缺的测试**：**用户接管发生在最后一步之后、清理之前**时，`remove` 返回 `UserInControl` 应当让任务以 `USER_IN_CONTROL` 结束、不写正常结果；现在没有这一条（见必须改 1）。
- **测试不能抓住的**：`Search` 的 n=10000 只走 `first_parent_line` 的拦截，状态机本身没有 10000 个候选的表；建议补。
- **`Site::start_again`**：默认仍是 `up_again_for(None)`；`WorkspaceSite` 给网络、槽位、旁边的被测机，`VerifierSite` 给同一槽位与本执行的网络；两处新测试分别从 `check.run`、`verify.run` 走断电再 `boot`，都是 3 个 `boot` 且全 `pass`。把 override 退回默认实现（无网络）时，端口断言会失败；把 `start_again` 退回“不 resume”时，第二个 boot 会失败。**能。**
- **0014 §11.3**：`VerifierSite::start` 记第一次启动的命令行，`start_again` 不再记；已有“证据保留第一次命令行”的测试仍过。

## 登记与命令行

- `bisect.run`：长任务、非只读、`target_param: env`；错误清单含 `INVALID_ARGUMENT`、`NOT_FOUND`、`PROTECTED`、`BUSY`、`BUDGET_EXCEEDED`、`GUEST_UNREACHABLE`、`USER_IN_CONTROL`、`TIMEOUT`、`CANCELLED`、`INTERNAL`。
- CLI 参数与 N13 一致：`<工位> --good --bad --build --file [--repeat] [--build-timeout]`；`--wait` 走公共等待；`--help` 的 `--build` 写明命令解释器。
- 接口导出与 `spec/api/v1.json` 一致。
- **`bisect.run` 在 CLI 的默认 `--wait` 下把 `job.wait` 的 `timeout_s` 设为 60 秒，不是方法参数；与其它长任务一致。**

## 真机（第三次长检查）

| 项 | 结果 |
|---|---|
| R200 材料 | PASS |
| R220 场景（正确迁移 pass、第 5 个提交之后 fail） | PASS：失败在钥匙检查那一步，不在端口/版本之外的步骤 |
| R221 矩阵四格 | PASS：四格都 pass、四条证据、`--job` 找回四条；超预算格记 `budget` |
| R222 二分 | PASS：正确迁移找到第 5 个；构建坏的第 6 个记 `skipped`；对调 `INVALID_ARGUMENT`；好的给第 5 个 `endpoints_invalid`；每条证据 `evidence.verify`；源码目录不在、仓库干净 |

- `SUMMARY 4 passed, 0 failed, 0 skipped`；R222 1577 s；M3 段 2521 s；exit 0。
- **R222 原文**：plain `found`、`first_bad` 第 5 个、5 步；broken `found` 第 5 个、第 6 个 `build_exit:1`、`class:skipped`、无证据；对调 `INVALID_ARGUMENT`（`bad ... is not a descendant of good ...`）；好的给第 5 个 `endpoints_invalid`、两步各带证据。
- **R220 的两步 `ss -ltn` 等待**：第一次启动服务晚于登录提示，断电再起时迁移在服务之前；等待是场景本来的前置条件，端口与版本判据没有放宽。**R220 仍要求坏迁移失败在钥匙检查那一步；R221 从“四格有证据”收紧到“四格都 pass”。**
- 第一次、第二次长检查的失败（R220 端口 `refused`、R222 找到错的提交/端点无效）在第三次都消失；第三次是这一包的直接证据。

## 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1396 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |
| 真机脚本自测 | **通过**，55 passed / 0 failed |

## 必须改

1. **最后一步之后、清理之前用户接管，任务仍会以正常结果结束。**
   - `run_bisect` 只在 `bisect_steps` 返回错误码 `USER_IN_CONTROL` 时跳过清理并写 `leftover`；如果 `bisect_steps` 已经正常结束，而 `bench.remove()` 因用户接管返回 `UserInControl`，它被当作普通的“删除失败”写进 `leftover`，随后照样返回 `found`/`ambiguous`/`cancelled` 的结果。
   - 0015 §7.2 要求“每件工位里的事之前查控制权；发现用户接管：任务以 `USER_IN_CONTROL` 结束、不清理”。删除也是一件工位里的事。
   - 改法：把 `remove` 的 `WorkError::UserInControl` 与 `bisect_steps` 的同一个错误同样处理——不返回结果对象，返回 `USER_IN_CONTROL`，消息里保留已做步数与 `evidence list --job`；并加一条“最后一步后接管”的测试。

2. **“命令解释器只在两处”的定稿冲突。**
   - 0015 §3 写“参数一律以 argv 传……只有构建命令用命令解释器”；第一轮任务书说两处是写 `.gitignore` 与构建；同一条任务书又说 `check_out` 为拿到标准错误要用命令解释器包 `checkout`/`clean`。
   - 实现因此有三处：`.gitignore`、`checkout`/`clean`、构建。功能与安全都对（提交号经过校验，脚本是固定的），但验收口径“只在两处”对不上。
   - 需要定稿：要么在 0015/任务书里把 `checkout`/`clean` 的标准错误合并写成第三个明确例外，要么改执行器让短命令也能拿到标准错误，去掉这一处。

## 建议

- 补 `Search` 的 n=10000 表；现在只靠 `first_parent_line` 的 10001 拦截上限。
- 补 `env.finish`/`shutdown` 之后二分记录的清理边界测试；不是这一包的核心，但和 M3-10 的停机保留相邻。
- 取消测试已确定 30/30；保留三次 10 次的跑法，别用单次结果代替。

## 第二轮

- 起点与终点指纹都是 `0d57e19be7f3012c9f7ff90395719faefd83c902307b932392b227024ada314e`（24 个文件）。
- 构建目录 `/tmp/a38b-target`；只写了本记录。

### 结论

**不可推送。** 第一轮两条必须改的处理都站得住，n=10000 和新测试也到位；但 0015 §7.4 写的“工位停下时任务被中断，与 `env.run` 一样”与实际不一致，需要改设计或改行为。

### 第一轮两条

1. **最后一步之后、清理之前用户接管：保留实现，改设计。**
   - §7.1 把“用户接管着”列为清理做不到的一种、写进 `leftover`；§7.2 现在明确只管步骤做到一半的时候，只剩清理时结果照给、`leftover` 写明。
   - **站得住**：所有步骤都完成、结论完整；用户接管没有让任何一步的结论不可信，换成 `USER_IN_CONTROL` 只会让人重跑。N13 没有要求清理失败必须变成任务错误；0015 原来的两句话说不到一起，现在只剩一种读法。
   - **测试**：`a_takeover_after_the_last_step_keeps_the_result_and_reports_the_leftover` 让替身的 `remove` 先查控制权、回 `UserInControl`；断言 `found`、第 5 个、`leftover` 含用户与路径。若把 `remove` 的 `UserInControl` 当成任务失败，就没有结果对象，测试在 `outcome["status"]` 处失败。**能抓住。**
2. **命令解释器的三处：设计改为如实写三处，不改代码。**
   - `.gitignore`（重定向）、检出与清理（`exec 2>&1; "$@"` 合并标准错误）、构建（契约给的就是一条 shell 命令）。
   - **如实**：三处的脚本都是固定文字，变的东西作为位置参数；提交号经过校验，不拼进脚本。第一轮任务书自己既说“两处”又要求检出的标准错误，0015 现在把第三个例外和理由写清了。**接受。**
   - 要去掉中间那处，得让 M1 的短命令通道也带回标准错误；不是这一包该动的。

### n=10000 与新测试

- `bisect/tests.rs` 的 `every_first_bad_position_is_found_without_skips` 现在跑 n=1/2/3/7/64/1000/10_000；全量测试通过。
- 新接管测试通过；17 条套接字测试现在是 18 条，4 条工位单测不变。

### 0015 §7.4 与实际

- 0015 写：“工位停下、还原、重置时任务被中断，与 `env.run` 一样。运行时退出同样中断，下次启动时记为中断。”
- **实际**：
  - `env.down`、`env.finish` **不调用** `interrupt_env`；只有还原与重置调用。
  - `bisect` 不在“比工位活得久”的类里，但它也没有在整段任务期间占住工位的共享名额；`env.down` 可以在两步之间停下工位。停下之后，二分的下一件工位里的事失败，任务按 §7.3 以那个错误结束，已登记证据都在；**不是 `interrupted`，也不是带 `cancelled` 结果的取消**。
  - `env.run` 在整段脚本期间占着共享名额，M1 的 R55 量到“命令运行中 down 得 BUSY”；它根本不会在运行中被 `env.down` 停下。**两者不一样。**
- **必须改**：要么让 `env.down`/`env.finish` 在停工时把二分任务标为中断（写明理由与已有证据），要么把 §7.4 改成实际：“二分不在比工位活得久的类里；工位停下不主动中断，下一件工位里的事失败，任务以那个错误结束；`env.run` 因持有共享名额会让 down 返回 BUSY。” 并加一条 `env.down` 中途的测试。

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1397 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |
| 三条取消各连跑 10 次 | **30/30 通过**（每次 3 passed，约 6 秒） |

### 必须改

1. **0015 §7.4 与实际的停工行为不一致**：`env.down`/`env.finish` 不中断二分任务，二分的下一件工位里的事失败、任务以那个错误结束；`env.run` 则因持有共享名额让 `env.down` 返回 `BUSY`，两者不是“一样”。按上面两种改法之一处理，并加测试。

### 建议

- 如果选“不主动中断”，把 `env.down` 中途的行为写成一条测试：二分任务最终是错误（不是结果），已做步骤的证据仍在；如果选“中断”，写明 `interrupted` 与 `cancelled` 的区别。
- 0015 的状态行已经指向第一轮记录；第二轮结论通过后，把“实现验收”那句补上“第二轮”。

## 第三轮

- 起点与终点指纹都是 `500268696b76240acacd3617f83938791f7c3e94d7dbea6a30e842781dfe5210`（24 个文件）。
- 构建目录 `/tmp/a38c-target`；只写了本记录。

### 结论

**不可推送。** §7.4 的改写与取舍成立；但新加的单测只试了工位一侧五个方法，`is_ancestor`、`first_parent_line`、`first_parent`、`subject` 没有试，和任务说的“每个方法”不符。

### §7.4 的改写

- 新文字把三件事分开：
  - **工位停下**（`env.down`、`env.finish`）：不主动中断；下一步工位里的事失败，任务照 §7.3 以那个错误结束，证据都在，源码目录留在工位盘上并写进消息。
  - **还原、重置**：中断。
  - **运行时退出**：中断，下次启动记为中断。
- 与实现一致：`env.down`/`env.finish` 不调用 `interrupt_env`；还原、重置调用；`bisect` 不像 `env.run` 那样整段占着共享名额，所以两步之间 `env.down` 可以成功，而 `env.run` 期间 `env.down` 回 `BUSY`（M1 R55）。
- **取舍站得住**：N13 没有规定工位中途停下；让二分整段占着工位，几小时里 `env.down`、检查点都回 `BUSY`，代价大于收益；现在不丢证据、错误说得清，且与 `env.run` 的差别写明了。**接受。**

### 新测试

- `a_workspace_that_is_not_running_fails_every_method_without_a_command` 建一个不在运行的工位，对 `prepare`、`resolve`、`check_out`、`build`、`remove` 断言 `Failed`/`Unreachable`（不是 `UserInControl`），并核对执行器的调用数没有增加。
- 若把“工位不在运行”映射成 `UserInControl`，`not_user` 直接失败；若在失败前先执行一条命令，`before/after` 的调用数会变。**这两类错误能抓住。**
- **漏了四个方法**：`is_ancestor`、`first_parent_line`、`first_parent`、`subject`。它们和已试的五个一样走 `check`，但任务要求“每个方法”，现在没有覆盖；如果其中某一个被错误地映射成 `UserInControl` 或先执行命令，测试不会知道。**必须补。**

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1398 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

1. **“工位不在运行”的测试只覆盖了五个方法**：补 `is_ancestor`、`first_parent_line`、`first_parent`、`subject`，同样断言不是 `UserInControl`、调用数不变。补完后才满足“每个方法”。

### 建议

- 这个测试可以顺便把每个方法的名字放进一个断言消息，失败时能看出是哪一个；现在 `not_user` 只打印结果，四个方法一起加时容易分不清。

## 第四轮

- 起点与终点指纹都是 `ad02ade854a7d1b004e95c72bbd51915c36504077cfa7b250dc320237413ac25`（24 个文件）。
- 构建目录 `/tmp/a38d-target`；只写了本记录。

### 结论

**可以推送。没有必须改的。**

### 补上的四个方法

`a_workspace_that_is_not_running_fails_every_method_without_a_command` 现在覆盖工位一侧全部九个方法：

- `prepare`、`resolve`、`is_ancestor`、`first_parent_line`、`first_parent`、`subject`、`check_out`、`build`、`remove`。
- 每个都断言结果是 `Failed`/`Unreachable`，不是 `UserInControl`；`not_user` 的第一个参数是方法名，失败消息能看出是哪一个。
- 执行器的调用数在全部调用前后不变；任何方法在失败前先执行一条命令都会被抓住。
- 把“工位不在运行”映射成 `UserInControl`，`not_user` 立即失败；把某一条命令挪到检查前面，调用数变化。**能抓住这两类错误。**

### §7.4

- 上一轮的改写与新测试一致：工位停下不主动中断、下一步失败、任务按 §7.3 以错误结束、证据都在；还原/重置与运行时退出中断；`env.run` 因整段占着共享名额，`env.down` 回 `BUSY`，与二分不同。
- 没有新的不一致。

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1398 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

**没有。**

### 建议

- 无需再改。若以后 `Workbench` 增加方法，这个测试的方法列表要跟着加；可以把九个调用改成一张表，避免再漏。
