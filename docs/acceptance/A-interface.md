# A7 独立验收：M1 收尾的界面重做

- 验收角色：独立验收（未参与界面重做）
- 日期：2026-12-02
- 仓库：`/Users/yiao/Documents/linux软件设计框架/sysemble`，HEAD **`c0ee2c373e5eac67827f920869d5f2de7b01f750`**
- 被验收对象：`apps/desktop/ui/{index.html,style.css,app.js,i18n.js,builder.js,dev/demo.js}` 与 `apps/desktop/src-tauri/src/shell.rs`
- 规范：[`docs/design/0007-app-interface.md`](../design/0007-app-interface.md)（§2、§4–§7、§9、§11、§12）
- 判定原则：不采信实现方报告；结论来自本次实际执行的命令与对代码的阅读。验收方只在仓库自带的冒烟脚本中启动 App；没有启动浏览器，没有做界面脚本、辅助功能或截屏。

## 1. 结论

**有条件通过。**

- 自动化可验的部分通过：桌面 crate 的 fmt/clippy/test、打包、三个冒烟脚本、缓存目录不变、打包内的当前界面确认、字段/枚举/i18n/元素 ID 的静态核对、菜单模型测试都通过。
- 条件一：**用户按更新后的 `M1.md` §9 亲手点按新界面**（尤其是接管/交还、两步停止、⌘K、中英文/浅深色、菜单栏菜单、退出确认、参考构建、待处理出现/消失）。这些项无法由本次无浏览器、无界面脚本的验收替代。
- 条件二：**7 条应修**（见 §9.2，尤其第 1–4 条）在最终交付前修复，或由主脑明确接受为已知问题；**7 条建议**（§9.3）可排期。应修项不构成阻塞，但会让界面在边界情形下误导或漏事项。

阻塞：**0 条**。

## 2. 范围与完整性

### 2.1 工作树

`git status --short`：

```text
 M apps/desktop/src-tauri/src/shell.rs
 M apps/desktop/ui/app.js
 M apps/desktop/ui/index.html
 M apps/desktop/ui/style.css
 M docs/plan/PROGRESS.md
?? apps/desktop/ui/builder.js
?? apps/desktop/ui/dev/
?? apps/desktop/ui/i18n.js
?? docs/design/0006-nodes-stages-and-review.md
?? docs/design/0007-app-interface.md
?? docs/plan/M-task-plan-v2.md
```

`git diff --stat`：`5 files changed, 2601 insertions(+), 2833 deletions(-)`；未跟踪的新 UI 文件与设计/计划文档不在 stat 中。

符合任务限定的范围：`apps/desktop/ui/**`、`apps/desktop/src-tauri/src/shell.rs`、`docs/plan/PROGRESS.md`、`docs/design/0006-nodes-stages-and-review.md`、`docs/design/0007-app-interface.md`、`docs/plan/M-task-plan-v2.md`。`Cargo.toml`/`Cargo.lock` 的 diff 为 0；没有文件被删除（`git status` 无 ` D`）。

### 2.2 测试的去向

改动前 `shell.rs` 的测试模块只有 `state_and_owner_labels_are_human_readable` 一条。该测试**仍在**（`shell.rs:1012`），但原来对 `owner_label(User) == "you"`、`owner_label(AgentToUser) == "handing over"` 的断言已不适用：重做后菜单只显示动作行（接管/交还）或不可点的状态行，不再显示 owner 文案。现在同一测试改为断言 `state_text(Ready, En) == "ready"`、`state_text(Starting, Zh) == "正在启动"`，并用菜单模型断言 ready+user 显示 `Hand back dev`。没有测试被删除。

新增菜单测试共 8 条（`shell.rs:900-1052`）：0 台、ready+agent/user、agent_to_user、忙状态、stopped/failed 不列、按名字排序、默认语言、`zh/en` 校验。见 §8 对覆盖空档的说明。

### 2.3 措辞与外部资源

- UI 文件（HTML/CSS/JS）中没有模型、AI 工具或厂商名字；没有外部网址、远程字体、远程脚本或远程样式。`index.html` 只加载同目录的 `i18n.js`、`app.js`、`builder.js`。
- JS 里的 SVG 命名空间常量只用于 `createElementNS`，不是会发起请求的地址；`dev/demo.js` 也不引用外部资源。
- `docs/design/0007-app-interface.md` §3 把几个产品/软件作为借鉴来源列出。它们是设计讨论中的产品名，不是界面运行时的远程资源；如果“新增文档中不得出现厂商名字”的规则也覆盖设计文档，这一段是唯一需要主脑确认的地方（**建议 S14**）。

## 3. 构建与运行

### 3.1 桌面 crate

在 `apps/desktop/src-tauri`：

| 命令 | 退出码 | 结果 |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | 无输出 |
| `cargo clippy --all-targets -- -D warnings` | 0 | 通过 |
| `cargo test` | 0 | **143 passed / 0 failed / 2 ignored** |

日志：`/tmp/acc-a7-fmt.log`、`/tmp/acc-a7-clippy.log`、`/tmp/acc-a7-test.log`。

### 3.2 打包

执行 `apps/desktop/scripts/package-dev-app.sh`，退出 0。产物 `apps/desktop/dist/Sysemble.app`：

- 大小 **536,993,792 B（512.1 MiB）**；
- 签名：**ad-hoc**，`TeamIdentifier=not set`，`Signature=adhoc`；`xcrun stapler validate` 报没有 stapled ticket（未公证）；
- `bash engine/vm/bundle/package-macos.sh --verify apps/desktop/dist/Sysemble.app`：退出 0，`verify: OK`。

**当前界面是否进入了包：** 包内没有单独的 UI 文件；`frontendDist` 的界面被嵌进 `Contents/MacOS/Sysemble`。我做了两项独立确认：

