# 从零构建可启动到 XFCE 图形登录界面的 Debian 13 amd64 镜像

工作目录：`/Users/yiao/Documents/linux软件设计框架/experiments/baseline-a-xfce`
宿主：Apple Silicon（arm64）macOS，Docker Desktop；**全部构建与启动都在 Docker 容器里完成**，宿主上除 `open -a Docker` 外没有安装任何东西，没有 sudo，没有 git，没有向任何地方推送/上传。工作目录之外只碰过 Docker 自己的 `~/.docker`（Docker Desktop 必需）和 `/tmp` 下的一个临时脚本。

---

## 1. 结论（五条目标逐条）

| # | 目标 | 结论 | 证据 |
|---|---|---|---|
| 1 | Debian 13 (trixie)，架构 amd64/x86_64 | **达到** | `evidence/03-terminal.png` 里 `cat /etc/os-release` 显示 `PRETTY_NAME="Debian GNU/Linux 13 (trixie)"`、`VERSION_ID="13"`、`DEBIAN_VERSION_FULL=13.8`，`uname -m` 显示 `x86_64`；`evidence/serial.log` 里有 `Linux version 6.12.118+deb13-amd64`（amd64 内核）；镜像内 `dpkg --print-architecture` = `amd64` |
| 2 | GPT 分区 + EFI 系统分区，纯 UEFI 启动（不依赖传统 BIOS） | **达到** | `evidence/serial.log` 开头是 OVMF 固件输出（`BdsDxe: loading Boot0001 ...`、`BdsDxe: starting Boot0001 ...`），随后是 GRUB 和内核；没有任何 BIOS/SeaBIOS 参与（`boot.sh` 只给了 OVMF pflash，没有给 CSM/SeaBIOS）。分区表见第 6 节：p1 = 512 MiB `EF00` EFI System Partition，p2 = 5.5 GiB `8300` Linux root；ESP 内是 `\EFI\BOOT\BOOTX64.EFI`（6,115,328 字节，独立 GRUB，配置内嵌在 memdisk 里，不需要 NVRAM 启动项） |
| 3 | 装 XFCE + LightDM，开机无人值守停在图形登录界面 | **达到** | `evidence/01-greeter.png`（1280×800 的 LightDM GTK greeter，debian13 主题、用户名/密码框、Log In 按钮）；`evidence/serial.log` 里有 `Started lightdm.service` 与 `Reached target graphical.target - Graphical Interface.` |
| 4 | 普通用户 `dev` 能从登录界面登入 XFCE 并打开终端 | **达到** | `evidence/02-desktop.png`（登录后的 XFCE 桌面，右上角面板显示 `Dev User`）；`evidence/03-terminal.png`（桌面上的 xfce4-terminal，窗口标题 `Terminal - dev@debian-xfce: ~`，里面是 `cat /etc/os-release` 与 `uname -m` 的输出） |
| 5 | 镜像不超过 8 GiB | **达到** | `out/disk.img` = 6,442,450,944 字节 = 6.00 GiB（≤ 8 GiB）。可以用 `ls -l out/disk.img` 复核；实占磁盘约 1.8 GB（文件是稀疏的，inode 大小仍是 6 GiB） |

四份证据都是从**被启动的这个镜像**的显示/串口输出里取的，没有合成：

* `serial.log`：QEMU `-serial` 接出来的 ttyS0 原始字节流（另给了一份去掉 ANSI 转义的可读副本 `serial-plain.txt`，内容一致）。从 OVMF 固件 → GRUB → 内核 → systemd → lightdm → `graphical.target` → ttyS0 getty 提示符，全程在同一个文件里。
* `01/02/03-*.png`：QEMU monitor 的 `screendump` 直接抓 *模拟 VGA 帧缓冲*，PPM 原样转成 PNG（Pillow），没有做任何图像修改。

登录信息见第 7 节。

---

## 2. 时间线（Europe/Madrid，2026-12-01）

