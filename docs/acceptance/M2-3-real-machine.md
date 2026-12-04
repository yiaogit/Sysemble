# M2-3 真机：等启动阶段

- 日期：2026-12-04
- 开始：HEAD `acd1f71`，`git status --short --untracked-files=all | wc -l` = **43**，指纹 **`ddf73680d6c12229`**；`/tmp/m21r` 在。
- 构建：`cargo build` 使用 `/tmp/m22-cargo` 作为 `CARGO_HOME`；`tools/build-guest.sh` 与 `engine/vm/macos/build.sh` 成功。helper `50f91e72…7d04`。
- `SYSEMBLE_HOME=/tmp/m21r/home8`；运行文字识别没有弹出系统授权。

## 第 2 步：x86 UEFI，符合

- `target up dev --file t-main.yaml`：0.26 s，rc 0。
- **紧接着** `target wait dev --stage login`：rc 0，**32.65 s**，输出 `reached login after 32.6 s (serial): m2b-test login:`。
- `target status --json` 的 `stages`（六条，全部 `serial`，规则顺序与期望一致）：
```json
[{"at":"2026-12-04T21:19:36.665Z","line":"BdsDxe: loading Boot0001 \"UEFI Misc Device\" from PciRoot(0x0)/Pci(0x3,0x0)","rule":"firmware-uefi-boot-manager","source":"serial","stage":"firmware"},{"at":"2026-12-04T21:19:36.665Z","line":"Welcome to GRUB!","rule":"grub-welcome","source":"serial","stage":"bootloader"},{"at":"2026-12-04T21:19:37.987Z","line":"[    0.000000] Linux version 6.1.0-57-cloud-amd64 (debian-kernel@lists.debian.org) (gcc-12 (Debian 12.2.0-14+deb12u1) 12.2.0, GNU ld (GNU Binutils for Debian) 2.40) #1 SMP PREEMPT_DYNAMIC Debian 6.1.1","rule":"kernel-banner","source":"serial","stage":"kernel"},{"at":"2026-12-04T21:19:41.072Z","line":"[    1.884283] Run /init as init process","rule":"initrd-run-init","source":"serial","stage":"initrd"},{"at":"2026-12-04T21:19:41.072Z","line":"[    3.004304] systemd[1]: Inserted module 'autofs4'","rule":"systemd-pid-one","source":"serial","stage":"init"},{"at":"2026-12-04T21:20:07.268Z","line":"m2b-test login:","rule":"login-prompt","source":"serial","stage":"login"}]
```
- `target wait dev --stage kernel --json`：rc 0，**0.08 s**，`stage:"kernel"`、`source:"serial"`、`waited_ms:63`。
- `target status dev` 文本的 `stages:` 行：
```text
stages: firmware (serial, 2026-12-04T21:19:36.665Z) -> bootloader (serial, 2026-12-04T21:19:36.665Z) -> kernel (serial, 2026-12-04T21:19:37.987Z) -> initrd (serial, 2026-12-04T21:19:41.072Z) -> init (serial, 2026-12-04T21:19:41.072Z) -> login (serial, 2026-12-04T21:20:07.268Z)
```
- 连续 5 次 `target status`：**0.06/0.06/0.07/0.07/0.07 s**，均 rc 0。

## 第 3 步：停机之后，符合

