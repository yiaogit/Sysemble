# M2-4 真机：自测执行器

- 日期：2026-12-05；HEAD `28e7a77`；开始/结束指纹 **`088a37685726af36`**；材料 `/tmp/m21r/repo/t-main.yaml` 在。
- 构建：`cargo build`（`CARGO_HOME=/tmp/m22-cargo`）、`tools/build-guest.sh`、`engine/vm/macos/build.sh` 成功；工位工具 sha256 `1871736584a74d2fb2f15d1e80f424e3bcbb5314fa437e636da4ba0e04fe0596`。
- 新的 `SYSEMBLE_HOME=/tmp/m21r/home20`；共享目录 `/tmp/m21r/repo`。`m24/tool.sh` 的 sha256 是 `1b56116080171a26613b0804294e91cc14a758933d02938ab9c30e8d70edea3d`。
- 环境确认：`target up`/`wait` 成功；`echo $HOME` 为 `/home/m2btest`，`id -un` 为 `m2btest`，`sudo -n true` 输出 `sudo-ok`。
- 口令原文没有出现在本文、命令行或文件名里。

## A. 全通过定义：符合

`check run dev --file m24/pass.yaml --wait`：rc **0**、**56.01 s**。全文：

```text
check: pass  (self-test; 1 run: 1 pass, 0 fail, 0 inconclusive)
run 1: pass
   1 boot                                     pass             created from the definition and started
   2 wait stage=login                         pass             saw "m2b-test login:" after 28.9 s
   3 copy m24/tool.sh -> /home/m2btest/m24-t… pass             28 bytes into /home/m2btest/m24-tool.sh, sha256 1b56116080171a26613b0804294e91c…
   4 assert file_sha256 /home/m2btest/m24-to… pass             sha256 1b56116080171a26613b0804294e91cc14a758933d02938ab9c30e8d70edea3d
   5 assert exec "sh ~/m24-tool.sh"           pass             exit 0; every expectation holds
   6 assert exec "echo kept > ~/m24-mark.txt… pass             exit 0; every expectation holds
   7 fault power_cut after_s=2                pass             after 2 s; the power was cut 0.0 s later
   8 boot                                     pass             started again on the disks it had
   9 wait stage=login                         pass             saw "m2b-test login:" after 19.8 s
  10 assert exec "cat ~/m24-mark.txt"         pass             exit 0; every expectation holds
  11 assert serial "Linux version"            pass             found in "[    0.000000] Linux version 6.1.0-57-cloud-amd64 (debian-kernel@list…
  12 assert stage login                       pass             login reached: "m2b-test login: [   18.047560] systemd-journald[209]: File /var…
limitations:
  run 1 step 2: this wait was satisfied by text recognition, which is approximate
  run 1 step 9: this wait was satisfied by text recognition, which is approximate
waiting for job jb1nxp7ibwn; Ctrl-C only stops waiting, the job continues; use `sysemble job cancel jb1nxp7ibwn` to cancel
```

再跑一次带 `--json`（**不需要先 target down**，上一台被换掉）：rc 0、**55.29 s**；`protection:"self_test"`、`verdict:"pass"`、`tally:{pass:1,fail:0,inconclusive:0}`；任务 `state:"succeeded"`、`exit_code:0`；limitations 同第一遍。

每一步（`--json` 的 runs[0]）：

| # | kind | verdict | source | serial_range | started_at |
|---:|---|---|---|---|---|
| 1 | boot | pass | — | — | 10:10:49.989Z |
| 2 | wait | pass | serial | 0–64874 | 10:10:50.089Z |
| 3 | copy | pass | — | 64874–64874 | 10:11:18.002Z |
| 4 | assert file_sha256 | pass | — | 64874–64874 | 10:11:19.297Z |
| 5 | assert exec | pass | — | 64874–64874 | 10:11:19.814Z |
| 6 | assert exec | pass | — | 64874–64874 | 10:11:20.337Z |
| 7 | fault power_cut | pass | — | 64874–64874 | 10:11:20.905Z |
| 8 | boot | pass | — | — | 10:11:23.182Z |
| 9 | wait | pass | ocr | 0–58539 | 10:11:23.335Z |
| 10 | assert exec | pass | — | 58539–58539 | 10:11:43.760Z |
| 11 | assert serial | pass | serial | 58539–58766 | 10:11:44.985Z |
| 12 | assert stage | pass | serial | 58766–58766 | 10:11:45.053Z |

第 7 步 detail：`after 2 s; the power was cut 0.1 s later`。第 2 步等 27.9 s，第 9 步等 20.4 s（`--json` 这次的 detail 值）。