| 时间 | 阶段 | 用时 |
|---|---|---|
| 00:17 | 接到任务，检查环境（Docker 已经在跑，`docker info` 成功，磁盘 180 GiB 可用） | — |
| 00:17–00:23 | 可行性探测：拉 `debian:trixie`（arm64/amd64 两个变体）；确认 amd64 容器在 M4 上能跑（Rosetta/binfmt）；确认 `--privileged` 容器里 `mount --bind`、`losetup`、`mkfs` + `mount` 都可用；确认 trixie 里 `grub-efi-amd64-bin`/`dosfstools`/`mtools`/`gdisk` 都有；确认 `grub-mkstandalone` 能生成独立 EFI 二进制（`grub-install` 在容器里因为 `canonical path of overlay` 失败，所以不用它） | 6 min |
| 00:23–00:26 | 写 `rebuild.sh` 第一版（Dockerfile + 容器内脚本 + chroot 脚本，三个 heredoc） | 3 min |
| 00:26–00:41 | **6 次构建尝试**：前 5 次失败（见第 3 节），第 6 次 `BUILD OK`，产出第一版 `out/disk.img` | 15 min |
| 00:26–00:48 | 同时写 `boot.sh`（QEMU/OVMF + QMP 驱动 + 截图） | — |
| 00:44–00:45 | 第 1 次启动测试：镜像直接启动成功、走到 greeter、`01-greeter.png` 已抓到，但在"输入密码"这一步 QMP `send-key` 报 schema 错 | 2 min |
| 00:46–00:48 | 第 2 次启动测试：改用 HMP `sendkey`，**四份证据全部产出** | 3 min |
| 00:48–00:52 | 健壮性测试：用 *另一套* QEMU 参数（`-machine pc` + IDE 磁盘）启动同一个镜像，同样到 greeter（证明镜像不挑虚拟机配置）；同时发现"按颜色数判断图形界面"的启发式会被内核文本控制台误判，改成"纯黑像素比例"判据；把 greeter 等待条件从早期日志里的 `Queued start job for default target graphical.target` 改成精确的 `Reached target graphical.target`（并用去 ANSI 的日志匹配） | 5 min |
| 00:53:08–00:57:25 | **最终从零重建**：删掉 `out/disk.img`、删掉构建用的 Docker 镜像（`docker rmi debian-xfce-builder:local`），只留 Docker，重跑 `./rebuild.sh` | 4 min 17 s |
| 00:59–01:01:55 | **最终取证**：重跑 `./boot.sh`（Docker 里 QEMU 10.0.13 + OVMF 2025.02，TCG 软件模拟 x86_64），生成交付的四份证据 | 2 min 55 s |
| 01:02–01:03 | 只读复核交付镜像（分区表、ESP 内容、根分区 UUID、包数、内核版本）并算 sha256 | 1 min |
| 01:03–01:05 | 写 `REPORT.md`；用**另一套**虚拟机参数（`-machine pc` + IDE 磁盘）再启动一次最终交付的 `out/disk.img`，同样停在 greeter（已核对截图），确认交付的这些字节本身可启动；清理调试产物 | 2 min |
| 01:05–01:07 | 最后一遍自检：两个脚本语法检查、权限、文件清单、报告数字复核 | 2 min |

**开始：2026-12-01 00:17（CET）　结束：2026-12-01 01:07（CET）　总计约 50 分钟（上限 3 小时）。**

时间花得比预期少，主要原因是 M4 上 TCG 模拟 x86_64 的实际速度不错：客户机内核只用约 12 秒（客户机时间）就跑到 lightdm，整机从加电到 greeter 约 40 秒墙钟。

---

## 3. 每一次失败的尝试（不省略）

### 3.1 `docker build` 被沙箱挡住（00:26）
* **现象**：`docker build` 立刻失败：`ERROR: failed to build: failed to update builder last activity time: open /Users/yiao/.docker/buildx/activity/.tmp-desktop-linux...: operation not permitted`。
* **原因**：buildx 需要在 `~/.docker/buildx/activity` 写状态文件，而当前会话只允许写工作目录；另外把 `DOCKER_CONFIG` 指到工作目录后，buildx 插件根本加载不到，`docker buildx` 变成未知命令，但 `docker build` 会退回旧版构建器——而旧版构建器对 `--platform linux/amd64` 不可靠。
* **绕过**：不再用 `docker build`。改成 "跑一个 `--platform linux/amd64` 的 `debian:trixie` 容器 → 里面 `apt-get install` 装工具链 → `docker commit` 成 `debian-xfce-builder:local`"，之后所有构建都用 `docker run --platform linux/amd64`（这个参数是可靠的）。`rebuild.sh` 里同时加了 `DOCKER_CONFIG` 可写性检测和回退，干净环境下两种路径都能走。

