# M2-5 真机记录

## 第一轮（2026-12-05）

- HEAD `7096df8`；开始 `git status --short --untracked-files=all | grep -v '^?? target/' | wc -l` **48**，结束 **49**（只多本记录）。开始/结束指纹 **`56bca2cb768a4572`**。
- 材料都在；主盘镜像 `out/cloud.qcow2` 链接数 **1**、长度 **347,668,480**。构建 `cargo build`、`tools/build-guest.sh`、`engine/vm/macos/build.sh` 成功；工位工具 sha256 `1871736584a74d2fb2f15d1e80f424e3bcbb5314fa437e636da4ba0e04fe0596`。
- `SYSEMBLE_HOME=/tmp/m21r/home30`；`env up dev` 后 `env status` 的 memory 是 **2048 MiB**。文中没有口令原文。

## A. 全通过判定

**A1：符合。** `verify dev --file m24/pass.yaml --wait` rc 0、**84.92 s**；第一行 `verdict: pass  (sealed; evidence e1; 1 run: 1 pass, 0 fail, 0 inconclusive)`；12 步全 pass；末尾 `inputs:`（image / disk / copy_src）与 `evidence: e1`。**只读共享目录在检验机里挂上了**，任务没有被 `SYSEMBLE_GUEST_UNREACHABLE` 结束。

**A2：符合。** `job logs j9u6uul34a9` 的三个输入都是 **cloned**：

```text
input out/cloud.qcow2: 347668480 bytes, cloned, sha256 7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008
input out/seed.img: 8388608 bytes, cloned, sha256 e1b9ee262336ddb17b17f5636794f5aa76db174218f36288265c935119288e54
input m24/tool.sh: 28 bytes, cloned, sha256 1b56116080171a26613b0804294e91cc14a758933d02938ab9c30e8d70edea3d
save point c1 of the workspace
verifier ready: 2048 MiB for a target of 1024 MiB
```

任务起于 `16:26:41.881Z`，第 1 步起于 `16:27:03.287Z`，即取输入/准备约 **21.4 s**；`verifier ready` 消息没有单独时刻，之后第 1 步开始；总 84.92 s。

