# M2-10“节点与来源”独立验收

对象：工作区里未提交的 M2-10 改动，以及 `docs/plan/M2-contract.md` 的修订 3。只读验收；临时测试与改坏试验都在 `/tmp` 或临时文件里做，已删除；没有起虚拟机、没有跑真机套件。

## A. L12 逐条

| 条目 | 实现在哪 | 哪个测试盖住 | 结论 |
|---|---|---|---|
| 里程碑与 `manual`/`milestone`/`auto` | `nodes.rs:31-59`；`supervisor/mod.rs:2546-2695`；`temporary_checkpoint` 用 `Auto`（`:1248-1258`） | `a_stage_makes_a_milestone_and_the_listing_says_so`；`a_checkpoint_from_before_m2_reads_as_manual`；`checkpoint_with` 的临时检查点 | **做到**；`auto` 的正式 `verify.run` 来源要等 M2-5。 |
| 环节名规则 | `checkpoint_with` 调 `is_env_name`（`:2552-2556`）；API 参数也带正则 | `a_stage_name_follows_the_workspace_name_rule` | **做到**。 |
| 仓库提交号：宿主读文件，不在宿主执行版本控制命令 | `nodes/repo.rs:54-260`；`supervisor/mod.rs:997-1028` | `the_commit_is_read_from_the_shared_directory_and_changes_are_asked_inside`；`nodes::repo` 的单元测试 | **做到**（细节与攻击见 B）。 |
| 未提交改动：在工位里问，停止时不问 | `supervisor/mod.rs:1011-1027`；`REPO_DIRTY_SCRIPT`（`:221`） | `the_commit...`；停止/无仓库/超时/有改动/干净五段 | **做到**；真实远端执行需要真机确认（见 B3）。 |
| 恢复的回执 | `restore` 的 `repo_commit/repo_dirty/note`（`:2935-2958`）；`RESTORE_REPO_NOTE` | `restore_reports_the_recorded_commit_and_says_the_repository_did_not_move` | **做到**。 |
| `env.up --from` 必须给名字 | `resolve_up_from`（`:1614-1619`） | `up_from_reports_the_first_problem_in_the_contract_order` | **做到**。 |
| 永远新建、名字占用拒绝 | `resolve_up_from`（`:1625-1636`）；`up` 分支（`:1382-1395`） | 同前；`a_workspace_that_is_an_origin...` 的名字占用 | **做到**。 |
| 其余参数取来源/显式覆盖 | `resolve_up_from`（`:1662-1691`） | `up_from_clones...takes_the_source_configuration`；`a_source_without_a_repository...` | **做到**；来源无仓库、显式仓库有测试。 |
| 来源运行/停止/归档都可作来源 | `resolve_up_from` 只查记录和检查点盘，不查来源状态 | **没有** stopped/archived 来源的测试；运行中来源由主测试覆盖 | **代码允许**；**测试缺 stopped/archived**。 |
| 错误先后：参数→名字→来源→预算 | `resolve_up_from` 顺序；`up` 预算（`:1396-1415`） | `up_from_reports_the_first_problem_in_the_contract_order` | **做到**。 |
| 删除/归档 | `rm`（`:820-881`）；`remove_live_files`（`:3143-3170`） | `a_workspace_that_is_an_origin...`；`evidence_keeps...`；`an_archived_workspace_survives...` | **做到**；见 C 的读证据失败路径。 |
| 归档时留下记录/控制权/全部检查点，删活盘/状态/密钥/日志/交换目录 | `ARCHIVE_KEEPS`（`:3143-3146`）；测试列目录 | `a_workspace_that_is_an_origin...` | **做到**；`kept_checkpoints` 数字顺序有测试。 |
| 已归档工位的读/写反应 | `resolve` 允许归档；`resolve_for_operation` 拒绝（`:462-494`）；`env.rm` 用 `resolve_existing`；`env.finish` 过滤归档（`:1039`） | 归档测试逐个试了 checkpoint/restore/reset/down/exec/takeover/up（`:661-684`），status/checkpoints/tree/list/finish/restart 也有 | **大部分覆盖**；**没有** `env.run`、`env.inspect`、`env.diff`、`env.handback`、`job.*`、App 退出停机的归档测试。`env.run`/`diff` 走 `resolve_for_operation`，`handback` 同 takeover，`inspect` 用 `resolve` 后 `ready_access`（预期 NOT_READY）；代码方向对，测试缺。 |
| 回收 | `gc` 的 `skipped`（`:575-612`）；正式检查点不删 | `checkpoints_that_are_referred_to_are_listed_as_kept_with_the_reason`；`env.rm` 测试 | **做到**；`gc` 没有删除正式检查点的路径，保留项只是列出。 |
| `env.tree` | `nodes/tree.rs`；`summary` 的 `last_milestone` | `tree` 单元测试；`nodes_acceptance` 的 `an_archived...`/tree 部分；CLI tree 10 项 | **做到**；父节点缺失时挂 origin/根，是“还在的最近祖先”的可实现解释；缺专门的测试。 |
| `summary` | `nodes/summary.rs`；`summary_input` | 单元测试；`summary_is_short_plain_text...` | **做到**；第四部分按修订 3 等 M2-5，恒为“没有不是 pass 的”；**40 行截断缺测试**。 |
| L12 末尾类型表 7 行 | `env.rs`/`mod.rs`/`nodes.rs`；`EnvState::Archived`、`EnvRmResult`、`EnvUpParams.from`、`EnvCheckpointResult` 等 | 类型测试与 nodes_acceptance | **做到**。 |
| L5 方法表/错误表 | registry 只新增 `env.tree`/`summary`；`env.up --from` 错误表 | registry 测试；up_from 测试 | **做到**；其余 M2 方法未注册是 M2 的后续包，不是 M2-10 的违约。 |

**A 的额外发现：** 归档测试逐个方法只覆盖了一部分。`env.inspect` 没有测试，`env.run`/`env.diff`/`env.handback` 没有测试；代码看起来会拒绝，但“有没有漏掉的入口”至少还有这几处没有证据。

## B. 宿主执行版本控制命令与读文件

### B1 产品路径

在 `crates/` 与 `apps/desktop/src-tauri/src` 里搜索产品代码启动版本控制进程的调用，没有发现。`LocalExecutor` 的 `capture` 只是测/测试宿主路径（`crates/sysemble-runtime/tests/support/mod.rs`、`crates/sysemble-testhost`），不是产品运行时；它的 `capture` 返回错误，不做事。

### B2 `nodes/repo.rs` 逐句与攻击

**逐句：**

- 只认共享目录下直接的 `.git` 目录；`.git` 文件/符号链接/子目录来源 -> 空（`repo.rs:70-73`、`:143-158`；测试 “`.git` 为文件或链接”的用例）。
- 从 `.git` 起每级 `openat` 带不跟随符号链接（`open_dir_at`、`read_small`）；测试 `links_are_never_followed`。
- 只读普通文件，`O_NONBLOCK`，FIFO/设备不阻塞（`read_small`）；测试 `a_fifo_in_place...`。
- `HEAD`/引用 4 KiB，`packed-refs` 16 MiB；超出为空；测试 `oversized_files_are_not_read`。
- 整个读取在另一个线程，2 秒（`:54-67`）；线程超时返回空。
- `HEAD`/引用必须一行，允许一个换行/回车；引用名 `refs/` 开头、无空段/`.`/`..`/空白/反斜杠/控制字符、≤1024；测试覆盖。
- 松散引用优先；松散引用存在但无效不回落；`packed-refs` 跳过 `#`/`^`，行尾回车去掉；测试覆盖。
- 提交号必须 40/64 位小写十六进制（API 的 `is_commit_id`）；测试。
- 新仓库没有提交 -> 空；测试 `missing_things...` 的 `.git` 无 HEAD，另有测试。

**临时攻击测试（已删除）：**

我在 `/tmp` 建假仓库，用临时测试调用 `read_commit`：

- `HEAD` 符号链接 -> 空（已有测试）。
- 松散引用符号链接 -> 空（已有测试）。
- `refs/heads` 目录符号链接 -> 空（已有测试）。
- `packed-refs` 符号链接 -> 空（已有测试）。
- `HEAD` 是 FIFO / 松散引用 FIFO / `packed-refs` FIFO -> 空，且 2 秒内返回（已有测试）。
- 文件超过 4 KiB/16 MiB -> 空（已有测试）。
- 目录冒充文件 -> 空（`read_small` 只接受普通文件；没有单独测试）。
- 超长/带 NUL/换行的引用名 -> 空（引用名规则；没有单独测试）。
- **硬链接**：
  - 在 `.git/HEAD` 放一个指向共享目录外普通文件的硬链接：`read_commit` **读到了外面的 40 位串**。临时测试输出 `hardlink result: Some("aaaa…")`。
  - 在 `.git/refs/heads/main` 放一个指向外面文件的硬链接：`read_commit` 也读到了。
  - 硬链接到 FIFO：`read_commit` 返回空，不阻塞。
  - 说明：**普通用户从工位里没有路径创建指向宿主 `/work` 之外的硬链接；但如果这样的硬链接已经存在（宿主进程、同一文件系统的其他用户），读者无法区分，会把外面的 40 位内容当成提交号。** 这不是“符号链接跟随”，因为硬链接本来就是普通文件；契约只说“不跟随符号链接”，没有说“拒绝 link count > 1”。
- **读的过程中文件被换掉**：`read_small` 打开后持有文件描述符，换名不影响已打开的文件；没有测试，但代码路径是 fd-based，方向对。

**结论：** 除硬链接外，上一轮列的路径/符号链接/FIFO/大文件/引用名/解析都挡住了；硬链接是新的、可复现的洞，而且契约当前文字没有覆盖。

### B3 工位里的脚本

- `REPO_DIRTY_SCRIPT`（`supervisor/mod.rs:221`）与契约两行逐字一致；测试 `the_commit...` 断言常量相等。
- `capture` 用 `remote_command` 把脚本作为 POSIX 外壳 `-c` 的一个 argv 元素传过去；`wrapper::shell_quote` 把单引号、换行、`*` 都包在一个单引号参数里（`wrapper.rs:70-98`）。本地用同样的 quoting 跑过替换 `/work` 的脚本；单引号 `safe.directory=*` 没有被展开。
- `capture` 只返回标准输出（`CapturedOutput` 没有 stderr），与修订 3“只看标准输出”一致。
- 退出码非 0（含 97）或超时 -> `repo_point` 的 `dirty` 为空（`supervisor/mod.rs:1011-1027`）；工位没在运行 -> 不调用（同段）；测试覆盖。
- **未做真机**：远端 POSIX 外壳 `-c` 的引号与脚本行为没有在真实工位里跑；读代码与本地 quoting 判断是对的，但**需要真机确认**。