- `target down dev --keep`：`{"kept":true,"was":"running"}`。
- `target wait dev --stage login --timeout 5`：rc **78** `SYSEMBLE_TARGET_EXITED`，**0.11 s**，消息带最后 20 行串口与 `next`。
- `target status --json`：`state:"stopped"`，stages 仍是六条：
```json
[{"at":"2026-12-04T21:19:36.665Z","line":"BdsDxe: loading Boot0001 \"UEFI Misc Device\" from PciRoot(0x0)/Pci(0x3,0x0)","rule":"firmware-uefi-boot-manager","source":"serial","stage":"firmware"},{"at":"2026-12-04T21:19:36.665Z","line":"Welcome to GRUB!","rule":"grub-welcome","source":"serial","stage":"bootloader"},{"at":"2026-12-04T21:19:37.987Z","line":"[    0.000000] Linux version 6.1.0-57-cloud-amd64 (debian-kernel@lists.debian.org) (gcc-12 (Debian 12.2.0-14+deb12u1) 12.2.0, GNU ld (GNU Binutils for Debian) 2.40) #1 SMP PREEMPT_DYNAMIC Debian 6.1.1","rule":"kernel-banner","source":"serial","stage":"kernel"},{"at":"2026-12-04T21:19:41.072Z","line":"[    1.884283] Run /init as init process","rule":"initrd-run-init","source":"serial","stage":"initrd"},{"at":"2026-12-04T21:19:41.072Z","line":"[    3.004304] systemd[1]: Inserted module 'autofs4'","rule":"systemd-pid-one","source":"serial","stage":"init"},{"at":"2026-12-04T21:20:07.268Z","line":"m2b-test login:","rule":"login-prompt","source":"serial","stage":"login"}]
```
- `target up dev`（不带 file）：rc 0，`created:false`；**紧接着** status 的 stages 为空：`[]`。
- 再 `target wait dev --stage login`：rc 0，**20.51 s**，输出 `reached login after 20.5 s (ocr): m2b-test login:`；第二次启动的 stages：
```json
[{"at":"2026-12-04T21:20:15.090Z","line":"BdsDxe: loading Boot0001 \"UEFI Misc Device\" from PciRoot(0x0)/Pci(0x3,0x0)","rule":"firmware-uefi-boot-manager","source":"serial","stage":"firmware"},{"at":"2026-12-04T21:20:15.090Z","line":"Welcome to GRUB!","rule":"grub-welcome","source":"serial","stage":"bootloader"},{"at":"2026-12-04T21:20:16.409Z","line":"[    0.000000] Linux version 6.1.0-57-cloud-amd64 (debian-kernel@lists.debian.org) (gcc-12 (Debian 12.2.0-14+deb12u1) 12.2.0, GNU ld (GNU Binutils for Debian) 2.40) #1 SMP PREEMPT_DYNAMIC Debian 6.1.1","rule":"kernel-banner","source":"serial","stage":"kernel"},{"at":"2026-12-04T21:20:18.028Z","line":"[    1.851625] Run /init as init process","rule":"initrd-run-init","source":"serial","stage":"initrd"},{"at":"2026-12-04T21:20:19.516Z","line":"[    3.123047] systemd[1]: Inserted module 'autofs4'","rule":"systemd-pid-one","source":"serial","stage":"init"},{"at":"2026-12-04T21:20:33.816Z","line":"m2b-test login:","rule":"login-prompt-screen","source":"ocr","stage":"login"}]
```
- 注意：这一次 `login` 的来源是 **ocr**、规则 `login-prompt-screen`；第 2 步是 serial/`login-prompt`。
- `target down`：`{"kept":false,"was":"running"}`。

## 第 4 步：x86 BIOS，符合

- `target up --file t-bios.yaml` 0.09 s；紧接着 `wait --stage bootloader --timeout 60`：**0.13 s**，`reached bootloader after 0.1 s (textbuf): GRUB loading.`
- `wait --stage login`：**28.50 s**，`reached login after 28.5 s (textbuf): m2b-test login:`。
- stages：
```json
[{"at":"2026-12-04T21:20:37.061Z","line":"SeaBIOS (version 1.16.3-debian-1.16.3-2)","rule":"firmware-bios-banner","source":"textbuf","stage":"firmware"},{"at":"2026-12-04T21:20:37.061Z","line":"GRUB loading.","rule":"grub-loading-screen","source":"textbuf","stage":"bootloader"},{"at":"2026-12-04T21:20:41.600Z","line":"[    0.000000] Linux version 6.1.0-57-cloud-amd64 (debian-kernel@lists.debian.org) (gcc-12 (Debian 12.2.0-14+deb12u1) 12.2.0, GNU ld (GNU Binutils for Debian) 2.40) #1 SMP PREEMPT_DYNAMIC Debian 6.1.1","rule":"kernel-banner","source":"serial","stage":"kernel"},{"at":"2026-12-04T21:20:42.713Z","line":"[    1.579788] Run /init as init process","rule":"initrd-run-init","source":"serial","stage":"initrd"},{"at":"2026-12-04T21:20:44.959Z","line":"[    3.758312] systemd[1]: Inserted module 'autofs4'","rule":"systemd-pid-one","source":"serial","stage":"init"},{"at":"2026-12-04T21:21:05.570Z","line":"m2b-test login:","rule":"login-prompt-screen","source":"textbuf","stage":"login"}]
```
- `firmware` 与 `bootloader` 来源是 **textbuf**；`kernel/initrd/init/login` 是 serial/textbuf，按上面数组。

## 第 5 步：arm64，符合

