# M2-8 验收：被测机的保存点、恢复、差异

- 日期：2026-12-05
- 开始：HEAD `dfec62a`；指纹 **`e2afbfcd61b722c5`**；工作区 **43 行**。符。
- 验收对象：`target/reports/tasks/m28-files.txt` 的 41 个文件，设计 0012 与契约 L5（含修订 8）、L13 第 12 条，真机三轮记录与原始输出，特权脚本。
- 独立验收：没有默认实现或任务说明是对的；反证时临时改的源码都已改回。
- 记录里不出现模型、工具、厂商的名字；“特权脚本”“网络块设备”“设备管理服务”指那几样东西。

## 结论

**两处必须改，都是测试没有守住；实现本身没有发现必须改的错。**

- 第 2 条（记号写下之后的失败不删 `restore.tmp`）**没有会变红的测试**：把守卫改成“失败就删”，`the_seven_stop_points...` 仍然通过。这是一处覆盖缺口。
- 特权脚本没有 `load-renamed`（全部改名之后、删记号之前）这个断点；设计 §6 列了七个断点，脚本只做了六个。

**一句话：改完再看。** 补上这两条测试后可以提交；其余 19 条与 17a–17c 都符合，或只有不改变做法的小分歧。

## 逐条

### 1. `save` 的落盘与改名

**符合。**

- 每个文件 `copy_sparse` 边复制边摘要，`sync_all`；全部完成之后 `sync_dir(new)`；然后 `save.json` 用临时名+改名写入，再 `sync_dir(new)`；再等时限检查；最后把 `.new-<n>` 改名成 `t<n>`，并 `sync_dir(saves)`（`saves.rs` 100–136 行）。改名确实在所有落盘之后。
- 失败、超时、`save-copied-1`/`save-json` 退出，结果路径都 `remove_dir_all(new)`；进程被强行结束时留下 `.new`，下一条命令的 `remove_new` 清掉（144–146、424–446 行）。**对。**
- 测试 `the_seven_stop_points...` 的 `save-copied-1`/`save-json` 段覆盖了这两处。**对。**

### 2. `load` 的记号与 `restore.tmp`

**符合，但测试缺一条。**

- 每个文件复制后核对字节数与摘要；全部完成 `sync_dir(restore)`；`validate_restored`；时限检查；写 `restore.json`；`marker_written`；`sync_dir(state_dir)`；然后改名（215–257 行）。
- 结果失败时只在 `!marker_written` 删 `restore.tmp`（268–270 行）；记号写下之后任何失败都不删，留给下一条命令。**代码对。**
- **但没有测试守“记号写下之后某一步失败”**：`the_seven_stop_points...` 的 `load-marker` 是用停止开关让进程以 99 退出，不经过 `result.is_err()`；把守卫改成 `if result.is_err()` 后这条测试仍然通过。**没有测试变红，这是一处缺口。**

### 3. 收拾的第 1 件：先全部核对再改名

**符合。**

- `recover_restore` 先遍历记号里的每个文件：`restore.tmp/` 里有就核对字节数与摘要；没有就核对原位文件的字节数与摘要；全部放进 `pending`，**一个都没改名**（448–557 行）。全部通过后才逐个改名（558–564 行）。
- 测试 `restoration_checks_every_digest_before_renaming_anything` 三段：坏临时文件、坏已改名文件、坏最后一个文件；都断言其它文件还在 `restore.tmp`、记号还在。**对。**
- 反证：把临时文件的摘要检查改成永不失败，测试在第 72 行失败（`assert_error` 拿到成功/错码）。**红。改回后绿。**

### 4. 谁做收拾

**符合。**

- `save`、`load`、`diff`：拿到状态目录大锁、确认是这台、停着之后 `cleanup`（`saves.rs` 55–59、156–160；`compare` 的入口同样）。
- `up --resume`：确认是这台、停着之后 `saves::cleanup`（`commands.rs` 237–244）。
- `down --keep`：先停模拟器，再 `saves::cleanup`（`commands.rs` 678–690 一带）；**先停后收拾**，对。
- 不带 `--keep` 的 `down` 与新建的 `up` 只 `cleanup_diff_only`（594、145 行），因为整个状态目录要删，坏了也必须删得掉。**对。**
- `status` 不做，也没有拿大锁；保存点的改名是原子目录改名，`status` 只会看到 `.new`（不列）或完整的 `t<n>`，不会读到半份。**对。**

