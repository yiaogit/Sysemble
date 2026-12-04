# M2-1（被测机的驱动）独立验收

- 日期：2026-12-04
- 被验收：基线 `0b95bd1` 之上 48 个未提交文件；文件指纹开工、收尾均为 `0abac4f56df316d5`。
- 依据：`docs/design/0008-target-driver.md`（含“定稿后补充”）、`docs/plan/M2-contract.md` L4/L5/L6/L16 修订 4、`crates/sysemble-api/src/methods/target.rs`、`target/reports/m2-1-guest.md`。
- 边界：没有起真实虚拟机、没有运行真实模拟器、没有跑 `tools/e2e`、没有执行已安装的命令；没有安装软件；只新建了本文件。

## 结论

**宿主一侧：必须改才能提交。** 两处会留下“宿主没有记录、驱动那边却有一台在跑”的顺序（`service.rs:260-267`、`service.rs:364-373`），一处把工位自己会打出的合法 `down` 回答判成坏答案（`wire.rs:349-354`）。

**工位里的一半：可以提交。** 八个子命令与 §2/§3/§4 的字段、退出码、命令行、清理规则基本一致；报告 §5 的第 9 条本身符合 0008 §4.4 的 `exit` 可为 `null`，对不上的是宿主解析，不是这一半。

**0008 定稿后补充的几句：可以接受。** 看护进程与模拟器不持有调用方的标准流、四个固件路径、五个环境变量、选项串里路径逗号加倍，都在代码里落到了；这几句没有引入新的契约冲突。真正没有验证的是真实模拟器下的停住/放行与固件/显示，这属于 0008 §6 已列的未验证项。

## C. 检查命令与数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **798 通过 / 0 失败 / 2 忽略** |
| 接口导出与 `spec/api/v1.json` 比对 | 无差异，0 |
| 桌面端格式检查 | 通过 |
| 桌面端静态检查 | 通过 |
| 桌面端测试 | **152 通过 / 0 失败 / 2 忽略** |
| 界面逻辑测试 | **6 通过 / 0 失败** |
| `target::` 单元测试，连跑 3 次 | 每次 **61 通过 / 0 失败** |
| `target_acceptance`，连跑 3 次 | 每次 **9 通过 / 0 失败** |
| 工位内一半，在另一平台的容器里重跑 | **81 通过 / 0 失败** |

本机完整测试的 798 不含只在另一平台运行的 target 集成测试；任务给出的 819 是那一侧完整工作区的数字，本轮没有在那一侧重跑整个工作区，只重跑了 `sysemble-guest` 一包。工位内一半的 81 个测试全部通过，没有残留的假进程（报告第 4 节的检查），与任务给出的 81 一致；报告里写的 80 是旧数字。

## A. 宿主一侧

### A.1 §5.2 的规则—代码—测试

| 规则 | 代码 | 测试 | 结论 |
|---|---|---|---|
| 标准输出不超过 64 KiB | `wire.rs:21-22,46-49`，`STDOUT_MAX` | `wire::tests::an_answer_is_one_line_of_json_object_and_nothing_else` | 有 |
| 恰好一行 JSON 对象 | `wire.rs:50-59` | 同上；`target_lifecycle::group10_usage_errors_keep_one_json_line` | 有 |
| 成功码与错误对象不能同时出现，错误码与退出码必须对应 | `wire.rs:61-69,72-104` | `an_error_needs_a_code_and_an_exit_code_that_agree` | 有 |
| 数值范围：`boot`、`pid`、`ssh_port`、`saves`、`since/next/size/bytes`、`width/height`、`textbuf`、`sent`、`bytes` | `wire.rs:178-513` | `up_is_read_and_its_numbers_are_checked`、`status_tells_absent_running_and_stopped_apart`、`a_status_that_contradicts_itself_is_refused`、`down_has_to_fit_what_was_asked`、`serial_offsets_have_to_add_up`、`a_frame_and_a_text_buffer_have_to_be_plausible`、`no_more_goes_out_than_was_handed_over` | 有 |
| `--out` 文件从工位目录逐级打开、每级不跟随链接 | `exchange.rs:56-77`、`120-134`；`open_dir_at`/`open_root` | `the_exchange_directory_is_never_reached_through_a_link` | 有 |
| 输出文件不跟随链接 | `exchange.rs:120-134`（`O_NOFOLLOW`） | `an_output_that_is_a_link_or_has_two_names_is_not_read` | 有；反证也失败 |
| 输出文件只有一个名字 | `exchange.rs:140`（`nlink==1`） | 同上 | 有；反证也失败 |
| 普通文件、非阻塞 | `exchange.rs:122-142`（`O_NONBLOCK`、`is_file`） | `a_fifo_in_place_of_an_output_does_not_block`、`an_output_that_is_a_link...` | 有 |
| 大小上限 | `exchange.rs:143-147` | `an_output_larger_than_allowed_is_not_read` | 有 |
| 整个读取 5 秒上限 | `exchange.rs:32,148-166` | **没有** | **缺测试** |
| 字节数与 SHA-256 必须与报的一致 | `exchange.rs:184-198`；调用处 `guest.rs:183-187,206-210,236-240` | `what_was_read_has_to_be_what_was_described`、`guest::serial_bytes_are_read_back_checked_and_removed`、`an_output_that_is_not_what_was_described_is_refused` | 有 |
| PNG 文件头的宽高与报上来的一致 | `exchange.rs:200-210`；`guest.rs:211-217` | `png_dimensions_come_from_the_header_only`、`guest::a_frame_has_to_be_a_png_of_the_size_it_claims` | 有 |
| 文字的截断与控制字符 | `wire.rs:24-29,106-136`；错误消息 `wire.rs:88`；`guest/error.rs:140-145` | `text_from_the_tool_is_cut_and_cleaned` | 有 |
| 宿主不使用驱动交回的任何路径 | `guest.rs:76-81,168-179`（文件名一律宿主取）；`wire.rs` 只解析字段，不打开路径 | **没有直接测试** | **缺测试；代码上成立** |
| 收到的原文不进错误消息 | `wire.rs:46-57,82-87` | `what_was_received_is_not_repeated_in_the_refusal` | 有 |
| 失败时 `stderr_tail` 只取最后 20 行、每行 400 字节 | `wire.rs:89-98`；`guest/error.rs:59-66` | `a_failed_start_carries_the_last_twenty_lines_and_only_it_does` | 有 |
| 错误对象里的 `sent` 只给 `invalid` | `wire.rs:100-102` | `a_key_refused_part_way_says_how_many_went_out`；`no_more_goes_out...` | 有 |

### A.1 的缺测试

- **`exchange.rs` 的 5 秒读取上限没有测试。** 代码在两次读取之间检查 `READ_TIME_LIMIT`，但一个能缓慢供数的普通文件/被换过的文件没有测试；这是 A.1 明确要求的一条，不算行为错误，但**建议补**。
- **`wire.rs` 的 `since == asked_since` 没有直接测试。** 反证把这一条去掉后 `serial_offsets_have_to_add_up` 仍通过：它用“错误偏移”的用例还同时让 `next` 加不上，没单独覆盖“`since` 不同但其余都对”。**建议补**一个只让 `since` 不同的用例。
- **“宿主不使用驱动交回路径”只有代码，没有测试。** 代码是 `Exchange::fresh_name` 生成名字、`guest_path` 只在命令行里拼接；建议加一条替身返回绝对路径/`..` 的测试，确认宿主仍只读自己选的文件。
- **`down --keep` 在“停着且记录里没有 exit”时，宿主与工位内一半对不上**：见 A.3/B.2。

### A.2 §5.4 的行为

| 情况 | 代码 | 结果 | 测试 |
|---|---|---|---|
| 没有记录、`target.up --file` | `service.rs:226-268` | 新建；已有运行/停着则 `BUSY` | `a_workspace_holds_one_target...` |
| 没有记录、`target.up` 不带 file | `service.rs:273-275` | `NOT_FOUND` | `a_target_is_started...`、`a_target_that_stops...` |
| 没有记录、`target.status` | `service.rs:314-317` | `NOT_FOUND` | 同上 |
| 没有记录、`target.serial` | `service.rs:448-450` | `NOT_FOUND` | 同上 |
| 没有记录、`target.down` 不带 keep | `service.rs:364-374` | 成功；调用驱动清掉无人认领的目录 | `a_target_that_stops...`、service 单元 |
| 没有记录、`target.down --keep` | `service.rs:364-373` | 成功，但**不调用驱动** | service 单元（只有“本来就没有”的替身） |
| 有记录而驱动说“不存在” | `service.rs:144-159`（`present`） | 删记录，再按“没有”处理 | `a_target_that_stops...`、service 单元 |
| 记录存在、停着 | `service.rs:222-224`、`277-279` | `BUSY`，“先 down” | `a_workspace_holds...`、`one_target...` |
| 记录存在、在运行 | 同上 | `BUSY` | 同上 |
| 工位不存在 | `targets.rs:165` | `NOT_FOUND`，在驱动之前 | `the_workspace_is_checked_before_the_target` |
| 工位不在 ready | `targets.rs:166`（`ready_access`） | `BUSY`，在驱动之前 | 同上 |
| 工位已归档 | `resolve_for_operation` | `PROTECTED`，在驱动之前 | 没有 target 专用测试；归档工位的总验收覆盖 |
| 工位停机/恢复/重置/删除/归档/运行时重启时宿主忘掉被测机 | `supervisor/mod.rs:1148-1150`（`stop_workspace`）、`:3133-3137`（恢复） | 删 `targets/<名字>` | 只有 `env.down` 与运行时重启有测试；恢复/重置/删除/归档没有 target 专用测试 |

**必须改的两处顺序：**

1. **`service.rs:364-373`：没有记录、`target.down --keep` 不调用驱动。** 如果宿主记录丢了（例如 `up_new` 记录写失败，或 `targets/<名字>` 被清掉）而驱动那边还有一台在跑，`target.down --keep` 会回答成功，却谁也没停；之后宿主仍没有记录，`--keep` 再试也一样。这是 A.5 要的“宿主没有记录、驱动那边却有一台在跑”的顺序。没有记录时没有“保留”的对象，应该像不带 `--keep` 一样用新编号调用驱动的 `down`（不带 keep），把无人认领的目录清掉；至少不能不动驱动就报成功。
2. **`service.rs:260-267`：记录写不下去时，`driver.down` 的错误被 `let _ =` 丢掉，然后仍 `forget`。** 如果停掉失败（驱动忙、不可达、超时），目标还在跑，宿主的记录已经没了；这正是“启动成功但记录写不下去”时最危险的一半。必须检查 `driver.down` 的结果：停掉失败时不要把记录忘掉，或返回一条明确“目标可能仍在运行”的错误并保留可恢复的信息；不能把失败吞掉。

**A.2 的测试缺口：** `env.restore`、`env.reset`、`env.rm`、归档、`env.finish` 没有各自一条“忘掉 target”的测试；它们都走 `stop_workspace`，代码上成立，但任务要求每一种各自在哪里触发，这里只能给代码位置，没有逐种测试。

### A.3 §5.5/§5.6 的错误与字段

- **共同错误**：`service.rs:69-88` 把 `busy`→`BUSY`、`timeout`→`TIMEOUT`、`unreachable`→`GUEST_UNREACHABLE`、`malformed`→`INTERNAL`，其余→`INTERNAL`。与 §5.5 的“未列出的组合是工具自己的错误”一致。
- **`up_new`**：`invalid`→`INVALID_ARGUMENT`、`not_found`→`NOT_FOUND`、`running`→`BUSY`、`start_failed`→`TARGET_EXITED`（`service.rs:184-197,229-235`）。
- **`up_again`**：`not_found`→`NOT_FOUND`、`running`→`BUSY`、`start_failed`→`TARGET_EXITED`、`invalid`→`INVALID_ARGUMENT`（`service.rs:280-296`）。
- **`down`/`status`**：共同错误（`service.rs:375-378,314-317`）。
- **`serial`**：`not_found`→先 `forget` 再 `NOT_FOUND`，其余共同错误（`service.rs:403-412`）。
- **`TargetUpResult`**：`created`、`arch`、`memory_mb`、`display`、`access`；`service.rs:199-207`。
- **`TargetDownResult`**：`was`、`kept`；`service.rs:347-391`。
- **`TargetStatusResult`**：`state`、`exit_code`、`stopped_at`、`started_at`、`stages`、`display_mode`、`last_frame_at`、`access`、`checkpoints`；`service.rs:318-341`。`checkpoints` 取驱动 `saves`。
- **`TargetSerialResult`**：`text`、`offset`；`service.rs:443-474`。
- **`display_mode` 没有帧时填 `graphics`**：`service.rs:326-333`。这是已知偏离，取帧属于 M2-2；**可以接受**，但应在 M2-2 报告里再确认。
- **不一致的一处**：`down --keep` 的 `stopped` + `exit:null`；见 B.2。

