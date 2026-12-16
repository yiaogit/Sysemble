# S35：平级被测机的断电是否逼真，判定的各段开销

- 日期：2026-12-15（UTC）。
- 结论：**S35-1 成立**。20 轮全部满足 `r ≤ n ≤ r + 10`（20 轮的 `n − r` 都是 0）；20 轮的停法都是辅助进程收到停止命令后对虚拟机的强制停止（辅助进程日志 `teardown: stop-command`），没有一轮走到“等 10 秒后杀辅助进程”。S35-2 的数见第 4 节。
- 数据目录：[2026-12-15-s35/](2026-12-15-s35/)（只含文本；文件对照见该目录的 `README.md`）。
- 程序：[`tools/e2e/s35_peer_power_cut.sh`](../../tools/e2e/s35_peer_power_cut.sh)、[`tools/e2e/s35_sparse_copy.py`](../../tools/e2e/s35_sparse_copy.py)。

## 1. 目的

MP2 契约草稿第 4 节第 1 条的门槛：平级被测机（`backend: peer`）的断电，在现有代码里就是 `target down --keep`——运行时发停止并等 2 秒回话，辅助进程收到后调虚拟化框架的**强制停止**（不通知客户机），之后最多再等 10 秒让它退出，仍没退出才杀辅助进程；盘按 cached + fsync 挂。M2 契约 L11 量过的是模拟器上的另一种停法、另一种缓存方式，不能搬过来。

这次不写产品代码，只在真机套件已有的那条真代码路上量：

1. **S35-1（主要）**：经 `target up --file`、`target exec`、`target down --keep`、不带 `file` 的 `target up`，在一台 `network: ssh` 加 `access.ssh` 的平级被测机上跑 20 轮断电，看上一轮最后一条 `SEQ-SYNCED <r>` 与下一次开机读到的 `SEQ-LAST <n>` 是否每轮都满足 `r ≤ n ≤ r + 10`。
2. **S35-2（次要，同一套环境）**：量 `target up --file`、`target down` 的固定开销；另量同一卷上不走克隆的 2 GiB 与 6 GiB 稀疏镜像块拷贝的用时与实际占用。

## 2. 环境与做法

- 宿主：arm64 macOS 26.6.2（build 25G83），10 核，16 GiB 内存。运行时、测试宿主与命令行从源码构建（`target/debug/sysemble`、`target/debug/sysemble-testhost`），辅助进程是 `engine/vm/macos/.build/release/sysemble-vm`。用的摘要都记在 [`environment.txt`](2026-12-15-s35/environment.txt)。
- 临时运行时：`mktemp -d /tmp/sysemble-s35.XXXXXX` 下的 `SYSEMBLE_HOME`，`SYSEMBLE_NO_AUTOSTART=1`；没有执行已安装的命令行，没有启动 App，没有碰真实的数据目录。工位 `mp-e3c7fb` 是 4 vCPU / 4096 MiB。
- 被测机 `ps`：2 vCPU / 2048 MiB，1280×800，`backend: peer`，`network: ssh` 加 `access.ssh`（root，`mp/id` 钥匙）。定义见 [`definition.yaml`](2026-12-15-s35/definition.yaml)。
- 镜像：MP 段的缓存 `target/e2e-cache/mp/debian-13-generic-arm64.raw`，raw sha256 `f11ae47952a67e2187855906ce3b76d64869d74b6fd63f99f1183ffc76e5b2c1`，由 `mp_material` 从缓存取（没有下载）；`mp_prepare_ssh` 做出带 SSH 的 `debian-ssh.raw` 副本。
- 复用了 `tools/e2e/runtime_real.sh` 的起停运行时、`run_cli_timeout`、`now_ms` 等函数和 `tools/e2e/lib/mp_segment.sh` 的 `mp_begin`、`mp_material`、`mp_prepare_ssh`、`mp_definitions`、`mp_wait_address`。`runtime_real.sh` 的顶层会跑整套套件，不能直接 source：脚本按花括号深度把它的函数定义取出来 source，`mp_segment.sh` 是纯库、直接 source。没有另写一套起停与镜像准备。
- 开机服务：准备时用 `target copy` 把 `seq-writer.sh` 和下述两份文件放进被测系统，`systemctl enable`，`sync`，经 `target exec` 正常 `poweroff`，等 `target.status` 的 `state` 成 `stopped`，再 `target down --keep`。服务单元是 `s35-peer-seq.service`（`WantedBy=multi-user.target`），执行 `/opt/s35/s35-boot.sh`；它的内容是：
  1. 读 `/var/lib/s35/count`；最后一行必须以换行结尾才算完整，若最后一个字节不是换行就丢掉那半行，若文件不存在或没有完整的一行则 `n=0`；
  2. 把 `SEQ-LAST <n>` 写到 `/dev/hvc0`；
  3. `exec /opt/s35/seq-writer.sh /var/lib/s35/count /dev/hvc0`（**第二个位置参数**才是串口，不是环境变量）。

  读 `seq-writer.sh` 确认：开始打 `SEQ-START`；每 0.1 秒追加一个序号；每 10 个 `sync` 一次，返回后打 `SEQ-SYNCED <r>`。两份文件原文在 [`s35-boot.sh.txt`](2026-12-15-s35/s35-boot.sh.txt) 与 [`s35-peer-seq.service.txt`](2026-12-15-s35/s35-peer-seq.service.txt)；`seq-writer.sh` 的 sha256 与 S15 用的那份相同（`d0e0e199…`）。
