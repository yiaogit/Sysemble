# M2-1 真机：经产品的目标驱动

- 日期：2026-12-04
- 开始：HEAD **`b88e730`**，`git status --short | wc -l` = **0**。
- 构建：`cargo build -p sysemble-cli -p sysemble-testhost` 成功；`tools/build-guest.sh` 成功，工位工具 `target/guest/aarch64/sysemble-guest`（1,608,856 bytes）。运行时只用绝对路径的构建目录程序；没有执行已安装的 `sysemble`。
- **状态：第 1 步不符合，停在这里。** 第 2–19 步及第二部分均未做；原因是产品路径在启动被测机之前就失败了（见下，不是 `input-path` 的失败）。

## 环境

- 宿主：arm64 macOS 26.6.2；工位 `dev`：2 vCPU / 2048 MiB；`SYSEMBLE_HOME=/tmp/m21r/home`，`SYSEMBLE_NO_AUTOSTART=1`；testhost 由构建目录启动。
- 被测材料：Debian 12 genericcloud amd64，官方带日期目录；初次复制的旧文件 sha256 为 `d86fed2d…`，与指定摘要不符；从
  `https://cloud.debian.org/images/cloud/bookworm/20261130-2678/debian-12-genericcloud-amd64-20261130-2678.qcow2`
  重新下载后核对为 **`7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008`**。
- 配置盘：复用 M2-B 的 cidata（sha256 `e1b9ee26…`）；`mlabel` 读回 `cidata`，`mtype` 显示用户 `m2btest`、测试口令 `m2bpass`（测试值，只属于临时镜像）。定义 `t-main.yaml` 使用该用户/口令、`out/cloud.qcow2` 与 `out/seed.img`。

## 第 1 步：不符合

命令：

```text
$ /Users/yiao/Documents/linux软件设计框架/sysemble/target/debug/sysemble target up dev --file t-main.yaml --json
```

结果：

```text
real 0.17
rc = 79
{"error":{"code":"SYSEMBLE_INTERNAL",
 "message":"the target driver's answer is not what this runtime understands: the output is not exactly one line",
 "next":null,"retryable":false},"ok":false}
```

- 工位里没有留下 `/var/tmp/sysemble-target`；`target status dev` 返回 `SYSEMBLE_NOT_FOUND`。
- 直接检查工位工具：

```text
$ ls -ld /run/sysemble-tools /run/sysemble-tools/sysemble-guest
drwxr-xr-x 2 root root       60 /run/sysemble-tools
-rwx------ 1 root root 1608856 /run/sysemble-tools/sysemble-guest
$ id
uid=501(dev) gid=20(dialout) groups=20(dialout)
$ /run/sysemble-tools/sysemble-guest --version
sh: 1: /run/sysemble-tools/sysemble-guest: Permission denied
```

- 根因：运行时把工具安装为 **root 700**（`crates/sysemble-runtime/src/exec/ssh.rs` 的安装脚本 `sudo chmod 0700`），而 target 驱动经执行器以工作区用户 `dev` 运行它（`crates/sysemble-runtime/src/supervisor/targets.rs` 的 `ExecutorRunner` 直接执行 `checkpoint::GUEST_TOOL`，没有提升权限）。于是驱动的每一行输出都拿不到，宿主报“不是一行”。这不是 `input-path` 或模拟器的错误；**模拟器根本没有被启动，无法验证 `input-path`**。

原始输出：`target/reports/m2-1-real/up-target.json`、`up-target.err`、`up-target.time`、`after-upfail.txt`、`tool-perms.txt`、`status-after-fail.json`。

## 第 2–19 步

均为 **没做到（因为第 1 步）**。没有 `target status`/`serial` 的可用实例，没有模拟器命令行、画面、文本缓冲、按键、串口输入、外部引用镜像、端口占用、进程退出、工位重启、光盘、无画面、aarch64、盘写满或第二部分数据；没有为了绕过权限去 `sudo chmod` 或改工具安装。

## 与 0008 / 契约不一致

1. **工位工具的执行身份与安装权限不一致。** 工具按 700 root 安装，target 驱动却以工作区普通用户执行它；结果是 `target up` 在启动模拟器前就以 `SYSEMBLE_INTERNAL` 失败。0008 假定工具已经可用，这次事实是“安装后不可执行”。
2. 因为第 1 步没有让模拟器启动，**§6 的 8 条一条都没有在本次真机路径上验到**；尤其 `-chardev file,input-path` 是否被 10.0.13 接受，本次没有得到答案。

