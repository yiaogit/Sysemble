# M4a-3（凭据）独立验收

## 开始前核对

- 起点提交：`c91a010`。
- `target/reports/tasks/p3-files.txt`：48 个文件。
- 指纹：`1c5c49fbc5c503ae500cd1642f457487d859861c0152d8cfe1749ec39166ca18`。
- 工作区状态排除 `target/` 后，正好是清单里的 48 个。
- **符合。**

## 第一部分：设计的审阅

### 1. 契约 Q7 第 4 条的遮盖有没有可绕过的路

**结论：有一条，必须改。**

- 0016 §6 的出口是：回答在 `dispatch_request` 末尾、事件在 `EventSink`、文件在证据封存与任务写盘。回答、事件、证据内容、任务记录和日志都确实过了 `Masker`。
- **证据里的文件名没有过 `Masker`。** `Staging::seal` 的 `mask_tree` 只对每个普通文件的**内容**调用 `mask_file`，不处理文件与目录的**名字**；`manifest.json` 在遮完之后才写，里面的 `files[].path` 与 `limitations` 的路径也原样保留。检查定义可以指定 `copy_out` 的落点，agent 能让一个文件名带上挂着的令牌；这个令牌会出现在证据目录的文件名和 `manifest.json` 的路径里，而 `mask_file` 看不到它。
- 这不在 0016 §6 的“不遮”清单里；0016 只说“每一个文件的内容”，没有说“文件名”。按契约 Q7 第 4 条“工具交出去或写下的一切文字”，这是漏的一处。
- 修法：在 `mask_tree` 里对**相对路径的每一段**也过 `masker.mask_str`，改名或把路径遮进清单；或者明确把文件名写进“不遮”的已知限制，并让 `limitations` 说明。前者更符合契约。
- 另有一处较小：`EventSink::masked` 对 `EventKind::Progress` 只做 `mask_bytes`，没有 `StreamMask` 的尾部扣留；如果一条令牌跨两个 progress 事件被切开，会漏。当前代码里 progress 事件没有承载这类输出，但这是出口本身的不一致，建议也走 `StreamMask`。

### 2. 明确不遮的东西

0016 §6 列出了工位与被测机的磁盘、`env.run` 的中转文件、串口原始记录、判定输入、证据图片、编码/拆分/截断的值。与 Q7 第 5 条“只承诺原样出现处”总体一致；**但文件名不在清单里**，所以第 1 条不是“已声明的限制”，而是漏项。串口原始记录与图片确实不遮，方法交出去时在回答出口遮，这一点写清了。

### 3. 令牌只给完全相同的主机

- `credential/channel.rs` 的 `answer` 只接受 `protocol=https`；`host` 字段按整串与登记的 `hosts` 比，大小写、结尾点、带路径或用户名的值都不会匹配（`host_is_valid` 只接受小写、点分标签、可带端口）。
- 重复的 `host` 键用 `BTreeMap` 的 `entry().or_insert()`，第一次出现的值生效；凭据助手不会发两个不同的 `host`。
- **没有发现给错主机的路径。**

### 4. 自动摘下

- `stop_workspace` 第一步 `credentials_off`，覆盖 `env.down`、`env.rm`、归档、`env.restore`、`env.reset`、`env.finish` 与运行时停下；助手意外退出处也清；工位每次起好、标 `ready` 之前再清一次。
- 运行时重启时挂载只在内存里，工位都停了；没有带着上一次挂载起来的路径。`credential.rm` 先走每台工位的 `take_off`，再从文件与钥匙串删。
- **通过。**

### 5. 登记只在 App 里、要设备主人验证

- `credential.add`、`credential.rm` 的登记表为 `requires_user: true`；套接字来的请求（包括测试宿主信任 `actor: user`）在分发入口被拒。
- App 的 `add_credential` 每次先问 `OwnerCheck`；验证不过不发。`credential.rm`、`credential.detach` 不问，符合 Q3 只点“登记凭据”。
- 值在 `CredentialDraft` 与 `CredentialAddParams` 的 `Debug` 里都写成隐藏；值只在表单状态、进程内调用参数与钥匙串里；表单成功或关闭即丢。
- **通过。**

