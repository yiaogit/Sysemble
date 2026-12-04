# M1 亲手核对 A、B、C、D、E 修复的独立复核

- 复核对象：工作树相对 HEAD `0ae04dd` 的改动，重点是 A 的任务终态/睡眠占用、定时查看线程，B、C、D 的界面三处，以及 E 的 `doctor`。只读审阅；没有运行构建、测试、虚拟机，也没有启动 App。
- 依据：`docs/acceptance/M1-handson.md` §4、`docs/plan/M1-contract.md` 的 K4/K16/`doctor` 条目、`crates/sysemble-runtime/src/jobs/mod.rs`、`crates/sysemble-runtime/src/server/mod.rs`、`crates/sysemble-cli/src/local.rs`、`crates/sysemble-runtime/tests/job_watch_acceptance.rs` 与界面文件。

## 0. 结论摘要

**需要先改：** A 的“每次占用恰好一次释放”仍有一个失败路径没有覆盖：`AwakeState::enter` 先加计数、再取平台占用，取占用失败时计数不回退；新的 `hold_awake` 和 `start_guest_job` 会把这个失败留成“任务在跑、计数多一、没有登记占用”。另外，新的定时查看线程没有保存 `JoinHandle`，`RuntimeHandle::shutdown` 只 join 接受线程，不 join 它；它可能在关停后继续一次 `refresh_active` 并写旧任务记录，而现有“停了再起”的测试没有带监督器，根本没有启动这个线程。

B、C、D 的实现与 §4 的说法基本一致；E 的三种分支判断与 `--json` 结构也一致，但“本地部分不经过运行时”这一条应补一句新的例外说明。

## 1. 并发、终态与睡眠占用

### 1.1 所有终态路径

逐条核对 `crates/sysemble-runtime/src/jobs/mod.rs`：

| 路径 | 位置 | 是否一次性终态 |
|---|---|---|
| 来宾单元结果 | `finish_with_unit_result` `:28-36` → `finish` `:188-205` | 是；`finish` 在记录锁内检查 `terminal()`，已终态直接返回 false。 |
| 宿主任务线程成功/失败 | `:305-317` → `finish`，随后宿主线程 `:318` 释放自己的占用 | 是；取消已写终态时 `finish` 返回 false。 |
| 来宾任务启动失败 | `:382-389` → `finish` | 是。 |
| 取消 | `:594-601` → `finish` | 是；来宾的占用在 `finish` 内释放，宿主的由线程 `:318` 释放。 |
| 工作区不存在/非 ready | `:643-661` → `finish` | 是。 |
| 单元结束且有退出码 | `:712-722` → `finish` | 是。 |
| 单元/结果都不在 | `:731-738` → `finish` | 是。 |
| 检查点恢复/重置中断 | `:768-785` → `finish` | 是。 |
| 重启恢复宿主遗留 | `:797-804` → `finish` | 是。 |
| 重启恢复来宾遗留 | `:794-796` → `refresh_guest` → `finish` | 是；没有本轮占用时 `release_awake` 是空操作。 |

**没有发现遗漏的 `update` 终态。** 现在非终态的 `update` 只有 `spawn_host` 的 running（`:285-288`）和 `start_guest_job` 的 running（`:375-377`）。

`finish` 的锁顺序是：记录锁 → 修改并克隆 → 放锁 → 写盘 → 通知 → `release_awake`（`awake_jobs` 锁 → `awake.leave`）。`hold_awake` 是 `awake.enter`（内部可能短暂持有平台占用锁，随后释放）→ `awake_jobs` 插入；没有“持有 `awake_jobs` 再等记录锁”的路径。**没有发现新的锁顺序环。**

### 1.2 每次占用与释放

占用入口：

- 宿主任务：`spawn_host` 线程先 `update` running（`:285-288`），再 `hold_awake`（`:289-296`），最后 `release_awake`（`:318`）。
- 来宾任务：`start_guest_job` 在 `start_unit` 成功后先 `hold_awake`（`:374`），再 `update` running（`:375-377`），返回；结束由 `finish`（`:201-203`）释放。
- 非任务命令仍有自己的 `awake.enter/leave`（`supervisor/mod.rs:1861-1863`、`:1924-1935`），不经过 `awake_jobs`。

**问题（必须改）**：`AwakeState::enter`（`crates/sysemble-runtime/src/supervisor/awake.rs:76-82`）先 `active.fetch_add(1)`，再 `guard.acquire()`；`acquire` 失败时直接返回 `Err`，没有把计数减回去。新的 `hold_awake`（`jobs/mod.rs:158-165`）只把任务登记在 `awake_jobs` 里，没有处理这个已加一的计数：

- `spawn_host` 的 `hold_awake` 失败 → `finish` 把任务标为 failed（`:289-295`），但 `active` 多一，`awake_jobs` 没有任务，**没有释放路径**。
- `start_guest_job` 的 `hold_awake` 失败 → 仍然 `update` running（`:374-379`），然后返回错误；任务在跑，`active` 多一，`awake_jobs` 没有登记，**既不是一次成功占用，也没有对应释放**。这与改动前的失败结果（旧代码先 running 再 `enter` 失败）在“任务仍在跑”这一点上相同，但它使本轮的“占用按任务登记、只释放一次”在失败路径上不成立。
- 测试用的 `CountingSleep` 永远成功（`tests/support/mod.rs:347-375`），没有覆盖 `acquire` 失败；`job_watch_acceptance.rs` 四项都没有失败占用的用例。

**结论：A 的主路径修好了，但失败占用路径没有一对一的计数；这是必须改的。**

### 1.3 宿主任务取消

宿主任务取消路径与改动前一致：`cancel`（`:564-611`）对宿主只置取消标记（`:584-593`）并把记录写成 `cancelled`（`:594-601`），宿主线程在 runner 返回后 `finish` 发现已终态、返回 false，再 `release_awake`（`:318`）。没有在未持有时释放，也没有双释放。

仍存在改动前就有的竞态：若取消恰好发生在 `spawn_host` 线程的 `update` running 之前，线程随后会把 `cancelled` 覆盖成 running。这个竞态不是本次改动引入的，但如果本次复核要求“宿主取消行为一致”，它是“一致地仍有这个窗口”，不是修好了。建议为它补一个可重复的测试，不要把它当作已消除。

### 1.4 `start_guest_job` 的占用失败

对外行为与改动前基本一致：旧代码先 `update` running、再 `awake.enter`，失败返回错误但任务仍 running；新代码先 `hold_awake`、再 `update` running，失败也返回错误、任务仍 running。差别只在失败时多了一个没有回退的 `active` 计数（见 1.2）。这个差别会造成真实的“宿主不再休眠”问题，必须修；只把 `start_guest_job` 改成失败时 `finish` 还不够，根因在 `AwakeState::enter`。

## 2. 定时查看线程

### 2.1 间隔、ready 与关停

- `JOB_WATCH_INTERVAL = 2s`（`server/mod.rs:41`），循环每 100ms 醒一次，累计到 2s 且 `ready` 才调用 `refresh_active`（`:561-580`）。恢复期间 `initial_ready = false`（`:474`），所以不会在恢复清单完成前查询。
- 线程只持有 `ready`、`shutting_down` 两个 `Arc<AtomicBool>` 和 `Arc<Supervisor>`（`:501-509`、`:561-566`）；它不持有 `Runtime`，因此不会延长实例锁的生命周期。**立即重启不会被这个引用本身卡住。**
- 但 `RuntimeHandle` 只保存了接受线程（`:351-356`），`shutdown` 只 join 接受线程（`:395-421`）；定时线程的 `JoinHandle` 被丢弃（`:504-509`）。`shutdown` 设置 `shutting_down` 后，线程只在循环顶部检查（`:568`）；如果它正在 `refresh_active`，会继续跑完这一轮。
- `refresh_active` 对每个活动任务调用 `refresh_guest`（`jobs/mod.rs:750-764`），而 `SshExecutor::run_remote` 的单次上限是 60 秒（`exec/ssh.rs:92-100`）。所以最坏情况下它在关停后还能继续几十秒，并在旧 `Supervisor` 的记录上调用 `finish`、写 `jobs/`。此时新运行时可能已在同一个数据目录启动，旧线程会和新运行时的恢复/查看竞争同一批 `job.json`。

**必须改：** 保存并 join 这个线程，或让它在每处理一个任务前检查 `shutting_down` 并让查询可取消；`shutdown` 必须保证它不再写记录。**现有“停了立即再起”的测试不覆盖它**：`tests/acceptance_runtime.rs:464-491` 的 `start`（`:50-52`）没有监督器，不会启动 `job_watch_loop`；`job_watch_acceptance.rs` 四项也没有 `RuntimeHandle::shutdown` 后再启动。用户所说的“停了立刻再起”用例在当前代码里看不到。

**关停会不会拖住退出：** 当前不 join，所以不会拖住；代价是线程可能继续写。若按建议 join，需要先让 `refresh_active` 有界/可取消，否则会把退出拖到一次 60 秒查询结束。

### 2.2 用户接管

M1 契约 K16（`docs/plan/M1-contract.md:390`）只要求接管与独占操作互斥，已在运行的命令与后台作业继续跑完；`refresh_guest` 只读单元结果/状态，不发起 `env.exec`、检查点或其他改动。**接管期间继续问来宾不违反 K16。**

### 2.3 正在打检查点（已冻结/暂停）的工位

`env.checkpoint` 取独占保留（`supervisor/mod.rs:2111`），随后冻结文件系统、`pause` 辅助进程、克隆磁盘。定时线程没有取保留，也不检查 `paused`；它可能对暂停中的来宾发起 `unit_result`/`unit_status`，在 SSH 上最多等 60 秒。结果是**单个定时线程被一台暂停的工位占住，其他活动任务暂时不刷新**；不会把暂停中的任务误判为结束，因为查询失败被当作“不是结束证据”（`jobs/mod.rs:669-675`、`:682-688`）。

**建议**：跳过有独占保留或 `paused` 的工位，或把单次查询压到几秒；至少要有一个暂停期间的测试。

## 3. 四项测试是否卡住声称的事

| 测试 | 它卡住什么 | 错误实现下会失败 | 问题 |
|---|---|---|---|
| `a_finished_detached_command_leaves_running_in_job_list_on_its_own` `tests/job_watch_acceptance.rs:36-61` | 只调 `job.list`，失败和成功任务自己到终态 | 没有定时刷新、只让 `job.list` 保持只读时失败；把成功/失败状态写错也失败 | 没有覆盖 `finish` 的并发调用；`wait_until` 上限 15 秒，慢机器上可能偏紧。 |
| `a_running_detached_command_is_left_alone` `:63-78` | 运行中的长命令不被查看线程结束 | 查看线程把 running 标成 interrupted/failed 时失败 | 该测试在**去掉定时线程**时也会通过；它是防误伤，不证明线程存在。 |
| `the_host_may_sleep_again_once_the_command_has_ended` `:80-129` | 结束后占用归零、重复 status/logs/cancel 不再释放、下一条还能占用 | 无查看线程、双释放、无占用时释放、下一条不能占用都会失败 | 仍然只覆盖成功占用；没有 `AwakeState::enter` 失败用例。 |
| `a_job_loaded_from_disk_does_not_release_a_guard_it_never_took` `:131-166` | 重启恢复的旧记录结束时不释放本轮从未占用的引用 | 旧代码的 `awake.leave` 会把计数从 0 绕回；测试会失败 | 没有真的起运行时，也没有定时线程；只验证 `recover` 的这条路径。 |