## 收尾

- `env rm dev` 成功，testhost 已停止；`pgrep` 无残留；`/tmp/m21r` 保留。
- 结束：HEAD **`b88e730`**，`git status --short | wc -l` = **1**（只有本文件）。
- 没有改任何源码；原始输出在 `target/reports/m2-1-real/`。

## 第二次

- 日期：2026-12-04；HEAD **`b88e730`**；`git status --short` 恰好 4 行（3 个改动加本记录）。开始与结束指纹都是 **`5bb973c122da5bd6`**。
- 重新构建：`cargo build -p sysemble-cli -p sysemble-testhost` 与 `tools/build-guest.sh` 均成功。工位里的工具在第一次 `target up` 后为
  `75517c6a4c5ce258babf5c004d09a9f853a5fa76507aefe01daa4412c5eac1c6`，与宿主 `target/guest/aarch64/sysemble-guest` 相同。
- 复用的云镜像再次核对为 `7830dc…2008`；配置盘仍是 `m2btest` / 测试口令 `m2bpass`（只属临时镜像）。
- 结论：**第 1 步成功；第 2 步不符合，停在这里。** 第 3–19 步及第二部分未做。

### 第 1 步：成功

```text
$ <repo>/target/debug/sysemble target up dev --file t-main.yaml --json
real 0.29
rc 0
{"data":{"access":"ssh","arch":"x86_64","created":true,"display":true,"memory_mb":1024},"ok":true}
```

- 工位 `/var/tmp/sysemble-target/` 中有 `overlay.qcow2`、`disk-1.qcow2`、`vars.fd`、`launch.json`、`state.json`、`qmp.sock`、`serial/`、`emulator-1.stderr`，以及 **`serial.in` 命名管道**（`prw------- root`）。
- `state.json`：`boot:1`、`pid:576`、`watcher_pid:575`、`instance:c833661f…`、`started_at:2026-12-04T16:15:20.628Z`；看护进程与模拟器同在会话 575、进程组 575（`ps` 原文）。
- 模拟器命令行（`/proc/576/cmdline`）：
  `qemu-system-x86_64 -machine q35 -accel tcg,thread=multi -m 1024 -smp 2 -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=net0 -display none -vga std -chardev file,id=ser,path=/var/tmp/sysemble-target/serial/boot-1.log,input-path=/var/tmp/sysemble-target/serial.in -serial chardev:ser -drive file=/var/tmp/sysemble-target/overlay.qcow2,if=none,id=main,format=qcow2 -device virtio-blk-pci,drive=main,bootindex=0 -drive file=/var/tmp/sysemble-target/disk-1.qcow2,if=none,id=disk1,format=qcow2 -device virtio-blk-pci,drive=disk1 -drive file=/work/out/seed.img,if=none,id=disk2,format=raw,readonly=on -device virtio-blk-pci,drive=disk2 -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd -drive if=pflash,format=raw,unit=1,file=/var/tmp/sysemble-target/vars.fd -qmp unix:/var/tmp/sysemble-target/qmp.sock,server=on,wait=off -monitor none -S`
- 与 0008 §4.2 逐项对照：q35、纯软件模拟、内存/CPU、用户态网络与 2222 转发、`-display none -vga std`、`-chardev file,...,input-path=...`、`-serial chardev:ser`、主盘 overlay 的 `if=none`+`virtio-blk-pci,bootindex=0`、disk1、seed 只读、两段 pflash、`-qmp`、`-monitor none`、`-S` **都在**。**`input-path` 被这一版模拟器接受**；没有与 §4.2 不一致的选项。
- 直接经 QMP 查 `query-status` 得到 `{"status":"running","running":true}`；串口日志里也出现了 `m2b-test login:`。这两条只是旁证，不是产品 `target status` 的回答。
- `target up` 的 API 回执只有 `created/arch/memory_mb/display/access`，没有任务说明里写的 `state` 字段；驱动的成功输出（0008 §4.2）另有 `state`，但宿主 API 的类型不是那一个。记录为**任务预期与 API 类型不一致**，不是 §4.2 的命令行不一致。

