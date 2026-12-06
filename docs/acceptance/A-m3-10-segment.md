# M3-10 真机段、停机保留与契约修订 3 验收

- 起点与终点：`a4168d6`；13 个被验文件指纹 `d9f246f04b15f0205e3f1494cf0620bbeb02e24a0ea03afe421225c82c01c882`，两次相同。
- 构建目录 `/tmp/a310-target`；真机段第二次运行的记录在 `target/reports/m3-10-run2/`。
- 没有改任何被验文件；没有起虚拟机；只写了本记录。

## 结论

- **契约修订 3：可以生效。** 丢包的两种期望是 N6 默认方向与“两处各加一份”的直接结果；停机保留与 N5/N14 第 15 条一致，删除的几类也说得通。
- **代码：不可推送。** 真机段第二次运行 **R210 失败**（工位重启后 `client` 的 `target exec` 连不上），全工作区测试也有 **1 个失败**（新增的 `targets_and_networks_stay_across_a_restart_of_the_workspace` 在这台主机上读不到工位路由而失败）。其余默认项、R211 的性能和自测都过。

## 契约修订 3

### 丢包

- N6 的默认 `--loss 10` 是 `both`：tap 根队列（发往被测机）与入口重定向（被测机发出）各加一份 10%。一个 ping 的成功需要请求和回答都不被丢，成功 0.9²=0.81，往返丢包 0.19。
- 第一次真机 **18.7%** 的 1000 次 `ping` 正是这个数（`run1` 的 `cli-44.out`）；不是单方向的 8.8%。
- 修订后的两个区间：单方向 **7–13%**（请求丢 10%）、默认 both **15–23%**（1−0.9²）。第二次运行实测 **8.8%** 与 **18.6%**，都在区间内。**成立。**
- 原来的 7–13% 只适用于 `--direction to`；把它用在默认 both 上，要求一个方向的条件，是原 N14 的错。

### 停机保留

- N5 原来写“工位重启后被测机也都停了”，N14 第 15 条要求停机再起后 `net.list` 还在、不带定义的 `target.up` 把两台再起来、互通。要满足第 15 条，宿主必须记住被测机和网络；原 M2 的“停机即忘”与第 15 条冲突。**修订 3 的读法成立。**
- 修订列的“照旧删”的理由：
  - **恢复、重置**：盘被换掉，新盘可能带回更旧的被测机状态目录；宿主记录与盘不再对应，删掉避免把旧目录当新。
  - **删除、归档**：工位不再有运行中的盘。
  - **运行时恢复**：退出那一刻无法知道盘是否正被换掉；删掉是保守的。
  - **停机（`env.down`、`env.finish`、运行时退出时停各台工位）**：盘在、状态目录在，保留记录并在再起时 `resume`。**理由成立。**
- 与 N5 的“工位重启后被测机也都停了”、`net.rm`“停着只删登记”、`net.list`“停着照常回答”、N14 第 15 条一致；设计 0008 §5.4/§8.6 也改成了同一读法。

## 运行时改动

- **`env.down`/`env.finish`/`shutdown`** 都走 `stop_workspace` → `stop_targets`：各台记录改为 `stopped`，`targets/<工位>/` 与 `networks.json` 保留，清掉工具与读数缓存。**对。**
- **`env.rm`（含归档）**：先 `stop_workspace`（记录转 stopped），再 `forget_target`；**删除/归档删除登记**。**对。**
- **`env.restore`/`env.reset`**：先停工位；盘替换成功之后才 `forget_target`；替换失败（克隆/改名失败）时不删登记。**对。**
- **`recover`**：`forget_target`，与“运行时退出那一刻的盘不确定”一致。**对。**
- **测试**：
  - `target_acceptance` 的 M2 旧测试改为“停机后保留、列表 stopped、再起后 resume”，**通过**。
  - `m3_methods_acceptance` 新增两条：停机保留/重启、删除/恢复/重置仍忘。**后者通过；前者在本机失败，见下。**

## 真机段（第二次运行）

| 项 | 结果 |
|---|---|
| R200 材料 | PASS |
| R201 两台连网（含工位 带提权的连通性检查） | PASS |
| R202 不出网 | PASS |
| R203 链路条件 | PASS：单向 +101 ms、双向 +201 ms、旁路 +0 ms、丢包 8.8%/18.6%、`link` 104 ms |
| R204 拔线与全丢 | PASS |
| R205 写错误 | PASS |
| R206 内存压力 | PASS：512 MiB、放回、`released 2048/2048` |
| R207 时钟 | PASS：2030、+181 s、停机 +57 s、拨到 2031、clock 第一步 |
| R208 多台三值判定 | PASS |
| R209 寻址与自测留下 | PASS |
| **R210 工位重启之后** | **FAIL：`after: client cannot ping the server`** |
| R211 固定开销 | PASS：23.7 s（前 22.6、后 1.1；目标 45 s） |
| R220–R224 | SKIP（只 `--long`）；R222 的二分命令尚不存在，已知 |

