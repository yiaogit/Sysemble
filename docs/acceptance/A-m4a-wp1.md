# M4a-1（审批点、确认队列、审查包与规则、基线、界面第一步）独立验收

## 开始前核对

- 起点提交：`40ea2e4`。
- `target/reports/tasks/m4a-wp1-files.txt`：84 个文件。
- 指纹：`cea41b435883c5161e81888c07674f6e90cedda26f10bc0c98d6d03f36dcb8d8`。
- 工作区未提交项：84 项，与清单逐项相同（`target/` 下的未跟踪项除外）。
- **符合，继续第一部分。**

## 第一部分：契约修订的复核

对照：`docs/plan/M4-contract.md` 的 Q18 修订 1–3、Q4 第 6 条、Q6 第 1–3 条、Q8 第 3–4 条、Q13、Q15；M1 K8 与 `jobs` 实现的 `job.wait`；M2 L9/L10；M3 已有的证据清单。

### 修订 1：`job.wait` 超时的回答

**结论：改了再审。**

- **原文确实写不下去。** 第二版 Q4 第 6 条写“`job.wait` 对它与对运行中的任务一样；时限到了返回当时的状态（`awaiting_approval`）”。但 M1 起 `job.wait` 超时返回的是错误，不是成功结果；现有实现 `jobs` 实现的 978–1005 行 在时限到了时返回 超时错误码（`did not finish within …s`），测试也按错误读。原文前半句（和运行中的任务一样）与后半句（返回一个状态）互相矛盾。
- **改法的方向对。** 取“和运行中的任务一样”，用 超时错误码 表示超时，把当时的状态写进 `details.state`，这样等待批准与仍在运行分得开；`details` 对所有 `job.wait` 超时都写，运行中的写 `running`，与 Q13 新增的 `details` 一致。**比另立一种成功回答小。**
- **但改出了一个新的歧义。** Q4 第 6 条接着写 `next` 指向 `approval list`，没有限定只在 `awaiting_approval` 时。一个**运行中的**任务 `job.wait` 超时也走同一句，`next` 会指向一个与它无关的批准列表；`details.state` 已经区分了 `running`，`next` 却没有区分。
  - 建议：把 `next` 明确成“等待批准时指向 `approval list`，其余情况按 M1 的 `job.wait` 超时回答（例如 `job status`）”，并让 Q15 的 `job.*` 行同时覆盖 `running` 与 `awaiting_approval` 两种。
- **Q13/Q15 一致性**：Q13 第 228 行已列 `job.wait` 的 `details.state`；Q15 第 331、339 行已改成 `TIMEOUT` 加 `details.state`。这两处与修订 1 一致；不一致只在 Q4 第 6 条的 `next` 没有分情况。

### 修订 2：审查包拆成 `review.pack`/`review.diff`、`check_file`、`approx-only`、`image-moved`

**结论：改了再审。**

- **四处原文确实写不下去，理由成立。**
  1. **`review.pack` 按参数变只读/长任务**：M1 起每个方法的“只读”“长任务”是固定属性，控制钩子、操作记录、命令行的 `--wait` 都按它走；原文让同一个方法时而只读、时而返回任务号，方法表做不到。拆成 `review.pack`（只读、立即回答）与 `review.diff`（不只读、长任务）是最小的改法。
  2. **“同名的检验定义”没有名字**：M2 的证据清单只有 `inputs.check_sha256` 与 `check.yaml` 副本，没有检验文件的路径；新增 `inputs.check_file` 并只在同名字之间比，是唯一可判的读法。
  3. **`approx-only` 原文永远不会命中**：M2 L9 规定断言不能由读屏识别通过；故“通过的断言全部只来自近似来源”不存在。改成“有识别通过的步骤、而通过的 `assert` 一个也没有”抓住了原意。
  4. **`image-moved` 没有记修改时间**：证据清单只有大小与摘要；改成“大小不同、或现在 mtime 晚于证据 `created_at`、或已不是普通文件”，并明确不跟随链接、二分证据不参与，是必要的最小改动。