### A.4 定义文件的读取

- `read_definition`（`targets.rs:130-155`）从 `repo_host` 的目录句柄开始，按 `/` 拆成非空、非 `.`、非 `..` 的组件；`read_small` 每一级 `openat` 不带符号链接，最后一级只接受普通文件、硬链接 1、大小不超过 64 KiB（`nodes/repo.rs:185-220`）。
- **不能读到共享目录之外**：符号链接、目录链接、`..`、绝对路径都被拦；测试 `the_definition_file_is_read_with_suspicion` 覆盖了文件链接、目录链接、`../`、`/etc/passwd`、`a/../b`，且链接目标的内容没有进错误消息。
- **错误消息只写 `relative` 和固定原因**，不写文件内容（`targets.rs:131-137`）。
- **YAML**：`parse_definition`（`service.rs:36-53`）先看 64 KiB，再 YAML 解析库 解析；YAML 解析库（0.9.34） 有对递归引用的深度限制（依赖源码的 `recursion limit exceeded`），但**别名展开造成的内存放大没有专门测试**。64 KiB 上限把输入体积限住，但没有测过“大量别名指向同一大序列”的峰值内存。
- **没有把 `std::fs::read` 换上去**；反证换成普通读取时 `the_definition_file...` 失败，并暴露了 `unknown field HOST-SECRET-CONTENT` 这样的字段名（字段名，不是字段值）。**当前实现没有这个泄漏，因为链接在读取前被拒绝。**
- **结论：路径上没有发现可读到共享目录之外的写法；YAML 的别名放大列入未验证。**

### A.5 并发

- 两个 `target.*`：`targets.rs:79-95` 用 `target_calls` 集合，第二个直接 `BUSY`；没有测试。
- `target.up` 进行中 `env.down`：`targets.rs:168` 先 `reserve_shared`，`env.down` 的 `try_exclusive` 会 `BUSY`；没有测试。
- `target.*` 与 `env.checkpoint`：同一 `reserve_shared`，`env.checkpoint` 是独占操作；没有测试。
- **`up_new` 记录写失败**：见 A.2 第 2 条；**必须改**。
- **没有记录 + `--keep`**：见 A.2 第 1 条；**必须改**。
- **其余**：`begin_target_call` 在 `Drop` 里移除标记；`up_new` 记录写失败时先停再忘；`target.down` 在驱动答 `absent` 时删记录。没有看到别的“宿主没有记录、驱动还在跑”的正常顺序。

### A.6 口令

- `target.yaml` 只由属主可读：`store.rs:142-149` 用 `write_bytes_atomic`，测试 `no_record...` 检查 `mode & 0o077 == 0`；`target.json` 的记录只有 `access` 的通道，不含用户名/口令（`store.rs:56-79`）。
- `service.rs:378` 记录定义摘要；`oplog` 记录方法名与参数，不记录定义内容；测试 `the_password_stays_out_of_what_the_tool_writes` 检查了 `target.json` 与操作记录。
- **没有测过**“YAML 语法错误 / 未知字段”的错误消息是否带出口令值；`parse_definition` 的错误会带字段名（如反证所示），不带字段值。**建议**加一条把口令放在一个非法字段值/非法 YAML 里的测试，确认错误对象不含口令。
- **`stderr_tail`** 是模拟器标准错误，启动命令不带口令，正常不会出现口令；没有测过模拟器自己打印口令的情况。

### A.7 方法登记

- `registry.rs:1294-1396`：`target.up`/`target.down` 非只读、非长任务；`target.status`/`target.serial` 只读、非长任务；与 L5 一致。
- 错误清单：四个方法都有 `INVALID_ARGUMENT`、`NOT_FOUND`、`BUSY`、`PROTECTED`、`TIMEOUT`、`GUEST_UNREACHABLE`、`INTERNAL`；`up` 和 `down` 多 `TARGET_EXITED`/`USER_IN_CONTROL`（`up` 没有 `USER_IN_CONTROL`，`down` 有）。与 L5 的 `up`/`down` 需要 `USER_IN_CONTROL` 不一致的是 **`target.up` 的错误清单没有 `SYSEMBLE_USER_IN_CONTROL`**；`target.up` 不是只读，用户接管时会被控制钩子拒绝，应列这个错误（或者说明它不可能发生在 `up` 之前）。这不是行为错误（控制钩子在 dispatch 里统一做），是接口描述不完整，**建议改**。
  - 任务只要求“只读标记、错误清单、命令行参数、说明文字与 L5 一致”；`target.up` 缺 `USER_IN_CONTROL` 是清单差异。
- CLI 参数：`target.up` 的 `file`、`target.down` 的 `keep`、`target.serial` 的 `since`/`tail` 都在 `registry.rs` 的 `CLI_TARGET_*` 里；`target.status` 只有位置参数。
- 接口导出与 `spec/api/v1.json` 一致（比对 0）。
- **`target.status`/`target.serial` 标记只读，但服务会更新宿主 `target.json` 与串口缓存**（`present`/`fetch_serial`）。这是宿主内部缓存，不改变被测机；M1 的只读含义（不记操作记录、用户接管时仍可回答）没有被破坏。**建议在实现说明里点一句**，避免把它理解成“不写任何文件”。

### A.8 反证

| 反证 | 改动 | 测试 | 结果 |
|---|---|---|---|
| 去掉 `O_NOFOLLOW` | `exchange.rs:129` | `an_output_that_is_a_link_or_has_two_names_is_not_read` | **失败**（读到链接目标） |
| 去掉“只有一个名字” | `exchange.rs:140` | 同上 | **失败**（硬链接被读） |
| `serial` 不调用 `verified` | `guest.rs:183-187` | `an_output_that_is_not_what_was_described_is_refused` | **失败** |
| `frame` 不比对 PNG 文件头 | `guest.rs:211-217` | `a_frame_has_to_be_a_png_of_the_size_it_claims` | **失败** |
| `wire.rs:serial_header` 去掉 `since == asked_since` | `wire.rs:395` | `serial_offsets_have_to_add_up` | **仍通过**：测试没有单独覆盖只让 `since` 不同的用例。**这是测试缺口，不是代码没有检查**；代码仍在。 |
| `up_new` 在已有一台停着的目标时不返回 `BUSY` | `service.rs:222-224` | `one_target_at_a_time_running_or_stopped` | **失败** |
| `down` 在驱动答 `absent` 时返回 `NOT_FOUND` | `service.rs:384` | `a_target_the_driver_no_longer_has_is_forgotten` | **失败** |
| `stop_workspace` 不调用 `forget_target` | `supervisor/mod.rs:1148-1150` | `target_acceptance::stopping_the_workspace_takes_its_target_with_it` | **失败**（“the host forgets the target”） |
| `read_definition` 改用普通整文件读取 | `targets.rs:153-154` | `the_definition_file_is_read_with_suspicion` | **失败**，错误从 `NOT_FOUND` 变成 `INVALID_ARGUMENT`，并带出外部文件里的字段名 |

源码已全部恢复；收尾指纹等于开工指纹。

## B. 工位里的一半

### B.1 与 §2/§3/§4 的字段、退出码、命令行

- `state.json` 的字段名与 §2.1 一致：`version`、`instance`、`boot`、`watcher_pid`、`pid`、`pid_start`、`vm_boot_id`、`started_at`、`stopped_at`、`exit`、`ssh_port`、`emulator`（`commands.rs:129-142`）。
- 状态目录文件名与 §2 一致：`launch.json`、`state.before.json`、`overlay.qcow2`、`disk-<n>.qcow2`、`vars.fd`、`serial/boot-<k>.log`、`emulator-<k>.stderr`、`stop-reason`、管理接口与串口套接字、两个锁。
- 子命令与参数：`up`（`--launch` 或 `--resume`）、`status`、`down`（`--keep`/`--reason`）、`serial`（`--since`/`--max-bytes`/`--out`）、`frame`、`textbuf`、`keys`（`--from`/`--gap-ms`/`--hold-ms`）、`serial-write`（`--from`）；每个都要求 `--state-dir`/`--instance`（`cli.rs:199-251`）。
- 退出码：`error.rs:77-91` 与 §4.1 的表一一对应；`timeout` 有退出码 27，虽然当前子命令没有单独构造它。
- **报告 §5 的 18 条**：第 1、2、3、4、5、6、7、8、10、11、12、13、14、15、16、17、18 条都可以接受；第 9 条（`down` 在看护进程已不在、原本停着且没有 `exit` 时输出 `null`）**本身符合 0008 §4.4 的 `exit` 可为 `null`**，但宿主 `wire::down_report` 不接受它，见 B.2。第 2、4、9、13、16、18 条分别对应：单次管理接口 2 秒、清理旧目录后再完整校验、停着且无 `exit`、`boot_id` 为空按停着、管理接口错误的映射、状态目录不要求绝对路径；这些选择都没有与 0008 冲突，除第 9 条需要宿主配合。
- 第 4 条“先做破坏性清理再完整校验”与 0008 §4.2 第 1 步的顺序一致（先清旧目录，再 §3 校验）；不是偏离。
- 第 15 条（测试假程序用脚本，需要解释器）是测试选择，见 B.7。

### B.2 两半逐字段核对（最重要的结论）

| 子命令 | 结论 |
|---|---|
| `up` | **对得上。** 成功对象有 `state:running`、`boot`、`pid`、`started_at`、`emulator`（`binary/version/machine/accel/argv`）、`ssh_port`；宿主 `up_report` 要求的字段全在，`boot≥1`、`pid>0`、时间形状、`ssh_port` 只接受 2222；`boot`/`pid` 的正数都符合 `u32`。 |
| `status` | **对得上。** `absent` 只带 `state`；`running` 带 `boot`、`pid`、`started_at`、`stopped_at:null`、`exit:null`、`serial_bytes`、`ssh_port`、`saves`；`stopped` 的 `exit` 若是记录里的退出对象就原样给，若记录里没有就合成 `{"code":null,"signal":null,"by":"unknown"}`；宿主 `status_report` 的三种形态都能收，`saves` 为空数组。 |
| `down` | **有一处对不上。** `state`/`was`/`exit` 的字段都在，`absent`/`stopped` 的组合在宿主 `down_report` 里有对应；但 **`down --keep` 对一个本来停着、记录里没有 `exit` 的目标，工位输出 `{"state":"stopped","was":"stopped","exit":null}`，宿主 `wire.rs:349-354` 明确要求 `!now_absent` 时 `exit` 必须存在，判为坏答案**（`wire.rs:812-815` 的测试甚至把这个拒绝写成预期）。0008 §4.4 允许 `exit` 为 `null`，所以这是**宿主解析过严**，不是工位多打了字段。必须让宿主接受 `stopped` + `exit:null`（`TargetDownResult` 本来也没有 `exit` 字段），或让工位在那一种情况下合成 `unknown`；两边选一个并加交叉测试。 |
| `serial` | **对得上。** 输出 `boot`、`since`（等于请求的偏移）、`next`、`size`、`bytes`、`sha256`；`since>size` 时 `bytes=0`、`next=size`；`since<=size` 时 `next=start+bytes`；宿主 `serial_header` 的公式与上限一致。 |
| `frame` | **对得上。** 输出 `width`、`height`、`bytes`、`sha256`、`taken_at`；工位从 PNG 头取宽高，宿主再按同一头核对并限制 4096/32 MiB；两侧对“不是 PNG”都给 `not_ready`/坏答案。 |
| `textbuf` | **对得上。** 输出 `cols:80`、`rows:25`、`bytes:4000`、`sha256`、`taken_at`；宿主 `textbuf_header` 要求恰好这三个数。 |
| `keys` | **对得上。** 输出 `sent` 是本次交出的项数；错误时 `sent` 是已成功发出的项数；宿主 `keys_sent` 只接受 `≤ offered`。 |
| `serial-write` | **对得上。** 输出 `bytes` 是写入字节数；宿主 `serial_written` 只接受 `≤ offered`。 |
| 错误对象 | **对得上。** `code`/`message` 必有；`start_failed` 多 `stderr_tail`；`invalid` 多 `sent`；宿主只在这两种情况下收额外字段，其它多字段会被忽略而不影响核心。`message` 最多 2000 字符，工位 `flatten` 也是。 |
| `ssh_port` | **对得上。** 工位在 `launch.ssh_guest_port` 存在时恒给 2222，否则给 `null`；宿主只接受 2222 或 `null`。 |
| `exit` 的三种形态 | **对得上**：`running` 时 `null`；`stopped` 时 `code`/`signal` 恰有一个非 `null`；记录缺失时 `code`/`signal` 都 `null` 且 `by:"unknown"`；宿主 `exit_info` 的三种判断与之一致。 |