**结论：** 四项测试确实卡住了 A 的主要路径，第一、第三项在去掉定时查看后会失败，第二项是防误伤，第四项卡住恢复时的零占用释放；但**没有失败占用、关停、立即重启、检查点暂停、用户接管**的测试。至少第一项（失败占用）和立即重启应补；暂停/接管可随后补。

**时间敏感：** 第一、第三项用 15 秒、第二项固定 5 秒；查看间隔 2 秒，正常情况下有 2–7 个周期余量。慢机器或高负载 CI 上第一项仍可能偏紧；建议把上限加到 30 秒或改成事件通知，而不是固定等待。

## 4. `doctor`

- `evaluate` 先跑本地七项，再取运行时一半，最后 `defer_home_to_runtime`（`crates/sysemble-cli/src/local.rs:161-170`、`:186-207`）。条件严格为：运行时 `available && ready &&` 自己的 `runtime-root` 检查 `ok`；缺一不覆盖。
- `doctor_data` 的字段仍是 `passed`、`checks`、`runtime`，没有新增键（`local.rs:217-229`）；`--json` 结构不变。
- **运行时不在线**：`SystemProbe::runtime_half` 返回 `available:false`（`:552-562`），不覆盖；本地 `runtime` 检查也失败，`passed=false`，退出 71。
- **运行时未就绪**：`available:true, ready:false, checks:[]`（`:564-570`），不覆盖；本地 `home` 失败照旧。若本地 `home` 本来通过，`runtime` 本地检查目前是 `ok:true`、detail 写 “starting”（`:530-539`），doctor 会以 0 退出；这是改动前就有的行为，不是本次引入，但它确实让“运行时还没就绪”不必然报失败。建议明确这条是“启动中可见但不阻塞 doctor”，或改成单独提示。
- **运行时自己也写不了**：`runtime-root` 不 ok，不覆盖；本地 `home` 失败保留，整体失败。
- **运行时另一半没实现**：`checks:[]`、有 note，不覆盖；本地失败保留。
- **可能掩盖的边界**：如果本地 `home` 失败不是沙箱，而是该调用方真需要的本地写权限，覆盖后仍显示通过；但按当前设计所有工位命令都经运行时，这个本地写权限不是工作所需。说明文字保留了原始 `Operation not permitted`，没有隐藏事实。
- **与 M1 契约**：K4 `doctor` 写“本地部分不经过运行时；运行时在的话再问它要另一半”（`M1-contract.md:102`）。本地检查仍然在本地执行，但本地 `home` 的最终结论现在依赖运行时一半；建议在契约或 `doctor` 帮助里补一句“本地失败可由运行时自己的可写检查消解，原文保留”，否则严格读者会认为本地部分变了。

**结论：E 的三种情况与 `--json` 结构属实；没有发现会掩盖“运行时离线/自身写不了”的路径。** “未就绪但本地全过时 doctor 仍 0 退出”是既有行为，建议记录。

## 5. 界面

### 5.1 B：参考构建默认值

- `index.html:76` 的 `value` 已为空，只保留 `placeholder="examples/debian-xfce.yaml"`。
- `builder.js:949-957` 的 `ensureStarted` 只有 `els.path.value.trim()` 非空才 `inspectSpec`；否则设置 “Enter a spec path, then Load.”，不读规格。
- 其它依赖输入框的路径都仍可用：`action` 对空路径报错并聚焦（`:875-892`），`startBuild` 对空路径报错（`:799-808`），`load/validate/plan` 都经 `action`。`?view=builder` 和设置页打开都走 `ensureStarted`（`app.js:1062`、`:1383`）。
- **结论：B 已修，且没有发现其它路径因默认值去掉而失效。**

### 5.2 C：忙碌文案

`stationActions`（`app.js:540-578`）现在用 `inFlight = ui.pending.action`：

- `down`：停止按钮显示 `action.working`（`:553`），主按钮保持 “接管/交还”（`:568`）。
- `takeover` / `handback`：主按钮显示 `action.working`（`:568`），停止按钮保持 “停止”（`:553`）。
- 别的工位在忙：`inFlight=null`，所有按钮禁用但不显示错误的忙碌文案。
- `runStationAction` 设置 `ui.pending={env,action}` 并在 finally 清空（`:1108-1123`）。
- **结论：C 已修，三种动作都对。**

### 5.3 D：记录文案

- `sentence`（`app.js:352-364`）：`result` 为 `ok` 或空时用 `op.<method>`；否则用 `op.<method>.tried`，没有就 `op.other.tried`。所有已知方法和未知方法都有确定输出。
- `outcomeLabel`（`:366-370`）：`USER_IN_CONTROL` 用 `log.refused.user`；`REFUSED` 集合（`:338-347`）用 `log.refused`；其余用 `log.failed`。`outcomeClass` 给 `refused` 一个低调类（`:374-376`）。
- `REFUSED` 的九项都是“动手前拒绝”：接管控制、需要批准、批准被拒、受保护、预算、忙、未就绪、找不到、参数不对；没有发现**已经动过手**却会被标成“没有执行”的码。`SYSEMBLE_CANCELLED`、`SYSEMBLE_TIMEOUT`、`SYSEMBLE_GUEST_UNREACHABLE`、`SYSEMBLE_JOB_FAILED`、`SYSEMBLE_INTERNAL` 都不在集合里，仍标“失败”，这是合理的保守选择。
- 两处渲染都走 `outcomeLabel`/`outcomeClass`（`:659-660`、`:784-785`）。
- 中英键各 17 条（15 个 `.tried` + `log.refused` + `log.refused.user`），两边成对（`i18n.js:117-158`、`:365-406`）。
- **边界建议**：`record.result` 为 `undefined` 时 `outcomeLabel` 返回 `null`，而渲染仍会插一个空 span；建议把空结果当 `ok` 或 `failed` 的显式一种。另一个建议是给 `log.refused` 加“被运行时拦下”的 title，但这不是必须。

### 5.4 界面演示

`dev/demo.js:92` 加了一条 `SYSEMBLE_USER_IN_CONTROL` 的记录，能展示新文案；没有自动化断言。**建议**在无界面环境加一条 `outcomeLabel`/`sentence` 的键覆盖测试，防止以后新增方法或错误码时漏键。

## 6. §4 的说法与代码

| §4 说法 | 核实 |
|---|---|
| `job.list` 仍只读，最多滞后“间隔 + 一次查询”；`job.status` 现问 | **属实**：`list` `jobs/mod.rs:420-434` 不 refresh；定时线程每 2 秒 `refresh_active`；`status` 先 `refresh_guest`（`:436-437`）。 |
| 结束只发生一次；占用按任务登记；谁先结束谁释放 | **主路径属实，失败占用不属实**：`finish` 一次性正确；`AwakeState::enter` 失败仍留下计数，见 §1.2。 |
| 排队中的任务不查 | **属实**：`refresh_guest` 跳过 `state=="queued"`（`:636`），`refresh_active` 也过滤 queued（`:754`）。 |
| 改动说明（不是 §4 原文）：`start_guest_job` 先占用再把任务标成运行 | **属实**：`:374-377`；但失败时任务仍 running，见 §1.4。 |
| 四项测试的覆盖与“去掉定时查看会失败” | **第一、第三项按代码会失败；第二项本来就不依赖；第四项旧代码按读代码会失败**。没有运行，无法独立复核“已试”的记录；测试范围没有关停/重启/暂停/接管。 |
| B 去掉默认值，打开只读输入框内容 | **属实**：`index.html:76`、`builder.js:949-957`、`app.js:1062/1383`。 |
| C 忙碌文案跟着按钮 | **属实**：`app.js:540-578`。 |
| D 结果不是成功用“想做什么”，拒绝码用“没有执行”，中英各 17 条 | **属实**：`app.js:338-376`、`i18n.js:117-158/365-406`。 |
| E 三条件、原文保留、`--json` 不变 | **属实**：`local.rs:186-207`、`:816-887`；`doctor_data:217-229`；但“本地部分不经过运行时”需补充说明，见 §4。 |
| 没有解决 G | **属实**，本次 diff 没有改 `exec/ssh.rs` 的结束时间。 |

**写过头的地方：** §4 的 A 把“每次占用都恰好一次释放”写得比代码强；`AwakeState::enter` 失败路径没有释放也没有回退。除此之外没有发现把未做写成已做；§4 已明确未在宿主上重跑，测试数据来自 Linux 侧的记录。

## 7. 必须改

1. **`AwakeState::enter` 失败时回退计数，并让 `start_guest_job` 的占用失败不留下 running 的无守卫任务。** 位置：`supervisor/awake.rs:76-82`、`jobs/mod.rs:158-165`、`:374-379`、`:289-295`。这是“每次占用恰好一次释放”的直接反例；会导致计数永久多一、后续平台占用不再获取，且 `start_guest_job` 已经返回错误但任务仍在跑。修完后加一个 `SleepGuard` 的 `acquire` 失败测试，覆盖宿主与来宾两条入口。
2. **定时查看线程必须可关停、可等待；并补一个带监督器“停了立即再起”的测试。** 位置：`server/mod.rs:351-356`、`:395-421`、`:501-509`、`:561-580`；`tests/acceptance_runtime.rs:464-491` 的 restart 没有监督器，watcher 线程没有 join。当前关停不会拖住，但线程可在 `refresh_active` 里继续 60 秒并写旧记录；新运行时可能已启动。修法二选一：保存 `JoinHandle` 并在 `refresh_active` 可取消的前提下 join，或让循环在每任务之间检查 `shutting_down` 并确保关停后不再写。测试要覆盖“带监督器启动→停→同目录立即再起”。

## 8. 建议

- 定时线程对正在检查点暂停的工位跳过或把查询压到几秒；`refresh_active` 目前可能被一次 60 秒的 SSH 查询占住，单线程会拖慢其它任务。
- 给 `finish` 加一个并发测试：同一任务同时 `job.status` 与定时查看结束，断言只写一次终态、`awake` 只减一次。现有四项测试只测顺序结束。
- 给宿主任务的“取消在 running 标记之前”竞态加测试；它改动前就存在，不应被当成已消除。
- 测试等待从 15/5 秒改成事件通知或 30 秒上限；慢机器上 15 秒余量仍偏紧。
- `doctor` 在契约/帮助里补一句“本地 `home` 失败可由运行时自己的可写检查消解，原文保留”；并考虑运行时未就绪时是否应让 `runtime` 检查失败。
- `outcomeLabel` 把空 `result` 当作明确的一种，避免空 span；给 `outcomeLabel`/`sentence` 加键覆盖测试。
- 参考构建的 `startBuild`/`action` 空路径行为可以在无界面测试里断言；当前代码路径正确，但没有测试。

## 9. 结论

**需要先改（列出条目）：**

1. `AwakeState::enter` 失败回退计数；`start_guest_job` 占用失败不留下 running 的无守卫任务；补失败占用测试。
2. 定时查看线程可关停、可 join 且在关停后不再写；补带监督器的立即重启测试。

## 第二轮复核

