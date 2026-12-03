# Sysemble

[English](README.md) · [Español](README.es.md) · **简体中文**

给 AI agent 用的 Linux 工位：真正的虚拟机，agent 可以在几秒内启动、打检查点、回退，也可以交给你接管。

> **早期项目。** 本页只列已经实现、并且能在仓库里找到证据的能力；计划中的内容都标明是计划。

## 想法

agent 自己就能设计和构筑一套 Linux 系统。它缺的是一个放心干活的地方：一台弄坏了可以倒回去的机器，一种把造出来的东西启动起来看结果的办法，以及一份发生过什么的记录。Sysemble 要提供的正是这些，架构留给 agent。

## 各部件怎么配合

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/architecture.zh.dark.svg">
  <img src="docs/assets/readme/architecture.zh.light.svg" alt="示意图：agent 调用的 sysemble 命令和你用的桌面 App 连到同一个装在 App 进程里的运行时；运行时为每台虚拟机启动一个辅助进程；工位是一台 Linux 虚拟机；封闭检验机现在用来算 env diff，用它下判定还在计划中。">
</picture>

agent 调用的 `sysemble` 命令和你用的桌面 App 连到同一个运行时，所以两边看到的是同一批工位、任务和记录。每台虚拟机由一个独立的辅助进程持有。封闭检验机是一台 agent 进不去的机器，现在已经用来算 `env diff`；用它对 agent 造出的系统下判定还在计划中，尚未实现。

## 现在能做什么

### 给 agent 的工位

*运行在 Apple 芯片的 macOS 上，使用 Virtualization.framework。*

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

### 控制权在你手里

桌面 App 托管运行时，并把需要你处理的事摆在最前面。

- **待处理**排第一：失败的任务、出了问题的工位、你正在控制的工位。
- **接管**一台工位之后，agent 新发起的改动会被拒绝，直到你**交还**；已经在运行的命令会继续跑完。
- **记录**列出 agent 和你做过什么，一条记录一句话。
- 菜单栏菜单提供同样的接管与交还，不必打开窗口。
- 中文与英文、浅色与深色，都跟随系统。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/control.zh.dark.svg">
  <img src="docs/assets/readme/control.zh.light.svg" alt="示意图：一台工位由 agent 或由你控制，接管和交还只能在 App 里做；除只读请求外，每个请求在记录里占一行，各行用摘要串成链。">
</picture>

证据：[docs/design/0007-app-interface.md](docs/design/0007-app-interface.md)、[docs/acceptance/A-interface.md](docs/acceptance/A-interface.md)。需要亲手核对的清单在 [docs/acceptance/M1.md](docs/acceptance/M1.md) §9。

### 参考构建

*运行在 Linux CI 上（root、mmdebstrap、QEMU/OVMF）。*

- `sysemble validate` 与 `sysemble plan` 校验 `buildspec.yaml` 并生成确定性的计划。计划支持 Debian 与 Ubuntu 族的基础系统，其他的会明确报告不支持。
- 从规格构建 x86_64 的 Debian 磁盘镜像（GPT、ESP、GRUB、UEFI；qcow2 或 raw），在 QEMU 里启动并做断言。CI 覆盖最小系统和 XFCE 桌面。
- 构建 x86_64 的 live ISO，从光驱启动并做断言。
- 无头安装器从 live ISO 装到空白磁盘，再从磁盘启动。文本界面的安装器有冒烟测试，存在已知的超时抖动。

证据：[.github/workflows/ci.yml](.github/workflows/ci.yml)（`boot-smoke`、`desktop-smoke`、`live-smoke`、`install-smoke`、`tui-install-smoke`）、[docs/acceptance/](docs/acceptance/)（`P0*.md`）。

## 试一试

需要 Rust 工具链，以及 `jq` 或 `python3` 之一。下面的本地流程到试运行为止；真正的构建与启动检查在 CI 上执行。

```bash
cargo test --workspace
cargo run -q -p sysemble-cli -- validate examples/debian-kde-dev.yaml
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/sysemble-plan.json
bash builders/debian/build.sh --plan /tmp/sysemble-plan.json --out /tmp/sysemble-out --dry-run
```

要在 Apple 芯片的 Mac 上启动一台工位，照着 [examples/env-basic](examples/env-basic/README.md) 做。

## 已知限制

- **不是安全边界。** 工位是独立的虚拟机，但这不构成对恶意代码的隔离保证。仓库默认以读写方式挂载，工位里的操作可以改动它。
- **检查点覆盖的是工位的磁盘，不包括挂载进来的仓库。**
- **只在虚拟机里验证过。** 构建出的镜像在 QEMU 中启动，工位在 Virtualization.framework 中运行；没有在实体硬件上验证过。
- **没有正式签名。** App 与助手是临时签名，未公证；在别的 Mac 上需要手动解除隔离标记。
- **规格写的比构建器做的多。** 构建器落实的只有基础系统（只接受 `debian`）、软件包列表、取自 `meta.name` 的主机名和输出格式。用户、区域设置、服务、内核参数、安全设置等字段目前还不生效。产物的架构跟随运行构建器的机器（CI 上是 x86_64）。
- **参考构建仍依赖源码树。** App 自带运行时、镜像、命令行工具和助手，但参考构建会回退到仓库里的 `builders/`。
- **`/work` 上文件的属组。** 在 macOS 上，工位里新建的文件回到宿主后，属主是宿主用户，属组等于仓库目录的属组。
- **记录校验看不到的情况。** 后面的行没被动过时，`sysemble history verify` 能找出被改动或删掉的行。记录被截短、或者从某一行起一直重写到末尾（包括只重写最后一行），它发现不了。只读请求不进记录。
- **`env diff` 与相同的时间戳。** 大小和修改时间都相同的改写，仍能通过变更时间发现；只有变更时间也没变时默认比较才会漏掉，这时用 `env diff --full`。

## 计划中

尚未实现。计划以 [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md) 为准；架构取舍见 [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md)。

- **检验台。** 把 agent 造出来的系统启动起来检验，并留下证据。
- **规模与故障注入。**

## 仓库结构

| 目录 | 内容 |
| --- | --- |
| `docs/` | 设计决策、计划、验收记录 |
| `spec/` | 构建规格与工位文件的 JSON Schema |
| `examples/` | 可以运行的示例 |
| `crates/` | Rust 工作区：命令行工具、核心模型、运行时 |
| `builders/` | Debian 构建器与安装器资产 |
| `engine/` | 引擎镜像、工位镜像、工位内脚本、macOS 助手 |
| `apps/desktop/` | 桌面 App |
| `tools/` | 校验、启动与安装检查、端到端套件 |
| `tests/` | 黑盒验收套件 |

## 许可证

MIT。见 [LICENSE](LICENSE)。