**只有 `down --keep` + `stopped` + `exit:null` 这一处对不上。** 其余字段没有发现缺失、`null` 与缺省混淆、类型错误或 `ssh_port` 差异。

### B.3 进程、锁与清理

- 看护进程：`watcher.rs:70-100` 在子进程里关闭 3 到 1023 的继承描述符（只留启动管道），`setsid`，标准输入/输出/错误接到 `/dev/null`，然后才读启动字节；`up` 的 `state.json` 在释放看护进程前写入 `watcher_pid`（`commands.rs:300-315`）。看护进程不持有 `<状态目录>.lock`，也不持有 `up` 的标准输出；测试 `group9_up_releases_its_standard_output_pipe` 覆盖后者。
- 模拟器：`watcher.rs:144-156` 用 `stdin(null)`、`stdout(null)`、`stderr(file)`，并设父进程死亡信号；不继承 `up` 的标准流。
- 新建失败：`commands.rs:155-160` 删除整个状态目录；`start_failed` 先读标准错误尾部再删（`commands.rs:389-395`）。
- 再启动失败：`commands.rs:178-192` 先写 `state.before.json`；失败时 `restore_resume` 杀进程、删本次串口/标准错误、把备份改名盖回；成功删备份。覆盖层/空盘/保存点不动；0008 的“停住处理器、放行前不写盘”在 `launch.rs:620` 有 `-S`，`commands.rs:351` 才发 `cont`。
- `status`/`serial`：不拿大锁；`status` 只读 `state.json` 和串口文件长度，`serial` 只读串口文件并写 `--out`；没有改 `state.json`。`group8...` 覆盖只读命令不被大锁串行化。
- 编号不同：`status` 返回 `{"state":"absent"}`；其余子命令 `not_found`；`down` 不带 `--keep` 会结束旧进程并删目录，带 `--keep` 什么也不动；`group4_other_instance...` 覆盖了这些。
- `down` 不带 `--keep` 对别的编号：`commands.rs:530-537` 结束旧进程并删目录；测试 `group4` 的 `down` 分支只测了同一编号下的 `down`，没有单独测“别的编号 + 删目录”；代码上成立。

### B.4 外部引用检查

- 新建：`launch::parse` 对 `main`（`media=disk`）和每个 `disks[].path` 调 `probe_image`（`launch.rs:170-234,266-318`），拒绝 `backing-filename`、`full-backing-filename`、`encrypted:true`、`format-specific.data.data-file` 非空，只接受 `raw`/`qcow2`；主盘是光盘时不探测，固定按 `raw`。
- 再启动：`validate_resume`（`commands.rs:250-292`）重做主盘和每个带路径的盘；覆盖层必须是 `qcow2`、不加密、无外部数据文件、底层路径恰好是主盘、底层格式恰好是认出的格式；每块空盘必须是 `qcow2`、不加密、无底层、无外部数据文件；`vars.fd` 存在。
- **没有漏的写法（按代码）**：主盘/额外盘的外部底层、外部数据、加密都查；覆盖层额外查底层路径与格式；空盘查底层。
- **不确定/未验证**：镜像工具的实际字段形状、镜像工具的信息查询 是否会打开被引用文件、真实加密镜像的字段；见“没能核对”。

### B.5 选项串

- `build_emulator`（`launch.rs:485-628`）与 §4.2 两组写法逐项一致：机型、纯软件多线程、内存/CPU、用户态网络与可选回环转发、显示/无显示、串口套接字与日志、主盘覆盖层、光盘、空盘、现成盘只读、固件两段、管理接口、关闭人可读监视器、停住处理器。
- **所有写进选项串的路径都过 `option_path`**：串口套接字与日志（`:541-546`）、覆盖层（`:554-559`）、光盘（`:565-568`）、额外盘（`:583-592`）、固件代码与变量（`:597-611`）、管理接口（`:613-617`）。`option_path` 把逗号写成两个（`:481-483`）；测试 `a_comma_in_a_path_cannot_add_an_option` 覆盖额外盘。
- **没有发现别的会被路径内容改变含义的地方**：程序路径只作进程名，不经过选项解析；`-m/-smp/-netdev/-device` 的值不来自路径；`-drive` 的 `id` 由序号生成，不来自文件名。
- **建议**：把逗号测试也覆盖串口/管理接口/固件路径，不只额外盘；目前只有一条额外盘的用例。

### B.6 恰好一行

- `print_success`（`error.rs:113-126`）序列化一行；超过 64 KiB 时改打一条 `internal` 错误，不会打半行。
- `print_failure`（`:128-138`）总是打一行，序列化失败时用静态兜底；`Failure::flatten` 把控制字符换成空格并截到 2000 字符。
- `cli.rs:64-77` 用 `catch_unwind` 把 panic 变成一行 `internal`；参数错误、锁失败、管理接口答非所问都走 `Failure`。
- 测试 `group10_usage_errors_keep_one_json_line` 覆盖参数错误；**没有专门测 panic 路径**，但代码有兜底。
- **`stderr_tail` 会一次性读整个标准错误文件**（`util.rs:127-136`），没有上限；一个很大的标准错误文件会占很多内存。0008 只要最后 20 行；**建议**改成从文件尾读，或加一个上限。

### B.7 测试脚本需要解释器

- 两个假程序是脚本，测试夹具用 `/bin/sh` 包一层调用解释器（`tests/support/target.rs:283`）；`cargo test -p sysemble-guest` 在目标平台上要求系统有该解释器。
- 这不影响生产构建：`Cargo.toml` 没有新增依赖，假程序只在 `tests/`；`tools/build-guest.sh` 构建时不需要解释器。CI 的测试镜像需要预装解释器；仓库已有的集成脚本也要求它。
- **判断：对构建不构成问题，对测试环境是一个前提**；建议在 CI 文档/测试说明里写明，不要假设所有环境都有。

## 必须改

### 宿主一侧

1. **`crates/sysemble-runtime/src/target/service.rs:364-373`：没有记录 + `target.down --keep` 不碰驱动。** 记录丢了而驱动那边还在跑时，`--keep` 回答成功但目标没停，之后也没有记录可再停。应像不带 `--keep` 一样，用新编号调用驱动的 `down`（不带 keep）清掉无人认领的目录；没有记录时没有可“保留”的对象。
2. **`crates/sysemble-runtime/src/target/service.rs:260-267`：记录写失败后 `driver.down` 的错误被丢掉。** 停掉失败时目标可能仍在跑，而宿主已经 `forget`。必须检查并处理 `driver.down` 的失败，不能把“目标可能还在跑”变成一条“已停掉”的内部错误。
3. **`crates/sysemble-runtime/src/target/wire.rs:349-354`：`down --keep` 拒绝 `stopped` + `exit:null`。** 工位在“本来停着、记录没有 exit”时按 0008 §4.4 输出 `null`（`commands.rs:580-584`，报告 §5 第 9 条），宿主 `down_report` 却要求 `!now_absent` 时 `exit` 必须存在；`wire.rs:812-815` 的测试还把这个拒绝写成预期。两边必须统一：宿主接受 `stopped` + `exit:null`（`TargetDownResult` 没有 `exit` 字段，丢掉它没有损失），或工位合成 `unknown`。**加一条把工位真实输出喂给宿主解析的交叉测试。**

### 工位里的一半

**没有必须改。** 第 3 条的工位输出符合 0008 §4.4；应由宿主解析修正。若主脑选择让工位合成 `unknown`，那也只是配合宿主，不是工位违反 0008。

## 建议

- **补 A.1 的缺测试**：`exchange.rs` 的 5 秒读取上限；`wire.rs` 单独只让 `since` 不同的用例；宿主不使用驱动路径的用例。
- **补 A.5/A.2 的测试**：没有记录 + `--keep` 且驱动仍有一台在跑；`up_new` 记录写失败且 `driver.down` 也失败；`env.restore`/`env.reset`/`env.rm`/归档/`env.finish` 各自忘掉 target。
- **补 B.2 的交叉测试**：把工位的 `down --keep` 输出直接交给 `wire::down_report`，不要让两边各自的替身继续各测各的。
- **A.4**：给 YAML 别名展开加一个峰值内存测试；给错误消息加一条“不含口令值”的测试。
- **A.6**：把口令放进一个非法 YAML/非法字段，确认错误对象不含口令；把 `target.yaml` 所在目录的 0700 权限也写进测试。
- **A.7**：`target.up` 的错误清单补 `SYSEMBLE_USER_IN_CONTROL`；`status`/`serial` 的只读缓存写文件在实现说明里点一句。
- **B.3**：给“别的编号 + `down` 不带 `--keep` 删目录”加一条独立测试。
- **B.5**：逗号加倍测试覆盖串口、管理接口、固件路径。
- **B.6**：`stderr_tail` 从文件尾读或有上限；补 panic 输出一行的测试。
- **B.7**：在 CI/测试说明里写明假程序需要系统解释器。

## 没能核对

- 真实模拟器下的停住处理器/放行/管理接口握手，以及“没有放行就结束，覆盖层逐字节不变”。
- 真实 `-S` 是否真的不写覆盖层元数据；固件/显示/键盘/截屏/内存转储/按键在真实模拟器下的行为。
- 两个真的半成品接在一起的端到端；所有交叉结论来自读代码，没有一条测试把真的工位工具与真的宿主解析接起来。
- 镜像工具输出里外部引用字段的实际形状，以及探测本身是否打开被引用文件。
- YAML 别名展开的峰值内存；未知字段错误是否可能带出口令值（目前只确认带字段名）。
- 宿主记录写失败/驱动停掉失败的真实故障注入；`down --keep` 无记录 + 驱动仍在跑的实际顺序。
- 另一种架构上的完整工作区测试（只重跑了工位内一半的 81 个测试；完整工作区 798 是本机的数字）。
- 桌面端真实界面；只跑了逻辑测试与桌面端测试。

## 指纹

```
0abac4f56df316d5   48 文件（开始）
0abac4f56df316d5   48 文件（结束）
```

反证只临时改过上述源码，均已恢复；没有留下临时文件或测试文件。

## 第 2 轮

- 日期：2026-12-04
- 被验收：51 个文件，开工指纹 `5d80404501c561dc`；清单见 `target/reports/tasks/m2-1-files.txt`。
- 只复核第 1 轮之后的改动；没有起真实虚拟机、没有运行真实模拟器、没有跑端到端脚本、没有执行已安装的命令；只在本文件末尾追加。
- 本机与另一平台容器都只跑测试与构建，没有安装软件。

### 结论

**必须改才能提交。**

第 1 轮的三条都必须改，改得对；新增的接在一起测试也是真的接上了。但这一轮又确认了三条会泄露定义值的路径（其中一条是口令），以及“没有记录时驱动不可达”这个新问题，仍属于 0008/契约/安全范围，不能提交。

### 1. 三条必须改

| # | 改动 | 判断 | 证据 |
|---|---|---|---|
| 1 | 没有记录时 `target.down`（带不带 `--keep`）都调用一次驱动的 `down`（不带 keep、新编号） | **改对了**；**改出了新问题**见 3.1 | `service.rs:401-410` 无条件调用；`without_a_record_down_clears_what_still_runs_with_keep_as_well`；反证失败 |
| 2 | `up_new` 记录写失败后检查 `driver.down`，停掉失败时说明“可能还在运行” | **改对了** | `service.rs:288-304`；`a_start_that_cannot_be_recorded_is_stopped_again_or_says_that_it_could_not_be`；反证失败 |
| 3 | `wire::down_report` 接受 `stopped` + `exit:null`，`running` 仍要求 exit | **改对了** | `wire.rs:354-361`；`down_has_to_fit_what_was_asked`；反证失败；配对测试 `an_end...` 覆盖 |

`target.up` 的错误清单第 1 轮说少了 `SYSEMBLE_USER_IN_CONTROL`，是上一轮看错了：`registry.rs:1304-1314` 本来就有，`possible_errors` 也按非只读方法加。**这里更正上一轮的那条建议，不需要改。**

### 2. 接在一起的那组测试

**是真的接上了。**

- `target_host_pair.rs` 用真的 `GuestDriver`；`Local` 运行的是测试构建出来的真工具；交换目录是真的 `Exchange`；宿主逐字段用 `wire.rs` 解析；只有模拟器和镜像工具是假程序。
- 它没有绕过宿主解析，也没有绕过真工具；每个子命令都经过 `GuestDriver` 的 `call` 和对应的 `wire::*`。

**还没有走到的回答形态（按 `wire.rs` 的解析函数）：**