对象：`crates/sysemble-runtime/src/jobs/mod.rs`（`441e44094482`）、`src/server/mod.rs`（`f919c0d3ce99`）、`src/supervisor/awake.rs`（`61442b66975d`）、`tests/job_watch_acceptance.rs`（`b99572ad1e8e`，6 项）与 `docs/acceptance/M1-handson.md` §4 的 A 段。只读核对；没有运行构建、测试或虚拟机。

### 上一轮两条必须改的状态

| # | 状态 | 依据 |
|---|---|---|
| 1 | **代码已解决，测试仍不完整** | `AwakeState::enter`（`awake.rs:79-88`）在同一把锁内先检查计数、失败时不加计数；`leave`（`:95-106`）在 0 时拒绝，不再绕回。`start_guest_job` 取占用失败时停单元、写 failed、返回错误（`jobs/mod.rs:406-431`）。新增 `a_command_that_cannot_be_guarded...`（`tests/job_watch_acceptance.rs:188-229`）覆盖了“不计数、列表无 running/queued、之后恢复”。**但这条测试没有验证单元确实被停掉**，见 §2.1。 |
| 2 | **代码已解决，测试没有卡住屏障** | 定时查看的终态写入统一走 `finish_from(Origin::Watcher, ...)`：在记录锁内检查 `watch_stopped`，并在同一把锁内 `self.write(&record)`（`jobs/mod.rs:222-242`）；`refresh_active` 逐任务检查标志并传 `Origin::Watcher`（`:822-839`）；`stop_watching` 先立标志再取一次记录锁（`:178-181`）；`RuntimeHandle::shutdown` 在设置 `shutting_down` 后立刻调用它（`server/mod.rs:405-425`）。**屏障对“定时查看写 `job.json`/`log`”成立**，但新增的 restart 测试只断言最终状态是 `interrupted`，而恢复本身和旧查看都会写 `interrupted`；它不能证明旧线程没有在 `stop_watching` 返回后再写，见 §2.2。 |

### 1. 新的屏障与关停

#### 1.1 有没有定时查看的写入能在 `stop_watching` 返回后落盘

逐个动作核对：

- **终态写入**：`finish_from` 的 Watcher 分支在 `records` 锁内检查标志、修改记录、`self.write(&record)`（`jobs/mod.rs:222-242`）。`stop_watching` 设置标志后取同一把锁（`:178-181`）。如果查看线程已经通过标志检查，它必须持有锁直到写完；`stop_watching` 会等它。返回之后没有新的 Watcher 终态写入能通过。**这一条成立。**
- **`release_awake`**：在 `finish_from` 放掉记录锁之后调用（`:238-240`）。因此它可以在 `stop_watching` 返回之后执行；但它只改旧的 `awake_jobs` / `AwakeState`，不写任务记录，也不碰新运行时的监督器。**不破坏“关停后不写旧任务记录”的屏障**；但如果把“任何状态”都算进去，它是屏障之后仍会发生的一次动作，应在文档里说清。
- **`persist_logs`**：只有宿主任务线程在 `spawn_host` 的 `:355-356` 调用，定时查看路径没有调用。它会在关停后继续写旧任务的 `stdout.log`/`stderr.log`；`stop_watching` 不管宿主任务线程。**这不是定时查看的写入**，但“关停后不写旧任务目录”这个更大的说法不成立。
- **`update`（非终态）**：只由 `spawn_host`（`:285-288`、`:343-354` 是终态）和 `start_guest_job`（`:433-436`）调用，`refresh_active`/`refresh_guest_from` 不调用 `update`。**定时查看不会走非终态 update**。
- **`changed.notify_all`**：在放锁后调用（`:237`），不改记录，不写盘。
- **`job_watch_loop`**：`refresh_active` 在每任务前检查 `watch_stopped`（`:829-833`）；即使检查后停止标志才设置，`refresh_guest_from` 的终态 `finish_from` 还会在锁内再查一次。
- **`finish_from` 的 Request 分支**：不检查 `watch_stopped`；在途的 `job.status`/`cancel` 等请求可以在 `stop_watching` 后写。`RuntimeHandle::shutdown` 随后才 join 接受线程、等连接结束，因此新运行时不会在这些请求之前启动；但**宿主任务线程**仍可能在 `shutdown` 返回后写（见 `persist_logs`）。这不是本次“定时查看”声明覆盖的范围，但应在结论里分开。

**结论：定时查看的 `job.json`/`log` 写入被屏障覆盖；`release_awake` 在屏障后仍可能执行但不写记录；`persist_logs` 是宿主任务线程，不在屏障内。**

#### 1.2 持锁写盘会不会死锁或明显阻塞

- `finish_from` 持 `records` 锁调用 `self.write`（`:234-235`）；`write` 最终走 `write_json_atomic` → `write_bytes_atomic`（`supervisor/record.rs:282-311`），其中有 `sync_all()` 和 `rename`。没有获取 `records` 的代码，**没有发现锁环或死锁**。
- 但所有终态写入（包括来自请求的）现在都在 `records` 锁内做 fsync：`job.list`/`job.status`/`stop_watching` 都要等这次磁盘写。磁盘慢或目录在慢卷上时，`shutdown` 会在这里等，而不是等 60 秒的来宾查询。**不是死锁，但确实是可观察的阻塞**。建议把“只对 Watcher 的 barrier 写”放在锁内，请求路径仍用原锁外写；或者单独用一把屏障锁，不要把所有终态写都塞进记录锁。
- `stop_watching` 本身只取一次锁，不持锁写盘；等待的是正在持有记录锁的那一个终态写（可能是 Watcher，也可能是请求）。**它不会把退出拖到来宾查询结束**。

#### 1.3 `release_awake`、`persist_logs` 与 `update`

- `release_awake` 在 `stop_watching` 后可以执行，但只影响旧 `AwakeState`；不写任务记录、不碰新运行时（新 `Supervisor` 有自己的 `AwakeState`）。
- `persist_logs` 是宿主任务线程的收尾，不是 Watcher；它不检查 `watch_stopped`，会在关停后继续写旧任务的日志。若要求“运行时关停后不碰旧任务目录”，这是缺口；若只要求“Watcher 不再改状态”，它不在范围内。建议至少在结论和帮助里明确。
- `update` 的非终态路径只属于 `spawn_host`/`start_guest_job`，Watcher 不调用；没有“Watcher 把 running 又写回去”的路径。

### 2. 新增测试是否卡住声称的事

#### 2.1 `a_command_that_cannot_be_guarded_is_stopped_and_counts_nothing`

`tests/job_watch_acceptance.rs:188-229` 覆盖：

- 占用失败后 `active == 0`；
- `job.list` 没有 running/queued；
- 错误码 `SYSEMBLE_INTERNAL`，消息含 “cannot keep the host awake”；
- 恢复后下一条命令能占用、能取消。

**它没有验证“命令确实被停掉”。** 测试用的是 `LocalExecutor`，没有记录 `cancel_unit` 是否被调用，也没有查单元/进程；如果实现只把任务记录写成 failed、完全没有停单元，这个测试仍然通过。要卡住“停掉”，至少用可记录调用的 executor 断言 `cancel_unit` 被调用一次，或查 fake unit 确实消失；还应覆盖 `cancel_unit` 失败的分支（当前只验证成功分支）。这是**必须改**，因为测试名和 §4 都声称“被停掉”。

#### 2.2 `a_runtime_can_restart_at_once_and_old_jobs_stay_as_recovery_left_them`

`tests/job_watch_acceptance.rs:231-266`：

- 起运行时、`env.up`、`detach sleep 30`，立即 `drop(runtime)`；
- 同一目录起第二个运行时，等旧任务变成 `interrupted`，再等 5 秒读 `job.json` 状态。

**它不能证明屏障。** 旧任务在恢复时本来就由恢复路径写成 `interrupted`；旧 Watcher 如果也在关停后写 `interrupted`，测试看到的是同一个值。测试没有读 mtime、没有写入一个会被旧 Watcher 改成别的状态的哨兵、也没有在 `drop` 前先让旧 Watcher 至少跑过一轮（当前几乎立即 drop，旧线程可能根本还没进入 `refresh_active`）。因此删掉 `stop_watching` 或删掉 Watcher 的 `watch_stopped` 检查，这个测试仍可能通过。

**必须改：** 在 `drop` 前等到旧 Watcher 至少一轮（或直接构造一个能被旧 Watcher 改成不同状态的记录），在 `stop_watching` 返回后记录 `job.json` 的 mtime/内容，等几个间隔再读，断言没有变化；最好再写一个会被旧 Watcher 从 running 改成 failed 的哨兵，恢复后它应保持 interrupted，而不是被旧 Watcher 覆盖。

#### 2.3 其余测试

- `a_finished...`（`:54-79`）与 `the_host...`（`:98-147`）已从 15 秒放宽到 30 秒；正常有足够余量。`a_running...` 仍固定睡 5 秒，但它只断言 running，不依赖查看线程是否跑过，不会因此误报。
- `a_job_loaded...`（`:149-185`）只构造监督器、不走运行时；它卡住恢复时的零占用释放，但不覆盖定时线程。
- 没有测试覆盖“创建/启动中”的状态分支，也没有覆盖“停止中”；后者根本不是一个实际状态，见 §3。

### 3. `refresh_guest` 的状态分支

工位记录实际出现的状态值：

- `creating`（`supervisor/mod.rs:1533`）
- `starting`（`:1556`）
- `ready`（`:1727`、`:2450`）
- `stopped`（`:886`、`:2452`、`:2548`）
- `failed`（`:519`、`:1580`）

**没有 `stopping` 这个状态。** `stop_workspace` 在 helper 停止期间不先写 “stopping”；`record.state` 保持 `ready`，helper 停完后才写 `stopped`（`:859-897`）。所以 §4 说的“停止中”不是一个可枚举的状态；实际被 `refresh_guest` 的新条件跳过的是 `creating`/`starting`，以及任何未知状态。

当前分支（`jobs/mod.rs:719-735`）：

- `creating`/`starting`：返回，不下结论；
- `ready`：问来宾；
- `stopped`/`failed`：写 `interrupted`；
- 其它未知值：也返回（`!= ready && !matches!(stopped|failed)`）。

逐个判断“会不会一直挂”：

- **`creating`/`starting`**：正常由 `env.up` 的 `ready_timeout`/清理路径转成 `failed`，或进程崩溃后由 `recover` 把活动工位写成 `stopped`；下一次查看再记中断。正常情况下不会永久挂。若启动路径本身卡死且既没超时也没崩溃，任务会一直等；这是设计选择的代价，建议加“状态停留时间”上限或明确依赖启动超时。
- **`stopped`/`failed`**：立即记中断，不会挂。
- **`ready`**：正常查询；查询失败按“不知道”处理，不误判，可能一直等到下一次。
- **未知状态**（例如 `workspace.json` 丢失、从 `state.json` 回退读到 `running`）：当前条件会永远跳过。建议只对 `creating|starting` 明确返回，其它未知值记一次警告或中断，不要让字符串拼写决定永久状态。
- **`env.down`**：停止期间仍是 `ready`，不是 `stopping`；查看线程可能对正在停的 helper 查询，失败被忽略，停下后下一轮再记中断。没有“及时”但也不会写错。

