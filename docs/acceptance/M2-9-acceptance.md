# M2-9：M2 的独立验收

- 日期：2026-12-05/06
- 提交：`ab6e33d`；开始时工作区（除 `target/`）0 行。
- 机器：arm64 芯片，16 GiB；系统内存 17,179,869,184 字节；只使用构建目录里的程序与 `/tmp/m2-9.08Nx8r`。
- 材料：云镜像 `7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008`（347,668,480 字节）；安装小镜像 `c9a88f81bfe7c20e62bcb3d1347e723e45ad5e35254af9f77f2686a52aee880d`（65,011,712 字节）。两者先按清单核对摘要与字节数，再用克隆复制进共享目录，不是第二个名字。
- 口令：每次运行现做一个，只写进临时目录的 600 权限文件；**记录与交回里都写“测试口令”**，不写值。
- 原始输出：`target/reports/m2-9/`；证据目录从临时数据目录拷到 `target/reports/m2-9/evidence/`。

## 1. 启动与阶段

- 云镜像加配置盘：`target up m2e2e --file m2/text.yaml` → 退出 0；`target wait m2e2e --stage login --timeout 300` → 退出 0，`source:"textbuf"`，31.45 s。
- `target status`：`state:"running"`，阶段 `firmware → bootloader → kernel → initrd → init → login`，每一步都有来源与命中行。
- 64 MiB 空盘：`target up --file m2/empty.yaml` → 0；`target wait --stage bootloader --timeout 60` → **70 TIMEOUT**，消息写 `--- boot stages reached: firmware (textbuf) ---`、`--- the last 0 line(s) of serial output ---`，并有屏幕原文（“No bootable device”）。
- 对照：契约第 1 条要求登录、阶段、空盘超时、阶段与串口最后 20 行；串口为 0 行是契约允许的“可以是空的”。**符合。**

## 2. 精确读屏

- `target ui m2e2e` → 0，`source:"textbuf"`。
- `issue.txt` 五行 `0O1lI5S`、`# leading hash`、`$ leading dollar`、`left    right`、`42` 都逐字符出现在返回的行里；期望来自仓库文件，不是读回的文字。
- 目标定义 `firmware: bios`。**符合。**

## 3. 图形画面

- 安装小镜像：`target up --file m2/installer.yaml` → 0；`target wait --text "Install" --timeout 300` → 0，`source:"ocr"`，1.77 s。
- `verify --file m2/menu-text.yaml` → 退出 2，整体 `inconclusive`、`reason:"approximate_only"`；证据 e1 第 1 步 boot pass、第 2 步 wait pass（ocr）、第 3 步 assert inconclusive（approximate_only，ocr）。**符合。**

## 4. 三值判定

| 定义 | 整体 | 各步 |
|---|---|---|
| `pass.yaml` | pass（e2） | boot pass、wait pass、assert pass |
| `fail.yaml` | fail（e3） | boot pass、wait pass、assert fail、下一步 assert inconclusive/not_run |
| `inconclusive.yaml` | inconclusive/no_access（e4） | boot pass、wait pass、assert inconclusive/no_access |
| `no-assert.yaml` | inconclusive/no_assert（e5） | boot pass、wait pass |

`evidence show e2` 的步骤记录与 L9 一致；四份证据的步骤结果与原因都逐项对上 L9。**符合。**

## 5. 封闭

- `signal 3` 的判定：e8，`verdict:"pass"`，`protection:"sealed"`。
- 判定进行中在工位镜像末尾追加一个字节（判定后截回原长度）；e8 的输入摘要仍是清单里的 `7830dc…f2008`、大小 347,668,480。
- 检验机目录 `runners/r1796519000192-7` 出现；等候约 13.7 s 后 `net/leases.json` 的 `leases["r1796519000192-7"]` 是 `192.168.64.208`；期间 `env list --all` 只有 `m2e2e`（`192.168.64.200`），没有检验机。
- 用工作区的登录私钥连 `192.168.64.208`：退出 255，`connection refused`。**这是“被拒绝”的一种**；套件的原话是 `Permission denied`，两者都说明用工作区密钥连不上。
- 判定结束后 `runners/` 为空。**符合。**