- `read_answer`：多余行、超 64 KiB、空行、非 UTF-8、错误对象缺 `code`/`message`、错误码与退出码不一致、成功码带 `error`。
- `up_report`：`state` 不是 `running`、`pid=0`、`boot=0`、`started_at` 形状错、登录端口字段 不是 2222、`argv` 超过 256 项/单项 4096 字节。
- `status_report`：未知 `state`、缺 `boot`/`pid`/`started_at`/`serial_bytes`/`saves`、`running` 带 `exit`、`stopped` 没有 `exit`、`saves` 不是 `tN`、超过 1000 个保存点。
- `down_report`：`was`/`state` 未知、`keep` 与 `state` 组合错、`was=running` 而 `exit:null`、`was=absent` 而 `state=stopped`、`exit` 的两个字段都不给/都给。
- `serial_header`：`since` 不等于请求、`next` 超过 `size`、`bytes` 超过请求或 16 MiB、`sha256` 不是 64 位小写十六进制、`boot=0`。
- `frame_header`：宽高 0 或超过 4096、`bytes` 0 或超过 32 MiB、时间形状错。
- `textbuf_header`：`cols`/`rows`/`bytes` 不是 80/25/4000。
- `keys_sent`：`sent` 超过交出的项数、类型错。
- `serial_written`：`bytes` 超过交出的字节数、缺字段。
- 错误种类：`busy`、`timeout`、`internal`、`unsupported`、`usage`、`malformed`（宿主自己判的）、`unreachable`；配对测试只走到 `not_found`、`running`、`invalid`、`start_failed`、`not_running`。
- 交换目录的恶意形态：符号链接、硬链接、FIFO、读时增长、摘要不符；配对测试只走正常文件。

**`an_end_nobody_recorded_is_read_as_such_and_the_target_can_still_be_kept`：是第 3 条的那种情况。** 它先结束看护进程、再结束模拟器，于是 `state.json` 里没有 `exit`；`status` 合成 `unknown`，`down --keep` 输出 `stopped` + `exit:null`，宿主现在收得下。测试在配对层确实覆盖了“没人记下的结束”。

**开发依赖：对构建没有影响，对本机上的完整测试也没有坏影响。**

- 在构建容器里只构建工具包（不编译测试）成功，依赖没有进入产物；测试依赖只在测试目标里解析。
- 同一容器里工具包的完整测试 **88 通过 / 0 失败**，含配对测试 6 条。
- 本机完整工作区测试 **803 通过 / 0 失败 / 2 忽略**，配对测试因平台条件不运行；没有编译或链接问题。
- 包的清单 只加测试依赖；`launch.rs` 的 `Arch`/`Firmware` 再导出是给测试构造启动说明，不影响生产接口。

### 3. 新问题

#### 3.1 没有记录 + 驱动停不下来时，`target.down` 返回错误而不是“没有被测机时成功”

`service.rs:401-410` 现在无条件调用驱动的 `down`，`map_err(common)?` 把驱动的 `busy`/`unreachable`/`internal` 直接变成 API 错误。**L5 第 116 行和 0008 §5.4 第 357 行都说“没有被测机时照样成功”**；当宿主没有记录、而驱动不可达或忙时，现在会得到 `SYSEMBLE_GUEST_UNREACHABLE`/`SYSEMBLE_BUSY`，不是成功。

这不是原来的“答成功但没停”的回退，而是换成了“答失败”；两种都不完全符合“没有被测机时成功”。必须二选一：

- 如果契约要求无记录必须成功：驱动失败时也返回成功（但要说清没有清到），或把“无记录但驱动不可达”写成一个新的、明确的错误并改 L5/0008；
- 如果无记录但可能还有目标，失败是正确的结果：把 L5 的“没有被测机时照样成功”限定为“驱动可达且答 absent”，并给这一种情况写测试。

现在没有测试覆盖“没有记录 + 驱动失败”。

#### 3.2 定义值仍会经 `problems()` 原样带出

`TargetDefinition::problems()` 的几条消息会回显值：

- `apiVersion: expected ..., found \`{value}\``（`methods/target.rs:258-263`）；
- `image: \`{image}\` must ...`（`:264-269`）；
- `disks[i].image: \`{image}\` ...`（`:301-306`）；
- `access` 的 `key` 字段: `{key}` ...（`:327-330`）。

`parse_definition` 只对 YAML 解析器的错误调用 `without_values`，对 `problems.join("; ")` 不处理（`service.rs:48-55`）。**把口令写进 `apiVersion`、`image`（以 `/` 开头）、额外盘 `image` 或 `key` 字段，错误消息就会原样带回口令。** 临时测试确认 `apiVersion: hunter2-secret` 的消息是 `... found \`hunter2-secret\``。

#### 3.3 `without_values` 只覆盖两类解析器消息

`without_values` 只处理 `invalid type: ` 与 `invalid value: `（`service.rs:64-81`），没有处理：

- `unknown variant \`hunter2-secret\`, expected ...`（例如 `arch`/`firmware` 写成口令）；
- `unknown field \`hunter2-secret\`, expected ...`（口令当字段名）；
- `duplicate field`（口令当字段名）。

临时测试打印出：

```
arch: ... unknown variant `hunter2-secret`, expected `x86_64` or `aarch64` ...
unknown field: ... unknown field `hunter2-secret`, expected one of ...
```

两种都把口令原样带出。11 种写错形状的测试没有覆盖 `unknown variant`/`unknown field`。

#### 3.4 驱动回来的消息会把定义里的路径原样带出

`up_new` 对 `DriverErrorKind::Invalid` 与 `NotFound` 直接使用 `error.message`（`service.rs:257-259`）；`up_again` 的 `Invalid` 也把 `error.message` 拼进消息（`:324-327`）；`start_failed` 把 `stderr_tail` 拼进消息（`:212-224`）。工具那边启动说明校验的消息会写路径：

- `launch.rs:251-260` 的 `launch.json {field} does not exist: {path}` / 不是普通文件；
- `probe_image` 的错误写 `{path}`；
- 模拟器标准错误也可能回显 `argv` 里的路径。

**把口令写进 `image`/额外盘路径时，工具返回的 `not_found` 消息就会带 `/work/hunter2-secret`，宿主原样转给调用方。** 这和第 1 轮修的定义读取错误是同一类问题，但走的是驱动消息，不是 `without_values`。

### 4. 顺带改的其它项

| 项 | 判断 | 证据 |
|---|---|---|
| 工具只读模拟器标准错误末尾 64 KiB | **改对了**；没有专门测试 | `util.rs:129-143`；`target_failures.rs:51` 只测 20 行尾部，没有测超大文件 |
| 逗号加倍扩到状态目录与固件路径 | **改对了** | `target_argv.rs:86-142`；假模拟器按双逗号解析；测试覆盖至少 5 处状态路径和固件路径 |
| `wire.rs` 只让 `since` 不同的用例 | **改对了** | `wire.rs:850-857`；反证去掉 `since == asked` 时该测试现在会失败（与上一轮不同） |
| `restoring_resetting_and_removing...` | **改对了** | `target_acceptance.rs:224-264`；覆盖恢复、重置、删除；归档走同一 `stop_workspace`，没有单独 target 用例 |
| 0008 §2/§4.2/§4.4/§5.4 新增的几句 | **可以接受，但 §5.4 第 357 行“成功”与 3.1 冲突**；应和 3.1 一起处理 | `0008:112,173,244,357,370` |

### 5. 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **803 通过 / 0 失败 / 2 忽略** |
| 接口导出比对 | 无差异，0 |
| 桌面端格式/静态检查 | 通过 |
| 桌面端测试 | **152 通过 / 0 失败 / 2 忽略** |
| 界面逻辑测试 | **6 通过 / 0 失败** |
| `target::` 单元测试，3 次 | 每次 **65 通过 / 0 失败** |
| `target_acceptance`，3 次 | 每次 **10 通过 / 0 失败** |
| 工位内一半在另一平台容器重跑 | **88 通过 / 0 失败**（含配对测试 6 条） |
| 只构建工具包（另一平台容器） | 通过 |

### 6. 反证

| 反证 | 结果 |
|---|---|
| 第 1 条改回去：无记录 + `--keep` 不调用驱动 | **失败**（“the orphan is still there”） |
| 第 2 条改回去：丢掉 `driver.down` 的结果 | **失败**（仍说 “stopped again”，测试要求 “may still be running”） |
| 第 3 条改回去：`stopped` + `exit:null` 也要求 exit | **失败**（`down_has_to_fit_what_was_asked`） |
| `parse_definition` 不调用 `without_values` | **失败**（“in place of the channel: ... dev:hunter2-secret”） |
| 临时测试 `apiVersion`/`image`/`key` 字段 带口令 | **失败**（`apiVersion: ... found hunter2-secret`） |
| 临时打印 `arch`/`unknown field` 带口令 | 消息原样含 `hunter2-secret`（`unknown variant`、`unknown field`） |

源码已恢复；反证后本机指纹与开工一致。

### 7. 没有做的两条建议

- **交换目录 5 秒读取上限的测试**：可以留到以后。代码在每个读取循环检查时限，规则没有缺失；补测试属于覆盖度，不是跨半不一致。
- **YAML 别名展开的峰值内存测试**：也可以留到以后，但**要记进 M2-1 的已知风险**：64 KiB 上限限住输入体积，不等于限住别名展开后的对象数；解析库有递归深度限制，没有别名展开数量限制。建议在 M2-2 之前补一个上界测试，或在读定义时加展开上限。
- **`stderr_tail` 只读末尾 64 KiB 没有专门测试**：建议补一个超大标准错误文件的用例，确认只读末尾、且只取最后 20 行。

### 8. 没能核对

- 真实模拟器下的停住/放行、窗口内 `status`、覆盖层逐字节不变；配对测试只有假模拟器。
- 宿主服务层（记录、`target.down` 无记录失败、`up_new` 记录失败）与真工具一起的端到端；配对测试只到 `GuestDriver`。
- 驱动消息带路径时的实际错误文本与调用方可见性（读代码确认，没有专门构造带口令的路径做端到端）。
- YAML 别名展开的真实峰值内存。
- 另一平台上的完整工作区测试（只重跑了工具包 88 条；本机完整 803 条）。
- 桌面端真实界面与端到端。

### 9. 收尾校验

- 开工指纹：`5d80404501c561dc`（51 文件）。
- 收尾时除本验收文件外，其余 50 个文件的校验和应与 `target/reports/tasks/cloud-shas.txt` 一致；本文件因追加“第 2 轮”而不同，是唯一允许不一致的一行。

## 第 3 轮

- 日期：2026-12-04
- 被验收：54 个文件，开工指纹（不含本验收记录）`f4e63311a8ce7ecc`。
- 只复核第 2 轮之后的改动与真模拟器上查出的三处；没有起真实虚拟机、没有运行真模拟器、没有跑端到端脚本、没有执行已安装的命令、没有安装软件。真模拟器那 5 条只读代码判断。

### 结论

**必须改才能提交。**

第 2 轮的 4 条处理都可以接受；真模拟器上查出的三处代码方向也都对，5 条真模拟器测试确实接上了宿主驱动。**但另一平台容器里的工具包测试连跑 3 次，有 2 次在配对测试 `an_end_nobody_recorded_is_read_as_such_and_the_target_can_still_be_kept` 失败**（`target_host_pair.rs:360-369`）：先结束看护进程，模拟器随即被内核结束，再去结束时它往往已经不存在，`assert!(killed.success())` 失败。这是测试本身的竞态，不是产品行为，但它让“3 次都是 93 通过 / 0 失败”不成立，CI 会间歇失败，所以必须先修测试。

### 1. 第 2 轮 4 条

| 条 | 判断 | 依据 |
|---|---|---|
| 1. `problems()` 回显定义值 | **接受** | `apiVersion` 与 `access` 的 `key` 不再抄原文（`methods/target.rs:258-262,325-333`）；`image`/`disks[i].image` 保留路径。L4 那句话保护的是 `access` 的口令和私钥内容；路径不是这两个字段的值。启动说明里没有 `access`（0008 §3），所以驱动回来的消息不可能带出口令/私钥；保留“是哪个文件”是修错所需。**上一轮按“任何定义值”提的必须，收回；只保留“access 内容”这一层。** |
| 2. `without_values` 只管两种 | **接受** | 现在也处理 `unknown field`、`unknown variant`（`service.rs:67-107`）；测试扩到“字段名”“变体”“重复字段”“缺字段”等 17 种（`service.rs:1061-1081`）。重复/缺少只会是合法字段名，不带值；我临时去掉 `unknown field` 前缀会让测试失败。**仍建议**把“字段名里含 `invalid type:`”这种极端切法列入已知边界，不拦提交。 |
| 3. 驱动消息带路径——不改 | **接受** | L4 的原文保护 `access` 的口令和私钥内容；`image`/额外盘路径不是 `access` 的值。启动说明不带 `access`，所以工具/模拟器的消息里没有可泄露的口令或私钥。拒绝“把口令写进文件名”与拒绝“把口令写进 `access` 以外的字段”是同一类用户误用，工具不猜。**上一轮把这条列为必须，收回。** |
| 4. 没有记录、驱动答不上来返回错误 | **接受** | L5 的“没有被测机时照样成功”是“没有”不算错，不是“没能去看也算成功”。L5 给 `target.down` 列的失败里本来就有忙、超时、够不到；回答成功等于在没看的情况下声称干净。0008 §5.4 `:357` 已把这句话写清。**不需要契约修订。** |

