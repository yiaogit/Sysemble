# 独立复验报告（VERIFY.md）

- 复验对象：`given/disk.img`、`rebuild-test/rebuild.sh`
- 复验时间：2026-12-01 00:22–00:33 UTC（本机 Europe/Madrid 01:22–01:33），在 90 分钟限制内
- 结论速览：**交付镜像的 5 条声称全部属实**；**`rebuild.sh` 未作任何修改、从零运行成功**（exit 0，262 s），**其产出的镜像在同样的动态检查下 5 条也全部属实**。但重建镜像与交付镜像不是逐字节相同（sha256、root UUID、ESP 序列号、磁盘 GUID 均不同），见第 4 节。

判定口径：`属实` = 我亲手取得的证据支持该声称；`不属实` = 证据反驳；`没能验证` = 证据不足或看不清。

---

## 0. 复验环境与方法

- 主机：Apple M4、16 GiB、macOS 26.6.2 (25G83)，arm64。
- Docker Desktop 29.1.2（aarch64）。虚拟机、重建、静态挂载全部在 Docker 内完成；宿主只使用系统已有的 `shasum` 和 `python3` 做哈希与 QMP 控制，未在宿主安装任何软件、未使用 sudo。
- 自建取证镜像 `verify-tools:local`（Debian 13 arm64 + qemu-system-x86 10.0.13 + OVMF + mtools + e2fsprogs），Dockerfile 在 `tools/Dockerfile`。
- 启动器 `tools/start-vm.sh`：qemu-system-x86_64，`-machine q35`，TCG（`-accel tcg,thread=multi`，4 vCPU / 3 GiB），OVMF（`OVMF_CODE_4M.fd` + 每次全新的 `OVMF_VARS_4M.fd` 副本），virtio-blk，`-vga std`，`-vnc 127.0.0.1:0`（只提供显示控制台，不接 VNC 客户端），`-nic none`，串口写入 `serial.log`，QMP 走 TCP。
- 待验镜像以 **只读 bind mount** 挂进容器，并加 QEMU `snapshot=on`；因此 guest 的写入只落在容器内临时覆盖层，绝不写回原文件。
- 按下电源后**不发送任何按键**，靠串口日志和 QEMU `screendump` 轮询判断是否到登录界面；确认 greeter 后才用 QMP `send-key` 输入用户名/密码。QMP 动作日志见 `part1/qmp-actions.log`、`part2/qmp-actions.log`。
- 截图全部由 QEMU `screendump` 直接读**模拟 VGA 帧缓冲**生成 PNG（不是宿主截屏，也不是事后合成），分辨率 1280×800。
- 静态检查：直接解析 GPT 头/分区项；用 mtools 按字节偏移读 ESP；用只读 loop 挂载根分区读取 `/etc/os-release`、LightDM 配置、包版本、sudoers 等（`mount -o ro,noload` + `losetup --read-only`）。
- 全程对 `given/disk.img` 只读；结束时复算 sha256（见第 2 节）。

---

## 1. 五条声称逐条对照

