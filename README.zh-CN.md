# Sysemble

[English](README.md) · [Español](README.es.md) · **简体中文**

给 AI agent 用的 Linux 工位：真正的虚拟机，agent 可以在几秒内启动、打检查点、回退，也可以交给你接管；还有一座检验台，agent 造出的系统在这里被启动、被故意弄坏，再由一台 agent 进不去的机器下判定。

> **早期项目。** 本页只列已经实现、并且能在仓库里找到证据的能力；计划中的内容都标明是计划。

## 想法

agent 自己就能设计和构筑一套 Linux 系统。它缺的是一个放心干活的地方：一台弄坏了可以倒回去的机器，一种把造出来的东西启动起来看结果的办法，一个它说服不了的裁判，以及一份发生过什么的记录。Sysemble 提供这些，架构留给 agent。

## 各部件怎么配合

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/architecture.zh.dark.svg">
  <img src="docs/assets/readme/architecture.zh.light.svg" alt="示意图：agent 调用的 sysemble 命令和你用的桌面 App 连到同一个装在 App 进程里的运行时；运行时为每台虚拟机启动一个辅助进程；工位是一台 Linux 虚拟机，agent 在里面构建系统并把它作为被测机起来；封闭检验机是 agent 进不去的机器，在里面把同样的检验再做一遍并留下证据。">
</picture>

agent 调用的 `sysemble` 命令和你用的桌面 App 连到同一个运行时，所以两边看到的是同一批工位、任务和记录。每台虚拟机由一个独立的辅助进程持有。agent 在工位里构建系统，并把它作为**被测机**起来；封闭检验机是一台 agent 进不去的机器，在里面把同样的检验再做一遍，并留下它看到的证据。

## 现在能做什么

*运行在 Apple 芯片的 macOS 上，使用 Virtualization.framework。*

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

**平级被测机。** 定义里写 `backend: peer` 的被测机不是模拟的：辅助进程把它作为一台 arm64 虚拟机在工位旁边运行，经 EFI 引导一份裸盘镜像（比如发行版的 arm64 云镜像）。起停、查看启动进度、屏幕、串口、敲键与指点都用同样的命令。`network: ssh`（默认）时它有一块网卡，只有运行时发起的 SSH 进得去：`target exec`、`target copy` 用钥匙或口令都可以，被测机往外发的一切都到不了任何地方；`network: none` 时没有网卡。在一台 Mac 上，一份 Debian 13 云镜像在 `target up` 之后约 6 秒出现登录提示，32 MiB 进、出各用 0.4 秒（[契约与实现说明](docs/plan/MP-contract.md)）。

### 检验、判定与证据

**检验**是一份由若干步组成的简短 YAML：启动、等到某个启动阶段或某行文字、对命令输出／串口记录／屏幕做断言、断电。结果只有三种：通过、不通过、**没有结论**——工具查不清时就是没有结论，所以检验不会碰巧通过。

- `sysemble check run` 在工位里执行，是 agent 看得见过程的自测。
- `sysemble verify` 把同一份文件放进**封闭检验机**执行，agent 进不去：宿主自己从共享目录取出输入、记下摘要，为这一次任务起一台机器，执行各步，然后销毁它。agent 只看得到任务的状态和已完成步骤的结果。
- `verify` 的每次判定都留下一个**证据**目录——检验与被测机的定义、每个输入的摘要、每一步的结果、串口记录和屏幕画面——它的摘要写进操作记录。`sysemble evidence verify` 能发现之后对它的任何改动。（这是“能发现”，不是“能阻止”；见下面的限制。）
- `sysemble env tree` 显示这些判定各是在哪个检查点上做的。