- **修订 2 在 Q6 里有一处没有改全。** Q18 第 399 行写“`check-changed` 同样按名字配对”；Q6 第 2 条的 `check-changed`（`docs/plan/M4-contract.md:133`）仍只写“检验定义的摘要与上一个被确认的节点用的不同”，**没有加 `inputs.check_file` 相同的条件**。按现在的正文，两个不同名字但摘要相同的检验仍会被当成同一个；`fewer-asserts` 已有 `check_file`，`check-changed` 没有，两个规则的口径不一致。
  - 建议：把 Q6 第 133 行改成“同一 `inputs.check_file` 的检验定义，摘要与上一个被确认的节点用的不同”，或明确 `check-changed` 只对能配对的同名定义生效；并在 Q15 第 7 条加一条“不同文件但摘要相同不命中”。
- **`review.pack`/`review.diff` 的 Q13/Q15 一致**：Q13 第 241–242 行拆成两个方法，Q15 第 319 行按两个方法各一条，失败表第 268–269 行也覆盖了两个；这一半对得上。
- **`fewer-asserts`/`approx-only`/`image-moved` 的 Q13/Q15**：Q13 只改 `review.pack`/`review.diff`，规则本身在 Q6；Q15 第 7 条仍写“八条规则”，没有因 `check-changed` 未改全而失效。`approx-only`、`image-moved` 的条文与 Q18 一致。
- **其余正文**：Q6 第 121、126 行已按拆分改；Q13 失败表已把 `review.diff` 加进节点不存在与参数二选一。

### 修订 3：没有判的基线检验

**结论：改了再审。**

- **原文确实写不下去。** 原文偏离只算“基线检验里每一步不是 `pass`、也不是 `not_run` 的”。整份基线检验没有判（agent 的检验缺这个被测机名、检验机没起来、中途取消）时一步也没有，照原文没有偏离；agent 的检验 `pass` 时 `baseline.result` 就是 `pass`，与 Q8 第 4 条“没有未豁免偏离才 pass”的用意相反。
- **改法正确且最小。** 加一条 `<基线检验名>:0`，`verdict: inconclusive`，`reason` 记没有判的原因；`repeat` 同一步只算一条、取最差。这与 Q8 第 3、4 条一致，Q13 的 `baseline.result` 偏离列表也能容纳。
- **Q15 没有跟上 `:0`。** Q15 第 9 条（`docs/plan/M4-contract.md:346`）只写“偏离的编号是 `<检验名>:<步骤序号>`”和“引用一个 agent 检验里没有的被测机名 → 那一份没有结论”；没有写整份没判时是 `<检验名>:0`、`overall` 应为 `inconclusive`，也没有要求 `baseline.result` 里出现这条 `:0` 偏离。验收人照 Q15 只能验到“那一份没有结论”，验不到修订 3 新增的偏离。
  - 建议：Q15 第 9 条加“没有判的基线检验在 `baseline.result` 里有一条 `<检验名>:0`、`reason` 写明、`overall` 为 `inconclusive`；豁免这条 `:0` 后可以变成 `pass`”，并补一条 `repeat` 同一步只算一条的断言。
- **Q13 `baseline.result`**：第 250 行的 `deviations` 每项有 `id/check/step/verdict/reason/waiver`，可以表示 `:0`；不需要再加字段。Q13 没写“`step` 可以是 0”，建议补一句。

### 第一部分的结论

- **修订 1：改了再审**（`next` 未按 `running`/`awaiting_approval` 分开）。
- **修订 2：改了再审**（`check-changed` 没有跟上 `inputs.check_file`）。
- **修订 3：改了再审**（Q15 第 9 条没有验收 `:0` 偏离与 `overall`）。
- 按任务书“核对不符就停下交回，什么都不要动”，**第二部分起没有开始**；没有改任何被验收文件，没有构建、没有起虚拟机。