## C. 会不会丢东西

**找到一条真实的数据丢失路径：**

- `nodes/evidence.rs:54-67` 的 `read_links` 用 `if let Ok(entries) = fs::read_dir(evidence_dir)`；**证据目录不可读（权限/IO 错误）时直接返回空**，`unreadable` 为空。`rm` 随后 `references_unknown = !unreadable.is_empty()`（`supervisor/mod.rs:824-830`）为 false；一台有检查点、但其实被证据引用的工位会被 `RmPlan::Remove` **整体删掉**。
- 同样，`entries.flatten()` 吞掉单个目录项的读错误；该证据目录的清单没有进入 `unreadable`，也可能被当成“没有引用”。
- 契约修订 3 第 2 行说“证据目录里只要有一份清单读不了就归档”，但“目录本身读不了/目录项读不了”不是“清单读不了”，代码没有覆盖。**必须补**：`read_dir` 失败、目录项错误都应进入 `unreadable`，或至少让 `rm` 对所有检查点按“未知引用”归档。
- `read_one` 对 manifest 的读取错误、大小/ID/JSON 错误都会进入 `unreadable`；这部分测试覆盖（`evidence_keeps...` 的 e2）。

**没有发现的其他路径：**

- `rm` 先 `stop_workspace`，再算 plan；Archive 先写 `archived` 记录，再删活文件；中途失败留 archived + 残留，下一次 `rm` 可重试；不会先删检查点。测试覆盖目录内容和重复 `rm`。
- `remove_live_files` 用 `symlink_metadata`，链接按链接删，不跟目录链接；测试覆盖留下 `workspace.json/ownership.json/checkpoints`。
- `gc` 不删除正式检查点；`ARCHIVE_KEEPS` 保留 checkpoints；`gc` 只把保留项列进 `skipped`。没有发现 `gc` 删检查点的路径。
- 同时两个同名 `--from`：`resolve_up_from` 在 `pending_ups`/records 上查占用，`up` 再 `try_exclusive`；一个应 `INVALID_ARGUMENT`/`BUSY`，不会两个都新建。没有并发测试。
- 一边 `--from dev:c1` 克隆、一边 `env.rm dev`：`clone_origin_disk` 持有来源的共享保留，`rm` 要独占；没有测试，但锁的顺序是对的。
- 一边 `env.rm`、一边打点：`rm` 独占，checkpoint 等 3 秒后 BUSY；不会同时。没有测试。
- 来源正忙：`clone_origin_disk` 取共享保留失败 -> up 失败，不落半截盘；没有测试。
- `env.finish` 不碰归档（`:1039`）；归档重启保持 archived（测试）。
- App 退出停机的归档路径没有测试；`host/quit` 的 `active_state` 已把 archived 排除，代码方向对。

**结论：C 的必须项是证据目录读失败；其余路径没有看到丢检查点/活盘的证据，但并发与“来源忙”没有测试。**

## D. 有没有动不该动的

- **旧 `workspace.json`**：`origin` 是 `#[serde(default)]`；`load_workspaces` 缺失时填 `None`（`record.rs:80-86`、`:3239`）；旧记录能读。**没有旧 workspace.json 的测试**，只有旧 `meta.json` 的测试；建议补一条。
- **旧 `meta.json`**：`kind` 默认 `Manual`、`repo` 默认 `UNKNOWN`、`oplog_seq` 可选；`a_checkpoint_from_before_m2_reads_as_manual` 覆盖。**做到**。
- **`acceptance_runtime.rs` 名单**：加 `env.tree`/`summary`，与注册表新增一致；**正当**。
- **`registry.rs` 方法数 26→28、只读名单加两项**：M2 只注册了这两个方法；**正当**，其余 M2 方法未注册不违反 M2-10。
- **`registry_cli.rs` 样例**：`left_out_of_samples` 只排除 `env.up --from`，并另加 `up_from_parses...` 测试；**正当，不是放松**。
- **`gc/mod.rs` 一个用例改 `stale_socket`**：测试专用，避免另一测试 fork 继承监听；**正当**。
- **`exec/local.rs` 按工位记“工具已送达”**：这是测试替身（`LocalExecutor` 只在测试/测试宿主用），让同一测试里的多工位不互相串；**正当**，不是产品行为。
- **注册表只新增 `env.tree`/`summary`**：与“方法随处理函数注册”一致；M2 其余方法尚未实现，不构成 M2-10 的违约；但 M2 整体不能按“方法表全已注册”验收。

## E. 测试反证

临时改产品代码、跑测试、原样改回（8 条）：

| 改了什么 | 哪个测试失败 |
|---|---|
| `ARCHIVE_KEEPS` 去掉 `checkpoints`（归档时也删检查点） | `a_workspace_that_is_an_origin...` 失败（目录内容/检查点） |
| `resolve_up_from` 的 `if taken` 改成 `if false && taken`（不拒绝被占名字） | `up_from_reports_the_first_problem...` 失败 |
| `read_small` 去掉 `O_NOFOLLOW`（跟随符号链接） | `nodes::repo::tests::links_are_never_followed` 失败 |
| `summary_text` 的 `truncate(SUMMARY_MAX_LINES)` 改成 +1 | **没有测试失败**；`it_never_exceeds_forty_lines` 的输入实际不到 41 行，**缺测试** |
| `TREE_FRONTIER_DEPTH` 改成 4 | CLI `only_the_frontier...` 失败 |
| `REPO_DIRTY_SCRIPT` 去掉 `--untracked-files=normal` | `the_commit...` 断言常量失败 |
| `resolve_for_operation` 不再 `refuse_archived`（归档可打点） | `a_workspace_that_is_an_origin...` 的 NOT_READY 循环失败 |
| `gc::plan_kept_checkpoints` 直接 return（不列保留） | `checkpoints_that_are_referred...` 失败 |

**缺测试：**

- Summary 超过 40 行的截断：现有测试没有真正让内容超过 40 行；**必须补**。
- `tree` 的“父节点缺失时挂到最近还在的祖先”：**没有专门测试**；读代码是挂 origin/根，父节点记录本身已不在时这是唯一已知的祖先，方向对。
- `repo` 硬链接指向共享目录外：**没有测试**；临时测试显示会读。
- `rm` 证据目录读失败（权限/目录项错误）：**没有测试**；代码也没进 `unreadable`（C）。
- `env.up --from` 来源 stopped/archived、来源正忙、两个同名并发、与 `rm` 并发：**没有测试**。
- 归档工位的 `env.run`、`env.inspect`、`env.diff`、`env.handback`、`job.*`、App 退出停机：**没有测试**。
- 旧 `workspace.json`（没有 `origin`）：没有测试。
- `env.tree`/summary 的真实 CLI `--json` 输出：CLI tree 有单测，但完整 socket→CLI 的 JSON 路径没有专门测试。

## F. 修订 3

| 行 | 与代码/测试对照 | 结论 |
|---|---|---|
| 1 只看标准输出 | `capture` 只返回 stdout；测试覆盖；脚本常量逐字一致 | **一致**。 |
| 2 证据清单读不了 -> 归档 | `read_one` 的 manifest 错误进 `unreadable`；`rm_plan` 用它；测试 e2。**但 `read_dir`/目录项错误没有进 `unreadable`** | **部分一致**；目录读失败时会删除，见 C。 |
| 3 归档留/删、`kept_checkpoints` 顺序、`gc` 的 `skipped`、`env.finish` 不碰归档 | `ARCHIVE_KEEPS`；`checkpoint_order`；`gc::plan.skip`；`finish` 过滤归档；测试覆盖大部分 | **一致**；`gc` 保留项测试有，`archive` 目录测试有。 |
| 4 `env.tree` 细节 | 编号、`workspaces`、范围、当前、排序、文字 frontier 都有；循环在最小 id 断开有测试；父节点缺失时挂 origin/根（`tree.rs:77-82`） | **一致**；父节点记录不在时，origin/根就是还能知道的最近祖先；缺专门测试。 |
| 5 `summary` 细节 | 四部分、份额、行宽、最近里程碑都有；第四部分按修订 3 等 M2-5，代码 `summary()` 恒 None | **一致**；第四部分是有意的占位。 |

- **“没有改的”**：方法名、参数、L12 类型表、验收 14 条未变；**属实**。`env.up` 错误表新增 `NOT_READY` 是 L12 已归档规则所需，不算改 14 条。
- **修订 3 有没有悄悄改修订 1/2**：没有看到改变已写结果；第 1 行是消除“输出”歧义，第 2 行是原文没考虑的新情况，已明说。第 4 行与代码一致（父节点缺失时能知道的最近祖先就是 origin/根）。
- **代码里从外面看得见、契约没写的行为**：
  - `read_links` 目录读失败被当成“没有引用”（契约要求清单读不了归档，但只覆盖 manifest）。
  - `env.inspect` 对归档工位走 `resolve` 后 `ready_access`，预期 NOT_READY；契约没逐方法列，但属于“其余”可接受。
  - `summary` 的 `last_not_pass` 在 M2-5 前恒空，修订 3 已说明。

## G. 命令行与桌面端

- **`cargo test -p sysemble-cli tree`：10 passed / 0 failed**；覆盖空树、frontier 深度、每分支独立 frontier、共享节点只画一次、省略计数、尾部总数、workspaces、损坏数据循环、自身为父。
- 文字输出的“分支/最近”定义与代码一致：从叶子数 depth，`... N earlier node(s) not drawn`，尾部 `drawn of total nodes drawn (the last N of each branch); --json lists all`；测试有数字对照。
- `format.rs` 已给 `env.checkpoint` 的 kind/stage/repo、`env.checkpoints` 的 kind/stage/repo、`env.restore` 的 repo 字段/说明、`env.rm` 的 archived/kept、`env.tree`、`summary`；`env.list` 的 archived 状态由通用 state 输出。**没有发现缺字段**。
- 桌面端四处只是承认 `archived`：`host/quit.rs` 不把归档算 active，`shell.rs` 不把归档算 live 并加了中英状态，`app.js` `isLive` 排除 archived，`i18n.js` 加文案。**没有改变其他行为**；相关单元测试（shell 状态表）通过。