### 3.2 `mmdebstrap --apt-options` 不存在（00:27, 00:37）
* **现象**：`mmdebstrap ... --apt-options='-y -o Acquire::Retries=5'` 打印 `Unknown option: apt-options` 后直接退出；但因为脚本里写了 `if ! mmdebstrap ...; then 走 debootstrap; fi`，**它静默地回退到了 debootstrap**，所以前几次构建"看起来"是 mmdebstrap 成功，实际一直是 debootstrap 在干活（日志里的 `I: Base system installed successfully.` 是 debootstrap 的输出）。
* **原因**：mmdebstrap 的选项名是 `--aptopt`，不是 `--apt-options`；我凭记忆写错了。
* **绕过**：干脆删掉 mmdebstrap，只用经过验证的 `debootstrap --variant=minbase`，一条代码路径。（顺带的好处：少一个不确定性。）

### 3.3 chroot 脚本路径写错（00:29）
* **现象**：`cp: cannot stat '/build/setup-chroot.sh': No such file or directory`，构建在 bootstrap 之后中断。
* **原因**：宿主工作目录在容器里挂在 `/work`，而 `/build` 是容器内部的工作目录；脚本里混用了这两个前缀。
* **绕过**：改成 `cp "$WORK/build/setup-chroot.sh"`（即 `/work/build/...`）。

### 3.4 客户机里没有 `/boot/grub` 目录（00:33）
* **现象**：`/tmp/setup-chroot.sh: line 153: /boot/grub/grub.cfg: No such file or directory`。
* **原因**：为了让内核 postinst 不要去跑 `update-grub`（chroot 里没有真实设备，`grub-probe` 会失败，可能让内核包配置失败、initrd 生不出来），我故意**没有**在客户机里装 `grub-common`；于是 `/boot/grub` 不存在，而我的脚本直接往里写 `grub.cfg`。
* **绕过**：写配置前 `mkdir -p /boot/grub`。GRUB 本体仍然只存在于 ESP 的独立 EFI 二进制里（`grub-mkstandalone` 把 `grub.cfg` 嵌进 memdisk），客户机里不需要 grub 包。

### 3.5 根文件系统根本没挂上（00:36）——最危险的一个
* **现象**：chroot 配置全部成功（386 个包、内核、initrd 都装好了），但最后 `umount /build/root` 报 `umount: /build/root: not mounted`，构建失败。
* **原因**：我 `mkfs.ext4` 了 p2 对应的 loop 设备，却**忘了 `mount`**。于是整个 rootfs 被 debootstrap/chroot 写进了容器 overlay 上的一个普通目录 `/build/root`，而磁盘镜像里的 p2 是一个空 ext4。如果当时没报错、直接把镜像拼出来交付，会得到一个**空分区、必然起不来**的镜像——而且"构建成功"的日志会骗人。
* **绕过**：`mkfs.ext4` 之后 `mount "$LOOP_ROOT" "$ROOT"`，并 `rm -rf "$ROOT/lost+found"`（debootstrap 要求目标目录为空）。同时把 `e2fsck` 移到 `umount` 之后，保证检查的是已落盘的镜像。

### 3.6 修完 3.5 之后 `rm -rf /build/root` 又失败（00:37）
* **现象**：`rm: cannot remove '/build/root': Device or resource busy`。
* **原因**：脚本开头 `rm -rf "$ROOT"`，但此时 `$ROOT` 已经是一个挂载点（debootstrap 失败回退分支里也这么干）。
* **绕过**：删掉 mmdebstrap + 回退分支（见 3.2），脚本开头 `$ROOT` 一定还没挂载，问题随之消失。

### 3.7 QEMU 10 的 QMP `send-key` 不接受字符串（00:45）
* **现象**：镜像已经启动到 greeter、`01-greeter.png` 已经抓到，但在模拟键盘输入时报 `RuntimeError: send-key: {'class': 'GenericError', 'desc': "Invalid parameter type for 'keys[0]', expected: object"}`。
* **原因**：新版 QEMU 的 `send-key` QMP 命令里 `QKeyCode` 变成了对象类型（union），传 `{"keys": ["d"]}` 不再合法。
* **绕过**：改用 HMP 通道的 `sendkey`（`human-monitor-command` + `sendkey ctrl-alt-t` / `sendkey ret` / `sendkey minus` …），语法简单、跨版本稳定。改完第一次跑就全通了。