**结论：正常路径没有永久挂；`creating`/`starting` 的卡死和未知状态是边界风险，建议显式枚举并加上限；§4 的“停止中”说法与代码不符。**

### 4. `M1-handson.md` §4 与代码

| §4 说法 | 核实 |
|---|---|
| 计数与占用同一把锁，失败不计数；0 时释放被拒绝 | **属实**：`awake.rs:79-106`；`a_command...` 的 active 0 验证了失败不计数，但没有覆盖宿主入口。 |
| 启动后取不到占用：停命令、记 failed、返回错误，停不掉时说明 | **属实**：`jobs/mod.rs:406-431`；`cancel_unit` 失败分支也在错误消息里。**测试没有验证停命令本身**。 |
| 定时查看之后任何查看不再改任务记录；关停不等线程 | **对任务记录属实**：`finish_from` 锁内检查+锁内写；`release_awake` 在锁外但不写记录；`persist_logs` 不是 Watcher。**“包括 persist_logs”不成立**，它是宿主线程。 |
| 六项测试；第一、第三去掉查看会失败；其余旧代码按读代码会失败 | **六项属实**；第五、第六项的断言不能卡住它们声称的关键行为（见 §2）。 |
| 第五项：取不到占用时命令被停掉、不计数、之后恢复 | **代码属实，测试只覆盖不计数/列表；没有证明停掉**。 |
| 第六项：停掉运行时后立即再起；旧任务保持恢复时状态，几个间隔后磁盘没有改写 | **代码屏障对 Watcher 写记录成立；测试只比较 `state`，没有 mtime/哨兵，无法发现旧 Watcher 重写同值；也没有在 drop 前等旧 Watcher 跑一轮**。 |
| 工位在两个状态之间（启动中、停止中）不记中断，只有 stopped/failed 才记 | **不准确**：实际只有 `creating`/`starting`/`ready`/`stopped`/`failed`，没有 `stopping`；`env.down` 停止期间仍是 ready。 |
| 没有覆盖暂停中的查看 | **属实**，§4 已写明。 |
| G 未解决 | **属实**，本次 diff 没有动结束时间。 |

### 5. 必须改

1. **补强 `a_command_that_cannot_be_guarded...`：证明 `cancel_unit` 真的被调用并停掉单元。** 用记录调用的 executor 或 fake unit 检查；覆盖 `cancel_unit` 失败分支（此时错误应说明停不掉，测试不应声称一定停掉）。位置：`tests/job_watch_acceptance.rs:188-229`。
2. **补强 `a_runtime_can_restart...`：证明 `stop_watching` 之后旧 Watcher 没有再写。** 在 `drop` 前先让旧 Watcher 跑过一轮（或构造会被旧 Watcher 改成不同状态的记录），记录 `job.json` 的 mtime 或内容，等待几个间隔后断言未变；不能只比较最终 `state`，因为旧 Watcher 和恢复都会写 `interrupted`。位置：`:231-266`。

### 6. 建议

- 把 `refresh_guest` 的状态判断改成显式 `creating | starting` 的返回，未知值记警告或中断；`creating/starting` 加一个停留时间上限，避免启动路径卡死时任务永久挂着。
- 把所有终态写盘移出 `records` 锁，或只在 Watcher 的 barrier 写时持锁；当前请求路径和 `shutdown` 都要等 fsync，慢卷上会明显阻塞。
- 在 §4 或帮助里区分 `release_awake`（屏障后可执行，不改记录）与 `persist_logs`（宿主任务线程，不在 Watcher 屏障内）；不要写成“关停后不碰旧任务目录”。
- 给 `creating/starting` 和 `env.down`（ready→stopped）各补一个查看测试；§4 不要写不存在的 `stopping` 状态。
- `a_command...` 也覆盖宿主 `env.up` 的占用失败路径；当前只测来宾 `env.exec`。
- 检查 `stop_watching` 在 `RuntimeHandle::shutdown` 中的调用位置：它已在 join 接受线程之前，屏障对 Watcher 成立；如果以后把 `stop_watching` 移到 `supervisor.shutdown` 之后，顺序会失效。
- 测试时间：30 秒的上限已足够，但 `a_runtime...` 的 5 秒检查可以改成等待“文件不再变化”的轮询，避免慢机器误报。

### 7. 结论

**需要先改（列出条目）：**

1. `a_command_that_cannot_be_guarded...` 必须证明单元被停掉（并覆盖停不掉的分支），不能只看任务记录和 `job.list`。
2. `a_runtime_can_restart...` 必须用 mtime/哨兵/不同状态证明旧 Watcher 在 `stop_watching` 之后没有写，不能只比较最终 `state`。

代码侧的 `AwakeState` 回退与失败时停命令已经解决，`stop_watching` 对 Watcher 的 `job.json`/`log` 写入屏障也成立；上述两条是测试卡不住的问题，不是代码行为错误。测试补齐后可以进入打包与实机复核。

## 第三轮复核

对象：`crates/sysemble-runtime/tests/job_watch_acceptance.rs`（`3006f62b6d64`）、`tests/support/mod.rs`（`03483d79241b`）、`src/jobs/mod.rs`（`ee2775fe9b6b`）、`docs/acceptance/M1-handson.md`（`b4c90c076129`）、`docs/plan/M2-contract.md`（`78fc7effa28f`）、`docs/design/0006-nodes-stages-and-review.md`（`391b654adb02`）与 `docs/plan/M-task-plan-v2.md`（`c0906e423699`）。只读核对；没有运行构建、测试或虚拟机。

### 一、第二轮两条测试必须改

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | `a_command_that_cannot_be_guarded...`（`job_watch_acceptance.rs:188-271`）现在用 `ScriptedExecutor` 记录了 `cancel_unit`：先断言只对这条命令的单元调用一次（`:225-227`），并用“两秒后写标记、四秒后仍不存在”覆盖“命令真的没继续跑”（`:237-242`）；`fail_cancel_unit` 分支断言错误里说“stopping the command also failed”且不说“was stopped”（`:244-262`）。`support/mod.rs` 的四个开关默认关闭（`:390-417`），`cancel_unit` 记录后仍调用原实现（`:519-528`）；对已有测试只多一次记录，没有改默认行为。 |
| 2 | **已解决** | `a_watcher_query_still_in_flight_at_shutdown_changes_nothing`（`:273-338`）让旧查看卡在 `unit_result` 的 3 秒延迟里，等到调用计数增加才停；新运行时恢复后记下整个 `job.json` 字节，等 6 秒再逐字节比较（`:323-333`）。旧查看如果写 `failed`，比较会失败；这与“屏障”直接对应。 |

**慢机器的时间假设（建议，不是必须改）**：

- 第 5 项靠“两秒后写标记、四秒后仍不存在”判断命令是否继续跑。若整机极慢，`cancel_unit` 被删掉时命令也可能在四秒内还没走到写标记；测试会误过。建议改成轮询到十秒或用一个立即写入的“已启动”标记加“结束标记”。
- 第 6 项用固定 6 秒等旧查询回答；`unit_result_delay_ms` 是 3 秒，但极慢或高负载下旧查询可能超过 6 秒，字节比较会过晚而误过。建议在 `ScriptedExecutor` 上记录“查询已返回”或轮询一个计数器，而不是固定 6 秒。

### 二、请求路径放锁后写与 `refresh_guest` 的状态分支

- `finish_from`（`jobs/mod.rs:222-248`）现在只在 `Origin::Watcher` 分支持记录锁写盘（`:235-239`）；请求分支先放锁再写（`:240-243`），没有把请求路径塞进屏障，`stop_watching` 的等待时间也不会被所有终态写拖长。**这一改动没有破坏屏障**：Watcher 的检查、修改、写盘仍在同一把记录锁内；`stop_watching` 先立标志再取锁（`:178-181`）。
- `refresh_guest_from`（`:696-740`）现在只对 `creating`/`starting` 返回（`:729`）；其余非 ready 状态走 `finish_from` 记 `interrupted`（`:730-735`）。未知状态不再永久挂起，符合“含未知状态”的说明。
- **`checkpointing` 的边界**：`WorkspaceRecord::state()` 和 `is_active()` 认识 `stopping`/`checkpointing`（`supervisor/record.rs:79-94`），`EnvState` 也包含它们；但当前监督器没有写入这两个值的路径，`M1-handson` §4 说“目前写出只有五种”在这个意义上成立。**如果以后由 checkpoint 路径写入 `checkpointing`，现在的 `refresh_guest` 会把它当“非 ready”而把任务记成 `interrupted`**；检查点期间任务通常还在跑，这会是误判。**建议**把 `checkpointing` 也列为跳过，`stopping` 可以留到 `stopped` 再记；这不是当前写出的状态，所以不作为本轮代码必须改，但文档应写清这七个可取值及处理。
- `M1-handson` §4 第 75 条说“其余不是就绪的状态（已停止、已失败）照旧记为中断”，而代码实际会对 `stopping`、`checkpointing` 和未知字符串都记中断；**这一句与代码不符**。应写成“除 `creating`/`starting` 外，所有非 ready（含未知）都记中断；`checkpointing` 是否要跳过见上”。这是**文档必须改**。

### 三、`M1-handson.md` §4 与代码

| §4 说法 | 核实 |
|---|---|
| 占用失败不计数，0 时释放被拒绝 | **属实**：`awake.rs:79-106`；第 5 项测试的 `sleep.active()==0` 覆盖来宾入口。宿主 `env.up` 的占用失败路径仍未单独测（建议）。 |
| 取不到占用时停命令、记 failed、停不掉时说明 | **属实**：`jobs/mod.rs:406-431`；第 5 项测试现在记录了 `cancel_unit`、标记文件、失败分支。 |
| 关停不等线程；Watcher 写记录持锁检查、放锁前落盘 | **属实**：`finish_from` 的 Watcher 分支；`release_awake` 不写记录；`persist_logs` 是宿主任务线程，不在 Watcher 屏障内。 |
| 六项测试及“哪些试出来/哪些读代码” | **六项属实**；第 5、6 项现在分别卡住“停命令”和“旧查看不写”；第 1、3 项去掉查看会失败、第 4 项旧代码读代码会失败，第 2 项是防误伤。 |
| 工位状态只有创建中、启动中、就绪、已停止、已失败五种；停止过程中记录仍是就绪 | **不完整**：当前监督器写出的确实是这五种，停止过程中记录仍是就绪；但 `WorkspaceRecord`/`EnvState` 还认 `stopping`、`checkpointing`，代码对它们会记中断。见二。 |
| 第 6 项“旧查看回答后磁盘一个字节没变” | **属实**：逐字节比较；第 6 项已用旧查看的慢查询卡住屏障。 |
| 第 75 条的“已停止、已失败” | **不完整**：代码还会对 `stopping`、`checkpointing` 和未知字符串记中断；文档应补。 |
| 没有解决 G | **属实**：本次 diff 没有改结束时间。 |

### 四、文档另两处

#### `M2-contract.md`

`git show HEAD:docs/plan/M2-contract.md` 的 sha256 是 `5c996e6c1e9a…`，`git diff HEAD` 只有第 3 行状态从“草案第 5 稿”改为“已冻结”；**正文与第五轮复核的版本逐字相同**。状态行引用的“第五轮结论可以冻结”、用户授权、冻结后修改要重新复核、待验证事项按退路处理，都与现有正文自洽。**通过。**