## H. 名字

- 新增/改动的代码、测试、文档里没有模型或 AI 工具的名字，也没有厂商名。
- 有普通技术名词：版本控制命令/`HEAD`/`packed-refs`、容器/虚拟机、固定外壳脚本等。这些不是模型/AI/厂商；如果“工具名”按字面全部禁止，需要另做一次全局改名，但那会改变这份验收的可读性。

## 必须改才能提交

1. **`rm` 读证据目录失败**：`nodes/evidence.rs:54-67` 把 `read_dir` 失败/目录项错误当成空，`rm` 会删掉有检查点的工位；必须把这些情况计入 `unreadable`，或在 `rm` 里保守归档。C 的数据丢失路径。
2. **硬链接**：`nodes/repo.rs` 只拒绝符号链接；`.git/HEAD` 或引用是硬链接到共享目录外的普通文件时，`read_commit` 会读外面的 40/64 位内容。临时测试已复现。必须拒绝 link count >1 的普通文件，或在契约里明确“硬链接不在威胁模型内、只保证符号链接”。（若只按“工位进程不能创建外部硬链接”看，实际攻击面有限；但契约的“走不出 .git”目前不成立。）
3. **Summary 40 行截断缺测试**：改 `truncate` 没有测试失败；必须补一条真正超过 40 行的输入。
4. **缺关键测试**：`--from` 的 stopped/archived 来源、来源忙、两个同名并发、与 `rm` 并发；归档的 `env.run`/`env.inspect`/`env.diff`/`env.handback`/App 退出；旧 `workspace.json`。这些不是新功能，但直接对应契约的“每一句”和 C 的并发安全。

## 必须改才能让修订 3 生效

1. **第 2 行 `rm` 的“证据目录里清单读不了”只覆盖 manifest，不覆盖证据目录或目录项读失败**；应改成“证据目录或其中任何清单读不了”并让代码按未知处理。

## 建议

- `repo.rs` 的读取线程在 2 秒超时后仍留着；如果某个共享目录永久卡住，每次打点会多一个线程。建议记录/限制，或依赖文件系统恢复。
- `read_small` 遇到目录占位时回落 `packed-refs`；契约说“松散引用在就以它为准”，但目录不是文件，建议写明“不是普通文件就当不存在，再找 packed”。
- `summary` 的第四部分在 M2-5 接上时补测试；当前占位符合修订 3。
- `repo` 硬链接测试应成为常驻单元测试（不是临时测试）。
- `rm` 证据目录权限失败的测试需要能在测试里 chmod（当前测试框架可能有权限）；没有就至少用“目录不存在/是文件”替代。
- `env.finish`、App 退出停机的归档测试补上。
- `env.tree` 的父节点缺失（现有数据里只能挂 origin/根）构造一条测试。

## 总结论

**代码：改完下列几项再验收。** 必须改是 rm 的证据目录读失败、硬链接边界，以及 summary 40 行和关键并发/归档测试。

**修订 3：改完下列几项再复核。** 第 2 行 rm 的“清单读不了”需要扩到证据目录/目录项读失败；其余四行与代码基本一致。

## 还原证明

开始与结束的 16 位摘要都是：

```
701c28d045f66ee8
```

临时测试、临时改坏、临时文件都已删除；结束时的版本控制状态（`--short`）只比开始时多这个验收文件：

```
 M apps/desktop/src-tauri/src/host/quit.rs
 M apps/desktop/src-tauri/src/shell.rs
 M apps/desktop/ui/app.js
 M apps/desktop/ui/i18n.js
 M crates/sysemble-api/src/methods/env.rs
 M crates/sysemble-api/src/methods/mod.rs
 M crates/sysemble-api/src/registry.rs
 M crates/sysemble-cli/src/format.rs
 M crates/sysemble-cli/src/main.rs
 M crates/sysemble-cli/src/registry_cli.rs
 M crates/sysemble-runtime/src/exec/local.rs
 M crates/sysemble-runtime/src/exec/mod.rs
 M crates/sysemble-runtime/src/exec/ssh.rs
 M crates/sysemble-runtime/src/gc/mod.rs
 M crates/sysemble-runtime/src/jobs/mod.rs
 M crates/sysemble-runtime/src/lib.rs
 M crates/sysemble-runtime/src/oplog/mod.rs
 M crates/sysemble-runtime/src/server/dispatch.rs
 M crates/sysemble-runtime/src/supervisor/checkpoint.rs
 M crates/sysemble-runtime/src/supervisor/mod.rs
 M crates/sysemble-runtime/src/supervisor/record.rs
 M crates/sysemble-runtime/tests/acceptance_runtime.rs
 M crates/sysemble-runtime/tests/support/mod.rs
 M docs/plan/M2-contract.md
 M docs/plan/PROGRESS.md
 M spec/api/v1.json
?? crates/sysemble-api/src/methods/nodes.rs
?? crates/sysemble-cli/src/tree.rs
?? crates/sysemble-runtime/src/nodes/
?? crates/sysemble-runtime/tests/nodes_acceptance.rs
?? docs/acceptance/A-m2-10-nodes.md
```

## 第二轮

这一轮只核对上一轮的四项“必须改才能提交”、一项“必须改才能让修订 3 生效”，以及这些改动带来的新问题。开工与收尾的 16 位摘要都是 `5ad55ad7ae7c1372`。工作区里新增的 `docs/design/0008-target-driver.md` 与本轮无关，没有看。

### A. 六点逐项

**1. 证据目录列不出来：已改到位。**

- `nodes/evidence.rs:63-106`：目录不存在（`NotFound`）才当空；目录存在而列不出来、或列目录项出错，都调用 `mark_directory_unreadable`，用 `"."` 记入 `unreadable`；去重。目录不是目录（是一个文件）也走 `Err(_) -> mark`。
- 新增测试 `a_directory_that_cannot_be_listed_is_unknown_not_empty`（`:258-281`）先测“不是目录的文件”，再在权限允许的环境下测 000 目录；后者在能列目录的测试身份下会跳过断言，但“不是目录”那一半无条件成立。
- `rm` 仍用 `references_unknown = !unreadable.is_empty()`，所以 `"."` 会走归档。上一轮指出的删除路径已关闭。

**2. 硬链接：已改到位。**

- `nodes/repo.rs:199-215` 在打开后用 `metadata.nlink() != 1` 拒绝有第二个名字的普通文件；`HEAD`、松散引用、`packed-refs` 三处都走 `read_small`，所以三处都挡。
- 新增测试 `hard_linked_files_are_not_read`（`:395-418`）分别把外部文件硬链接成 HEAD、松散引用、`packed-refs`，三次都返回空；删掉第二个名字后又读到正常值。
- 契约 `docs/plan/M2-contract.md:402` 已写“有第二个名字的文件（硬链接，链接数大于 1）不读（修订 3）”。

**3. Summary 40 行：已改到位。**

- `nodes/summary.rs:221-229` 把截断拆成 `finish`，`lines.truncate(SUMMARY_MAX_LINES)` 仍在。
- 新增 `the_last_guard_cuts_at_forty_lines`（`:560-572`）直接喂 100 行，断言恰好 40 行、第 40 行是 `line 40`、无尾换行；少量行原样保留。

**4. 缺的测试：大部分补上，App 退出这一项不够。**

- `a_stopped_workspace_serves_as_a_source`（`nodes_acceptance.rs:568-596`）：停止的来源可克隆，且来源仍停止。
- `while_a_start_from_a_node_is_pending_the_name_is_taken_and_the_source_is_held`（`:599-637`）：同名第二个 `--from` 失败；待启动期间来源的 `env.rm`/`env.restore` 返回 `SYSEMBLE_BUSY`；启动完成后 `env.rm` 归档来源。
- `a_source_that_is_busy_refuses_to_be_a_source_for_now`（`:640-665`）：来源正被独占启动时 `--from` 返回 `SYSEMBLE_BUSY`。
- 归档用例的方法清单已加 `env.run`、`env.inspect`、`env.diff`、`env.handback`（`:762-790`），这些现在都返回 `SYSEMBLE_NOT_READY`。
- `supervisor/record.rs:338-372` 有两个测试：M1 记录没有 `origin` 时照常读、写回不凭空加字段；`origin` 与 `archived` 往返。
- “归档的工位作来源”确实由归档用例里的 `exp2` 覆盖（`:796`）。
- **App 退出时的停机没有被 `an_archived_workspace_survives_a_restart_as_archived` 覆盖。** 后者测的是运行时关闭、再启动后的恢复；`apps/desktop/src-tauri/src/host/quit.rs` 的 `active_state` 是另一个路径，目前没有 archived 的退出计划测试。代码把 `Archived` 排除在 active 之外，方向对，但“App 退出”这一条证据不足。

**5. 两处真问题：代码改到位，但带来两个新问题。**

- 来源占用：`supervisor/mod.rs:1430-1436` 在预算检查之后、`try_exclusive(name)` 之前拿来源的共享占用，并把 `source_hold` 移进 `env.up` 的 host job（`:1447-1454`）。`PendingUpGuard` 只管新名字，`source_hold` 管来源；两者都在闭包里，正常返回、失败、取消、panic 时闭包展开/析构会释放。
- 归档只读：`supervisor/mod.rs:2239-2245` 的 `ready_access` 开头先 `refuse_archived`；`env.inspect` 因此对归档工位返回 `SYSEMBLE_NOT_READY`，而不再返回“没在运行，请启动”。
- 非归档工位的 `ready_access` 只多了一次 `records` 查表和 `is_archived` 判断，之后仍走 `observe_helper`、状态和 host key 检查；没有改变非归档路径。

**6. 修订 3：八行表与新增正文都在，但“没有改的”这一段已经不属实。**

- L16 表现在 1–8 行（`docs/plan/M2-contract.md:584-594`）：第 2 行扩为“证据目录列不出来、或其中有清单读不了”，第 6 行硬链接，第 7 行来源占用与 `SYSEMBLE_BUSY`，第 8 行 `env.inspect` 对归档。
- L12 正文（`:402`、`:421`、`:425`、`:426`）与 L5 `env.up --from` 一行（`:166`）都同步了。
- 但 L16 末尾 `:595` 仍写“本次修订不改变任何一个已经写明的结果，只是把原来没有写的写上，外加第 2 行那一种原文没有考虑到的情况”。第 7 行（来源被占）和第 8 行（`env.inspect` 的结果从“没在运行”改成 `NOT_READY`）都不是“原来没有写的”能概括的：前者是新的并发行为，后者改变了一个已有只读方法的返回。这句必须改。
- 同样 `:582` 仍说“另有两处行为与原文的字面不完全一样”，现在表有 8 行，且第 7、8 行都是新增行为；这个“两处”也已过时。
- L5 错误表 `:166` 加了 `SYSEMBLE_BUSY`，注册表和 `spec/api/v1.json` 的 `env.up` 错误清单却**没有加**（下面 D）。