## 第二部分：跑

- 根工作区：格式化 0；静态检查 0；全工作区测试 **1495 passed / 0 failed / 4 ignored**。
- 导出规格：**0**；导出前后 `spec/api/v1.json` 的摘要都是 `f2e3be98f270fe1c6a99b38f52b93026430147ef4d599c09dada455767bf582c`。
- 桌面宿主：格式化 0；静态检查 0；测试 **178 passed / 0 failed / 2 ignored**（含首次在宿主平台上编 `keychain_mac.rs`）。
- 界面逻辑：**38 passed / 0 failed**。
- 没有起虚拟机、没有跑真机套件、没有操作桌面、没有碰系统钥匙串。

## 第三部分：逐项核对

1. **登记与存放**：`store.rs` 的名字文件没有值；`MemoryVault` 只在内存；`credentials.json` 只写名字/种类/主机/时间。值检查有 8 字节到 16 KiB、一行无空白；SSH 必须 OpenSSH 且无口令（按头里的加密名判断）。主机 1–16、`host_is_valid` 合规。`CredentialAddParams` 的 `Debug` 隐藏值；`credential.add` 的 `params_sha256` 去掉 `value`。**通过。**
2. **钥匙串**：`keychain_mac.rs` 的服务名按 0016 §2 的固定前缀、账户 `<name>`、`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`；同名旧条目先删再放；读不到是 `None`，被拒是错误且不含值。`vault` 只在设备主人验证开着时接钥匙串；测试代码里没有 `Keychain` 的构造。**通过。**
3. **挂上与审批**：`attach_checks` 先做，`credential_attach` 与拦截共用；已挂着直接回，不进审批；`approvals.rs` 的待处理句子用运行时找到的名字/种类/主机；批准后同任务号执行；用户接管时 agent 挂不上、摘不下，用户可摘。**通过。**
4. **两条通道**：每台工位一个代理/服务；宿主套接字目录私有；名字摘要含主目录；转发前建目录删旧文件；取消写全两端；起不成回滚；请求 8 KiB/64 行/10 秒；`ssh-add` 从标准输入、`SSH_ASKPASS_REQUIRE=never`。**通过。**
5. **命令环境**：`env.exec`、`detach_exec`、`env.run` 都走 `credential_env`；调用者自己的 `SSH_AUTH_SOCK` 与三个配置变量优先；不写工位配置文件。**通过。**
6. **工位助手**：`get` 只写标准输出、不写文件；`store`/`erase` 读完即弃；套接字不在时 `NotFound` 不出声；请求 8 KiB 上限。**通过。**
7. **遮盖**：`Masker` 最长匹配；`*_b64` 解开再遮；证据封存每个文件过、改过的写 `limitations`、摘要遮后；任务记录与日志写盘遮、内存不遮；没有令牌时不改。**除第一部分的文件名漏项外，通过。**
8. **自动摘下**：见第一部分第 4 条。**通过。**
9. **App**：登记每入口问验证者；删除/摘下不问；`credentialDraft` 与 `host_is_valid`/值规则一致；值只在表单状态；运行时文字只经 `textContent`；凭据行读不到写“unknown”；`rules_changed_outside` 取自 `gate.get.source`，读不出报错而不是“没改过”，不计菜单数字，保存后消失；`credentialAsked` 解析运行时句子，失败退回只写工位。**通过。**
10. **命令行**：`credential list` 表/空表、attach/detach 三行；没有任何值。**通过。**

## 第四部分：反证