- 20 轮的等待在第一次断电之前一次抽完（`secrets`，5 到 20 的整数）：`[20, 6, 11, 10, 9, 6, 6, 7, 20, 19, 20, 19, 5, 16, 6, 10, 12, 18, 12, 9]`，存在 [`waits.json`](2026-12-15-s35/waits.json)。
- 轮次流程（第 1 轮从 `target up` 不带 `file` 开始）：等当前串口日志出现 `SEQ-START`，睡抽到的秒数，量着 `target down --keep` 的用时；**在再起机之前**把这一轮的 `serial.log`、`helper.log` 另存为 `round-NN-serial.log`、`round-NN-helper.log`；再 `target up`（不带 `file`）起机，从新串口读 `SEQ-LAST <n>`，另存为 `round-NN-restart-serial.log`。这次起机同时就是下一轮的开始，所以一共 20 次断电、21 次暖起机（第 20 轮读完 `n` 后就不再等）。第 1 轮起机时的串口第一行是 `SEQ-LAST 0`（还没有计数文件）。
- `r` 取 `round-NN-serial.log` 里最后一条 `SEQ-SYNCED <r>`（只认完整行），`n` 取 `round-NN-restart-serial.log` 里最后一条 `SEQ-LAST <n>`。两者都用 `re.findall` 取最后一项，并已从日志逐轮核过。
- 停法：辅助进程日志里有 `sysemble-vm: teardown: stop-command` 就是收到停止命令并强制停止（表中记“强制停止”）；若日志没有 `teardown:` 行，则是等了 10 秒后被运行时杀了辅助进程（记“杀辅助进程”）。准备时那次干净 `poweroff` 的日志是 `teardown: guest-stopped`，不算在 20 轮里。
- “停机用时”是从发出 `target down --keep` 之前到该命令返回的墙钟毫秒数（命令返回时运行时已经等辅助进程退出；命令行进程本身的起停也在这段时间里；`oplog` 的 `duration_ms` 比它小约 30–50 ms）。20 轮结果在 [`rounds.tsv`](2026-12-15-s35/rounds.tsv)。

## 3. S35-1 的 20 轮