### 2. 真模拟器上查出的三处

| # | 判断 | 依据 |
|---|---|---|
| 5. 串口输入会丢 | **接受** | `serial_write` 写完后用发送队列里“对方还没取走”的字节数等到零，10 秒不零答 `timeout`（`commands.rs:843-873`）。我在另一平台的容器里用本机套接字验证：发送队列计数在对方读完前保持非零、读完归零，不会“没取完就读到零”；对方一直不取则 10 秒超时，不会永远等。10 秒小于宿主 `serial_write` 的 20 秒调用时限；`timeout` 在宿主 `target.input` 里应换成 `SYSEMBLE_TIMEOUT`，不是 `TARGET_EXITED`（输入没送到不等于被测机停了）。**建议**把 ioctl 失败（返回“没有未取字节”）也当成一种需要保守处理的情况，但 目标平台上正常可用，不拦提交。 |
| 6. 已结束而没人收的进程 | **接受** | `/proc/<pid>/stat` 去掉了命令名部分，状态是字段 3；状态之后 `fields.get(18)` 正是字段 22 的启动时刻（`util.rs:88-117`）。`same_pid`（`state.rs:61-69`）、`commands.rs` 的进程清理函数、`wait_gone`、`settled` 都走 `proc_start_time`/`process_exists`，`Z`/`X`/`x` 都不算活着。反向把 `ended` 改成恒假，`an_ended_process_nobody_collected_is_not_alive` 失败。 |
| 7. 刚退出被答成 unknown | **接受** | `settled` 只在“模拟器没了、没有 `exit`、看护进程还在”时等，最多 2 秒，只读（`state.rs:71-104`）；`status` 与 `down` 开头用它（`commands.rs:465,514-517`）。2 秒只在极短窗口内出现，`status` 慢这一下可以接受。**建议**：看护进程号被别的进程复用时，`process_exists` 会真，每次 `status` 可能白等 2 秒；状态里没有看护进程的启动时刻可比对，记一个就能避免。不是必须。 |
| 8. 看护进程没了模拟器随即结束 | **接受** | 看护进程启动模拟器时设了父进程死亡信号；0008 §4.2 `:170` 已写明。实现与描述一致。 |

### 3. 真模拟器测试

**是接上了宿主那一侧的。** `target_real_emulator.rs` 的 `GuestDriver` 是真的，`Local` 跑的是刚构建的工具，交换目录是真的；只有模拟器、镜像工具和固件是机器上已有的真程序，不是替身。5 条各自断言的名字所写：

- x86_64 UEFI：从第一次启动到清掉，串口提示、截屏、文本缓冲长度、按键、串口输入完整、停/再启动、主盘镜像一个字节没变。
- 传统固件：文本缓冲里读到屏幕上的字且是 ASCII。
- aarch64：画面、按键、文本缓冲 `unsupported`。
- 2222 被占：`start_failed`、标准错误里含 2222、25 秒内、状态目录不留。
- 三种带外部引用的镜像：作为主盘和额外盘都 `invalid`，都不留状态；好的镜像能起。

**默认忽略**：这 5 条需要机器上已有模拟器、镜像工具和固件，不能要求每个开发和 CI 节点都有；默认忽略、由 CI 用 `--ignored` 跑是妥当的，但 **CI 配置必须真的加这组**，否则等于没有。任务说另行安排，这里只作为条件。

**没有走到/没有跑**：真模拟器上的 5 条本轮没有跑（本机没有模拟器，不装）；x86_64 传统固件文本缓冲、UEFI 下文本缓冲不是屏幕文字、aarch64 内核启动之后、看护进程被结束后各命令、真被测系统都没有在本轮复核。

### 4. 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **804 通过 / 0 失败 / 2 忽略** |
| 接口导出比对 | 无差异，0 |
| 桌面端格式/静态检查 | 通过 |
| 桌面端测试 | **152 通过 / 0 失败 / 2 忽略** |
| 界面逻辑测试 | **6 通过 / 0 失败** |
| `sysemble-api` 测试 | **91 通过 / 0 失败** |
| `target::` 单元测试，3 次 | 每次 **66 通过 / 0 失败** |
| `target_acceptance`，3 次 | 每次 **10 通过 / 0 失败** |
| 另一平台容器：工具包测试，第 1 次 | **93 通过 / 0 失败 / 5 忽略** |
| 另一平台容器：工具包测试，第 2 次 | **92 通过 / 1 失败 / 5 忽略**（配对测试的结束竞态） |
| 另一平台容器：工具包测试，第 3 次 | **92 通过 / 1 失败 / 5 忽略**（同上） |

**第 2、3 次失败**：`target_host_pair::an_end_nobody_recorded_is_read_as_such_and_the_target_can_still_be_kept`，`target_host_pair.rs:368` 的 `assert!(killed.success())`；日志同时报该进程号不存在。先结束看护进程时，模拟器已经被父进程死亡信号结束，再对它发结束就失败。**这是测试竞态，不是工具行为**；但 3 次里 2 次失败，CI 会间歇红，必须修测试（先结束模拟器再结束看护进程，或把已经不存在当成预期）。

### 5. 反证

| 反证 | 结果 |
|---|---|
| 第 5 条：让 `untaken` 恒为假 | **失败**（慢取的串口测试在 0.14 秒返回，早于目标取完） |
| 第 6 条：让 `ended` 恒为假 | **失败**（`an_ended_process_nobody_collected_is_not_alive`，5.01 秒后仍未把已结束的进程判为不在） |
| 第 2 条：去掉 `unknown field` 前缀 | **失败**（字段名里的口令被重复） |
| 第 1 条：把 `key` 的原文抄回去 | **失败**（“as the key itself, absolute” 的消息重复 `/hunter2-secret`） |

源码已全部恢复；开工与收尾指纹见文末。

### 6. 必须改

1. **`crates/sysemble-guest/tests/target_host_pair.rs:360-369` 的结束竞态。** 先把看护进程结束，模拟器随即被内核结束；再执行结束模拟器往往返回“进程不存在”，`assert!(killed.success())` 失败。第 1 次 93/0，第 2、3 次都是 92/1。修法：先结束模拟器、再结束看护进程；或把“已经不在”视为预期的“没人收”，只要随后 `status` 是 stopped 且 `exit` 为 null。**CI 必须连续 3 次 93/0/5 才能算过。**

### 7. 建议

- `settled` 记下看护进程的启动时刻并比对；否则看护进程号被别的进程复用时，每次 `status` 会白等 2 秒。不是必须。
- `untaken` 的 ioctl 失败目前按“没有未取字节”处理；建议失败时保守地报 `timeout`/`internal`，或至少留日志。不是必须。
- `without_values` 的四个前缀按固定顺序找；如果“不认识的字段名”本身含 `invalid type:`/`invalid value:`，可能先命中错误的前缀。极端，建议加一条测试。不是必须。
- `stderr_tail` 的 64 KiB 末尾读取已有测试（`only_the_end_of_a_long_error_log_is_read`），第 2 轮的建议已落实。
- 真模拟器 5 条：CI 配置要加 `--ignored` 与固件/镜像工具的存在检查；否则它们只是永远不跑的代码。
- 交换目录 5 秒上限的测试仍可以留到以后；YAML 别名展开的峰值内存仍建议在 M2-2 前补。

### 8. 没能核对

- 真模拟器上的 5 条本轮没有运行（本机没有模拟器，不装）；只读代码判断它们确实经宿主 `GuestDriver` 运行真工具。
- 真模拟器上的串口慢取/不取与 发送队列计数行为；只在容器里用本机套接字验证了“读到零 = 对方已读完”。
- 看护进程号被复用时的 2 秒白等；代码推断。
- CI 是否真的会用 `--ignored` 跑那 5 条。
- 另一平台的完整工作区测试（只重跑工具包，且第 2、3 次失败在配对测试）。
- 桌面端真实界面与端到端。

### 9. 指纹

```
f4e63311a8ce7ecc   开始（54 文件，不含本验收记录）
f4e63311a8ce7ecc   收尾（54 文件，不含本验收记录）
```

## 第 4 轮

- 日期：2026-12-04
- 被验收：55 个文件，开工与收尾指纹（不含本验收记录）都应为 `987becb9d7ece00b`。
- 只复核第 3 轮之后的 6 处；没有起真实虚拟机、没有运行真模拟器、没有跑端到端脚本、没有执行已安装的命令、没有安装软件。真模拟器那 5 条只读代码判断。
- 只在本文件末尾追加。

### 结论

**可以提交。**

第 3 轮的竞态测试已改为只结束看护进程；在另一平台容器里 `工具包的完整测试` **连跑 5 次，每次都是 94 通过 / 0 失败 / 5 忽略**。反证把旧写法（再结束模拟器并断言成功）放回去，3 次都通过，**这一轮没有复现上一轮的失败**；因此只能说当前容器这次不暴露它，不能说新写法已被反证守住。新写法本身与 0008 §4.2 的“看护进程没了内核随即结束模拟器”一致，5 次全过，可以接受。

### 6 条逐条

| # | 判断 | 依据 |
|---|---|---|
| 1. 结束竞态的测试 | **接受** | 只结束看护进程，不再结束模拟器（`target_host_pair.rs:354-369`）；之后等 `status` 停着、`exit.by` 为 `unknown`。5 次容器全过；旧写法 3 次也都过，未能复现上一轮的失败。测试现阶段稳定，但这一条不能被本次反证证明；继续按 CI 3 次/5 次观察。 |
| 2. `settled` 认看护进程命令行 | **接受** | `settled` 除进程号外还要求命令行里有一项正好等于状态目录（`state.rs:80-104`；`util.rs:123-133` 读 `/proc/<pid>/cmdline`）。看护进程是那次 `up` 调用 fork 出来的，命令行原样保留 `--state-dir` 后的那个参数；宿主总是绝对路径，相对路径/符号链接给法也会原样保留，因此能认。若命令行用 `--state-dir=<路径>` 的内联写法，参数不等于路径，`settled` 不会等——宿主从不这样传，后果只是少等 2 秒，不影响正确性。 |
| 3. 问不出“对方还有多少没取” | **接受** | `untaken` 返回 `io::Result<bool>`；查询失败时 `serial-write` 答 `internal`，不再当“都取走了”（`commands.rs:848-884`）。写成功但不知道有没有取完时，报错比谎报成功安全。 |
| 4. `without_values` 取最先出现的说法 | **接受** | 四个前缀按出现位置取最早的一个（`service.rs:67-110`）；报错原文在引用之前，引用里再出现解析器用词不会被误当成前缀。测试加了“字段名里写着解析器原话”“值里写着解析器原话”两种。 |
| 5. CI 加真模拟器 | **接受** | 编译任务在完整测试步骤后只多了“装模拟器与固件”“带 `--ignored` 跑 5 条”两步；触发条件没有改，运行器仍是原来的托管运行器，没有自托管；没有改别的任务。真模拟器步骤 20 分钟上限，5 条实测 21.7 秒，余量足。 |
| 6. 0008 §4.3 补半句 | **接受** | 说明看护进程命令行要认状态目录；与实现一致。 |

### 容器里 5 次

同一容器、同一构建缓存，连续跑 5 次 `工具包的完整测试`：

| 次 | 通过 | 失败 | 忽略 | 结果 |
|---|---:|---:|---:|---|
| 1 | 94 | 0 | 5 | 全过 |
| 2 | 94 | 0 | 5 | 全过 |
| 3 | 94 | 0 | 5 | 全过 |
| 4 | 94 | 0 | 5 | 全过 |
| 5 | 94 | 0 | 5 | 全过 |

每次的 5 个忽略都是真模拟器那 5 条；配对测试 6 条每次都过。

### 反证

把 `target_host_pair.rs` 的 `an_end_nobody_recorded...` 改回“先结束看护进程，再结束模拟器并断言成功”的旧写法，在容器里跑 3 次：

- 3 次都 **通过**（1 passed / 0 failed，各 0.28–0.30 秒），**没有复现上一轮看到的“进程不存在”**。
- 已恢复为当前写法；源码指纹未变。
- 结论：这个旧写法在本次容器里不稳定失败，不能作为“容器能暴露它”的证据；新写法仍按 5 次全过接受，但 CI 要持续观察。

### 其余检查

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **804 通过 / 0 失败 / 2 忽略** |
| `target::` 单元测试 | **66 通过 / 0 失败** |

### 指纹

