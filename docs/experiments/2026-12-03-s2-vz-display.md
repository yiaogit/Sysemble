# S2：宿主平级虚拟机的画面与输入

- 日期：2026-12-03
- 结论：**有条件可行**。程序在终端里运行，保持一个**从未上屏的隐藏窗口**和层支持的 `VZVirtualMachineView`，就能直接读它的 IOSurface 取帧，并通过该 view 注入键盘；不需要屏幕录制或辅助功能授权。条件见 §8。
- 证据目录：[`engine/vm/spikes/s2-vz-display/`](../../engine/vm/spikes/s2-vz-display/)
- 基础镜像：`engine/vm/image/build` 的 `disk.img` 的 `/tmp` APFS 克隆；基础镜像未写。
- 运行时：临时 `/tmp`；结束时没有本轮程序、虚拟机或 helper 残留。

## 0. 越界说明（如实记录）

第一轮探索中有**两次运行越界**，均调用了 `orderFrontRegardless()` 和 `makeKey()`，把窗口加进窗口服务器，违反了“只在进程内、从不上屏”的边界。它们**不是**本记录的有效证据：

| 运行 | 起止（日志） | 时长 | 窗口状态（程序侧） | 调用 |
|---|---|---:|---|---|
| `logs/attempts/layerRender.log` | 2026-12-03T13:19:05Z–13:19:25Z | 20 s | frame `(-20000, -20000, 1024, 768)`，alpha `0.0`，`windowVisible=true`，`appActive=false`，`keyWindow=false`，`onActiveSpace=true`；`windowMode=offscreen` | `setFrameOrigin(-20000,-20000)`、`alphaValue=0`、`orderFrontRegardless()`、`makeKey()` |
| `logs/coexist-spike.log` | 2026-12-03T13:23:26Z–13:23:41Z | 15 s | 同上（`windowMode=offscreen`） | 同上 |

- `layerRender` 那次用 `CALayer.render` 取到的是全黑图；`coexist` 那次的并存证明也不能用，因为窗口已进窗口服务器。
- `logs/attempts/cacheDisplay.log`（13:15:40Z–13:17:12Z）**没有**这些调用，`windowVisible=false`；它只是全黑，不属于越界，但也不能作为成功证据。
- 有效的 hidden 证据是 `logs/capture.log`（13:23:51Z–13:24:06Z）、`logs/coexist-hidden-spike.log` 和 `logs/detached.log`；这些日志的窗口状态都是 `windowVisible=false appActive=false keyWindow=false`，且程序已删除 `--window-mode`/offscreen/key 分支。

## 1. 布置和启动方式

程序：[`main.swift`](../../engine/vm/spikes/s2-vz-display/main.swift)；构建签名：[`run.sh`](../../engine/vm/spikes/s2-vz-display/run.sh)。

- `swiftc -O -target arm64-apple-macos14.0 -framework AppKit -framework Virtualization -framework CoreImage`，再用现有的 `com.apple.security.virtualization` entitlement ad-hoc 签名。
- 虚拟设备：2 vCPU、2048 MiB、virtio-gpu scanout 1024×768、USB 键盘、USB 绝对坐标指点设备、virtio 串口。
- 内核 cmdline 在冻结行的基础上加 `console=tty0`，使 tty1 的登录提示出现在 scanout；`console=hvc0` 保留，串口日志独立。
- 进程以 `NSApplication.setActivationPolicy(.accessory)` 运行（程序读到的 rawValue=1），创建 1024×768 的 borderless `NSWindow`，设置 contentView 为 `VZVirtualMachineView`，只调用 `window.orderOut(nil)`；当前程序**没有** `orderFront*`/`makeKey*`/`activate` 调用。启动时和每次取帧前检查 `window.isVisible`、`NSApp.isActive`、`window.isKeyWindow`，任一为真就写 `POLICY violation` 并以非零退出码退出（有效证据日志中没有该行）。
- 取帧：读取 view 的 backing layer 的 IOSurface 子层，按 BGRA 原始字节用 `CGImage` 构造 PNG；没有调用 `CGWindowListCreateImage`、`ScreenCaptureKit`、Accessibility 或任何系统事件注入。

## 2. 七条问题逐条回答

### 1. 没有任何可见窗口能否取帧？

**能。** 使用隐藏窗口中的 `VZVirtualMachineView`：它的 backing layer 下有一个 IOSurface 子层；直接读取该 surface 的 1024×768 BGRA 内容并编码 PNG。程序状态：`windowVisible=false appActive=false keyWindow=false`。

证据：
- `frames/login-prompt.png`（sha256 `dab1930184337c9546a756bdc49e05bfaeaed0e118ef5ac88bdd2ab2b84093df`）
- `frames/after-username.png`（sha256 `26aff8e4de95e31cd88d2cc6fe26151ebdfb1211d61673d5d41daa9da0c99e45`）
- `logs/capture.log` 中的 `surface width=1024 height=768 ... capture source=IOSurface raw size=1024x768` 和 `windowVisible=false`
- `logs/serial.log` 是同一台 guest 的串口日志，含 `Debian GNU/Linux 13 sysemble-vm` / `sysemble-vm login:`，与帧中的 tty1 文字一致。

