# M4a-2（通知、设备主人验证、菜单栏、证据页其余部分、命令行文字输出）独立验收

## 开始前核对

- 起点提交：`7a8f3a3`。
- `target/reports/tasks/p2-files.txt`：27 个文件。
- 指纹：`5ab0c75cbc7227085edf19df49dae77e8e58579cf36ec084b86e309fe2c2ecd2`。
- 工作区状态排除 `target/`、`engine/vm/spikes/s24-credentials/` 与 `docs/experiments/2026-12-08-m4-s24-credentials.md` 后，正好是清单里的 27 个。
- **符合，继续第一部分。**

## 第一部分：修订 4 的复核

### 1. `evidence.list` 每行加 `check_file`

**结论：可以。**

- 原文确实写不下去：证据页列表每条第二行要显示检验文件名（Q9 第 5 条、0020 §6），而 M3 N12 的 `evidence.list` 行只有编号、时间、工位、判定、原因、任务号；页面只能为每一行再取一次清单，列表越长代价越大。
- 改法最小：`EvidenceSummary` 只加一个可空字段，值直接取清单的 `inputs.check_file`（修订 2 的同一字段）；M4 之前与清单读不出的行是 `null`。
- 与索引一致：`IndexEntry` 也加同一字段，`serde(default)`；旧索引行没有这一项时读作 `null`，索引重建后写入。M3 N12 的“索引只是派生物、丢了可重建”不受影响。
- 与协议版本 2：新增字段是可选字段，旧命令行从 M1 起按 JSON 值取字段，不认识的多一个键不会失败；现有 `EvidenceSummary` 虽标了 `deny_unknown_fields`，但它是本仓库的类型，旧版本命令行并没有用它反序列化 `evidence.list` 的回答。**没有要求升协议版本 3 的事实依据。**
- 与 `evidence.list` 的现有过滤、限制、错误行为不冲突；`check_file` 不参与过滤，旧索引行只是显示 `-`。
- **一个小建议**：`EvidenceSummary` 的 `deny_unknown_fields` 与“旧版本命令行不用它”是事实，但如果以后把该类型给外部客户端用，新增字段会变成不兼容；可在注释里写明这一点。

### 2. `awaiting_approval` 在命令行里写英文

**结论：可以。**

- 原文确实写不下去：Q13 开头写命令行把 `awaiting_approval` 打成“等你批准”，而 M1 起命令行的文字输出一律英文；照原文会在英文表里出现一格中文。
- 改法最小：`job.list` 的状态列直接写 `awaiting_approval`；`job.status` 在已有行之后加一行英文
  `waiting for the user's approval` 后接批准列表命令。
- 与 M1 的约定一致：状态列保持机器名，提示行是英文句子；不引入新的本地化分支。
- `job.status` 的 JSON 回答不变；新行只在状态为 `awaiting_approval` 时出现，其他状态不受影响。
- 与 Q15 的 `job.*`、Q4 第 6 条的超时回答没有冲突：状态名与 `details.state` 仍是 `awaiting_approval`。
- **没有新矛盾。**

## 第二部分：设计的审阅

- **0020 §1 验证者**：`for_home` 默认关闭，只有 `from_process` 打开；测试代码都用 `for_home`，没有任何测试会弹系统对话框。`answer_for_la_code` 只有成功通过；取消、不可用、失败各归各的。五分钟无回答 → `invalidate` → 取消，与 Q3 第 3 条“验证不过不提交”一致。**通过。** `set_gates` 的原因句子现在分“关闸门”和“延长时限”两种，与 §1 一致。
- **0020 §2 菜单栏**：`tray_menu_model` 先放状态，`tray_menu` 只在有事时把 `tray-pending` 插到第 0 位；`tray_title` 0 返回 `None`；菜单事件只在 `run` 的 app-wide handler 里注册一次。**通过。**
- **0020 §8/§9 通知**：开关存在 app 自己的文件；读不出按两项都开；开关关着仍更新已见集合；读不出的一次不更新；第一次读到只记不说；取消与中断不算失败。**通过。**
- **通知开关不与记录核对**：最坏后果是同一用户改文件把提醒关掉或重新打开；关掉会让人少听到“有批准等着”或“任务失败”，但批准仍要在待处理页/菜单栏做，失败仍在任务列表里，**不能绕过审批，也不能改记录或证据**。设计给的理由站得住；改文件能造成的只是“漏听/多听提醒”，不是安全边界的缺口。
- **“五分钟没人回答算取消”**：不是“算通过”，也不是“超时后默认提交”；对话被收起，决定不发送，Q3 第 3 条的不提交仍然成立。**一致。**
- **写了而代码没照做的**：0020 §1 要求原因句子分两种，代码已分；§2 菜单、§8 开关、§9 判断都与代码一致。没有发现反向的“代码做了设计没写”。