```
987becb9d7ece00b   开工（55 文件，不含本验收记录）
987becb9d7ece00b   收尾（55 文件，不含本验收记录）
```

反证只临时改过 `target_host_pair.rs` 一处，已恢复；没有留下临时文件或测试文件。

### 没能核对

- 真模拟器 5 条本轮没有运行（本机没有模拟器，不装）；只读代码判断它们仍经宿主 `GuestDriver` 运行真工具。
- CI 的实际运行：只核对了工作流文本，没有在 CI 上跑。
- 旧写法在别的容器/负载下是否会失败；本次 3 次没有复现。
- 看护进程命令行用内联 `--state-dir=` 时 `settled` 的少等 2 秒；宿主不这样传。
- 另一平台的完整工作区测试（只重跑工具包 5 次）。

## 第 5 轮

- 日期：2026-12-04
- 被验收：`3745b6d` 之上 12 个未提交文件；开工与收尾指纹都应为 `dc40d9be42de2cd4`。
- 只复核串口接法、真模拟器测试重写与 0008 的相应改动；没有起真实虚拟机、没有运行真模拟器、没有跑端到端脚本、没有执行已安装的命令、没有安装软件。本机与容器里都没有模拟器，真模拟器那 5 条只读代码判断。
- 只在本文件末尾追加。

### 结论

**必须改才能提交。**

新的串口接法本身方向正确：输出直接进日志、输入走管道，在容器里连跑 5 次工具包的完整测试每次都是 **95 通过 / 0 失败 / 5 忽略**。但宿主与工具在 `serial-write` 超时错误上对不上：工具在超时错误里带 `sent`，宿主的严格解析只对 `invalid` 保留 `sent`，**`timeout` 的 `sent` 被丢掉**。这不是宿主“本来就收得下”，下一包的 `target.input` 会拿不到这个数。

### 请判断的每一问

**接法本身：方向对，有三处边角。**

- **输出与日志准确**：输出由模拟器直接写这次启动的日志文件，不再有“套接字加旁挂日志”；日志重复的根因被移除。容器里测试通过；真实模拟器上另跑过 20 万个字节，日志逐字节相同。**接受。**
- **看护进程没了**：看护进程一没，内核随即结束模拟器；管道由看护进程一直开着，`serial_write` 先看 `state::running`，停着/不存在会先被 `not_running` 拦下。若在检查之后、写之前看护进程刚好死掉，`serial_write` 可能在打开管道时得到“没有读端”（`not_ready`），或在写时得到断管；**这一段没有专门测试**，建议补一条“杀掉看护进程后立刻写”。不是必须。
- **模拟器自己退出后还有人写**：`serial_write` 先看 `state::running`；模拟器已退出、看护进程还没记下时，`proc_start_time` 会因“已结束而没人收”判为不在，返回 `not_running`，不会写进管道。**接受。**
- **再次启动带不带旧输入**：`fresh_pipe` 每次启动先删旧 `serial.in`、再新建；再启动/新建都不会带上一次没取走的输入。**接受。**
- **`serial.in` 被换成符号链接或普通文件**：`serial_write` 用不跟随链接、只写、不阻塞的方式打开，并检查确实是管道；符号链接会失败，普通文件会被 `is_fifo` 拒绝。**这一半是安全的。** 但看护进程创建管道时是“删掉、建管道、打开”三步，打开那一步没有“不跟随链接”；状态目录在同一个人可写的工位里，理论上可以在建好与打开之间被换成符号链接，让看护进程和模拟器拿到别的文件。这不会越出工位、也不会读到宿主文件（状态目录只在工位里），但会丢输入或让输入指错。**建议**创建时也用不跟随链接的打开并核对确实是新管道；不是必须。
- **两个 `serial_write` 同时来**：`serial.lock` 让第二个最多等 5 秒；第一个可能等 10 秒，第二个会先拿到 `busy`，不会交错写。**接受。**
- **一个超时之后紧接着再来一个**：前一个的字节仍在管道里，后一个写在它们后面；管道是先入先出，后一个的字节不会插到前面。`sent` 不会变成负数，也不会超过这次交出的字节数（计算用了饱和减法，并且 `sent` 是 `bytes.len` 减掉“还没写进去的”和“管道里排队的”）。**但 `waiting` 是管道里所有排队字节，不只是这一次的**：如果前一次超时留下了字节，后一次超时时 `sent` 可能把前一次已经被取走的字节算到自己头上，**偏高但不会为负或超上限**。任务问的“负数/超过”不会出现；“算在谁头上”会偏。**建议**在开始写之前记下管道里已有的字节，只把差值算到这次；补充“前一次超时、后一次紧接”的测试。不是当前必须。
- **取空是否等于“被测系统已经处理”**：不等于。`serial_write` 的回执只表示管道被取空，也就是模拟器把字节交给了串口，**不表示被测系统读走或处理了**；0008 写的是“串口已经把它们全部取走”，没有说过“被测系统处理了”，这里说清楚了。

**输入路径选项的版本**：已知 8.2.2 上可用；工位基础镜像里的 10.0.13 没有验证，本轮也没有真实模拟器。**不知道 输入路径选项 在哪个更早的版本区间不存在，不能只凭记忆给出区间。** 留给真实工位那一次确认；确认不了就不要在没验证的版本上开工。

**引导扇区**：查过了。

- 十六进制共 **165 字节**；开头 `fa 31 c0 8e d8 8e c0 8e d0 bc 00 7c fb` 与源码的 `cli`、`xor ax,ax`、`mov ds/es/ss,ax`、`mov sp,0x7c00`、`sti` 对得上。
- `be 8e 7c` 把 `si` 指向 `0x7c8e`；文件偏移 **142**（`0x8e`）正好是 `SYSEMBLE-BOOT-SECTOR\r\n\0`，与源码 `org 0x7c00` 的 banner 地址一致。
- 末尾是 `... 4f 52 0d 0a 00`，即 banner 的 `OR\r\n\0`；`boot_sector` 先补到 510 字节，再加 `55 aa`，签名位置正确。
- 跳转：`jz main` 的 `74 05` 越过 `call both` 和 `jmp print`，`call both` 的相对偏移在“打印/串口/键盘”三处都指向同一段 `both`；没有发现与说明不符的跳转。
- **用机器码、不在测试时现场汇编**：可以接受。CI 机器不必有汇编器，源码与字节同文件，测试可重复；代价是源码改了而字节没跟着改不会被编译发现。建议在测试里断言 `sector` 恰好 165 字节、banner 在偏移 142，把这次人工核对固化成检查。

**重写的两条 UEFI 测试**：

- 它们不再依赖固件有没有命令行，只等两种已知的“停下来”之一（命令行提示符或“Boot Manager Menu”），然后按回车，要求串口出现新输出、画面摘要变化。这证明了“按键确实被固件收到并产生了反应”，比原来等 `Shell> ` 更不依赖具体固件构建。**接受。**
- 局限：串口新输出和画面变化是“固件有反应”的证据，不是按键码本身逐字节回读；回车键在两种固件上大概率都会引起反应，但真正的键码核对由传统固件加引导扇区那一条完成。两条 UEFI 一条 BIOS 合起来覆盖够用。**没有可指为必须的问题。**
- 传统固件那一条逐字节核对：先 `assert_eq!(bench.serial(), BOOT_BANNER)`，再按键后核对 `BOOT_BANNER + "hiZ1\r"`，再核对 3001 个字节的输入完整、按序、只到一次；文本模式 720×400、文本缓冲第一行；覆盖充分。

**0008 与实现**：

- 状态目录清单、串口设备的输出/输入路径选项、看护进程建管道并一直开着、`serial-write` 等到取空、超时带 `sent`，与实现一致。
- **不一致的一处是宿主解析**：`crates/sysemble-runtime/src/target/wire.rs:100-102` 只在 `kind == Invalid` 时把 `sent` 放进 `DriverError`；工具在 `timeout` 上带 `sent`（`commands.rs:878-887`），宿主把它丢了。`DriverError.sent` 的注释也还写着“只在 keys 半路被拒时”，没有算 `serial-write` 超时。
- **宿主需要跟着改**，不是“本来就收得下”：给 `timeout`（至少 `serial-write` 超时）也保留 `sent`，并更新注释/测试；下一包 `target.input` 才能把“已取走多少、还排着多少”交给调用方。

### 必须改

1. **`crates/sysemble-runtime/src/target/wire.rs:100-102` 丢掉 `serial-write` 超时的 `sent`。** 工具在 `commands.rs:878-887` 的 `timeout` 错误里带 `sent`；宿主只在 `Invalid` 时接收。改成对 `Timeout` 也保留 `sent`，同步更新 `DriverError.sent` 的注释与一条 `read_answer(27, {"error":{"code":"timeout",...,"sent":N}})` 的测试。**这是两半对不上的字段，属于必须。**

### 建议

- `fresh_pipe` 打开时也加不跟随链接的检查，并核对打开的确实是新管道；工位里同一用户可写状态目录，三步之间有替换窗口。当前不会越出工位，但会丢输入。
- 补“杀掉看护进程后立刻 `serial-write`”的测试；验证不会卡住、会答 `not_running`/`not_ready`。
- 补“前一个 `serial-write` 超时、后一个紧接着”的测试；确认后一个的 `sent` 不把前一个已取走的字节算进来。
- 引导扇区测试断言恰好 165 字节、banner 在 142。
- 真模拟器 5 条需要真实固件与模拟器，CI 已加步骤；本机/容器都不跑，无法在本地证明 10.0.13 的 输入路径选项 可用。

### 容器里 5 次

| 次 | 通过 | 失败 | 忽略 |
|---|---:|---:|---:|
| 1 | 95 | 0 | 5 |
| 2 | 95 | 0 | 5 |
| 3 | 95 | 0 | 5 |
| 4 | 95 | 0 | 5 |
| 5 | 95 | 0 | 5 |

### 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **804 通过 / 0 失败 / 2 忽略** |

### 反证

| 反证 | 结果 |
|---|---|
| `serial-write` 不等管道取空就返回 | **失败**（“取得慢的”1.61 ms 就返回，早于目标取完） |
| `fresh_pipe` 不删旧管道 | **通过**；现有 `group2` 的再启动没有因此失败，**没有测试守着“旧的 `serial.in` 先删”这一条**（`fresh_pipe` 的错误分支会让看护进程记启动失败，但测试没有构造旧管道）。 |
| 源码 | 两处反证均已恢复；指纹见下。 |

### 指纹

```
dc40d9be42de2cd4   开工（12 文件）
dc40d9be42de2cd4   收尾（12 文件）
```

### 没能核对

- 真模拟器 5 条本轮没有运行；本机与容器都没有模拟器，不装。
- 工位基础镜像里的模拟器 10.0.13 是否认 输入路径选项：未知，留给真实工位。
- 管道读取端被看护进程以外的进程抢走/替换后的行为；只从代码看，没有构造竞态。
- 看护进程在 `serial-write` 检查之后、写之前被杀的实际结果；没有测试。
- 前一个超时、后一个紧接着时的 `sent` 实测；只从代码看。
- CI 上的真实模拟器 5 条；本轮只读代码。

## 第 6 轮

- 日期：2026-12-04
- 被验收：14 个文件；开工与收尾指纹都应为 `6260dc69e9676a38`。
- 只复核第 5 轮之后的几处；没有起真实虚拟机、没有运行真模拟器、没有跑端到端脚本、没有执行已安装的命令、没有安装软件。真模拟器那 5 条只读代码判断。
- 只在本文件末尾追加。

### 结论

**可以提交。**

第 5 轮那条必须改（宿主丢掉超时错误里的 `sent`）已经改对；容器里工具包的完整测试连跑 5 次，每次都是 **98 通过 / 0 失败 / 5 忽略**。第 3 条“`sent` 只算这一次”的两种写法在代数上等价，反向改回旧写法也通过，说明新增测试不能区分这两个写法；但当前行为本身没有发现错误，只把它记为测试没有差异化。

### 7 条逐条

