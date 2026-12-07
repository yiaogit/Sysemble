# M3 里程碑独立验收

- 起点：`d7702dd`；工作区状态检查（排除 `target/` 下的未跟踪文件）没有输出。
- 终点：同一提交；除了本记录本身，没有别的输出。
- 构建目录 `/tmp/a311-target`；最后整套长检查在 `target/reports/m3-final-long/`。
- 只写了本记录。

## 结论

**M3 不可以收尾。** N14 的 15 条验收在真机上全部成立，整套长检查 107 passed / 0 failed / 1 skipped；但 N14 要求的驱动集成层、协议与内核层的两个失败测试、以及矩阵/二分“判定之外开销不超过 10 秒”的测量，仍有缺口。这三项不是功能失败，是 N14 自己列出的验收内容没有做完。

## N14 第 1–15 条

| # | 契约要什么 | 证据 | 我自己核对了什么 | 结论 |
|---|---|---|---|---|
| 1 | 两台连网、互 ping、工位接入、22 端口 open/9 closed | 默认真机 `R201`；端口在 `R208` | `R201` 建 `lan`、起两台、两台互 ping 与工位 ping；`R208` 断言 `probe.outcome == ["open","refused"]`；`R201` 的工位 ping 用提权（工位普通用户没有 raw socket），目标之间仍是普通用户 | 成立 |
| 2 | 不出网，管理网卡也不出，探针与 IPv6 链路本地都试 | `R202` | `isolation.sh` 从 server 里试网关、IPv6 邻居、探针地址；判定里再走一遍；`R202` 的 `gateway none` 与 `1 IPv6 neighbour` | 成立 |
| 3 | 单向/双向延迟区间；单向/双向丢包区间；旁路不受影响；clear 恢复 | `R203` | 单向 +101 ms、双向 +201 ms、旁路 +0 ms；单向丢包 9.7%、双向 18.8%；`target link` 87 ms | 成立 |
| 4 | unplug 后 carrier 0 且断，plug 后 1 且 2 秒内通；loss 100 时 carrier 1 但断 | `R204` | 断言 carrier、ping 成败与 plug 后耗时；`R204` 529 ms | 成立 |
| 5 | 空盘写错误、读回原内容、clear 后可写；主盘记反应 | `R205` | `dd oflag=direct` 写失败、读回已知内容、clear 后再写；主盘 `rw,relatime,discard,errors=remount-ro` | 成立 |
| 6 | 2048 MiB 里 1500 MiB，memory 512 pass、OOM 杀、clear、1500 再占；无驱动时 fault_not_applied、放回 2048/2048、后续步骤照跑 | `R206` | 有驱动：`actual_mb 512`、hog killed、clear、1500 再占；无驱动：`fault_not_applied`、`released before/after 2048/2048`、下一断言 pass | 成立 |
| 7 | 2030 起、三分钟不回拨、断电 30 秒再起不倒退、停着拨 31536000 到 2031、clock 作为第一步 | `R207` | 2030、三分钟 +181 s、停机 +57 s、2031；`clock-first` pass | 成立 |
| 8 | 两台三值判定、fail 后 not_run、target_exited 后 not_run、clock 位置/缺 target 被拒 | `R208` | pass/fail/exited 三份定义；`clock out of place` 与 `no target` 都 `INVALID_ARGUMENT` | 成立 |
| 9 | 服务端升级中断电、客户端拔线、再起插回；正确迁移 pass、第 5 个提交之后 fail | `R220` | `scenario.yaml` 的 16 步；坏迁移失败在第 16 步的钥匙检查，不是端口/版本 | 成立 |
| 10 | 矩阵四格、四条证据、`--job` 找回四条；超预算格记 budget | `R221` | 四格都 pass；`evidence list --job` 四条；第二份矩阵一格 `budget`、另一格跑 | 成立 |
| 11 | 二分：第 5 个、坏构建第 6 个跳过、对调拒绝、好的给第 5 个 endpoints_invalid、证据 verify、目录删掉、仓库干净 | `R222` | plain 找到第 5 个；broken 第 6 个 `build_exit:1`、`class:skipped`、无证据；对调 `INVALID_ARGUMENT`；端点无效两步各带证据；仓库状态干净 | 成立 |
| 12 | 历史筛选、删索引/坏行重建、N12 性能 | `R223`；`A-m3-7-history.md` | `R223` 的 `--verdict pass` 与删索引/坏行；`A-m3-7` 的筛选、重建与五项性能 | 成立 |
| 13 | 两台寻址、自测留下、再次自测替换、agent 同名 BUSY | `R209` | 不给 `--name` 列出名字；自测后两台在；第二次自测替换 server；agent 的 client 让自测 BUSY | 成立 |
| 14 | M1/M2 全套、20 次断电、N7.1 第 1 条 | `R224`；`R117` | 整套长检查 107/0/1；`R117` 20/20 次断电成立；`R224` 明确包含 20 次 | 成立 |
| 15 | 停机再起、网络登记还在、不带定义 up 两台、互通 | `R210` | `net list` 仍有 `lan`；两台 `created:false`；互 ping 与工位 ping 都通 | 成立 |