- 结束后 `target status`：`running`；`target exec -- 'cat ~/m24-mark.txt'` → `kept`。
- `history` 里有 `check.run`：`run: m24/pass.yaml`，任务 `jb1nxp7ibwn` 与 `j4amggm6i1r`。
- `job logs j4amggm6i1r`：12 行 `run 1 step 1 … pass` 到 `run 1 step 12 … pass`（全文在 `a-joblogs.txt`）。

## B. 不通过定义：符合

`check run dev --file m24/fail.yaml --wait`：rc **1**、**31.95 s**，第一行 `check: fail …`；第 3 步 `fail`、说明 `exit 1, expected 0`；第 4 步 `not run`。之后 status `running`；`serial --tail 5` 有登录尾部；`exec 'echo still-here'` → `still-here`。

## C. 没有登录办法：符合

`check run dev --file m24/noaccess.yaml --wait`：rc **2**、**34.90 s**，第一行 `check: inconclusive (no_access) …`；第 3 步栏 `no access`，第 4 步 **pass**（`Linux version` 找到）。

## D. 开始之前的拒绝与别人的被测机：符合

- 前三种都不起任务：`missing` rc 68（`m24/no-such-tool.sh` 不在）、`dir` rc 64（目录不是普通文件）、`notboot` rc 64（`the first step must be boot`）。`job list` 没有新增 `check.run`。
- 别人的被测机：先 `target down`，再 `target up --file t-main.yaml`；`check run fail.yaml --wait` rc **75**，消息 `a target that a self-test did not leave there`，`next: remove it first: sysemble target down dev`；status 仍 running；down。
- 自测留下且打了保存点：`check run fail.yaml` rc 1 留下被测机 → `target exec dev -- sync` → `down --keep` → `checkpoint` 得 `t1` → 再 `check run fail.yaml --wait` rc **75**，同样 BUSY；status 仍有 `checkpoints: t1`；down。

## E. 取消与同一时间一次

1. **符合。** 不带 `--wait`：只打出 `job jgbdemn1k98`。
2. **符合。** 立即再发：rc **75**，消息带 `jgbdemn1k98`。
3. **符合。** 20 秒后 status `running`；`job logs` 有 `run 1 step 1 boot: pass`。
4. **符合。** `job cancel` 输出 `state running`。
5. **部分不符合。** `job wait --json` rc **77**，输出只有 `SYSEMBLE_CANCELLED: job cancelled by user`，**没有 result 字段**；但 `job status --json` 有结果：`state cancelled`，step 2 `inconclusive`/`reason cancelled`/`cancelled while this step was running`，step 3 `inconclusive`/`reason not_run`。cancel 到 wait 返回 **0.430 s**。
6. **符合。** 带 `--wait` 的后台自测 15 秒后被 `job cancel`：标准输出先打出 `check: inconclusive (cancelled) …`、step 2 `cancelled`、step 3 `not run`；标准错误随后是 `SYSEMBLE_CANCELLED`；退出码 **77**。

## F. 重复与看到文字就断电

1. **符合。** `--repeat 2 --wait`：rc 1、**59.94 s**；`run 1: fail`、`run 2: fail`，合计 `2 runs: 0 pass, 2 fail, 0 inconclusive`。
2. **符合。** `cut.yaml --wait --json` rc 0、**52.36 s**；`verdict pass`。第 4 步 detail：`saw "m24-cut-now" after 0.1 s; the power was cut 0.1 s later`。第 5–7 步重新启动后都 pass。

## 量到的数

| 项 | 数 |
|---|---:|
| A `pass.yaml` 文本 / JSON | 56.01 s / 55.29 s |
| A step 2 / step 9 等待 | 27.9 / 20.4 s |
| A step 7 断电 | after 2 s，cut 0.1 s later |
| B `fail.yaml` | 31.95 s |
| C `noaccess.yaml` | 34.90 s |
| D4/D5 BUSY | 0.08 s（D4）；D5 检查 0.08 s |
| E cancel → wait 返回 | 0.430 s |
| E6 `--wait` 取消退出码 | 77 |
| F1 `--repeat 2` | 59.94 s |
| F2 `cut.yaml` | 52.36 s；看到文字 0.1 s 后断电 |

## 与期望不同

- **E5：`job wait --json` 没有 `result`**，只有取消错误；结果只能从 `job status --json` 取到（step 2 cancelled、step 3 not_run 都在那里）。任务说明期望 `job wait --json` 带这几项。
- 其余 A、B、C、D、F 各步符合；A 的 limitations 是两条 OCR 近似提示，不是失败。