| # | 等待 s | r | n | n−r | 条件 | 停机 ms | 停法 |
|---:|---:|---:|---:|---:|:---:|---:|---|
| 1 | 20 | 190 | 190 | 0 | 是 | 81 | 强制停止 |
| 2 | 6 | 50 | 50 | 0 | 是 | 123 | 强制停止 |
| 3 | 11 | 100 | 100 | 0 | 是 | 107 | 强制停止 |
| 4 | 10 | 90 | 90 | 0 | 是 | 135 | 强制停止 |
| 5 | 9 | 80 | 80 | 0 | 是 | 107 | 强制停止 |
| 6 | 6 | 50 | 50 | 0 | 是 | 111 | 强制停止 |
| 7 | 6 | 50 | 50 | 0 | 是 | 127 | 强制停止 |
| 8 | 7 | 60 | 60 | 0 | 是 | 109 | 强制停止 |
| 9 | 20 | 180 | 180 | 0 | 是 | 115 | 强制停止 |
| 10 | 19 | 170 | 170 | 0 | 是 | 122 | 强制停止 |
| 11 | 20 | 180 | 180 | 0 | 是 | 148 | 强制停止 |
| 12 | 19 | 170 | 170 | 0 | 是 | 108 | 强制停止 |
| 13 | 5 | 40 | 40 | 0 | 是 | 135 | 强制停止 |
| 14 | 16 | 150 | 150 | 0 | 是 | 113 | 强制停止 |
| 15 | 6 | 50 | 50 | 0 | 是 | 114 | 强制停止 |
| 16 | 10 | 90 | 90 | 0 | 是 | 98 | 强制停止 |
| 17 | 12 | 110 | 110 | 0 | 是 | 97 | 强制停止 |
| 18 | 18 | 160 | 160 | 0 | 是 | 88 | 强制停止 |
| 19 | 12 | 110 | 110 | 0 | 是 | 142 | 强制停止 |
| 20 | 9 | 80 | 80 | 0 | 是 | 115 | 强制停止 |

- **满足条件：20/20，连续 20 轮没有例外。** `n − r` 最小 0、最大 0；`r` 的范围 40–190。
- 20 轮的辅助进程日志都含 `sysemble-vm: teardown: stop-command`（`grep` 逐份核过），停法都是强制停止；没有一轮需要等 10 秒后杀辅助进程。
- 等待秒数是 `waits.json` 里抽到的整秒；从看到 `SEQ-START` 到发出 `target down` 的实测毫秒数在 `rounds.tsv` 的 `wait_actual_ms`，比抽到的整秒多 26–56 ms（0.1 秒轮询看到 `SEQ-START` 的时刻与随后发命令的间隔）。
- 20 轮停机用时 81–148 ms，中位 113.5 ms。
- 判定：**S35-1 成立**。按契约第 2 条的表，`fault: {power_cut}` 不必落到“平级被测机的断电还没有验证”那一行。

## 4. S35-2：判定各段的开销

同一套环境、同一个工位与镜像。S35-1 的第 20 轮 `target down`（不带 `--keep`）之后，做 3 次：`target up --file`（`--name ps --file mp/s35-peer.yaml`）→ 立刻 `target status` 得 `state: running` → `target down`（不带 `--keep`），如此三次。`target up` 的时钟从调用前到命令返回（返回后立刻问状态，三次都是 `running`）。

| 项 | 第 1 次 | 第 2 次 | 第 3 次 | 中位数 |
|---|---:|---:|---:|---:|
| `target up --file`，发出→`running` | 211 | 196 | 196 | **196** |
| 　旁证：发出→`disk.img` 出现 | 18 | 20 | 24 | **20** |
| 　旁证：`disk.img` 出现→`helper.log` 出现 | 3 | 4 | 3 | **3** |
| 　旁证：`helper.log` 出现→up 返回 | 191 | 173 | 169 | **173** |
| `target down`，发出→辅助进程退出 | 110 | 132 | 116 | **116** |
| 2 GiB 稀疏镜像，块拷贝 | 197.7 | 160.1 | 161.4 | **161.4** |
| 6 GiB 稀疏镜像，块拷贝 | 802.3 | 754.7 | 807.5 | **802.3** |