## 第二轮

### 修订 1：`job.wait` 超时的 `next`

**结论：可以。**

- Q4 第 6 条（`docs/plan/M4-contract.md:93`）已分两种：`awaiting_approval` 的错误 `next` 指向 `approval list`；运行中的 `details.state` 是 `running`，`next` 照 M1、不提批准。
- Q13 第 228 行把 `job.wait` 的 `{state}` 列为 `details` 的第三处；Q15 第 331 行的 `job.*` 与第 339 行第 2 条都按两种状态写。
- 测试：`m4_approval_acceptance.rs` 已把等批准超时的 `next` 断言到 `approval list`，并加了运行中超时的 `details.state == running`、`next` 不出现批准。
- 与 M1 的实现一致：超时仍是错误，不另立成功回答；`running`/`awaiting_approval` 由 `details.state` 区分。
- **没有新矛盾。**

### 修订 2：`check-changed` 的同名条件

**结论：可以。**

- Q6 第 133 行已写“同名的检验定义（`inputs.check_file` 相同）；名字不同的不相比，摘要相同也不算同一份”；Q18 第 2 条也补明。
- `fewer-asserts`（第 132 行）与 `check-changed` 现在同一口径；Q15 第 7 条加了“文件名不同（不论摘要是否相同）都不命中；一方没有 `check_file` 时写明不比”。
- `review/rules.rs` 已有“名字不同时不论摘要都不相比”的断言（实现与测试）。
- **没有新矛盾。**

### 修订 3：`baseline.result` 的 `:0` 与 `repeat`

**结论：可以。**

- Q8 第 3 条（第 166 行）已有整份没判的 `<基线检验名>:0`、`reason`、`repeat` 同一步只取最差。
- Q13 第 250 行的 `baseline.result` 偏离项明确 `step`（整份没有判的为 0）。
- Q15 第 9 条（第 346 行）已加 `:0` 偏离、`inconclusive`、`overall`、豁免后 `pass` 与 `repeat` 的断言。
- **没有新矛盾。**

### 第一部分第二轮的结论

三条修订都是 **可以**。按任务书，继续第二到第五部分。

## 第二部分：设计审阅

- **0017 §2**：拦截点放在参数校验之后、处理函数之前；`env.up`、`env.rm`、`baseline.waive` 的只检查函数都在。**但表里第五类 `credential.attach` 在代码里没有拦截点，也没有 `credential.attach` 方法**（Q4 表、0017 第 2 节）。若凭据不属于本工作包，应在 0017 和本包范围里写明；否则这是设计要求未落实。见必须改 2。
- **0017 §4**：`env.up` 批准后复用任务号、`env.rm` 同步结果、归档时照归档做；代码的 `up_start`/`let_go` 与之一致。`env.rm` 在批准后再检查，见 `rm` 路径。
- **0017 §6**：政策文件与 `params_sha256` 同份规范 JSON；`gate.set` 写文件后再由分发写记录；写文件与写记录之间倒下按全开，方向正确。
- **0018 §1–6**：`review.request` 同节点未决去重，`review.decide` 可再次决定并保留 `earlier`，`mark_of` 取最新，`decided_nodes` 交给保留规则；与 Q5 对得上。
- **0018 §7–10**：`review.pack` 只读、`review.diff` 长任务，参数二选一；`lstat` 不跟随链接；八条规则与修订 2 对齐。
- **0019 §1–4**：只认名字、坏基线 `INTERNAL`/不列、实例化用 agent 同名被测机、复用输入与来源、`:0` 偏离、`baseline.result` 每次合算；与 Q8/修订 3 对得上。**0020 §8 的 `set_gates` 只比“开→关”，没有比“时限改长”**；Q4 第 2 条要求后者也要设备主人，见必须改 1。
- **0020 §1**：读走进程内用户身份，写走三个命令和同一个 `OwnerCheck`；代码与设计一致（凭据登记除外，属 Q7）。
- **0019 §5 的 `minimal`**：三份都能读；`listeners` 的 `ss … || true` 与 `world-writable` 的 `find … || true` 在命令不存在时也会以 0 退出、空输出通过，是**漏报**风险；`login` 只等登录提示，没有额外断言，符合“到登录提示”的原意。见建议。