### B. “占着来源”的新问题

**1. 两次共享占用叠在一起，确实有 false BUSY。**

- `up` 在 `:1433-1435` 为来源拿第一次共享占用；`run_up` 走到 `clone_origin_disk` 时，`:1468` 又拿一次共享占用。共享上限是 8（`locks.rs:12-13`）。
- 如果来源已经有 7 个并发共享命令，`up` 的第一次占用把计数推到 8，`clone_origin_disk` 的第二次占用就是第 9 个，返回 `SYSEMBLE_BUSY`；来源并没有被独占，却拒绝了这次 `--from`。
- 我加了一个临时测试（已删除）：来源 `dev` 先持有 7 个共享占用，再请求 `--from dev:c1 --name exp`。结果是 job failed：
  `{"error":{"code":"SYSEMBLE_BUSY","message":"workspace `dev` has reached the parallel command limit of 8", ...}}`
  来源并不是被独占，按契约第 7 行它不应在“来源正被别的操作独占”这一条上失败。
- 外层占用已经覆盖了首次 `--from` 的整个启动过程，`clone_origin_disk` 对首次启动的第二次占用是多余的；它只在“不带 `--from` 的失败重试”里需要，因为那条路径没有外层占用。两种路径应区分。
- 这不是死锁，也不会删掉检查点；但它把“来源正忙”的范围扩大了，且没有测试。

**2. 释放路径：正常、失败、取消、panic、关闭。**

- 正常返回：闭包返回，`_source_hold` 析构；新工位启动完成后释放。测试 `while...` 覆盖了正常路径。
- job 失败：`run_up` 返回 `Err`，闭包返回，`_source_hold` 析构；没有专门的 `--from` + `up_test_fail_before_record` 测试。
- job 取消：`run_up` 在若干阶段检查 `job.cancelled()`；闭包最终返回，`_source_hold` 析构。但 `helper.wait_ready` 期间没有取消检查，最长可等 180 秒；这段时间来源仍被占着。没有测试。
- panic：`up_test_panic_before_record` 只测了非 `--from`；`--from` 时 `_source_hold` 在闭包展开时也会析构，方向对，但没有测试。
- 运行时关闭：`RuntimeHandle::shutdown` 不 join host job 线程（`server/mod.rs:395-426`），关闭可能在启动 job 未结束时返回；source hold 会留在旧线程里直到它结束。若进程随即退出，没有外部影响；若同一进程里另有旧 supervisor 的线程，锁对象仍被闭包持有，但新运行时是新的锁表。没有测试，也没有看到跨运行时的残留。
- 两个请求互相等待：占用是 `try_shared`/`try_exclusive`，失败即返回 BUSY，不排队等待；交叉 `--from` 的两个请求不会互等，最多各自 BUSY。没有测试，但没有等待路径。

**3. 来源就是要新建的那台（名字相同）。**

- `--from dev:c1 --name dev` 在 `resolve_up_from` 的 `taken` 检查就返回 `SYSEMBLE_INVALID_ARGUMENT`（`:1633-1644`），因为来源记录已经占着这个名字；不会出现“自己等自己的共享占用”。
- 如果来源在检查后被删掉、名字空出来，但新名字仍等于来源名，`source_hold` 会在同一个名字上先拿共享，再 `try_exclusive` 该名字，后者失败并返回 BUSY；没有死锁，也没有半截盘。没有测试。
- **结论：self 名字不会互相等待，最终是 INVALID_ARGUMENT 或 BUSY，不是挂住。**

**4. `clone_origin_disk` 的第二次占用。**

见上：首次 `--from` 是“外层 + 内层”两次；重试（不带 `--from`、记录已有 `origin`）只有内层一次。两次叠加的唯一实际后果是共享上限提前一格，7 个共享命令时产生 false BUSY。必须去掉首次路径的重复占用，或让 `clone_origin_disk` 知道外层已经持有。

### C. `ready_access` 与注册表

**1. 非归档工位没有被改变。**

`ready_access` 的归档检查只读 `records`，归档时返回 `SYSEMBLE_NOT_READY`；非归档继续 `observe_helper`、状态、host key 检查，错误码和顺序不变。`env.exec`/`env.run` 还先走 `resolve_for_operation`，归档在更早处就被拒；`ready_access` 的检查主要补 `env.inspect` 和竞态。

**2. 注册表里加 `NOT_READY` 的 10 个方法都有根据。**

- `env.inspect`：`resolve` 允许归档，`admit_shared` 后 `ready_access` 先拒绝；返回 `SYSEMBLE_NOT_READY`。
- `env.exec`、`env.run`、`env.checkpoint`、`env.restore`、`env.reset`、`env.diff`、`env.down`、`env.takeover`、`env.handback`：都走 `resolve_for_operation`/`set_owner`，归档返回 `SYSEMBLE_NOT_READY`。
- `env.up`（不带 `--from`）本来就有 `NOT_READY`；归档测试覆盖。
- 归档测试的方法循环（`nodes_acceptance.rs:762-790`）实际覆盖了 `env.checkpoint`、`restore`、`reset`、`down`、`exec`、`run`、`inspect`、`diff`、`takeover`、`handback`、`up`；全部通过。
- `env.rm` 没有加 `NOT_READY` 是对的：它要能再次调用，引用还在则归档不变，引用清空则整体删除。
- `env.finish` 没有加 `NOT_READY` 也是对的：它跳过归档，不报错、不列在 outcomes。
- `env.status`、`env.checkpoints`、`env.tree` 没有加，照常回答，符合 L12。
- `job.*` 没有加：它们不要求工位在运行，也没有归档分支；没有看到需要改的入口。

**3. 但 `env.up` 的错误清单漏了 `SYSEMBLE_BUSY`。**

- 契约 L5 的 `env.up --from` 行（`:166`）现在把 `SYSEMBLE_BUSY` 列为可能结果；L12 `:421` 也写了来源正忙返回 BUSY。
- `crates/sysemble-api/src/registry.rs:683-693` 的 `env.up` `errors` 中没有 `SysembleBusy`；`possible_errors` 只自动加 `NOT_READY` 和 `USER_IN_CONTROL`，不会补 BUSY。
- `spec/api/v1.json` 的 `env.up.errors` 也没有 `SYSEMBLE_BUSY`（实际导出为 Invalid/NotFound/Budget/HostUnsupported/GuestUnreachable/Integrity/Timeout/NotReady/Internal/UserInControl）。
- 实跑 `a_source_that_is_busy...` 已经证明 `env.up --from` 会返回 `SYSEMBLE_BUSY`。这是“契约/实际行为/接口清单”三处不一致。

### D. 修订 3 全文

| 行 | 与代码/测试对照 | 结论 |
|---|---|---|
| 1 只看标准输出 | `capture` 只返回 stdout；脚本常量逐字；`the_commit...` 测 | 一致 |
| 2 证据目录列不出来/清单读不了 | `read_links` 的 `NotFound`、`Err(_)`、目录项错误都进 `unreadable`；`rm_plan` 用它；新测试 | 一致 |
| 3 归档留/删、`kept` 顺序、`gc` 的 `skipped`、`finish` | `ARCHIVE_KEEPS`、`checkpoint_order`、`gc::plan.skip`、`finish` 过滤；测试 | 一致 |
| 4 `env.tree` 细节 | 编号、`workspaces`、范围、当前、排序、frontier；父节点缺失挂 origin/根（记录本身不在时只能知道这些） | 一致；缺专门测试 |
| 5 `summary` 细节 | 四部分、份额、行宽、最近里程碑；第四部分按 M2-5 占位 | 一致 |
| 6 硬链接不读 | `nlink != 1` 拒绝；三处测试 | 一致 |
| 7 来源占用、来源忙 BUSY | 外层占用已加；正常路径测试；**但 `clone_origin_disk` 第二次占用造成 7 个共享命令时 false BUSY** | 部分一致；必须改代码 |
| 8 要运行才答的只读方法对归档 | `ready_access` 先拒绝；`env.inspect` 测试 | 一致 |

- **“没有改的”** 已不属实：L5 的错误表 `env.up --from` 一行改了，注册表的错误清单和 `spec/api/v1.json` 也改了；这些不是“其余各条”的原样。
- **“本次修订不改变任何一个已经写明的结果”** 也不准确：第 8 行把 `env.inspect` 对归档的结果从“没在运行，请启动”改为 `NOT_READY`，第 7 行加了来源占用这一并发行为；`:595` 只说“外加第 2 行”不够。
- **`:582` 的“另有两处行为”** 已过时：表现在 8 行，第 7、8 行是新增行为。
- **`L12:422` 的错误顺序** 只列到“预算不够”，没有列第 7 行新增的 BUSY；`:421` 与 L5 `:166` 都列了，三处应统一。
- **与修订 1、2 的冲突**：没有看到改变已写的字段/结果；第 7、8 行是新增情形，不是对旧结果的覆盖。`L5` 的 BUSY 是新增错误码行，和第 7 行一致；但注册表/`spec` 没跟上（C3）。
- **`L16:597`** 的 `oplog_seq`、临时检查点 `auto`、省略工位名时排除归档、失败重试从来源克隆，代码与上一轮一致。

### E. 完整测试

- **完整工作区测试：719 passed / 0 failed / 2 ignored**。按你给的另一平台基准是 721 / 0 / 2；多出的 2 个是本机被忽略的平台专用测试。没有失败。
- **`nodes_acceptance` 目标：18 passed / 0 failed / 0 ignored**，结果行：
  `test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 7.26s`
- 新增的 source hold 临时探针是单独临时测试，已删除；不在上面的 18 项里。

### A 的反证（改回原写法，确认新测试会失败，再改回）

