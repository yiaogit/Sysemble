# Sysemble

[English](README.md) · [Español](README.es.md) · **简体中文**

**你的 agent 说做好了。Sysemble 来验。**

在你自己的电脑上，给 coding agent 用的 Linux 工作台。沙箱给 agent 一个跑代码的盒子；Sysemble 给它一张工作台：构建 Linux 系统，把它当成独立的机器启动，写到一半断电，拔掉网线，几秒倒回——最后由一台它进不去的封闭检验机下判定，并留下别人不装它也能核对的证明。

适合那些需要一整台机器（自己的内核、磁盘和网络），而不只是一个进程的开发、测试与验证。目前只支持 Linux 客体。可以在 Apple 芯片的 Mac 上运行，也可以在[有 KVM 的 x86_64 Linux 电脑](#在-linux-电脑上)上运行，后者较新，试过的范围也小。

![许可证：MIT](https://img.shields.io/badge/license-MIT-blue) ![运行在 Apple 芯片的 Mac 与 x86_64 Linux 上](https://img.shields.io/badge/runs%20on-Apple--silicon%20Macs%20%7C%20x86__64%20Linux-555) ![本地运行：不要账号，不上云](https://img.shields.io/badge/local-no%20account%2C%20no%20cloud-555) ![状态：早期项目](https://img.shields.io/badge/status-early%20project-orange)

> **早期项目。** 本页只列已经实现、并且能在仓库里找到证据的能力；计划中的内容都标明是计划。

## 为什么

coding agent 自己就能写出一套 Linux 系统、一个服务或一次数据迁移。它缺的是一个弄清结果到底行不行的地方：一台弄坏了可以倒回去的机器，一种把造出来的东西启动起来、再故意弄坏的办法，一个它说服不了的裁判，以及一份发生过什么的记录。Sysemble 在你自己的电脑上提供这些，架构留给 agent。

## agent 能做什么

| | agent 可以 | 起手命令 |
| --- | --- | --- |
| **干活** | 约 8 秒拿到一台自己的 Linux 虚拟机，仓库挂在 `/work`；执行命令和脚本，跟踪后台任务 | `sysemble env up`、`env exec`、`job wait` |
| **倒回** | 半秒内打一个检查点，约 7 秒回到它，并查看之后改了什么 | `env checkpoint`、`env restore`、`env diff` |
| **启动** | 把自己构建的磁盘镜像（x86_64 或 arm64）启动起来，跟踪启动阶段，读串口和屏幕，往里敲键，在里面执行命令，把文件拷进拷出 | `target up`、`target wait`、`target ui`、`target exec` |
| **检查** | 不启动，直接对着它造出来的盘过 29 条规则：不要口令的账户、起不来的程序、落在盘上的钥匙、不严的设置；每一个“通过”都在这块盘上考过 | `audit`、`audit --draft` |
| **弄坏** | 把最多 8 台被测机接到不通外网的网络上；给一台断电、拔网线、加延迟和丢包、让磁盘写失败、挤占内存、拨表 | `net create`、`target link`、`target fault`、检验 |
| **证明** | 写一份检验，先自测，再交给封闭检验机判定，留下事后改动查得出的证据；在多组设置上跑矩阵，或者用它对提交做二分 | `check run`、`verify`、`evidence verify`、`bisect` |
| **拿得出手** | 说明确实是这次工作带来的变化、检验本来是会不通过的；写下它声称做成了什么；导出别人可以核对的报告 | `verify compare`、`verify probe`、`claim add`、`evidence export` |
| **交给你** | 在你要求审批的地方等你批准，请你审查一个检查点，你接管时停下 | `job wait`、`review request` |

## 用来做什么

每一条都标明：是已经在这个仓库里作为场景在真机上验收过，还是能力具备、但没有作为场景专门验收。

| 用途 | 状态 |
| --- | --- |
| 检验服务端升级到一半断电、同时拔掉客户端网线时，数据迁移能不能挺过去 | 已验收（[M3](docs/acceptance/A-m3-milestone.md) 第 9 条） |
| 找出是哪个提交弄坏了系统：每个提交在工位里构建，再到封闭检验机里判定 | 已验收（[M3](docs/acceptance/A-m3-milestone.md) 第 11 条） |
| 证明一个程序在断电时保住了已经落盘的内容 | 已验收，20 次里 20 次（[M2](docs/acceptance/M2-9-acceptance.md)） |
| 观察两台机器在延迟、丢包和拔网线下的表现 | 已验收（[M3](docs/acceptance/A-m3-milestone.md) 第 3–4 条） |
| 观察软件怎么应对磁盘写错误、内存压力和跳变的时钟 | 已验收（[M3](docs/acceptance/A-m3-milestone.md) 第 5–7 条） |
| 一份检验在多组设置上各跑一遍，例如内存 × 固件 | 已验收（[M3](docs/acceptance/A-m3-milestone.md) 第 10 条） |
| 启动一份发行版云镜像，跟到登录提示，逐字读出屏幕 | 已验收（[M2](docs/acceptance/M2-9-acceptance.md)） |
| 按最小基线检查造出来的系统：登录提示、监听的端口、全局可写目录 | 已验收（[M4a](docs/acceptance/A-m4a-milestone.md) 第 9 条） |
| 试一个有风险的改动，几秒内把整台机器倒回去 | 已验收（[M1](docs/acceptance/M1.md)） |
| 请人审查一个检查点，两边的判定和最后的画面并排摆着 | 已验收（[M4a](docs/acceptance/A-m4a-milestone.md) 第 6–7 条） |
| 把 arm64 云镜像作为工位旁边的一台虚拟机启动，经 SSH 在里面干活 | 在一台 Mac、一份 Debian 镜像上验收过（[MP](docs/plan/MP-contract.md)） |
| 分清一台机器是因为 agent 的改动才满足要求，还是本来就满足 | 在一台 Mac 上验收过（[记录](docs/acceptance/MC-real-machine.md)，R760–R771） |
| 按六条安全要求检查加固过的服务器，每份检验都先证明自己查得出种下的缺陷 | 在一台 Mac、一份 Debian 镜像上验收过（[记录](docs/acceptance/MC-real-machine.md)，R790–R799 与 R840–R846） |
| 不联网工作，并且凭导出的证据把判定再跑一次 | 在一台 Mac 上验收过，用的是另一个家目录，不是另一台电脑（[记录](docs/acceptance/MC-real-machine.md)，R800–R809） |
| 不启动，直接看一个正在造的系统的盘：账户、权限、钥匙、开机自己会起什么、各种设置、内核怎样编译 | 在一台 Mac（[记录](docs/acceptance/AU-real-machine.md)）和一台 Linux 电脑（[记录](docs/acceptance/AU-linux-machine.md)）上验收；看过 14 个系统的镜像：8 个是写规则时用的，另外 6 个写完才打开，第一次看，29 条规则里只有 7 到 27 条给得出考过的答案。这几次看出来的都改了，另拿 4 个系统练习过；改完以后没有再看过没见过的系统，[原定的试验](docs/plan/generality-test.md)还没有做 |
| 在一台用完就扔的干净 Linux 机器里构建项目、跑测试 | 能力具备，未作为场景验收 |
| 启动和调试 agent 自己造的内核、init 系统、引导器或安装器 | 能力具备，未作为场景验收 |
| 在一台新机器上复现一份缺陷报告，交出发生了什么的证据 | 能力具备，未作为场景验收 |

## 接上你的 agent

agent 通过 `sysemble` 命令使用 Sysemble，会发给运行时的命令都接受 `--json`，`validate`、`plan`、`version`、`skill`、`config`、`doctor` 也接受；`stages`、`help` 不输出 JSON。命令行默认用英文；`sysemble config set language zh`（或 `--lang zh`、`SYSEMBLE_LANG=zh`）把指南、帮助和提示换成中文，命令、字段和错误码不变。`sysemble skill` 打印一份与已装版本相符的指南：什么情况下用哪些命令、怎么省着调用，以及每个方法的参数、结果和错误码。

桌面 App 会把 `sysemble` 链接到 `~/.local/bin`，并给它能找到设置目录的 agent 装上入口技能（[skills/sysemble/SKILL.md](skills/sysemble/SKILL.md)）。别的 agent，把下面几行加进它的说明里：

```text
需要一整台 Linux 机器、而不只是一个进程的活（构建或启动一套系统，在断电、
网络故障或磁盘错误下测试它，回退，或者给出带证据的结论），用 Sysemble。
一个任务里第一次用 Sysemble 之前，先运行 `sysemble skill`，按它的输出做。
```

## 下载

[0.1.0 版](https://github.com/yiaogit/Sysemble/releases/tag/v0.1.0)是第一个可以下载的版本。工位镜像、运行时、命令行，还有负责判定和看盘的机器都在里面，之后不用再构建或下载什么。

- **Apple 芯片的 Mac，macOS 14 或更新。** 解开 `Sysemble-0.1.0-macos-arm64.zip`，把 `Sysemble.app` 放进“应用程序”再打开。它没有经过 Apple 公证，所以第一次会被 macOS 拦下；到“系统设置 → 隐私与安全性”里点“仍要打开”。它只在构建它的那一台 Mac 上用过，还没有在第二台上试过。
- **有 KVM 的 x86_64 Linux 电脑。** Debian 13 和 Ubuntu 26.04 用 `sudo apt install ./sysemble_0.1.0_amd64.deb`，Arch 用 `sudo pacman -U sysemble-0.1.0-1-x86_64.pkg.tar.zst`。要什么、试过哪些，写在[下面](#在-linux-电脑上)。

同一页的 `SHA256SUMS` 是已经放上去的文件的摘要。这些包都没有签名。

## 从源代码试一试

需要 Rust 工具链，以及 `jq` 或 `python3` 之一。下面的本地流程到试运行为止；真正的构建与启动检查在 CI 上执行。

```bash
cargo test --workspace
cargo run -q -p sysemble-cli -- validate examples/debian-kde-dev.yaml
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/sysemble-plan.json
bash builders/debian/build.sh --plan /tmp/sysemble-plan.json --out /tmp/sysemble-out --dry-run
```

要在 Apple 芯片的 Mac 上启动一台工位，照着 [examples/env-basic](examples/env-basic/README.md) 做。

## 在 Linux 电脑上

Sysemble 也能在有 KVM 的 x86_64 Linux 电脑上运行。这一边比 Mac 那边新，试过的范围也小得多，所以这一节写清楚哪些试过、哪些没有。没有给 arm64 Linux 电脑的版本，没有 KVM 也不能用。

**需要什么。** 你的用户能打开 `/dev/kvm`，QEMU，1.13 或更新的 `virtiofsd`，`passt`，OVMF 固件，OpenSSH；这些程序都写在安装包的依赖里。`.deb` 适用于 Debian 13 起和 Ubuntu 26.04 起；Ubuntu 24.04 自带的 `virtiofsd` 太旧。文件系统能共享块（比如 btrfs）时，检查点又快又小；在 ext4 上，每个检查点都要把盘里已有的内容整份复制一遍。

**怎样装。** 安装包从[发布页](https://github.com/yiaogit/Sysemble/releases/tag/v0.1.0)下载。要自己做，需要 Rust 工具链、Docker（或带 `docker` 命令的 podman）、`zstd`，以及 GTK 3、WebKitGTK 4.1、librsvg 和 OpenSSL 的开发文件：

```bash
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
cargo fetch --locked
bash tools/build-guest.sh --arch x86_64
bash engine/vm/image/build-image.sh
bash engine/vm/bundle/build-bundle.sh
bash engine/vm/checker/build-checker.sh
bash engine/vm/reader/build-reader.sh
bash engine/vm/bundle/package-linux.sh --build --out target/linux/tree
bash engine/vm/bundle/pack-linux.sh arch target/linux/tree target/linux
sudo pacman -U target/linux/sysemble-*.pkg.tar.zst
```

在 Debian 和 Ubuntu 上，把 `arch` 换成 `deb`，用 `sudo apt install ./target/linux/sysemble_*_amd64.deb` 安装。然后从菜单里打开 Sysemble，或者运行 `sysemble env up`，它会在后台启动 App。第一次启动会把工位镜像解开（这里用了 15 秒）。缺了什么，`sysemble doctor` 会说。包里还有 `sysemble-verify`，它核对导出的证据，[可以单独拿来用](crates/sysemble-verify/README.md)（英文）。CI 在每次推送时都会做这两种包，里面不带工位镜像；镜像是在下表那台笔记本电脑上造的。整串命令还没有在一台新装的电脑上从头到尾跑过。

**试过什么。**

| 系统 | 做了什么 |
| --- | --- |
| CachyOS（Arch 的衍生版），笔记本电脑，btrfs，Wayland 上的 Hyprland 桌面 | 真机套件的默认整套：280 项通过，0 项失败，22 项跳过（[记录](docs/acceptance/LX-real-machine.md)）。安装包装上以后在桌面上用过：窗口、终端、机器自己的窗口、通知、口令对话框（[记录](docs/experiments/2026-12-26-lx25-installed-on-a-desktop.md)） |
| Debian 13 与 Arch，干净的容器 | 包装得上，App 在虚拟屏幕上启动，卸载后什么也没留下；没有启动工位（CI，每次推送） |
| Debian 13、Ubuntu 26.04 与 Arch，那台笔记本上的干净容器 | 0.1.0 的安装包：装上，起一台工位，在里面造一块盘再看这块盘，做一次封闭判定，然后全部卸掉，包里的文件一个不剩（[记录](docs/experiments/2027-01-02-lx26-release-packages.md)） |
| Ubuntu 26.04，干净的最小系统 | 和 CI 那一行一样，做过一次（[记录](docs/experiments/2026-12-26-lx23-app-from-its-tree.md)） |
| Ubuntu 24.04，在虚拟机里，ext4 | 把 `virtiofsd` 换成 1.13 之后能用；检查点用了 1.4 秒，超过套件规定的 0.5 秒（[记录](docs/experiments/2026-12-25-lx17-ubuntu.md)） |
| 没有试过 | 直接装在电脑上的其他发行版，用 SELinux 的发行版（如 Fedora），GNOME 与 KDE 桌面，两块屏幕，在机器的窗口里用输入法 |

**Mac 有、Linux 没有的。**

- **凭据。** 不能登记，所以也不能挂到工位上。登录以后，Linux 桌面上通常存放秘密的地方会把它们直接交给你的任何一个程序，不会问你，agent 也在其中。
- **挂起与继续。** 不能存下机器的内存；只能停下机器，再从磁盘启动。
- **声音。** 机器没有声音。
- **读画面上的文字。** 模拟的被测机的文本控制台能逐字读准，与 Mac 上一样。图形画面可以看、可以比较，但读不出字：在平级被测机上，等待画面出现某段文字的检验会被拒绝；在模拟的被测机上，要用到这类文字的检验得不出结论。
- **工位旁边的 arm64 机器。** 平级被测机和安装盘必须是 x86_64，正如在 Mac 上必须是 arm64。给其中一边造的工位镜像，在另一边启动不了。
- **菜单栏图标。** 关掉窗口以后 App 还在运行；再打开一次 Sysemble，窗口就回来，“退出”在窗口自己的菜单里。
- **触控 ID。** 要你本人确认的决定改走 polkit，由桌面自己的对话框问你的登录口令。这要求 App 是用安装包装上的，而且桌面上有 polkit 代理；没有的话，这些决定会被拒绝。

**在那台笔记本电脑上量到的**（Core Ultra 5 135U，15 GiB，btrfs；跑一遍）：

| 起一台工位 | 短命令（中位数） | 检查点（中位数） | 恢复 | 停止 |
| --- | --- | --- | --- | --- |
| 6.2 秒 | 30 毫秒 | 0.31 秒 | 7.6 秒 | 0.9 秒 |

怎么做的见[设计 0037](docs/design/0037-linux-host.md)。

## 各部件怎么配合

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/architecture.zh.dark.svg">
  <img src="docs/assets/readme/architecture.zh.light.svg" alt="示意图：agent 调用的 sysemble 命令和你用的桌面 App 连到同一个装在 App 进程里的运行时；运行时为每台虚拟机启动一个辅助进程；工位是一台 Linux 虚拟机，agent 在里面构建系统并把它作为被测机起来；封闭检验机是 agent 进不去的机器，在里面把同样的检验再做一遍并留下证据。">
</picture>

agent 调用的 `sysemble` 命令和你用的桌面 App 连到同一个运行时，所以两边看到的是同一批工位、任务和记录。每台虚拟机由一个独立的辅助进程持有。agent 在工位里构建系统，并把它作为**被测机**起来；封闭检验机是一台 agent 进不去的机器，在里面把同样的检验再做一遍，并留下它看到的证据。

## 详细说明

*运行在 Apple 芯片的 macOS 上，使用 Virtualization.framework；也运行在 x86_64 Linux 上，使用 QEMU 与 KVM。下面的文字是按 Mac 写的，数字也是在 Mac 上量的；Linux 上没有的东西列在[在 Linux 电脑上](#在-linux-电脑上)。*

### 给 agent 的工位

工位是一台 Linux 虚拟机，agent 通过 `sysemble` 命令驱动它。

| agent 可以 | 用 |
| --- | --- |
| 启动一台工位，仓库挂载在 `/work` | `sysemble env up` |
| 执行一条命令，或按步执行一段脚本 | `sysemble env exec`、`sysemble env run` |
| 打检查点、回到某个检查点、回到最初 | `sysemble env checkpoint`、`env restore`、`env reset` |
| 查看自某个检查点以来改了什么 | `sysemble env diff` |
| 跟踪和取消后台任务 | `sysemble job status`、`job logs`、`job wait`、`job cancel` |
| 查阅除只读请求外每个请求的记录，并核对这条链有没有断 | `sysemble history`、`sysemble history verify` |
| 停止、删除、清理 | `sysemble env down`、`env rm`、`env finish`、`sysemble gc` |

在一台 Apple 芯片的 Mac 上实测（[验收记录](docs/acceptance/M1.md)）：

| 启动工位 | 短命令（中位） | 检查点（中位） | 恢复 | 停止 |
| --- | --- | --- | --- | --- |
| 约 7.8 秒 | 约 18 毫秒 | 约 0.26–0.4 秒 | 约 7 秒 | 约 0.8 秒 |

同时运行的工位数量和内存受预算限制；超出预算的请求会以 `SYSEMBLE_BUDGET_EXCEEDED` 被拒绝，不会硬塞进去。

检查点是工位磁盘的克隆（在 APFS 上是写时复制），在文件系统冻结、虚拟机短暂暂停的时候完成。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/checkpoints.zh.dark.svg">
  <img src="docs/assets/readme/checkpoints.zh.light.svg" alt="示意图：一台工位的磁盘随时间的变化，含两个检查点、一次故障和一次恢复；以及打检查点的步骤：冻结文件系统、暂停虚拟机、克隆磁盘。">
</picture>

证据：[tools/e2e/runtime_real.sh](tools/e2e/runtime_real.sh)（真机端到端套件，由推送前的钩子在 Apple 芯片机器上运行）、[crates/sysemble-runtime/tests/](crates/sysemble-runtime/tests/)、[docs/acceptance/M1.md](docs/acceptance/M1.md)。

### 把 agent 造出的系统起来

agent 在工位里把自己构建的磁盘镜像作为**被测机**起来：一台在工位里模拟的 x86_64 或 arm64 机器，由一份简短的 `target.yaml` 描述（镜像、附加的盘、内存、怎么登录）。

| agent 可以 | 用 |
| --- | --- |
| 启动、停止被测机，查看它启动到了哪一步（固件、引导器、内核、init、登录） | `sysemble target up`、`target down`、`target status`、`target wait` |
| 读串口和屏幕（读成文字，或者取画面） | `sysemble target serial`、`target ui`、`target frame` |
| 往里敲键、在里面执行命令、把文件拷进拷出 | `sysemble target input`、`target exec`、`target copy` |
| 保存被测机的盘、放回去、查看改了什么 | `sysemble target checkpoint`、`target restore`、`target diff` |

把屏幕读成文字，文本模式的中位数是 96 毫秒，图形模式是 280 毫秒（[M2 验收](docs/acceptance/M2-9-acceptance.md)）。

**平级被测机。** 定义里写 `backend: peer` 的被测机不是模拟的：辅助进程把它作为一台 arm64 虚拟机在工位旁边运行，经 EFI 引导一份裸盘镜像（比如发行版的 arm64 云镜像）。起停、查看启动进度、屏幕、串口、敲键与指点都用同样的命令。`network: ssh`（默认）时它有一块网卡，只有运行时发起的 SSH 进得去：`target exec`、`target copy` 用钥匙或口令都可以，被测机往外发的一切都到不了任何地方；`network: none` 时没有网卡。在一台 Mac 上，一份 Debian 13 云镜像在 `target up` 之后约 6 秒出现登录提示，32 MiB 进、出各用 0.4 秒（[契约与实现说明](docs/plan/MP-contract.md)）。现在也能对 `check/v1` 的检验做自测与封闭判定（[第二包契约](docs/plan/MP2-contract.md)）：判定用的平级虚拟机没有网卡；检验要进到它里面时（`copy`、`assert exec`、`assert file_sha256`）有一块，只接到另一台拿着 SSH 客户端的封闭检验机（[契约](docs/plan/MP2b-contract.md)）。

### 检验、判定与证据

**检验**是一份由若干步组成的简短 YAML：启动、等到某个启动阶段或某行文字、对命令输出／串口记录／屏幕做断言、断电。结果只有三种：通过、不通过、**没有结论**——工具查不清时就是没有结论，所以检验不会碰巧通过。

- `sysemble check run` 在工位里执行，是 agent 看得见过程的自测。
- `sysemble verify` 把同一份文件放进**封闭检验机**执行，agent 进不去：宿主自己从共享目录取出输入、记下摘要，为这一次任务起一台机器，执行各步，然后销毁它。agent 只看得到任务的状态和已完成步骤的结果。
- `verify` 的每次判定都留下一个**证据**目录——检验与被测机的定义、每个输入的摘要、每一步的结果、串口记录和屏幕画面——它的摘要写进操作记录。`sysemble evidence verify` 能发现之后对它的任何改动。（这是“能发现”，不是“能阻止”；见下面的限制。）
- `sysemble env tree` 显示这些判定各是在哪个检查点上做的。

判定的分量取决于检验写了什么。有两样东西让被削弱的检验不会悄悄通过：`--baseline minimal` 会加上不是 agent 写的检验（见下文）；agent 请你审查检查点时，对比会标出检验被改过、断言比上次少。

被测机写入过程中断电再起，之前已经落盘的写入全部还在，20 次里 20 次如此；一次判定在检验本身之外的固定开销约 23 秒（[M2 验收](docs/acceptance/M2-9-acceptance.md)）。

### 带对照的判定

一份检验通过了，如果它本来就会通过，就说明不了多少。下面四件事回答“通过”本身没有回答的问题。

- **是这次工作带来的吗？** `sysemble verify compare` 用同一份检验判动手之前和之后的状态：`caused`（因此做成）、`already_true`（本来就成立）、`regressed`（弄坏了）、`refuted`（没做成）。只对判工位自己状态的检验有效（`backend: workspace`）：把检查点的盘复制一份，在一台只有运行时进得去的封闭机器里启动。
- **检验本来会不通过吗？** `sysemble verify probe` 在封闭的副本里造一个已知的缺陷，再跑一次检验。仍然通过，就说明它看不出这个缺陷，结果会照实写明。你的工位不受影响。
- **agent 说它做了什么？** `sysemble claim add` 记下一条声明，并点名哪份检验能证明它；`claim list` 显示证据现在对每一条怎么说。
- **有人看过这份检验吗？** 你在 App 里确认一份检验的原文。确认之前，它支持的声明列为 `unconfirmed_check`；改一个字，确认就失效。

仓库里有六份**安全检验**可以直接用（[checks/baseline](checks/baseline/README.zh.md)）：断电之后的包过滤、声明过的 TCP 端口、SSH 只收密钥、特权程序、重启之后失败的服务、磁盘写满时的审计日志。每份都带着它必须看得出的缺陷。`assert probe` 从外面看，由做检验的那台机器去看；`sbom` 记录被判定的机器里装着什么。

### 从外面看一个系统的盘

`sysemble audit <盘>` 不启动系统，直接读它的盘，所以造到一半、没有包管理器的系统也能看。另起一台没有网卡的小机器，把一份副本只读挂上，逐条过 29 条规则；盘上的程序一个都不运行。

- **规则看的是内核和通用文件格式定义的东西**，不看它是哪个发行版：没有口令的账户、让启动它的人变成 root 的程序、谁都能改的文件、私钥、起不来的程序、开机就交出外壳的服务、SSH 的设置、内核怎样编译、启动时告诉它什么。`sysemble audit --rules` 列出全部规则，写着各自和哪几条公开的要求有关。
- **“通过”要在这块盘上挣来。** 先在它的副本里埋下这一类错误；没有全认出来的、没有考过的，规则不给答案。报告写明埋了什么、认出了多少。
- **说不准的就写说不准。** 每条规则是通过、不通过、不适用或没有答案，报告写明哪些地方没有看。
- **有意还是疏忽，由造系统的人说。** 说明书（`system.yaml`；`--draft` 从盘上写一份草稿，由人读过再用）写明该有哪些账户、端口、能提权的程序。没写在上面的就是问题；看过、决定接受的写在里面，要有理由。
- 检验里的 `audit` 步骤把这件事放进封闭判定，报告进证据。

它从不说一个系统是安全的，也不说它符合某个标准。这个方法能说明什么、到哪里为止，写在[设计 0039](docs/design/0039-method.md)；到今天为止有哪些证据对它不利、因此改了什么，写在[账本](docs/method/README.md)。

### 带得出去的证据

- `sysemble evidence export` 写出一份任何浏览器都能打开的报告（英文、西班牙文或中文）、原始记录、覆盖这次判定的那一段操作记录和一份摘要清单；需要时另出 JUnit 与 SARIF。`sysemble evidence sign` 在你于 App 里批准之后，用你自己的 SSH 密钥签名。
- 看的人不用装 Sysemble。`shasum` 和 `ssh-keygen` 就能核对；从本仓库构建的独立小程序 `sysemble-verify` 核对全部内容，并说出哪里对不上。
- `sysemble verify replay` 在另一处安装上，凭导出的检查点或镜像把导出的判定再跑一次，比较两次的结果。
- `sysemble config set offline true` 之后，要网络的工位会被拒绝，镜像以文件带入（`sysemble image import`）。真机检查时，整个运行时放在拒绝出站连接的 macOS 沙箱里：起了工位、做了判定、导出，又重跑了一遍。

证据：[docs/acceptance/MC-real-machine.md](docs/acceptance/MC-real-machine.md)（真机上跑了什么、第一次哪些没过、哪些没试过）、[docs/plan/MC-contract.md](docs/plan/MC-contract.md)、设计 [0032](docs/design/0032-evidence-out.md)–[0036](docs/design/0036-software-inventory.md)。

### 规模与故障

一份检验描述的可以是一个小系统，而不只是一台机器。

- **多台被测机**——一台工位或一台检验机里最多 8 台——按名字寻址，接在**具名网络**上，网络不通外网。自测时工位自己也可以接进网络。
- 对一台被测机的一块网卡施加**链路故障**：延迟、抖动、丢包，单向或双向；拔网线（被测系统看得到链路断开）与丢掉全部包（看不到）是两回事。在一台 Mac 上，100 毫秒的延迟让单向时的往返多了约 100 毫秒、双向时多了约 200 毫秒；设置这一条用了约 0.1 秒。
- 被测机磁盘的**写错误**、经气球施加的**内存压力**，以及像带电池的表一样走的**时钟**（被测机停着时可以拨）。故障没能造成时，这一步是**没有结论**，不会让检验通过。
- **端口断言**（开着或关着），以及只断其中一台的**断电**、其余几台照常运行。
- **矩阵**：一份检验在被测机设置的各种组合上各做一遍（例如内存 × 固件）；用 `verify` 时每一格是一次判定、有自己的证据（用 `check run` 时各格是自测），放不进内存预算的那一格会如实记下。
- **回归二分**：`sysemble bisect` 拿仓库里一个好的提交、一个坏的提交、一条构建命令和一份检验，沿两者之间的第一父提交逐步查找。每一步都干净地检出、在工位里构建，再到封闭检验机里判定，各有证据；结果给出第一个坏的提交，或者说明为什么给不出。
- **历史**：证据可以按工位、镜像、检验、结果、时间、任务筛选；背后的索引是派生的，丢了或坏了会从记录重建。

这一里程碑的验收场景：两台被测机，客户端不停地写，服务端在升级；服务端在数据迁移到一半时断电，同时拔掉客户端的网线；两边恢复之后，检验断言版本已是新的、每一条确认过的写入都还在。迁移正确时通过，迁移有错时不通过；在八个提交上二分，找到弄坏它的那一个。

证据：[docs/plan/M3-contract.md](docs/plan/M3-contract.md)（§N14，验收条目）、[docs/acceptance/A-m3-milestone.md](docs/acceptance/A-m3-milestone.md)、[tools/e2e/lib/m3_segment.sh](tools/e2e/lib/m3_segment.sh)（真机检查）。

### 控制权在你手里

桌面 App 托管运行时，并把需要你处理的事摆在最前面。

- **待处理**排第一：等你批准的请求、agent 请你看的检查点，然后是失败的任务、出了问题的工位、你正在控制的工位。
- **审批点。** 删除工位、起一台能上网的工位、把凭据挂到工位上、打开这台 Mac 的一个端口，这四类都可以设成先等你批准（后两类默认就要等）。请求作为一个任务等着，直到你在 App 里批准或拒绝（可以写一句说明），或者过了你设定的时限自动作废。规则只能在 App 里改；规则文件在 App 之外被改过时，能关的闸门全部重新打开，待处理里会写明。
- **审查。** agent 可以请你看一个检查点。对比页把它和你上一次确认的放在一起：中间做了什么、两边的判定、两边最后的画面，以及八条规则里哪几条命中（例如断言比上次少了、检验文件换了）。你确认或驳回；决定会出现在 `sysemble env tree` 和摘要里。
- **凭据。** 访问令牌或 SSH 私钥在 App 里登记，值存在 macOS 钥匙串里。挂到工位上之后，私钥经 SSH 代理、令牌经 git 的凭据助手提供，都不写到工位的磁盘上。凭据不经过 agent 的请求和回答，也不进工具写下的任何记录；工具交出去的文字（回答、事件、任务日志、记录、证据）里原样出现的令牌值都会被换成 `[credential:<名字>]`。这不等于 agent 拿不到：agent 在工位里有 root，凭据挂着的时候它能用私钥签任何东西，令牌被用的那一刻它也读得到。所以挂凭据默认要等你批准。
- **基线。** `sysemble verify --baseline minimal` 在 agent 自己的检验之外，再跑 App 随附的几份检验：300 秒内到登录提示、除 SSH 外没有在回环地址之外监听的端口、没有不带粘滞位的全局可写目录。每一条偏离都会列出，只有你能豁免，并且只对那一次判定有效。
- **接管**一台工位之后，agent 新发起的改动会被拒绝，直到你**交还**；已经在运行的命令会继续跑完。
- **自己上手用这台机器。** 接管之后，可以把工位或平级被测机打开在原生窗口里：键盘鼠标都送进去，画面随窗口缩放，可以全屏，菜单里有一项把你剪贴板里的文字敲进去（最多 600 个美式键盘上的字符；带换行的会先问）。交还时窗口关上（[验收记录](docs/acceptance/MV-on-screen.md)）。
- **打开一个端口。** 工位或平级被测机里的服务，可以在你这台 Mac 的 `127.0.0.1` 的一个端口上访问，别处都连不到。你在 App 里直接开；agent 用 `sysemble env forward` 请求，默认要等你批准。机器停下、你交还、运行时结束时它就关上，之后不会自己再打开（[真机记录](docs/acceptance/NW-real-machine.md)）。第一次打开时，macOS 会问准不准 App 查找本地网络上的设备：那些设备就是它自己的虚拟机。
- **挂起与继续。** 把接管了的机器连同内存一起放到一边：Mac 的内存还回来，以后同样的程序从原处接着跑。我们量的一次，工位 1.5 秒存下，2 秒恢复；连续十次都成立。只有你能在 App 里做，适用于有显示的工位和平级被测机，而且 Mac 的屏幕要解锁着。macOS 或 Sysemble 升级之后不能再继续，只能丢弃内存，从磁盘重新启动（[记录](docs/experiments/2026-12-25-s31-s37-suspend.md)）。
- **从光盘装系统。** 在 App 里指定你自己的安装盘（ISO）：一台机器从它启动，装到一块新盘上，你在窗口里装，装完成为一份镜像，被测机的定义里写 `local:<名字>` 就能用，agent 也能用。可以加盘、挂 U 盘镜像，盘可以扩容。安装机没有网卡，所以安装盘必须是完整的 arm64 安装盘；agent 看不到它，也操作不了。我们的自动检查用大约一分钟装好了 Debian 13（[记录](docs/experiments/2026-12-25-s39-install-from-disc.md)）。
- **要了才有的出网与声音。** 定义里写了 `outbound: true` 的平级被测机多一块能上网的网卡，每次启动都要问你，关掉了联网那一道审批也一样。有显示的机器可以有声音输出，没有麦克风。做封闭判定的机器两样都没有。
- **机器**：每台机器一页，有它的画面、现在归谁控制、它自己的时间线。agent 说的与封闭判定证明的，处处用不同的记号。
- **记录**把各台机器的判定与操作放在一张可以筛选的表里；点开一次判定，能看到每一步、画面和串口记录。
- 批准豁免、登记凭据、把规则改松之前，先请 macOS 验证你是这台 Mac 的主人（触控 ID 或登录密码）。
- 有新的请求、有任务失败时发系统通知；菜单栏显示有几件事等你处理，并提供接管与交还，不必打开窗口。
- 中文与英文、浅色与深色，都跟随系统。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/control.zh.dark.svg">
  <img src="docs/assets/readme/control.zh.light.svg" alt="示意图：一台工位由 agent 或由你控制，接管和交还只能在 App 里做；除只读请求外，每个请求在记录里占一行，各行用摘要串成链。">
</picture>

证据：[docs/design/0007-app-interface.md](docs/design/0007-app-interface.md)、[docs/plan/M4-contract.md](docs/plan/M4-contract.md)（Q15，验收条目）、[docs/acceptance/A-m4a-milestone.md](docs/acceptance/A-m4a-milestone.md)、[tools/e2e/lib/m4_segment.sh](tools/e2e/lib/m4_segment.sh)（真机检查）。需要亲手核对的清单在 [docs/acceptance/M1.md](docs/acceptance/M1.md) §9 和 M4a 记录的第三部分。

### 参考构建

*运行在 Linux CI 上（root、mmdebstrap、QEMU/OVMF）。*

- `sysemble validate` 与 `sysemble plan` 校验 `buildspec.yaml` 并生成确定性的计划。计划支持 Debian 与 Ubuntu 族的基础系统，其他的会明确报告不支持。
- 从规格构建 x86_64 的 Debian 磁盘镜像（GPT、ESP、GRUB、UEFI；qcow2 或 raw），在 QEMU 里启动并做断言。CI 覆盖最小系统和 XFCE 桌面。
- 构建 x86_64 的 live ISO，从光驱启动并做断言。
- 无头安装器从 live ISO 装到空白磁盘，再从磁盘启动。文本界面的安装器有冒烟测试，存在已知的超时抖动。

证据：[.github/workflows/ci.yml](.github/workflows/ci.yml)（`boot-smoke`、`desktop-smoke`、`live-smoke`、`install-smoke`、`tui-install-smoke`）、[docs/acceptance/](docs/acceptance/)（`P0*.md`）。

## 什么时候别的东西更合适

Sysemble 是一台电脑上的一整台虚拟机。有些活用它不合适：

- **代码只需要一个进程和一个文件系统**——一套测试、一个代码检查器、一个网页应用。容器或云沙箱起得更快，用的内存更少。
- **agent 应该离开你的电脑运行**，同时很多个，或者给别人用。用云沙箱：Sysemble 只在你自己的电脑上运行，工位的数量受内存预算限制。
- **你需要 macOS、Windows 或 Android 客体。** Sysemble 的客体是 Linux；通用的虚拟机管理器更合适。

Sysemble 适合夹在中间的那些活：agent 造出来的是一套系统，或者跑在系统上的东西，要回答的问题是它能不能挺过启动、崩溃和糟糕的网络——并且用你能核对的证据来回答。

## 已知限制

- **不是安全边界。** 工位是独立的虚拟机，但这不构成对恶意代码的隔离保证。仓库默认以读写方式挂载，工位里的操作可以改动它。
- **自测不留证据。** `check run` 的结果只在任务里；证据来自 `verify`，以及建立在它上面的矩阵和二分。
- **证据能发现改动，不能阻止改动。** 证据和记录用摘要串在一起，改动会被发现；但能登录你这个用户账号的人仍然可以删掉或重写它们。更强的保护在计划中。
- **检查点覆盖的是工位的磁盘，不包括挂载进来的仓库。**
- **被测机是模拟的，平级被测机除外。** 被测机是在工位（或检验机）里用软件模拟的 x86_64 或 arm64 机器，比宿主慢得多：测试用的云镜像起到登录提示约 30 秒（[M2 验收](docs/acceptance/M2-9-acceptance.md)）。
- **平级被测机的判定。** 只有宿主自己的架构（Mac 上是 arm64，Linux 上是 x86_64），从带 EFI 分区的裸盘镜像引导；每个工位最多两台，与别的虚拟机共用同一本内存账。能做的：`check/v1` 的自测（`check.run`）与封闭判定（`verify.run`，不带 `baseline`）。不能做的：`check/v2`、矩阵、二分、基线、`assert text`。封闭判定里的 `copy`、`assert exec`、`assert file_sha256`、`assert probe`（检验机从外面看点名的 TCP 端口，或看 SSH 收不收口令；自测里没有）要有检验机的镜像（用 `engine/vm/checker/build-checker.sh` 造），内存多占 512 MiB（[真机记录](docs/acceptance/MC-real-machine.md)）。已知限制：判定时出不了网；`environment: virtualized` 的证据只在平级虚拟机上复现，不同宿主系统版本上的识别结果可能不同。没有存档读档；除 `check/v1` 的 `power_cut` 外没有故障注入，也没有文本缓冲区：屏幕只能靠识别来读。经 SSH 进去要镜像用 DHCP 拿地址、工位在运行，主机密钥不核对（与模拟的被测机相同）。只在一台 Mac、一份 Debian 云镜像上验证过。真机上，一次封闭判定除被测机自己的启动和检验步骤外，固定开销约 0.2–0.5 秒；3 GiB 的判定镜像取进产物库约用 6.0 秒，随镜像大小而定（[MP2 契约第 4 节](docs/plan/MP2-contract.md#4-先验证的事s35在这台-mac-上做第一包的真机套件就在这里跑过)）。
- **对照只覆盖工位。** 被测机的盘不在工位的检查点里，判被测机的检验没有前后可比。`caused` 的意思是这份检验在两个状态之间由不过变成了过，不说明是谁、是什么造成的。
- **被判定的机器用它自己的程序回答。** 封闭管住的是判定时 agent 插不了手；agent 准备的盘里如果放着会说谎的程序，它看不出来。
- **题通常是造的人出的。** 检验和声明多半由造系统的那个 agent 自己写。判定保证的是怎样查，不是问得够不够：声明里写明“接受”的毛病照样列在报告里，却不再让结论变成不通过（[记录](docs/experiments/2027-01-02-who-writes-the-check.md)）。依靠一次“通过”以前，先读这两个文件。
- **App 显示的是机器自己的屏幕。** 界面放在网页里的设备，App 里看不到那张网页：机器开着时，在它的菜单里转发端口，再用浏览器打开。封闭判定进行时也没有画面。
- **试过的范围还小。** 上面这些检验在一台 Mac 和一台 Linux 笔记本电脑上跑过，各用一份 Debian 镜像；软件清单在虚拟机里只取过 Debian 的，Fedora、Arch 与 Alpine 只在容器里对过；还没有在第二台电脑上重跑过证据。
- **看盘只看得见盘上的东西。** 它是用来找忘了的、配错的，找不出有人存心藏的后门。写在文件里的密码和令牌不找，程序有没有公布过的漏洞不查，初始内存盘里做的事不读。根要第一次启动才造的系统（例如 Flatcar）读不了，报告会照实说。
- **从光盘装系统只用一种系统试过。** 是 arm64 的 Debian 13：一次答案事先放在里面，窗口前没有人；一次在窗口里用文字界面一步一步装（[记录](docs/acceptance/MV-in-the-app.md)）。别的系统、带图形界面的安装程序都还没有试过。装得很小的系统可能不理会电源键，这时 App 会说明它还在运行，不会替你断电。
- **窗口不改变客户机的分辨率。** 画面是缩放出来的，每秒最多约 29 幅。
- **停掉工位等于给它的被测机断电。** 被测机和它们的网络仍然登记着，可以用 `sysemble target up` 再起来，但没落盘的内容会丢。
- **工具不配置被测机。** 具名网络没有 DHCP、也不通外网；被测系统自己设地址。
- **二分只沿第一父提交**，最多 64 次判定、10 000 个候选；矩阵的各格依次执行。
- **只在虚拟机里验证过。** 构建出的镜像在 QEMU 中启动，工位在 Virtualization.framework 中运行，在 Linux 上则由 KVM 运行；没有在实体硬件上验证过。
- **没有正式签名。** App 与助手是临时签名，未公证；在别的 Mac 上需要手动解除隔离标记。Linux 的安装包没有签名。
- **主人验证是 App 的一面之词。** 运行时记下的是“App 说它验证过这台 Mac 的主人”；两者在同一个进程里，运行时自己核实不了。
- **遮盖只认原样的值。** 令牌的值逐字节出现时才会被换掉（承载 base64 的字段会先解开再找）。编码过、拆开、截断的值，画面里显示出来的值，以及工位和被测机写进它们自己磁盘的东西，都不遮。凭据的主机名单防的是用错地方，不防存心滥用的 agent。
- **运行时被强杀会留下密钥代理。** `kill -9` 之后，每台工位的 SSH 代理会一直留到你注销（它的套接字在私有目录里，下次挂上时被新的取代）；转发进程在工位停下之后约 45 秒退出。
- **基线还没有签名。** 能登录你这个用户账号的人可以改动 App 随附的基线。
- **规格写的比构建器做的多。** 构建器落实的只有基础系统（只接受 `debian`）、软件包列表、取自 `meta.name` 的主机名和输出格式。用户、区域设置、服务、内核参数、安全设置等字段目前还不生效。产物的架构跟随运行构建器的机器（CI 上是 x86_64）。
- **参考构建仍依赖源码树。** App 自带运行时、镜像、命令行工具和助手，但参考构建会回退到仓库里的 `builders/`。
- **`/work` 上文件的属组。** 在 macOS 上，工位里新建的文件回到宿主后，属主是宿主用户，属组等于仓库目录的属组。
- **已经在运行的程序**在工位里，对 Mac 上刚被换掉的文件（编辑器保存时就是这样写的），可能有最多一秒说“没有这个文件”。改完之后才开始的命令看到的是新文件（[测量](docs/experiments/2026-12-25-s42-shared-names.md)）。
- **工位里的 `ping` 要用 `sudo`。** 工位镜像里的 `ping` 没有打开原始套接字的权限。
- **记录校验看不到的情况。** 后面的行没被动过时，`sysemble history verify` 能找出被改动或删掉的行。记录被截短、或者从某一行起一直重写到末尾（包括只重写最后一行），它发现不了。只读请求不进记录。
- **`env diff` 与相同的时间戳。** 大小和修改时间都相同的改写，仍能通过变更时间发现；只有变更时间也没变时默认比较才会漏掉，这时用 `env diff --full`。

## 计划中

尚未实现。计划以 [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md) 为准；架构取舍见 [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md)。

- **信任。** 正式签名与公证；发布闸门：一个产物的检验和 `minimal` 都通过、你批准之后，签出一份声明；记录上的签名；用同一把签名保护基线。
- **更多被测机。** 参考构建搬进工位、多台平级被测机的判定、存档读档和故障注入、Android、虚拟硬件档案。
- **可用的虚拟机。** 从安装盘新建、加磁盘、把机器导出和带入。先后次序见 [docs/plan/M-task-plan-v4.md](docs/plan/M-task-plan-v4.md)，第一份设计是 [docs/design/0027-usable-vm.md](docs/design/0027-usable-vm.md)。
- **评测**：复杂场景下的对比。

## 仓库结构

| 目录 | 内容 |
| --- | --- |
| `docs/` | 设计决策、计划、验收记录 |
| `spec/` | 构建规格、工位文件与接口的 JSON Schema |
| `examples/` | 可以运行的示例 |
| `checks/` | 安全检验和种下的缺陷，以及检验的样例 |
| `crates/` | Rust 工作区：命令行工具、核心模型、运行时、工位内工具、独立的证据核对程序 |
| `builders/` | Debian 构建器与安装器资产 |
| `engine/` | 引擎镜像、工位镜像、工位内脚本、macOS 与 Linux 助手 |
| `apps/desktop/` | 桌面 App |
| `tools/` | 校验、启动与安装检查、端到端套件及其材料 |
| `tests/` | 黑盒验收套件 |
| `skills/` | App 给 agent 装的入口技能 |

## 许可证

MIT。见 [LICENSE](LICENSE)。