## 收尾

`target down`、`env rm dev`、testhost 停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。`/tmp/m21r/repo/m24/` 保留。开始/结束 HEAD `28e7a77`、指纹 `088a37685726af36`。

## 第二轮（2026-12-05，只重做 E 段）

- HEAD `28e7a77`；开始/结束指纹 **`70d00ec8639e59b4`**。只重跑 `cargo build`；工位工具 sha256 仍是 `1871736584a74d2fb2f15d1e80f424e3bcbb5314fa437e636da4ba0e04fe0596`，没有重建 guest/helper。新的 `SYSEMBLE_HOME=/tmp/m21r/home21`；只用上一轮留在 `/tmp/m21r/repo/m24/` 的 `slow.yaml`。
- E1–E4、E5、E6 各按上一轮做；A–D、F 不做。口令原文没有出现在本文、命令行或文件名。

### E1–E4

- E1 不带 `--wait`：`job jze1io62hcv`，rc 0。
- E2 立即再发：rc **75**，消息带 `jze1io62hcv`。
- E3 20 秒后 status 为 running；`job logs` 有 `run 1 step 1 boot: pass`。
- E4 `job cancel` rc 0，输出 `state running`。

### E5

**JSON：符合。** `job wait jze1io62hcv --json` rc **77**，外部 real 0.01 s；cancel 到 wait 返回 **1.893 s**。标准输出一行 JSON：
```json
{"data":{"error":{"code":"SYSEMBLE_CANCELLED","message":"job cancelled by user","next":null,"retryable":false},"exit_code":null,"job":"jze1io62hcv","result":{"evidence":null,"limitations":[],"protection":"self_test","reason":"cancelled","runs":[{"reason":"cancelled","run":1,"steps":[{"detail":"created from the definition and started","exit_code":null,"finished_at":"2026-12-05T10:26:41.075Z","frames":[],"index":1,"kind":"boot","params":{},"reason":null,"serial_range":null,"source":null,"started_at":"2026-12-05T10:26:40.925Z","verdict":"pass"},{"detail":"cancelled while this step was running","exit_code":null,"finished_at":"2026-12-05T10:27:01.706Z","frames":[],"index":2,"kind":"wait","params":{"serial":"m24-this-never-appears","timeout":600},"reason":"cancelled","serial_range":{"end":54352,"start":0},"source":null,"started_at":"2026-12-05T10:26:41.075Z","verdict":"inconclusive"},{"detail":null,"exit_code":null,"finished_at":null,"frames":[],"index":3,"kind":"assert","params":{"serial":"Linux version"},"reason":"not_run","serial_range":null,"source":null,"started_at":null,"verdict":"inconclusive"}],"verdict":"inconclusive"}],"tally":{"fail":0,"inconclusive":1,"pass":0},"verdict":"inconclusive"},"state":"cancelled"},"error":{"code":"SYSEMBLE_CANCELLED","message":"job cancelled by user","next":null,"retryable":false},"job":"jze1io62hcv","ok":false}
```
`data.state` 是 **cancelled**；`data.result.runs[0].steps` 第 2 步 `reason:"cancelled"`，第 3 步 `reason:"not_run"`。

**不带 `--json`：不符合。** `job wait jze1io62hcv` 仍是 rc 77，但标准输出为空，只有标准错误：
```text
job: jze1io62hcv
error: SYSEMBLE_CANCELLED: job cancelled by user
retryable: no
```
任务期望标准输出第一行是 `check: inconclusive (cancelled) …`；这次没有。

### E6

- **文本：符合。** 15 秒后 cancel，`check run ... --wait` 先打出 `check: inconclusive (cancelled) …`（第 2 步 cancelled、第 3 步 not run），再在标准错误打出 `SYSEMBLE_CANCELLED`，rc 77。
- **JSON：符合。** 15 秒后 cancel，`check run ... --wait --json` 标准输出恰好一行 JSON（1,367 bytes），`ok:false`、`data.state:"cancelled"`、`data.result.reason:"cancelled"`，rc 77；标准错误空。

### 与期望不同

- 只有 **E5 不带 `--json`** 的文本路径没有把结果打到标准输出；JSON 路径已有 `data`，E6 的两种路径都符合。

### 量到的数

| 项 | 数 |
|---|---:|
| E5 JSON `job wait` | 0.01 s；cancel 到返回 1.893 s |
| E5 文本 | stdout 空；stderr 1 行错误；rc 77 |
| E6 文本 / JSON | rc 77；JSON stdout 1,367 bytes |