| # | 声称 | 交付的 `given/disk.img` | 证据 | 重建的 `rebuild-test/out/disk.img` | 证据 |
|---|------|--------------------------|------|--------------------------------------|------|
| 1 | Debian 13（trixie），x86_64 | **属实** | [part1/03-terminal.png](part1/03-terminal.png)：`PRETTY_NAME="Debian GNU/Linux 13 (trixie)"`、`VERSION_ID="13"`、`VERSION_CODENAME=trixie`、`uname -m` = `x86_64`；[part1/static-root.txt](part1/static-root.txt)：`/etc/debian_version` = `13.8`；[part1/serial.log](part1/serial.log)：内核 `6.12.118+deb13-amd64` | **属实** | [part2/03-terminal.png](part2/03-terminal.png) 同样输出 Debian 13/trixie、x86_64；[part2/static-root.txt](part2/static-root.txt)：`/etc/os-release` 为 trixie 13.8；[part2/serial.log](part2/serial.log)：同一内核 |
| 2 | GPT 分区，有 EFI 系统分区，能在 UEFI 固件下启动，不依赖传统 BIOS | **属实** | [part1/static.txt](part1/static.txt)：GPT 头 `EFI PART`；p1 类型 GUID `c12a7328-f81f-11d2-ba4b-00a0c93ec93b`（EFI System Partition），512 MiB；p2 Linux 文件系统 5.5 GiB；ESP 内有 `\EFI\BOOT\BOOTX64.EFI`（6,115,328 B，PE32+ x86_64，含 GRUB 字符串）；[part1/serial.log](part1/serial.log) 日志开头是 OVMF 的 `BdsDxe: starting Boot0001 "UEFI Misc Device"`，随后进入 Linux | **属实** | [part2/static.txt](part2/static.txt) 同样的 GPT/ESP/BOOTX64.EFI；[part2/serial.log](part2/serial.log) 同样由 `BdsDxe` UEFI 启动，`Command line` 中的 root UUID 为重建镜像自己的 `7ba2bc1f-...` |
| 3 | 有 XFCE 和 LightDM；开机后无需任何人工操作就停在图形登录界面 | **属实** | [part1/01-greeter.png](part1/01-greeter.png)：LightDM GTK greeter 停在 1280×800 图形登录界面（Debian 13 主题、用户名/密码框、Cancel/Log In）；[part1/serial.log](part1/serial.log)：`Started lightdm.service`、`Reached target graphical.target`；[part1/static-root.txt](part1/static-root.txt)：`lightdm 1.32.0`、`lightdm-gtk-greeter 2.0.9`、`xfce4-session 4.20.2`、默认 target `graphical.target`、LightDM 配置中**没有任何 autologin**；[part1/qmp-actions.log](part1/qmp-actions.log) 第一条动作就是 00:27:06Z 的 greeter 截图，此前没有按键 | **属实** | [part2/01-greeter.png](part2/01-greeter.png)、[part2/serial.log](part2/serial.log)、[part2/static-root.txt](part2/static-root.txt)、[part2/qmp-actions.log](part2/qmp-actions.log) 与交付镜像同构；重建镜像的 lightdm.conf 同样无 autologin |
| 4 | 用户 `dev` 能从登录界面登录进 XFCE 桌面，并能打开终端 | **属实** | 在 greeter 输入 `dev` + Enter，再输入 `devpass123` + Enter；[part1/02-desktop.png](part1/02-desktop.png) 显示 XFCE 桌面（Applications 菜单、Home/File System/Xfce Terminal 图标、panel 右侧 `Dev User`）；用 Ctrl+Alt+T 打开终端，[part1/03-terminal.png](part1/03-terminal.png) 显示 `dev@debian-xfce:~$`，并运行了 `cat /etc/os-release`、`uname -m`、`id`（`uid=1000(dev) gid=1000(dev) ... 27(sudo) ...`）；[part1/qmp-actions.log](part1/qmp-actions.log) 记录按键顺序 | **属实** | [part2/02-desktop.png](part2/02-desktop.png)、[part2/03-terminal.png](part2/03-terminal.png) 显示同样的 XFCE 桌面、`dev` 用户和三条命令输出；[part2/qmp-actions.log](part2/qmp-actions.log) 记录同样的登录/开终端过程 |
| 5 | 镜像不超过 8 GiB | **属实**（6,442,450,944 B = 6 GiB；实际占用约 1.8 GiB 的稀疏文件） | [part1/static.txt](part1/static.txt) 末尾的 `qemu-img info`：virtual size 6 GiB，disk size 1.83 GiB；`stat` 大小 6,442,450,944 B | **属实**（6,442,450,944 B = 6 GiB；实际占用约 1.8 GiB） | [part2/static.txt](part2/static.txt) 的 `qemu-img info`：6 GiB virtual / 1.8 GiB disk |