### 5. 反证第 2、3 条

**第 3 条红；第 2 条没有红。**

- 第 3 条：把 `recover_restore` 里 `restore.tmp` 的摘要检查改成 `if false && ...`；`restoration_checks_every_digest_before_renaming_anything` 在第 72 行失败。改回后绿。
- 第 2 条：把 `if result.is_err() && !marker_written.get()` 改成 `if result.is_err()`；`the_seven_stop_points_are_safe_and_the_next_command_finishes_the_work` **仍然通过**（3.00 秒，1 通过）。没有测试变红；这是发现，不是改动正确。
- 原因：`load-marker` 用停止开关直接退出，不返回错误；要守“记号之后失败不删”，需要一条在记号之后制造真实错误（例如改名失败）的测试。

### 6. 比较的失败路径

**符合。**

- `Scene` 管两层、两个块设备、子进程；`Mounted` 管挂载点。超时/信号：先结束子进程、卸两边、`scene.cleanup`，再删 `diff.tmp`。一对失败：结束子进程、卸两边、记 `skipped`，**继续下一对**；只有卸不掉才整个 `internal`。
- 创建层、没有空设备、接不上、等不到大小、重读分区表失败、一边挂上另一边挂不上、比较程序失败，都有对应的先拆后记；`down` 与下一条 `diff` 还能兜底。**没有发现会留下挂载点、块设备或进程的路径。**
- 一对失败之后，后面的分区仍会做（`continue`）。**对。**

### 7. 挂载标志与选项

**符合。**

- `MOUNT_FLAGS` 是 `MS_RDONLY|MS_NOSUID|MS_NODEV|MS_NOEXEC|MS_NOATIME`；`xfs` 的选项是 `nouuid`；`ext4`/`vfat` 没有 `noload`。**对。**
- 设备可写、挂载只读，所以 ext4 能回放日志。**对。**

### 8. 配对与 `skipped`

**符合。**

- 以 `(编号, 起始扇区)` 配对；只在一边有的分区、起始位置不同的分区都记 `skipped`，原因写明哪一边。
- 两边认出的文件系统不同、认不出、不在 ext4/xfs/vfat 表里，都记 `skipped`，原因带认出的名字。
- 整块盘接不上时，`disks` 里这一项 `partitions` 为空，`skipped` 的 `partition` 为 `null`；没有分区表的盘是编号 0 的整块。**与设计 §2.5 输出格式一致。**

### 9. 调用了哪些外部程序

**不只是任务里列的那几个。**

- `saves.rs`：没有 `Command::new`。
- `compare.rs`：
  - 建层：一个镜像工具；
  - 接/断块设备：一个块设备工具（连接与断开各一处）；
  - 让分区安定：设备管理服务（设计 §2.5 第 6.3 条写明了）；
  - 加载模块：一个加载模块的命令；
  - 比较：`<工具自己> diff`。
- 设计允许设备管理服务，所以**不是多出来的依赖**，但“只调用任务里列的那几个与它自己”这句话**不准确**：还调用设备管理服务；没有它也不失败（`let _`）。

### 10. `--files-only`

**符合。**

- `Options` 有 `files_only`，`parse` 认 `--files-only`；不带时走原路径。
- 它把软件包/服务/账户三节换成“认不出”的空结果，并把 `fold_files` 整个跳过（`diff/mod.rs` 343–354）；文件节因此不做任何归并。顶层 `skipped` 也不加三节（408–418）。**对。**
- 现有 `diff_*.rs` 测试一条没改，全部通过；`--files-only` 的那条测试也在 15 条工具测试里通过。**对。**

### 11. `wire.rs` 对三个回答的检查

**基本符合；`report` 里的内容不是按字段重建的。**

- `save`/`load`：`id` 是合法保存点编号；`files` 数量、名字、字节数、摘要都查；`load` 的 `files` 不能为空。
- `diff`：`from`/`to` 是编号；`firmware_vars` 只能是 `same`/`changed`；每块盘一项，盘名不重复；分区编号/起始扇区有序、不重复；文件系统只接受 ext4/xfs/vfat；`report` 必须是 JSON 对象且不超过 16 MiB；`skipped` 的 `partition` 可为 `null`。
- **`report` 是原样带过去的**：工具在 `report` 里多塞的字段会被调用方看到；只有外层（`disks`、`partitions`、`skipped` 等）是按字段重建的。`report` 是不受信任的展示数据，宿主不拿它当路径/命令，**这不构成越权**；如果要求“多一个字段就丢掉”，得再洗一遍 `report`。**建议**，不是必须。
- `16 MiB` 与设计/脚本一致。**对。**