| 改回什么 | 哪个测试失败 |
|---|---|
| `read_links` 回到 `if let Ok(entries)` + `entries.flatten()` | `nodes::evidence::tests::a_directory_that_cannot_be_listed_is_unknown_not_empty` 失败 |
| `read_small` 去掉 `metadata.nlink() != 1` | `nodes::repo::tests::hard_linked_files_are_not_read` 失败 |
| `finish` 的截断改成 `SUMMARY_MAX_LINES + 1` | `nodes::summary::tests::the_last_guard_cuts_at_forty_lines` 失败 |
| `up` 的 `source_hold` 改成 `None` | `while_a_start_from_a_node_is_pending_the_name_is_taken_and_the_source_is_held` 失败（`env.rm` 不再 BUSY） |
| `ready_access` 去掉 `refuse_archived` | `a_workspace_that_is_an_origin_is_archived_until_nothing_refers_to_it` 失败（`env.inspect` 不再是 NOT_READY） |

全部已原样改回；摘要仍是 `5ad55ad7ae7c1372`。

### 必须改才能提交

1. **`clone_origin_disk` 的第二次来源占用。** 首次 `--from` 已有外层占用，内层再拿一次；来源有 7 个共享命令时变成 false `SYSEMBLE_BUSY`。临时探针已复现。必须去掉首次路径的重复占用（重试路径仍需要内层），或传入“外层已持有”的标志。
2. **`env.up` 的错误清单缺 `SYSEMBLE_BUSY`。** `registry.rs:683-693` 与 `spec/api/v1.json` 的 `env.up.errors` 都没有它；契约 L5 `:166` 与实跑 `a_source_that_is_busy...` 都证明会返回。必须补注册表并重新导出。
3. **来源占用的失败/取消/panic/关闭没有测试。** 代码的析构方向对，但 `up_test_fail_before_record`、`up_test_panic_before_record` 都只测了非 `--from`，没有验证这些路径后来源可立即被 `env.rm`；取消在 `wait_ready` 期间还要等最长 180 秒。补测试，必要时缩短/检查取消。
4. **App 退出时的归档路径没有测试。** `an_archived_workspace_survives_a_restart_as_archived` 是运行时关闭/恢复，不是 `host/quit.rs` 的退出计划；`host/quit` 的 `active_state` 已排除 archived，但没有测试。

### 必须改才能让修订 3 生效

1. **L16 末尾“没有改的”和“只外加第 2 行”要改。** L5 错误表、注册表/`spec` 的 `env.up` 错误清单都改了；第 7、8 行是新增行为，不能再说“没有改的”和“只有第 2 行”。
2. **`L16:582` 的“另有两处”要改。** 表现在 8 行，第 7、8 行都是新增行为。
3. **`L12:422` 的错误顺序要补 BUSY。** `:421` 与 L5 `:166` 都列了 BUSY，`:422` 的“几种错误同时成立”只列到预算，三处不一致。
4. **第 7 行要能覆盖 `clone_origin_disk` 的重复占用。** 代码不改，第 7 行的“来源正忙才 BUSY”不成立；见 B1。

### 建议

- 给 `source_hold` 的 7 个共享命令场景补常驻测试；这是当前唯一会误报 BUSY 的边界。
- 取消 `env.up --from` 时，`helper.wait_ready` 也应检查取消，避免来源被占 180 秒。
- `job.*` 对归档工位的行为没有专门测试；它们不是改动类，当前没有看到必须拒绝的理由，但应至少确认 `job.status`/`logs`/`wait` 不会因为归档而误导。
- `env.up` 的 `errors` 列表与 `possible_errors` 的自动补充机制值得加一条覆盖所有实际错误码的测试，否则 BUSY 这类新增错误很容易漏。
- `read_links` 的权限测试在能读任何目录的测试身份下会静默跳过；建议让测试显式分支并在跳过时打印原因，避免“看起来测了”。

### 总结论

**代码：改完下列几项再验收。** 必须改是 `clone_origin_disk` 的重复来源占用、`env.up` 错误清单缺 BUSY，以及来源占用失败/取消/panic/关闭和 App 退出归档的测试。

**修订 3：改完下列几项再复核。** 必须改是 L16“没有改的”/“只外加第 2 行”/“另有两处”、L12 错误顺序缺 BUSY，以及第 7 行对应的重复占用代码。

### 还原证明

结束摘要仍是：

```
5ad55ad7ae7c1372
```

结束时状态与开始时相比只多本验收文件；`docs/design/0008-target-driver.md` 是开工前就在的无关新文件，没有碰：

```
 M apps/desktop/src-tauri/src/host/quit.rs
 M apps/desktop/src-tauri/src/shell.rs
 M apps/desktop/ui/app.js
 M apps/desktop/ui/i18n.js
 M crates/sysemble-api/src/methods/env.rs
 M crates/sysemble-api/src/methods/mod.rs
 M crates/sysemble-api/src/registry.rs
 M crates/sysemble-cli/src/format.rs
 M crates/sysemble-cli/src/main.rs
 M crates/sysemble-cli/src/registry_cli.rs
 M crates/sysemble-runtime/src/exec/local.rs
 M crates/sysemble-runtime/src/exec/mod.rs
 M crates/sysemble-runtime/src/exec/ssh.rs
 M crates/sysemble-runtime/src/gc/mod.rs
 M crates/sysemble-runtime/src/jobs/mod.rs
 M crates/sysemble-runtime/src/lib.rs
 M crates/sysemble-runtime/src/oplog/mod.rs
 M crates/sysemble-runtime/src/server/dispatch.rs
 M crates/sysemble-runtime/src/supervisor/checkpoint.rs
 M crates/sysemble-runtime/src/supervisor/mod.rs
 M crates/sysemble-runtime/src/supervisor/record.rs
 M crates/sysemble-runtime/tests/acceptance_runtime.rs
 M crates/sysemble-runtime/tests/support/mod.rs
 M docs/plan/M2-contract.md
 M docs/plan/PROGRESS.md
 M spec/api/v1.json
?? crates/sysemble-api/src/methods/nodes.rs
?? crates/sysemble-cli/src/tree.rs
?? crates/sysemble-runtime/src/nodes/
?? crates/sysemble-runtime/tests/nodes_acceptance.rs
?? docs/acceptance/A-m2-10-nodes.md
?? docs/design/0008-target-driver.md
```

## 第三轮

本轮只判两件事：上一轮四项“必须改才能提交”是否到位，以及修订 3 的文字是否可生效。开工和收尾的 36 文件指纹都是 `9fc3f8be43a83534`；测试替身脚本的可执行位未变。`docs/design/0008-target-driver.md` 与本轮无关，没有看。

### A. 上一轮四项

**1. 来源只占一次、克隆完就放：到位。**

- `UpSpec` 新增 `source_hold: Option<Reservation>`（`supervisor/mod.rs:206-208`）；`up()` 在 `try_exclusive(name)` 之前只占一次（`:1440-1451`），来源取自 `--from`，或者“已有记录带 `origin` 且磁盘不在”的重试。
- `run_up` 开头把它取到局部变量（`:1894-1897`），克隆分支（`:2073-2079`）之后立即 `drop(source_hold.take())`（`:2080-2082`）。
- `clone_origin_disk` 不再自己占（`:1475-1506`）；上一次的 false BUSY 原因已消除。
- `commands_running_in_the_source_do_not_refuse_a_start_from_it` 用 7 条并发命令占住来源，另起仍成功；反证“让 `clone_origin_disk` 再占一次”后该测试失败，报 `SYSEMBLE_BUSY`“parallel command limit of 8”。说明这条修复确实被测到。
- 上一轮临时探针的 7 条命令场景，现在有常驻测试。

**2. `env.up` 错误清单加 `SYSEMBLE_BUSY`：到位。**

- `crates/sysemble-api/src/registry.rs:683-693` 的 `env.up.errors` 已有 `SysembleBusy`。
- `spec/api/v1.json` 的 `env.up.errors` 已含 `SYSEMBLE_BUSY`；接口导出比对无差异。
- 实跑 `a_source_that_is_busy_refuses_to_be_a_source_for_now` 返回 `SYSEMBLE_BUSY`；契约 L5 的 `env.up --from` 行也列了 BUSY。

**3. 来源占用的失败/取消/panic/提前释放测试：到位。**

- `the_source_is_released_when_start_fails`：暂停中删掉要克隆的检查点，克隆失败后来源可被 `env.down`。
- `the_source_is_released_when_start_is_cancelled`：暂停中取消，任务结束后来源可被 `env.down`。
- `the_source_is_released_when_start_panics`：任务线程 panic 后来源可被 `env.rm`。
- `the_source_is_free_while_the_new_workspace_is_still_starting`：慢启动 6 秒，新工位还在启动时来源已可 `env.down`。
- `commands_running_in_the_source_do_not_refuse_a_start_from_it`：来源 7 条命令时另起仍成功。
- 五项都连跑 3 次，均通过；没有时有时无。

**4. App 退出的归档路径：到位。**

- `apps/desktop/src-tauri/src/host/quit.rs:268-287` 的 `an_archived_workspace_is_not_something_to_stop`：只有归档时不需确认、不列入 `running_envs`；归档与运行中混合时只列运行中的。
- `apps/desktop/src-tauri/src/shell.rs:1020-1042` 的 `an_archived_station_is_not_listed_either`：归档工位不出现在托盘菜单；混合时只出现运行中的。
- 桌面端测试 152 通过 / 0 失败 / 2 忽略。

### B. 占用的每一条出路

| 出路 | 结果 |
|---|---|
| 名字被占用 | 在 `resolve_up_from` 的 `taken` 检查里返回 `SYSEMBLE_INVALID_ARGUMENT`，尚未占来源。 |
| 预算不够 | 预算检查在来源占用之前，返回 `SYSEMBLE_BUDGET_EXCEEDED`，不占来源。 |
| `try_exclusive(name)` 失败 | `source_hold` 仍在 `spec` 里；`up` 返回错误时 `spec` 析构，来源释放。没有专门测试，代码路径是局部的。 |
| 暂停中被取消 | 暂停在 host job 开头，来源占用已持有；`run_up` 最终返回，局部 `source_hold` 析构。测试覆盖。 |
| `run_up` 克隆前任何 `return Err` | `source_hold` 已是 `run_up` 的局部变量，任何提前返回都析构。没有逐条测试，代码是单一的局部守卫。 |
| 克隆失败 | 测试删检查点后失败，来源可立即 `env.down`。 |
| 克隆成功后启动失败 | `drop` 在克隆之后、helpers 之前；启动失败时来源早已释放。没有专门的“克隆成功、helper 起不来”测试，但释放点在此之前。 |
| 任务线程 panic | 局部 `source_hold` 在展开时析构；测试通过。 |
| 运行时关闭 | `RuntimeHandle::shutdown` 不 join host job（`server/mod.rs:395-426`），关闭可能在启动 job 未结束时返回；来源占用留在旧线程里直到它结束。进程退出即无外部影响；同一进程里旧 supervisor 的锁不阻塞新 supervisor。没有测试。 |

