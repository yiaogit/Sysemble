# README（英、西、中）M3 改写独立核对

- 起点 `d7702dd`；只读；没有构建、测试或起虚拟机。
- 核对对象：`README.md`、`README.es.md`、`README.zh-CN.md`、`docs/assets/readme/build.py` 与 `docs/assets/readme/*.svg`。
- 结论：**改了再推**。两处“现在能做什么”的说法把自测与封闭判定混在一起，三份语言都一样。

## 1. “现在能做什么”的证据

| 页面部分 | 依据 | 结论 |
|---|---|---|
| 工位、检查点、回退、记录 | `docs/acceptance/M1.md`、`tools/e2e/runtime_real.sh`、`crates/sysemble-runtime/tests/`；`A-m3-milestone.md` 第 14 条整套 M1 通过 | 符合 |
| 被测机、串口/屏幕/键鼠、保存点 | `docs/acceptance/M2-9-acceptance.md`、`A-m2-*`；`target_m3` 与 `target_real_emulator` 测试 | 符合 |
| 检验、判定、证据、`env tree` | M2 契约 L9、L10；`M2-9-acceptance.md`；`A-m3-milestone.md` 第 9–12 条 | 大体符合；**见必须改 1** |
| 多台、具名网络、链路、写错误、气球、时钟、端口、矩阵、二分、历史 | M3 契约 N5–N13；`A-m3-10-segment.md`、`A-m3-8-bisect.md`、`A-m3-milestone.md`；`m3_segment.sh` 的 `R201`–`R223` | 符合；**矩阵证据的说法见必须改 2** |
| 控制权、App、记录链 | `docs/design/0007-app-interface.md`、`docs/acceptance/A-interface.md`、`M1.md` | 符合 |
| 参考构建、验证/计划、镜像/live/安装 | `.github/workflows/ci.yml` 的 `schema`、`boot-smoke`、`desktop-smoke`、`live-smoke`、`install-smoke`、`tui-install-smoke`；最近一次流水线 `d7702dd` 成功 | 符合 |

- `check run` 是工作区里的**自测**，M2 契约 L5 明确“不产生进链的证据”；`verify` 才产生证据。页面把两者放在同一节后，写“每次判定都留下一个证据目录”，会把自测也算进去。**见必须改 1。**
- 矩阵的每一格在 `verify` 里有自己的证据；`check run` 的矩阵是自测，格子的结果只在任务结果里，同样没有进链证据。页面写“每一格是一次判定、有自己的证据”，没有限定封闭判定。**见必须改 2。**

## 2. 命令名

用 `target/debug/sysemble`（绝对路径；临时 `HOME`、`SYSEMBLE_HOME` 都在 `/tmp`）逐个跑 `--help`，**37 个命令全部退出 0**：

```text
env up 0; env exec 0; env run 0; env checkpoint 0; env restore 0; env reset 0;
env diff 0; job status 0; job logs 0; job wait 0; job cancel 0; history 0;
history verify 0; env down 0; env rm 0; env finish 0; gc 0; target up 0;
target down 0; target status 0; target wait 0; target serial 0; target ui 0;
target frame 0; target input 0; target exec 0; target copy 0;
target checkpoint 0; target restore 0; target diff 0; check run 0; verify 0;
evidence verify 0; env tree 0; validate 0; plan 0; bisect 0
```

- 没有使用装在别处的命令行；`target/debug/sysemble` 存在，时间 2026-12-07 06:28。
- `env restore`、`env reset`、`target wait`、`target checkpoint`、`target restore`、`target diff`、`check run`、`verify`、`evidence verify`、`env tree`、`validate`、`plan`、`bisect` 都是真实命令。

## 3. 数字