#### 0006 §8a 与任务计划

- **D6-3（判定与确认独立）**：§8a 第 1 条说审查产出只是建议、不进证据、不进判定，第 4 条说确认仍由用户做出；**不冲突**。
- **D6-4（确认只能用户在 App 做出）**：第 4 条直接引用；**不冲突**。
- **D6-5（评审是审批点的不阻塞模式）**：§8a 的“阶段审查”是**在确认前加建议**，不是新的确认或判定，**方向上可以兼容**；但“审查包”可以给人、另一个 agent、CI，读者可能把它当成第二种“评审”机制。**建议**明确写“它只产生待确认队列的内容，不是新的评审/确认路径，不改变 D6-5”。
- **0005 §12.2（agent 与 App 同一用户，直接改文件拦不住）**：§8a 第 3 条写“审查方只能看、不能动：拿不到任何会改动工位、被测机、证据或记录的能力”。如果“审查方”是**用户的另一个 agent**（同一系统用户），它**可以**直接改这些文件；0005 §12.2 已明确这一点。**必须改**：要么把第 3 条限定为“审查接口不授予改动能力；同一系统用户仍可直接改，只能发现”（与 0005 一致），要么把审查方放到不能访问数据目录的隔离身份里；否则“拿不到任何能力”与已有设计冲突。
- **0005 §12**：审查包会包含日志、检验定义、文件名，模型适配可能把它们发到云端；§8a 有“发送前让人看到要发什么”，但没有写“可能包含敏感内容/最小化/脱敏”。**建议**补一句，和 §12 的保护边界一致。
- **§8a 第 1 条 vs 第 3 条**：第 1 条说“审查的产出记在操作记录里”，第 3 条说审查方“不改记录”。如果记录由工具写、审查方只交回文字，**不冲突**；但当前措辞没有区分“审查方”与“工具的记录动作”。**建议**写明“审查方交回文字，工具负责落操作记录”。
- **M6 计划**：`M-task-plan-v2.md` 加的阶段 D 段落说规则检查和只读审查包随待确认队列做，模型适配排在 M4 之后、M6 之前，默认关闭；与 §8a “M4 候选/第三层可不要”一致。**通过。**

### 五、必须改

1. **`M1-handson.md` §4 第 75 条的状态说明要补全。** 现在写“其余不是就绪的状态（已停止、已失败）”，但代码对 `stopping`、`checkpointing` 和未知字符串都记中断；`WorkspaceRecord`/`EnvState` 还认这两个状态。至少改成“除 `creating`/`starting` 外，所有非 ready（含 `stopping`、`checkpointing`、未知）都记中断”，并说明 `checkpointing` 若被写入是否应跳过。位置：`M1-handson.md:75`，对应代码 `jobs/mod.rs:729-735`、`supervisor/record.rs:79-94`。
2. **0006 §8a 第 3 条与 0005 §12.2 冲突。** “审查方只能看、不能动：拿不到任何会改动工位、被测机、证据或记录的能力”对“用户的另一个 agent”（同一系统用户）不成立；0005 §12.2 已写明同一用户可以直接改。要限定为“审查接口不授予改动能力；同一系统用户仍可直接改，只能发现”，或把审查方放到隔离身份里。位置：`0006-nodes-stages-and-review.md:168`；`0005-architecture-design.md:536-542`。

### 六、建议

- `refresh_guest` 对 `checkpointing` 也应跳过；`stopping` 可以在 `stopped` 后统一记中断。当前没有写入这两个状态的路径，但 `WorkspaceRecord`/`EnvState` 已认，补上后不会引入新的误判。
- 第 5 项的 4 秒标记等待、第 6 项的 6 秒固定等待改成轮询/信号；慢机器上固定等待有误过风险。
- 0006 §8a 第 1、3 条写明“审查方交回文字，工具写操作记录”；第 5 条补审查包可能包含敏感内容、模型适配要最小化/脱敏。
- 0006 §8a 写清“阶段审查只产生待确认队列的内容，不是新的评审/确认路径”，避免与 D6-5 的“评审=审批点的不阻塞模式”两种读法。
- 宿主 `env.up` 占用失败、`env.down` 期间查看、检查点暂停三个测试仍未覆盖；§4 已如实记录，保持。

### 七、结论

**需要先改（列出条目）：**

1. `M1-handson.md` §4 第 75 条补全 `stopping`/`checkpointing`/未知状态的说明，与 `jobs/mod.rs:729-735`、`supervisor/record.rs:79-94` 对齐。
2. 0006 §8a 第 3 条的“审查方拿不到任何改动能力”限定为接口能力，并说明同一系统用户仍可直接改（0005 §12.2）；或改用隔离身份。

代码与测试侧：第二轮的 `cancel_unit` 与 Watcher 屏障测试现在都卡住了它们声称的事，`support/mod.rs` 的四个开关默认不改已有行为；`M2-contract.md` 只有状态行变化，正文与第五轮版本逐字相同。上述两条是文档/设计冲突，不是当前 M1 运行时行为错误。

## 第四轮复核

对象：`crates/sysemble-runtime/src/jobs/mod.rs`（`dea4ccdaffe4`）、`docs/acceptance/M1-handson.md`（`83ed31fd9b33`）、`docs/design/0006-nodes-stages-and-review.md`（`66d29dc3c7dd`）。只读核对；没有运行构建、测试或虚拟机。

### 一、两条必须改

| # | 状态 | 依据 |
|---|---|---|
| 1 | **已解决** | `M1-handson.md:75` 现在写明跳过 `creating`/`starting`/`checkpointing` 三种；其余非 ready（含 `stopping` 与任何认不出的字符串）记中断；并说明记录格式认识 `stopping`/`checkpointing`、运行时今天实际只写出五种。与 `jobs/mod.rs:726-737`、`supervisor/record.rs:79-94` 一致。 |
| 2 | **已解决** | `0006 §8a` 第 1 条写明审查方只交回文字、工具负责记录；第 3 条限定为“工具给审查方的接口没有改动能力”，并明确同一系统用户可绕过工具直接改、只能发现；第 5 条补了审查包可能含不该外发的内容；第 6 条明确不是新的评审或确认路径。与 `0005 §12.2:536-542`、D6-3/D6-4/D6-5 一致。 |

### 二、`jobs/mod.rs` 这一处改动的副作用

- 只改了 `refresh_guest_from` 的跳过条件与注释：`matches!(workspace.state.as_str(), "creating" | "starting" | "checkpointing")`（`:726-737`）。`refresh_active` 仍把未终态、非 queued 的来宾任务送进来（`:829-841`）；`checkpointing` 的任务只是留到下一轮，不再被写成 interrupted。
- `checkpointing` 目前不是监督器写出的状态（`M1-handson.md:75` 与 `supervisor/mod.rs` 的实际赋值一致；记录格式能识别它，但今天没有写入路径）；因此这处改动不会改变现在的正常路径，只是为已识别的状态补上正确语义。不会引入“任务永远挂着”的新路径：`checkpointing` 结束回到 `ready` 后继续问来宾，转到 `stopped`/`failed` 后照旧记中断。
- `stopping` 仍走中断；`unknown` 仍走中断；`creating`/`starting` 仍跳过。没有发现新的状态分支或调用路径。
- 额外一句：`checkpointing` 期间如果工位一直不回到 `ready`/`stopped`/`failed`，任务会一直等；这是“检查点没有完成”的同一状态，不是新引入的独立挂起；`checkpointing` 不是今天写出的状态。记为建议而非必须。

### 三、§8a 与已有设计

- **D6-3**（判定与确认独立）：第 1 条说审查产出只是建议、不进证据、不进判定；**一致**。
- **D6-4**（确认只能用户在 App 做出）：第 4 条直接引用；**一致**。
- **D6-5**（评审是审批点的不阻塞模式）：第 6 条明确“不是新的评审或确认路径，只往已有事项上添内容，决定仍按 D6-4、D6-5”；**一致**。
- **0005 §12.2**（同一系统用户可绕过工具直接改）：第 3 条现在把“不能动”限定为接口能力，并保留“直接改拦不住、只能发现”；**一致**。
- **0005 §12 的保护边界**：第 5 条补了审查包可能含口令、路径、主机名，云端模型只带最少内容；**方向一致**。
- **`D6-5` 的两种读法**：第 6 条说“只往待确认队列里已有的事项上添内容”，开头又说“往待确认队列里添内容”；读者仍可能问“是给已有事项加注，还是产生新的审查项”。建议写成“只产生同一队列里的审查注记，不新增确认/决定类型；若需要新增事项，仍按 D6-5 的审批点产生”。这不是冲突，是措辞边界。
- **`审查方` 是另一个 agent**：第 3 条已明确它同一系统用户、可直接改、只能发现；没有再把“不能动”写成绝对保证。
- **`审查包` 的读取者**：人、另一个 agent、CI；第 3/5 条覆盖接口与数据；**一致**。
- **`plan D`**：规则检查与只读审查包随待确认队列、模型适配排在 M4 后 M6 前、默认关闭；与 §8a “M4 候选/第三层可不要”一致。**通过。**

### 四、M1-handson 与 M2

- `M1-handson.md:75` 与代码一致：跳过 `creating`/`starting`/`checkpointing`；`stopping`、`stopped`、`failed`、未知记中断；实际写出的五种与 `supervisor` 赋值一致。**通过。**
- `M2-contract.md` 仍只有第 3 行状态变化；`git show HEAD` 的正文 sha256 是 `5c996e6c1e9a…`，与第五轮版本逐字相同。**通过。**

### 五、建议

- 第 5 项测试的“两秒后写标记、四秒后检查”和第 6 项的固定 6 秒等待，在极慢机器上仍有误过风险；建议改成轮询/返回信号（不阻塞本轮结论）。
- §8a 第 6 条与开头“往待确认队列里添内容”的措辞按上文收紧一次，避免“加注”与“新增事项”的两种读法。
- `checkpointing` 若以后真的由检查点路径写出，建议补一个测试确认任务不被中断、检查点完成后仍能继续；当前没有写入路径，记为建议。
- 宿主 `env.up` 占用失败、`env.down` 期间查看、检查点暂停三个测试仍未覆盖；§4 已如实记录。

### 六、结论

**可以进入打包与实机复核。** 两条必须改都已解决；`jobs/mod.rs` 只扩了 `checkpointing` 的跳过，不改变今天写出的五种状态的行为；§8a 与 D6-3、D6-4、D6-5 及 0005 §12.2 一致；`M2-contract.md` 只有状态行变化，正文与第五轮版本相同。剩余是测试时间余量和 §8a 第 6 条措辞的建议，不阻塞。

## 第五轮复核（第二轮实机核对与第二批修复）

对象：`docs/acceptance/M1-handson.md` §5、§6、`target/reports/M1-handson2-cli.md`（第 1–74 条），以及 `awake.rs`、`host/mod.rs`、`host/dashboard.rs`、`shell.rs`、`tests/runtime_host.rs`、`app.js`、`ui/dev/demo.js` 的第二批改动。只读核对；没有运行构建、测试或虚拟机。

### 一、§5 第二轮记录是否写过头

逐条对照原始输出，能从命令原文核对的部分如下。凡是操作方界面自述、没有截图入库的，按“操作方自述”处理。