1. 冒烟脚本 `smoke-app.sh` 现场用当前工作树重新打包并启动，`app.log` 里有 `window page polled` 与 `set_language request: zh` / `set_language applied: zh`；改动前的 `app.js` 没有 `set_language` 调用（`git show HEAD:apps/desktop/ui/app.js | grep -c set_language` 为 0），所以这证明被启动的是新界面。
2. 把 `apps/desktop/dist/Sysemble.app` 与 `smoke-app.sh` 现场打出的包都去掉签名后逐字节比较：`cmp` 相等，sha256 都是 `f128c6296268626a2a5d87792b23bef188aa1f32c485298a305cef5412fd69f9`。因此交付的 `dist` 包与冒烟看到的当前界面是同一个二进制。

这不是“直接对比包内 UI 文本”（界面在二进制里被压缩嵌入，无法直接 `cmp`）；它证明的是“dist 包 = 当前源代码现场构建的包”。

### 3.3 三个冒烟

| 脚本 | 退出码 | 结果 |
|---|---:|---|
| `smoke-app.sh --keep` | 0 | 后台启动无窗口、第二次打开出现主窗口、页面轮询 IPC、工位/控制路径、正常退出、位置/缓存不变；PASS |
| `smoke-package.sh apps/desktop/dist/Sysemble.app --keep` | 0 | 自包含安装、doctor **18 项通过/0 失败**、CLI 链接、指南、自动拉起、安全栅栏；PASS |
| `smoke-cache-redirect.sh apps/desktop/dist/Sysemble.app` | 0 | 正常窗口启动后 系统 WebView 缓存落在临时 HOME；真实缓存目录元数据不变；PASS |

**页面轮询与 `set_language`：** `/tmp/acc-a7-smoke/app-home/run/app.log` 记录：

```text
window shown
window page polled
set_language request: zh
set_language applied: zh
```

这说明页面确实调用了 `set_language`，且命令完成；菜单文字本身没有在本次做视觉确认（见 §10）。

**真实缓存目录：** 冒烟前后均为主目录 mtime **1796104265**、`ls -la` **4** 项；与任务给的基线一致；三个冒烟脚本自己的 `real_state`/`real_cache_state` 也通过。

## 4. 界面与数据的契合（代码核对）

快照的类型在 `apps/desktop/src-tauri/src/host/dashboard.rs`，序列化名字与 `app.js` 的读取如下：

| 界面读取 | Rust 来源 | 结论 |
|---|---|---|
| `snapshot.runtime.ready/socket/home/app_version/components/missing` | `RuntimeView` | 字段一致；`components`/`missing` 的 `kind`、`found`、`path`、`detail` 一致 |
| `snapshot.stations[].list.name/state/address/owner/session/memory_mb` | `EnvListItem` | 一致；`address` 为 `Option`，界面用 `||` 回退到 `status.address` |
| `snapshot.stations[].status.id/state/ready/address/cpus/created_at/image/warnings/helper.paused` | `EnvStatusResult`/`HelperStatus` | 一致；`status` 失败时用 `status_error`，不阻塞整页 |
| `snapshot.setup.image.status/percent/version/error` | `ImageInstallView` | 一致；`status` 的 5 个变体（ready/installing/installed/unavailable/failed）都有分支 |
| `snapshot.setup.provision.cli_link.status/message/path` | `LinkOutcome` | 一致；`LinkStatus` 的 created/updated/unchanged/user_owned/error 都有分支 |
| `snapshot.setup.provision.skills[].id/status/message` | `SkillOutcome` | 一致；`SkillStatus` 的 installed/updated/unchanged/missing_parent/user_owned/error 都有分支 |
| `snapshot.jobs[].job/kind/state/env/created_at` | `JobSummary` | 一致；`JobState` 的 6 个变体都有 `job.*` 文案 |
| `snapshot.history[].seq/ts/actor/method/target/result/summary/duration_ms` | `HistoryRecord` | 一致；`Actor` 的 agent/user/system 三值都有 `who.*` |
| `snapshot.quit.plan.running_envs/running_jobs` | `QuitPlan` | 一致 |

**枚举覆盖：**

- 工位状态 7 个（creating/starting/ready/stopping/stopped/failed/checkpointing）均有 `state.*`；界面额外有 `state.paused`（由 `helper.paused` 推导），不是 Rust 枚举。
- 所有者 3 个（agent/user/agent_to_user）均有 `owner.*`。
- 任务状态 6 个（queued/running/succeeded/failed/cancelled/interrupted）均有 `job.*`。
- 组件种类 3 个（helper/base_image/guest_tool）均有 `check.*`。
- 镜像安装 5 个、链接 5 个、指南 6 个状态均有分支；未发现缺变体导致直接显示键名的情况。未知方法在记录页走 `op.other` 回退。

**i18n：** 中文和英文的键集合相同（各 210 个真实文案键；解析脚本把 `zn-CN` 语言标签当成差异是误报，已人工排除）。`index.html` 的 33 个 `data-i18n*` 键全部有定义；`app.js` 的字面量和按 `state.*`/`owner.*`/`job.*`/`op.*`/`check.*`/`who.*`/`toast.*`/`palette.*`/`health.*` 拼出的键都有定义；中英文占位符 `{}` 一一对应。

**元素 ID：** `app.js` 用到的 26 个 `$("id")` 全部在 `index.html`；`builder.js` 的 32 个 `getElementById` 全部存在。

## 5. 安全

- 运行时文字（工位名、错误、记录摘要、警告）只经 `textContent`、`h(..., {text})`、`h(..., {title})` 等文本/属性路径进入页面；`h()` 不解析 HTML。
- 在 `apps/desktop/ui/*.js`、`index.html`、`dev/demo.js` 中没有 `innerHTML`、`insertAdjacentHTML`、`outerHTML`、`eval`、`new Function`、拼出来的事件属性。
- `dev/demo.js` 只在 `!invoke && ?demo=` 时动态加载（`app.js:1300`）；真实 App 有 `window.__TAURI__` 桥，`invoke` 非空，**`?demo=` 不会加载它**。普通浏览器无桥时才加载；这符合 0007 §12。
- `builder.js` 的 `el()` 也只用 `textContent`；没有不安全的 HTML 注入点。
- 没有新增依赖：`Cargo.toml`/`Cargo.lock` 无 diff。