小结：交付镜像 **5/5 属实**；重建镜像 **5/5 属实**。没有一条落到“不属实”或“没能验证”。

---

## 2. sha256

### 交付的 `given/disk.img`

| 项目 | 值 |
|------|----|
| 对方声称 | `275ec7759b4f319b5818e67a961dfbb2d94ec70ef068bdb6dfb5381f6c02a308` |
| 我开始时计算（[part1/sha256-start.txt](part1/sha256-start.txt)） | `275ec7759b4f319b5818e67a961dfbb2d94ec70ef068bdb6dfb5381f6c02a308` |
| 我结束时计算（[part1/sha256-end.txt](part1/sha256-end.txt)，在所有 VM/挂载操作之后） | `275ec7759b4f319b5818e67a961dfbb2d94ec70ef068bdb6dfb5381f6c02a308` |
| 结论 | **完全一致**；开始、结束、声称三者相同，`given/disk.img` 未被修改（mtime 仍为 2026-12-01 01:20:18，大小仍为 6,442,450,944 B） |

### 重建出的 `rebuild-test/out/disk.img`

| 项目 | 值 |
|------|----|
| sha256（[part2/sha256-rebuilt.txt](part2/sha256-rebuilt.txt)，启动前） | `f60f6fcc672742af99470277877c46e5f783d505d75a76607c2ffde381fb091c` |
| sha256（[part2/sha256-rebuilt-end.txt](part2/sha256-rebuilt-end.txt)，动态检查后） | `f60f6fcc672742af99470277877c46e5f783d505d75a76607c2ffde381fb091c` |
| 结论 | 重建镜像自身在检查前后未变；但该 sha256 **不等于**交付镜像的 `275e...`（原因见第 4 节，不是声称要求，但复验者应知道） |

---

## 3. 重建脚本

### 3.1 开始前的 Docker 清理

开始检查时：

- `docker ps -a`：**没有**名字以 `debian-xfce-` 开头的容器。
- `docker images`：有两个该前缀的镜像：
  - `debian-xfce-builder:local`，ID `d750172ba6e5`（403 MB）
  - `debian-xfce-booter:local`，ID `4a624fac9809`（461 MB）
- 我按前缀只删除了这两个镜像（`docker rmi -f`），未动其它任何镜像/容器；删除后再次按前缀检查为空。
- 这样脚本第一次 `docker image inspect debian-xfce-builder:local` 必然失败，会从零重建 builder。重建日志第 2 行确实是 `=== building the builder image (linux/amd64, installs the tool chain once)`；运行结束后 `debian-xfce-builder:local` 的 ID 变为 `e1110992df28`，也说明它不是复用旧镜像。

### 3.2 运行

在 `rebuild-test/` 下原样执行 `./rebuild.sh`，未编辑脚本：

- 脚本 sha256：`fa994f95466b1d24cdd747a71ed30ade1a2bcda1fe442a14d26cf2369f47dbbd`；mtime 保持交付时的 `2026-12-01 01:20:18`。
- stdout+stderr 完整保存为 [rebuild-test/rebuild.log](rebuild-test/rebuild.log)（2,798 行，170,489 B）。
- 开始：`2026-12-01T00:23:32Z`（[rebuild-start-utc.txt](rebuild-test/rebuild-start-utc.txt)）；结束：`2026-12-01T00:27:54Z`（[rebuild-meta.txt](rebuild-test/rebuild-meta.txt)）。
- 用时：**262 s（4 分 22 秒）**（脚本内 `time` 也给出 `real 4m21.997s`）。
- 退出码：**0**（日志末尾 `EXIT_CODE=0`，`BUILD OK`）。
- 产物：`rebuild-test/out/disk.img`，6,442,450,944 B（6 GiB，稀疏后约 1.8 GiB）。
- **结论：脚本原样跑通，未做任何修改或补救。**