## 第三部分：跑

- 根工作区：格式化 0；静态检查 0；全工作区测试 **1445 passed / 0 failed / 4 ignored**（各测试二进制见下）。
- 桌面宿主：格式化 0；静态检查 0；宿主测试 **164 passed / 0 failed / 2 ignored**（重跑；见下）。
- 界面逻辑测试：**29 passed / 0 failed**。
- **一次环境性失败**：第一次桌面测试有 1 个失败（`app_assembly_starts_a_runtime_the_cli_can_see`）：仓库根的命令行二进制是旧的协议 1 版本，运行时是协议 2，CLI 报 `VERSION_MISMATCH`。重编当前命令行后该测试通过，全套 164/0/2；不是源码失败，记录在此以免把它当成通过。
- 各根测试二进制（通过/失败/忽略）：api 115/0/0；spec 5/0/0；cli 96/0/0；cli e2e 3/0/0；runtime_cli 110/0/0；core 8+10+8+14；env 50；guest 17+4+2+10+5+6+4+9+1；runtime lib 645/0/2；runtime acceptance 14、boot_stage 9、check_run 6、checkpoint 29、control 4、diff 12、disconnect 3、doctor_gc 7、encoding 2、interface 16、job_watch 6、m3_bisect 18、m3_check_run 5、m3_methods 15、m3_targets 7、m3_verify_run 3、m4_approval 6、m4_baseline 1、m4_review 3、m4_review_pack 4、nodes 23、parallel 9、runner 11、ssh_control 4、supervisor 37、target 11、target_reach 7、target_saves 7、target_screen 8、verify_run 18；testhost 6。全部 0 失败；4 个忽略分别是 runtime lib 2，real_runner_fsck 1，real_ssh_executor 1。

## 第四部分：逐项核对

1. **可信路径**：`dispatch` 在控制钩子之前判 `spec.requires_user && origin == Socket`，返回 `USER_IN_CONTROL`；`origin` 由入口决定，与声明的 `actor` 无关。测试宿主的 `user-door.sock` 只在 `--trust-client-actor` 时开；正式运行时没有这个入口。测试 `in_process_calls_are_user_and_socket_calls_are_agent` 与 testhost 的 trust 测试覆盖。**通过。**
2. **审批点**：拦截在参数校验之后、处理函数之前；`env.up` 的 `up_wants_network` 调 `up_checks`，`env.rm` 调 `rm_would_remove`，`baseline.waive` 调 `waive_checks`。批准复用同一任务号，`env.rm` 归档路径有 `archived`。等批准任务不占预算/检验机；重启保持；过期/撤回/工位被删/接管都有测试。`policy.json` 摘要、`changed_outside` 全开、改松要 `device_owner` 都有。**通过**，除必须改 2、3。
3. **确认队列**：同节点未决去重；`review.decide` 可再决定并保存 `earlier`；`env.tree` 用最新事项；`summary` 第五段在 40 行内；`keep` 收决定过的节点、不收只请求过的。`m4_review_acceptance` 覆盖。**通过。**
4. **审查包与规则**：比较节点是最近确认的祖先/线起点；`operations` 以各自的 `oplog_seq` 和 `env.checkpoint` 行为界，测试断言两个节点之间恰是 `review.request` 与第二个 `verify.run`；八条规则与修订 2 一致；`image-moved` 用逐级 `lstat`，不跟随链接；`review.pack` 只读，`review.diff` 是长任务。**通过。**
5. **基线**：只认名字；坏基线报 `INTERNAL` 且不列；实例化用 agent 的同名被测机；基线证据与 agent 证据的 `inputs.files` 相同、`origin` 相同、`check_file` 不写；`not_run` 不算、`repeat` 同一步一条、整份没判 `:0`；`baseline.result` 每次合算；`baseline.waive` 总是等批准、已有等批准时 `details.job`、批准要 `device_owner`、接管时拒绝。`m4_baseline_acceptance` 覆盖到 `:0` 与两次豁免。**通过。**`minimal` 的漏报见建议。
6. **App 宿主**：`read` 只放 `read_only`；`evidence_file` 只读 `evidence.get` 列出的普通文件（链接被 `symlink_metadata` 拒绝）；四类决定的验证者在 `decisions.rs` 的测试里断言了“不发送”。**通过**，但 `set_gates` 漏了时限改长，见必须改 1；`evidence_file` 未拒绝绝对路径/`..`，见建议。
7. **界面**：`h()` 只把文字写进 `textContent`，全仓没有 `innerHTML`；规则标签用 `kind: rule` 与判定分开；`pendingKey` 的 A/D/C/R、回车、Esc 与 `app.js` 的 `decisionKey` 对得上；界面逻辑测试 29/29。**通过。**
8. **遮盖与密码**：新回答/日志/记录/证据/审查包里没有 `access` 密码的新出口；`target` 的 `Debug` 与登录路径不打印密码，检查定义副本不含 `access`。**通过。**