### 第 2 步：不符合

```text
$ <repo>/target/debug/sysemble target status dev --json
rc 72
{"error":{"code":"SYSEMBLE_GUEST_UNREACHABLE",
 "message":"cannot deliver sysemble-guest: cannot install guest tool: cp: cannot create regular file '/run/sysemble-tools/sysemble-guest': Text file busy",
 "next":null,"retryable":true},"ok":false}
```

- 2 秒后重试仍是同一错误；`target serial dev --tail 5 --json` 也是同一错误（`status-retry.json`、`serial-fail.json`）。
- 原因：工位里的看护进程正在执行 `/run/sysemble-tools/sysemble-guest`；宿主每次 target 调用都重新投递工具，`cp` 覆盖正在执行的二进制得到 `ETXTBSY`。`target up` 之所以成功，是因为投递发生在看护进程启动之前。
- 所以串口、增量读取、登录提示和 status 全部无法经产品命令取得；不能判断第 2 步的其余要求。

### 第 3–19 步

均为 **没做到（因为第 2 步）**。第 3、4、5 步以及所有后续 target 子命令、第二部分直接工具都依赖同一个被阻塞的投递路径；没有为了绕过它去 `sudo chmod`、复制二进制或修改安装脚本。

### 与 0008 / 契约不一致（本次）

1. **每次 target 调用都重新投递工具，覆盖正在运行的同一路径，导致 `ETXTBSY`。** 0008 没有要求每次重新投递；实际 `target status`/`serial` 因此在 `target up` 成功后全部不可用。
2. **任务说明的第 1 步要求 API 回执有 `state: running`，实际 API 结果没有该字段。** 驱动层 0008 §4.2 的成功输出有 `state`，但宿主 `TargetUpResult` 是另一组字段；这是任务预期与 API 类型不一致。
3. `input-path` 本身成功，未发现模拟器选项问题。

### 收尾

- `env rm dev` 成功；testhost 已停止；`pgrep` 无残留。
- 结束：HEAD **`b88e730`**，`git status --short | wc -l` = **4**（3 个改动加本记录）。
- 原始输出：`target/reports/m2-1-real/second/`；没有改源码、没有执行已安装的命令。

## 第三次

- 日期：2026-12-04；HEAD **`b88e730`**，`git status --short` **8 行**（7 个改动加本记录）；开始/结束指纹都是 **`7602b894e89ba690`**。
- 重新构建 `cargo build` 与 `tools/build-guest.sh`；工位工具与 `target/guest/aarch64/sysemble-guest` 摘要都是 `75517c6a4c5ce258babf5c004d09a9f853a5fa76507aefe01daa4412c5eac1c6`。
- 云镜像再次核对为 `7830dc…2008`；配置盘复用 `m2btest` / 测试口令 `m2bpass`（只属临时镜像）。

### 第 1 步：符合

```text
$ target up dev --file t-main.yaml --json
real 0.28
{"data":{"access":"ssh","arch":"x86_64","created":true,"display":true,"memory_mb":1024},"ok":true}
```

`target status` 的 `state` 为 **running**。状态目录、`serial.in`（`prw-------`）、`state.json`（pid 566 / watcher 565）、完整模拟器命令行均记在 `third/inspect1.txt`；命令行与 0008 §4.2 逐项一致（q35、TCG、`-chardev file,…,input-path=…`、`-serial chardev:ser`、两段 pflash、主盘 `bootindex=0`、`-qmp`、`-monitor none`、`-S`、`-display none -vga std`）。

### 第 2 步：符合（第一次采样的方法错误，已重做）

- 连续 5 次 `target status`：外部 **0.06 / 0.04 / 0.04 / 0.04 / 0.03 s**；状态都是 running。工位 `/run/sysemble-tools/` 只有 `sysemble-guest`，没有 `.new`。
- 第一次增量采样从 `--tail 20` 返回的 offset 30210 开始，接出的文字（31101 字节）与后来 `--since 0` 全文（60658 字节）不等；这是我的起点选错，不是产品差异。
- 重新起一台后从 offset 0 开始：4 次读取，offset 0 / 47684 / 54267 / 64696，登录提示在最后一次出现；拼接 60565 字节与 `--since 0` 全文 **逐字节相同**，没有 ESC（`esc=0`）。从 `up` 返回到登录 **30.52 s**（up 文件 mtime 1796401675.458，登录 1796401705.978）。`target status` 与登录后字段见 `third/step2b-status.json`。