## 6. 行为（读代码）

| 项 | 代码事实 | 判断 |
|---|---|---|
| 停止两次点击 | `STOP_CONFIRM_MS=4000`；第一次 `armStop`，第二次 `runStationAction(name,"down")`；定时器复位 | 有；未见绕过 |
| 动作进行中禁止再触发 | `ui.pending` 使工位按钮 disabled，`runStationAction` 开头再次检查 | 有；但 `cancelJob` 未纳入同一 pending 锁 |
| 轮询不重入 | `polling` 布尔；`refresh` 在 await 期间再次调用直接返回 | 有 |
| 退出确认默认焦点 | `renderQuit` 首次打开时 `$("quit-cancel").focus()`（「继续运行 / Keep running」） | 有 |
| 快照失败 | `refresh` 的 catch 每 1.5 秒调用 `showFailure`；错误 toast 不自动消失，关闭后下一次轮询又打开 | **问题 S2** |
| 参考构建延迟启动 | `builder.js` 的 `ensureStarted()` 只在 `go("builder")` 时调用；读规格/探测引擎都在 `ensureStarted` 内 | 有；`?view=builder` 初始路由是例外（S10） |

## 7. 对照 0007 的密度与取舍

### 7.1 §6 密度

| 规则 | 代码/现象 | 结论 |
|---|---|---|
| 一屏 1 个主操作 | 主窗口的待处理、记录、设置基本如此；但参考构建同一屏同时有三个 `.button.primary`：读取、检查、构建（`index.html:78/98/130`） | **不符合**（S5） |
| 列表一行 2 行文字 | 待处理标题+副标题；工位行名字+状态 | 符合 |
| 一句状态 ≤20 汉字 | 工位状态一句话较短；部分成本/说明文案更长，但不是状态行 | 基本符合 |
| 列表默认 7 条，其余“显示更多” | 待处理只渲染 `slice(0, LIST_LIMIT=7)`，**没有“显示更多”**，>7 条时后面的条目不可见；记录页默认 `LOG_PAGE=20`，不是 7 | **不符合**（S1、S5） |
| 一屏数字 3 个以内 | 主视图数字很少；设置健康展开后可有多个 | 基本符合 |
| 等宽字体只用于详情 | 设置里的 SSH/路径进 `details`；但错误 toast 的 `.code` 显示原始错误码（`app.js:1028/1044`） | **不符合**（S3） |
| 颜色同时有图标或文字 | 状态、任务、健康都有图标/文字；颜色不单独承载语义 | 符合 |

### 7.2 §11 取舍与承诺

- 原生菜单代替自绘面板：`shell.rs` 的 `tray_menu_model` + 原生菜单实现，符合 §11。
- “正在做什么”只列正在运行的任务：`stationDetail` 只列 `ACTIVE_JOB`；没有伪造任务输出或自检数字，符合“拿不到的不显示”。
- 主窗口不能启动工位：`stationActions` 只有接管/交还/停止，没有启动；文案说“agent 需要时会重新启动”，与运行时 `env up` 一致。
- 参考构建三步与动态英文状态：符合 §11；但 `Inspect` 按钮仍是 HTML 里隐藏的英文死控件（**应修 S7**）。
- 预算、记录链校验、重置/删除：0007 §5 列了它们，§11 又说当前进程内命令只有接管/交还/停止；界面因此没有显示预算、记录链状态或“更多里的重置和删除”，也没有写假数字。这是**设计文档自身的不一致**，不是界面伪造能力；列为**建议 S8**，请主脑决定是补命令还是改设计文字。

**逐句承诺核对：**

| 文案 | 与运行时事实 | 结论 |
|---|---|---|
| “接管后 agent 会暂停，由你直接操作这台工位。” | K16 明确：接管成功时**已在运行的命令和后台作业继续跑完**；只有之后新发起的非只读命令被拒。 | **不准确**（S4） |
| “agent 的请求会被拒绝，直到你交还。” | 只读方法（`env.status`/`env.list`/`job.status` 等）不被控制权拦截；被拒的是非只读请求。 | **过宽**（S4） |
| “停止会结束工位里正在运行的进程，磁盘上的内容保留。” | `env.down` 正常关机，进程结束，磁盘保留；与 M1 真机证据一致。 | 准确 |
| “agent 需要时会重新启动它。磁盘上的内容都在。” | `env.up` 可重启 stopped/failed 工位，磁盘保留。 | 准确 |
| “退出会停止它们，agent 正在做的事会中断。磁盘上的内容都保留。” | 运行时 shutdown 停 helper/guest，未完成任务中断，磁盘保留。 | 准确 |
| “每台虚拟机会正常关机” | helper 正常 `stop`；超时才强制停止，属边界。 | 基本准确 |

## 8. 菜单栏

`shell.rs` 的 `tray_menu_model`（`:453`）与规格逐项一致：

- 第一行状态：0 台“没有工位在运行 / Nothing running”，N 台“N 台工位在运行 / N running”，不可点。
- 活着的工位按名字排序（`live.sort_by`）；ready+agent 为 `接管 <名>`/`Take over <名>`，ready+user 或 agent_to_user 为 `交还 <名>`/`Hand back <名>`；其余活着的状态为不可点的 `<名> · <状态>`。
- 两个分隔、打开、退出；stopped/failed 不列。
- 图标旁数字由 `tray_title(count)` 生成，`count > 0` 才 `Some`，0 为 `None`（`shell.rs:528`）；菜单签名包含语言，语言变化会重建（`refresh_tray` + `set_language`）。
- `set_language`（`:838`）先 `Language::parse`，非法值返回错误且不调用 `state.set_language`；合法值重建应用菜单和托盘菜单。
- 接管/交还失败：`spawn_tray_action` 在 worker 线程执行，失败写 trace 并 `spawn_show_window`。