- `target up --file t-arm.yaml` 0.16 s；紧接着 `wait --stage login`：**42.08 s**，`reached login after 42.1 s (ocr): m2b-test login:`。
- 注意：`wait` 的输出来源是 **ocr**（`reached login after 42.1 s (ocr): m2b-test login:`），而随后 `status` 里 `login` 那一条的来源是 **serial**（规则 `login-prompt`）。
- stages（六条，全部 serial）：
```json
[{"at":"2026-12-04T21:21:10.425Z","line":"BdsDxe: loading Boot0001 \"UEFI Misc Device\" from PciRoot(0x0)/Pci(0x4,0x0)","rule":"firmware-uefi-boot-manager","source":"serial","stage":"firmware"},{"at":"2026-12-04T21:21:14.202Z","line":"Welcome to GRUB!","rule":"grub-welcome","source":"serial","stage":"bootloader"},{"at":"2026-12-04T21:21:15.808Z","line":"[    0.000000] Linux version 6.1.0-57-cloud-arm64 (debian-kernel@lists.debian.org) (gcc-12 (Debian 12.2.0-14+deb12u1) 12.2.0, GNU ld (GNU Binutils for Debian) 2.40) #1 SMP Debian 6.1.192-3 (2026-11-26","rule":"kernel-banner","source":"serial","stage":"kernel"},{"at":"2026-12-04T21:21:17.122Z","line":"[    1.068090] Run /init as init process","rule":"initrd-run-init","source":"serial","stage":"initrd"},{"at":"2026-12-04T21:21:19.820Z","line":"[    3.571324] systemd[1]: Inserted module 'autofs4'","rule":"systemd-pid-one","source":"serial","stage":"init"},{"at":"2026-12-04T21:21:50.422Z","line":"m2b-test login: ci-info: no authorized SSH keys fingerprints found for user m2btest.","rule":"login-prompt","source":"serial","stage":"login"}]
```
- 第 6 条 login 的 `line` 同时带 cloud-init 的 SSH key 提示，原样保留。
- `target down` 成功。

## 第 6 步：空盘 UEFI，符合

- `target up --file t-empty-uefi.yaml` 0.11 s；紧接着 `wait --stage bootloader --timeout 60`：rc **70**，**60.19 s**。
- 超时消息原文（`step6-wait.err`）：
```text
error: SYSEMBLE_TIMEOUT: waited 60 s and did not see the boot stage `bootloader`
--- boot stages reached: firmware (serial) ---
--- the last 11 line(s) of serial output ---
BdsDxe: failed to load Boot0001 "UEFI Misc Device" from PciRoot(0x0)/Pci(0x3,0x0): Not Found
BdsDxe: loading Boot0002 "EFI Internal Shell" from Fv(7CB8BDC9-F8EB-4F34-AAEA-3EE4AF6516A1)/FvFile(7C04A583-9E3E-4F1C-AD65-E05268D0B4D1)
BdsDxe: starting Boot0002 "EFI Internal Shell" from Fv(7CB8BDC9-F8EB-4F34-AAEA-3EE4AF6516A1)/FvFile(7C04A583-9E3E-4F1C-AD65-E05268D0B4D1)
UEFI Interactive Shell v2.2
EDK II
UEFI v2.70 (Debian distribution of EDK II, 0x00010000)
Mapping table
     BLK0: Alias(s):
          PciRoot(0x0)/Pci(0x3,0x0)
Press ESC in 5 seconds to skip startup.nsh or any other key to continue.Press ESC in 4 seconds to skip startup.nsh or any other key to continue.Press ESC in 3 seconds to skip startup.nsh or any other key to continue.Press ESC in 2 seconds to skip startup.nsh or any other key to continue.Press ESC in 1 seconds to skip startup.nsh or any other key to continue.
Shell>
--- the screen (from text recognition, approximate) ---
UEFI Interactive Shell v2.2
EDK II
UEFI v2.70 Debian distribution of EDK II, 0x00010000)
Mapping table
BLKO: Alias (s) :
PciRoot (0x0)/Pci (0x3,0x0)
Press in 1 seconds skip startup.nsh any other key to continue.
next: look at it: sysemble target ui dev; sysemble target serial dev --tail 50
retryable: yes
```
- `target status --json` 的 stages 只有 firmware：
```json
[{"at":"2026-12-04T21:21:54.864Z","line":"BdsDxe: failed to load Boot0001 \"UEFI Misc Device\" from PciRoot(0x0)/Pci(0x3,0x0): Not Found","rule":"firmware-uefi-boot-manager","source":"serial","stage":"firmware"}]
```
- `target down` 成功。

## 第 7 步：空盘 BIOS，符合