| 页面写法 | 出处原数 | 结论 |
|---|---|---|
| 约 7.8 秒启动 | `M1.md`：7,791 / 7,809 / 7,853 ms | 约 7.8，符合 |
| 约 18 毫秒短命令 | `M1.md`：18 / 19 ms 中位 | 符合 |
| 约 0.26–0.4 秒检查点 | `M1.md`：263 / 287 / 341 / 399 ms | 符合区间 |
| 约 7 秒恢复 | `M1.md`：6,610–7,513 ms | 约 7，符合 |
| 约 0.8 秒停止 | `M1.md`：780 / 798 / 838 ms | 符合 |
| 96 / 280 毫秒读屏 | `M2-9-acceptance.md`：文本中位 96、图形中位 280 | 逐字符合 |
| 约 23 秒判定固定开销 | `M2-9-acceptance.md`：中位 22,817 ms；`A-m3-milestone.md`：23.3 / 23.7 / 23.8 s | 符合 |
| 20 次里 20 次 | `M2-9-acceptance.md`：20 of 20 hold | 符合 |
| 约 30 秒到登录 | `M2-9-acceptance.md`：31.45 s | 约 30，符合 |
| 约 100 / 200 毫秒延迟 | `A-m3-10-segment.md`：101 / 201 ms；`R203` 另几次 101/201 | 符合 |
| 约 0.1 秒设置链路 | `R203`：87 ms（run3）、104 ms（run2）、126 ms（run1） | 约 0.1，符合 |
| 最多 8 台 | M3 契约 N4：8 | 符合 |
| 64 次判定 | M3 契约 N13：64 | 符合 |
| 10 000 个候选 | M3 契约 N13：10000 | 符合 |

- M1 表里的五个数都能在 `M1.md` 的多次真机记录里找到同一量级；0.26–0.4 是多次 263–399 ms 的区间，不是单次。

## 4. 已知限制

- 页面上的 14 条限制逐条成立：不是安全边界；证据只发现不阻止；检查点不含仓库；被测机是模拟的；停工位断电；不配置被测机；二分第一父/64/10000；只在虚拟机验证；无正式签名；规格多于构建器；参考构建依赖源码树；`/work` 属组；`ping` 需 `sudo`；记录校验盲区；`env diff` 时间戳盲区。
- **应补一条**：`check run` 是自测，**不留下进链证据**，只有任务结果；页面“每次判定都留下证据”与它相反。这与必须改 1 是同一处。
- 没有发现 M2/M3 的其他限制被漏掉；矩阵顺序、二分第一父、网络无 DHCP 都已写。

## 5. “计划中”

- **界面与信任**：M4（完整界面、签名与公证、审批点、凭据、证据保护二级、基线/闸门）。
- **更多被测机**：M5（参考构建搬进工位、宿主平级 arm64、Android、虚拟硬件档案、Linux 宿主）。
- **评测**：M6。
- 与 `M-task-plan.md` §2、§8 一致；没有把计划中的写成已有，也没有把已有的写成计划中。
- **注意**：页面把“参考构建搬进工位”列在计划中；参考构建现在仍在 Linux CI（`builders/debian`），符合。

## 6. 三种语言

- 三份都是 180 行；章节、表格行、命令、数字、链接数量相同。
- 数字逐项相同：7.8、18、0.26–0.4、7、0.8、96、280、23、20/20、30、100/200、0.1、8、64、10000。
- 链接各 21 个，目标相同。
- **一处多说**：西班牙语控制权一节多一句“La interfaz aún no está en español.”；英语/中文只说“中文与英文”。这不是错误事实（界面确实还没有西班牙语），但按“三种语言逐段对照，没有一种多说”应统一。**列为建议。**

## 7. 链接

- 三份各 21 个相对链接，全部存在；`http(s)`、锚点与 `mailto` 除外。
- 图片链接 `docs/assets/readme/architecture.*`、`checkpoints.*`、`control.*` 都存在。

## 8. 图

- `docs/assets/readme/` 下 18 个 SVG 与 `target/reports/tasks/p37-svg-sha256.txt` 全部 `OK`（18/18）。这是另一台机器用同一个生成器生成的摘要，说明生成器确定。
- `architecture.{en,es,zh}.{dark,light}.svg` 的 `grep -c -i -E 'planned|previsto|计划中'` 都是 **0**。
- 只有 `architecture.*` 六个 SVG 与 `build.py` 有改动；`checkpoints.*`、`control.*` 没有改动。
- `build.py` 的 `ARCH` 三种文字与 README 一致：工位是被测机的宿主；封闭检验机 agent 进不去、取输入、重做检验并留下证据；没有“计划中”的标签。
- `target/reports/m3-12-run/report.md` 在核对时还不存在；18/18 的摘要检查已经独立通过。