### 第 3 步：符合

`target up dev --file t-main.yaml` → rc **75** `SYSEMBLE_BUSY`，`next` 为 `sysemble target down dev`，0.04 s；`target up dev` → 同样 75，0.05 s。

### 第 4 步：符合

`target down dev --keep` → `{"kept":true,"was":"running"}`；status `stopped`；`serial --tail 5` 正常返回登录尾部；覆盖层 16,121,856 bytes，sha256 `d3f50ad01548ead60cd74dd33a2d58d49bcbef726002f2b8b8933aec005c0c5f`；工位里 qemu 与看护进程都不在。`target up dev --file` → BUSY；`target up dev` → rc 0，`created:false`，`state` running（第二次启动）。boot2 从 0 开始串口拼接 54,642 字节与 `--since 0` 全文相同，登录前 offset 到 58582；没有 ESC。

### 第 5 步：符合

`target down dev` → `{"kept":false,"was":"running"}`；status/serial/up 都 `SYSEMBLE_NOT_FOUND`；再次 down → `was:null`。`/tmp/m21r/home/targets/dev` 与 `/var/tmp/sysemble-target` 都不存在。

### 第 6 步：符合

九次无效定义都在启动前被拒，原始 JSON 在 `third/step6-*.json`：

| 情形 | rc | 错误码 |
|---|---:|---|
| 不存在的镜像 | 68 | NOT_FOUND |
| `../x.img` / `/etc/passwd` | 64 | INVALID_ARGUMENT |
| memory 999999 | 64 | INVALID_ARGUMENT（上限 1536 MiB） |
| 少 arch / 多字段 | 64 | INVALID_ARGUMENT |
| 缺失文件 / 指向 `/etc/hostname` 的符号链接 / 100 KiB 文件 | 68 | NOT_FOUND |

每次之后 `target status` 都是 NOT_FOUND，`/var/tmp/sysemble-target` 不存在。消息里没有 `/etc/passwd` 或 `/etc/hostname` 的内容。

### 第 7 步：符合

工位里用 `qemu-img` 造了 backing、外部数据文件、LUKS 加密三种。`qemu-img info --output=json` 分别出现 `backing-filename`/`full-backing-filename`、`format-specific.data.data-file`、`encrypted:true`/`encrypt` 对象。把 `base.qcow2`、`ref.raw` 改名后，前两种 `info` 仍 rc 0（探测不打开被引用文件）；加密版本没有外部文件。三种各作主盘与额外盘共 6 次 `target up`，全部 `SYSEMBLE_INVALID_ARGUMENT`，之后无状态目录（`third/step7-*`）。

### 第 8 步：符合

工位里用 `python3` 占住 2222；`target up` rc **78** `SYSEMBLE_TARGET_EXITED`，0.31 s，消息带 `Could not set up host forwarding rule 'tcp:127.0.0.1:2222-:22'`；之后 status NOT_FOUND，无状态目录，监听进程仍在（我自己结束）。放开后 `target up` 0.12 s 成功，status running。

### 第 9 步：符合

- 结束看护进程 565：qemu 也被内核结束（`ps` 无 qemu/watcher）；`status` 为 `stopped`，`exit_code:null`、`stopped_at:null`；`serial --tail 3` 返回启动早期文字。
- `target down` → `was:stopped`；重新 up 后结束 qemu 1230：`status` 为 `stopped`、`exit_code:0`、有 `stopped_at`；`serial` 空；再 `up` 不带 file 成功，status running；down 清掉。
- 再次 up 后 `env down dev`/`env up dev`：target status NOT_FOUND，旧 `state.json` 目录仍在；再 `target up --file` 成功，`boot` 从 1 重新开始，随后 down。

### 第 10 步：符合

`history verify --json`：`ok:true`、`lines:164`；`env exec dev -- ls /run/sysemble/target` 无输出（交换目录空）。

### 第 11 步：符合