### 3.8 "颜色数 > 400 就是图形界面"的启发式误判（00:50）
* **现象**：在做"换一套虚拟机参数也能启动"的测试时，脚本在开机 10 秒就宣布"图形界面出现了"并截图，截出来的是内核文本控制台（1280×800 的抗锯齿彩色文本 → 522 种颜色）。
* **原因**：判据太弱：文本控制台在 efifb 高分辨率下颜色数也不少。
* **绕过**：改成组合判据 `颜色数 > 300 且 纯黑像素比例 < 0.5`（greeter 是整屏渐变壁纸，纯黑占比 < 10%；文本控制台纯黑占比 > 95%）。主判据仍然是串口日志里的 systemd 消息，这个只是兜底。

### 3.9 greeter 等待条件匹配到了太早的一行日志（00:52）
* **现象**：复查日志发现 `systemd[1]: Queued start job for default target graphical.target.` 这行在 8.9 秒就出现了，而 `boot.sh` 匹配的是子串 `graphical.target`，所以"graphical target reached after 20s"其实是匹配到了这一行（不是真的到了图形界面）。虽然那次截图因为后面还等了 35 秒而恰好是真实的 greeter，但这是运气，不是正确性。
* **原因**：匹配串太短，而且日志里有 ANSI 颜色转义把 `Reached target <esc>graphical.target<esc>` 拆开了。
* **绕过**：匹配前先剥掉 ANSI 转义，然后精确匹配 `reached target graphical.target` 或 `started lightdm.service`。最终取证那一轮就是按新逻辑跑的。

### 3.10 一些小问题（不影响结果，记录一下）
* 在纯 `debian:trixie` 容器里做手工检查时 `mkfs.vfat`/`mdir`/`sgdisk` 不存在——只是我临时检查用的容器没装工具，后来统一用 `debian-xfce-builder:local` 做检查。
* `mtools` 往 ESP 写文件时会打印 `Could not get geometry of device (Inappropriate ioctl for device)`，这是对 loop 设备取几何参数的无害告警，写入本身正确（已用 `mdir` 复核）。
* `update-initramfs` 时报 `W: No zstd in /usr/bin:/sbin:/bin, using gzip`：客户机里没装 `zstd`，initrd 用 gzip 压缩，完全可用。
* `sgdisk` 对 p2 提示 "Partition 2 doesn't end on a 2048-sector boundary"：我故意让 p2 的结尾给备份 GPT 留 34 个扇区，避免备份 GPT 和分区重叠，这个告警可以忽略（`sgdisk --verify` 通过）。

---

## 4. 我自己不确定 / 没有验证的地方