- **`target up --file`：中位 196 ms。** 运行时自己的日志（`host.log`）只有起运行时的一行 `ready <socket>`，没有请求级记录；`oplog` 的计时字段只有 `duration_ms`，也没有分段的时刻。所以**运行时日志分不出“克隆”和“辅助进程起来”两段**，正式只报总时长 196 ms。上表三行“旁证”是另用一个每 2 毫秒看一次状态目录的观察者，看 `disk.img`、`helper.log` 何时出现得到的（不是运行时日志的读数）；`oplog` 的三次 `target.up` `duration_ms` 是 180 / 161 / 162（中位 162），比“发出→返回”少的约 30 ms 是命令行进程本身的起停。
- **`target down`：中位 116 ms。** 三次都在 `target down` 返回后立刻 `pgrep -f 'sysemble-vm serve --mode target'` 得到空；发命令之前各有一个辅助进程（PID 在 `s35-2-down.tsv`），`target down` 的结果都是 `was: running`、没有 `--keep`。`oplog` 的三次 `target.down` `duration_ms` 是 71 / 91 / 74。
- **不走克隆的块拷贝。** 一个 Python 小程序的 `copy_sparse` 以 1 MiB 为单位读，整块全是零就不写、只在目标里 `seek` 跳过；末尾 `truncate`、`flush` 并 `fsync`，计时包含这些收尾。源和复制目标都在 `$TMP` 下的同一个目录、同一卷（`/tmp` 与仓库所在目录的 `st_dev` 相同）。每个镜像每 64 MiB 放一个非零的 1 MiB 块（2 GiB 有 32 个，6 GiB 有 96 个）；三次都各读了 2048 / 6144 块、写了 32 / 96 块。
  - 2 GiB：逻辑 2147483648 字节，实测占用（`st_blocks × 512`）**33554432 字节（32 MiB）**，三次相同。
  - 6 GiB：逻辑 6442450944 字节，实测占用 **100663296 字节（96 MiB）**，三次相同；源与复制后的盘占用相同。
  - 原始记录在 [`s35-2-up.tsv`](2026-12-15-s35/s35-2-up.tsv)、[`s35-2-down.tsv`](2026-12-15-s35/s35-2-down.tsv)、[`s35-2-sparse.json`](2026-12-15-s35/s35-2-sparse.json) 和 [`s35-2-summary.json`](2026-12-15-s35/s35-2-summary.json)。
- 与克隆相比：按旁证，文件系统克隆一段约 20 ms；退回到块拷贝时，2 GiB 要 161.4 ms、占 32 MiB，6 GiB 要 802.3 ms、占 96 MiB（时间随逻辑大小增长，占用由非零块多少决定）。

## 5. 留意到的问题

- **运行时日志不分段。** `host.log` 只有一行 `ready <socket>`，`oplog.jsonl` 的每条只有总 `duration_ms`，没有“克隆完”“辅助进程 ready”的时刻。第 4 节的分段只能从文件出现时刻旁证，不能当作运行时日志的读数。
- **“发出→返回”和 `oplog` 的 `duration_ms` 不是同一个口径。** 前者包含命令行进程的起停（约 30–50 ms）；`oplog` 的 `duration_ms` 是运行时服务端处理的时间，较小。表里报“从发出”的数，`target down` 的“停机用时”同理。
- 等待的实测比抽到的整秒多 26–56 ms（轮询看到 `SEQ-START` 后记时再睡）；`rounds.tsv` 同时留了 `wait_actual_ms`。
- 正式 20 轮之前，先用同样的脚本 `--rounds 1` 做过一次冒烟（结果 `r=n=110`，不计入这 20 轮，也不在数据目录里）。之后脚本未再改参数，正式 20 轮重新抽等待、一次跑完；没有因例外重跑。
- 第 1 轮起机的串口开头是 `SEQ-LAST 0`（还没有计数文件）；此后每一轮开头都接着上一轮的 `SEQ-LAST n` 与 `SEQ-START`。准备时那次干净 `poweroff` 的辅助进程日志是 `teardown: guest-stopped`，不是断电的停法。

## 6. 收尾

- 第 20 轮读完后 `target down`（不带 `--keep`）删了被测机，`env rm` 删了工位，`host_stop` 停了运行时；`pgrep -fl 'sysemble-vm serve --mode target'` 没有残留，临时 `SYSEMBLE_HOME` 与稀疏镜像都已删除。
- 没有改产品代码、现有测试、契约或别的文档；只加了这两个验证脚本、这个记录与它的数据目录，并在 `docs/plan/PROGRESS.md` 末尾记了一条。
- 没有 `git` 操作，宿主上没有装软件、没有用 `sudo`，没有开网络监听，没有下载；没有执行已安装的命令行、App，也没有碰真实的数据目录。