## 第五部分：反证

改动后用针对性测试跑，随后逐文件恢复；恢复后清单指纹仍是 `126a22ce605315a38a98619f5736e8ab1c9cd1074af08cc2331390fe2411ac24`，工作区仍是清单 84 项加本记录。

| # | 改动 | 结果 |
|---|---|---|
| 1 | `approx-only` 条件强制为假 | `approx_only_needs_a_pass_on_recognition_and_no_assert_passing` **红** |
| 2 | `not_run` 也算偏离 | `deviations_are_the_steps_that_neither_passed_nor_were_not_run` **红** |
| 3 | 规则按任意名字配对（不按 `check_file`） | `fewer_asserts_hits_only_for_the_same_name` **红** |
| 4 | 去掉确认事项去重 | `a_request_is_answered_at_once_and_the_user_decides_it` **红** |
| 5 | `keep` 不收决定过的节点 | `a_decided_node_is_kept_like_one_evidence_refers_to` **红** |
| 6 | `D` 直接拒绝、不先写说明 | 界面逻辑 **28 通过 / 1 失败** |
| 7 | `requires_user` 改看 `actor` | testhost 的 `trust_client_actor_flag_enables_declared_user` **红** |
| 8 | 验证者不通过也发决定 | `approving_a_waiver_asks_the_owner_and_nothing_is_sent_unless_it_passes` **红** |
| 9 | 去掉整份没判的 `:0` 偏离 | baseline 单元 `deviations_…` **红** |
| 10 | 关闭闸门不先问验证者 | `turning_a_gate_off_asks_the_owner_and_turning_one_on_does_not` **红** |

**没有变红的**：

- `read` 放过非只读方法：没有测试覆盖，只有 `read` 的代码检查。
- `image-moved` 改为跟随链接：没有覆盖 `pack` 里 `lstat` 的测试，只有 `ImageNow` 的规则单元。
- `baseline.waive` 不查已豁免：现有测试没有对同一偏离重复申请。
- `gate.set` 时限改长不先问验证者：没有测试，且这是上面的必须改 1。

## 必须改