### 2. 取帧速度

连续取 30 帧的原始间隔（秒）：

```text
0.101413
0.101407
0.100237
0.099653
0.088877
0.113790
0.100285
0.097939
0.100271
0.097702
0.102046
0.099830
0.100238
0.100182
0.100255
0.098610
0.101331
0.100084
0.098597
0.101141
0.098020
0.100960
0.100131
0.099133
0.088429
0.099939
0.101015
0.100066
0.099901
0.100045
```

中位 **0.1001075 s**（按 `logs/intervals30.txt` 的 6 位小数计算；原始 summary 的完整精度为 0.10010749101638794），最小 0.088429，最大 0.113790。取得命令与原始输出：

```text
$ python3 -c 'import statistics; xs=[float(x) for x in open("engine/vm/spikes/s2-vz-display/logs/intervals30.txt")]; print(len(xs), statistics.median(xs), min(xs), max(xs))'
30 0.1001075 0.088429 0.11379
```

原始文件：[`logs/intervals30.txt`](../../engine/vm/spikes/s2-vz-display/logs/intervals30.txt)。

### 3. 注入键盘

**能。** 在串口出现 `login:` 后等 2 秒，通过隐藏的 `VZVirtualMachineView` 发送 `NSEvent` keyDown/keyUp（`dev` + Return，keycode 2/14/9/36）。`after-username.png` 显示 `sysemble-vm login: dev` 和 `Password:`；这与注入前的 `login-prompt.png` 对比，是 guest tty1 的回显。`logs/capture.log` 有 `injected 4 key(s)`；`logs/serial.log` 独立证明同一 guest 的登录提示出现。

### 4. 注入鼠标

**未验证/当前镜像做不到可观察验证。** 程序配置了 `VZUSBScreenCoordinatePointingDeviceConfiguration`，但基础镜像启动到纯文本 tty1，没有图形界面或鼠标目标；没有可确认的移动/点击效果。要验证鼠标需换一个带图形会话的镜像，或让 agent 在 guest 里运行能读指针位置的测试程序；本轮没有做。

### 5. 从非图形的父进程启动

**成立（终端直接运行 + 脱离终端运行）。** 终端直接运行已经成立；本轮另用 `nohup … </dev/null >detached.out 2>&1 &` + `disown` 启动，父 shell 立即退出，进程无控制终端。`logs/detached.log` 显示 `windowVisible=false appActive=false keyWindow=false`，`surface ... capture source=IOSurface`，`injected 4 key(s)`；`frame-30` 为注入后的 `login: dev / Password:` 帧。`launchctl` 没有试，理由：会向用户 launchd 注册/修改系统状态，超出本记录允许的范围。

### 6. 桌面有没有可见变化

**有效 hidden 运行的程序侧证据：没有新窗口、没有被激活的窗口、没有抢焦点。** 日志：

```text
activationPolicy=1 windowVisible=false appActive=false keyWindow=false frame=(-20000.0, -20000.0, 1024.0, 768.0) alpha=1.0
```

`accessory` 不产生程序坞图标；hidden 运行没有调用 `orderFront*`/`makeKey*`/`activate`；没有截屏或系统事件调用。**但有两个例外**：`layerRender` 与旧 `coexist` 两次运行使用了 `orderFrontRegardless` + `makeKey`（见 §0），它们不能用于本条。**这一条只有程序侧证据，仍需用户亲眼确认一次**（菜单栏/程序坞/焦点）。

### 7. 与现有助手并存

**成立（hidden 重做）。** 用现有 helper 在临时 `/tmp/s2-coexist-hidden` 启动 `--no-repo`、2 vCPU/2048 MiB 的工位；控制目录 ready（PID 69466，`ready: 2026-12-03T13:54:02Z`）。同时运行**新 hidden 程序**，它成功取帧并注入键盘（`logs/coexist-hidden-spike.log`：`windowVisible=false`、`capture source=IOSurface`、`injected 4 key(s)`）。helper 在 spike 运行期间仍存活，随后用 SIGTERM 停止。另一个早已存在的 helper（PID 69365）未触碰。证据：
- [`logs/coexist-hidden-helper.log`](../../engine/vm/spikes/s2-vz-display/logs/coexist-hidden-helper.log)
- [`logs/coexist-hidden-helper-ready.txt`](../../engine/vm/spikes/s2-vz-display/logs/coexist-hidden-helper-ready.txt)
- [`logs/coexist-hidden-spike.log`](../../engine/vm/spikes/s2-vz-display/logs/coexist-hidden-spike.log)
- 旧 `coexist-helper.log`/`coexist-spike.log` 保留在目录中，作为 §0 越界运行的证据，不再用于本条。

## 3. 取帧办法表