- **总**：`SUMMARY 11 passed, 1 failed, 5 skipped`，`FAILED: R210`；M3 段 1578 s；套件退出 1。
- **第一次五项失败的变化**：
  - R201：工位用户没有 raw socket 权限，改用 带提权的连通性检查；目标之间的 ping 仍普通用户且通过。没有放宽判据（工位连通性检查仍是 3 次）。
  - R203：18.7% 是默认 both 的正确结果；区间按修订 3 拆成 7–13 与 15–23，不是迁就实现。
  - R206：`released` 的 2048/2048 在第一次证据里已经存在；第二次 `evidence show` 读到并通过。没有降低“放回前后都是 2048”的要求。
  - R210：运行时保留了记录、网络与 `target.up` 的 resume（`created:false`；`net list` 仍有 lan），但 `client` 的 `target exec` 在 restart 后失败：`登录 … Connection reset by peer`（`cli-137.out`）。**这是本包唯一的真问题。**
  - R211：第一次 `KeyError('started_at')`；第二次 `job status` 有 `started_at`，`m2_tool overhead` 算出 23.7 s。**已修。**
- **R210 细节**：`env up` 成功，`net list` 显示 lan（`workspace_address 10.80.0.254`，`targets:["client","server"]`），`target up server`/`client` 都 `created:false`（resume）；`server` 的 `target exec` 能 ping 工位（`cli-138`），`client` 的 `target exec` 在 `wait --stage login` 之后仍 `Connection reset`。所以“保留记录、重建网络、resume”三段都成立，失败在 `client` 的 登录未就绪/不可用；验收第 15 条要求“它们之间、与工位照样互通”，目前没有成立。

## 测试能否抓住错

- **M2 的 `stopping_the_workspace_stops_its_target_and_keeps_it`**：把 `stop_targets` 退回“停机即忘”，`target.json` 不存在，测试在“target.json 仍在”处失败；把 `up_again` 退回新建而不是 resume，`driver.calls()` 里没有 `resume`，也会失败。**能。**
- **新增 `targets_and_networks_stay_across_a_restart_of_the_workspace`**：本机在 `net.create --attach` 处就失败：`cannot read the workspace's routes; refusing --attach: cannot start process: No such file or directory`。测试用的是普通执行器，这台主机上没有工位里的路由命令；这是**测试环境/替身缺口**，不是产品行为。它还没走到“停机后保留、再起 resume”的断言。
- **换盘之后不删**：`m3_methods_acceptance` 的 `removing_restoring_or_resetting_still_forgets_targets_and_networks` 覆盖删除/恢复/重置；如果 `forget_target` 被删掉，目标记录会留下，测试会失败。**能。**
- **`env.finish`/`shutdown` 的保留**：没有直接测试；代码走同一个 `stop_workspace`，建议补一条。

## 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **失败**，1207 passed / **1 failed** / 2 ignored；失败是 `targets_and_networks_stay_across_a_restart_of_the_workspace`（路由替身缺失） |
| 接口导出比对 | **通过**，退出 0 |
| 真机脚本自测 | **通过**，55 passed / 0 failed |

## 必须改

1. **R210 真机失败**：工位重启后 `client` 的 `target exec` 失败（`Connection reset by peer`），第 15 条“两台之间、与工位照样互通”未成立。要么在 `target up`/`target wait` 之后真的等到登录可用再判，要么改为从 `server` 侧验证到 `client` 的可达性；如果等/换方向后仍失败，则是运行时的 resume/登录问题，必须修产品。
2. **`targets_and_networks_stay_across_a_restart_of_the_workspace` 在本机失败**：`net.create --attach` 读工位路由时用了真实执行器，这台主机上没有相应命令；须给这条测试注入工位路由回答（或去掉 `--attach` 的依赖），否则它连“停机保留/再起 resume”都没验证到。

## 建议

- 给 `env.finish`、`shutdown` 各补一条“保留记录”的断言；现在只有 `env.down` 直接测了。
- R210 的失败消息可以带上 `target status --name client` 的 `state` 与 `serial` 最后几行，便于区分“登录未起”与“网络未通”。
- R203 的新区间已由 8.8/18.6 验证；建议在 N14 的正文里也保留“单方向/两个方向”的因果一句，避免以后只记住两个区间。

## 第二轮

- 起点与终点指纹都是 `378fe9dd793cccaf9813b3c5ee14fb625eb661d8bebc61ae334fc37e1949c873`（13 个文件）。
- 构建目录 `/tmp/a310b-target`；第三次真机运行在 `target/reports/m3-10-run3/`。
- 只写了本记录；没有改被验文件。