| # | 改动 | 结果 |
|---|---|---|
| 1 | 连接处不带遮盖 | `an_attached_token_is_masked_in_answers_events_and_job_logs` **红** |
| 2 | `stop_workspace` 不摘 | `stopping_a_workspace_or_removing_the_credential_takes_it_off` **红** |
| 3 | 证据封存不遮 | `what_is_sealed_has_attached_credential_values_masked` **红** |
| 4 | `credential.add` 记录前不去掉 value | `credentials_are_registered_only_from_the_app_and_their_values_are_never_written` **红** |
| 5 | 命令不加重定向变量 | `attaching_waits_for_approval_and_the_token_goes_only_to_its_hosts` **红** |
| 6 | 主机按前缀匹配 | 同一测试 **红** |
| 7 | 审批拦截放过 `credential.attach` | 同一测试 **红** |
| 8 | `add_credential` 不问验证者 | `registering_a_credential_always_asks_the_owner_first` **红** |
| 9 | `credentialDraft` 接受大写主机名 | 界面逻辑 **36 通过 / 2 失败** |
| 10 | 起好之前不清 | `stopping_a_workspace_or_removing_the_credential_takes_it_off` **没有变红**（该测试停的是已挂载工位，不覆盖“起好”路径） |
| 11 | 任务记录写盘不遮 | `an_attached_token_is_masked_in_answers_events_and_job_logs` **没有变红**（它查日志，不查 `job.json`） |
| 12 | 证据文件名不过遮 | 没有测试；见必须改 1 |

## 必须改

1. **证据目录的文件名/清单路径不遮**：`Staging::seal` 的 `mask_tree` 只处理文件内容，`manifest.json` 的 `files[].path` 与 `limitations` 路径可被 agent 指定的 `copy_out` 落点带上令牌。按 Q7 第 4 条应遮路径/文件名，或把它写进已知限制并修正 0016 §6。

## 建议

- `EventSink` 的 `Progress` 事件也应走 `StreamMask`，不要只 `mask_bytes`。
- 给“起好之前清”和“任务写盘遮”各补一条真正的反证测试；现在两条改坏不会变红。
- `Store::add` 在文件写失败后 `vault.delete` 失败会留下一个没有名字的值；`Store::remove` 在 `vault.delete` 失败后会留下旧值。建议记录并测试这种半成功状态。
- 0016 §6 的“开销”一段重复了一次，删掉一段。

## 结论

**必须改 1 条，不能判为通过。**

## 第二轮

### 开始前核对

- 指纹：`cff45a737ad04665923ea09aa51e12bd99ea410b1d0693de179df20d586bb9a6`。
- 工作区状态排除 `target/`：49 项（48 个清单文件加本记录）。
- 记录仍是第一轮那份，摘要 `27be6a6831924df0163ba0fc2b97eb6fa03aef4bde12889757985a90e3ce8d38`。
- **符合。**

### 第 1 条：证据名字与清单

- `mask_tree` 现在对每一项先用 `mask_bytes` 遮名字；不是链接、名字变了就就地改名，撞名时依次加 `~2`、`~3`，并把改名写进 `limitations`。目录改名后递归用新路径，文件内容仍用 `mask_file`。
- `Staging::seal` 在 `build` 之后把整份清单 `mask_value` 一遍再写盘，索引从这份遮过的清单来。
- **反证一：去掉改名**。跑 `evidence::tests::what_is_sealed_has_attached_credential_values_masked`，**0 通过 / 1 失败**；改回通过。
- **反证二：去掉清单遮盖**。同一测试 **0 通过 / 1 失败**；改回通过。
- 测试断言了目录名与文件名的替换、四条 `limitations`（含按新路径）、清单里 step 的话被遮、证据目录里没有原值。
- **通过。** 仍可想到的、没有在补丁里处理的两处文字：**符号链接的名字**（`mask_tree` 明确不跟随也不改名）和 **`EventSink` 的 `Progress` 事件**（只 `mask_bytes`，没有 `StreamMask` 的尾部扣留）。两者都不在本次测试范围，记为建议，不挡提交。