1. **只在 QEMU + OVMF 下验证过，没有真机、没有其它固件。** 具体是 QEMU 10.0.13（Debian 包 `1:10.0.13+ds-0+deb13u1`）+ OVMF 2025.02（`OVMF_CODE_4M.fd`/`OVMF_VARS_4M.fd`）。我另外用 `-machine pc` + IDE 磁盘（i440fx + ata_piix）也启动到了 greeter，说明镜像不绑定 virtio/q35；但没有在真实 UEFI 主板、VMware、Hyper-V、Proxmox 上试过。
2. **Secure Boot 不能用。** ESP 里是没有签名的 GRUB（没有 shim），开了 Secure Boot 的固件会拒绝它。复验时请**关闭 Secure Boot**。
3. **性能未测。** 在 M4 上用 TCG 模拟 x86_64（客户机 4 vCPU / 2 GiB），从固件到 greeter 约 40 秒墙钟；在真机上应该更快，但我没测过；也没试过 1 vCPU 或 <1.5 GiB 内存的情况（内存太少时 XFCE 可能起不来）。
4. **客户机没有网络。** `boot.sh` 用 `-nic none`，镜像里也没装 NetworkManager/dhclient，所以桌面右上角不会有网络图标，也不要去期待能上网。这是有意的取舍：让启动过程确定、不出现 DHCP 超时等待。
5. **没有音频、没有蓝牙、没有 3D 加速。** 桌面用 X11（不是 Wayland），GL 走 llvmpipe 软件渲染。截图里能看到的一切都是真的，但"日常使用体验"没验证。
6. **键盘布局是 us。** 复验时如果宿主键盘不是 us，在 greeter 里输密码要注意（密码全是小写字母和数字，一般没问题）。
7. **登录是"打字登录"，greeter 不显示用户列表。** 我设了 `greeter-hide-users=true`，所以必须自己输入用户名 `dev`（否则自动化脚本没法确定焦点在哪个控件上，人工也更可控）。用户名输入框默认有焦点。
8. **root 账号是锁定的**（`passwd -l root`，没有密码），`dev` 有免密 sudo（`/etc/sudoers.d/dev` 里 `NOPASSWD:ALL`）。所以只能用 `dev` 登录，需要 root 权限时用 `sudo`。
9. **终端是靠预置的快捷键打开的**：镜像里给 `dev` 写好了 xfconf 快捷键 `Ctrl+Alt+T` 和 `Super+Return` → `xfce4-terminal`，桌面上也有一个 "Xfce Terminal" 图标。`03-terminal.png` 里的终端就是这样打开的（不是开机自动启动的）。如果你用自己的方式打开终端，`cat /etc/os-release` / `uname -m` 的输出会一样。
10. **时间显示是 UTC。** 客户机 RTC 按 UTC 处理，时区 `Etc/UTC`，所以面板上的时间比马德里时间晚 1 小时（截图里 01:01 的桌面显示 00:01）。
11. **`serial.log` 是原始串口字节流**，里面有 ANSI/EFI 转义序列（`^[[0;1;39m` 之类）和 CRLF，直接 `cat` 会看到颜色码。我给了一份 `evidence/serial-plain.txt`，只是把这些转义序列删掉，文字内容完全一样，方便阅读和 `grep`。
12. **idle 行为没测**：没验证长时间挂机会不会黑屏/锁屏（没装 xscreensaver/light-locker，理论上不会），也没测登录失败 N 次后的行为。
13. **镜像没有压缩、没有做 trim/最小化**：6 GiB raw，里面实际用了约 1 GB。要求是 ≤ 8 GiB，所以没再压。

---

## 5. 交付物与复现方法

| 路径 | 说明 |
|---|---|
| `out/disk.img` | 最终 raw 镜像，6,442,450,944 字节（6.00 GiB），sha256 `275ec7759b4f319b5818e67a961dfbb2d94ec70ef068bdb6dfb5381f6c02a308` |
| `rebuild.sh` | 从零重建镜像。只要机器上有 Docker（没启动会自动 `open -a Docker`），直接 `./rebuild.sh`；本机实测 4 分 17 秒（含创建构建容器镜像），产出 `out/disk.img` |
| `boot.sh` | 启动 `out/disk.img` 并用合成按键走完 "greeter → 登录 → 打开终端 → 敲命令" 的全过程，重新生成 `evidence/` 里的四份证据；本机实测 2 分 55 秒 |
| `evidence/serial.log` | 固件→GRUB→内核→systemd→lightdm→graphical.target 的串口原始输出（737 行） |
| `evidence/serial-plain.txt` | 同上，去掉 ANSI 转义（阅读/检索用） |
| `evidence/01-greeter.png` | LightDM 登录界面，1280×800 |
| `evidence/02-desktop.png` | `dev` 登录后的 XFCE 桌面 |
| `evidence/03-terminal.png` | 桌面上的终端 + `cat /etc/os-release` + `uname -m` |
| `evidence/serial-console.log`、`evidence/qemu-stderr.log` | 原始抓取（`serial.log` 的来源）和 QEMU 自己的 stderr（0 字节＝没有报错） |
| `build/` | `rebuild.sh`/`boot.sh` 运行时生成的容器内脚本（可删，脚本会重新生成） |
| `build.log` / `boot.log` | 最后一轮"从零重建"和"取证启动"的完整输出（QEMU 完整命令行、每一步判定和截图结果），便于复核 |
| `tools/` | 我调试用的小工具（挂载镜像、换一套 QEMU 参数启动），不是交付要求的一部分 |

`rebuild.sh` / `boot.sh` 都不依赖我手工做过的任何一步：它们自己起 Docker、自己装工具、自己 debootstrap、自己分区格式化、自己装 GRUB、自己启动取证。构建用的 Docker 镜像如果不存在会自动创建（我最后一轮就是先 `docker rmi debian-xfce-builder:local` 再跑的）。

复验者可以这样自己启动（Docker 容器里）：