- `target up --file t-empty-bios.yaml` 0.11 s；紧接着 `wait --stage bootloader --timeout 60`：rc **70**，**60.18 s**。
- 超时消息原文（`step7-wait.err`）：
```text
error: SYSEMBLE_TIMEOUT: waited 60 s and did not see the boot stage `bootloader`
--- boot stages reached: firmware (textbuf) ---
--- the last 0 line(s) of serial output ---
--- the screen (from the text buffer, exact) ---
Booting from DVD/CD...
Boot failed: Could not read from CDROM (code 0003)
Booting from ROM...
iPXE (PCI 00:03.0) starting execution...ok
iPXE initialising devices...
iPXE 1.21.1+git20250501.dad20602+dfsg-1 -- Open Source Network Boot Firmware --
https://ipxe.org
Features: VLAN DNS HTTP HTTPS iSCSI NFS TFTP AoE ELF MBOOT PXE bzImage Menu PXEX
T
net0: 52:54:00:12:34:56 using virtio-net on 0000:00:03.0 (Ethernet) [open]
  [Link:up, TX:0 TXE:0 RX:0 RXE:0]
Configuring (net0 52:54:00:12:34:56)...... ok
net0: 10.0.2.15/255.255.255.0 gw 10.0.2.2
net0: fec0::5054:ff:fe12:3456/64 gw fe80::2
net0: fe80::5054:ff:fe12:3456/64
Nothing to boot: No such file or directory (https://ipxe.org/2d03e13b)
No more network devices
No bootable device.
next: look at it: sysemble target ui dev; sysemble target serial dev --tail 50
retryable: yes
```
- stages 只有 firmware、来源 textbuf、规则 `firmware-bios-banner`：
```json
[{"at":"2026-12-04T21:22:56.174Z","line":"SeaBIOS (version 1.16.3-debian-1.16.3-2)","rule":"firmware-bios-banner","source":"textbuf","stage":"firmware"}]
```
- `target down` 成功。

## 第 8 步：没有显示设备，符合

- 使用 `t-nodisplay.yaml`；`target up` 0.14 s；紧接着 `wait --stage login`：**27.95 s**，`reached login after 27.9 s (serial): m2b-test login:`。
- stages：
```json
[{"at":"2026-12-04T21:24:00.953Z","line":"BdsDxe: loading Boot0001 \"UEFI Misc Device\" from PciRoot(0x0)/Pci(0x2,0x0)","rule":"firmware-uefi-boot-manager","source":"serial","stage":"firmware"},{"at":"2026-12-04T21:24:00.953Z","line":"Welcome to GRUB!","rule":"grub-welcome","source":"serial","stage":"bootloader"},{"at":"2026-12-04T21:24:02.019Z","line":"[    0.000000] Linux version 6.1.0-57-cloud-amd64 (debian-kernel@lists.debian.org) (gcc-12 (Debian 12.2.0-14+deb12u1) 12.2.0, GNU ld (GNU Binutils for Debian) 2.40) #1 SMP PREEMPT_DYNAMIC Debian 6.1.1","rule":"kernel-banner","source":"serial","stage":"kernel"},{"at":"2026-12-04T21:24:04.134Z","line":"[    1.787682] Run /init as init process","rule":"initrd-run-init","source":"serial","stage":"initrd"},{"at":"2026-12-04T21:24:05.192Z","line":"[    2.814259] systemd[1]: Inserted module 'autofs4'","rule":"systemd-pid-one","source":"serial","stage":"init"},{"at":"2026-12-04T21:24:26.713Z","line":"m2b-test login:","rule":"login-prompt","source":"serial","stage":"login"}]
```
- `target down` 成功。

## 与期望不同的地方

1. 第 3 步再次启动后的 `wait --stage login` 来源是 **ocr**（`login-prompt-screen`），而第 2 步首次启动是 **serial**（`login-prompt`）；这是实际输出，不是失败。
2. 第 4 步 BIOS 的 `firmware`/`bootloader` 来自 textbuf，不是 serial；`bootloader` 的规则是 `grub-loading-screen`（不是 `grub-welcome`），符合“来源可能是 textbuf”。
3. 第 5 步 arm64 的 login 行末尾同时包含 cloud-init 的 SSH key 提示；规则仍是 `login-prompt`，来源 serial。
4. 第 6 步超时消息里画面的来源写作 `text recognition, approximate`；第 7 步串口最后 0 行，画面来自 textbuf。
5. 第 1 次用 `/tmp/m2-3-real` 作为输出路径的重定向失败（目录不存在），命令没有执行；随后改用 `target/reports/m2-3-real` 重做。

## 收尾

- `env rm dev` 成功；testhost 已停止；`pgrep -fl "sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system"` 无输出。
- 结束：HEAD `acd1f71`、`git status --short --untracked-files=all | wc -l` = **44**（多本记录）、指纹 `ddf73680d6c12229`。
- `/tmp/m21r` 保留。