| §5 说法 | 原始输出核对 | 结论 |
|---|---|---|
| A：任务 `jhb0oeae4q4` 后未查询；界面约半分钟内变为失败 | 第 7 条任务号、退出 0、21:23:54 时间对；之后没有 job 查询，第 4 页明确“没有执行 job status/list/logs/wait”；界面“半分钟”无原始输出 | 命令事实属实；界面时间是自述 |
| D：接管期间 exit 66、stderr 三行；已停止时 exit 75 也显示“没有执行” | 第 9 条 66/三行；第 33 条 `SYSEMBLE_BUSY` exit 75。`REFUSED` 集合含 `SYSEMBLE_BUSY`，所以“没有执行”成立；“显示”是界面自述 | 命令事实属实 |
| E：doctor exit 0、home ok 且保留 `Operation not permitted`、`--json` passed | 第 4、5 条原文完全支持 | 属实 |
| 4（第一轮第 4 项）：交还后不重启 exec 0、65 ms | 第 216–235 条原文支持 | 属实 |
| 9：有工位退出确认、约 7 秒内窗口消失、App/助手不在、通道文件移除、再打开正常 | 第 12–16 条：21:45:01 时 App/助手 pgrep rc=1，`api.sock` 已移除（`app.lock`/`app.log`/`provision.json`/`setup.json` 仍在）；第 36 条 App 51577 重新在。**“7 秒”只有界面自述** | 命令事实属实；时间是自述 |
| 12：kill -9 后 2 秒 App/助手不在、`api.sock` 仍在、重开 history verify 28 行、env up/exec 0 | 第 54 条 App/助手 rc=1；第 56 条 `api.sock` 在；第 60 条 28 行；第 63/64 条 up/exec 0 | 属实 |
| TERM：1 秒内 App 退出、助手退出、`api.sock` 移除、history verify 31 行 | 第 71 条 app gone after 1s；第 72 条助手 rc=1、无 `api.sock`；第 73 条 31 行 | 属实 |
| K：两次测试都留下孤儿 `caffeinate`，10 秒后仍在（第 51–55、68–74 条） | kill -9：第 54 条 4 秒、第 55 条再 8 秒仍 51844，**10 秒成立**。TERM：第 72 条是 App 退出后立即；第 73/74 没有等 10 秒，**只有“仍在”**，没有 10 秒证据 | **写过头**：10 秒只对 kill -9 成立，TERM 没有 |
| K：机器上原有 7 个 ppid=1 的 `caffeinate -i` | 第 15/20/21/29 条原文列出 7 个 | 属实 |
| K：三个用到该项的测试各跑一遍，没有新增 | 第 23–28 条 `job_watch`、`control`、`checkpoint` 三组测试；before/after 同一组 PID | 属实 |
| K：51417 的号码介于 21:23 助手和 21:48 App 之间；那段时间只有上一次运行的 App（21:44 经停止并退出结束），51417 很可能是那一次留下的 | 原始输出只有第 11/36 条的进程号（助手 49087、App 51577）和第 12–16 条 21:45 的检查；**没有 21:48 App 启动时间，也没有 21:44 停止时间**。第 17 条 `ps` 被沙箱拒绝，拿不到 lstart。号码 51417 在 49087 与 51577 之间是数值事实；**时间范围与“只有上一次 App”是推测** | **推测写成接近事实**：应标成“号码在两者之间；启动时间未知，21:48/21:44 来自界面自述，不是命令输出” |
| “正常停止工位时 pid 51721 消失，第 48 条” | 第 48 条列表没有 51721 | 属实 |
| “停止并退出后 App/助手不在、socket 已移除” | 第 13/14/16 条；socket 不在，但 run 目录还有 `app.lock` 等 | 属实（“通道文件”指 socket 时） |

**小结：** §5 的大部分命令行事实准确；两处需要改：K 的“两次都 10 秒后仍在”应改成“kill -9 的 10 秒后仍在；TERM 后仍在但没有等 10 秒”；K 的 21:48/21:44/51417 来历应明确是界面时间与推测，命令输出只能证明 PID 顺序和 7 个既有进程。

### 二、第二批修复 I、J、K、L

#### I：菜单事件只处理一次

- **原因属实，且有框架源码依据。** 当前只在 `shell.rs:139` 装应用级 `on_menu_event`；图标上的处理函数已删除（`create_tray` `:551-562`）。框架源码明确：`TrayIconBuilder::on_menu_event` 注册的是**全局**菜单监听器，它接收应用菜单、窗口菜单和所有托盘菜单；如果在 `Builder`/`AppHandle` 上再注册同一个处理函数，**每个菜单事件会执行两遍**（`界面框架的托盘事件源码:330-339`、`:470-478`）；事件分发在 `app.rs:2752-2769` 遍历全局监听器。所以“原先执行两遍、现在只保留应用级一处”不是仅凭观察的猜测。
- **图标菜单事件仍有人处理：有依据。** 托盘菜单事件进入 `EventLoopMessage::MenuEvent`，`app.rs:2755` 遍历 `global_event_listeners`；应用级监听器就在这个列表里。删除图标自己的监听器不会让事件消失；相反，保留两处才是双执行。
- **测试评价：** `menu_events_are_handled_in_one_place`（`shell.rs:1198-1207`）只是数 `shell.rs` 里 `.on_menu_event(` 的次数。它**不能**证明事件真的被投递、也不能证明应用级监听器覆盖托盘菜单；如果两处都删掉，计数 0 会失败；但如果只把监听器挪到别的文件、或写成不会被触发的分支，计数仍可过。它是“防止再次加回第二处”的回归钉子，不是行为测试。**建议保留，但把真正的结论交给重新打包后的实机点击**；不要用它代替实机验证。没有框架单测能替代。

#### J：快照不再自己变

- **原因属实：** `RuntimeView.started_ms` 原来用 `Instant::now()` 的 `elapsed()`（旧 `host/mod.rs`），每次快照都变；页面在 `app.js:1048` 用 `JSON.stringify([snapshot, ...])` 做重画签名，所以每 1.5 秒都可能整页重画。改为 `SystemTime::now()` 的 epoch 毫秒并在 `DesktopApp` 构造时取一次（`host/mod.rs:207-210`、`:268`），**这个字段本身不再自己变**。
- **副作用：** `started_ms` 的语义从“启动以来经过的毫秒”改为“启动时刻（Unix epoch 毫秒）”。全仓库搜索只有 `RuntimeView` 的构造/测试字面量、UI 的 `demo.js:52`（`3600000`）和 `app.js` 没有读取它；**没有别的使用方受影响**。但 `demo.js` 的 `started_ms: 3600000` 现在会被解释成“1970-01-01 01:00”，不是“启动一小时”；如果以后有界面读它，这个演示值要改。当前无显示，不是本轮必须。
- **快照里其它会自己变的字段：** `DashboardSnapshot` 的 `jobs`、`history`、`errors`、`quit`、`setup` 都可能因真实事件变化；`RuntimeView` 的 `ready`/`components` 也会因状态变化。它们在有真实事件时变化是应该的，不是“自己变”。**没有发现另一个无条件每 tick 变化的字段。**
- **但 J 没有完全修好（必须改）：** `app.js:1048` 的重画签名还包含 `Math.floor(now.getTime() / 60000)`。即使快照逐字节相同，**每跨一分钟仍会整页重画一次**，打开的下拉框/焦点仍会在分钟边界被收起。`a_snapshot_changes_only_when_something_it_shows_changes`（`tests/runtime_host.rs:330-379`）只比较快照，**不经过 `render()`**，所以卡不住这个。J 的现象从“每 1.5 秒”降到“每分钟一次”，但没有归零。
- **快照测试：** `a_snapshot...` 在“空闲”和“一台就绪而无人操作”两种情况下比较 1.6 秒后的两份快照；如果 `started_ms` 改回每次变，第一处比较会失败；启动工位/接管后 `assert_ne` 防止把“永远不变”当成正确。**这个测试对快照是有效的**，但它没有覆盖 UI 的分钟签名，也没有真实虚拟机。

#### K：`caffeinate -i -w <pid>`

- **原因属实：** `caffeinate -i` 作为 App 子进程时，App 被 `kill -9`/`TERM` 直接消失，`Drop` 不执行，`caffeinate` 成为 ppid=1 的孤儿；原始输出第 51–55、68–74 条。**`caffeinate` 的 `-w` 语义由 man 页确认**：等待指定 pid 退出；进程退出后断言释放；`-w` 与 utility 参数同用时被忽略（本次没有 utility，只有 `-i` 和 pid，成立）。
- **改法正确：** `spawn_caffeinate(owner)` 传 `-i -w <runtime pid>`（`awake.rs:41-56`）；正常路径仍由 `Caffeinate` 的 `Drop` 主动 `kill`/`wait`（`:47-52`），**正常停止工位的行为没有变**；异常退出时由 `-w` 自行退出。`AwakeState` 的计数/占用同锁修复也仍在。
- **副作用：**
  - `-w` 绑定的是**运行时进程**；`caffeinate` 会在运行时 pid 消失后退出。如果运行时在 `caffeinate` 启动前退出，`spawn` 可能失败，但这是原有“acquire 失败”路径。
  - 父进程 pid 被复用时，`caffeinate` 可能在理论上等到复用的 pid；目标宿主平台上 `-w` 按 pid 存在性判断，短暂 pid 复用是平台边界，不是本改动的常态。没有在任何验证里构造。
  - 正常路径的 `Drop` 仍杀子进程；`-w` 只多做一层兜底。**没有看到正常路径行为改变。**
- **测试：** `the_assertion_is_tied_to_the_owning_process` 只断言 argv；`the_assertion_ends_when_its_owner_is_killed` 只在 `目标平台条件编译` 编译，**还没有在 目标宿主平台上跑**。后一项用 `sleep` 替身当 owner，不是实际运行时进程；它能验证 `-w` 的平台行为，但不能验证 App 实际 kill 后的子进程归属。**需要实机第三次核对。**

#### L：待处理按时间从新到旧

- `deriveInbox` 现在先过滤 failed/interrupted，再按 `created_at` 字符串降序（`app.js:299-306`）；ISO 8601 字符串可直接比较。`demo.js` 的 `many` 把九条时间改成与 id 顺序不一致（`:134-140`），能暴露不排序；浏览器演示结果与手算一致。**代码方向正确。**
- **没有自动化测试**；`many` 只在演示页。建议把排序抽成纯函数或加一条 UI/无头断言；这不是必须，但第三次实机应看一眼九条的顺序。

### 三、测试是否卡得住 / 哪些不会

| 测试 | 去掉改动会怎样 | 评价 |
|---|---|---|
| `menu_events_are_handled_in_one_place` | 把图标处理函数加回来会变成 2 并失败；把两处都删掉会变成 0 也失败 | **只卡住计数**，不卡事件投递；真正的“点一次记录一条”只能在打包后的 App 里测。 |
| `a_snapshot_changes_only_when_something_it_shows_changes` | 把 `started_ms` 改回每次变，第一处比较失败；把快照改成永远不变，启动/接管后的 `assert_ne` 失败 | **能卡住快照**；不卡 `render()` 的分钟签名，不覆盖真实虚拟机字段。 |
| `the_assertion_is_tied_to_the_owning_process` | 改回 `-i` 不带 `-w` 会失败 | 只卡 argv，不卡行为。 |
| `the_assertion_ends_when_its_owner_is_killed` | 改回 `-i` 时主人被杀后 caffeinate 不退出，测试会失败 | 只 目标平台；用 `sleep` 替身，不是运行时；尚未跑。 |
| L 无测试 | 把排序去掉，没有测试失败 | 需要演示页/实机看。 |