三个时刻的 UEFI 截屏（`frame`）：5 s 800×600 PNG 23,736 bytes，30 s 2,270 bytes，登录 2,270 bytes；三张文件头都是 `89504e47…`，宽高由回执与文件头一致。图片在 `target/reports/m2-1-real/f-5.png`、`f-30.png`、`f-login.png`。5 s 图是固件画面，30 s 与登录图是登录提示。

### 第 12 步：符合

同一三时刻 UEFI `textbuf` 每张都是 **4000 字节全是 `0xff`**，哈希相同；而截屏上明明有登录提示。改用 `firmware: bios` 起一台：登录时截屏 720×400，textbuf 4000 字节按低字节解出：

```text
Debian GNU/Linux 12 m2b-test tty1
m2b-test login:
```

即 UEFI 下文本缓冲**不是**屏幕上的字（全 `0xff`），传统固件下是。

### 第 12b 步：符合

`serial-write` 依次写用户 `m2btest`、口令 `m2bpass`、3000 字节输入；回执 `8`、`8`、`3019` bytes；串口出现 `Password:`，命令输出 `3000`。原始在 `third/sw-*.json`。

### 第 13 步：符合（登录处 9 次；引导器菜单未试）

`keys` 的 JSON 输入在 BIOS 登录处，默认、`--gap-ms 10 --hold-ms 10`、`--gap-ms 200 --hold-ms 200` 各 3 次，全部 `{"sent":8}`，随后 textbuf 都能看到 `m2b-test login: m2btest`。引导器菜单的按键没有单独试（没有在菜单窗口发键）；这一条**没做到**。

### 第 14 步：符合

手工只带 `-S` 起 q35，QMP `query-status` 为 `prelaunch`；6 秒后覆盖层 sha256 与启动前相同；`cont` 后 5 秒仍相同（没有可启动系统，盘未被写）。原始 `third/step14-manual.txt`。

### 第 15 步：部分

下载 TinyCore 15.0 ISO（24 MiB，sha256 `c1d8dbf7…ca2a`，地址 `https://distro.ibiblio.org/tinycorelinux/15.x/x86/release/TinyCore-15.0.iso`），按光盘主盘 `target up` 成功、status running；串口在观察期内没有内容，不能判断到登录提示。没有换别的 ISO。

### 第 16 步：符合

`display:false` 的定义 `target up` 成功，status `display_mode:"none"`；`frame` 与 `keys` 都答 `invalid`（“this target has no display”）；串口仍到 `login:`。

### 第 17 步：符合

从同一日期目录下载 arm64 genericcloud，SHA512SUMS 中摘要 `6cc556b7…7be47` 与本地 `shasum -a 512` 一致。`arch:aarch64` 的 `target up` 成功；5 s 截屏 1280×800 是 TianoCore 固件/启动选项，30 s 与登录时都是同一张 **“Display output is not active.”**（3,448 bytes，同一 sha256）；`textbuf` 在 arm64 回答 `unsupported`；到登录提示后送 8 个键，屏幕仍是那一张，没有画面变化。串口能到登录提示。

### 第 18 步：没做到

没有做盘写满（需要另造一个小文件系统并把状态目录放上去；本轮时间用在了第 11–17 步的真实启动与画面）。不是被拒绝，是没有执行。

### 第 19 步：收尾

`env rm dev` 成功；`env list --all` 为空；testhost 已停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出；`/tmp/m21r` 共 **719M**（保留，不删）。

## 与 0008 / 契约的差异（第三次）

1. **UEFI 真系统到登录提示后 `textbuf` 仍是 4000 个 `0xff`**，不是屏幕上的字；这与别处“UEFI 固件阶段全 0xff”的现象一致，但这次确认到了真系统登录提示。BIOS 下是屏幕文字。0008 §6 第 3 条所需的事实已得到；是否改契约仍由主脑定。
2. **aarch64 系统内核启动后没有画面**：30 s 和登录时都是 “Display output is not active.”；固件阶段有画面。0008 §6 第 5 条要问的“内核之后有没有画面”答案是否。
3. 任务说明曾把 `target up` 回执写成带 `state`；实际回执没有（第三次已改，符合实现）。
4. `target status`/`serial` 在工具已在运行时不再 `ETXTBSY`；每台工位只在第一次需要时核对工具。
5. 未发现 `input-path` 或命令行选项与 0008 §4.2 不一致。

## 没做到 / 未验证