| # | 判断 | 依据 |
|---|---|---|
| 1. 宿主保留超时的 `sent` | **接受** | `wire.rs:100-103` 对 `Invalid` 和 `Timeout` 都保留；`driver.rs:97-102` 的说明改对。测试里加了 `timeout` 带 700、`busy` 带 9 被丢弃两段。反证改回只在 `Invalid` 时保留，`a_failed_start_carries...` 失败。 |
| 2. `fresh_pipe` 不跟随链接并核对管道 | **接受** | 建好后以 `O_NOFOLLOW`、非阻塞、读写方式打开，核对确实是管道（`util.rs:123-153`）。状态目录被同一用户写时，打开阶段换符号链接会失败；换成普通文件会因不是管道被拒。**打开之后**到模拟器用输入路径之间仍可被换，但那只影响工位里的自测输入，不越出工位；**建议**后续把“打开后到交给模拟器前”也锁住，不拦提交。 |
| 3. `sent` 只算这一次 | **接受，但测试不区分** | `commands.rs` 的 `taken = written − min(waiting, written)` 在管道先进先出、前一次留下的字节排在前面时确实只算这一次已取走的。**可是**把它改回 `bytes.len() − (没写的 + 排队的)`，`a_timeout_counts_only_what_this_call_handed_over` 仍然通过：两式代数上等价（`bytes − (bytes − written + waiting) = written − waiting`，饱和后同为 0 或正数）。所以这一条不是行为改变，测试也没有把“新写法”与“旧写法”分开。当前行为正确，**建议**把测试改成能区分两种公式的断言（例如让 `waiting > written` 且 `written < bytes.len` 的组合），或直接删掉这层“改法”说明。 |
| 4. 被测机停了立刻 `not_running` | **接受** | 写循环里用零超时的 `poll` 看写端；管道没有读者时报错，立刻答 `not_running`（`commands.rs:853-880`）。测试允许 `not_running` 或成功：看护进程被结束后模拟器偶尔已把几个字节取走，成功是真实的，不是等满时限；不允许的是等满 10 秒。这个放宽合理。 |
| 5. 上一次启动的旧输入 | **接受** | 再启动开头清一批名字时删一次 `serial.in`，`fresh_pipe` 里再删一次；测试 `input_left_over_from_one_start_does_not_reach_the_next` 验证旧输入不会到下一次。两处都去掉才会失败；性质有测试守着，守的是两处合起来，**可以接受**；**建议**若想守住单个入口，加一条只调用 `fresh_pipe` 的测试。 |
| 6. 引导扇区三条断言 | **接受** | `target_real_emulator.rs` 里断言 `sector.len() == 165`、banner 在 `0x8e`、`0x3c..0x3f` 是 `be 8e 7c`。我按十六进制核对过：165 字节、banner 在 142、`mov si,0x7c8e`，签名为 `55 aa`；三条断言与之一致。 |
| 7. 0008 §4.8 两句 | **接受** | 写清了 `sent` 的算法（只算这一次已取走的）和“被测机停了答 `not_running`”；与实现一致。 |

### 容器里 5 次

| 次 | 通过 | 失败 | 忽略 |
|---|---:|---:|---:|
| 1 | 98 | 0 | 5 |
| 2 | 98 | 0 | 5 |
| 3 | 98 | 0 | 5 |
| 4 | 98 | 0 | 5 |
| 5 | 98 | 0 | 5 |

### 反证

| 反证 | 结果 |
|---|---|
| `wire.rs` 改回只在 `Invalid` 时保留 `sent` | **失败**（`a_failed_start_carries...`，`timeout` 的 `sent` 丢失） |
| `serial_write` 的 `taken` 改回旧公式 | **通过**（`a_timeout_counts_only...` 仍过；两式等价，测试没有区分能力） |
| 源码 | 两处均已恢复；指纹见下。 |

### 其余检查

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **804 通过 / 0 失败 / 2 忽略** |
| `target::` 单元测试 | **66 通过 / 0 失败** |

### 指纹

```
6260dc69e9676a38   开工（14 文件）
6260dc69e9676a38   收尾（14 文件）
```

### 没能核对

- 真模拟器 5 条本轮没有运行；本机与容器都没有模拟器，不装。
- 工位基础镜像里的模拟器 10.0.13 是否认输入路径选项：仍未知，留给真实工位。
- 打开管道之后到模拟器拿到输入路径之间被替换的实际竞态；只从代码看。
- `a_timeout_counts...` 在“前一次留下更多字节、这一次只写一部分”的更极端组合；现有测试没有区分两种公式。
- 托管环境上的真模拟器 5 条；本轮只读代码。

## 第 7 轮

- 日期：2026-12-04
- 被验收：`b88e730` 之上 7 个未提交文件；开工与收尾指纹都应为 `7602b894e89ba690`。
- 先读了 `docs/acceptance/M2-1-real-machine.md` 的“第一次”“第二次”和“第三次”第 1、2、9 步，以及 0008 §5.1。
- 只复核这 7 个文件；没有起真实虚拟机、没有运行真模拟器、没有跑端到端脚本、没有执行已安装的命令、没有安装软件。真机结论只读记录。
- 只在本文件末尾追加。

### 结论

**必须改才能提交。**

第 5 条“工具没应答就重送一次再问一次”不安全：它把“退出码非零且标准输出为空”当成“工具没启动”，但工具也可能已经启动、做了一部分事，然后被信号结束、内存不够被杀、或自己崩掉。`up`、`keys`、`serial-write` 都不是幂等的，重问会把它们再做一遍。

### “请判断”的每一问

**以 root 运行：没有发现新的越权面，接受。**

- 工位里的普通用户本来就能无口令提权；工具的其它用途（冻结文件系统）一直是 root。把状态目录、模拟器和工具都归 root，反而是让普通用户不能随手改状态目录。
- 工具读定义里指向的镜像时，路径由宿主翻译，工具自己仍然只认普通文件/块设备、拒绝外部引用。root 不会让它绕过这些检查；它能读的工位文件，工位普通用户本来也能提权读。封闭检验机里没有 agent，同一条路只是“本来就是 root”。
- 唯一要注意的是“不等待口令”的提权必须真的不等待；实现里带了 `-n`，做不到时会失败而不是挂起。**接受。**

**第 5 条“再问一次”：不安全，必须改。**

- 工具的成功/失败都会打一行；**但被信号结束、内存不够被杀、或进程崩溃时，标准输出可能为空**。这时“退出码非零 + 输出为空”既可能是“没启动”，也可能是“启动并做了事，然后被杀”。
- `up`：第一次可能已经创建状态目录、启动看护进程和模拟器，只是没来得及打回执。重问会带同一份启动说明再执行一次；工具看到同一编号已在运行，会答 `running`，宿主把它当 `BUSY`。宿主还没有记录，目标可能已在跑，留下“宿主没有记录、工位里有一台在跑”的顺序。
- `down`：第一次可能已经停掉并删了目录，重问通常没有副作用；`down --keep` 重问也只会看到停着。**这一条相对安全，但不能作为整个重试的理由。**
- `keys`：第一次可能已经发了一部分按键，重问会从头再发一遍，重复按键。
- `serial-write`：第一次可能已经把一部分字节写进管道，重问会把同样的字节再写一遍，输入重复。
- 工具被信号结束时的退出码（例如 137/143）和被拒绝启动的退出码（126/127）应当分开：**只对“没启动”的 126/127（最多再加“提权被拒”这一类）重问，且不要对 `up`、`keys`、`serial-write` 无条件重问**；更稳的是只重送工具、不重跑命令，或让命令本身带一次性标记。现在的条件覆盖所有非零退出码，必须收窄。
- 测试 `the_real_driver_runs_the_tool_as_root_and_puts_it_back_when_it_is_gone` 只用 `target.down`（相对安全）验证了重问，没有覆盖 `up`/`keys`/`serial-write` 被信号结束的情形。**需要补。**

**第 4 条的记号：大方向可以，有一处值得收紧。**

- 记号在工具核对成功后设置，工位停机、恢复、重置、删除、运行时重启时经 `forget_target` 清掉；工具在内存文件系统里被重启抹掉而记号还在时，第 5 条的重送会把它放回去。**这些路径成立。**
- 记号是“这台工位启动后只核对一次”；如果宿主工具在工位运行期间换了（重新构建/升级），记号不会让新工具生效，目标调用继续用旧的那一份，直到工位重启。这是设计选择，不一定是错，但应在真实工位/升级流程里知道；**建议**在工具摘要变化时让记号失效，或在文档里写明“换工具要重启工位”。
- 记号只在一处插入、在 `forget_target` 一处删除；没有发现该清没清（停机/恢复/重置/删除/重启都走 `forget_target`），也没有发现不该清却清（`target.status` 等不会清）。

**投递的三处改动对 M1 的用法：没有发现回归，接受。**

- 检查点冻结和封闭检验机的投递共用同一个安装脚本；`guest_tool_install_script` 改成“复制到旁边再改名”，对正在运行的工具不再写入；摘要相同分支只验证能运行，不再复制。
- M1 的冻结工具也一直以 root 用；安装脚本的权限、tmpfs、`/run/sysemble-exec` 都没变。摘要相同分支不再复制，对 M1 只会少一次写入；对正在运行的工具反而更安全。
- **但**摘要相同分支只验证、不修复：如果工具内容没变而权限被改坏，验证会失败，且没有“重新安装”的退路；下一次调用仍走同一分支。**建议**验证失败时强制走一次替换，或至少把记号失效。

**0008 §5.1 新加的两句：与实现一致，接受。**

- 工具以 root 运行、状态目录归 root；不等待口令的提权失败就报错。与 `tool_argv`、`target_tool_ready`、安装脚本一致。

**真机记录“第三次”列的差异与没做到的事项：没有哪一条应由这 7 个文件负责。**

- UEFI 下文本缓冲是 0xff、aarch64 系统内核后没画面、导器菜单按键、ISO 到登录、盘写满：都不是这 7 个文件的范围；前两条是 0008/契约要决定的事实，后三条是真实工位的覆盖缺口。
- `target.up` 的 API 回执没有 `state` 是任务预期与 API 类型不一致，不是这 7 个文件。
- 差异 4（工具在跑时不再文件忙）正是这 7 个文件要解决的，第三次已符合。

### 必须改

1. **`crates/sysemble-runtime/src/supervisor/targets.rs` 的 `ExecutorRunner::run`：重试条件太宽。** 现在只要“退出码非零且标准输出为空”就重送并重跑；工具被信号结束/内存不够/崩溃时也可能满足，`up`、`keys`、`serial-write` 会重复执行。应只对“确实没启动”的退出码（126/127，必要时加提权被拒这一类）重试，并且对非幂等命令不重跑；补 `up` 被信号结束、`keys`/`serial-write` 部分完成后被杀的反证测试。这是会导致两半对不上/留下无记录运行目标的问题。

### 建议

- 摘要相同分支验证失败时，强制替换一次工具；否则权限坏了没有恢复路径。
- 工具摘要变化时让 `target_tool_ready` 失效，或在文档里写明换工具要重启工位。
- 替换用的临时名 `.new` 在失败时清掉；当前失败会留下，下一次复制会覆盖，不影响正确性，但会占 tmpfs。
- 第 5 条重试成功后，若命令是 `up`，要确认没有“第一次已启动、第二次看到 running”的半截状态；最好通过一次性标记而不是重跑。
- 给 `target_tool_ready` 增加单元测试：设置、`forget_target` 清除、工具丢失后重送。

### 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **806 通过 / 0 失败 / 2 忽略** |
| `target_acceptance`，3 次 | 每次 **11 通过 / 0 失败** |
| `interface_acceptance`（本机） | **16 通过 / 0 失败** |
| `interface_acceptance`（另一平台容器） | **17 通过 / 0 失败**（含替换正在运行的工具） |

### 反证

| 反证 | 结果 |
|---|---|
| `tool_argv` 去掉提权与不等待口令 | **失败**（`the_tool_is_run_as_root...`） |
| `ExecutorRunner::run` 去掉重送重问 | **失败**（`the_real_driver...`） |
| `replace_tool_fragment` 改回直接复制到原文件 | **失败**（Linux 容器，`a_tool_that_is_running...` 报文件忙） |
| 摘要相同分支改回安装脚本 | **通过**；现有测试没有区分“只验证”和“重新安装”，这一条没有测试守着 |
| 源码 | 三处反证均已恢复；摘要相同分支的反证也已恢复；指纹见下。 |

### 指纹

```
7602b894e89ba690   开工（7 文件）
7602b894e89ba690   收尾（7 文件）
```

### 没能核对

- 真机“第三次”本轮没有重跑；只读记录。
- 工位普通用户无口令提权的实际配置、封闭检验机里的同一路径：真机记录支持，但没有在本轮重新执行。
- 工具被信号结束/内存不够时实际的标准输出与退出码；只从代码和一般行为推断。
- 摘要相同分支权限坏掉的实际结果；没有构造。
- M1 检查点冻结与封闭检验机投递的完整回归；只读共用脚本与现有测试，没有重跑那两条链路。

## 第 8 轮

- 日期：2026-12-04
- 被验收：`b88e730` 之上 9 个未提交文件；开工与收尾指纹都应为 `85a59689dad41d51`。
- 先读了 `docs/acceptance/M2-1-real-machine.md` 的“第四次”“第五次”，以及 0008 §4.2、§5.1、§6 的新内容。
- 只复核这些改动；没有起真实虚拟机、没有运行真模拟器、没有跑端到端脚本、没有执行已安装的命令、没有安装软件。真机结论只读记录。
- 只在本文件末尾追加。

### 结论