### 四、§6 “没有做的 / 没有跑过的”是否说全

已说：I 的实机点击、J 的真实虚拟机快照、K 的 目标平台 测试、重新打包和第三次实机、L 只有浏览器演示。**没有说全的是 J 的分钟重画**：§6 只说“真有变化时下拉框仍会收起”，没有说**即使没有真实变化，跨分钟仍会重画**；这是 J 修复不完整，不是“没有做的”。另外 §6 没提 `menu_events...` 只数源文件、不能证明投递；这属于实机验证范围，但应写明测试局限。

### 五、M（退出时停工位、记录没有一条）

对照 `docs/plan/M1-contract.md:218-226`（K11）和 `docs/design/0005-architecture-design.md:503-514`：承诺是**每个非只读的请求**写一行，**不是每个内部状态变化**。App 的“停止并退出”是用户关闭应用时的内部 shutdown，不是 agent 发出的请求；它没有经过 `env.down` 的请求路径，因此**不算违反已有操作记录承诺**。问题在于可读性：只读记录的人会看到 `env.up` 之间没有停止，不知道为什么又起来。**建议记为后续事项**（M4 的审计/生命周期事件，或 App 的 system 记录），**不在 M1 结论前必须补**。如果本轮要让记录解释 shutdown，需要新增一种记录语义，不能只靠现有“请求”承诺推出。

### 六、M1 下结论前必须修 / 可以随后

**必须修：**

1. **J 的分钟重画。** `app.js:1048` 的签名仍含 `Math.floor(now/60000)`，全页每分钟重画一次，打开的下拉框/焦点仍会在分钟边界被收起。要么把分钟从全页签名里去掉、只局部更新相对时间，要么在重画时保留打开的控件与焦点；并补一个能覆盖 `render()` 的测试。`a_snapshot...` 只比较快照，不能替代。
2. **§5.3 K 的两处写法。** 把“两次都 10 秒后仍在”改成“kill -9 的 10 秒后仍在；TERM 后立即仍在，没有等 10 秒”；把 21:48/21:44/51417 的来历明确标为界面时间与推测，命令输出只能证明 PID 顺序和 7 个既有进程。

**可以随后：**

- I 的实机点击（不是代码问题；框架源码已证明原因和修法）。
- K 的 目标平台 `-w` 测试与真实 kill -9/TERM 的孤儿检查；这是第三次实机必须做，但代码方向已对。
- L 的排序测试/实机九条顺序。
- M 的生命周期记录，记为后续事项。
- `demo.js` 的 `started_ms: 3600000` 语义与 `started_ms` 新含义不一致；当前没有界面读取，随后改。
- F、第一轮的 G/H、程序坞 退出与注销（程序坞 仍需一次授权；注销留 M4）。

### 七、第三次实机核对至少要看

1. **I：** 打包后点一次“接管 dev”“交还 dev”“退出 Sysemble”，记录各只出现一条；菜单栏计数/标签不变；应用菜单退出仍正常。这是唯一能证明事件投递的检查。
2. **J：** 设置页把语言/外观下拉框打开并停留 **超过 5 秒、跨一个分钟边界**，确认不被收起、焦点不丢；再切浅色/深色/English，确认立刻生效。另开一台真实工位，确认没有任务变化时页面不重画（或至少不丢焦点），并看 `started_ms` 不再驱动重画。
3. **K：** 工位运行且有后台任务时，分别 `kill -9` 和 `TERM` App；检查新的 `caffeinate -i -w` 在 App 消失后自行退出（10 秒内），不产生新孤儿；正常“停止并退出”仍收掉子进程。机器上原有 7 个孤儿是否清理由用户决定，不要擅自杀。
4. **L：** 待处理里九条失败任务按时间从新到旧；去掉排序的对照不必再做，但九条顺序要看。
5. **第一轮未做项：** 程序坞 图标退出（需要授权）、全新账号/系统首次打开拦截（仍留 M4）、注销（M4）。
6. **F：** 关窗/重新激活后空白窗口是否仍出现，记录 1.2 秒/4.2 秒的复现；这是未定原因，不作为必须修，但要看。
7. **M：** 是否接受“shutdown 不写请求记录”的现状；若用户要求可读，再定后续记录方案。
8. **回归：** `env up`/`env exec`/`env status` 的退出码，`history verify` 行数，`job list` 中断状态；确认第二批改动没有破坏原有 CLI。

### 八、结论

**需要先改（列出条目）：**

1. **J 的分钟重画**：`app.js:1048` 的签名仍每分钟变一次，J 只从 1.5 秒降到 1 分钟，没有消除“下拉框/焦点自己丢”。
2. **§5.3 K 的写法**：10 秒只对 kill -9 成立，TERM 没有等 10 秒；21:48/21:44/51417 的来历是界面时间与推测，不是命令原文。

I、K、L 的代码方向正确；`menu_events...` 测试只卡注册次数，真正的 I 验证要靠打包后点一次；K 的 目标平台 行为要靠第三次实机。M 不违反“每个非只读请求一行”的承诺，记为后续事项。F 与第一轮的 程序坞/注销仍按原计划留到后续。上述两条修完后，第二批修复可以进入打包与第三次实机核对。

## 第六轮复核（第二轮记录与第二批修复，R6）

对象：`apps/desktop/ui/logic.js`、`apps/desktop/ui/app.js`、`apps/desktop/ui/index.html`、`apps/desktop/ui-tests/logic.test.js`、`.github/workflows/ci.yml`、`docs/acceptance/M1-handson.md` §5.3 K / §6，以及 `第二次平台检查报告`。只读核对；Node 测试在 `/tmp` 的临时副本里跑过，源文件未改；没有运行任何 cargo 命令。

### 一、分钟重画（J）

#### (a) 设置页有没有相对时间

`renderSettings`（`app.js:890-1010`）只显示健康检查、语言/外观下拉、版本、参考构建入口、socket/home 详情；**没有调用 `I.relative`，也没有 `now` 参数**。`renderShell`（`:399-429`）只写总体摘要、待处理计数、健康徽标、导航高亮和旧快照提示；**没有相对时间**。`renderQuit` 也没有相对时间。全文件 `I.relative` 只出现在待处理条目、工位任务/记录、记录页（`:297/316/608/648/664/691/786`），都不在设置页路径上。**所以 settings 不算分钟是成立的。**

#### (b) builder 不算分钟是否合理

`builder.js` 只显示构建任务的 `status.started_at` 绝对时间（`:717`），没有 `I.relative`；参考构建页的更新走自己的轮询/DOM，不调用主窗口 `render()`。**builder 没有需要按分钟更新的文字，不算分钟合理。**

#### (c) render() 还有没有别的空闲强制重画

- `start()` 里两个定时器：`setInterval(refresh, POLL_INTERVAL_MS)` 每 1.5 秒取快照，正常路径调用 `render(false)`（`app.js:1178-1187`）；`setInterval(() => render(false), 30000)` 每 30 秒给相对时间一次机会（`:1343-1345`）。**都不是强制重画。**
- `refresh()` 只在第一次进入 `stale` 时调用一次 `render(true)`（`:1183`、`:1193`）；之后的失败不再强制；恢复时只 `render(true)` 一次。**不是周期性的。**
- 其余 `render(true)` 都在用户动作/事件上：切视图、选工位、展开、命令面板、动作完成、退出事件、脚本加载（`:106`、`:514`、`:732`、`:766`、`:809`、`:920`、`:962`、`:1073`、`:1087`、`:1089`、`:1122`、`:1132`、`:1184`、`:1193`、`:1383`、`:1388`）。`setTimeout` 的停止确认只在 `armStop` 后触发一次；toast 定时器只隐藏提示，不调用 `render`。
- `builder.js` 的轮询只改 builder 自己的 DOM；没有回到主 `render()`。

**结论：除两个 `render(false)` 定时器外，没有无人操作时的强制重画。** settings/builder 现在不会因分钟自己重画；inbox/stations/log 仍每分钟重画一次（这是为相对时间保留的）。

#### (d) 五项测试是否卡得住

源文件 `node --test apps/desktop/ui-tests/logic.test.js`：**5 passed / 0 failed**。在 `/tmp` 副本里逐个改坏后再跑：

| 改坏 | 结果 |
|---|---|
| 把 `settings`/`builder` 也放进 `CLOCKED_VIEWS` | 第 1 项失败（4 passed / 1 failed） |
| 去掉 `newestFirst` 的排序 | 第 5 项失败 |
| 从 `redrawKey` 去掉 `inboxIds` | 第 3 项失败 |
| 把分钟固定成 0 | 第 2 项失败 |

四项改坏各自被对应测试抓住；第 4 项（同一输入同键）和原文件都通过。**测试本身不恒真，能卡住四个决定。**

#### (e) 测试不经过 render()，够不够

**不够当作完整的自动化回归。** `logic.test.js` 只验证纯函数；如果以后有人在 `app.js` 里删掉 `logic.redrawKey`、传错 `view`/`inboxIds`、或把 `redrawKey` 换成旧签名，五项测试仍会全过。操作方的无界面浏览器核对是可引用的手工证据，但方法没有入库，CI 不能重跑；`§6:166` 已如实写明。**最小补充**：把“`render()` 用 `logic.redrawKey` 且传入当前 view、inboxIds、nowMs”做成一条可自动执行的检查（源码断言也比没有强，最好是无头页面测试）；**在此之前的兜底只能是第三次实机**。这不阻塞代码方向，但不能再把“五项测试”说成覆盖了页面行为。

#### (f) CI 写法

`.github/workflows/ci.yml` 在 Linux 作业的 `cargo test` 后加了：

```
- name: Desktop window logic tests
  run: node --test apps/desktop/ui-tests/logic.test.js
```

`ubuntu-latest` 自带 Node（用于 Actions 运行时），`node:test` 在 Node 18+ 可用；仓库根目录执行路径正确，`logic.js` 是 CommonJS 兼容的导出，测试用 `require("../ui/logic.js")`。**这一步可以跑。** 建议加 `actions/setup-node` 固定主版本，避免 runner 的 Node 升级/降级带来差异；这不是必须。

### 二、§5.3 K 的新措辞

- **10 秒只对 kill -9 成立：已改对。** 原文第 54 条 4 秒、第 55 条再 8 秒仍 51844；TERM 没有 10 秒等待。
- **“约 20 秒后”仍然没有命令依据。** 第 70 条 21:55:47 发 TERM；第 72 条只写 App 1 秒内退出、助手退出、52058 仍在；第 73 条通过 CLI 重新拉起 App，第 74 条新 App 52119 与 52058 仍在。**第 73/74 条没有时间戳**，无法证明“约 20 秒后”。应写成“之后通过 CLI 重新拉起时又看到它一次；中间隔了多久没有记录”，或补一个时间戳；现在这句仍是**推测**。
- **7 个进程的来历已拆对。** 命令输出支持的只有：三个测试各跑一遍没有新增；51417 的号码在 49087（助手）与 51577（后来 App）之间；第 17 条 `ps` 被拒绝。21:23/21:44/21:48 已明确标为界面自述和推测；**这部分改好了**。
- **§6 与报告的数字：** 第二次平台检查报告 写的是工作区 **585 passed / 0 failed / 2 ignored**、桌面 **150 passed / 0 failed / 2 ignored**、awake 两项连跑 5 遍每遍 2 passed、snapshot 3 遍、caffeinate 7 个不变。`M1-handson.md:175` 的 585/2、150/2、K 5、snapshot 3、7 个全部对得上。**但 `§6:169` 还写着 K 的 目标平台测试“还没有在 目标宿主平台上跑过”，与 `§6:175` 和报告矛盾**；应删掉/改成“第一版在 目标平台 跑过 5 遍，J 第二处之后还要重跑”。