- 第 13 步引导器菜单按键（登录处按键已做 9 次）。
- 第 15 步 ISO 到登录提示（只到 up/running，串口无输出）。
- 第 18 步盘写满。
- aarch64 的帧是固件与“display not active”，没有系统画面；不能据此说系统内核有画面。

## 第四次

- 日期：2026-12-04；HEAD **`b88e730`**，`git status --short` **12 行**（11 个改动加本记录）；开始与结束指纹都是 **`8e3d079a9f8a91f5`**。
- 重新构建 `cargo build` 与 `tools/build-guest.sh` 成功；工位工具摘要 `7f2b3403b118ae093ee42819b10ed31ef187aaf015b79552060b41dccb52fe76`。
- 复用 `/tmp/m21r` 里的 arm64 镜像（sha512 `6cc556b7…7be47`）和配置盘（sha256 `e1b9ee26…e54`）；没有下载、没有换镜像。

### 第 1 步：符合

开始核对：HEAD `b88e730`；`git status --short | wc -l` = **12**；指纹 **`8e3d079a9f8a91f5`**；`/tmp/m21r` 存在。构建与 testhost/env up 成功。

### 第 2 步：符合

`target up dev --file t-arm.yaml --json`：**0.31 s**，rc 0，`{"access":"ssh","arch":"aarch64","created":true,"display":true,"memory_mb":1024}`；`target status` 为 **running**。

模拟器命令行原文：

```text
/usr/bin/qemu-system-aarch64 -machine virt -cpu cortex-a72 -accel tcg,thread=multi -m 1024 -smp 2 -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=net0 -display none -device ramfb -device qemu-xhci -device usb-kbd -chardev file,id=ser,path=/var/tmp/sysemble-target/serial/boot-1.log,input-path=/var/tmp/sysemble-target/serial.in -serial chardev:ser -drive file=/var/tmp/sysemble-target/overlay.qcow2,if=none,id=main,format=qcow2 -device virtio-blk-pci,drive=main,bootindex=0 -drive file=/var/tmp/sysemble-target/disk-1.qcow2,if=none,id=disk1,format=qcow2 -device virtio-blk-pci,drive=disk1 -drive file=/work/out/seed.img,if=none,id=disk2,format=raw,readonly=on -device virtio-blk-pci,drive=disk2 -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd -drive if=pflash,format=raw,unit=1,file=/var/tmp/sysemble-target/vars.fd -qmp unix:/var/tmp/sysemble-target/qmp.sock,server=on,wait=off -monitor none -S
```

有 `-device ramfb -device qemu-xhci -device usb-kbd`，没有 `virtio-gpu`。工位 `/run/sysemble-tools/` 只有 `sysemble-guest`，没有 `.new`。

### 第 3 步：符合（截屏时刻有偏移）

| 文件 | 截图时刻（相对 up） | 宽×高 | 字节 | sha256 |
|---|---:|---|---:|---|
| `target/reports/m2-1-real/arm4-f5.png` | +9.84 s | 800×600 | 1,476 | `0e78e1e00e1b64efefcadff280b26c47573f6b85aa1a36b6d7773abfbc2088f9` |
| `arm4-f30.png` | +34.92 s | 800×600 | 1,476 | 同上 |
| `arm4-flogin.png` | 登录后 | 800×600 | 2,258 | `d0b77148006ddb207205a952e24d48d495c278cf25fd573a40d1bd26b03bd634` |

- 三次截图都在 up 之后做了工具准备，实际是 +9.84 / +34.92 秒，不是严格的 +5/+30；这是采样偏移，已记。
- `arm4-f5` 与 `arm4-f30` 摘要相同；登录图与它们**不同**。与第三次的 3,448 字节 `76f9bcc8…` 相比，这一次登录时有变化。
- 从 `up` 到串口出现 `login:`：**41.72 秒**。

### 第 4 步：键盘登录不符合

- 在登录提示处 `keys` 送 `m2btest` + 回车、3 秒后送 `m2bpass` + 回车；两次都 rc 0、`{"sent":8}`。截图 `arm4-keys.png` 为 800×600、2,258 字节、`d0b77148…`，与 `arm4-flogin.png` **相同**（按键后画面没有变化）。
- 再用 `serial-write` 经串口登录并送 `who; echo WHO-DONE`。原始输出：