### 12. `target.checkpoint`/`target.restore` 的锁与 `not_found`

**符合。**

- 先拿“被测机调用”锁，确认记录；拿到实例号后放开，驱动调用不占这把锁（`saves.rs` 49–106；`targets.rs` 的 `keep_target` 只在准备阶段拿）。
- 调用失败需要再看一眼时，`kept_failure` 再拿锁；拿不到就 `saves_error(..., locked=false)`，不问 `status`、不删记录。**对。**
- `not_found` 之后：`status` `absent` → 删记录、`NOT_FOUND`（没有被测机）；不是 `absent` → 按 `saves` 判断是哪个保存点；`status` 说 running → `BUSY`。**对。**
- `save` 的 `not_found` 只有“这台没了”；表里与 `load`/`diff` 分开。**对。**

### 13. `target.diff` 的同步检查与非只读

**符合。**

- 方法自己答：`from==to` → `INVALID_ARGUMENT`；没有记录 → `NOT_FOUND`；`status` 在运行 → `BUSY`；保存点不在 `saves` → `NOT_FOUND`。**不产生任务。**
- 任务里再检查一次；状态变了以同样错误码失败。**对。**
- 接口里 `read_only: false`、`long_running: true`；两个都进操作记录，用户接管时被拦下。**对。**

### 14. 错误码

**符合。**

- 没空间 → `BUDGET_EXCEEDED`；`mismatch` → `INTEGRITY`（消息带文件、说明现在的盘没动）；`save` 的 `invalid`（没有会变的盘）→ `INVALID_ARGUMENT`；`from==to` → `INVALID_ARGUMENT`；`running` → `BUSY`；保存点/被测机不存在 → `NOT_FOUND`；`busy`/`timeout`/`usage`/`internal` 照 0008。
- 反证：把 `mismatch` 改成内部错误，`the_tools_refusals...` 在第 248 行失败（期望完整性错误，得到内部错误）。**红；改回后绿。**

### 15. 宿主反证

**两条都红。**

- `diff_check` 删掉“在运行 → BUSY”：`what_diff_can_see...` 在第 204 行失败（拿到任务号，期望“忙”）。
- `mismatch` 换成 `INTERNAL`：`the_tools_refusals...` 在第 248 行失败。
- 两条都已改回并绿。

### 16. 命令行

**符合。**

- `target checkpoint` 一行编号；`target restore` 一行 `restored t1` 加固定说明；`target diff` 返回任务号，`--wait` 等到任务后渲染。
- 文本输出最多 60 行；`target diff --wait` 的测试 `target_diff_wait_renders_its_report` 通过。**对。**

### 17a. 分区节点

**符合。**

- `settle_devices` 让设备管理服务安定一次（失败不算错），用只读 `File::open` 做 `BLKRRPART`；`partitions` 从 `/sys/block` 读编号与起始扇区，**同一份清单连续 250 ms 不变且每个节点都打得开**才用，上限 5 秒；没有分区表返回编号 0 的整块盘；分区增减会让清单变化、重新计时。**对。**
- `open_settled` 与 `Mounted::mount` 只对“节点不在”（不存在/设备不在）重试，最多 2 秒；其它错误立即失败。**对。**
- 真实工位里看到的三件事都体现在实现里：只读打开、设备管理服务、250 ms 稳定。

### 17b. 挂载点

**符合。**

- `mount_points` 给出 `old-<盘>-<编号>` 与 `new-<盘>-<编号>` 两个目录；一对分区的两边不会落到同一个目录。
- 反证：把 `new` 改成与 `old` 同名，`the_two_sides_of_a_pair_are_mounted_in_two_places` 在第 1377 行失败（`left == right`）。**红；改回后绿。**

### 17c. `--keep` 与断电

**同意。**

- `--keep` 的停法就是断电，这个语义不能改；自动替使用者先落盘会把“断电”变成“干净关机”，要测断电的人就测不到。
- 在 `next` 里写明“这是断电、没落盘的会丢、先经 `target exec ...` 落盘”，并在 L13 第 12 条第一次停之前加一步落盘，是合适的：工具不替 agent 决定，但把代价说清。
- 运行时不应当自动落盘；**同意这样处理**。