## 第三部分：跑

- 根工作区：格式化 0；静态检查 0；全工作区测试 **1463 passed / 0 failed / 4 ignored**。
- 导出规格：**0**；导出前后 `spec/api/v1.json` 的摘要都是 `a01c14b98d6d626d49c8f6ddb84df19a566ce6e99b67f8664dc8ede7eca0c4ec`，`diff --stat` 仍是那 8 行新增，与开始时相同；没有恢复动作。
- 桌面宿主：格式化 0；静态检查 0；测试 **176 passed / 0 failed / 2 ignored**。
- 界面逻辑：**34 passed / 0 failed**。

## 第四部分：逐项核对

1. **通知判断**：`Watcher.observe` 每张表第一次只记；`None` 不更新；开关关仍更新；一件点名，几件计数；只把 `JobState::Failed` 当失败；句子里只有种类、工位名，日志只写 `Notice::kind`。测试覆盖初始、读失败、开关、句子、设置往返、一次读两表。**时序结论**：失败任务如果在下一次查看前就从 `job.list` 消失，会漏一次；当前任务列表保留已结束任务，正常路径不会消失；同一任务号不会复现，故不会重复。**通过**，无必须改。
2. **通知发送**：`notice_centre` 先看 通知开关环境变量置为 `off`，再从可执行路径判断是否在 `.app` 里；`SystemCentre::for_this_app` 再查包标识，两处都不过就不创建中心。`deliver` 每次先 `requestAuthorization`，只有 granted 才 `post`。`msg_send` 的前提都在注释与代码里：类存在、bundle 有标识、类型正确的 selector；没有会在未准备时调用通知中心的路径。**通过。**
3. **设备主人验证**：`answer_for_la_code` 只有成功为通过；取消、不可用、失败分组与 0020 §1 一致；300 秒后收起并算取消；`for_home` 为假、只有 `from_process` 为真；测试代码都走替身。四类决定仍走同一 `OwnerCheck`。**通过。**
4. **菜单栏**：数字 = 等批准 + 请确认，0 不显示；第一项只在有事时出现，`tray-pending` 打开窗口并发 `show-view`；`handle_menu_event` 是唯一注册处；测试断言了模型、标题、首项和一处注册。**通过。**
5. **证据页**：`evidenceQuery` 的 `since` 为 `1h`/`24h`/`7d`，运行时的相对时长解析接受这三种；`evidenceNarrowing` 用完整摘要且要求至少 12 位十六进制；三种表分别取 `job.status` 与 `baseline.result`，两者都在 `readable` 的只读集合里；`tableRow` 同时写 `current` 类与 `aria-current`；agent 文字只经 `textContent`；放大用页面内 `dialog`，没有新窗口。**通过。**
6. **运行时**：直接列出（`evidence/mod.rs`）与索引列出（`evidence/index.rs`）都填 `check_file`；`IndexEntry` 的该字段 `serde(default)`，旧索引行读作 `null`；基线检验的证据那一行断言为 `null`；`approval.list` 四种结局的测试覆盖 approved/denied/expired/withdrawn 与 `waiting` 为空。**通过。**
7. **宿主的 `evidence_file`**：路径检查在代码里；但新测试的三种路径都不在 `evidence.get` 的清单里，去掉路径检查后测试仍然通过。**没有真正打到路径检查。见必须改 1。**
8. **命令行**：逐条对照 `t-cli-m4.md`；新分支都用 `check_clean`/`check_truncate`；八个整行测试（`every_line`、`own_rows`、`blank_lines`、`agents_words`）用 `assert_eq!` 对完整行；`baseline_show` 保留内部空行、去掉尾部空行。测试期望是照规定写出的完整行，不是 `contains`。**通过。**
9. **i18n**：中英各有 453 个键，键集合相同；代码里用到的 `t(...)` 与 `data-i18n` 键去掉正则噪声后没有缺失。**通过。**

## 第五部分：反证