**可以提交。**

第 7 轮那条必须改已经收窄为“先问工具在不在，只有明确不在才重送并再执行一次”；工具被信号结束、内存不够、做了一部分时，只要工具文件还在，问话会答“在”，不会重跑。容器里接口验收 17 条全过，工具包的参数测试 7 条全过，工作区 812 条全过。

### “请判断”的每一问

**第 1 条的条件：比上一版窄得多，但仍有一种极端路径。**

- 正常路径：工具被杀、内存不够、自己崩掉，工具文件还在；问话答“在”，保留第一次结果，不再执行。**这一条正确。**
- 工具跑到一半、那台虚拟机被重启：连接会断，第一次调用本身就是错误；重启后被测机已经不在了。**安全。**
- 我还能想到的一种：工具已经做了一部分、进程结束后（或被杀后）**工具文件本身被工位里的 root 删掉/内存文件系统被重置**，这时问话答“不在”，会重送并重跑。`up` 会看到同一编号已在运行（或第一次的目标已随文件系统重置消失），`keys`/`serial-write` 可能重复。这个路径要求工位里的 root 主动删工具或只重置 `/run`，属于自测里才会有的破坏；封闭检验机没有 agent。**不是必须，但建议**：问话之外，对非幂等命令不要重跑；或把第一次调用是否“已经做了事”用一次性标记记下，避免只凭“工具不在”推断“什么都没做”。
- 问话本身：路径是常量，判断的内容是常量，只做“路径是否存在”，没有写操作，也不能拼入用户数据；提权仍是不等待口令的方式。**没有发现注入或副作用。**

**重送之后再执行一次又没应答：合适。** 第二次的结果如实报出，不再问、不再送；不会无限重试，也不会把第二次失败掩盖。风险仍是上面那条“第一次其实做了事”的极端路径。

**第 2 条“验证不过就替换”：不会形成每次调用都替换的循环，错误消息也说得清。**

- 替换成功后工具可运行，下一次核对通过；替换失败时这一次调用报错，下一次会再试一次，但不是同一次调用里的循环。
- 错误消息保留替换失败的原因；`set -e` 下替换失败会结束整段脚本，不会再往下执行“运行一次”的检查。**接受。**
- 若替换一直失败（例如内存文件系统满），每次调用都会失败，但这是资源问题，不是逻辑循环。

**`replace_tool_fragment` 的新写法在 `set -e` 里：行为正确。** 复制、改权限、改名三步放在一组；任一步失败就清掉旁边的临时名并返回失败，整段安装脚本因 `set -e` 结束，不会继续执行后面的版本检查。成功时临时名不存在。**接受。**

**第 4 条 aarch64 显示设备与键盘：接受，真实记录支持三句。**

- 普通帧缓冲设备只在 aarch64 且 `display` 为真时出现；x86_64 分支不变。`display: false` 时 aarch64 仍只给 `-display none -vga none`，没有显示设备。**接受。**
- 真实“第四次”：只有 普通帧缓冲设备 + USB 键盘时，固件与内核登录处都有 800×600 画面，但 tty1 登录失败、`who` 只有串口 tty——这支持“显示设备修好了、键盘还不行”。
- 真实“第五次”：普通帧缓冲设备 + USB 键盘 + 第二个键盘后，`keys` 能在 tty1 登录，`who` 同时有 tty1 与串口；随后写文件恰好 `abc123` 7 字节，没有重复。这支持“内核启动之后有画面、键盘能输入、按键不重不丢”，但“不重不丢”只在这一种内核配置上验证过。
- **两个键盘同时在的风险**：如果被测内核同时有 USB 与第二个键盘的驱动，`send-key` 是否会把一次按键交给两个设备，现有记录没有回答。0008 §4.2 写“模拟器把按键送给驱动最后起来的那个”，这句话没有在“两个驱动都起来”的系统上验证过；真实第五次的云镜像内核没有 USB 驱动，所以只证明“一个驱动时正常”。**建议**用一份两种驱动都有的内核再试，或把 0008 的这句话改成“未验证/以实测为准”。不是本轮必须。
- **一个都不送**：如果内核两个驱动都没有，或驱动在按键之后才起来，按键会没有反应；真实第五次是第二个键盘的驱动先/后起来后能工作，但没有覆盖“都没有”的系统。属于未验证。

**0008 §6 新补的“这八条的结果”：与真机记录基本一致，没有明显说得比记录多。**

- 第 1 条“都成立”同时写明光盘只确认到起得来；第 4 条写明引导器菜单没试；第 5 条写明改过之后才成立、文本缓冲在 aarch64 没有；第 8 条写明真实工位没做、只在另一处真模拟器上做过。**这些限定都在。**
- 唯一要小心的是第 5 条“按键不重不丢”读起来像通用结论；记录只支持“第五次那种内核配置”。**建议**在这句后面加“在这一种内核配置上”。

**第 7 轮其余建议：没采纳“给记号单独加单元测试”，我不认为必须有。**

- 记号的行为已经在 `target_tool_ready` 的设置/清除路径和 `target_acceptance` 的“工具被删后重送”里间接走到；单独一条单元测试能拦住“记号忘了清/忘了设”的回归，但这类回归也会让“工具被删后重送”或“工位停机后工具重新核对”的现有测试失败。
- 真正没有测试拦住的是“运行时还在跑时换了宿主工具，记号仍说旧工具没问题”——这不是单元测试能解决的，需要摘要比较或文档约定；已有 0008 写明要重启工位/运行时。

### 必须改

**没有发现新的必须改。**

### 建议

- 对非幂等命令（`up`、`keys`、`serial-write`）不要仅凭“工具不在”重跑；加一次性标记，或只重送工具不重跑命令。
- 0008 §4.2 的“模拟器把按键送给驱动最后起来的那个”需要两种驱动都起来的实测，或改成“未验证”；§6 第 5 条的“按键不重不丢”加“在这一种内核配置上”。
- 摘要相同但验证不过时替换一次，替换失败的错误消息应保留“验证不过”的原因和“替换失败”的原因两层。
- 记号可以增加一条“摘要变化时失效”的测试/实现；当前靠重启。
- 工具文件被删后，`/run` 重置与工位停机的区别建议在文档里点明。

### 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试（本机） | **812 通过 / 0 失败 / 2 忽略** |
| `supervisor::targets` 单元测试 | **7 通过 / 0 失败** |
| `target_acceptance`，3 次 | 每次 **11 通过 / 0 失败** |
| `interface_acceptance`（另一平台容器） | **17 通过 / 0 失败** |
| `target_argv`（另一平台容器） | **7 通过 / 0 失败** |

### 反证

| 反证 | 结果 |
|---|---|
| `run_tool` 去掉“明确不在”的条件（任何没应答都重送重问） | **失败**（两条单元测试：工具已启动/回答不清楚时不该重跑） |
| 判断 `absent` 改成只看退出码 0 | **失败**（同上两条） |
| `replace_tool_fragment` 去掉失败时的清理 | **失败**（容器里 `a_tool_that_is_running...`，临时名残留） |
| `launch.rs` 改回旧显示设备 | **失败**（aarch64 参数测试） |
| `launch.rs` 去掉第二个键盘 | **失败**（aarch64 参数测试） |
| 源码 | 五处反证均已恢复；指纹见下 |

### 指纹

```
85a59689dad41d51   开工（9 文件）
85a59689dad41d51   收尾（9 文件）
```

### 没能核对

- 真机“第四次”“第五次”本轮没有重跑；只读记录。
- 两个键盘在“USB 与第二个键盘的驱动都起来”的内核上是否重复/丢失；没有这种内核。
- 工具做了一部分后文件被删/`/run` 重置的极端路径；只从代码推断。
- 摘要相同但验证不过时替换失败的实际两层错误；没有构造。
- M1 检查点冻结与封闭检验机的完整回归；只读共用脚本。

## 第 9 轮

- 日期：2026-12-04
- 被验收：只有 `crates/sysemble-runtime/tests/interface_acceptance.rs` 相对 `3b0d3b9` 的改动；该文件 sha256 前 16 位开工与收尾都应为 `1264e568441891cd`。
- 只读这一个文件的改动；没有起真实虚拟机、没有运行真模拟器、没有执行已安装的命令、没有安装软件。
- 本机与另一平台容器各跑一次接口验收；三条反证都在容器里。只在本文件末尾追加。

### 结论

**可以提交。**

CI 失败的判断成立：托管运行器上的基本命令是同一个程序，按被调用的名字决定自己是谁；把它复制成 `tool` 之后，它一启动就报“unknown program 'tool'”并退出，测试以为它还在运行，于是“往运行中的程序上写会被拒绝”的前提不成立。新测试改成先挑一个改名后仍然在运行的程序，挑不到才失败；容器里接口验收 17 条全过。

### 三问

**1. 失败原因的判断成立吗？**

成立。日志里“unknown program 'tool'”正好说明被复制的程序用调用名决定自己的身份，改成 `tool` 后不认识这个名字，启动即退出；它没有在运行，所以旧测试里“往运行中的程序上写”的写操作成功，断言失败。这个解释与日志一致，也能解释为什么同样的断言在本机（命令是独立程序）通过。

另一个解释是“那台运行器的内核本来就不拒绝往运行中的程序上写”。单看“写成功了”也能解释，但日志里的“unknown program 'tool'”只支持前一个解释。改过的测试不再依赖内核一定拒绝：它先确认候选进程 0.3 秒后还在运行；写方式打开只用来打印一句提示，不作断言。因此即使某台内核不拒绝，测试仍能完成“替换正在运行的工具”的验证，只是不再证明“内核会拒绝”这件事；后者本来也不是产品依赖。

**2. 去掉“拒绝写入”的断言之后，还守得住要守的东西吗？**

守得住“替换成功、内容与权限正确、旁边没有临时名、原来在跑的那个还在跑、失败时清理且脚本不往下走”。在会拒绝的内核上，把替换改回直接往原文件复制仍会失败——我在容器里改回去验证过。**在不拒绝的内核上，这个测试守不住“不能往原文件上写”**：直接复制也会成功，测试会通过。这一点可以接受，因为产品用的是“旁边复制再改名”，在两种内核上都能工作；但测试就少了一条能区分“改名替换”和“直接写”的断言。

**更好的写法**：替换前记下工具文件的 inode，替换后断言 inode 变了。改名会换 inode，直接往原文件写不会；这个断言不依赖内核拒绝写入，也不依赖内容/权限（内容可以相同）。建议补上。不是必须。

**3. 第二个候选有没有会让测试挂住或留下进程？**

第二个候选是把壳层复制成 `tool`，让它从标准输入读一行；测试把标准输入接成管道并一直持有写端，所以它会一直等，300 毫秒后检查仍在运行。测试结束时子进程被丢弃，写端随之关闭，壳层读到文件结束退出；测试 panic 时也会走到这一步。**不会挂住，也不会长期留下进程。**

第一个候选（睡 30 秒的程序）如果被选中，测试结束后没有显式结束或等待它，它会继续睡到 30 秒；旧测试也有同样的问题。建议在测试末尾结束并等待这个子进程；第二个候选不会，但为了两边一致也应做。不是必须。

### 必须改

**没有发现新的必须改。**

### 建议

- 在测试末尾结束并等待“正在运行”的子进程，避免第一个候选留下 30 秒的进程。
- 增加一个不依赖内核拒绝写入的断言：替换前后工具文件的 inode 必须不同；这样在“允许写运行中程序”的内核上也能区分“改名替换”和“直接写”。
- 第二个候选的注释可以说明“标准输入写端由测试持有，读到文件结束才退出”，让后来的人知道它不会挂住。
- 如果 CI 的运行器还有别的按名字分派的程序，保留“两个候选 + 确认仍在运行”的做法比固定一个程序更稳。

### 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 接口验收（本机） | **16 通过 / 0 失败** |
| 接口验收（另一平台容器） | **17 通过 / 0 失败** |

### 反证（都在另一平台容器里）

| 反证 | 结果 |
|---|---|
| 把替换改回直接往原文件复制 | **失败**（同一个测试，报“文件忙”） |
| 第一个候选换成“一启动就退出”的程序 | **通过**（自动改用第二个候选） |
| 两个候选都换成“一启动就退出”的程序 | **失败**，消息是“no program here keeps running under another name” |
| 源码 | 三处均已恢复；文件摘要见下 |

### 摘要

```
1264e568441891cd   开工（interface_acceptance.rs）
1264e568441891cd   收尾（interface_acceptance.rs）
```

### 没能核对

- 真实的托管运行器上再跑一次；本轮只在本机与本地容器里跑。
- 内核允许写运行中程序时，直接复制是否真的会让旧进程继续运行；只推断，未构造。
- 第一个候选睡 30 秒的程序在测试结束后是否真的留下 30 秒；只从代码看，没有查看进程。