- 默认一套（`target/reports/m3-10-run3/`）：**12 passed / 0 failed / 5 skipped**；`R201`–`R211` 全过，`R211` 23.3 s。
- 长检查（`target/reports/m3-10-long3/`）：**4 passed / 0 failed / 0 skipped**；`R220` 281 s、`R221` 652 s、`R222` 1577 s。
- 整套（`target/reports/m3-final-long/`）：**107 passed / 0 failed / 1 skipped**，exit 0；M3 段 4084 s，`R222` 1549 s。

## N14 的测试分层

### 单元

**做到。** 全工作区 1398 passed / 0 failed / 4 ignored；M3-1、M3-7、M3-8 的验收记录与 `check/v2`、矩阵、二分、索引、按月跳过、多台执行器、时钟位置规则的单元测试都在。

### 驱动集成

**没有完全做到。** N14 要求“x86_64 上直接起模拟器：新命令行四处、网桥/tap、链路条件读回、写错误层、气球、`-rtc base`、探针”，并写明“CI 机器上有 root 的部分照 M2-1；没有的写明跳过”。

- 最近一次流水线（`d7702dd`，成功的 Rust 作业）跑了 `target_real_emulator --ignored` 的 **7 条**，其中有 `a_version_2_launch_has_balloon_block_nodes_rtc_and_live_fault_controls`；这覆盖新命令行、气球、`-rtc base` 与部分实时故障，但没有网桥/tap/链路条件。
- `target_m3` 的 **13 条**在流水线里跑了，但用的是替身网络工具；`target_m3_pair` 的 **2 条**是 `ignored`，流水线没有调用它们（日志 `0 passed; 2 ignored`）。
- M3-2 的验收记录明确写了：本机不是 root，root 网络脚本没有跑；另一台主机只跑了第 1、2、4、5 步，第 3 步因内核没有链路条件模块没做。
- 真机段 `R201`–`R204` 补上了实际网桥/tap/链路的证据，但那是“真机”层，不是 N14 的驱动集成层。

**缺口：CI 没有跑 `target_m3_pair`，也没有把 root 网络脚本的跳写明在 CI 里；网桥/tap/链路条件的驱动集成只在真机段有。**

### 协议与内核

**没有完全做到。** N14 要求 测试宿主加假驱动，N8 每个新方法与改动至少一条成功一条失败。

| 方法 | 成功 | 失败 |
|---|---|---|
| `target.list` | `target_list_link_and_faults_answer_through_the_socket` | **没有** |
| `target.link` | 同一测试；`link_directions_and_stopped_targets_and_fault_combinations` | 同一测试；`the_n8_failures_and_read_only_under_takeover_are_visible` |
| `target.fault` | `target_list_link_and_faults...`；`fault_clock_to_on_a_stopped_target...` | `the_n8_failures...`；`link_directions...` |
| `net.create` | `named_networks_create_list_rm_and_rebuild_on_up` | `the_n8_failures...`；`bad_target_record...` |
| `net.rm` | `named_networks...`；`net_rm_removes_a_registration_when_the_workspace_is_stopped` | `the_n8_failures...`；`net_rm_is_busy_while_the_workspace_is_creating_starting_or_restoring` |
| `net.list` | `named_networks...`；`archived_workspace_answers_net_list_and_refuses_net_create` | **没有** |

**缺口：`target.list` 与 `net.list` 没有失败测试。** 其他六个新方法与改动有成功与失败。

### 真机

**做到。** `tools/hooks/README.md` 写明默认一套与 `--long` 的分工；默认一套挂推送前钩子；`m3-final-long` 是整套 `--long`，107/0/1。