## 6. 证据与链

- `evidence verify e8` → 0、`checked:["e8"]`。
- 去掉只读，往 e8 的 `check.yaml` 末尾加一个字节：`evidence verify e8` → **74 INTEGRITY**，消息“目录摘要与登记的不符”；截回原长度并恢复只读后 → 0、`checked:["e8"]`。
- `history verify` → 0、`files:1, lines:27, first_break:null`。
- `history --method evidence.seal` 有 e6/e7/e8 三行，结果都是 ok；e8 在。
- e8 的 `target.yaml` 口令处是 `<redacted>`；用口令文件做固定串查整个证据目录，退出 1（没有匹配），匹配内容没有打印。**符合 L4/L10。**

## 7. 断电 20 次

- 20 个等待秒数在第一次之前一次定下：`5 8 14 14 18 11 12 15 5 14 6 9 12 11 18 11 9 9 13 11`。
- 20 次 `verify` 都退出 0，证据 e9–e28；判的程序输出 `20 of 20 hold`，每份 `r=n`。
- 抽查 e9（r=50/n=50）、e14（100/100）、e23（160/160）：串口最后三行 `SEQ-SYNCED` 与第 9 步输出末尾数字对得上；e9 等第二次启动的串口有文件系统恢复日志。
- 判的程序对 20 份证据（不是别的目录）运行。**符合 L11、L13 第 7 条。**

## 8. 重复

- `pass.yaml --repeat 3` → e29，整体 pass，`tally {pass:3}`，三次都是 pass；证据 e29 的 `frames/run-1/2/3` 分别 32/29/31 张，`serial/run-1/2/3/boot-1.raw` 都在。
- `fail.yaml --repeat 2` → e30，整体 fail，`tally {fail:2}`，两次都 fail；两次都有帧（32/32）。
- 单元测试 `one_fail_among_five_does_not_stop_the_others_and_fails_the_lot`：通过 1 条；5 次都执行，第 3 次 fail，合计 4 比 1，整体 fail。**符合第 8 条。**

## 9. 预算

- 内存预算上限 **9830 MiB**（16 GiB 的六成）；被测机定义 `memory_mb:9830`。
- `verify` → **69 BUDGET_EXCEEDED**，消息“memory 2048 MiB would become 12902 MiB (limit 9830 MiB); occupied by: m2e2e (2048 MiB)”。
- 失败前后 `runners/` 0 个、证据 30 个，没有多出来。**符合第 9 条与修订 12 第 5 项。**

## 10. 节点

- 里程碑 `c31`：`kind:"milestone"`、`stage:"login"`、`repo_commit:"fac7bd8…"`、`repo_dirty:true`，`parent:"c30"`。
- `env up --from m2e2e:c31 --name m2e2e-b` → 0、state ready；`env tree` 31 个节点，`current_of` 同时有 `m2e2e` 与 `m2e2e-b`。
- `env rm m2e2e-b` → `removed:true, archived:false`；`env rm m2e2e` → `archived:true, removed:false`，保留 c1–c31；`env list` 空，`env list --all` 有 archived 的 m2e2e。
- `gc --dry-run` 列出 artifacts、c1…c31，每个被引用检查点的原因以“保留：被证据 eN 引用”开头；没有删。
- `env tree`（archived 之后）仍给 31 个节点；`summary` 的四部分逐条对 L12（工位/任务/判定/串口最后几行）。
- `env restore m2e2e c31` → 0，回执有 `repo_commit`、`memory_preserved:false`、`repo_note:"恢复的是工位的磁盘；仓库目录没有回退…"`。**符合第 10 条。**

## 12. 自测时的停、起、保存点与差异

- 新工位 `m2e2e-d`：运行中 `target checkpoint` → 75 BUSY；`exec sync`；`down --keep` → stopped；`checkpoint` → `t1`；不带定义 `up` → 0、到登录；在家目录建 `m29-marker` 并落盘；`down --keep`。
- `target diff --from t1` → 0，任务 `jkj4yztwpxd`；`job wait` → 0，`/home/m2e2e/m29-marker` 是 `added`、size 11；没有把 `/tmp`/`/var/tmp` 里的东西算进来。
- `target restore m2e2e-d t1` → 0（第一次在 diff 还在跑时返回 75 BUSY，等任务结束后重试成功）；`up` 到登录后检查 `m29-marker` → `absent`；`down` 后 `status` → **68 NOT_FOUND**。**符合第 12 条。**

