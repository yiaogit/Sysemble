# M4a 里程碑独立验收

## 起点

- 提交 `8899526`；与远程 `main` 相同。
- 工作区状态排除 `target/`：空。
- 构建目录：`/tmp/a-m4a-ms-target`（桌面宿主 `/tmp/a-m4a-ms-tauri-target`）。
- 真机长检查输出：`target/reports/m4a-final-long/run.log`（只放文字）。
- 开始前 `/tmp` 可用 **38 GiB**；只看到测试宿主 37289。

## 结论

**不可以收尾。** 长检查本身 125 通过、0 失败、1 跳过；跳过的是 R45（冻结检查点时杀运行时的真机项），而 Q15 第 11 条写的是 M1–M3 真机套件“全部通过”。R45 仍只是单元/guest 测试覆盖，M4a 没有把它作为已接受例外写清，因此第 11 条不能判为完全成立。

## 第一部分：Q15 第 1–11 条

| # | 契约要求 | 证据与我自己核对的 | 结论 |
|---|---|---|---|
| 1 | 五个用户方法从套接字被拒、无效果；受信测试宿主声明用户也拒 | `m4_credential_acceptance` 的登记/删除拒绝；`m4_approval_acceptance` 的 `gate.set`/`approval.decide`；`m4_review_acceptance` 的 `review.decide`；测试主机验收里的受信声明测试 | **成立**（五个方法分散在三个验收文件；断言了错误码与效果不变） |
| 2 | network/rm 等待、同一任务、拒绝/过期/重启/超时 | R301（等待、重启、过期时刻、`job.wait` 超时）、R303（同一任务、网络开）、R304（拒绝、批准、归档） | **成立** |
| 3 | 接管后批准失败；等批准时工位被删 cancelled | R305；`m4_approval_acceptance::a_request_waiting_on_a_workspace_that_is_removed_is_cancelled` | **成立**（删除那半句由该测试断言任务 cancelled、再决定 INVALID_ARGUMENT） |
| 4 | 政策文件外部改、全开、保存恢复 | R302 三种改法、`source`、全开、保存后 `ok` | **成立** |
| 5 | 四类决定都经验证者；不通过/取消不提交 | App 测试 `registering_a_credential_always_asks_the_owner_first`、`turning_a_gate_off_asks_the_owner_and_turning_one_on_does_not`、批准豁免的测试；**批准发布属 M4b**，本包没有入口 | **成立**（M4a 三类；发布未做） |
| 6 | review.request 后确认/驳回；树/摘要可见；决定节点在 env.rm 后仍在 | R306（决定、树、摘要）、R316（归档保留） | **成立** |
| 7 | 八条规则各自命中/不命中；文件名不同不比；无名字写明 | `m4_review_pack_acceptance::every_rule_hits_and_misses_through_the_pack` 与规则单元测试；断言了 `check_file` 同/异与 `not_compared` | **成立** |
| 8 | 凭据登记、挂上审批、SSH 私钥、令牌、target.exec/串口遮盖、摘要去值、摘下失效 | R310–R317、R320、R321 全部 PASS；R320 真机断言 target 输出/串口/证据名与清单干净，R321 target-only sshd | **成立** |
| 9 | baseline 偏离/豁免/`:0`/总结果 | `m4_baseline_acceptance::a_verdict_with_a_baseline_lists_deviations_and_waivers_change_the_overall_result`；R322 真机 `minimal` | **成立**（R322 的登录与 world-writable 通过，唯一偏离 listeners:3） |
| 10 | 每屏浅/深/三种宽截图；键盘完成四种决定 | `ui-tests/logic.test.js` 的 `pendingKey`：A 批准、D 拒绝（Enter 提交）、C 确认、R 驳回（Enter 提交）；截图与观感**由用户亲手核对** | **自动化部分成立；截图/观感不由我判** |
| 11 | M1–M3 真机套件全部通过 | 本次长检查 | **不成立**：125/0/**1 SKIP R45**；Q15 写“全部通过”，M4a 未把它列为已接受例外 |

修订 1–5 的实现与修订后条文一致；本轮只重做 Q15，不重做修订复核。

## 第二部分：跑

- 根工作区：格式化 0；静态检查 0；测试 **1502 通过 / 0 失败 / 5 忽略**。
- 桌面宿主：格式化 0；静态检查 0；测试 **178 通过 / 0 失败 / 2 忽略**。
- 界面逻辑：**38 通过 / 0 失败**。
- 长检查：`tools/e2e/runtime_real.sh --long --tmp /tmp/a-m4a-ms-run-jReUXd`，开始 **2026-12-08T09:48:04Z**，结束 **2026-12-08T12:13:48Z**，约 **2 小时 26 分**。
- `SUMMARY 125 passed, 0 failed, 1 skipped`。
- 分段：M2 **2507 s**；M3 **4063 s**；M4 **515 s**；M1 项在长检查前部。
- **SKIP R45 全文**：`R45 runtime kill during a frozen checkpoint is not automated in this script; it needs a controlled long freeze and is covered by unit/guest tests`。
- 没有 FAIL。R311 在第五轮报告里因未选 R301 失败，本轮实际 PASS；R03 磁盘问题本轮未出现。
- 结束 `/tmp` 可用 **32 GiB**；进程只剩 **37289**。
- R322 原文：`listeners:3`，监听地址 `0.0.0.0:5355 0.0.0.0:8080 [::]:5355`；22 与回环地址不出现；证据 sealed。

## 第三部分：用户亲手核对清单

1. **设备主人验证（第 5 条）**：在 App 里点“登记凭据”、把审批规则从开改为关、批准一条基线豁免；每次应先弹系统验证。验证不过/取消时，不应发出请求，也不应留下操作记录。
2. **发布批准**：M4b 才有；本包不要求。
3. **通知**：在“设置”里开/关两种通知；制造一条新的等批准和一次任务失败；看系统通知是否出现、是否只有一句、是否不含参数。再关掉开关，确认只影响以后的新事项。
4. **钥匙串**：登记一条令牌后，在系统钥匙串里应看到一个服务名以固定的凭据前缀开头、账户名为凭据名的条目；值不应在 App 的其他文件或日志里。
5. **菜单栏**：有等批准/请确认时，图标上的数字应等于两者之和；0 时不应显示数字；最上面一项“有 N 件事需要你处理”只在有事时出现，点它应打开窗口并转到待处理。
6. **界面截图与观感（第 10 条）**：每屏浅色、深色、窄/常规/宽三种宽度各截一张；看信息密度、主操作、文字是否被截断；这一项由用户判，我不判。
7. **键盘**：只用键盘完成批准、拒绝、确认、驳回；看焦点是否落到下一项、Esc 是否收起说明框。

## 必须改

1. **Q15 第 11 条的 R45 仍 SKIP**：要么补“冻结检查点时杀运行时”的真机项，要么在 M4a 收尾记录里明确写“R45 是已接受例外，由单元/guest 测试覆盖”，不能把 125/0/1 说成“全部通过”。

## 建议

- R322 的“偏离恰好 `listeners:3`”是测试镜像固定材料；换镜像要一起改，并在 fixtures 里标注。
- 第 1 条的覆盖表建议写全三个验收文件，不只写 `m4_*`。
- 长检查 R45 的跳过原因应进任务书/里程碑记录的已知例外，而不是只留在脚本输出里。

## 记录

- 本文件之外没有改被验收文件。
- 长检查只写文字到 `target/reports/m4a-final-long/`。

## 第二轮

### 开始前核对

- 起点 `8899526`；清单 5 个；指纹 `f889a53e7a43b3ffababbee9607ef2f3b063e204c7bd7465e5480e5031992a98`。
- 工作区状态排除 `target/`：6 项（5 个清单文件加本记录）；本记录摘要 `e8720839…`。
- `/tmp` 可用 **31 GiB**；进程只有 **37289**。**符合。**

### 1. `checkpoint_hold` 与 R45

- `SupervisorConfig.checkpoint_hold` 默认 `None`；只有测试主机读 `SYSEMBLE_TEST_CHECKPOINT_HOLD_MS` 时设置；App 与正式运行没有任何地方设置它。**不会在产品里打开。**
- `r45` 断言链：先写文件并同步；换带停住的测试主机；等标记；确认 `helper.paused == true`；`kill -9` 测试主机；helper 退出；检查点列表数量不变、没有 `r45`；状态 stopped/failed；重新起来后旧文件还在；根与家目录可写；下一次检查点成功且只多一个；半成品留给 `gc`。
- 断言不会把“什么都没发生”当通过：没有标记会走超时分支失败；没有 paused 会失败；没有真正 kill 时 helper 不会退出；旧文件、可写、下一次检查点都要求真执行。
- 失败路径：未进窗口时杀检查点、停主机、重起主机、置 `UP_OK=0`；`kill -9` 后重起失败也置 `UP_OK=0`。环境变量只在起“停住的测试主机”时给，起好即取消。
- **反证“等移到 pause 之前”没有变红**：实际暂停命令已经发给 helper，`env.status` 的 `paused` 仍为真。这个反证没有改到契约要求的那一点，不是测试漏洞。**R45 的“机器真的暂停”断言仍有效。**

### 2. App 的焦点

- `focusKey` 只在焦点原本位于当前视图根内时记录；命令面板、窗口外元素不在根内，不会抢。`restoreFocus` 先看当前焦点是否还在文档里，找不到同类同字元素才落到决定列表或视图第一个按钮。
- 决定完成后焦点落到 `#view-inbox .decisions`；对比页说明框的 Esc 只清 `noting`，整页保留。
- 界面逻辑测试 **38 通过 / 0 失败**。**通过。**
- 没有 DOM 级测试证明“焦点原本在设置表单时会恢复”；这需要浏览器/桌面测试，列为建议。

### 3. 跑 R45

两遍 `--only R44,R45,R46`，各自新的临时目录：

1. `PASS R45 kill -9 in the frozen window (machine paused): the machine went down with it, no checkpoint recorded, earlier writes kept, file system writable, next checkpoint works (half-made directories left for gc: 1)`；`SUMMARY 7 passed, 0 failed, 0 skipped`。
2. 同一行、同一 SUMMARY。

两遍结束进程都只剩 **37289**；`/tmp` 可用 **31 GiB**。

- 根格式化 0；静态检查 0。
- 运行库与测试主机测试：**991 通过 / 0 失败 / 5 忽略**。
- 界面逻辑：**38 通过 / 0 失败**。

### 4. 反证

| # | 改动 | 结果 |
|---|---|---|
| 1 | 把 `checkpoint_hold` 的等待移到“本地 paused 标记”之前 | **没有变红**：helper 已经收到暂停命令，`paused` 仍为真；反证没有改到契约要求的那一点 |
| 2 | 让 `checkpoint_hold` 不写标记、只停住 | R45 **红**：`the checkpoint never reached its frozen window within 30 s`；失败路径停掉检查点、停主机、重起主机；进程只剩 37289 |

反证构建放在 `/tmp/a-m4a-ms-target`，通过 `E2E_TESTHOST`/`E2E_CLI` 指过去；改回后清单指纹回到 `f889a53e7a43b3ffababbee9607ef2f3b063e204c7bd7465e5480e5031992a98`。

### 5. Q15 第 11 条

第一轮长检查 **125/0/1**，唯一缺的是 R45；这一轮 R45 在新代码上连跑两遍都 PASS，且失败路径清理干净。其余 M1–M3 项没有变化，不需要为 R45 一项重跑整套长检查；推送前钩子会再跑默认的一套。

**第 11 条现在成立。**

### 结论

**M4a 可以收尾。** 第一轮的必须改已经由真机 R45 补上，两遍通过；没有新的必须改。

建议：给 App 焦点恢复补一个浏览器/DOM 测试；R45 的“等移前”反证换一种真正在 pause 命令之前停住的方式，才能验证“必须已经暂停”这一句。