**测试覆盖**：0 台、ready+agent/user、agent_to_user、忙状态、stopped/failed、排序、默认语言、`zh/en` 校验都有测试。**空档（建议 S9）**：

- 没有直接测试 `set_language` 命令的非法输入“不改状态、不重建菜单”；只有 `Language::parse` 的单元断言。
- 没有断言完整菜单顺序（状态 → 工位 → 分隔 → 打开 → 分隔 → 退出）；只检查了部分条目。
- 没有测试菜单操作 worker 失败时的 trace/显示窗口路径。
- `spawn_tray_action` 的线程是 detached；退出时没有 join。正常退出会结束进程，未观察到残留；但“退出与 worker 的竞态”没有测试覆盖。

## 9. 问题清单

### 9.1 阻塞

无。

### 9.2 应修

1. **S1：待处理列表超过 7 条时没有“显示更多”，后面的条目不可见。**
   - 位置：`apps/desktop/ui/app.js:458`（`inbox.slice(0, LIST_LIMIT)`），`LIST_LIMIT=7` 在 `:26`。
   - 现象：待处理只渲染前 7 条，没有按钮/链接展开剩余；计数可能显示 8，但第 8 条无处可点。0007 §6 明确要求“其余显示更多”。
   - 依据：代码阅读；无浏览器截图，但路径确定。
2. **S2：快照失败时错误 toast 每 1.5 秒重新打开，用户无法关掉。**
   - 位置：`app.js:1106-1117` 的 `refresh` catch 与 `app.js:1023-1032` 的 `showToast`；错误 toast 没有自动隐藏/退避。
   - 现象：一次 `runtime_snapshot` 持续失败时，每个轮询周期都 `showFailure`；用户点关闭后下一个周期又出现；同一错误反复提示，且旧快照仍显示。
   - 期望：只提示一次/有退避，或保留一个可关闭的状态条；不要每个 poll 重开。
3. **S3：错误码直接显示在 toast 里。**
   - 位置：`app.js:1028`（`toast-code`）与 `:1044`（`[code, message]`）；CSS `.toast .code` 可见。
   - 现象：0007 §7 要求“不显示原始错误码，错误码放在详情里供复制”；当前主界面的 toast 直接显示 `SYSEMBLE_*`。
   - 期望：toast 只写人话 + 下一步；错误码收进可展开的详情/复制。
4. **S4：两处承诺文案与运行时行为不一致。**
   - 位置：`i18n.js:79` “接管后 agent 会暂停”、`:45` “agent 的请求会被拒绝”。
   - 事实：M1 契约 K16（`M1-contract.md:388-390`）规定接管时已在运行的命令/后台作业继续跑完，只有之后新发起的非只读请求被拒；只读方法不拦（同文件 `:107`）。
   - 期望：改成“接管后 agent 的新改动请求会被拒绝；已在运行的命令会继续跑完”，不要写“暂停”或“所有请求”。
5. **S5：三处密度/条数不符合 0007 §5/§6。**
   - 参考构建一屏有三个主按钮（`index.html:78/98/130`）；0007 §6 一屏一个主操作。
   - 记录页默认 `LOG_PAGE=20`（`app.js:27/716`），不是列表默认 7。
   - 工位详情的“最近的操作”只取 3 条（`app.js:533`），0007 §5 写“最近的任务与操作各显示五条”。
   - 期望：分别改为单步主按钮/7 条或明确例外/5 条。
6. **S6：`cost.busy` 与停止按钮矛盾。**
   - 位置：`app.js:486-518` 对 starting/checkpointing 也显示可点的“停止/Stop”，但 `else if (!cost)` 又设置 `cost.busy`（“这一步完成后才能操作”，`i18n.js:83`）。
   - 现象：按钮可点，说明却说这一步完成前不能操作；点下去会在运行时得到 BUSY（或无法预期的结果）。
   - 期望：要么禁用停止并说明，要么改成本步仍可停止的说明。
7. **S7：`Inspect` 是隐藏的英文死控件。**
   - 位置：`index.html:79` 的 `inspect-btn` 带 `hidden`；`builder.js:44/92/928` 仍绑定并管理它。界面永远不会显示它，但它保留了一个未本地化的英文动作。
   - 期望：删除该按钮及绑定，或真正显示并翻译；不要留死控件。

### 9.3 建议

1. **S8（设计一致性）**：0007 §5 列出预算、记录链状态、“更多里的重置和删除”，§11 又说当前进程内命令只有接管/交还/停止；界面按后者没有显示这些。请主脑决定补命令还是改 0007 文案。
2. **S9（测试空档）**：菜单测试未覆盖完整顺序、`set_language` 命令的非法路径、菜单 worker 失败路径；`state_text` 未逐一覆盖全部 7 个工位状态。
3. **S10（边界）**：`?view=builder` 作为初始视图时 `render` 只显示 builder 容器，不会调用 `SysembleBuilder.ensureStarted()`；正常用户从设置进入不受影响。
4. **S11（文案/本地化）**：`idleLine` 用中文顿号 `、` 连接多个工位名（`app.js:344`），英文界面会得到“dev、build”；建议按语言选择分隔符。
5. **S12（界面向开发者）**：工位详情的“正在做什么”直接显示 `job.kind`（如 `env.exec --detach`，`app.js:544`），属于机器名；0007 §7 要求人话。可加 kind→人话的映射。
6. **S13（菜单数字与语言）**：`set_language` 在解析前就写 `run/app.log`（`shell.rs:843`）；若“非法值不落盘”按字面执行，这行诊断也算写盘。建议把 trace 移到 `parse` 之后。
7. **S14（设计文档措辞）**：0007 §3 把几个产品/软件作为借鉴来源列出；若“新增文档不得出现厂商名字”的规则覆盖设计文档，需要主脑确认这是否违反。它没有外部网址或远程资源。