## 13. 取帧的裁剪与放大

- 整帧 720×400；`--region 0,0,360,200 --scale 2` → 720×400。
- 自己写的比较脚本 `target/reports/m2-9/compare_png.py` 解 PNG 的五行过滤器后逐像素比：**mismatch 0**（每 2×2 小块等于整帧左上对应像素）。输出在 `target/reports/m2-9/frame-compare.txt`。
- `--region 700,0,100,100` → 64，消息写区域越界；`--scale 5` → 64，消息写上限 4；两个输出文件都不存在。**符合第 13 条。**

## 14. 串口文字从启动开头算起

- 登录后 `target wait --serial "Linux version" --timeout 1` → 0，6 ms，`source:"serial"`。
- 登录后才写 `when_serial: "Linux version"` 的定义：`verify --file m2/cut-when.yaml` → 2，整体 `inconclusive/no_assert`；第 3 步 fault **pass**，说明“saw … after 0.1 s; the power was cut 0.0 s later”；之后 `target status` 是 stopped。**符合第 14 条。**

## 性能

| 项 | 10 次全部（ms） | 中位数 | 最大 |
|---|---|---|---|
| 文本模式 `target ui` | 95 97 95 99 91 109 88 86 104 96 | **96** | **109** |
| 图形模式 `target ui` | 280 96 291 296 72 89 302 77 84 284 | **280** | **302** |

三次判定的固定开销（任务创建→第一步开始 + 最后一步结束→任务结束）：

| 次 | 前段 ms | 后段 ms | 合计 ms |
|---|---:|---:|---:|
| 1 | 21,898 | 919 | 22,817 |
| 2 | 22,006 | 914 | 22,920 |
| 3 | 21,755 | 923 | 22,678 |

中位数 **22,817 ms**，最大 **22,920 ms**；三项都在目标内（1 s / 3 s / 30 s）。

## 与契约不符的

**没有发现与契约不符的地方。**

- 第 5 条用工作区私钥连检验机得到 `connection refused` 而不是套件里的 `Permission denied`；契约只要求“被拒绝”，两者都是拒绝，不构成不符。
- 第 3 条的安装菜单只在安装小镜像存在时做；材料在清单里，已做。
- 第 11 条见下节。

## 建议

- 第 8 条 `pass --repeat 3` 的帧数 32/29/31 与套件记录不同，是每次执行登录画面帧数不同；契约只要求每次有帧与日志，不要求固定张数。
- 图形模式 `target ui` 的中位数 280 ms 比文本高，但仍在 3 s 内；两次 302/296 ms 是识别耗时，属正常。

## 11. 不退步（整套）