### 第 2 条：起好之前清、助手意外退出时清

- 新测试 `a_workspace_that_dies_comes_back_without_what_was_attached`：杀掉助手、马上重新起，断言没有挂载、环境变量为空、旧套接字不再给令牌。
- 新测试 `a_workspace_found_dead_has_nothing_attached_any_more`：杀掉助手，下一次 `env.status` 发现后断言挂载为空。
- **反证：去掉起好之前的 `credentials_off`**。`a_workspace_that_dies_comes_back_without_what_was_attached` **0 通过 / 1 失败**；改回通过。
- **反证：去掉助手意外退出处的 `credentials_off`**。`a_workspace_found_dead_has_nothing_attached_any_more` **0 通过 / 1 失败**；改回通过。
- **通过。**

### 第 3 条：任务记录写盘

- 第一轮反证改的是 运行时的 `jobs/mod.rs:344` 的 `match self.masker.get().filter(|masker| masker.active())`，把它换成 `match None::<Arc<...>>`；当时跑的是 `m4_credential_acceptance` 这个**集成**测试，它检查日志与回答，没有读 `job.json`，所以没有变红。**这是第一轮的错误：测试二进制选错了。**
- 这一轮改回同样的位置，跑运行库的 `jobs::` 测试：`jobs::tests::what_a_job_writes_down_has_attached_credential_values_masked` **3 通过 / 1 失败**；改回通过。
- 该测试读 `job.json`、`stdout.log`、`log`，三条都没有原值，内存里仍是原值。**通过。**

### 第 4 条：`store.rs` 与 0016 §2

- `Store::remove` 现在先 `refresh_masks`，再从保管处删；名字文件已更新、名字已从列表去掉，之后 `vault.delete` 失败只留下一个没有名字的值。
- 0016 §2 明确写了两种半途失败：登记时名字文件写不进而保管处删不掉、删除时名字已去掉而保管处删不掉；两种都留下不会被挂上、不会被遮的值，回答是错误，用同名再登记会替换。
- 代码与文字一致：`add` 的 `vault.delete` 是 best-effort，`remove` 的 `delete` 错误会返回，但名字与遮罩都已经先去掉。**通过。**
- 没有测试专门模拟会失败的删除；建议补一个会拒绝删除的假保管处，断言名字已去掉、遮罩已去掉、错误返回。不挡提交。

### 第 5 条：i18n 空格

- 中文 `cred.added` 改为“登记于 {when}”，与英文模板的空格一致。**通过。**

### 跑过

- 运行库测试：**980 通过 / 0 失败 / 4 忽略**。
- 界面逻辑测试：**38 通过 / 0 失败**。
- 没有跑根工作区全套、桌面测试或真机套件；本轮任务只要求这两条。

### 反证汇总

| # | 改动 | 结果 |
|---|---|---|
| 1 | `mask_tree` 不改名 | `what_is_sealed_has_attached_credential_values_masked` **红** |
| 2 | `Staging::seal` 不遮清单 | 同一测试 **红** |
| 3 | 去掉起好之前的 `credentials_off` | `a_workspace_that_dies_comes_back_without_what_was_attached` **红** |
| 4 | 去掉助手意外退出处的 `credentials_off` | `a_workspace_found_dead_has_nothing_attached_any_more` **红** |
| 5 | `JobManager::write` 不遮 | `jobs::tests::what_a_job_writes_down_has_attached_credential_values_masked` **红** |

全部改回；清单指纹回到 `cff45a737ad04665923ea09aa51e12bd99ea410b1d0693de179df20d586bb9a6`。

### 结论

**可以提交。** 第一轮的必须改已补上并有两处反证；第一轮“任务写盘”的反证错误在于选错了测试二进制，这一轮已用库内测试红过；`store.rs` 与 0016 §2 一致。建议只有：符号链接名字与 `Progress` 事件的剩余出口、以及一个会失败的删除假保管处测试。