## 10. 验收方做不到、需要用户亲手做的事

1. **浅色/深色、窄/常规/宽三种宽度的截图**（0007 §9）：没有浏览器/截屏工具，未做。
2. **鼠标/键盘点按**：接管/交还按钮、两步停止、⌘K 上下选择/回车、菜单栏菜单（原生菜单无法用现有命令读取文字）、退出确认默认焦点、托盘显示/隐藏、参考构建打开。App 只在冒烟脚本中启动；没有做界面脚本或辅助功能。
3. **全新账号安装、Gatekeeper、首次启动安装、`doctor`/`skill` 全绿**：没有全新账号，未做；`smoke-package` 只在临时 HOME 下验证了 doctor 18/18 和自包含安装。
4. **真正的菜单栏视觉**：`set_language` 已从 app.log 确认被调用并 applied，但菜单文字是否按语言显示、0 时数字是否完全消失，只有代码/单元测试，没有肉眼确认。
5. **参考构建的 `Inspect`/三步完整点按**：只读了 `ensureStarted` 与打包冒烟，没有在界面点开走完三步。
6. **失败任务进入待处理、Dock 退出/注销无确认、强杀恢复**：只读代码/旧真机证据，未在新界面点按。

## 11. 证据索引

- `/tmp/acc-a7-fmt.log`、`/tmp/acc-a7-clippy.log`、`/tmp/acc-a7-test.log`：桌面 crate 检查与测试。
- `/tmp/acc-a7-package.log`：本次打包；`/tmp/acc-a7-verify.log`：包验证。
- `/tmp/acc-a7-smoke-app.log`：开发 App 冒烟；`/tmp/sysemble-app-smoke.9AbzVv/` 为保留的现场。
- `/tmp/acc-a7-smoke-package.log`：交付包冒烟；`/tmp/sysemble-package-smoke.wTfAMl/` 为保留的现场。
- `/tmp/acc-a7-smoke-cache.log`：缓存重定向冒烟。
- `/tmp/acc-a7-smoke/app-home/run/app.log`：`window page polled`、`set_language applied: zh`。
- `/tmp/acc-a7-dist-bin`、`/tmp/acc-a7-smoke-bin`：去掉签名后的两个二进制，`cmp` 相等。
- `docs/acceptance/M1.md` §9：按新界面更新的用户亲手核对清单。

## 12. 复核（A7b）

### 12.1 输入与工作树

- HEAD 仍为 `c0ee2c373e5eac67827f920869d5f2de7b01f750`，工作树未提交；实现方给出的六个界面文件 sha256 前 16 位与本次实测一致：`app.js 0871e046f43b011f`、`index.html 94362d47d429a83c`、`i18n.js 6fd7fb81c546c583`、`builder.js acf94a4567d8d67e`、`style.css a8aadff40c049368`、`dev/demo.js 80abc61c55634cd1`。
- 本次没有改实现方代码；只改 `docs/acceptance/M1.md` §9（按新文字对齐）并追加本节。

### 12.2 S1–S7 逐条判定

| 编号 | 判定 | 依据 |
|---|---|---|
| S1 待处理超过 7 条 | **已消除** | `app.js:467-480` 用 `ui.inboxAll` 和「显示其余 {n} 条 / Show {n} more」展开；`i18n.js:33/262` 有中英文文案；记录页默认 `LOG_FIRST=7`（`app.js:27`），不再默认 20。 |
| S2 持续失败只提示一次 | **部分消除** | `refresh`（`app.js:1131-1151`）用 `stale` 保证失败期间只 `showFailure` 一次，成功后清零并隐藏 `stale-note`（`app.js:391`）；下次失败会再次提示。**但第一次读取就失败时**没有旧快照：`renderInbox` 只显示「待处理」+「正在启动…」（`app.js:460-462`），顶部却显示“下面显示的是上一次读到的内容”（`i18n.js:34/263`）；此句不成立。见新问题 N1。 |
| S3 错误码在提示条里 | **已消除** | 错误码放在 `<details id="toast-details" hidden>` 内（`index.html:154-157`）；`showToast` 每次设 `toast-details.open=false`（`app.js:1051-1053`），默认收起，新提示重新收起。 |
| S4 承诺文案与运行时 | **已消除** | 中文/英文逐句复核：`cost.takeover`/`inbox.control.sub`/`station.doing.user` 都改成只承诺“新发起的改动被拒、已在运行的命令继续”（`i18n.js:48/82/90/277/311/319`），与契约 K16 一致；`cost.handback`、`cost.stopped`、`cost.failed`、`cost.down`、`quit.body` 也与 `env.handback`/`env.up`/`env.down`/shutdown 的磁盘保留和任务中断语义一致。唯一边界是 `quit.stopping.body` 说“正常关机”，超时路径会强制停止；这是正常路径的措辞，不是事实错误，记为边界说明。 |
| S5 密度/条数 | **已消除** | 0007 §5 现在写“至多三条”、§6 写“只把第一步作为主操作”（`0007-app-interface.md:87/105`）；`app.js:552/555` 都是 3 条，记录页默认 7；`index.html:79` 只有读取是 primary，检查/估算/构建都不是 primary（`:98/99/130`）。 |
| S6 `cost.busy` 与按钮矛盾 | **已消除（工位页）** | 状态表见 12.3；工位页只在 `ready`/`failed` 显示停止，`creating/starting/stopping/checkpointing` 无按钮且显示“这一步完成后才能操作”，不再矛盾。命令面板的停止只对 `ready` 出现，见建议 N4。 |
| S7 隐藏的 `Inspect` | **已消除** | `index.html` 和 `builder.js` 均无 `inspect-btn`/`inspectButton`；`builder.js` 只保留 `inspectSpec()` 函数（读规格时调用），不再有可见或隐藏的英文按钮。`style.css` 的 `.inspect-error` 仍被 `renderInspectError` 使用，不是死样式。 |