**放早了没有：** `drop` 只在克隆分支之后；克隆前、克隆中、克隆失败都仍然持有。来源的检查点在被 `clone_disk` 读完并 `rename` 到位之前，`env.rm`/`env.restore`/`env.reset` 都因共享占用返回 BUSY。`the_source_is_free_while...` 证明新工位仍在启动时来源已释放，但磁盘已经就位。

**重新启动磁盘不在的另起工位：**

- **来源已归档**：`clone_source` 取 `record.origin`，来源占用成功，`checkpoint_disk_path` 存在，克隆；归档工位作来源已有 `exp2` 测试；重试这条没有单独测试。
- **来源不存在**：`checkpoint_disk_path` 只看磁盘路径；若来源记录和目录都不在，路径不是文件，`clone_origin_disk` 返回 `SYSEMBLE_NOT_FOUND`，来源占用随 `run_up` 返回释放。**没有测试**；代码上合契约（源不存在为 `NOT_FOUND`）。
- **来源的检查点不在**：`a_workspace_from_a_node_never_gets_a_disk_from_the_base_image` 已覆盖，返回 `SYSEMBLE_NOT_FOUND`，不留半截盘。

**新测试是否真的在测名字说的事：**

- 失败测试真的把要克隆的检查点目录删掉，任务失败，随后用 `env.down` 验证来源可独占；不是只看 job 状态。
- 取消测试真的 `job.cancel`，等到非 running/queued，再用 `env.down` 验证。
- panic 测试真的让任务线程 panic，随后用 `env.rm` 验证来源可整体删除；注释说明 panic 的 job 记录不会正常结束，测试没有去等它。
- 提前释放测试真的让新工位慢 6 秒，并在 `job.status` 仍为 running 时 `env.down` 来源；不是等任务结束才检查。
- 7 条命令测试真的起 7 个并发 `env.exec`，在 600ms 后另起，并校验 7 个命令都退出 0。

**反证（全部原样改回）：**

| 改回什么 | 哪个测试失败 |
|---|---|
| 去掉克隆后的 `drop(source_hold.take())` | `the_source_is_free_while_the_new_workspace_is_still_starting` 失败（来源被占，`env.down` 超时） |
| 让 `clone_origin_disk` 再占一次 | `commands_running_in_the_source_do_not_refuse_a_start_from_it` 失败，job 报 `SYSEMBLE_BUSY`“parallel command limit of 8” |
| 把 `drop` 改成 `std::mem::forget` | `the_source_is_free_while_the_new_workspace_is_still_starting` 失败（来源永远不放） |

三条都独立重做，改回后指纹仍为 `9fc3f8be43a83534`。

### C. 测试替身脚本

- 可执行位仍在：可执行位检查无输出。
- 新增的 `fake-slow-seconds` 只在测试替身的 `slow` 模式、且 `repo_dir` 非空可读时覆盖默认的 2 秒；其他已有测试的目录里没有这个文件，所以仍走默认或原有环境变量。
- 全工作区 724 通过 / 0 失败 / 2 忽略；节点目标 23 项连跑 3 次均 0 失败；桌面端 152 通过 / 0 失败 / 2 忽略。没有看到脚本改动影响已有测试。

### D. 检查命令数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试 | 724 通过 / 0 失败 / 2 忽略 |
| 接口导出与 `spec/api/v1.json` 比对 | 无差异，0 |
| 桌面端格式检查 | 通过 |
| 桌面端静态检查 | 通过 |
| 桌面端测试 | 152 通过 / 0 失败 / 2 忽略 |
| 界面逻辑测试 | 6 通过 / 0 失败 |
| 节点验收目标，连续 3 次 | 23 通过 / 0 失败 / 0 忽略，三次相同 |

节点目标结果行：

`test result: ok. 23 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 9.66s`（第二次 10.20s，第三次 9.95s，均同数）

### E. 修订 3

**上一轮四条文字问题：**

1. **L16“没有改的”/“只外加第 2 行”**：已改。`:595` 现在明确列出 L5 错误表与接口错误清单两处随之而动，并区分“改变了一个原有回答”“新增两种原文没有考虑的行为”“其余是补写”。
2. **`:582` 的“另有两处”**：已改为“几处……第 2、6、7、8 行”。
3. **`L12:422` 错误顺序缺 BUSY**：已加“来源正被别的操作独占（`SYSEMBLE_BUSY`，修订 3）”。
4. **第 7 行来源占用**：已写“从受理到磁盘克隆完，只占一次，克隆完就放；启动失败/取消/中途出错同样放开；重试同规则”；与 `source_hold` 的代码一致。

**与代码逐句对照：**

- `L12:421` 的“只占一个名额、不排斥别的命令”：`reserve_shared` 一次，7 条命令测试通过。
- “克隆完就放，不等启动完”：`drop` 在克隆之后、helper 之前；慢启动测试通过。
- “启动失败、取消、中途出错放开”：失败/取消/panic 测试通过；克隆后启动失败路径的 `drop` 已在前面。
- “重试同规则”：`clone_source` 的 second branch 覆盖；重试成功和检查点丢失有测试；来源不存在、来源已归档的重试没有单独测试，但代码路径是同一个 `source_hold` + `clone_origin_disk`。
- “来源正被独占返回 BUSY”：`a_source_that_is_busy...` 通过；L5 行与接口清单同步。
- `L12:422` 的先后：参数→名字→来源→预算→来源独占；`up` 的顺序是解析/名字、预算、`reserve_shared`、`try_exclusive`，一致。
- `L16` 第 2、6、7、8 行分别对应删除的未知证据、硬链接、来源占用、归档只读方法；代码与测试都有。
- `L16:595` 的“L5 一行多一种错误、接口里 `env.up` 与另外 10 个方法多错误码（第 7、8 行）”：`env.up` 加 BUSY，另外 10 个加 NOT_READY；`spec` 已重新导出。
- “本次修订改变了一个原有回答（第 8 行），新增两种原文没考虑的行为（第 2、7 行），其余是补写”：与改动范围一致；第 6 行硬链接归档在“补写”里，不再另算行为。
- “没有改的：方法名与参数、L12 类型表、验收 14 条”：属实；L5 错误表与接口错误清单已被下一句明确排除，不再自相矛盾。

**仍可再写清楚但不拦生效的两点：**

- `L12:421` 说“来源正被别的操作独占 → BUSY”；实际上来源已有 8 条共享命令、没有第 9 个名额时也会 BUSY。把“或没有共享名额”补上更精确。
- `L16:595` 的“其余是补写”可以再加一句：第 6 行硬链接是新的读取限制；但它已在表里和正文里写明，不构成文字与代码不一致。

**与修订 1、2 的关系：** 没看到冲突。第 7、8 行是新增情形，第 2 行是原文没考虑的删除情形，第 6 行是读取限制；修订 1 的串口执行取消、修订 2 的 `--name`/镜像不变等都没有被改回。

### 必须改才能提交

**没有。** 上一轮四项均已到位；新增的三条反证都按预期失败；占用没有在克隆前放开，也没有再出现 7 条命令时的 false BUSY；`env.up` 的 BUSY 已进接口清单；失败/取消/panic/提前释放都有测试；App 退出的归档路径也有测试。

### 必须改才能让修订 3 生效

**没有。** 上一轮四条文字问题均已改；八行表与正文和代码一致；L16 的“没有改的”已把 L5 和接口错误清单明确列为例外。

### 建议

- 补“重启磁盘不在的另起工位时来源不存在 / 来源已归档”两条测试；代码路径相同，但这两格现在没有直接证据。
- 补“接受占用后 `try_exclusive(name)` 失败”的测试；当前只有代码上的局部析构保证。
- 运行时关闭不 join host job；如果关闭后还要在同一进程里继续使用旧 supervisor，来源占用可能留到旧 job 结束。当前没有测试，也没有外部可见问题。
- 来源已有 8 条共享命令时 `env.up --from` 也返回 BUSY；建议在 L12 第 421 行把“没有共享名额”写进去。
- `fake-slow-seconds` 的值没有校验；测试写的是数字，若以后有人写非数字，测试替身会以 `sleep` 失败。可以在脚本里加一层数字检查。

### 总结论

**代码：可以提交。**

**修订 3：可以生效。**

### 还原证明

结束指纹：

```
9fc3f8be43a83534
```

结束时状态与开始时相比只多本验收文件；`docs/design/0008-target-driver.md` 是开工前已有的无关文件，没有碰：

```
 M apps/desktop/src-tauri/src/host/quit.rs
 M apps/desktop/src-tauri/src/shell.rs
 M apps/desktop/ui/app.js
 M apps/desktop/ui/i18n.js
 M crates/sysemble-api/src/methods/env.rs
 M crates/sysemble-api/src/methods/mod.rs
 M crates/sysemble-api/src/registry.rs
 M crates/sysemble-cli/src/format.rs
 M crates/sysemble-cli/src/main.rs
 M crates/sysemble-cli/src/registry_cli.rs
 M crates/sysemble-runtime/src/exec/local.rs
 M crates/sysemble-runtime/src/exec/mod.rs
 M crates/sysemble-runtime/src/exec/ssh.rs
 M crates/sysemble-runtime/src/gc/mod.rs
 M crates/sysemble-runtime/src/jobs/mod.rs
 M crates/sysemble-runtime/src/lib.rs
 M crates/sysemble-runtime/src/oplog/mod.rs
 M crates/sysemble-runtime/src/server/dispatch.rs
 M crates/sysemble-runtime/src/supervisor/checkpoint.rs
 M crates/sysemble-runtime/src/supervisor/mod.rs
 M crates/sysemble-runtime/src/supervisor/record.rs
 M crates/sysemble-runtime/tests/acceptance_runtime.rs
 M crates/sysemble-runtime/tests/fixtures/fake-helper.sh
 M crates/sysemble-runtime/tests/support/mod.rs
 M docs/plan/M2-contract.md
 M docs/plan/PROGRESS.md
 M spec/api/v1.json
?? crates/sysemble-api/src/methods/nodes.rs
?? crates/sysemble-cli/src/tree.rs
?? crates/sysemble-runtime/src/nodes/
?? crates/sysemble-runtime/tests/nodes_acceptance.rs
?? docs/acceptance/A-m2-10-nodes.md
?? docs/design/0008-target-driver.md
```