### 17. 特权脚本与真机 A

**符合；脚本少一个断点。**

- 脚本造带分区表的盘、真模拟器、停下；保存、改盘（含只在日志里的文件）、比较、第二个保存点、互比、回到 t1、改坏保存点、恢复断在改名后/记号前、比较断在挂载后、保存断在复制中/写完 `save.json` 后、恢复断在记号后被 `down --keep` 做完、空间不够、比较收到结束信号、最后 `down` 清干净。**每一项都与设计 §6 对得上。**
- 真机第三轮 `target/reports/m2-8-real-3/a-script.out` 是 **17 个 ok**，最后一行 `all 17 checks passed`；与记录一致。**通过了。**
- **少一个断点：`load-renamed`（全部改名之后、删记号之前）。** 设计 §6 的七个停止点里，脚本只用了 `load-rename-1`、`load-copied`、`load-marker`、`save-copied-1`、`save-json`、`diff-mounted` 六个，没有 `load-renamed`。**必须补**；否则“全部改名之后、删记号之前”这条收拾没被真机守过。
- 脚本里 `load-marker` 之后的 `down --keep` 是真机 #13 的一步；**对**。

### 18. 真机第三轮 B 段与 L13 第 12 条

**符合，逐句走到了。**

1. 登录后先落盘；第 1 步。
2. 运行中 `target.checkpoint` →“忙”；第 2 步，`next` 含 `target down --keep` 与先落盘。
3. `target.down --keep` 后 `status` 是 `stopped`，`checkpoints` 空；第 3 步。
4. `target.checkpoint` 得 `t1`；第 4 步。
5. 不带定义文件的 `target.up` 再次启动；第 5 步。
6. 经 `exec` 建文件并落盘；第 5 步。
7. `target.down --keep`；第 5 步。
8. `target.diff --from t1 --wait` 列出这个文件，根分区没有进 `skipped`；第 6 步。
9. `target.restore t1` 后再启动，文件不在；第 7、8 步。
10. `target.down` 之后 `status` 返回“未找到”；第 6 步（C 段收尾）与 B 段收尾都做到了。

**每一句都有原始输出。对。**

### 19. 三轮真机记录与 D 段

**符合；前两轮的错在第三轮不再出现，D 段的原因有原始输出支持。**

- 第一轮：根分区全部进 `skipped`（分区节点当时不在）；第二轮：`cannot protect …/diff.tmp/m-main-1: Read-only file system`（两边挂载点同名）；第三轮：根分区正常、比较成功，前两处都不再出现。
- 第三轮 A 脚本 17 个 ok；B 段 L13 全过；C 段空盘 1 GiB 写 1000 MiB、`diff` 2.65 s、空盘在 `skipped`；**都符合。**
- 与期望不同的只有“比较进行中 `findmnt` 没来得及看到 `diff.tmp` 挂载”——比较约 2.4 s，命令返回后已结束；这是观察窗口，不是失败。
- D 段：登录服务日志是“没有可用的主机密钥，退出”，八个主机密钥文件都是 0 字节；原始输出支持“第一次启动的密钥没有落盘，断电后重启登录不进”的原因。**对。**
- 三轮没有把不符合的地方轻轻带过；第二轮的失败、第一轮的 `skipped` 都写明了。

## 反证记录

| # | 临时改动 | 测试 | 结果 | 改回 |
|---|---|---|---|---|
| 1 | `recover_restore` 的 `restore.tmp` 摘要检查改成永不失败 | `restoration_checks_every_digest_before_renaming_anything` | 第 72 行失败 | 是，绿 |
| 2 | `load` 的 `!marker_written` 守卫去掉（失败就删 `restore.tmp`） | `the_seven_stop_points_are_safe...` | **仍然通过（3.00 s，1 通过）**：没有测试变红 | 是 |
| 3 | `diff_check` 去掉“在运行 → BUSY” | `what_diff_can_see_at_once...` | 第 204 行失败 | 是，绿 |
| 4 | `saves_error` 的 `mismatch` 改成 `INTERNAL` | `the_tools_refusals...` | 第 248 行失败 | 是，绿 |
| 5 | `mount_points` 的 `new` 改成与 `old` 同名 | `the_two_sides_of_a_pair_are_mounted_in_two_places` | 第 1377 行失败 | 是，绿 |