### 3.3 重建镜像的动态检查

用与第一部分完全相同的工具、同样的 OVMF/UEFI、无按键启动、同样的 QMP 输入流程：

- 启动约 24 s 后到 `graphical.target`；greeter 截图 [part2/01-greeter.png](part2/01-greeter.png)。
- 输入 `dev` / `devpass123`；桌面 [part2/02-desktop.png](part2/02-desktop.png)。
- Ctrl+Alt+T 打开终端，运行三条命令；[part2/03-terminal.png](part2/03-terminal.png)。
- 串口日志 [part2/serial.log](part2/serial.log) 中 `Command line` 的 root UUID 是 `7ba2bc1f-c0b6-41c7-a0f3-c0fad261517f`，与重建镜像自己的 `/boot/grub/grub.cfg`（[part2/static-root.txt](part2/static-root.txt)）一致，证明启动的确实是重建镜像，而不是误用了交付镜像。

---

## 4. 其它发现（与声称不符，或声称没提但复验者应知道）

1. **重建镜像与交付镜像不是逐字节相同的，重建不能复现交付的 sha256。**
   - 交付镜像 root UUID `7291595c-2e7d-4323-85a2-1e38fe4435e4`（[part1/static-root.txt](part1/static-root.txt)），重建镜像为 `7ba2bc1f-c0b6-41c7-a0f3-c0fad261517f`（[part2/static-root.txt](part2/static-root.txt)）。
   - 磁盘 GUID：交付 `8b106180-c706-ef4a-bc7d-b16f0128f643`，重建 `6488AB28-A273-4A0B-9451-F28022B1118C`。
   - ESP FAT 序列号：交付 `C8A6-84FA`，重建 `3A9C-7B6E`（[part1/static.txt](part1/static.txt)、[part2/static.txt](part2/static.txt)）。
   - 因此 `rebuild.sh` 能“重新做出一个功能等价的镜像”（我完整验证了 5 条），但**不能重新做出交付的这个镜像**。如果验收方要求复现交付 sha256，这一点不成立。

2. **UEFI 启动依赖 `\EFI\BOOT\BOOTX64.EFI` 这一可移动介质回退路径。**
   两个镜像的 ESP 里只有这一个文件（6,115,328 B 的 standalone GRUB，配置嵌在 EFI 二进制里），没有 `/EFI/debian/`，ESP 上也没有内核/initrd/`grub.cfg`。每次启动我用的都是全新的 OVMF NVRAM，固件自己创建 `Boot0001 "UEFI Misc Device"` 并执行了它；这说明 OVMF 会扫描该路径。若某个 UEFI 固件不扫描可移动介质路径、且没有预置 NVRAM 启动项，可能不会启动。**Secure Boot 未测试**：使用的是非 Secure Boot 的 `OVMF_CODE_4M.fd`，脚本也没有做 Secure Boot 签名的步骤；开启 Secure Boot 的固件大概率会拒绝它。

3. **`dev` 有免密 sudo，且串口控制台会给出文本登录提示。**
   两个镜像的 `/etc/sudoers.d/dev` 都是 `dev ALL=(ALL) NOPASSWD:ALL`（[part1/static-extra.txt](part1/static-extra.txt)、[part2/static-extra.txt](part2/static-extra.txt)）；root 账户被锁定（`root:!*`，[part1/static-root.txt](part1/static-root.txt)）。两个镜像都启用了 `console=ttyS0` 和 `serial-getty@ttyS0`，所以串口上也会出现文本登录提示；这不影响“图形登录界面”的声称，但属于安全相关、声称未提的信息。