## 9. 用词

- `git diff HEAD -U0 -- README.md README.es.md README.zh-CN.md docs/assets/readme/build.py docs/assets/readme/` 的新增行里，任何模型、工具、厂商的名字（照约定的检查式逐个查）都没有出现。
- 页面里的平台/工具名（虚拟化框架、写时复制、模拟器、Debian/Ubuntu）是已有事实的指称，不是模型或厂商宣传。

## 必须改

1. **“每次判定都留下一个证据目录”把 `check run` 也算进去了**（三份语言的“检验、判定与证据”一节）。M2 契约 L5 明确 `check run` 是自测、**不产生进链证据**，只有任务结果；`env tree` 也只能显示有证据的判定。改成“每次封闭判定（`verify`）留下证据”，并在限制里加一句“自测不留下进链证据”。
2. **“矩阵每一格是一次判定、有自己的证据”没有限定 `verify`**（三份语言的“规模与故障”一节）。`check run` 也支持矩阵，但它的格子是自测、没有进链证据。改成“封闭判定的矩阵每一格……”或明确只在 `verify` 下成立。

## 建议

- 西班牙语控制权一节多出的“界面还没有西班牙语”可以加到英语/中文，或从西班牙语删掉，使三份逐段一致。
- 页面里的“最近一次流水线”没有给 run 号；可以在证据链接旁加日期或 run 号，方便复核。

## 第二轮

- 起点 `d7702dd`；三份 README 已改；只读核对；没有改别的文件。
- 结论：**可以推送**。

### 两处必须改

1. **“每次判定”与 `check run`**：三份都已改为 **`verify` 的每次判定**；`env tree` 那一句改为“这些判定”，不再把自测算进去。英语 `Each verdict of verify`；西班牙语 `Cada veredicto de verify`；中文 `verify 的每次判定`。
2. **矩阵**：三份都写明“用 `verify` 时每一格是一次判定、有自己的证据；用 `check run` 时各格是自测”。英语 `with verify ... (with check run the cells are self-tests)`；西班牙语 `con verify ... (con check run las celdas son autopruebas)`；中文“用 `verify` 时……（用 `check run` 时各格是自测）”。
3. **已知限制**：三份都加了“自测不留证据”一条；`check run` 的结果只在任务里，证据来自 `verify` 及其上的矩阵、二分。

### 重新核对

- **三种语言**：三份都是 181 行；章节、表格行、命令、数字、链接数量相同；没有一种语言少说或多说。西班牙语保留“界面还没有西班牙语”的事实，按任务书保留。
- **链接**：三份各 21 个相对链接，全部存在。
- **数字**：7.8 / 18 / 0.26–0.4 / 7 / 0.8 s、96/280 ms、约 23 s、20/20、约 30 s、约 100/200 ms、约 0.1 s、8/64/10 000 都仍在，未因这次改写变化。
- **图**：18 个 SVG 与 `p37-svg-sha256.txt` 全部 `OK`（18/18）；architecture 六个的 planned/previsto/计划中 计数仍是 0；只有 architecture 与 `build.py` 有改动，`checkpoints`、`control` 未改。`target/reports/m3-12-run/report.md` 已存在，第 2 步的 `wrote 18 files` 与 18/18 摘要一致。
- **用词**：新增行里，任何模型、工具、厂商的名字（照约定的检查式逐个查）都没有出现。
- **命令名**：本轮只改文字，命令表没有变；第一轮的 37 个 `--help` 全部退出 0 仍适用。

### 新问题

没有发现。两处必须改都只在说法上收紧，没有带出新的数字、链接或语言差异。

### 必须改

**没有。**