**第 2 条没有红，是发现的覆盖缺口，不是改动正确。**

## 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **1042 通过 / 0 失败 / 3 忽略** |
| 完整工作区测试（独立环境） | **1145 通过 / 0 失败 / 9 忽略** |
| 工具目标测试（独立环境） | `target_saves` **15 通过 / 0 失败**；宿主验收 7 条通过 |
| 接口导出与接口文件比较 | 逐字节一致（0） |
| 真实工位第三轮 A 脚本 | **17 个 ok，rc 0** |

## 必须改

1. **第 2 条没有测试**：记号写下之后、任何一步失败都不能删 `restore.tmp`；现在没有一条测试会因此变红。**必须**补一条在记号之后制造真实错误（例如让改名失败）的测试，并断言 `restore.json` 与 `restore.tmp/` 都还在、下一条命令能做完。
2. **特权脚本缺 `load-renamed`**：设计 §6 的七个断点里少了“全部改名之后、删记号之前”这一处；真机 A 的 17 个 ok 也没有这一条。**必须**补一个“停止开关=`load-renamed`”的用例，断言记号还在、下一条命令删掉它、盘是 t1。

## 建议

- `wire.rs` 的 `report` 现在原样带给调用方；如果要求“多一个字段就丢掉”，需要再按字段洗一遍。现在作为不受信任的展示数据，可以不改。
- `target.checkpoint`/`restore` 在 `status` 说 running 时按 `BUSY` 答的边角，可以补一句说明。
- 特权脚本 #14 的 `no_space` 三次都用了同一个超大保留值；可以再测一次真的把盘写满，但不是必须。

## 可以不改

- 第 9 条多一个设备管理服务：设计 §2.5 已写明；没有它也不失败。
- 第三轮 `findmnt` 没看到 `diff.tmp` 挂载：观察窗口太短，不是比较失败。

## 结束核对

- HEAD 仍 **`dfec62a`**；工作区 **43 行**；指纹仍 **`e2afbfcd61b722c5`**。
- 反证改过的三个源文件都已恢复；最后一次指纹与开始相同。

## 没能核对

- 特权脚本只在真机记录里看到输出，没有在本机重跑；它要的镜像、块设备、文件系统程序不在本机。
- `xfs` 两份同 UUID 同时只读挂是脚本在真机上跑过的；本机没有重跑。
- 信号落在“等分区”与“挂载”之间的时序没有专门构造；靠 `diff-mounted` 与真机 #15 的结束信号。

## 复核（2026-12-05）

- 开始：HEAD `dfec62a`；指纹 **`a1ee58fb74ac78e2`**；工作区 **44 行**。符。
- 只复核上一轮的两条必须改与它们的副作用；没有改源码以外的仓库文件，没有起虚拟机。
- 只在本文件末尾追加。

### 结论

**两条必须改都改到位；但真机第四轮记录里“与期望不同的地方”那一句写错了。**

新测试在同一处改坏后确实变红，改回后 16 条全过；脚本第 14 步覆盖了“全部改名之后、只差删记号”，后面的步骤没有被它改变前提；第四轮原始输出两遍都是 18 个 `ok`，第 14 步在。**记录里把第 13 步的 `ok 14 - down --keep ...` 当成了第 14 步的原文**；第 14 步的原文是 `ok 15 - the marker was cleared ...`。这是记录错误，不是代码/脚本错误。

**代码、测试、脚本可以提交；真机记录那一句必须改。**

### 1. 反证：记号之后的失败

**变红了，红在第 578 行。**

- 把 `crates/sysemble-guest/src/target/saves.rs` 末尾的 `if result.is_err() && !marker_written.get()` 改成 `if result.is_err()`。
- `a_failure_after_the_marker_keeps_what_is_not_in_place_yet` 失败：`crates/sysemble-guest/tests/target_saves.rs:578:9`，断言“`disk-1.qcow2` 还在 `restore.tmp` 里”不成立——`restore.tmp` 被整个删了。
- 改回之后，`target_saves` **16 通过 / 0 失败**。
- 这个测试真的守住了上一轮缺的那条：它让第二个文件的原位变成一个非空目录，改名在记号之后真实失败。

### 2. 新测试的断言