```text
$ who; echo WHO-DONE
m2btest  ttyAMA0      2026-12-04 17:07
WHO-DONE
```

只有 `ttyAMA0`，**没有 tty1**；键盘登录没有成功。

### 第 5 步：符合（原始输出）

```text
6.1.0-57-cloud-arm64
$ CONFIG_FB_EFI=y
CONFIG_FRAMEBUFFER_CONSOLE=y
CONFIG_VIRTIO_INPUT=m
CONFIG-DONE
$ 0 EFI VGA
fb0  fbcon
FB-DONE
$ [    0.737572] efifb: probing for efifb
[    0.737885] efifb: framebuffer at 0x7f110000, using 1876k, total 1875k
[    0.737953] efifb: mode is 800x600x32, linelength=3200, pages=1
[    0.738007] efifb: scrolling: redraw
[    0.738054] efifb: Truecolor: size=8:8:8:8, shift=24:16:8:0
[    0.744747] fb0: EFI VGA frame buffer device
DMESG-DONE
```

`CONFIG_SYSFB_SIMPLEFB`、`CONFIG_DRM_SIMPLEDRM`、`CONFIG_DRM_VIRTIO_GPU`、`CONFIG_DRM_BOCHS`、`CONFIG_USB_XHCI_HCD`、`CONFIG_USB_XHCI_PCI`、`CONFIG_USB_HID`、`CONFIG_HID_GENERIC` 在 `grep` 结果里都没有出现；`VIRTIO_INPUT=m` 在。`sudo -n dmesg` 成功，没有 xhci/usbhid/keyboard 行。

### 第 6 步：符合

- 删除前 `target status`：running。
- `sudo rm -f /run/sysemble-tools/sysemble-guest`；`ls -la`：目录空，`total 0`。
- **只执行一次** `target status dev --json`：rc 0，**0.18 s**，`state:"running"`。
- 再 `ls -la`：工具回来了（1,608,832 bytes，root 700），没有 `.new`。
- 再 `target status`：rc 0，**0.03 s**，running。
- `target serial dev --tail 3`：正常返回，尾部包含 `fb0: EFI VGA frame buffer device` / `DMESG-DONE`。

### 第 7 步：符合

`target down dev`：`{"kept":false,"was":"running"}`；`target status`：`SYSEMBLE_NOT_FOUND`。

### 第 8 步：符合

`env rm dev` 成功；testhost 已停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。结束 HEAD **`b88e730`**，`git status --short | wc -l` = **12**，指纹 **`8e3d079a9f8a91f5`**。`/tmp/m21r` 保留。

## 第四次结论

1. **画面**：ramfb 下 5/30 秒两张同摘要 1,476 字节；登录时变成 2,258 字节、另一摘要。与第三次的 3,448 字节 “Display output is not active” 相比，ramfb 到登录时有画面变化；但 5/30 秒仍是同一张（具体内容由主脑看）。
2. **键盘**：`keys` 两次都送到（rc 0），但登录后截图与登录前相同，`who` 只有 `ttyAMA0`、没有 `tty1`；**键盘没有登录成功**。内核配置与 dmesg 里也未见 xhci/usbhid/keyboard。
3. **工具放回**：删掉后第一次 `target status` 0.18 s 成功，工具被放回；第二次 0.03 s。没有 `.new`。

## 第五次

- 日期：2026-12-04；HEAD **`b88e730`**，`git status --short` **12 行**；开始与结束指纹都是 **`25539eab7808d626`**。
- 重新构建 `cargo build` 与 `tools/build-guest.sh`；工位工具摘要 `89ed8c4dda2563e6279d4634b4f566e9fc9512c3ba1a57ae1ff2a2e59dac1dcf`。
- 复用同一份 arm64 镜像与配置盘；没有下载、没有换镜像。

### 第 1 步：符合

HEAD `b88e730`、`git status --short | wc -l` = 12、指纹 `25539eab7808d626`、`/tmp/m21r` 存在；构建、testhost、env up 都成功。

### 第 2 步：符合

`target up dev --file t-arm.yaml` 0.33 s，rc 0，`{"access":"ssh","arch":"aarch64","created":true,"display":true,"memory_mb":1024}`；status running。完整命令行：