### 12.3 S6 状态表（当前代码）

| 工位状态 | 工位页按钮 | 说明文字 | 命令面板 |
|---|---|---|---|
| ready | 停止、接管或交还 | 接管/交还的代价；点过一次停止后显示停止代价 | 停止、接管/交还 |
| failed | 停止 | `cost.failed`（可停止，agent 下次会重启） | 无停止 |
| stopped | 无 | `cost.stopped`（agent 需要时会重启，磁盘保留） | 无 |
| creating / starting / stopping / checkpointing | 无 | `cost.busy`（这一步完成后才能操作） | 无 |

判断：工位页的按钮与说明不再矛盾。命令面板对 failed 没有停止项，和工位页不是完全同一集合；这是功能范围差异，记为建议 N4，不改变 S6 的原判定。

### 12.4 S8–S13 判定

| 编号 | 判定 | 依据 |
|---|---|---|
| S8 文档对齐 | **部分消除** | 0007 §5/§6 已更新“至多三条”“默认七条”“参考构建只有第一步 primary”（`:87/89/105`），代码匹配；但 §5 的待处理表仍把工位出错的主动作写成“重新启动”、后台任务失败写成“查看输出”（`:79/80`），而 §5 后文和 §11 明确说当前只有接管/交还/停止，界面实际是「查看 / View」，没有启动或输出命令。见新问题 N2。 |
| S9 菜单测试空档 | **已消除** | `shell.rs:1070-1119` 有完整菜单顺序/文字/enabled 断言，`:1140-1159` 逐一覆盖 7 个状态，`:1163-1167` 覆盖 0/1/12 的图标数字，`:1170-1179` 覆盖语言和 owner 签名；共 14 个测试。仍有“没有实际调用命令”的测试层空档，见建议 N5。 |
| S10 初始 `?view=builder` | **已消除** | `app.js:1345-1348` 在 `load` 事件里对初始 builder 视图调用 `ensureStarted()`；正常从设置进入的路径仍在 `go()` 里启动。 |
| S11 英文工位名分隔 | **已消除** | `app.js:352` 改为 `join(t("list.sep"))`；`i18n.js:35/264` 中文“、”、英文 `, `。 |
| S12 机器名任务 | **已消除** | `app.js:332-334` 的 `jobName()` 把 `env.exec*` 映射为「后台命令 / Background command」、其余为「后台任务 / Background job」；工位详情和待处理都使用它，原始 kind 只放在元素的 `title` 供悬停。 |
| S13 `set_language` 非法值/同语言 | **已消除** | `shell.rs:843-849` 先解析，非法直接 `Err`，同语言返回 `None`；`:853-860` 对 `None` 直接返回，**不写 trace、不重建菜单**；`:861-865` 才写 applied 并重建。本轮冒烟 `app.log` 只出现 `set_language applied: zh`，没有请求 trace，符合“非法/同语言不落盘”。 |

### 12.5 新发现的问题

#### 阻塞

无。

#### 应修

1. **N1：首次快照失败时，stale 说明声称“下面显示的是上一次读到的内容”，但此时没有任何快照。**
   - 位置：`app.js:1135-1148` 设置 `stale=true` 并 `render(true)`；`app.js:391` 显示 `stale-note`；`app.js:460-462` 在没有 `snap` 时只渲染「待处理」标题和「正在启动…」；`i18n.js:34/263` 的文案仍说“上一次读到的内容”。
   - 现象：首次读取即失败时，顶部提示与页面内容矛盾；用户会以为下面有旧内容，实际是启动占位。恢复后提示会消失，下一次失败仍能提示，这两点是好的。
   - 建议：没有快照时改用另一句（例如“正在重试，还没有读到任何状态”），或隐藏“下面显示的是上一次”这一分句。
2. **N2：0007 §5 的待处理表仍承诺当前不存在的“重新启动”/“查看输出”。**
   - 位置：`docs/design/0007-app-interface.md:79-81`；同文 `:87` 和 `:159` 又说启动不在本阶段、命令只有接管/交还/停止。代码对工位出错只给「查看 / View」（`app.js` 的 `deriveInbox`），没有 restart；后台任务失败也只打开工位，没有输出命令；预算不足一行更没有对应的占用/预算数据。
   - 现象：S8 的“文档对齐”未完成；用户按文档会找一个不存在的按钮。
   - 建议：把这两行的主操作改成「查看」/「打开工位」，或补对应进程内命令/数据；预算项等命令接入后再写，不要同时保留两种说法。
3. **N3：运行时还没 ready 时，左侧健康徽标显示“正常 / OK”。**
   - 位置：`app.js:379-382` 只把 `setupProblems(snap)+snap.errors` 计入 `problems`，没有把 `snap.runtime.ready` 纳入；同一状态下 `renderSettings` 的 `healthChecks` 会判为 starting（`app.js:780` 起），摘要也显示“正在启动”。
   - 现象：导航栏“正常”与主区“正在启动/设置里 starting”矛盾。
   - 建议：`problems` 至少在 `!snap.runtime.ready` 时不是 0，或把徽标改为“启动中”状态。

#### 建议

1. **N4：命令面板的停止范围比工位页窄。** `paletteCommands` 只给 `stateOf(view)==="ready"` 添停止（`app.js:1169-1181`），工位页 failed 也能停止（`app.js:511`）。建议统一，或在 M1 §9 明确“failed 只能在工位页停”。
2. **N5：`set_language` 的“不写 trace/不重建”仍只有纯函数测试。** `shell.rs:1123-1137` 测的是 `language_change`，不是命令本身或 `ShellState`/菜单；实际执行路径已按代码核对，但没有自动化注入 trace/菜单。可接受为测试层空档。
3. **N6：`?view=builder` 的 load 启动没有浏览器级测试。** 代码已补 `load` 事件（`app.js:1345-1348`）；本轮只读代码，未在真实窗口带参数启动验证。
4. **N7：S4 的正常关机文案有超时边界。** `quit.stopping.body` 写“每台虚拟机会正常关机”，但运行时在 helper 不响应时会走到强制停止；正常路径准确，边界可在文案或文档里注明。