### 结论

- **契约修订 3：仍可以生效。** 新增的“停机对被测机是断电、未落盘的会丢”与 M2 L13 第 12 条、`target down --keep` 的既有语义一致。
- **代码：可以推送。** 第一轮两条必须改都到位；第三次真机运行 **12 passed / 0 failed / 5 skipped**，R210 通过；全工作区测试、格式化、静态检查、接口导出、真机脚本自测都通过。

### R210 的解释

- **证据支持“不是 resume 的问题”**：第二次 `env up` 成功；`net list` 仍有 lan（工位地址 10.80.0.254，targets 两台）；server/client 的 `target up` 都是 `created:false`（resume），都到了登录提示；server 的 `target exec` 能 ping 工位；只有 client 的登录握手被重置（`cli-137`）。
- **主机密钥丢失的解释与 M2 L13 第 12 条一致**：工位停机时模拟器被直接结束，对被测机是断电，不是正常关机；刚第一次启动时生成的登录主机密钥可能还在页缓存里，未落盘就丢了，下一次登录握手会因密钥不一致/缺失被重置。`target down --keep` 在 M2 也是同样的断电语义，契约没有承诺“工位停机等于正常关机”。
- **停机前落盘不是迁就实现**：R210 要验的是“记录、网络、resume、互通”，不是“断电后仍保留刚生成的主机密钥”；后者本来就被 M2 L13 第 12 条排除。套件在两台里各做一次落盘，再停工位，属于把被测系统带到稳定状态，不是放宽判据。
- **不认为运行时应在工位停机前先让被测机正常关机**：N5 修订 3 明说“对被测机来说是断电，与 `target down --keep` 一样”；若改成先正常关机，会改变 M2 的停机语义，也会让“未落盘的会丢”的测试失去意义。

### 第三条：契约新增的一句

- 修订 3 现在写“停机对被测机是断电，与 `target down --keep` 一样，没落盘的会丢（M2 L13 第 12 条那样的情形：刚第一次启动就停，登录主机密钥可能还没写下）”。
- 与 N5 的“停机保留记录”、N14 第 15 条“停机再起”不冲突：保留的是宿主记录与网络登记，不是保证被测机内部所有缓存都已落盘。
- **仍与第一轮“可以生效”的判断一致。**

### 第一轮两条必须改

1. **R210：到位。** 第三次真机运行 R210 **PASS**：`after a stop and start of the workspace lan is still registered; up without a definition brings both back; they reach each other and the workspace`。套件在停机前对两台各做一次落盘；失败时消息会带 client 的 `state` 与串口最后几行。
2. **`targets_and_networks_stay_across_a_restart_of_the_workspace`：到位。** 测试不再调用 `net.create --attach`，而是直接写带工位接入的网络登记；其余断言（停机后两台 stopped、网络仍在、再起 resume、`networks` 重建含 `attach`）不变。全工作区测试通过。

### 新增的 `env.finish` 测试

- `finishing_a_session_keeps_the_targets_of_the_workspaces_it_stops`：`env.finish` 的结果是 `stopped`，`targets/dev/server/target.json` 仍在，`target.list` 的 state 是 `stopped`。**通过。**
- `shutdown` 之后紧接着运行时恢复，恢复按 M3 契约仍删掉登记；从外部看不到“shutdown 留着”，所以没有加。这个理由成立。

### 第三次真机运行

| 项 | 结果 |
|---|---|
| R200 材料 | PASS |
| R201 两台连网 | PASS |
| R202 不出网 | PASS |
| R203 链路条件 | PASS：单向 +101 ms、双向 +201 ms、旁路 +0、丢包 9.7%/18.8%、`link` 87 ms |
| R204 拔线/全丢 | PASS |
| R205 写错误 | PASS |
| R206 内存压力 | PASS：512 MiB、放回、`released 2048/2048` |
| R207 时钟 | PASS |
| R208 多台判定 | PASS |
| R209 寻址/自测留下 | PASS |
| **R210 工位重启之后** | **PASS**：lan 仍登记、不带定义 up 两台、互相与工位互通 |
| R211 固定开销 | PASS：23.3 s（前 22.2、后 1.1；目标 45 s） |
| R220–R224 | SKIP（只 `--long`）；R222 二分命令尚不存在，已知 |

`SUMMARY 12 passed, 0 failed, 5 skipped`；M3 段 1567 s；套件 exit 0。

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1359 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |
| 真机脚本自测 | **通过**，55 passed / 0 failed |

### 必须改

**没有。**

### 建议

- 把“停机前落盘”写进 R210 的说明（现在写在脚本注释里），避免以后被误读为放宽。
- `shutdown` 的保留虽然从外部看不到，如果以后要测，可以在运行时退出前用一个进程内断言，或先把 `targets/` 拷出来再恢复。