```text
/usr/bin/qemu-system-aarch64 -machine virt -cpu cortex-a72 -accel tcg,thread=multi -m 1024 -smp 2 -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=net0 -display none -device ramfb -device qemu-xhci -device usb-kbd -device virtio-keyboard-pci -chardev file,id=ser,path=/var/tmp/sysemble-target/serial/boot-1.log,input-path=/var/tmp/sysemble-target/serial.in -serial chardev:ser -drive file=/var/tmp/sysemble-target/overlay.qcow2,if=none,id=main,format=qcow2 -device virtio-blk-pci,drive=main,bootindex=0 -drive file=/var/tmp/sysemble-target/disk-1.qcow2,if=none,id=disk1,format=qcow2 -device virtio-blk-pci,drive=disk1 -drive file=/work/out/seed.img,if=none,id=disk2,format=raw,readonly=on -device virtio-blk-pci,drive=disk2 -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd -drive if=pflash,format=raw,unit=1,file=/var/tmp/sysemble-target/vars.fd -qmp unix:/var/tmp/sysemble-target/qmp.sock,server=on,wait=off -monitor none -S
```

有 `-device virtio-keyboard-pci`。串口出现 `login:` 后截 [arm5-flogin.png](target/reports/m2-1-real/arm5-flogin.png)：800×600、2,258 bytes、`d0b77148006ddb207205a952e24d48d495c278cf25fd573a40d1bd26b03bd634`。从 up 到 login **43.14 s**。

### 第 3 步：符合

- `keys` 送 `m2btest`+回车，3 秒后送 `m2bpass`+回车；两次 rc 0、`{"sent":8}`。截图 [arm5-keys.png](target/reports/m2-1-real/arm5-keys.png)：800×600、7,052 bytes、`54d27e5bde7f3e05b43aabf8309e2381460231ce4abda263fbf2958e735b5e43`，与登录前**不同**。
- 串口登录后 `who`：

```text
m2btest  ttyAMA0      2026-12-04 17:12
m2btest  tty1         2026-12-04 17:12
```

**有 tty1**，键盘登录成功。

- `lsmod`：

```text
virtio_input           24576  0
virtio                 24576  5 virtio_mmio,virtio_input,virtio_pci,virtio_blk,virtio_net
virtio_ring            32768  6 virtio_mmio,virtio_input,virtio_pci,virtio_blk,virtio,virtio_net
LSMOD-DONE
```

- 输入设备：

```text
N: Name="Power Button"
H: Handlers=kbd event0
N: Name="QEMU Virtio Keyboard"
H: Handlers=sysrq kbd event1
INPUT-DONE
```

### 第 4 步：符合

第一次给键时用了 `["."]`，第 23 项被拒（`Parameter 'data' does not accept value '.'`，`sent:22`）；这是键名写法错误。改用 `["dot"]`，并先发 `ctrl-u` 清掉 tty1 上未完成的行，重发：

```text
[["ctrl","u"],["e"],["c"],["h"],["o"],["spc"],["a"],["b"],["c"],["1"],["2"],["3"],["spc"],["shift","dot"],["spc"],["slash"],["t"],["m"],["p"],["slash"],["k"],["b"],["d"],["dot"],["t"],["x"],["t"],["ret"]]
```

`keys` 返回 `{"sent":28}`；3 秒后串口读回：

```text
cat /tmp/kbd.txt; wc -c /tmp/kbd.txt; echo KBD-DONE
abc123
7 /tmp/kbd.txt
KBD-DONE
```

内容恰好 `abc123`，**7 字节**；没有重复、没有丢字符。

### 第 5 步：符合

`target down dev` → `{"kept":false,"was":"running"}`；`env rm dev` 成功；testhost 已停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。结束 HEAD `b88e730`、`git status --short | wc -l` **12**、指纹 **`25539eab7808d626`**；`/tmp/m21r` 保留。

## 第五次结论

两个键盘（USB + virtio-keyboard-pci）都接上后，`keys` 能在 **tty1** 上登录；`who` 同时有 `tty1` 与 `ttyAMA0`。再一次按键写文件，`/tmp/kbd.txt` 恰好 `abc123`、7 字节，**没有送重**。第一次键名 `["."]` 被拒是输入写法错误，改用 `["dot"]` 后成功，已记。