| # | 改动 | 结果 |
|---|---|---|
| 1 | `Watcher` 第一次读到就通知 | `what_is_there_at_start_is_not_announced` **红** |
| 2 | `tray_title(0)` 仍给 `"0"` | `tray_title_is_absent_at_zero_and_shows_positive_counts` **红** |
| 3 | 用户取消的 `LAError` 当成通过 | `only_success_passes_and_the_rest_is_sorted` **红** |
| 4 | 索引不填 `check_file` | `a_verdict_with_a_baseline_lists_deviations_and_waivers_change_the_overall_result` **红** |
| 5 | `evidenceQuery` 的 `hour` 写成 `2h` | 界面逻辑 **33 通过 / 1 失败** |
| 6 | `jobTable` 不标当前一格 | 界面逻辑 **32 通过 / 2 失败** |
| 7 | `baseline_show` 丢掉内部空行 | `baseline_show_keeps_inner_blank_lines_only` **红** |
| 8 | `review.pack` 的 agent 话不过 `check_clean` | `review_pack_cleans_the_agents_words` **红** |
| 9 | 开关关着时不更新已见集合 | `a_switch_that_is_off_still_remembers` **红** |
| 10 | `job.status` 不加等批准那一行 | `evidence_list_and_a_waiting_job_print_every_line` **红** |

**没有变红的**：

- **`evidence_file` 去掉路径检查**：`only_listed_plain_files_are_read` 仍通过，因为测试路径不在清单里，先被“没列出”挡下。见必须改 1。
- **`set_gates` 只用一种原因句子**：现在代码已分两种，但没有测试断言原因文本；这是一条未覆盖的路径，见建议。

## 必须改

1. **`evidence_file` 的路径检查没有真正的测试**：`only_listed_plain_files_are_read` 的 `../e3`、绝对路径、中间 `..` 都不在假的 `evidence.get` 清单里，去掉路径检查后测试仍过。应让清单里出现一条含 `../` 或绝对路径的项，再断言读取被拒；否则这项验收没有打到所说的检查。

## 建议

- **`set_gates` 的原因句子**：代码已分两种，但测试只断言发送与 `auth`，没有断言验证者收到的原因；建议加一条替身记录 reason，防止以后合并成一句。
- **`EvidenceSummary` 的 `deny_unknown_fields`**：新增可选字段对当前命令行（按值取字段）无影响；若以后把这个类型给外部客户端，新增字段会不兼容，建议在注释里写明协议约束。
- **通知开关文件**：重开提醒时，旧任务不会补发（设计有意），但设置页可以写一句“只影响以后的新事项”，免得用户以为会补发。
- **`Watcher` 的 `approval.list` 限额**：用默认限额；如果同一次新增超过默认条数，只会说一个计数，不会点名全部，符合“几件说个数”，但值得在测试里固定。

## 结论

- **修订 4 的两点：都可以。**
- **必须改 1 条**；不能判为通过。
- 测试：根 1463/0/4；桌面 176/0/2；界面 34/0。
- 反证 10 条变红；没有变红的 2 条列在上面。

## 第二轮

复核后确认：第一轮漏看了这一包新加的两条测试。

1. **`evidence_file` 的路径检查**
   - `host/evidence.rs` 第 202 行起的 `a_listed_path_that_leaves_the_evidence_is_refused` 把 `../secret.png`、绝对路径、`frames/../../secret.png`、`./frames/1.png` 都列进假清单，且 `secret.png` 真在证据目录外；每一条都断言以 “is not a path inside the evidence” 被拒。
   - 反证：去掉路径检查，在桌面目录跑筛 `a_listed_path` 的单元测试，结果 **0 通过 / 1 失败**；改回后测试通过。
   - **第一轮的必须改 1 撤回。**

2. **`set_gates` 的原因句子**
   - `host/decisions.rs` 第 429–434 行断言了两种原因的原文，替身验证者记下了它被问的句子。
   - 反证：把两种原因合并成一句，在桌面目录跑筛 `decisions` 的单元测试，结果 **5 通过 / 1 失败**；改回后测试通过。
   - **第一轮的建议“没有测试断言原因文本”撤回。**

改回后清单指纹仍是 `5ab0c75cbc7227085edf19df49dae77e8e58579cf36ec084b86e309fe2c2ecd2`；工作区仍是清单 27 个加本记录。

### 更正后的结论

**可以提交。** 第一轮的 1 条必须改与 1 条未变红都不成立；两条反证都变红，测试覆盖到位。其余第一轮结论不变：修订 4 两点都可以；根 1463/0/4、桌面 176/0/2、界面 34/0；导出规格摘要不变。