## 第四轮

本轮复核两件：已归档工位的错误码改动（第一件）与契约修订 4（第二件）。只读验收；只跑构建与测试，没有起真实虚拟机，也没有执行已安装的命令。开工与收尾的 37 文件指纹都是 `1f86f15b57df919e`；设计 0008 的指纹是 `907dc2a14ceb`。

### 第一件：错误码改动

#### 改得对、全不全

**改得对。** `supervisor/mod.rs:487-506` 的 `refuse_archived` 由 `SysembleNotReady` 改为 `SysembleProtected`，消息与 `next` 原样保留，不可重试；`ready_access` 开头仍先调用它（`:2271-2277`），`resolve_for_operation` 也仍先调用它（`:469-477`），`up` 不带 `--from` 时也调用它（`:1400-1406`）。

**逐个方法：**

| 方法 | 对已归档的工位的路径 | 结果 |
|---|---|---|
| `env.up` 同名、不带 `--from` | `resolve_up` 后 `refuse_archived` | `SYSEMBLE_PROTECTED` |
| `env.up --from` 来源是归档工位 | `resolve_up_from` 不拒绝来源 | **允许**；作来源只读，符合 L12 `:420` |
| `env.inspect` | `resolve` 后 `ready_access` → `refuse_archived` | `SYSEMBLE_PROTECTED` |
| `env.exec` | `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.run` | `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.checkpoint` | `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.restore` | `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.reset` | `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.diff` | `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.down` | `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.takeover` | `set_owner` → `resolve_for_operation` | `SYSEMBLE_PROTECTED` |
| `env.handback` | 同上 | `SYSEMBLE_PROTECTED` |
| `env.finish` | 过滤归档，跳过、不列入 outcomes（`:1039`） | 成功，不报错；符合 L12 |
| `env.rm` | `resolve_existing`，允许重复 | 引用还在则归档，引用没了整体删；符合 L12 |
| `env.status`、`env.checkpoints`、`env.tree`、`env.list` | 不拒绝 | 照常回答；符合 L12 |
| `job.*` | 不按工位状态拒绝 | 不涉及归档；没有看到需要改的路径 |

**没有发现对已归档工位仍答 `SYSEMBLE_NOT_READY` 的方法。** `ready_access` 对非归档但不在 `ready` 的工位返回 `SYSEMBLE_BUSY`（`:2281-2285`），不是 `NOT_READY`；`NOT_READY` 现在只剩运行时恢复清单这一处（`server/dispatch.rs:563`、`client.rs:180`、`error.rs:51`）。

#### 注册表与接口

- `registry.rs` 的 11 个方法：`env.up`、`env.inspect`、`env.exec`、`env.run`、`env.checkpoint`、`env.restore`、`env.reset`、`env.diff`、`env.down`、`env.takeover`、`env.handback` 的显式错误清单都有 `SysembleProtected`；`env.up` 也有 `SysembleBusy`。`spec/api/v1.json` 重新导出后与 registry 的导出一致（接口导出比对无差异）。
- `env.rm` 本来就有 `SysembleProtected`（删除被引用的检查点）；`env.finish` 没有；符合各自行为。
- `possible_errors` 仍给所有方法自动加 `SYSEMBLE_NOT_READY`（`registry.rs:545-551`）。这是运行时恢复清单的通用错误，和“已归档工位”无关，保留是合理的；但接口文档若只看 `possible_errors` 会以为已归档方法仍可能 `NOT_READY`，建议在 `SysembleNotReady` 的注释或接口说明里再点一句“只表示运行时恢复清单，不表示某个工位”。
- `error.rs` 只给 `SysembleNotReady` 加注释，没有改行为；`SysembleProtected` 的退出码仍是 76、`retryable` 为 false、`is_not_ready()` 不认它。正确。

#### 命令行与桌面端

- `crates/sysemble-cli/src/client.rs:111-145` 只在 `is_not_ready()` 时等待重发；`crates/sysemble-cli/src/error.rs:112-114` 的 `is_not_ready()` 只认 `SYSEMBLE_NOT_READY`。`SYSEMBLE_PROTECTED` 会立即返回，退出码 76，不等待。
- `apps/desktop/ui/app.js:341-351` 的 `REFUSED` 同时列了 `SYSEMBLE_PROTECTED` 和 `SYSEMBLE_NOT_READY`，都按“没有执行”显示；没有按 `NOT_READY` 重试的分支。
- `apps/desktop/src-tauri` 里剩下的 `SysembleNotReady` 只在 `host/dashboard.rs:337`（运行时恢复）与 `host/quit.rs` 的测试（运行时未就绪），不是归档工位。
- **没有发现会因为 `Protected` 而处理错的代码分支。**

#### 命令行层的测试

**没有。** `nodes_acceptance` 的归档测试（`nodes_acceptance.rs:939-976`）现在断言 `SYSEMBLE_PROTECTED`、`retryable=false`、消息含 “archived”、`next` 含 `--from`；但它直接对套接字发请求，**看不到命令行的等待行为**。`crates/sysemble-cli/tests/runtime_cli.rs` 的现有测试只覆盖 `SYSEMBLE_NOT_READY` 的等待（`:474-502`）和超时（`:504-526`），**没有一条保护“归档工位的错误码立即返回、消息写明已归档”**。

**建议必须补**，位置 `crates/sysemble-cli/tests/runtime_cli.rs`，用现有的 `common::FakeServer` 与 `error_frame`：

```rust
#[test]
fn archived_workspace_is_reported_immediately_not_retried() {
    let home = TempHome::new("archived-no-retry");
    let server = common::FakeServer::start(home.path(), |index, request, stream| {
        assert_eq!(index, 0, "the command line retried an archived error");
        let id = request_id(request).to_string();
        send_frame(stream, &error_frame(
            &id,
            "SYSEMBLE_PROTECTED",
            "workspace `dev` is archived: it was removed and only its checkpoints are kept",
            Some("start a new one from one of its checkpoints: sysemble env up --from dev:<checkpoint> --name <new-name>"),
        ));
    });
    let started = Instant::now();
    let output = run(
        home.path(),
        &["env", "checkpoint", "dev", "--json"],
        &[("SYSEMBLE_CONNECT_TIMEOUT", "1")],
    );
    assert_eq!(exit_code(&output), 76, "{}", stderr(&output));
    assert!(started.elapsed() < Duration::from_secs(1), "must not wait for NOT_READY");
    assert_eq!(server.request_count(), 1);
    let value = one_json_object(&output);
    assert_eq!(value["error"]["code"], "SYSEMBLE_PROTECTED");
    assert_eq!(value["error"]["retryable"], false);
    assert!(value["error"]["message"].as_str().unwrap().contains("archived"));
}
```

这条测试在 `SYSEMBLE_PROTECTED` 被误当 `NOT_READY` 重试时会因退出码/请求次数/耗时失败；它不能代替运行时的 `nodes_acceptance`（那条抓运行时返回错码），两者合起来才覆盖“运行时→命令行”这一整条链。**这一条应列为“必须补才能提交”**：真机 bug 正是在命令行层漏掉的，只有套接字测试不能防止同类回归。

#### 反证

把 `refuse_archived` 的 `SysembleProtected` 改回 `SysembleNotReady`，跑 `nodes_acceptance` 的归档用例：

- 结果：**失败**。`left: "SYSEMBLE_NOT_READY"`，`right: "SYSEMBLE_PROTECTED"`，`retryable:true`，消息里的 `next` 仍有 `--from`，但错误码与可重试性都不对。
- 已原样改回；指纹恢复 `1f86f15b57df919e`。

### 第二件：契约修订 4

#### 四行改动

| 行 | 正文 | L16 | 代码/依据 | 结论 |
|---|---|---|---|---|
| 1 | L12 `:426` 已归档用 `SYSEMBLE_PROTECTED`；L5 `:167` 同名 `env.up` 用 `SYSEMBLE_PROTECTED` | 修订 4 第 1 行说明“修订 2 表第 4 行、修订 3 表第 8 行里写的错误码”改成 `PROTECTED`；理由是不可重试、命令行原样报 | `refuse_archived` 已改；`nodes_acceptance` 断言 Protected；CLI 不重试 | **一致**；但 L5 `:139` 的 `PROTECTED` 括注仍是“删除被引用的检查点”，没有把“已归档的工位”列进去，需补 |
| 2 | L5 `:141` 第一句：不存在 `NOT_FOUND`；不在 `ready` 是 `BUSY`；已归档是 `PROTECTED` | 修订 4 第 2 行 | `ready_access` 对非 ready 返回 `SYSEMBLE_BUSY`（`:2281-2285`）；`resolve_for_operation` 对归档 `PROTECTED` | **一致**；`BUSY` 是 M1 的实际回答，不是 `NOT_READY` |
| 3 | L4 `:86`：主盘 `.iso` 后缀（不分大小写）为光盘；`disks` 里的 `.iso` 仍按只读磁盘 | 修订 4 第 3 行 | 0008 §3 `:106-107` 与 §7 第 1、2 条 | **与 0008 一致**；代码尚未实现（M2-1） |
| 4 | L5 `:148`：新建失败不留；再启动失败回到调用前，覆盖层/空盘/保存点原样 | 修订 4 第 4 行 | 0008 §4.2 `:161-170` 的 `start_failed`/`state.before` | **文字一致**；但 0008 没有保证模拟器启动后、管理接口未就绪前不会写覆盖层，见第三件 |

#### 全文漏改