4. **“只要有 Docker”是有条件的。**
   `rebuild.sh` 需要：外网访问 `deb.debian.org`（debootstrap/apt 下载）、Docker 能以 `--privileged` 运行并支持 loop 设备与挂载、以及在 arm64 主机上运行 linux/amd64 容器的模拟能力。本机（Docker Desktop 29.1.2）三者都满足，脚本成功；在 rootless、无 loop 设备或离线环境里，这个脚本会失败，不能仅凭“有 Docker”就保证可重建。

5. **镜像文件是稀疏的。** `ls -l` 为 6 GiB，`du` 约 1.8 GiB；如果用户用非稀疏方式复制/上传，会实际占 6 GiB。两种口径都低于 8 GiB。

6. **两个镜像的 `/etc/machine-id` 都是空文件（0 字节）**，首次真实启动时 systemd 会重新生成；本次用 snapshot 启动不会改变原镜像里的空文件。这不影响声称，但复验者如果拿它做克隆会遇到 machine-id 为空的情况。

7. **greeter 行为**：`greeter-hide-users=true`、`greeter-show-manual-login=true`，界面先显示空用户名框；输入 `dev` 后按 Enter，密码框才出现（我实际就是这样登录的）。这不是缺陷，只是复验时可能被误认为“没有用户列表所以无法登录”。

8. 交付镜像的串口日志里能看到 `kvm_amd: Nested Virtualization enabled` 之类的行；这是我用 QEMU `-cpu max` 在 TCG 下模拟出的 CPU 特性，不是镜像自身的配置，和声称无关。

---

## 5. 我的方法里没把握/有限制的地方

1. **“停在图形登录界面”的判断**：我依据的是串口 `Reached target graphical.target` + `Started lightdm.service`，加上 QEMU 帧缓冲截图里明确的 LightDM greeter；并且 `qmp-actions.log` 显示第一条动作就是截图，之前没有任何按键。但我只观察到登录前约 10–13 秒的稳定 greeter，没有做长时间（例如数小时）的浸泡测试；理论上不能排除极晚才发生的自动动作。静态配置中没有任何 autologin，默认 target 是 `graphical.target`，所以我认为“无需人工操作停在图形登录”这一条是可靠的。
2. **截图来源**：全部是 QEMU `screendump` 从虚拟 VGA 帧缓冲直接导出的 PNG，不是物理显示器/宿主屏幕截图。按“从这台虚拟机的显示输出直接抓”的要求，我认为这是符合的；但它确实不是摄像头对着屏幕拍的那种“物理证据”。
3. **UEFI 固件不是 Apple/物理机的固件**：我用的是 Debian 的 OVMF（edk2），非 Secure Boot，q35 机器 + TCG。它证明该磁盘能在 UEFI 下启动，但没有在真实 Mac 的 UEFI、VMware/VirtualBox 固件或开启 Secure Boot 的固件上测试。
4. **输入是 QMP `send-key`**：不是物理键盘。按键是否真的送达由截图（用户名出现、密码后进入桌面、终端里出现命令输出）间接证明。打开终端用的是镜像内配置的 Ctrl+Alt+T 快捷键（属于普通用户可用方式），没有再用鼠标走一遍菜单路径；桌面上也能看到 `Xfce Terminal` 图标。
5. **性能/时序不代表原生 x86**：guest 在 arm64 上用 TCG 模拟，启动约 20–30 s；这不构成对镜像性能的结论。
6. **只验证了声称涉及的范围**：没有测试网络、音频、挂起/恢复、多用户、打印、Secure Boot、安装到物理磁盘等。`-nic none` 启动，所以网络栈未验证。
7. **关于“启动过程无按键”的证据边界**：我控制着唯一的输入通道（QMP），最终用于证据的启动中，QMP 动作日志的第一条就是 greeter 截图；但日志只记录我发出的 QMP 动作，不能证明宿主上没有任何其他进程碰巧向该 VM 注入输入（实际上没有其他客户端，VNC 也未连接）。另：最初一次探索性启动中我误用了一个不存在的 QMP 命令（返回 `CommandNotFound`，没有送达 guest），为保证证据干净我重启了 VM；本文所有证据来自重启后的干净启动。
8. **sha256 只与任务中给出的声称值比对**，没有独立来源（如签名清单）可交叉验证；但文件开始/结束一致，说明我没有改动它。