1. **Q4 第 2 条的“时限改长”没有在 App 里过验证者**（`apps/desktop/src-tauri/src/host/decisions.rs:197-221`）。`set_gates` 只比较三个闸门是否从开变关，`approval_timeout_s` 变长不触发 `OwnerCheck`；运行时会因缺 `auth` 拒绝，用户无法在 App 里把时限改长。要按 Q4 第 2 条与 0020 §8 补上“新时限大于当前时限也算改松”，并加验证者替身的测试。
2. **Q4 的 `credential` 闸门在代码里没有入口**（`approval::intercept` 只匹配 `env.up`、`baseline.waive`、`env.rm`）。0017 §2 表里有 `credential.attach`，Q4 表也把它列为默认开；当前既没有 `credential.attach` 方法，也没有它的拦截与测试。若凭据不属于本工作包，请在 0017/验收范围里明确写出“本包不实现，闸门留到凭据包”；否则要补方法和拦截。
3. **同一请求并发到达时可能建出两个等批准任务**（`jobs/mod.rs:432-457`）。`hold` 在找到/未找到后先释放记录锁，再新建并插入；两个同会话、同方法、同参数的请求可以都通过去重检查。Q4 第 5 条要求只建一个。要在同一把锁内完成去重与插入，或给“建等批准任务”加一把短锁。

## 建议

- **`minimal` 的 `listeners` 与 `world-writable`**：命令末尾的 `|| true` 让列端口/找目录的命令不存在或权限失败时也以 0 退出、空输出通过，属于漏报；建议在断言前先 `command -v`，或让命令失败成为 `not_run`/失败，并在测试镜像上明确记录。
- **`evidence_file`**：`Path::new(dir).join(listed.path)` 没有拒绝绝对路径与 `..`；运行时列出的文件虽然是可信来源，App 仍应只接受相对、无 `..` 的路径。
- **`read`**：没有测试证明 `read` 会拒绝非只读方法；建议加一条。
- **`image-moved`**：建议在 `pack` 层加一条“共享目录里换成链接”的测试，而不只测 `ImageNow`。
- **`baseline.waive`**：建议加一条“同一偏离已豁免后再申请”的断言。
- **`hold`**：去重加锁后，保留现有“同一请求返回同一任务号”的测试。
- **`approval.list`**：`decided` 的四种状态可以加一个最小例子，防止 `withdrawn` 被漏掉。

## 结论

- 第一部分的第二轮：**修订 1、2、3 均可**。
- **必须改 3 条**；不能判为通过。
- 测试：根 1445/0/4；桌面 164/0/2（旧二进制那次 158/1 已说明）；界面逻辑 29/0。
- 反证 10 条变红；没有变红的 4 条列在上面。

## 第三轮

- 起点仍是 `40ea2e4`；清单 84 个；指纹 `41d6512713174fc21d50dfcee98c991517430e882b9ab9126cf1d7cb02467dca`；工作区是清单 84 个加本记录。
- 只看这一轮的改动与它们牵动的地方；没有改被验收文件，没有起虚拟机、没有操作桌面。

### 三条必须改

1. **时限改长也算改松**：`decisions.rs:197-240` 已把“新时限大于当前”算入 `longer`，并与闸门开→关共用 `owner_first`；验证者不通过时不发，通过时带 `auth: "device_owner"`，改短不发。测试 `turning_a_gate_off_asks_the_owner_and_turning_one_on_does_not` 覆盖三种情形。**可以。**
2. **`credential` 闸门**：0017 第 2 节的表加了“在哪一包”一列，明确 `credential.attach` 随 Q7 一起做、第一包只有规则；第 3 条也把 Q7 的 `attach_checks` 标为随 Q7。与 Q4 的五类闸门不再冲突。**可以。**
3. **并发去重**：`jobs/mod.rs:438-457` 先取任务号，再在同一次持锁里查重与插入；中途返回已有任务号时只浪费一个未写盘的号。`the_same_request_at_once_from_many_connections_waits_as_one_job` 用 8 个连接断言只建一个。**可以。**

### 采纳的建议