### 收尾

`target down`、`env rm dev`、testhost 停止；`pgrep -fl "sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system"` 无输出。HEAD 与指纹未变。


## 第三轮（2026-12-05，只重做 E5 的文本）

- HEAD `28e7a77`；开始/结束指纹 **`d0e1fadd89ca62b8`**。只重跑 `cargo build`；工位工具 sha256 仍是 `1871736584a74d2fb2f15d1e80f424e3bcbb5314fa437e636da4ba0e04fe0596`。`SYSEMBLE_HOME=/tmp/m21r/home22`；用 `/tmp/m21r/repo/m24/slow.yaml` 与 `fail.yaml`。
- 口令原文没有出现在本文、命令行或文件名。

### 第 2–3 步：取消之后不带 `--json` 的 `job wait`：符合

`check run dev --file m24/slow.yaml` 不带 `--wait`，得到任务 `jo67swllqzk`；15 秒后 `job cancel`，状态 `running`。

`job wait jo67swllqzk`（不带 `--json`）rc **77**、0.51 s；stdout：
```text
check: inconclusive (cancelled)  (self-test; 1 run: 0 pass, 0 fail, 1 inconclusive)
run 1: inconclusive (cancelled)
   1 boot                                     pass             created from the definition and started
   2 wait serial="m24-this-never-appears"     cancelled        cancelled while this step was running
   3 assert serial "Linux version"            not run
limitations:
  (none)
```
stderr：
```text
job: jo67swllqzk
error: SYSEMBLE_CANCELLED: job cancelled by user
retryable: no
```

### 第 4 步：同一任务带 `--json`：符合

`job wait jo67swllqzk --json` rc **77**、0.00 s；stdout 一行 JSON，`ok:false`、`data.state:"cancelled"`、`data.result.reason:"cancelled"`；第 2 步 `reason:"cancelled"`，第 3 步 `reason:"not_run"`。全文：
```json
{"data":{"error":{"code":"SYSEMBLE_CANCELLED","message":"job cancelled by user","next":null,"retryable":false},"exit_code":null,"job":"jo67swllqzk","result":{"evidence":null,"limitations":[],"protection":"self_test","reason":"cancelled","runs":[{"reason":"cancelled","run":1,"steps":[{"detail":"created from the definition and started","exit_code":null,"finished_at":"2026-12-05T10:34:27.275Z","frames":[],"index":1,"kind":"boot","params":{},"reason":null,"serial_range":null,"source":null,"started_at":"2026-12-05T10:34:27.124Z","verdict":"pass"},{"detail":"cancelled while this step was running","exit_code":null,"finished_at":"2026-12-05T10:34:42.628Z","frames":[],"index":2,"kind":"wait","params":{"serial":"m24-this-never-appears","timeout":600},"reason":"cancelled","serial_range":{"end":50457,"start":0},"source":null,"started_at":"2026-12-05T10:34:27.275Z","verdict":"inconclusive"},{"detail":null,"exit_code":null,"finished_at":null,"frames":[],"index":3,"kind":"assert","params":{"serial":"Linux version"},"reason":"not_run","serial_range":null,"source":null,"started_at":null,"verdict":"inconclusive"}],"verdict":"inconclusive"}],"tally":{"fail":0,"inconclusive":1,"pass":0},"verdict":"inconclusive"},"state":"cancelled"},"error":{"code":"SYSEMBLE_CANCELLED","message":"job cancelled by user","next":null,"retryable":false},"job":"jo67swllqzk","ok":false}
```

### 第 5 步：正常结束（不通过）的任务：符合

`check run dev --file m24/fail.yaml` 不带 `--wait`，任务 `jjvcmwe3rl8`；`job wait` rc **1**、**29.33 s**；stdout：
```text
check: fail  (self-test; 1 run: 0 pass, 1 fail, 0 inconclusive)
run 1: fail
   1 boot                                     pass             created from the definition and started
   2 wait stage=login                         pass             saw "m2b-test login: -" after 27.9 s
   3 assert exec "test -e /etc/m24-no-such-f… fail             exit 1, expected 0
   4 assert serial "Linux version"            not run
limitations:
  run 1 step 2: this wait was satisfied by text recognition, which is approximate
```
stderr 为空。

### 与期望不同

没有。上一轮 E5 文本路径的 stdout 为空，这一轮已先打出结果；JSON 路径仍有 `data`；正常结束的 `job wait` 也先打结果。

### 量到的数