### 12.6 回归检查

- **C5 数据契合/文案键**：中文/英文键集合一致（各 215 个文案键，解析中的 `zh`/`zh-CN` 仍是语言标签误报）；`index.html` 的 35 个 `data-i18n*` 键全部有定义；`app.js` 104 个字面量键、`builder.js` 无字面量 `t()`，均无缺失；动态 `state.*`/`owner.*`/`job.*`/`op.*`/`check.*`/`who.*`/`toast.*`/`palette.*`/`health.*`/`job.kind.*` 都有定义。枚举 7 个工位状态、3 个 owner、6 个任务状态、3 个组件种类、5 个镜像、5 个链接、6 个指南状态仍全部覆盖。
- **C6 安全**：UI 中仍没有 `innerHTML`、`insertAdjacentHTML`、`outerHTML`、`eval`、`new Function`、`document.write`；运行时文字仍走 `textContent`/文本属性。`dev/demo.js` 仍只在无桥且 `?demo=` 时加载（`app.js:1335`）。`index.html` 中没有 `inspect-btn` 孤立 id；`builder.js` 没有 `inspectButton` 残留。
- **元素 ID**：`app.js` 的 28 个 `$()`/`getElementById` 都有对应 id；`builder.js` 31 个都有。脚本报告的唯一“未引用 id”是 SVG symbol（由 `href` 使用）和 `view-builder`（由模板字符串动态使用），不是真孤立。
- **M1 §9**：已按本轮文字更新：补「显示其余 N 条」、后台命令、两步停止只出现在 ready/failed、命令面板停止范围、错误码详情、stale 说明和首次读取边界、14 个菜单测试；`?view=builder` 的说明也改为 load 事件。

### 12.7 构建、包与冒烟

- 桌面 crate：`cargo fmt --all -- --check` 退出 0；`cargo clippy --all-targets -- -D warnings` 退出 0；`cargo test` **148 passed / 0 failed / 2 ignored**。日志 `/tmp/acc-a7b-fmt.log`、`/tmp/acc-a7b-clippy.log`、`/tmp/acc-a7b-test.log`。
- 重新打包 `apps/desktop/dist/Sysemble.app` 退出 0：**536,993,792 B（512.1 MiB）**，ad-hoc，`TeamIdentifier=not set`，无 stapled ticket；`package-macos.sh --verify` 退出 0，`verify: OK`。
- 当前包确认：`dist` 与 `smoke-app.sh` 现场打出的包去掉签名后二进制完全相同，sha256 均为 `f628918f6027dc4354cd60c4b6671acbbf9967ed1195ef73b56147e9cf976cde`；`smoke-app` 的 `app.log` 有 `window page polled` 和 `set_language applied: zh`。
- 三个冒烟：`smoke-app`、`smoke-package`、`smoke-cache-redirect` 全部退出 0；`smoke-package` 的 doctor 为 **18 项检查 / 0 失败**。
- 两个真实缓存目录：冒烟前后 mtime **1796104265**、`ls -la` **4** 项，未变；没有 App、helper 或 testhost 残留。

### 12.8 更新后的结论

**有条件通过。**

- S1、S3、S4、S5、S6（工位页）、S7、S9、S10、S11、S12、S13 已消除；S2 仅剩首次读取失败的说明问题；S8 仅剩 0007 §5 的三行旧主操作/预算项。
- 条件：用户按更新后的 `M1.md` §9 亲手核对；修复或明确接受 N1、N2、N3 三个应修项。N4–N7 是建议，不阻塞。
- 阻塞：**0 条**。

## 13. 二次复核（A7c）

### 13.1 输入

- HEAD 仍为 `c0ee2c373e5eac67827f920869d5f2de7b01f750`；工作树未提交。
- 实测六个界面文件 sha256 前 16 位与实现方给出的值一致：`app.js 056d2be3d93674c8`、`i18n.js 8f64b3147c5398c7`、`dev/demo.js bd2bc8d4c280fa15`；`index.html 94362d47d429a83c`、`builder.js acf94a4567d8d67e`、`style.css a8aadff40c049368` 未变。`shell.rs` 本轮未改（仍是 `5a07a16c508fbc62`）。
- 本轮只改 `docs/acceptance/M1.md` §9 并追加本节；没有改实现、测试或界面文件。

### 13.2 N1–N4、N7 判定

| 编号 | 判定 | 依据 |
|---|---|---|
| N1 第一次读取失败/有旧快照 | **已消除** | `app.js:392-393` 根据是否有快照选择文案：无快照用 `stale.first`（“还读不到状态，正在重试。”），有旧快照用 `stale.note`（“下面显示的是上一次读到的内容”）；`refresh` 成功后仍清 `stale` 并隐藏说明（`:1137-1141`），下次失败会再提示（`:1146-1149`）。`i18n.js:35-36/266-267` 中英文都有。 |
| N2 0007 §5 待处理表 | **已消除** | 0007 §5 现在列出“运行时或组件出问题→查看诊断”“工位出错→查看”“你在控制→交还”“任务失败/中断（一天内）→查看/知道了”“运行时提醒→知道了”，并写明重新启动、查看输出、预算项等命令接入后再加（`0007-app-interface.md:79-85`）；界面 `deriveInbox` 的动作与之一致，`inbox.more` 对应七条展开（`i18n.js:33/262`）。 |
| N3 侧栏徽标 | **已消除** | `app.js:379-383`：无快照时不显示文字；有问题时“需处理 / Check”（`.bad`）；就绪且无问题“正常 / OK”（`.ok`）；未就绪且无问题“启动中 / Starting”（`.muted`）。`i18n.js:16-18/247-249` 三组键齐全；`renderSettings` 的 starting 与 `summary.starting` 同源，语义一致。 |
| N4 命令面板停止范围 | **已消除** | `app.js:1175-1183` 现对 `ready` 或 `failed` 都列出“停止”；工位页 `stationActions` 同样对 `ready`/`failed` 显示停止（`:511-523`）；`armStop`/二次点击路径相同。 |
| N7 退出过程的承诺 | **已消除** | `i18n.js:207/438` 改为“正在关闭每台虚拟机，完成后应用退出。”/“Shutting each virtual machine down; the app exits when done.”，不再声称每台都会“正常”关机；`quit.body` 的磁盘保留与任务中断仍是事实。M1 §9 也改成要求记录实际是否干净退出，不预设“正常关机”。 |