```
cp --sparse=always disk.img /tmp/disk.img
cp /usr/share/OVMF/OVMF_VARS_4M.fd /tmp/vars.fd
qemu-system-x86_64 -machine q35 -accel tcg,thread=multi -cpu max -smp 4 -m 2048 \
  -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,unit=1,file=/tmp/vars.fd \
  -drive file=/tmp/disk.img,format=raw,if=virtio -vga std -nic none -boot order=c
```

（去掉 `-display none` 就会弹出 QEMU 窗口；`boot.sh` 里是用 `-display none` + `screendump` 无头抓图的。）

---

## 6. 镜像里到底有什么

* 发行版：Debian GNU/Linux 13 (trixie) 13.8，amd64，386 个包，root 文件系统占用约 1.0 GB。
* 内核：`6.12.118+deb13-amd64`，initrd 由 `initramfs-tools` 生成（`MODULES=most`，所以 virtio / ata / usb 存储都能从 initrd 起来，镜像不挑磁盘控制器）。
* 分区表（GPT，保护性 MBR 由 sgdisk 生成）：

```
Number  Start (sector)    End (sector)  Size       Code  Name
   1            2048         1050623   512.0 MiB   EF00  EFI System Partition
   2         1050624        12582877   5.5 GiB     8300  Debian root
```

* ESP（p1）：FAT32，卷标 `EFI`，只有一个文件 `\EFI\BOOT\BOOTX64.EFI`（6,115,328 字节）。这是 `grub-mkstandalone` 生成的独立 GRUB：模块和 `grub.cfg` 全部嵌在 memdisk 里，`grub.cfg` 用 `search --fs-uuid` 找根分区再 `linux`/`initrd`。**不写 NVRAM 启动项**，靠 UEFI 规范的 removable-media 路径 `\EFI\BOOT\BOOTX64.EFI` 启动，所以换固件/换机器都能起来。
* 根分区（p2）：ext4，UUID `7291595c-2e7d-4323-85a2-1e38fe4435e4`（这是最终镜像的值，`rebuild.sh` 每次重建会重新生成），`/etc/fstab` 用 UUID 挂 `/`，用 `LABEL=EFI` 挂 `/boot/efi`。
* 桌面：`lightdm 1.32.0` + `lightdm-gtk-greeter`，`xfce4 4.20.1`（xfwm4 / xfce4-panel / xfdesktop4 / thunar / xfce4-terminal / whiskermenu），X 服务是 `xserver-xorg-core 2:21.1.16`（X11）。`default.target` = `graphical.target`，`display-manager.service` → `lightdm.service`，都是 `systemctl enable` 的。
* 串口：内核命令行 `root=UUID=... ro console=tty0 console=ttyS0,115200n8 systemd.show_status=yes`，所以启动日志同时进 VGA 和 ttyS0；`serial-getty@ttyS0` 也开了。
* 用户：`dev`（uid 1000，bash，家目录 `/home/dev`），组 `sudo,audio,video,plugdev,netdev,cdrom,render,input`；root 锁定。

---

## 7. 登录信息

```
用户名：dev
密码：  devpass123
```

（`dev` 可以免密 `sudo`；`root` 没有密码，不能登录。）

---

## 8. 证据的生成方式（防"合成"质疑）

`boot.sh` 在容器里跑 `qemu-system-x86_64`，**从 `out/disk.img` 复制一份到容器的 /tmp 再启动**（不污染交付的镜像），然后：

1. 通过 QMP 连上 QEMU；
2. 轮询 `serial.log`，直到出现 `Reached target graphical.target`（或 `Started lightdm.service`），再等 35 秒让 greeter 画完；
3. `screendump` → `01-greeter.png`；
4. 用 QMP/HMP 注入按键：`dev` ⏎ `devpass123` ⏎（每次按键间隔 0.25 s），然后轮询截图直到画面变化量超过阈值（证明真的进桌面了），再等 25 秒 → `02-desktop.png`；
5. 注入 `Ctrl+Alt+T` 打开终端，轮询截图直到出现新窗口，再依次输入 `cat /etc/os-release` ⏎、`uname -m` ⏎，等 6 秒 → `03-terminal.png`；
6. `quit` 关掉 QEMU，把 `serial-console.log` 复制成 `serial.log`，并生成去 ANSI 的 `serial-plain.txt`。

整个过程中没有任何"画图"步骤：PNG 是 PPM 的无损转换（Pillow），PPM 是 QEMU 直接从模拟显卡帧缓冲里 dump 出来的。