- **`L5:139` 的 `PROTECTED` 定义仍是“删除被引用的检查点”。** 现在它同时表示“已归档的工位”，而 `L5:167` / L12 `:426` 已经这样用；这是**契约内部的描述不一致**。**必须改**成“受保护的对象（删除被引用的检查点、已归档的工位）”或同等表述。
- **修订 2 第 4 行（`L16:574`）、修订 3 第 8 行（`L16:593`）的旧表仍写 `SYSEMBLE_NOT_READY`。** 修订 4 第 1 行确实点名了这两行，但没有一句明确“旧表保留原样、以修订 4 为准”。作为修订记录可以接受，但建议在修订 4 第 1 行加“旧表保留为历史，按本行修正”，避免读者把旧行当现行。
- **“沿用 M1 的 NOT_READY”**：已由 L5 `:141` 改掉；全文搜索没有残留的“沿用 M1 的 NOT_READY”句子。
- **L9 “方法的错误怎么变成步骤的结果”**（`:306-316`）：表里没有 `NOT_READY`、`BUSY`、`PROTECTED` 行；“其余任何错误”仍归 `tool_error`。修订 4 把“工位不在 ready”的整方法回答改为 `BUSY`，这发生在执行器开始步骤之前，不改变表内任何步骤的换算；`BUSY`/`PROTECTED` 进入步骤的话仍走“其余”，与 M1 的 `BUSY` 处理相同。**不需要改 L9**，但可在修订说明里点一句。
- **验收 14 条**：没有一条写归档工位的错误码；验收第 10 条只测 `--from`/`--name`。**不受影响**。
- **`SYSEMBLE_NOT_READY` 在 L5 `:153` 的“还没有取到第一帧”**：这是过一会儿会好的情况，命令行等待重试是对的；但等待到时限后，命令行换上的消息仍是“运行时恢复清单”的消息，与“还没有第一帧”不符。**修订 4 把它留到 M2-2 可以接受**（不是本次改动引入，且 M2-2 才会实现读屏），但应把“M2-2 要改超时消息/增加按方法的等待文案”写进 M2-2 的任务，不要只留在 L16。

#### `PROTECTED` 是否合适

- **合适**：现有错误码里，`NOT_FOUND` 不符合（工位还在，只是归档），`BUSY` 暗示可重试，`INVALID_ARGUMENT` 不符合（名字/参数本身没错），`NOT_READY` 正是这次要避开的“等待运行时”语义。`PROTECTED` 的退出码 76、不可重试、命令行原样报出，符合“已归档、不能改”的结果。
- **`env.inspect` 是只读的，为什么也 `PROTECTED`**：它要工位在运行才答得了；归档工位永远不能运行，`BUSY`/`NOT_FOUND` 都不对。`PROTECTED` 在这里表示“这个对象受保护、不能按普通工位使用”，可以接受；前提是把 `L5:139` 的括注扩到“已归档的工位”，否则字面上只说“删除被引用的检查点”，会让人以为 `inspect` 用错了码。
- 不建议新增错误码；现有码的组合够用。

#### 结论

**修订 4 还不能生效：必须改 `L5:139` 的 `PROTECTED` 描述，把“已归档的工位”写进去。** 其余三行与代码/0008 一致；L16 的历史表处理可以接受，但建议补“旧表保留为历史、以修订 4 为准”。

### 检查命令数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试 | **724 通过 / 0 失败 / 2 忽略** |
| 接口导出与 `spec/api/v1.json` 比对 | 无差异，0 |
| 桌面端格式检查 | 通过 |
| 桌面端静态检查 | 通过 |
| 桌面端测试 | **152 通过 / 0 失败 / 2 忽略** |
| 界面逻辑测试 | **6 通过 / 0 失败** |
| 节点验收目标 | **23 通过 / 0 失败 / 0 忽略**（包含归档用例） |

### 必须改才能提交

1. **补一条命令行层的归档错误测试**（`crates/sysemble-cli/tests/runtime_cli.rs`，用 `FakeServer`）：`SYSEMBLE_PROTECTED` 必须立即返回、退出 76、只发一次请求、消息含 archived、`retryable=false`。现有没有这条；真机 bug 正是在这一层漏掉的。
2. **契约 `L5:139` 的 `PROTECTED` 描述**：把“删除被引用的检查点”扩成“受保护的对象（删除被引用的检查点、已归档的工位）”。不改，L5 的定义与 `:167`/L12 `:426` 的用法自相矛盾，`env.inspect` 用 `PROTECTED` 也说不通。

### 建议

- 在 `L16` 修订 4 第 1 行加一句“修订 2 第 4 行、修订 3 第 8 行保留为历史，以本行为准”，让历史表与现行写法更清楚。
- 在 `SysembleNotReady` 的注释/接口说明里点明“只表示运行时恢复清单”，避免 `possible_errors` 让读者以为归档方法仍会 `NOT_READY`。
- 把“已归档工位的 `PROTECTED` 消息/`next` 进入验收第 10 条或新增一条”列入验收；现在 14 条没有覆盖这个行为，只有单元/集成测试。
- M2-2 处理“还没有第一帧”的 `NOT_READY` 超时消息，避免命令行换成“运行时恢复清单”的不相干消息。

### 还原证明

结束指纹仍是 `1f86f15b57df919e`；反证只改过 `refuse_archived` 一处，已原样恢复。设计 0008 的指纹仍是 `907dc2a14ceb`。没有留下临时文件或测试文件。

## 第五轮

只核对上一轮的两处：命令行层测试与修订 4 的两处说明。没有起真实虚拟机，没有执行已安装的命令。开工与收尾的 39 文件指纹都是 `535cf4db6dd18f1e`；设计 0008 的指纹是 `0d977ac402f6`。

### 1. 命令行层测试

**已加到位。** `crates/sysemble-cli/tests/runtime_cli.rs:535-589` 的 `an_archived_workspace_is_reported_at_once_and_in_its_own_words`：

- 假服务端只发一次 `SYSEMBLE_PROTECTED`，消息含 `archived`，`next` 含 `env up --from dev:`。
- 执行 `env checkpoint dev --json`，**默认 15 秒连接时限**，不额外设 1 秒。
- 断言退出码 76（`ErrorCode::SysembleProtected.exit_code()`）、请求次数 1、耗时小于 5 秒。
- 断言 JSON 的 `code`、`retryable=false`、`message` 含 `is archived`、`next` 含 `--from`。

**这样够吗：够。** 如果 `SYSEMBLE_PROTECTED` 被误当成“运行时没就绪”，命令行会每 100 毫秒重发，直到 15 秒时限；请求次数会大于 1，耗时也会超过 5 秒，退出码变 65。`请求次数 1` 是确定判据，5 秒上限留了足够余量，不会因为繁忙机器的正常启动抖动而误报。作者不采用“时限 1 秒、耗时 1 秒”的理由成立。

**反证：**

把 `crates/sysemble-cli/src/error.rs` 的 `is_not_ready` 改成也认 `SYSEMBLE_PROTECTED`，再跑这条测试：

- 结果：**失败**，耗时 **15.34 秒**，退出码不是 76，测试在 `runtime_cli.rs:556` 的退出码断言处失败；假服务端收到不止一次请求。
- 已原样改回；指纹恢复 `535cf4db6dd18f1e`。

**没有因为这条测试带出新的必须改。** 测试只验证命令行行为；运行时返回 `PROTECTED` 的路径仍由 `nodes_acceptance` 覆盖，两者互补。

### 2. 修订 4 的两处说明

**2.1 `L5` 错误码一段的 `PROTECTED` 括注：已改。**

`docs/plan/M2-contract.md:139` 现在是：

> `PROTECTED`（对象受保护：删除被引用的检查点；对已归档的工位做它已经做不了的事，修订 4）

这已经覆盖两种用法，不再只写“删除被引用的检查点”。

**2.2 `SysembleProtected` 的注释/说明、0005 表、L16：已改。**

- `crates/sysemble-api/src/error.rs:41-43` 的注释：“对象受保护：不能改动；已归档的工位不能这样使用。”
- `crates/sysemble-api/src/error.rs:157` 的一句话说明：“对象受保护，不能这样改动或使用”。
- `docs/design/0005-architecture-design.md:181` 的错误码表同步为“对象受保护，不能这样改动或使用”。
- `docs/plan/M2-contract.md:610` 明确“修订 2 表第 4 行、修订 3 表第 8 行保留原样作为历史记录，其中的错误码以本表第 1 行为准”。
- `docs/plan/M2-contract.md:612` 说明 `PROTECTED` 的一句话由“试图改动受保护的对象”放宽为“对象受保护，不能这样改动或使用”，并点明 `env.inspect` 是只读的、也得到这个回答。
- `spec/api/v1.json` 重新导出后与代码一致（接口导出比对无差异）。

**`env.inspect` 用 `PROTECTED` 是否说得通：说得通。** 它要工位在运行才答得了；归档工位永远不能运行，`NOT_FOUND` 不符合（工位还在），`BUSY` 暗示可重试，`INVALID_ARGUMENT` 不符合（参数/名字没错），`NOT_READY` 正是这次要避开的等待语义。`PROTECTED` 现在明确写成“不能这样改动或使用”，对只读方法也成立。

**L16 的旧表处理清楚吗：清楚。** 修订 4 第 1 行点名修订 2 第 4 行、修订 3 第 8 行，`:610` 又明确旧表保留为历史、以修订 4 第 1 行为准。旧表仍写 `NOT_READY` 是历史记录，不再会被误读为现行。

**没有发现新的必须改。** 唯一还可以再顺一句的是 `L16` 第 1 行“PROTECTED 的本意是‘这个对象受保护、不许改动’”；对 `env.inspect` 更准确的是“不许改动或这样使用”，但同节 `:612` 已经写明，且只是一句“为什么”，不构成矛盾。**建议，不拦生效。**

### 3. 检查数字

| 检查 | 结果 |
|---|---|
| 工作区格式检查 | 通过，0 失败 |
| 工作区静态检查（全部目标，警告即错） | 通过，0 失败 |
| 完整工作区测试 | **725 通过 / 0 失败 / 2 忽略**（新增的命令行归档测试计入） |
| 接口导出比对 | 无差异，0 |
| 桌面端格式检查 | 通过 |
| 桌面端静态检查 | 通过 |
| 桌面端测试 | **152 通过 / 0 失败 / 2 忽略** |
| 界面逻辑测试 | **6 通过 / 0 失败** |

反证结果：`is_not_ready` 也认 `SYSEMBLE_PROTECTED` 时，上述命令行归档测试 **失败**（15.34 秒，退出码不对，请求被重发）；已恢复。

### 4. 结论

**代码：可以提交。**

**修订 4：可以生效。**

**还原证明**

结束指纹：

```
535cf4db6dd18f1e   39 文件
0d977ac402f6       设计 0008
```

只改过 `crates/sysemble-cli/src/error.rs` 一处做反证，已原样恢复；没有留下临时文件或测试文件。