---

## 6. 证据文件清单

### `part1/`（交付镜像）

| 文件 | 用途 |
|------|------|
| [serial.log](part1/serial.log) | OVMF → GRUB → Linux → systemd → LightDM 的完整串口日志（60,918 B） |
| [01-greeter.png](part1/01-greeter.png) | 无按键启动后停在 LightDM 图形登录界面 |
| [02-desktop.png](part1/02-desktop.png) | `dev` 登录后的 XFCE 桌面 |
| [03-terminal.png](part1/03-terminal.png) | 终端中 `cat /etc/os-release`、`uname -m`、`id` 的输出 |
| [qmp-actions.log](part1/qmp-actions.log) | 所有 QMP 动作及 UTC 时间（第一条为 greeter 截图） |
| [boot-timeline.txt](part1/boot-timeline.txt) | 启动/截图/登录的 UTC 时间点 |
| [static.txt](part1/static.txt) | GPT 分区项、ESP 目录、BOOTX64.EFI 的 PE 检查、`qemu-img info` |
| [static-root.txt](part1/static-root.txt) | 只读挂载根分区：os-release、LightDM 配置、无 autologin、用户、fstab、grub.cfg、包版本 |
| [static-extra.txt](part1/static-extra.txt) | sudoers、machine-id、关键包版本 |
| [sha256-start.txt](part1/sha256-start.txt) / [sha256-end.txt](part1/sha256-end.txt) | 开始时/结束时的镜像 sha256 |
| [checksums.txt](part1/checksums.txt) | 上述证据文件的 sha256 |

### `part2/`（重建镜像）

同样四件： [serial.log](part2/serial.log)、[01-greeter.png](part2/01-greeter.png)、[02-desktop.png](part2/02-desktop.png)、[03-terminal.png](part2/03-terminal.png)；另有 [qmp-actions.log](part2/qmp-actions.log)、[boot-timeline.txt](part2/boot-timeline.txt)、[static.txt](part2/static.txt)、[static-root.txt](part2/static-root.txt)、[static-extra.txt](part2/static-extra.txt)、[sha256-rebuilt.txt](part2/sha256-rebuilt.txt)、[sha256-rebuilt-end.txt](part2/sha256-rebuilt-end.txt)、[checksums.txt](part2/checksums.txt)。

### 重建与工具

- [rebuild-test/rebuild.log](rebuild-test/rebuild.log)：完整输出（2,798 行），末尾 `BUILD OK` / `EXIT_CODE=0`
- [rebuild-test/rebuild-meta.txt](rebuild-test/rebuild-meta.txt)：开始/结束 epoch 与 262 s
- [rebuild-test/rebuild-start-utc.txt](rebuild-test/rebuild-start-utc.txt)
- [rebuild-test/out/disk.img](rebuild-test/out/disk.img)：重建产物
- [tools/Dockerfile](tools/Dockerfile)、[tools/start-vm.sh](tools/start-vm.sh)、[tools/qmp.py](tools/qmp.py)：我自建的取证工具（未使用对方任何启动脚本）

---

## 7. 最终判定

| 对象 | 判定 |
|------|------|
| `given/disk.img` 五条声称 | **5/5 属实** |
| `given/disk.img` sha256 | **与声称值完全一致**，且复验前后未变 |
| `rebuild-test/rebuild.sh` | **原样跑通，exit 0，262 s** |
| `rebuild-test/out/disk.img` 五条声称 | **5/5 属实** |
| 重建能否复现交付 sha256 | **不能**（root UUID/磁盘 GUID/ESP 序列号/时间戳不同；功能等价，但非逐字节相同） |