- **`minimal`**：`listeners` 改为先取 `ss`，失败 `exit 3`；只给“没有剩下端口”的 `grep` 留 `|| true`。`world-writable` 去掉 `|| true` 与 `2>/dev/null`，`find` 读不了就是失败。**改法对。**
- **`evidence_file`**：先拒绝绝对路径与任何非普通段，再要求路径在 `evidence.get` 的清单里；`only_listed_plain_files_are_read` 加了绝对路径、`../`、中间 `..` 三种断言。**改法对**，测试缺口见建议。
- **只读路径**：`decisions::readable` 只放 `read_only && !requires_user`；`read` 用它；`a_page_reads_only_through_read_only_methods` 同时检查允许、拒绝与全方法表。**改法对。**
- **审查包链接**：`m4_review_pack_acceptance` 加了“同大小、修改时间早于判定的链接”和“途中的目录变成链接”两种；`look` 保持逐级 `symlink_metadata`。**改法对。**

### 重跑

- 根工作区：格式化 0；静态检查 0；全工作区测试 **1446 passed / 0 failed / 4 ignored**。
- 桌面宿主：先用当前源码重编命令行，再格式化 0、静态检查 0、测试 **165 passed / 0 failed / 2 ignored**。
- 界面逻辑：**29 passed / 0 failed**。
- 没有上一轮那种旧协议二进制的环境失败。

### 反证

| # | 改动 | 结果 |
|---|---|---|
| 1 | `readable` 永远为真 | `a_page_reads_only_through_read_only_methods` **红** |
| 2 | `look` 改跟随链接 | `a_pack_compares_with_the_last_confirmed_node_and_names_what_hit` **红** |
| 3 | `baseline.waive` 不查已豁免 | `a_verdict_with_a_baseline_lists_deviations_and_waivers_change_the_overall_result` **红** |
| 4 | 时限改长不算改松 | `turning_a_gate_off_asks_the_owner_and_turning_one_on_does_not` **红** |
| 5 | `hold` 改回“查重后放锁再插入” | `the_same_request_at_once_from_many_connections_waits_as_one_job` **红** |
| 6 | `evidence_file` 不查路径 | **没有变红**：测试的三种路径都不在 `evidence.get` 的清单里，去掉路径检查后仍会在“没列出的文件”处被拒。**代码的路径检查在，测试没有打到它**；见建议。 |

上一轮没变红的 4 条（`read` 放过非只读、`image-moved` 跟随链接、`baseline.waive` 不查已豁免、`gate.set` 时限改长不问验证者）这一轮都变红了。

### 必须改

**没有。**

### 建议

- **给 `evidence_file` 的路径检查加一条真正的反证**：让 `evidence.get` 的清单里出现一个含 `../` 或绝对路径的条目，再断言读取被拒；否则删掉路径检查测试仍会通过。
- **`set_gates` 的原因文字**：时限改长时仍写“turn an approval gate off”，建议改成“放松审批规则（关闭闸门或延长时限）”，免得验证对话框说错。
- **`hold`**：去重返回已有任务时，新取的任务号没有写盘；如果以后有“号必须连续”的检查，会留下空洞。现在契约不要求连续，可以不动；若要整理，可把取号放到确认没有重复之后再加锁。
- **`approval.list`**：上一轮没采的“`decided` 四种状态的最小例子”仍是小缺口，不影响本包提交。

### 结论

**可以提交。** 三条必须改都补上；四条建议改法正确；重跑全绿；反证里唯一的空白是 `evidence_file` 的测试没打到路径检查，属建议。

## 第四轮：R27 修复

### 前置核对

- 起点提交 `3bfc9c7`；工作区只有三个待提交改动，均在原清单中：
  - 测试主机启动代码
  - 测试主机验收测试
  - 端到端辅助脚本
- 三个文件的指纹与交回值一致：
  - `4b9253e648524a2e78a9fa086b80fe48dc06d2ef30f7de482d5ed1a68eb316c0`（启动代码）
  - `0391ec485ab4de0099a2030f937b72c3a82e862e84eac4ba468b1104584fae99`（验收测试）
  - `5d36829161fe362fbaa07886a3fdbbb5c4fe5433fea973b1f5f7c49b3ab4e1af`（辅助脚本）