被测机写入过程中断电再起，之前已经落盘的写入全部还在，20 次里 20 次如此；一次判定在检验本身之外的固定开销约 23 秒（[M2 验收](docs/acceptance/M2-9-acceptance.md)）。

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
- **审批点。** 删除工位、起一台能上网的工位、把凭据挂到工位上，这三类都可以设成先等你批准（挂凭据默认就要等）。请求作为一个任务等着，直到你在 App 里批准或拒绝（可以写一句说明），或者过了你设定的时限自动作废。规则只能在 App 里改；规则文件在 App 之外被改过时，能关的闸门全部重新打开，待处理里会写明。
- **审查。** agent 可以请你看一个检查点。对比页把它和你上一次确认的放在一起：中间做了什么、两边的判定、两边最后的画面，以及八条规则里哪几条命中（例如断言比上次少了、检验文件换了）。你确认或驳回；决定会出现在 `sysemble env tree` 和摘要里。
- **凭据。** 访问令牌或 SSH 私钥在 App 里登记，值存在 macOS 钥匙串里。挂到工位上之后，私钥经 SSH 代理、令牌经 git 的凭据助手提供，都不写到工位的磁盘上。凭据不经过 agent 的请求和回答，也不进工具写下的任何记录；工具交出去的文字（回答、事件、任务日志、记录、证据）里原样出现的令牌值都会被换成 `[credential:<名字>]`。这不等于 agent 拿不到：agent 在工位里有 root，凭据挂着的时候它能用私钥签任何东西，令牌被用的那一刻它也读得到。所以挂凭据默认要等你批准。
- **基线。** `sysemble verify --baseline minimal` 在 agent 自己的检验之外，再跑 App 随附的几份检验：300 秒内到登录提示、除 SSH 外没有在回环地址之外监听的端口、没有不带粘滞位的全局可写目录。每一条偏离都会列出，只有你能豁免，并且只对那一次判定有效。
- **接管**一台工位之后，agent 新发起的改动会被拒绝，直到你**交还**；已经在运行的命令会继续跑完。
- **证据**可以浏览和筛选；点开一次判定，能看到每一步、画面和串口记录。
- **记录**列出 agent 和你做过什么，一条记录一句话。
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
- **自测不留证据。** `check run` 的结果只在任务里；证据来自 `verify`，以及建立在它上面的矩阵和二分。
- **证据能发现改动，不能阻止改动。** 证据和记录用摘要串在一起，改动会被发现；但能登录你这个用户账号的人仍然可以删掉或重写它们。更强的保护在计划中。
- **检查点覆盖的是工位的磁盘，不包括挂载进来的仓库。**
- **被测机是模拟的，平级被测机除外。** 被测机是在工位（或检验机）里用软件模拟的 x86_64 或 arm64 机器，比宿主慢得多：测试用的云镜像起到登录提示约 30 秒（[M2 验收](docs/acceptance/M2-9-acceptance.md)）。
- **平级被测机是第一包。** 只有 arm64，从带 EFI 分区的裸盘镜像引导；每个工位最多两台，与别的虚拟机共用同一本内存账。还不能对它下判定（`check`、`verify`、`bisect` 与基线都拒绝），没有存档读档、没有故障注入，也没有文本缓冲区：屏幕只能靠识别来读。经 SSH 进去要镜像用 DHCP 拿地址、工位在运行，主机密钥不核对（与模拟的被测机相同）。只在一台 Mac、一份 Debian 云镜像上验证过。
- **停掉工位等于给它的被测机断电。** 被测机和它们的网络仍然登记着，可以用 `sysemble target up` 再起来，但没落盘的内容会丢。
- **工具不配置被测机。** 具名网络没有 DHCP、也不通外网；被测系统自己设地址。
- **二分只沿第一父提交**，最多 64 次判定、10 000 个候选；矩阵的各格依次执行。
- **只在虚拟机里验证过。** 构建出的镜像在 QEMU 中启动，工位在 Virtualization.framework 中运行；没有在实体硬件上验证过。
- **没有正式签名。** App 与助手是临时签名，未公证；在别的 Mac 上需要手动解除隔离标记。
- **主人验证是 App 的一面之词。** 运行时记下的是“App 说它验证过这台 Mac 的主人”；两者在同一个进程里，运行时自己核实不了。
- **遮盖只认原样的值。** 令牌的值逐字节出现时才会被换掉（承载 base64 的字段会先解开再找）。编码过、拆开、截断的值，画面里显示出来的值，以及工位和被测机写进它们自己磁盘的东西，都不遮。凭据的主机名单防的是用错地方，不防存心滥用的 agent。
- **运行时被强杀会留下密钥代理。** `kill -9` 之后，每台工位的 SSH 代理会一直留到你注销（它的套接字在私有目录里，下次挂上时被新的取代）；转发进程在工位停下之后约 45 秒退出。
- **基线还没有签名。** 能登录你这个用户账号的人可以改动 App 随附的基线。
- **规格写的比构建器做的多。** 构建器落实的只有基础系统（只接受 `debian`）、软件包列表、取自 `meta.name` 的主机名和输出格式。用户、区域设置、服务、内核参数、安全设置等字段目前还不生效。产物的架构跟随运行构建器的机器（CI 上是 x86_64）。
- **参考构建仍依赖源码树。** App 自带运行时、镜像、命令行工具和助手，但参考构建会回退到仓库里的 `builders/`。
- **`/work` 上文件的属组。** 在 macOS 上，工位里新建的文件回到宿主后，属主是宿主用户，属组等于仓库目录的属组。
- **工位里的 `ping` 要用 `sudo`。** 工位镜像里的 `ping` 没有打开原始套接字的权限。
- **记录校验看不到的情况。** 后面的行没被动过时，`sysemble history verify` 能找出被改动或删掉的行。记录被截短、或者从某一行起一直重写到末尾（包括只重写最后一行），它发现不了。只读请求不进记录。
- **`env diff` 与相同的时间戳。** 大小和修改时间都相同的改写，仍能通过变更时间发现；只有变更时间也没变时默认比较才会漏掉，这时用 `env diff --full`。

## 计划中

尚未实现。计划以 [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md) 为准；架构取舍见 [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md)。

- **信任。** 正式签名与公证；发布闸门：一个产物的检验和 `minimal` 都通过、你批准之后，签出一份声明；记录与证据上的签名；用同一把签名保护基线。
- **更多被测机。** 参考构建搬进工位、对平级被测机的判定与存档读档和故障注入、Android、虚拟硬件档案、Linux 宿主。
- **评测**：复杂场景下的对比。

## 仓库结构

| 目录 | 内容 |
| --- | --- |
| `docs/` | 设计决策、计划、验收记录 |
| `spec/` | 构建规格、工位文件与接口的 JSON Schema |
| `examples/` | 可以运行的示例 |
| `crates/` | Rust 工作区：命令行工具、核心模型、运行时、工位内工具 |
| `builders/` | Debian 构建器与安装器资产 |
| `engine/` | 引擎镜像、工位镜像、工位内脚本、macOS 助手 |
| `apps/desktop/` | 桌面 App |
| `tools/` | 校验、启动与安装检查、端到端套件及其材料 |
| `tests/` | 黑盒验收套件 |

## 许可证

MIT。见 [LICENSE](LICENSE)。