**N3 的四种显示：**

| 状态 | 侧栏徽标 |
|---|---|
| 还没有任何快照 | 空白（不显示文字） |
| 快照存在、运行时未就绪、无问题 | 启动中 / Starting |
| 快照存在、运行时就绪、无问题 | 正常 / OK |
| 有问题（组件/镜像/入口/指南/快照错误） | 需处理 / Check；即使运行时未就绪也优先显示“需处理” |

### 13.3 新问题

**本轮没有发现新的 UI 阻塞或应修项。** N1/N2/N3/N4/N7 均已消除；N5（`set_language` 的实际命令级测试）与 N6（`?view=builder` 的窗口级验证）仍按约定列为后续项，不影响本轮界面验收。

另记录一条与本轮界面无关的验证脚本现象，列为建议：

- **N8（建议）**：`bash engine/vm/bundle/package-macos.sh --verify apps/desktop/dist/Sysemble.app` 第一次退出 1，原因是脚本第 457 行 `printf … | head -n 1` 在 `pipefail` 下遇到 broken pipe；同一命令立即重跑退出 0，输出 `verify: OK`，payload、签名、helper entitlement 和 skill 都通过。不是包内容变化，但会让验证结果不稳定；可把 `head` 改为读取全量的 `sed` 或临时关闭 pipefail。

### 13.4 回归检查

- **i18n/C5**：中文/英文键集合仍一致（各有 217 个文案键，解析脚本把语言标签 `zh`/`zh-CN` 误算为 en-only，已排除）；`index.html` 的 35 个 `data-i18n*` 键全有定义；`app.js` 的 104 个 `t()` 字面量键全有定义，`builder.js` 没有新增 `t()`；动态 `state.*`/`owner.*`/`job.*`/`op.*`/`check.*`/`who.*`/`toast.*`/`palette.*`/`health.*`/`job.kind.*` 全部覆盖。新增的 `nav.health.starting`、`stale.first` 中英文对应；`stale.note` 仍保留给有旧快照的场景。
- **C6 安全**：没有新增 `innerHTML`、`insertAdjacentHTML`、`outerHTML`、`eval`、`new Function`、`document.write`；没有新的外部资源；`dev/demo.js` 仍只在无桥且 `?demo=` 时加载（`app.js:1335`）。新增的 `flaky`/`down`/`starting` 样例只是返回快照或抛错对象，不进入 DOM 字符串。
- **元素 ID**：`app.js` 28 个 `$()`/`getElementById` 全部存在；`builder.js` 31 个全部存在；没有 `inspect-btn`/`inspectButton` 残留。脚本报的 `i-*` 和 `view-builder` 是 SVG symbol 与模板字符串动态使用，不是孤立 id。
- **M1 §9**：已同步改后的界面文字：第一次失败用 `stale.first`、有旧快照才用 `stale.note`；侧栏“正常/需处理/启动中”三种显示；命令面板对 ready/failed 都提供停止；退出文案改为“正在关闭每台虚拟机……”，并要求记录实际关机结果；仍保留 14 个菜单测试、显示其余 N 条、后台命令、提示条详情等条目。

### 13.5 构建、包与冒烟

- 桌面 crate：fmt 退出 0，clippy 退出 0，`cargo test` **148 passed / 0 failed / 2 ignored**；日志 `/tmp/acc-a7c-fmt.log`、`/tmp/acc-a7c-clippy.log`、`/tmp/acc-a7c-test.log`。
- 重新执行 `apps/desktop/scripts/package-dev-app.sh`，退出 0；最终包 `apps/desktop/dist/Sysemble.app` 为 **536,993,792 B（512.1 MiB）**，**ad-hoc**、`TeamIdentifier=not set`、无 stapled ticket。
- 当前包确认：`dist` 与本次 `smoke-app.sh` 现场打出的包去掉签名后逐字节相同，sha256 均为 `a44253a92d397f8b6d161a9de79515862cdb01ecb7b534411dca0884db032f7f`；`smoke-app` 的 `app.log` 有 `window page polled` 与 `set_language applied: zh`。
- 三个冒烟：`smoke-cache-redirect.sh`、`smoke-app.sh`、`smoke-package.sh` 均退出 0；`smoke-package` 的 doctor 为 **18 项检查 / 0 失败**。
- 真实缓存目录：冒烟前后 mtime 均为 **1796104265**、`ls -la` 均为 **4** 项；没有 App、helper 或 testhost 残留。
- `package-macos.sh --verify` 首次退出 1（N8 的 broken pipe），立即重跑退出 0，`verify: OK`。

### 13.6 最终结论

**有条件通过。阻塞：0 条。**

还剩的条件只有：

1. 用户按更新后的 `M1.md` §9 亲手完成视觉、键盘、菜单栏、退出、参考构建和全新账号/Gatekeeper 核对；验收方没有做这些点按和截图。
2. N5/N6 两个后续测试项按约定处理；它们不改变本轮界面事实，但若要求“测试也完整”则仍是未完成项。

另见建议 N8（验证脚本偶发 broken pipe）；重跑已通过，不阻塞最终包。

N1、N2、N3、N4、N7 已消除；本轮未发现新的 UI 应修项。最终包即 `apps/desktop/dist/Sysemble.app`。