### 因果链

`runtime_real.sh` 的 `host_start` 用受信开关起测试主机，`host_stop` 只发 SIGTERM。旧启动代码在正常退出时不删门文件，所以 R26 之后的受信主机退出后，`user-door.sock` 还留在同一个 home 的 run 目录里。

R27 先 `host_stop`，再用不受信开关起新主机；新主机不开门，但旧门文件还在。`socket_request.py` 的旧逻辑只要见到 `actor=user` 且门文件存在，就去连门；没有监听者，连接被拒，脚本抛异常，R27 拿到空回复，于是报“accepted/answered unexpectedly”。**因果链成立。**

补丁同时做三件事：

1. 启动时先删同目录旧门（不管受信与否），正常退出再删一次；
2. 验收测试断言受信主机退出后门不在，并手工放一个旧门再起不受信主机，断言旧门被清掉；
3. 辅助脚本只在门连得上时把请求送到门；门文件在但连不上，就改走主套接字。

### 审改动

- **受信路径没有变宽。** 不受信主机的主套接字仍按“声明 actor 不被采信”处理；辅助脚本回退到主套接字后，`actor=user` 的请求仍会得到 `USER_IN_CONTROL`。受信主机主套接字本来就把声明用户当真，回退与走门等价。
- **门的 bind 在 ready 之前。** 新主机先移除旧门，受信时再 bind，然后才打印 `ready`；客户端在 `host_start` 等到 `ready` 后才调用，不会看到“门文件存在但监听尚未 bind”的窗口。启动时删旧门发生在 bind 之前；正常退出在 `shutdown` 之后删门。
- **启动清理与退出清理都忽略删除错误。** 权限异常或强制杀死时门可能留下；辅助脚本的回退和下一次启动清理各兜一层，不会把“门连不上”当成用户请求被接受。
- **辅助脚本的回退不会掩盖 untrusted 接受。** 它只在连接门失败时回退；主套接字对 untrusted 的 actor 仍按原规则拒绝。它可能掩盖“受信主机的门坏了”这一类测试环境问题，但不会让不受信主机接受用户请求。
- **新增断言会在没有启动清理时失败。** 若只保留旧启动代码：受信主机 SIGTERM 退出后门文件仍在，`assert!(!door.exists())` 直接失败；手工写旧门再起不受信主机后，启动清理缺失，`assert!(!door.exists())` 也失败。这两条不依赖辅助脚本的回退。

### 跑过的命令与结果

- 格式化检查：0。
- 静态检查（测试主机包，全部目标，警告视为错误）：0。
- 测试主机包测试：**6 通过 / 0 失败 / 0 忽略**；包含 `trust_client_actor_flag_enables_declared_user` 和新增的两条断言。
- 没有跑端到端套件，没有起虚拟机，没有操作桌面。

### 旧的关闭门反证

在 `/tmp` 下建临时目录：

- 放一个已 bind 后关闭的 `user-door.sock`，文件在、无人监听；
- 另开一个监听主套接字；
- 用辅助脚本以 `actor=user` 发 `env.takeover`。

结果：辅助脚本返回 `{"ok": true, "result": {"owner": "agent"}}`；主套接字收到完整请求，内容含 `"actor": "user"`。**回退路径成立**，请求确实落到主套接字。

若没有启动清理：受信主机退出后的门文件仍在，新增断言的第一条就失败；手工旧门再起不受信主机时，第二条也失败。结论不依赖这个反证才成立。

### 结论

**可以提交。** 三处改动补齐了启动与退出两端的清理，辅助脚本只做连接失败回退，不改变受信判定；因果链与被测行为一致，新增断言能抓住旧行为。

**没有必须改。建议**：门被强制杀死（SIGKILL）时仍可能留下文件，下一次启动清理与脚本回退已覆盖；若以后要求更严，可在启动时只删“非当前进程持有”的门，或让脚本区分“门拒绝连接”和“门根本不是套接字”。