## 性能目标

| 目标 | 数 | 哪里量的 | 结论 |
|---|---|---|---|
| 两台判定的固定开销 | ≤45 s | `R211` 23.3 s（run3）、23.7 s（run2）、23.8 s（final-long） | 达到 |
| `target.link` 从调用到生效 | ≤1 s | `R203` 87 ms（run3）、104 ms（run2）、126 ms（run1） | 达到 |
| 矩阵每一格判定之外 | ≤10 s | **没有单独量**；`R221` 只给总时长 652/663 s | **证据不够** |
| 二分每一步判定之外 | ≤10 s | **没有单独量**；`R222` 只给步的构建 1.1 s 与总时长 | **证据不够** |
| N12 的 15 天查询 | ≤0.2 s | `A-m3-7` 170.1 ms（100 万条） | 达到 |
| N12 的 `summary` | ≤0.1 s | `A-m3-7` 1.7 ms | 达到 |
| N12 的读证据 10 万/100 万差 | <10 ms | `A-m3-7` 0.9 ms | 达到 |
| N12 的 1 万证据带条件列表 | ≤0.2 s | `A-m3-7` 3.1 ms | 达到 |
| N12 的索引重建 1 万证据 | ≤30 s | `A-m3-7` 1.07 s | 达到 |
| M2 一台判定的固定开销 | ≤30 s | final-long `R119` 22.8 s | 达到 |
| M1 检查点 | ≤500 ms | final-long `R22` median 341 ms | 达到 |
| M1 图形画面 | ≤3000 ms | final-long `R110` 295 ms | 达到 |

**两个缺口：** 矩阵每一格、二分每一步“判定之外”的开销没有单独记录；不能从总时长反推出这个数。

## N15 的 D-M3 决定

| 决定 | 落点 |
|---|---|
| D-M3-1 不分配地址、不跑 DHCP | `net.create` 只写子网；`R201` 用配置盘里的静态地址 |
| D-M3-2 管理网卡不出网 | `R202`；隔离脚本与判定都试 |
| D-M3-3 拔线与链路全丢分开 | `target.link` 的 `--unplug`/`--plug` 与 `--loss 100`；`R204` |
| D-M3-4 只提供写错误，不提供文件系统写满 | `target.fault --disk-error`；`R205`；没有写满方法 |
| D-M3-5 故障没造成时没有结论 | `check/v2` 的 `fault_not_applied`；`R206` 的无驱动部分 |
| D-M3-6 时钟像有电池的表 | `clock` 只在停着时拨；`R207` |
| D-M3-7 每格/每步一次完整判定、各自证据 | `R221`/`R222`；`A-m3-8` |
| D-M3-8 标准固定、构建在工具目录、第一父提交、失败与无结论都跳过 | `A-m3-8`；`R222` |
| D-M3-9 索引是派生的、可重建 | `A-m3-7`；`R223` |
| D-M3-10 一台意外退出，余下不执行 | `R208` 的 exited 定义 |

## 修订 1–3

- **修订 1**（驱动以 root 起模拟器）：`docs/design/0008-target-driver.md` §5.1/§8.4；`A-0008-m3.md` 与 `A-m3-2-driver.md` 的驱动验收。
- **修订 2**（N14 第 11 条对调拒绝、`endpoints_invalid` 给“先后对、好坏标反”）：`A-0015-bisect.md` 第二轮与 `A-m3-8-bisect.md`；`R222`。
- **修订 3**（N14 第 3 条丢包区间、N5 停机保留）：`A-m3-10-segment.md` 两轮；`R203`、`R210`。

## 计划 §7 与 0004 §0

0004 §0“留下：agent 不具备”的六类，逐项都有实现：

- **时间与规模**：`verify --repeat`、`check/v2` 矩阵、长任务；`R118`、`R221`。
- **破坏性条件**：断电（`R117` 20 次、`R208`）、断网（`R202`、`R204`）、磁盘写错误（`R205`）、时钟（`R207`）。
- **多台与链路**：`R201`–`R204`。
- **历史库与回归二分**：`R223`、`R222`。
- **稳定的眼和手**：M2 的 `target.ui`/`wait`/`frame`/`serial`/`input`；M1/M2 套件。
- **几秒回退**：检查点与差异；`R22`、`R23`、`R24`、`R37`。