### 三、M1 结论前必须修 / 可以随后

**必须修：**

1. **`M1-handson.md:139` 的“约 20 秒后”**没有命令原文时间戳支持；改成“在重新拉起 App 时又看到一次，间隔未记录”，或补时间。K 的 10 秒部分已正确。
2. **`M1-handson.md:169` 与 `:175`/`FIX2` 矛盾**：前者说 K 的 目标平台测试没跑过，后者和报告说已跑 5 遍。改掉这句陈旧的“没有在 目标宿主平台上跑过”，把“J 第二处之后还要再跑”留下。

**可以随后：**

- J 的自动化测试只测纯函数；补一个 `render()` 接线检查或无头页面测试（当前靠手工浏览器 + 第三次实机）。
- J 的 inbox/stations/log 仍每分钟重画一次，键盘焦点停在这三页上仍可能丢；这是保留相对时间的代价，第三次实机记录即可。
- I 的实机点击、K 的真实 kill/TERM 孤儿检查、L 的九条顺序、M 的生命周期记录，按原计划第三次实机/后续。
- CI 固定 Node 主版本；`demo.js` 的 `started_ms: 3600000` 旧值。
- F、第一轮的 G/H、程序坞退出与注销。

### 四、第三次实机至少要看

1. **I：** 点一次接管/交还/退出，记录各只一条；菜单栏计数/标签正常。
2. **J：** 设置页语言/外观下拉框打开超过 5 秒并跨过整分钟，不被收起、焦点不丢；切浅色/深色/English 正常；真实工位无变化时快照不重画；inbox/stations/log 的分钟更新仍正常。
3. **K：** 有后台任务时分别 kill -9/TERM，新的 `caffeinate -i -w` 在 App 消失后 10 秒内自行退出，不产生新孤儿；正常停止并退出仍收掉子进程；原有 7 个不动。
4. **L：** 九条失败任务从新到旧。
5. **F：** 关窗/重新激活后的空白窗口。
6. 程序坞退出、注销、全新账号按原计划留到后续。
7. **M：** 是否接受 shutdown 不写请求记录的现状。
8. CLI 回归：退出码、`history verify` 行数、`job list` 中断状态。

### 五、结论

**需要先改（列出条目）：**

1. `M1-handson.md:139` 的“约 20 秒后”改为没有具体间隔的“重新拉起时又看到”，或补时间戳；命令输出只能支持“立即仍在”和“后来重新拉起时仍在”。
2. `M1-handson.md:169` 的“K 的 目标平台测试还没有跑过”与 `:175` 和 第二次平台检查报告 矛盾；改成已跑 5 遍，保留 J 第二处之后还要重跑。

J 的 `logic.js` 五项测试、四项改坏、CI 步骤都成立；设置页不显示相对时间、builder 不算分钟、没有 idle 强制重画，均已核对。K 的 10 秒和 7 个进程来历已改对；只剩 20 秒这句与 §6 的陈旧矛盾。两条记录修完，第二批修复可以进入打包与第三次实机核对。

## 第七轮复核（R7：第三次实机、第六项测试与 M1 结论回写）

对象：`docs/acceptance/M1-handson.md` §5.3 K、§6、§7，`target/reports/M1-handson3-cli.md`（23 条）、`target/reports/M1-repackage-3.md`、`apps/desktop/ui-tests/logic.test.js` 第六项。只读核对；Node 测试在 `/tmp` 副本里跑过，未改源文件；没有运行 cargo。

### 一、第六轮两条记录是否已解决

**两条都已解决。**

- `M1-handson.md:139` 已写入“`TERM` 那次只在 App 退出后立刻查了一遍、以及之后 App 被重新拉起时又看到它一次（间隔没有记录）”，不再写“约 20 秒后”；与第 70–74 条只有第 70 条时间戳、后续没有时间戳一致。
- `M1-handson.md:169` 已写入“后一项在 Linux 上不编译；在目标平台单独连跑了 5 遍，每遍都过”，与 `:175` 和第二次平台检查报告一致；不再写“还没有跑过”。
- 第六轮要求只改这两处，没有引入新的不一致。

### 二、第六项测试是否如其所说

`logic.test.js` 第六项（`:62-79`）读 `app.js`、`index.html` 源码，断言：

- `logic.redrawKey(` 在 `app.js` 只出现一次；
- `logic.newestFirst(` 只出现一次；
- `app.js` 里没有第二个 `Math.floor(now.getTime() / 60000)`；
- `index.html` 里 `logic.js` 在 `app.js` 之前。

源文件 `node --test apps/desktop/ui-tests/logic.test.js`：**6 passed / 0 failed**。在 `/tmp` 副本里：

| 改坏 | 结果 |
|---|---|
| 删掉 `app.js` 的 `logic.redrawKey(` | 第六项失败（5 passed / 1 failed） |
| 把 `index.html` 的 `logic.js` 移到 `app.js` 之后 | 第六项失败（5 passed / 1 failed） |

**这一项确实能卡住“页面是否还在用这些判断”的源码接线**，比只有纯函数测试强。它仍是源码断言，不执行 `render()`；运行时的 DOM 行为由操作方的无界面浏览器记录与第三次实机补充。**这个限制 §6 已写明，够了，不再要求补无头浏览器测试。**

### 三、§7 与命令原文

能从 `M1-handson3-cli.md` 核对的事实：

| §7 说法 | 原文 |
|---|---|
| 入口摘要前缀 `8acb8d68eb13…` | 第 2 条 `8acb8d68eb13734b`，对。 |
| 包内主程序/CLI/助手摘要、512.2 MiB、741 通过 | `M1-repackage-3.md`：`5f8f5bbf…`、`8acb8d68…`、`c24e7124…`、512.2 MiB、741/0/4，全部对。 |
| 一开始 App 不在、`caffeinate` 7 个 | 第 5 条；对。 |
| `env up`/`env exec` 退出 0，history 33 行 | 第 6/7/8 条；对。 |
| I：33→35 行，正好多两条 | 第 8 条 33、第 11 条 35；对。 |
| 两次信号的完整参数与 PID | A：App 76978，`77120 caffeinate -i -w 76978`，01:25:52 kill -9，t+1s 77120 gone；B：App 77165，`77196 caffeinate -i -w 77165`，01:26:08 TERM，t+1s 77196 gone。对。 |
| 两次后只剩基线 7 个 | A 01:25:55 与 B 01:26:10 的列表都是 7 个；对。 |
| 正常退出后 77270 消失 | C 01:26:12 的 77270，以及第 20 条 01:27:41 的 7 个列表；对。 |
| 通道文件移除 | 第 20 条 run 目录只剩 app.lock/app.log/provision/setup，socket 不在；对。 |
| 最后 40 行、链完整 | C 段 40 行；对。 |
| F 本轮没出现、程序坞没做成 | 界面自述；无命令旁证；按自述。 |

**§7 写过头或对不上的地方：**

1. **`§7.1` 的“强杀和 TERM 之后 `history verify` 都是 0，最后 40 行”没有原文支持。** A 段的 35 行是**强杀之前**的 `history verify`；B 段 TERM 后没有 `history verify`；40 行是 C 段恢复现场之后的。原文只能证明强杀前 35 行、最终 40 行，**不能证明两次信号之后各查过一次**。应改成“强杀前 35 行；恢复现场后 40 行；TERM 后没有单独查 `history verify`”。
2. **`§7.1` 的“行数与做过的事对得上：35 行之后做了三次后台命令、两次启动”**：三次后台命令是 A 的 job、B 的 detach、C 的 detach；两次启动是 B/C 的 `env up`。这与 40 行一致；**这部分对**。
3. 其余命令行事实（33/35/40、两份 PID/参数、1 秒消失、7 个基线、77270、socket、入口摘要、重打包 741）都对。
4. 界面项（I 的两条记录只有操作方记录，history +2 是旁证；J 的 02:23→02:24；L 的六条；退出约 8 秒；F；程序坞）都是操作方自述，**无法独立复核**；I 的历史 +2、退出的 40 行等旁证与自述不矛盾。

### 四、M1 结论回写

`M1.md` 已回写：

- 文首结论行改为“有条件通过（三次复核及三轮界面核对后）”。
- 原 2026-12-03 状态段替换为 2026-12-04 状态段：A/B/C/D/E/I/J/K/L 已修并在真实 App 上复核；F/G/H/M/侧栏未修；§9 第 4/7/8/11/12 通过，2/3/5/6/9/10 部分，1 未做。
- 在 §9.1 之后新增 **§9.2 三轮核对后的最终状态**：12 项逐项状态、A–M 处置、仍未核对的条件，以及“不构成条件”的 F/G/H/M/侧栏。
- 未改与 §9 无关的已有内容；只改了文首结论行和 §9 结构。

**M1 的独立结论：维持“有条件通过”，不能改为“通过”。** 条件不是操作方 §7.2 说的只有“程序坞退出、注销、全新账号/首次打开拦截”三项；我另外保留：

- 第 2 项的 `skill`/安装卡；
- 第 3 项的超过 7 条折叠与两种“读不到状态”提示；
- 第 5 项的启动中/检查点中无停止按钮；
- 第 6 项的错误详情；
- 第 9 项的程序坞退出与注销；
- 第 10 项的估算/对比/构建三步；
- 第 1 项的全新账号与系统首次打开拦截。

F（窗口空白，原因未定）、G（结束时间）、H（文案）、M（退出停工时无记录）、侧栏文字可选中都不作为 M1 条件：F 无稳定复现，G/H 是小项，M 不违反 K11 的“每个非只读请求一行”承诺，侧栏是后续小项。

### 五、结论与可否提交推送

**第七轮结论：** 第六轮两条记录已解决；第六项测试能卡住源码接线；第三次实机的 I/J/K/L 结论成立；§7.1 还有一条“强杀/TERM 后各查 history”的过度表述；M1 应维持有条件通过。

**仍须改：**

1. `M1-handson.md` §7.1 的“强杀和 TERM 之后 `history verify` 都是 0”改为“强杀前 35 行；恢复现场后 40 行；TERM 后没有单独查 history verify”。

**这批改动可以提交推送，但不要在提交说明或验收结论里写成 M1 已通过。** 代码侧 A、B、C、D、E、I、J、K、L 的修复已在真实 App 上复核；M1 仍是“有条件通过”，条件见 `M1.md` §9.2。上述记录改完后，M1 的文档与代码/命令原文一致；程序坞退出、注销、全新账号/首次打开拦截及 §9.2 列出的其他未测分支留到下一次实机/M4。