| 办法 | 结果 | 需要窗口上屏 | 需要授权 | 日志文件与窗口模式 |
|---|---|---|---|---|
| `NSView.cacheDisplay(in:to:)` | 得到 PNG，但全黑；不可用 | 否 | 否 | `logs/attempts/cacheDisplay.log`；hidden（`windowVisible=false`） |
| 对 backing `CALayer` 调用 `render(in:)` | 全黑；不可用 | 否 | 否 | `logs/attempts/layerRender.log`；**offscreen（越界）**，见 §0 |
| **读取 view 子层 IOSurface 原始 BGRA** | **成功，1024×768 PNG** | **否（hidden，`isVisible=false`）** | **否** | `logs/capture.log`（hidden）、`logs/coexist-hidden-spike.log`（hidden）、`logs/detached.log`（hidden） |
| `CGWindowListCreateImage` / 窗口列表截屏 | 未尝试；需要屏幕录制授权 | 是 | 是（屏幕录制） | — |
| ScreenCaptureKit | 未尝试；需要屏幕录制授权 | 是 | 是（屏幕录制） | — |
| Accessibility/CGEvent 系统级注入 | 未尝试；需要辅助功能/输入监控授权 | 是（或系统事件） | 是 | — |
| 把 `VZVirtualMachineView` 放进真正上屏的可见窗口 | 未尝试；按边界不允许 | 是 | 否（但违反桌面无变化） | — |

失败尝试的证据在 `logs/attempts/`（两张全黑 PNG 与对应日志）；本表明确区分“成功”“未尝试/需要授权”“需要可见窗口”。

## 4. 键盘/鼠标细节

- 键盘：`VZUSBKeyboardConfiguration`，view 的 `keyDown`/`keyUp` 直接转发；`view.acceptsFirstResponder=true`，即使窗口不可见也可工作。
- 鼠标：`VZUSBScreenCoordinatePointingDeviceConfiguration` 已配置，但没有图形界面；没有伪造“已验证”。

## 5. 帧的确认

`login-prompt.png` 与 `after-username.png` 是 1024×768 PNG；串口日志同一时间有 `sysemble-vm login:`，帧内显示 `Debian GNU/Linux 13 sysemble-vm tty1`。`after-username.png` 的 `dev` 回显只能来自注入的键盘事件（串口 hvc0 上没有输入；注入日志 `injected 4 key(s)`）。没有用屏幕截图/OCR 来“证明”画面；画面来自 VM 的 virtio-gpu scanout。

## 6. 与设计的关系

按设计文档的判定：hidden 运行的第 1、3、5、6 条成立（第 6 条程序侧），帧间隔中位 0.1001 s < 1 s；新 hidden 并存和脱离终端运行也成立。鼠标仍未验证，且隐藏窗口/AppKit 是前提，因此结论仍是 **有条件可行**，不是无条件可行。条件：必须保留 hidden `VZVirtualMachineView`（只 `orderOut`，不调用 `orderFront*`/`makeKey*`/`activate`）；鼠标需图形镜像另验；第 6 条需用户目视确认。对 M2 的影响：`vz` 后端可在 M5 前再定，不放进 M2 末。

## 7. 复现

```bash
# 只读现有镜像；克隆到 /tmp；构建/临时签名/运行
bash engine/vm/spikes/s2-vz-display/run.sh /tmp/s2-repro 30 dev
```

`run.sh` 用 `cp -c` 克隆 `engine/vm/image/build/disk.img`，不写基础镜像；所有日志/帧在工作目录。默认隐藏窗口；没有截图、没有授权 API。

## 8. 条件与未做到

- 条件：必须是 AppKit 进程，保留一个 `VZVirtualMachineView` 的隐藏 `NSWindow`（不可见、不激活），并且读取 view 子层 IOSurface；不能只用没有 view 的裸 `VZVirtualMachine`（公开 API 没有 framebuffer 读取）。
- 未验证：鼠标；`launchctl` 启动；用户侧的桌面视觉变化（第 6 条）；图形镜像/图形登录。
- 没有触发任何屏幕录制/辅助功能/输入监控授权；没有使用系统事件注入；没有操作用户桌面。

## 9. 第二次返工后的收尾

改动后的程序只保留 hidden 做法；`--window-mode`、`offscreen`、`key` 分支已删除。启动时和每次取帧前检查 `window.isVisible`、`NSApp.isActive`、`window.isKeyWindow`，任一为 true 就写 `POLICY violation` 并以非零退出码退出。有效日志中该行为空。

```text
$ grep -n 'orderFront\|makeKey\|activate(' engine/vm/spikes/s2-vz-display/main.swift
（无输出；exit 1）
```

新增/更新的证据：

- `logs/coexist-hidden-spike.log`：hidden 模式，`windowVisible=false`，IOSurface 取帧，`injected 4 key(s)`；对应 helper 日志 `logs/coexist-hidden-helper.log` 与 ready 记录。
- `logs/detached.log`：`nohup … </dev/null … & disown` 的无终端运行，`windowVisible=false`，取帧与注入成功。
- 旧 `logs/coexist-spike.log`、`logs/coexist-helper.log` 与 `logs/attempts/layerRender.log` 保留，作为 §0 越界运行的证据，不再用于结论。

收尾：没有本轮 spike、`sysemble-vm` helper 或测试进程残留；临时克隆/工作目录都在 `/tmp` 并已清理。用户只需目视确认第 6 条（hidden 有效运行的那一次）。