**计划 §7 的“M3 结束时全部有了实现”成立。**

## 对外的说法

- `README.md` 与 `README.zh-CN.md` 的“计划中”仍写“检验台”“规模与故障注入”未实现；这些在 M2/M3 已经有了。**这是少写，不是多写**；没有把未实现的功能写成已实现。建议更新，但不按契约错误计。
- 没有找到别的使用指南文件；README 里的能力清单没有超出已实现与有证据的范围。

## 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1398 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |
| 真机脚本自测 | **通过**，55 passed / 0 failed |
| 最近一次流水线（`d7702dd`） | **success**，Rust 作业成功 |
| 整套长检查 | **107 passed / 0 failed / 1 skipped**，exit 0 |

## 遗留（不挡本轮必须改，但要记下）

- **M3-7 的边界**：外部改动同时恢复长度、mtime 与 inode 的同长度改写，快照戳看不到；`history.verify` 逐行重算可兜底，已在记录与注释里写明。
- **`R223` 只试了 `--verdict pass` 一个筛选**；镜像、检验、时间、任务筛选由 `A-m3-7` 的测试覆盖，真机段没有再逐个试。
- **`R222` 1549 s、`R221` 663 s**；M3 段 4084 s。二分/矩阵的慢主要在被测机启动与判定，不在工具本身，但需要单独量“判定之外”的开销才能证明。
- **`target_m3_pair` 的两条 ignored 测试**需要 root 与旧固件；流水线没有跑。
- **普通用户直接 ping 工位地址会因 raw socket 失败**，套件用提权；这是工位用户环境，不是产品功能错误。

## 必须改

1. **N14 的驱动集成层没有完全做到（依据 N14 的“驱动集成”行）**：流水线只跑 `target_real_emulator` 的 7 条，`target_m3_pair` 的 2 条 ignored 没有被调用；网桥/tap、链路条件读回、写错误层的真驱动集成只在真机段有。应在流水线跑 `target_m3_pair`（有 root 的部分），或把不能跑的部分与环境原因写进 CI，而不是只留在 M3-2 的验收记录里。

2. **N14 的协议与内核层缺两个失败测试（依据 N14 的“N8 每个新方法与改动至少一条成功一条失败”）**：`target.list` 与 `net.list` 没有失败用例。其余六个方法有成功与失败。至少补“工位不存在”的失败断言。

3. **N14 的性能目标有两项没有量（依据 N14“矩阵、二分每一格、每一步在判定之外的开销各不超过 10 秒”）**：`R221`/`R222` 只有总时长，没有每格/每步的判定之外开销。应在 `R221`/`R222` 里记录每一格/每一步的起止与判定时长，或在验收记录里给出可复算的数。

## 建议

- 更新 README 的“计划中”，把已经实现的检验台、规模与故障注入移出未实现列表。
- `R223` 加一条按镜像或任务筛选的真机断言，与 `A-m3-7` 的测试呼应。
- 把 `target_m3_pair` 的 ignored 原因写进 `tools/hooks/README.md` 或 CI 注释，避免以后把“没跑”误读成“已跳过”。

## 第二轮

- 起点：`d7702dd`；工作区状态除已知改动与两份记录外没有新增源文件。
- 核对范围：三条必须改的补做、`target/reports/m3-12-run/`、N17 修订 4。

### 结论

**M3 可以收尾。没有必须改的。**

### 1. CI 跑 `target_m3_pair`

- 新增一步在“Test target driver with real emulators”之后：先以普通用户跑 `the_host_side_drives_every_m3_subcommand_of_the_real_tool`；再尝试加载 `bridge tun sch_netem ifb veth`，缺了就装 `linux-modules-extra-$(uname -r)`；然后以 root 运行 `a_network_a_tap_the_cable_and_the_probe_with_the_real_tool`，带 `SYSEMBLE_REQUIRE_LINK_CONDITIONS=1`。
- 测试侧：第二条测试在 `have_root_and_ip()` 为假时，如果要求链路的变量为 1，**断言失败**而不是 `return`；链路条件部分在要求变量为 1 时不再走 `else` 的“没有 netem 就跳过”。没有 root、没有 `ip`、没有 netem 都会失败。
- 这一步用到的 `sudo`、模块安装、`jq`、测试可执行文件路径都是 GitHub Ubuntu 机器上有的；`jq` 没有在 workflow 里显式安装，依赖 runner 镜像自带，**不是静默通过**（缺了这一步会失败）。
- **本轮没有推送，不能看到 CI 结果；按任务书记为“推送后看 CI”，不挡结论。**
- 没有发现“跳过却算通过”的路径：第一条测试是普通用户跑宿主侧；第二条测试的 root/`ip`/netem 缺失都被要求变量变成失败。