| 项 | 数 |
|---|---:|
| 取消后 `job wait` 文本 | 0.51 s；rc 77 |
| 同一任务 `job wait --json` | 0.00 s；rc 77 |
| 正常 fail 的 `job wait` | 29.33 s；rc 1 |

### 收尾

`target down`、`env rm dev`、testhost 停止；`pgrep -fl "sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system"` 无输出。HEAD 与指纹未变。


## 第四轮（2026-12-05，命令执行当中取消）

- HEAD `28e7a77`；开始/结束指纹 **`c14d58af1e66daf3`**。只重跑 `cargo build`；工位工具 sha256 仍是 `1871736584a74d2fb2f15d1e80f424e3bcbb5314fa437e636da4ba0e04fe0596`。`SYSEMBLE_HOME=/tmp/m21r/home23`；使用 `/tmp/m21r/repo/m24/` 的 `cancel-pass.yaml`、`cancel-fail.yaml`。
- 口令原文没有出现在本文、命令行或文件名。

### 情形一：命令通过（`cancel-pass.yaml`）

`check run` 不带 `--wait` → 任务 `jjgn2sacgts`；起任务后 45 秒 `job cancel`，返回 `state running`。取消时刻 **2026-12-05T11:12:29.744624+00:00**，落在第 3 步 `started_at 11:12:18.185Z` 与 `finished_at 11:12:59.384Z` 之间。

- 第 1、2 步 pass；**第 3 步 pass**（`exit 0`）；**第 4 步 inconclusive / cancelled**，`detail:"cancelled before this step began"`，没有起止时刻；第 5 步 not_run。
- 整体 `verdict:"inconclusive"`、`reason:"cancelled"`；任务 `state:"cancelled"`、`exit_code:null`、带 result。
- `job wait --json` rc **77**、29.62 s；`job wait`（文本）rc **77**。文本标准输出：
```text
check: inconclusive (cancelled)  (self-test; 1 run: 0 pass, 0 fail, 1 inconclusive)
run 1: inconclusive (cancelled)
   1 boot                                     pass             created from the definition and started
   2 wait stage=login                         pass             saw "m2b-test login:" after 33.3 s
   3 assert exec "sleep 40"                   pass             exit 0; every expectation holds
   4 assert serial "Linux version"            cancelled        cancelled before this step began
   5 assert exec "true"                       not run
limitations:
  (none)
```
标准错误：`job: jjgn2sacgts` / `error: SYSEMBLE_CANCELLED: job cancelled by user` / `retryable: no`。
- 结束后 `target status`：running。

### 情形二：命令不通过（`cancel-fail.yaml`）

`check run` 不带 `--wait` → 任务 `jgxtf76p2ro`；45 秒后 cancel，返回 `state running`。取消时刻 **2026-12-05T11:13:50.312801+00:00**，落在第 3 步 `started_at 11:13:33.247Z` 与 `finished_at 11:14:14.541Z` 之间。

- 第 3 步 **fail**（`exit 1, expected 0`）；第 4 步 not_run；整体 **fail**，没有 reason。
- 任务 `state:"succeeded"`、`exit_code:1`、没有错误；`job wait --json` 是成功信封（`ok:true`）；两次 `job wait` 的退出码都是 **1**。
- 文本标准输出：
```text
check: fail  (self-test; 1 run: 0 pass, 1 fail, 0 inconclusive)
run 1: fail
   1 boot                                     pass             created from the definition and started
   2 wait stage=login                         pass             saw "m2b-test login:" after 27.8 s
   3 assert exec "sleep 40; false"            fail             exit 1, expected 0
   4 assert serial "Linux version"            not run
limitations:
  run 1 step 2: this wait was satisfied by text recognition, which is approximate
```
标准错误为空。
- 结束后 `target status`：running。

### 与期望不同

没有。两个取消都落在第 3 步开始与结束之间；通过的那次第 3 步保持 pass、第 4 步 cancelled、第 5 步 not_run；不通过的那次第 3 步保持 fail、第 4 步 not_run，任务按 fail 结束（succeeded、退出码 1）。

### 量到的数

| 项 | 数 |
|---|---:|
| 情形一 cancel → `job wait --json` | 29.62 s；rc 77 |
| 情形一 cancel → 文本 `job wait` | rc 77 |
| 情形二 cancel → `job wait --json` | 24.19 s；rc 1 |
| 情形二 cancel → 文本 `job wait` | rc 1 |

### 收尾

`target down`、`env rm dev`、testhost 停止；`pgrep -fl "sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system"` 无输出。HEAD 与指纹未变。