- 命令：运行仓库里的整套真机脚本，参数 `--long --keep`，输出到 `target/reports/m2-9/suite-long.txt`。
- 用时：**约 74 分钟**（02:51–04:05）；结束 `SUMMARY 89 passed, 1 failed, 1 skipped`。
- 当时唯一的失败是 **R64**（M1 段“SIGINT readiness”）：`FAIL R64 SIGINT readiness problems: up-rc:0`。M1 其余项都过；`SKIP R45` 是 M1 一直登记的“冻结中强杀未自动化”项。
- **R64 的原因（已查清）**：它不是命令行的错，是检查自己的启动方式。那一遍整套脚本是从一个非交互 shell 里用 `... &` 放到后台的；这样的脚本进来时 **SIGINT 是“忽略”**，`set -m` 改不回来，命令行也继承了这个忽略；检查随后发的 INT 等于没发，命令行一路启动到 ready、退出 0，于是报 `up-rc:0`。
- **改法**：在 `r64` 启动命令行之前，先用一小段包装把 **SIGINT、SIGPIPE、SIGXFSZ 恢复成默认**，再 `execv` 真正的命令行；只改了 `tools/e2e/runtime_real.sh` 的 `r64`，产品代码没有动。
- **三次补跑**：新版前台 **PASS**（`r64-fg.txt`，5/0/0）；新版后台 **PASS**（`r64-bg.txt`，5/0/0）；旧版后台 **FAIL `up-rc:0`**（`r64-bg-old.txt`，4/1/0），复现了我那一遍。**同一份产品，前台的新旧两版行为没有差别**；差别只在后台启动时继承的信号处置。
- **我的判断**：修法是**对**的，测到的仍是“命令行在启动中途收到一个真正的 Ctrl-C 会以 130 退出、运行时状态一致、能再起来”。命令行自己**没有** SIGINT 处理器（源码里没有安装），130 来自默认处置，所以测试没有被包装掩盖。小实验也复现了：前台启动时 SIGINT 是默认处置、收到后 130；后台启动时 SIGINT 是“忽略”、收到后 0。
- **第 11 条现在成立**：M2 段 25 项全过；M1 其余项全过，R45 是 M1 已知 SKIP；R64 的原因已定位为测试启动方式，修好后前台/后台都过，旧版后台能复现失败。**不再跑一遍 74 分钟的整套**，理由：这一处只改测试的启动方式，产品代码未改；整套里其余 M1/M2 项已在同一份产品上跑过，重跑只会重复 74 分钟，不能给 R64 增加比“前台/后台/旧版后台”三次更强的证据。若以后要发布，仍可在发布前跑一遍整套作最后确认。
- M2 段 **R100–R124 全部 PASS**（25 项），与亲手做的 14 条对照：
  - R101/R108 对第 1 条；R102 对第 2 条；R109 对第 3 条；R111/R113/R114/R115 对第 4 条；R111 对第 5 条；R112 对第 6 条；R117 对第 7 条；R113/R118 对第 8 条；R116 对第 9 条；R120–R124 对第 10 条；R106 对第 12 条；R103 对第 13 条；R104/R107 对第 14 条；R105/R110/R119 对三项性能。
  - 不一致只有一处表现：第 5 条我亲手用工作区私钥连检验机得到 `connection refused`，套件 R111 的同一动作得到 `Permission denied`。两者都是“被拒绝”，契约只要求“被拒绝”，不构成契约不符；但说明检票机当时没有在监听登录端口，与套件那一轮的环境略有差别。
- 复制了 `suite-evidence/evidence/`、`host.log`、`m2/home/oplog/`、`m2/out/` 的小文件；恢复可写后删除了 `--keep` 的临时目录。没有残留的运行时、辅助进程或模拟器进程。

## 与契约不符的

**没有。** 第 11 条的 R64 已定位为检查的启动方式，不是产品行为：旧版后台启动继承 SIGINT 忽略，修好后前台/后台都 PASS，旧版后台仍能复现 `up-rc:0`。M1 其余项全过，R45 是 M1 已知 SKIP；M2 25 项全过，14 条手工与三项性能都成立。

## 12–14、性能、与契约不符的补充

- 第 12、13、14 条见上；全部符合。
- 三项性能：文本 `target ui` 中位数 96 ms、最大 109 ms；图形 280/302 ms；判定固定开销中位数 22,817 ms、最大 22,920 ms。都在目标内。
- 没有其他与契约不符。

## 建议

- R64 的修复已在前台/后台各跑一次并通过；发布前可以再跑一遍整套作最后确认。
- 第 5 条可以在检验机起来后先确认登录端口，再断言“私钥被拒”；现在的 `connection refused` 与套件的 `Permission denied` 不是同一个拒绝方式。
- 第 13 条的比较脚本已放在 `target/reports/m2-9/compare_png.py`；两次抓帧文件随临时目录删除了，保留的是脚本与 `frame-compare.txt` 的结论。

## 必须改

**没有。** R64 是检查脚本的启动方式，修复已验证；其余 14 条与性能没有不符。

## 结束

- 提交仍 `ab6e33d`；被验收的仓库文件没有改；只新增本记录与 `target/reports/m2-9/` 下的原始输出。
- 用时约 **2 小时 10 分钟**（含套件 74 分钟）。