### 2. `target.list`、`net.list` 的失败测试

- `target_list_and_net_list_refuse_a_missing_workspace_and_a_bad_parameter` 对两个方法各断言：
  - 工位不存在 → `SYSEMBLE_NOT_FOUND`，且没有 `result`；
  - `env` 不是字符串 → `SYSEMBLE_INVALID_ARGUMENT`；
  - 已存在的工位照常回答。
- 与 `spec/api/v1.json` 的错误表一致：两个方法都列了 `SYSEMBLE_NOT_FOUND`、`SYSEMBLE_INVALID_ARGUMENT`；`target.list` 还列了 `PROTECTED`/`BUSY`，本测试没有触发那两种，但错误表与实现不冲突。

### 3. N17 修订 4 与计时

- **修订 4 的写法成立**：N10 的每一格、N13 的每一步加 `elapsed_ms` 与 `verdict_ms`；旧结果缺字段按 0；“判定之外”= `elapsed_ms − verdict_ms`（二分再减 `build_ms`）；等检验机名额算在判定里；R221/R222 检查差 ≤10000 ms 并打印。
- **代码起止与文字一致**：
  - 矩阵：`begun` 在格子开始时，`judging` 在 `judge_one`/自测开始前；`verdict_ms` 到判定返回；自测矩阵也有两项。
  - 二分：`begun` 在取提交说明之前；`verdict_ms` 从 `wait_for_verifier` 之前到 `verdict_of` 返回；`elapsed_ms` 到归类。
  - `m3_outside` 过滤 `not_started == null`，矩阵减 `verdict_ms`，二分再减 `build_ms`。
- **真机数**（`m3-12-run`）：
  - R221 四格 `[elapsed, verdict]`：`[125621,125621]`、`[126913,126913]`、`[121524,121524]`、`[124709,124709]`；判定之外 **0 ms**。
  - R222 plain `[elapsed, build, verdict]`：`[137265,1140,136022]`、`[141846,1137,140531]`、`[144036,1172,142680]`、`[140982,1145,139644]`、`[145702,1148,144383]`。
  - R222 broken：`[142319,1179,141043]`、`[141540,1148,140226]`、`[141198,1152,139854]`、`[1336,1146,0]`、`[137523,1150,136267]`。
  - 最大判定之外 **193 ms**（broken 第 4 步，跳过构建），远低于 10 000 ms。
- **N17 修订 4 可以生效。**

### 4. `m3-12-run` 的检查与 M3 `--long`

- 不起虚拟机的检查：格式化 0、静态检查 0、全工作区测试 **1399 passed / 0 failed / 4 ignored**、接口导出 0、真机脚本自测 55/0。
- 我自己重跑：格式化 0、静态检查 0、接口导出 0、真机脚本自测 55/0。全工作区第一次跑出现 `an_archived_workspace_survives_a_restart_as_archived` 的 `AlreadyRunning` 锁失败；单独重跑通过，第二次全量 **1399 passed / 0 failed / 4 ignored**。这是一次测试并行/残留锁的抖动，不改变 M3-12 的 1399 结果；记为遗留，不列必须改。
- M3 `--long`：**16 passed / 0 failed / 1 skipped**，exit 0；R224 按预期 SKIP（本 run 只跑 M3，M1/M2 不在这里）；N14 第 14 条的 M1/M2 仍以 `m3-final-long` 的 **107/0/1** 为准。
- R203 8.4% / 19.1%、`target link` 92 ms；R211 23.4 s；M3 段 4077 s。

### 遗留

- **第一次全量测试的锁抖动**：不是 M3-12 报告里的结果；单独重跑与第二次全量都过。建议查测试临时目录/运行时锁的并发清理，不挡收尾。
- **CI 的 `jq` 未显式安装**：runner 镜像目前有；建议在 step 里加安装或检查，避免镜像变化时才发现。
- **R224 在 M3-12 里 SKIP**：符合“只跑 M3”的预期；不退步仍由 `m3-final-long` 覆盖。

### 必须改

**没有。**