**A3：符合，但 artifacts 数目有差异。** `evidence/e1` **43 个文件**（全文在 `a3-files.txt`），包括 `manifest.json`、`check.yaml`、`target.yaml`、`serial/boot-1.*`、`serial/boot-2.*`、`steps/{5,6,10}/…` 与 **30 张 frames/*.png**；`file frames/8.png` 是 800×600 PNG。所有文件 **0 个可写**；`target.yaml` 口令行是 `<redacted>`；在整个证据目录里搜口令原文 **0 次**。`manifest.json` 的 `inputs.files` 三条角色/摘要/大小与 `shasum` 对原文件一致；`inputs.emulator` 是 `10.0.13 / q35 / tcg / x86_64`；`base_image:sysemble-vm:0.4.1`；`origin:{workspace:"dev",checkpoint:"c1"}`；`previous:null`；limitations 是两条 OCR 近似提示。`head -c 300 serial/boot-1.log` 是 `BdsDxe… / Welcome to GRUB! / Booting Debian…`，没有控制序列。

`artifacts/sha256/` 实际有 **3** 个文件（image、seed.img、tool.sh）；任务写“期望两个文件”。`artifacts/laid-out/` 空。

**A4：符合。** `evidence list` 有 e1；`evidence show e1` 含 43 个文件、digest、origin c1、previous none；`evidence verify` 与 `evidence verify e1` 都是 `ok: e1`。

**A5：符合。** `target status dev` rc 68（工位没有被测机）；`env exec dev -- pgrep -a qemu` 无输出。

**A6：部分符合。** `runners/` 空、`laid-out/` 空；`artifacts/sha256/` 是 **3** 个只读文件（image、seed、tool），不是两个。

**A7：符合。** history 有 `verify.run`（dev/agent）与 `evidence.seal`（target e1、actor **system**，`verdict=pass workspace=dev`）；`history verify` `ok:true`、4 行。

**A8：符合。** `env tree dev` 的 `dev:c1 auto "before a verdict" … [e1 pass]`。

**A9：符合。** `summary` 有 `判定：没有不是 pass 的`。

## B. 不通过判定

**B1：符合。** `verify dev --file m24/fail.yaml --wait` rc **1**、**52.61 s**；`verdict: fail (sealed; evidence e2…)`；第 3 步 fail，第 4 步 not run。

**B2：符合（第一次 job logs 用错任务号字段，已重做）。** `evidence show e2` 有 `previous:e1 (sha256 bcb6e262a4d9)`；`find evidence/e2/frames` **15 张**；`steps/3/stdout` 与 `steps/3/stderr` 都在。`manifest.json` 里第 3 步的 `frames` 是 **[]**，第 2 步是 15 个帧编号；即“多看一眼屏幕”的帧列在 step 2，不在失败的 step 3。`job logs` 三个输入 cloned、`save point c2`、verifier ready 2048/1024。

**B3：符合。** `summary` 有 `判定：最近一次不是 pass 的是 e2（工位 dev，fail）`、`第 3 步 assert：exit 1, expected 0`、串口最后 8 行。

**B4：符合。** `evidence verify` → `ok: e1 e2`。

## C. 取消、同一时间一次

**C1/C2：符合。** 第一条 `verify dev --file m24/slow.yaml`（不带 `--wait`）只给任务 `jbmytmbkqg7`；立即再发 rc **75**，40 秒后再发仍 rc **75**，消息都带该任务号。

**C3：符合。** 判定进行中的 `check run dev --file m24/fail.yaml --wait` 仍能跑，rc **1**、**30.21 s**；随后 `target down dev` 成功。

**C4：记下来。** 判定中 `env checkpoint dev` 成功得到 `c4`；`env diff dev --from c4` 没有报 BUSY，而是给出了任务 `jh6500zjtdy`（没有等它）。任务说明预期是 BUSY 或很快失败。

**C5：符合。** `job cancel jbmytmbkqg7` 返回 `state running`；`job wait` rc **77**、**1.618 s**，第一行 `verdict: inconclusive (cancelled) (sealed; evidence e3 …)`；step2 cancelled、step3 not run；`job wait --json` 状态 `cancelled`、有 `result`、`result.evidence` 是 `e3`。

**C6：符合。** `evidence show e3` 是 inconclusive/cancelled；`evidence verify` → `ok: e1 e2 e3`；`runners/` 空。

**C7：符合。** 起一条 slow 后立即 cancel（1 秒内），`job wait --json` 状态 `cancelled`、**没有 result**；`evidence list` 仍只有三条；`runners/` 空。没有第四条证据。

## D. 证据被改

**符合。** 给 `e1/steps/5/stdout` 与目录加写权限并追加一个字节后，`evidence verify` rc **74**：

```text
error: SYSEMBLE_INTEGRITY: e1: the directory does not have the digest that was registered
retryable: no
```

`evidence verify e2` → `ok: e2`；`evidence list` 的 e1 行没有变化。把留底复制回去、权限改回只读后，`evidence verify` 重新 `ok: e1 e2 e3`。

## E. 工位停着时判定

**符合。** `env down dev` 成功（state stopped）。`verify dev --file m24/fail.yaml --wait` rc **1**、**49.84 s**，新证据 **e4**；`evidence show e4` 的 `origin: workspace dev (no save point)`、`previous:e3 (sha256 07d1edd3669f)`。随后 `env up --name dev --repo /tmp/m21r/repo --file /tmp/m21r/m25-env.yaml --wait=300` 成功。

## F. 重复两次

**符合。** `verify dev --file m24/fail.yaml --repeat 2 --wait` rc **1**、**84.18 s**；`run 1: fail`、`run 2: fail`，合计 `2 runs: 0 pass, 2 fail, 0 inconclusive`；证据 **e5**。目录里有 `steps/run-1`、`steps/run-2`，`serial/run-1`、`serial/run-2`，`frames/run-1`、`frames/run-2`；`runners/` 空。

## G. 开始之前的拒绝

**符合。** 四个当场拒绝、没有任务号，`evidence list` 与 `job list` 没有新增：

- 符号链接：rc 68，消息点名 `m25/symlink.img` 并说“lies behind a symbolic link”。
- 不存在：rc 68。
- 硬链接：rc 68，消息 `has a second name (a hard link); a verdict takes only files that have one`，`next` 指示用 `cp`。
- 定义不存在：rc 68；`verify ghost`：rc 68 `workspace ghost does not exist`。

硬链接时真的镜像也有两个名字；`verify dev --file m24/fail.yaml --wait` 同样 rc 68，消息点名 `out/cloud.qcow2`。删掉 `m25/hard.img` 后 `stat` 链接数回到 **1**，再判定 rc 1、**50.84 s**，证据 **e6**。

## I. 占用

**符合（doctor 另有一个环境性失败）。**

- `doctor` 的 `runtime-artifacts`：`ok runtime-artifacts 3 file(s) taken as verdict inputs, 356057116 bytes (353587200 on disk); kept until removed by hand`。
- 同一次 `doctor` 退出码 **71**，`FAIL helper cannot run sysemble-vm probe --json: No such file or directory (os error 2)`；这是因为本次 shell 没有设置 `SYSEMBLE_VM_HELPER`，与判定无关，原样记下。
- `gc --dry-run` 的 artifacts 行：`保留：判定取出的输入 3 个文件，共 356057116 字节（占用磁盘 353587200 字节）；不自动回收`。它还保留 `dev/checkpoints/c1…c6`（被 e1…e6 引用），没有列出 `artifacts/`、`evidence/` 里要删的项。
- `du -sh artifacts evidence`：**337M** / **3.7M**。e1 **952K**、e2 **504K**。

## J. 汇总表

| 量 | 值 |
|---|---|
| 主盘镜像长度；cloned/copied；取它用时 | 347,668,480 bytes；**cloned**；起任务到第 1 步约 **21.4 s** |
| 起任务到 `verifier ready` | 约 **21.4 s**（ready 消息之后第 1 步即开始） |
| pass.yaml 判定总耗时（对照自测 56–61 s） | **84.92 s** |
| fail.yaml 判定 / `--repeat 2` | **52.61 s** / **84.18 s** |
| 证据目录大小 e1 / e2 | **952K / 504K** |
| 取消到 `job wait` 返回 | **1.618 s** |

## L. 收尾

**符合。** `env rm dev` 输出 `removed:false, archived:true`，保留 **6 个检查点** `c1, c2, c3, c4, c5, c6`（被证据引用）；`env list --all` 仍显示归档。testhost 停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。开始/结束 HEAD 都是 `7096df8`，指纹都是 `56bca2cb768a4572`。

## 与期望不同

1. `artifacts/sha256/` 实际有 **3** 个文件（image、seed、tool.sh），任务写“期望两个文件”；`laid-out/` 为空。
2. **C4** 判定进行中的 `env diff dev --from c4` 没有返回 BUSY 或很快失败，而是给出了任务 `jh6500zjtdy`（没有等它）。
3. **I** 的 `doctor` 退出 **71**，`FAIL helper ... No such file or directory`；原因是本次 shell 没有设置 `SYSEMBLE_VM_HELPER`，`runtime-artifacts` 本身是 ok。
4. B2 的 `job logs` 第一次用错了任务号写法（没有 ID），已用 `j62g81mjbt1` 重做；证据里的 15 张帧属于 step 2，step 3 的 `frames` 是空数组。
5. A1 没有失败，只读共享目录由运行时挂载成功；没有触发任务书的“缩减范围”。

## 第二轮（2026-12-05，三处改动之后）

- HEAD `7096df8`；开始 `git status`（过滤 `target/`）**50**，结束 **51**；开始/结束指纹 **`52aecc8f55a59af4`**。`SYSEMBLE_HOME=/tmp/m21r/home31`；只重跑 `cargo build`；工位工具 sha256 仍是 `1871736584a74d2fb2f15d1e80f424e3bcbb5314fa437e636da4ba0e04fe0596`。
- 运行 `doctor` 时设置了 `SYSEMBLE_VM_HELPER`。

### A. 不通过的那一步名下有帧：符合

`verify dev --file m24/fail.yaml --wait` rc **1**、**53.73 s**，证据 **e1**，verdict fail、第 3 步 fail。

`manifest.json`：

```text
step 2 wait   pass  frames [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17]
step 3 assert fail  frames [18]
```

`ls frames/ | wc -l` 为 **18**；`frames/18.png` 由 `file` 认作 **PNG 800×600**。`limitations` 只有一条 OCR 近似提示，没有“could not be looked at”一类的话。

### B. 全通过定义没有被弄坏：符合

`verify dev --file m24/pass.yaml --wait` rc **0**、**80.50 s**，12 步全 pass，证据 **e2**。`serial/boot-1.raw` **64,887 bytes**、`serial/boot-2.raw` **57,829 bytes**，都不空；`evidence verify` → `ok: e1 e2`。

### C. 判定进行中删工位：符合

- `verify dev --file m24/slow.yaml` 不带 `--wait` → `j52jg2h91zd`；等 35 秒，`job logs` 有 `save point c3 of the workspace` 与 `verifier ready: 2048 MiB for a target of 1024 MiB`。
- `env rm dev`：`archived:true, removed:false`，保留 3 个检查点 `c1, c2, c3`；`$H/workspaces/dev/checkpoints/` 里 c1、c2、c3 都在。
- `job cancel` 返回 `running`；`job wait` rc **77**、**1.03 s**，第一行 `verdict: inconclusive (cancelled) (sealed; evidence e3 …)`；step2 cancelled、step3 not run；证据 **e3**。
- `evidence show e3`：`origin: workspace dev, checkpoint c3`；`c3/` 目录里有 `disk.img` 与 `meta.json`，仍在。`evidence verify` → `ok: e1 e2 e3`。
- 再 `env rm dev`：仍是 `archived:true, removed:false`，保留 c1、c2、c3。

### D. doctor

`doctor` rc **0**，`doctor: all checks passed`；`runtime-helper` ok（用了 `SYSEMBLE_VM_HELPER`），`runtime-artifacts` 行：

```text
ok   runtime-artifacts 3 file(s) taken as verdict inputs, 356057116 bytes (353587200 on disk); kept until removed by hand
```

### 与期望不同

没有。A 的不通过第 3 步 `frames` 是 `[18]`（与第 2 步最后一个帧号不同：第 2 步到 17）；B、C、D 都符合。

### 收尾

testhost 停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出；HEAD 与指纹未变；工位 `dev` 保持归档。