**够，且比上一轮多守住了“第二次失败也不丢”。**

它断言了：

- 记号 `restore.json` 还在；
- 已经换上去的 `overlay.qcow2` 不在 `restore.tmp/`；
- 还没换上去的 `disk-1.qcow2`、`vars.fd` 都在 `restore.tmp/`；
- 挡着的东西还在时，下一条命令（`save`）也失败，记号与两个临时文件都还在，`saves` 仍只有 `t1`；
- 挪开之后，下一条命令做出 `t2`，记号与 `restore.tmp/` 都没了，三个文件逐字节等于 `t1` 与 `t2`。

**还可以加而没有的**：第一次失败之后立刻断言“已换上去的 `overlay.qcow2` 逐字节等于 `t1`”，而不是等到最后；以及断言第二次失败的退出码/消息。不是必须。

### 3. 脚本第 14 步与后面的步骤

**第 14 步断言的是要的东西；后面的步骤没有被它改变前提。**

- 第 14 步：用停止开关 `load-renamed` 在“全部改名之后、删记号之前”退出；断言记号还在；三个文件都已经是 `t2`；`status` 正常；下一条 `load t1` 之后三个文件都是 `t1`；`nothing_left` 确认记号、`restore.tmp/` 都没留下。**对。**
- 第 15 步“放不下”：它开始时盘是第 14 步做完的 `t1`；保存/恢复/比较都因空间被拒，前后摘要一致，`saves` 仍是 t1–t4。**前提没被第 14 步改变，对。**
- 第 16 步“结束信号”、第 17 步“再启动”：第 17 步从 `t1` 启动，`boot` 是 2，之后 `down` 清干净。**对。**
- 步骤顺延后，编号与 `ok` 序号差 1：第 14 步是 `ok 15`，这是脚本按“检查项”计数的正常结果；不是错。

### 4. 真实工位第四轮

**两遍都是 18 个 `ok`，第 14 步在；但记录的那句说明是错的。**

- `target/reports/m2-8-real-4/a-run1.out`、`a-run2.out`：两遍都以 `target_saves_root: all 18 checks passed` 结束；第 14 步段是：
  ```text
  # 14. a restore that is cut off after the last file, with only its marker left to remove
  ok 15 - the marker was cleared and the next restore ran: all three files are t1
  ```
- `docs/acceptance/M2-8-real-machine.md` 的“与期望不同的地方”却写：
  ```text
  第 14 步的实际原文是：
  ok 14 - down --keep rolled it forward: all three files are t1
  任务里写的是 `ok 14 - the marker was cleared ...`
  ```
  这是把**第 13 步**的 `ok 14` 当成了第 14 步。原始输出第 13 步是 `ok 14 - down --keep ...`；第 14 步是 `ok 15 - the marker was cleared ...`。**“任务说明写错”是真的；记录“照实记下”这一句不实。**
- 结论：**两遍 18/18、第 14 步通过，没有问题；记录的那一段要改。**

### 5. 全套检查

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **1042 通过 / 0 失败 / 3 忽略** |
| 接口导出与接口文件比较 | 逐字节一致（0） |
| `target_saves`（独立环境） | **16 通过 / 0 失败** |

反证再跑一次：改坏时新测试第 578 行红；改回后 16 条全绿。

### 必须改

1. **`docs/acceptance/M2-8-real-machine.md` 的“与期望不同的地方”**：它把第 13 步的 `ok 14 - down --keep ...` 当成第 14 步，接着说任务里写的 `ok 15 - the marker was cleared ...` 与实际不同。实际原始输出第 14 步就是 `ok 15 - the marker was cleared ...`；任务说明的 `ok 14` 才是笔误。**必须**把这一段改成“第 14 步是 `ok 15`；任务说明写成 `ok 14` 是笔误”，不要把它记成记录的“实际原文”。

### 建议

- 新测试可以在第一次失败后立刻断言已换上去的 `overlay.qcow2` 等于 `t1`，不是必须。
- 脚本第 14 步可以再断言一次 `status` 里的 `saves` 没有多出保存点，不是必须。

### 结束核对

- HEAD 仍 **`dfec62a`**；工作区 **44 行**（只在本记录末尾追加，行数不变）；指纹仍 **`a1ee58fb74ac78e2`**。
- 反证改过的 `saves.rs` 已恢复；最后一次指纹与开始相同。
