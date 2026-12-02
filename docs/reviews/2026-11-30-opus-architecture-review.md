> 历史记录：其中的直连命令与环境变量已被 M1 的运行时取代。

# Sysemble 架构评审与技术尽调（2026-11-30）

- 角色：首席架构师 / 技术尽调评审（本轮只评审，不写实现）
- 评审对象：`HEAD 70212b0` + 工作区未提交的 P2-a 改动（27 个已跟踪文件 +2684/−133，8 个未跟踪路径）
- 范围：P0/P1 既有架构、P2 文档（ADR 0003、P2 workplan、HANDOVER、OPUS-START）、在途 P2-a 实现
- 本文件是本轮唯一写入仓库的文件；代码、plan、README、配置、测试均未改动

> **修订说明（2026-11-30 晚，评审完成之后）**
>
> 本报告写完后，用户明确了新的产品期望：主体是给 AI agent 用的、启动快的系统级开发虚拟机（类比 ego lite 之于浏览器），系统构筑是它之上的主要用途之一，Android 是虚拟化能力之一，防务方向作为专用系统的应用领域保留，宿主优先做 Mac。新的架构基线见 [`docs/design/0004-architecture-baseline.md`](../design/0004-architecture-baseline.md)（草案）。
>
> 受影响的部分：
> - **被推翻**：D1（env 只是工作台）；§6.2 中“helper 到此为止”；§8 的 P1–P3 排序；§5 可行性矩阵里对端口、快照、MCP 的“不做/P3”判断；§10 的定位改写建议。
> - **被修改**：§3.8“CLI 是唯一入口”（App 成为人的对等入口）；§10、§11 问题 4 中关于军用一节“整节删除”的建议（改为保留为模板族，措辞规则不变）；L 系列缺陷中“exec 默认非 root”的前提（待定）。
> - **仍然有效**：§2 现状地图；§3.3 buildspec 与构建器的落差；§3.4 失败模式；§3.7 打包问题；§4 对 P2-a 的评审；§7 风险清单中的 R1–R9、R11、R13–R19；§9 的任务与合并前清单；D2、D3；§11 的问题 1、2、3、5。
> - **判断不变但含义加重**：§1.2 判断 1（运行时层竞争激烈）。既然选择把虚拟机作为主体，差异点必须落在“系统级开发 + 检验”上，见 0004 §1.1。

**证据标记**（全文统一）：

| 标记 | 含义 |
|---|---|
| 【实测】 | 本轮由我或只读 Harness session 重新执行并看到输出 |
| 【报告】 | 来自 A/B session 报告或既有验收文档，本轮未独立重跑 |
| 【推断】 | 读代码得出，未运行验证 |
| 【未验证】 | 没有任何证据，需要补 |
| 【外部】 | 来自公开资料，链接见 §12.5 |

**用户已确认的三项决定（2026-11-30，本文按已定处理）**：

- **D1 定位**：env 是“构建/验证的工作台”，不是独立的环境产品；军用一节删除；不再向运行时里加端口代理、vsock、Windows。
- **D2 工具链**：基础镜像只加 sshd 和 git；rustc/cargo/build-essential 移出；profile 复用现成 OCI/devcontainer 镜像，不自建五个 profile。
- **D3 契约**：趁未提交改掉——`dev.env` 移出 buildspec，`env.yaml` 直接指定镜像，`spec` 可选；`sysemble/env/v1` 删到只剩已实现字段。

---

## 1. 执行摘要

### 1.1 结论：调整后继续

项目 8 天（2026-11-23 至 11-30，42 次提交）产出了约 5.7 万行受版本管理的内容，P0/P1 的主链路（spec → plan → Debian 镜像/ISO/安装器 → QEMU 启动断言）在 CI 里是真实跑通的。这是站得住的资产。但项目当前的主要问题不在 P2 的代码，而在三处“说的比做的多”：

1. buildspec 接受的字段远多于构建器实际落实的字段；
2. README 用现在时描述了不存在的功能；
3. “单 `.app` 一体化”只在构建它的这台机器上成立。

在补上这三处之前继续扩功能，会把后面每一层都建在不实的前提上。

### 1.2 五条关键判断

**判断 1：运行时层是红海，Sysemble 在这一层没有护城河。**
Lima 2.x 已经把“给 AI agent 一个带挂载、SSH、MCP 的 Linux VM”做成主线功能，11 月的 v2.3 还解决了 `.git`/`node_modules` 排除；Apple 自家的 container 1.0 提供了持久 Linux 机器；OrbStack 有面向 agent 的隔离机器；云端有 E2B、Daytona、Docker Cloud Sandboxes【外部】。Sysemble 真正少见的是**把“spec → 可启动镜像 → 启动验证 → 安装器”整条链路做成本地、可被 agent 驱动的闭环**——单看每一层都有成熟开源替代（mkosi、debos），但这个组合在 Mac 上没有现成品。D1 把 env 降为工作台是对的。

**判断 2：最大的隐性缺口是 buildspec 与构建器之间的落差。**
构建器只消费 `plan.json` 里的包列表、spec 名和输出格式【推断，`builders/debian/lib.sh:564-600`】。`system.users`、`system.hostname`（实际用的是 `meta.name`，`build.sh:400-413`）、`locale`、`timezone`、`services`、`base.pin`、`base.mirror`、`security.*`（除装包外）、`target.arch` 都没有进入构建。直接构建出的 qcow2 里没有任何可登录账户，“登录”断言只是串口出现 `login:` 字样（`tools/boot-check.sh:229`）。所有示例都写了 `pin: "2026-11-01"`，但 `mmdebstrap` 调用里没有快照源（`build.sh:1075`），“可复现”目前不成立。`validate`/`plan` 对这些被丢弃的字段不给任何警告。

**判断 3：P2-a 的实现质量过关，修三个生命周期缺陷后可以合并。**
模块划分清楚、依赖可注入、82 个单测、转义正确、失败路径大声。但有四个不在已知问题清单里的缺陷（孤儿 VM、pid 复用误杀、克隆盘与镜像版本脱钩、MAC 随机），前三个应在合并前修。详见 §4.2。

**判断 4：分发层面的声明目前不成立。**
桌面 App 在编译期把仓库路径写死（`apps/desktop/src-tauri/src/lib.rs:28-30` 的 `env!("CARGO_MANIFEST_DIR")`），构建器脚本不在 bundle 里（`package-macos.sh` 只复制 `engine-vm` 资源）。换一台没有这个仓库路径的 Mac，`.app` 无法构建【推断】。再叠加无 Developer ID、bundle 仍是 0.2.0、默认安装目录 `engine-vm/` 在本机都不存在【实测】，“一个软件包含全部环境”还只是本机演示。

**判断 5：验证债、安全边界和协作流程比新功能更紧迫。**
VZ 路径在 CI 里零覆盖；约 9,657 行 shell 单测和 `tests/acceptance/run.sh` 都不在 CI 里【实测，`ci.yml` 无对应步骤】；P2-a 的 E2E 证据来自实现者自己的一次运行。仓库读写挂载包含 `.git`，出网不受限，所以 env 不是沙箱。执行侧 Harness 的审批是 `allow`，现在又要承担 push——需要明确的护栏。

### 1.3 P2-a 合并结论：修复后合并

不需要打回。合并前最小清单见 §9.5（共 12 项，其中 D2/D3 带来的返工占一半）。P2-b（exec）可以在合并后立即开始；bundle/.app 重打应排在 P2-b 之前或并行，但前提是先完成 D2 的镜像瘦身和 §3.7 的自包含修复。

---

## 2. 现状地图

### 2.1 代码构成【实测】

| 组成 | 已跟踪行数 | 在途新增 | 说明 |
|---|---:|---:|---|
| Shell（构建器、镜像、检查工具、测试） | 28,450 | +766（bootstrap 400 + smoke 366） | 最大的一块；其中约 9,657 行是不在 CI 里的测试 |
| Rust（core、cli、desktop） | 13,762 | +5,590（`crates/sysemble-env`） | desktop 约 9,000 行，是独立 workspace |
| Swift（VZ helper） | 2,238 | +664（`Serve.swift`） | |
| JS/CSS/HTML（桌面 UI） | 约 2,200 | 0 | 原生 JS，不是设计文档和 roadmap 写的 React |
| 文档 | 约 9,000 | 0 | 验收报告占一半 |

提交节奏：11-23 18 次、11-24 7 次、11-25 1 次、11-26 6 次、11-30 10 次。全部由 AI agent 写成，单一人类所有者。

### 2.2 能力清单

| 能力 | 状态 | 证据 | 备注 |
|---|---|---|---|
| `sysemble validate` / `plan` | 可用 | 【实测】根 workspace 165 通过；CI `rust`、`schema` | plan 只解析 Debian/Ubuntu 族，其余 base 明确报不支持 |
| Debian rootfs + GPT/GRUB/UEFI qcow2 | 可用（x86_64） | 【报告】CI `boot-smoke`、`desktop-smoke` 在 `e028dd4` 绿 | 只落实包列表，见 §3.3 |
| live ISO | 可用 | 【报告】CI `live-smoke` | |
| 无头安装器 / TUI 安装器 | 可用 | 【报告】CI `install-smoke`、`tui-install-smoke` | TUI 有已知超时 flake；安装器是唯一会建用户的路径 |
| QEMU boot-check | 可用（Linux 宿主） | 【报告】CI | macOS 本机无 QEMU/OVMF；VM 路径（L2）未跑 |
| Tauri 桌面壳 | 可用（本机） | 【实测】93 通过、2 ignored | GUI 首启安装点击流程从未自动化 |
| 容器引擎后端（docker/podman） | 可用 | 【报告】CI `engine-check` | |
| VZ 引擎 VM（构建模式） | 可用（本机） | 【报告】P1-e5 验收真实 E2E 223 s | CI 无法启动 VZ；**v3 镜像下未回归**【未验证】 |
| engine-in-VM 构建 x86_64 | 可用（本机） | 【报告】P1-e5 | 产物未做启动验证 |
| bundle + 首启安装 | 可用（本机） | 【报告】27 s；【实测】`--verify` 通过，`vm_version 0.2.0` | 发现顺序优先仓库路径（`install.rs:441`） |
| 单 `.app` 跨机使用 | **不成立** | 【推断】编译期仓库路径；无 Developer ID | 见 §3.7 |
| `env up/status/down`（在途） | 可用（本机，`--image-dir`） | 【报告】B 的 E2E 5.1 s；【实测】单测、clippy、fmt | 默认镜像路径不存在；见 §4 |
| `env exec` / ports / reset / evidence / MCP | 不存在 | — | `SshExecBackend` 已就位但无 CLI 入口 |
| SBOM / 签名 / provenance | 不存在 | 【实测】全仓 grep 无 `sbom`/`cyclonedx` 实现 | README 以现在时描述 |
| MCP server | 不存在 | 【实测】全仓 grep 无 MCP 实现 | README 称“约 20 个工具” |
| Windows 应用层、对话生成 spec、模块仓库 | 不存在 | 模块 schema 只有一个示例，代码不加载 | spec 里保留了全部字段 |
| Windows / Linux 宿主桌面 | 未验证 | — | README 称三端运行 |

### 2.3 测试与 CI 覆盖【实测】

| 测试集 | 本轮结果 | 是否在 CI |
|---|---|---|
| `cargo test --workspace` | 165 通过 / 0 失败 | 是（`rust`） |
| `cargo clippy --workspace -D warnings` | 干净 | **否**（CI 只对桌面 crate 跑 clippy） |
| `cargo fmt --check` | 干净 | 否 |
| 桌面 `cargo test` | 93 通过 / 2 ignored | 是 |
| `engine/vm/macos/tests/vm_test.sh` | 72 通过 | 是（不启动 VM） |
| `engine/vm/image/tests/image_test.sh` | 257 通过 / 2 跳过 | 是（`--docker`，尚未加 `--smoke`） |
| `tools/validate.py` | 全部合法 | 是 |
| `tests/acceptance/run.sh` | 16 通过，A10 失败（预期） | **否** |
| `builders/debian/tests/*.sh`、`tools/tests/*.sh`、`bundle_test.sh` | 本轮未跑 | **否**（约 9,657 行） |
| 真实构建 + 启动（4 个 smoke job） | 未重跑 | 是，`e028dd4` 11/11 绿【报告】 |
| VZ 真实启动（构建模式 / env 模式） | 未重跑 | **否**，结构上做不到 |

### 2.4 未验证项汇总

1. v3 镜像在构建模式下的真实回归（`real_vm`）。
2. `env up` 走默认镜像路径（不带 `--image-dir`）。
3. `.app` 在没有仓库路径的 Mac 上构建。
4. engine-in-VM 产出的 x86_64 镜像能否启动（L2 boot-check）。
5. 休眠/唤醒后 env 的可用性；多个 env 并存；VPN 开启时的网段冲突。
6. guest 内 `cargo build` 经 virtiofs 的实际耗时与事件噪声。
7. 首启安装的 GUI 点击流程；SIGKILL 中断恢复。
8. `arch: aarch64` 的 spec 实际构建出什么（推断是被标成 aarch64 的 x86_64 镜像）。

---

## 3. 架构评审

### 3.1 五层模型

ADR 0003 的五层（接口 / 验证 / 运行时 / 镜像 / 目录）作为词汇表可以用，作为架构描述不准确：

- **验证层**目前只有 boot-check 的串口断言；“证据”只有 `artifact.json` 和 `boot-evidence.json`，没有 SBOM、摘要链或签名。
- **目录层**不存在。按 D2 也不再自建。
- 实际存在的是四条相对独立的管线：

```
(a) spec → plan            Rust，sysemble-core              平台无关，测试充分
(b) plan → artifact        bash，builders/debian            只能在 Linux root 下跑
(c) 引擎宿主               local / 容器 / VZ VM（构建模式）   给 (b) 提供 Linux root
(d) env 运行时（在途）      Rust + Swift + bash bootstrap     与 (a)(b)(c) 几乎不相交
```

**边界问题**：

- (a) 与 (b) 之间的真实契约是 `plan.json`，而它比 buildspec 窄得多（§3.3）。
- (c) 的三个后端由桌面 App 的 `BuildManager` 编排（`apps/desktop/src-tauri/src/build.rs`），**CLI 没有 `build` 命令**。也就是说“agent 通过 CLI 驱动构建”目前只能直接调 bash。对一个定位为“agent 可驱动”的项目，这是接口层最大的缺口，比 MCP 更靠前。
- (d) 目前不复用 (c)：env 用 `serve`，构建用 `run`，两者共享镜像但不共享编排。按 D1，下一步应让 (d) 成为 (b) 的宿主之一——`env exec -- bash builders/debian/build.sh …`，这样 (c) 的 VZ 构建模式可以逐步退役，少维护一套文件协议和 agent。

**建议**：把“五层”改写成“三段 + 一个工作台”：声明（spec/plan）、构建（builder）、验证（boot-check + 证据），工作台（env）为后两段提供执行位置。

### 3.2 契约清单与评价

| 契约 | 位置 | 评价 |
|---|---|---|
| `buildspec.yaml` `sysemble/v1` | `spec/buildspec.schema.json`、`model.rs` | 过宽。8 种 base、5 种输出、Windows 四模式、LUKS、Secure Boot 都在 schema 里，构建器只认 Debian + qcow2/raw/iso |
| `plan.json` `sysemble/plan/v1` | `plan.rs` | 真正的构建契约，稳定、确定性好（验收 B2 字节一致），但缺 hostname/users 等 |
| `artifact.json`、`boot-evidence.json` | `lib.sh:1489+`、`boot-check.sh` | 够用；将来的 evidence 应以它们为基础扩展，而不是另起一套 |
| `sysemble-vm.json` 镜像清单 | `in-container-build.sh` | v3 新增 `dev` 段合理；`toolchain` 字段按 D2 应移除 |
| `bundle.json` | `build-bundle.sh` | 自洽校验可靠；与镜像版本的对应只靠人工 |
| `env.yaml` `sysemble/env/v1`（在途） | `spec/env.schema.json` | 冻结了 5 个未实现字段；`spec` 必填。按 D3 重做，见 §9.2 |
| `env.json` / `state.json` | `state.rs`、`Serve.swift` | 双文件（CLI 写一个、helper 写一个）是孤儿 VM 问题的根源，见 §4.2 |
| control 目录协议 | `sysemble-bootstrap`、`Serve.swift` | 设计干净：原子写、`failed` 优先、启动前清理 |

**关于“冻结”**：文档里大量使用“冻结契约”，但项目还没有任何外部用户。过早冻结的代价已经出现：A10 把 `spec/` 当冻结目录（`tests/acceptance/run.sh:541`），而 P2 正当地需要改它。建议只冻结已有消费者的接口（`plan.json`、`build.sh` 参数、control 协议），其余标为“实验”。

### 3.3 buildspec 与构建器的落差

| buildspec 字段 | 进入 plan？ | 构建器落实？ | 现状 |
|---|---|---|---|
| `meta.name` | 是 | 是 | 被用作镜像的 hostname（`build.sh:400`） |
| `system.hostname` | 否 | 否 | 静默忽略 |
| `system.users` | 否 | 否 | 直接构建的镜像无可登录账户；仅安装器建用户 |
| `system.locale` / `timezone` / `keyboard` / `services` | 否 | 否 | 静默忽略 |
| `system.kernel.flavor` / `cmdline` | 否 | 否 | 内核包由族和架构决定 |
| `target.base.pin` / `mirror` | pin 进 plan | 否 | 只写进 `artifact.json`；构建走在线默认源 |
| `target.arch` | 是 | 否 | 构建器无任何 aarch64 分支，产物恒为引擎镜像架构（amd64），EFI 写死 `BOOTX64.EFI` |
| `target.firmware: bios` | 否 | 否 | 仅 UEFI |
| `target.output: uki / pxe` | 是 | 否 | 构建器只认 qcow2/raw/iso；其余值不报错，按磁盘镜像处理（`lib.sh:1012-1030`） |
| `security.disk_encryption: luks` | 装 `cryptsetup` | 否 | 不加密 |
| `security.secure_boot` | 否 | 否 | 静默忽略 |
| `security.firewall` / `hardening` | 装包 | 否 | 不配置 |
| `desktop.session` | 装包 | 部分 | 显示管理器由包名反推 |
| `virtualization.windows.*` | 装包 | 否 | 无任何 VM 配置 |
| `dev.profiles` | 装包 | 是（仅装包） | `rust` 只装 `cargo` |
| `installer.type` | 装包 | 否 | 由 `--installer`/`--installer-tui` 命令行开关决定 |
| `verify.scenarios` | 否 | 否 | boot-check 的断言集固定 |
| `sharing.*` | 否 | 否 | 无实现 |

`model.rs` 的文件头说“未知字段必须报错，因为被丢弃的键意味着构建出的系统与作者写的不同”。已知字段被静默丢弃是同一个问题，而且更隐蔽。

**建议**（P0，约 1 人日）：`plan` 对每个“接受但未落实”的字段输出 `spec.<path>.unimplemented` 警告；`arch` 不等于引擎架构时直接报错。这不改变任何构建行为，只让工具说实话。之后再按优先级补 users/hostname/pin。

### 3.4 Serve + 一次性 bootstrap + SSH 直连

**总体评价**：这是正确的最小设计。无常驻 agent、无自研协议、主机密钥经 control 目录带外传递（不是 TOFU）、`failed` 文件让宿主立即报错而不是等超时，都是好决定。

**失败模式**：

| 场景 | 现行为 | 评价 |
|---|---|---|
| VM 启动失败 / VZ 报错 | helper 写 `state=failed`，退出 4，附串口日志尾部 | 好 |
| virtiofs 挂载失败 | bootstrap 重试 120 s 后写 `failed` | 好；但 control 目录挂不上时 `failed` 也写不出，只能靠宿主超时 |
| uid 被占用 / `uid_gid` 非法 | 写 `failed`，不建用户 | 好【报告：冒烟覆盖】 |
| 换了宿主用户再启动同一克隆盘 | “用户已存在但 uid 不同” → `failed` | 可接受，但错误信息应提示删除克隆盘 |
| 无 IPv4 | 60 s 后 `failed` | 好 |
| sshd 未监听 | 30 s 后 `failed` | 好 |
| 密钥轮换 | 每次启动重装 `authorized_keys` | 好 |
| 主机密钥 | 首启 `ssh-keygen -A`，随克隆盘持久；`known_hosts` 每次 `up` 重写 | 好 |
| **镜像升级后复用旧克隆盘** | `Serve.swift:172-174` 只判断文件是否存在 | **缺陷**：内核来自新镜像目录，模块来自旧盘；内核版本一变，virtiofs 模块加载失败 |
| **MAC 地址** | 未设置（`VZVM.swift:236-237`），每次启动随机 | **缺陷**：IP 每次变（spike 是 .5，E2E 是 .6）；租约累积 |
| 运行中 IP 变化（租约续期、唤醒） | 不检测 | `env.json` 里的地址失效，`status` 仍报 running |
| 宿主休眠 | 无 power assertion | 【未验证】SSH 会话大概率断开 |
| 多个 env 并存 | 每个 env 一个 helper + 一个 VM | 【未验证】；VZ 的 NAT 模式 VM 之间无隔离【外部】 |
| VPN / 网段冲突 | 无检测 | 【未验证】 |
| guest 内部关机 | helper 写 `stopped` 退出 1 | 好 |

**关于 DHCP 租约**：macOS 内置 DHCP 的默认租期是一天，Cirrus Labs 为 tart 写的 Softnet 专门把它调到 10 分钟来缓解地址耗尽【外部】。Sysemble 每次启动换 MAC，一个 /24 约 250 个地址，agent 高频 up/down 的场景下一天内有可能耗尽【推断，需实测】。修法便宜：每个 env 持久化一个 MAC。macOS 26 的 vmnet 还支持 DHCP 保留地址【外部】，可以作为后续增强。

**关于“5.1 s”**：数字是真的【报告】，原因是内核直启 + 极简 systemd + APFS 克隆。它量的是“到 SSH 可用”，不是“到第一次构建完成”。同类工具也在这个量级，云端微型 VM 是亚秒级【外部】，所以它是合格线，不是卖点。规模化后瓶颈会转到内存（每个 env 默认 8 GiB）、virtiofs IO 和 DHCP。

### 3.5 `ExecBackend` 抽象

接口本身（argv、cwd、env、超时、字节上限、stdin）够用，将来加 vsock 实现不会破坏上层。需要补的是语义而不是形状：

| 问题 | 位置 | 建议 |
|---|---|---|
| env 变量名未校验 | `exec.rs:86` | 拒绝不匹配 `^[A-Za-z_][A-Za-z0-9_]*$` 的键 |
| 超时只杀本地 `ssh`，远端进程继续跑 | `exec.rs:257-275` | 远端命令前缀 `timeout -k 2 <秒>`（coreutils 已在镜像里） |
| 每次 exec 新建连接 | `exec.rs` | P2-b 起加 `ControlMaster`/`ControlPersist`，agent 高频调用时差别明显 |
| 退出码 255 无法区分 ssh 失败与远端返回 255 | `exec.rs:229` | 已如实注释；可接受 |
| 无流式输出、无 PTY | — | 构建类长任务需要流式；P2-b 定 |
| `health` 把端口探测和 exec 绑在一起 | `exec.rs` | 可接受 |

`ports` 不应进入 `ExecBackend`。guest IP 可直连，端口本身不需要运行时参与。

### 3.6 engine-in-VM 路线

**结论：当前阶段是正确路线，但应视为过渡。**

| 方案 | 优点 | 缺点 | 判断 |
|---|---|---|---|
| engine-in-VM（Rosetta + podman + amd64 引擎镜像） | 复用 CI 已验证的 x86_64 管线；不改构建器；宿主无 Docker | 三层嵌套（VZ → podman → Rosetta）；wall time 207–435 s 波动；依赖宿主 Rosetta | 现阶段保留 |
| guest 内交叉构建 | 无容器层，包体小 | 要改构建器；GRUB/OVMF 跨架构；无 Rosetta 时 dpkg 很慢 | 不做 |
| 宿主 Docker | 最简单 | 违背“零依赖” | 仅兜底 |
| QEMU user-mode | 不依赖 Rosetta | 慢一个量级 | Rosetta 不可用时的兜底 |
| 远程 Linux 构建机 | 最快、原生 KVM、可做真正的 boot-check | 需要另一台机器；违背“本地优先” | P3 作为可选后端 |

**Rosetta 的前景**：macOS 28 起通用的 Rosetta 2 会缩减，但据报道 Apple 表示 Linux 虚拟机内运行 Intel 二进制的能力会在 macOS 27 之后继续支持【外部】。风险存在但不紧迫，保留 QEMU user-mode 作为兜底即可。

**更值得关注的简化**：env VM 跑通后，“在 arm64 guest 里直接跑构建器”成为可能——arm64 目标原生构建，x86_64 目标仍经 Rosetta 容器。这样构建模式的文件协议、`sysemble-vm-agent`、`run` 子命令都可以退役。前提是构建器先支持 `target.arch`（§3.3）。

**L2 boot-check**：macOS 15 起 M3 及以后的芯片支持嵌套虚拟化【外部】。P1-e5 验收记录本机有 10 个 CPU 核心，设备名含 MacBook Air，推断是 M4【推断】。如果成立，guest 内可以用 KVM 做 arm64 目标的启动验证；x86_64 目标仍只能用 TCG（慢但可行）。需要一次 spike 确认。

### 3.7 打包与版本

**现状问题**：

1. **`.app` 不自包含**。`repo_root()` 在编译期固定（`lib.rs:28-30`）；`builder_path()` 只在仓库路径、环境变量 `SYMBLE_BUILDER` 和当前目录下找 `build.sh`（`build.rs:715-739`）；VM 构建把仓库只读挂到 `/work`，要求其中有 `builders/debian/build.sh` 和 `engine/vm/guest/*.sh`（`build.rs:779-797`）。打包脚本不复制这些文件。P1-e5 验收的风险 10 提到了“未在无仓库机器上验证”，但没有指出这是结构性依赖。
2. **bundle 发现顺序优先仓库**（`install.rs:441` 先于 `Resources/engine-vm`）。在本机做的“真实首启安装”测的是仓库里的 bundle，不是 App 自带的。
3. **一个版本号承担两种角色**。`sysemble-vm:0.3.0` 既是构建引擎的宿主镜像，又是 env 的基础镜像。桌面按“已安装的最高版本”选镜像（`engine.rs` `version_is_newer`），所以装上 v3 后构建也会用它。A 给 agent 加了内核命令行条件来隔离两种模式，设计上没问题，但**没有做真实回归**。
4. **升级/回滚**。各版本目录并存、无 GC（每版约 0.9–1.5 GiB）；env 的克隆盘不记录来源版本（§3.4）；bundle 与镜像的对应靠人工（当前 bundle 0.2.0、镜像 0.3.0）。
5. **体积**。v3 实际占用 1.41 GiB（v2 是 711 MiB）。按 v2 的压缩比估算，zstd 后约 470 MiB，App 会到约 670 MiB【估算，未实测】。按 D2 瘦身后（只加 openssh-server 和 git），增量应在几十 MiB 以内【估算】。

**评价**：单 `.app` + zstd 稀疏盘 + 首启安装这套机制本身做得扎实（原子安装、sha256、稀疏解压都有真实测试）。不可持续的是它周围的假设。

**建议**：

- 把 `builders/**`、`engine/runtime/**`、`engine/vm/guest/**` 打进 `Contents/Resources/`，运行时从 App 内解析；仓库路径只在 debug 构建里作回退。发现顺序改为 App 资源优先。
- 镜像清单增加 `disk.sha256` 已有，env 状态目录记录克隆时的 ref 和摘要；不一致时拒绝启动并提示重建。
- bundle 构建脚本从镜像清单读版本并校验一致，不一致就失败。
- Developer ID 见 §11 问题 1。

### 3.8 桌面 / CLI / MCP 的边界

| 入口 | 现在能做 | 缺口 |
|---|---|---|
| CLI | validate、plan、env up/status/down | **没有 build、verify、exec** |
| 桌面 | 读 spec、plan、启动/取消构建、看日志、安装引擎 | 不认识 env；依赖仓库路径 |
| MCP | 无 | — |

建议的边界：**CLI 是唯一的编排入口**，所有命令有 `--json`；桌面和 MCP 都是 CLI/库之上的薄壳。顺序是先 `sysemble build` + `sysemble verify`（在 env 里跑构建器和 boot-check），再谈 MCP。

**P2-f 的三态权限（read/write/destructive）不够**。它描述的是工具的危险程度，没有描述作用范围。至少还需要：工作目录限定、出网策略、每个 env 的工具白名单、命令审计日志。但这些都应排在 exec 和 build 稳定之后；MCP 现在不该启动。Lima 已经自带一组 MCP 工具【外部】，Sysemble 的 MCP 应只暴露它独有的东西：plan、build、verify、evidence。

---

## 4. 在途 P2-a 评审

### 4.1 做得好的地方

- `crates/sysemble-env` 的模块划分（envfile / image / state / keys / exec / launcher / process / manager）职责清楚，`Launcher`、`ProcessTable`、`BackendFactory` 三个注入点让编排逻辑不启动 VM 就能测。
- 远端命令构造逐参数单引号转义，测试覆盖空格、单引号、`$()`、反引号、换行（`exec.rs:73-92`、`:500-509`）。
- 错误模型（`EnvError` 14 个变体 + 退出码映射）与 CLI 的退出码约定一致；失败时附带 `bootstrap.log` 和 `helper.log` 尾部。
- `Serve.swift` 的信号处理（`SIG_IGN` + dispatch source）、优雅关机 20 s 后强制停止、原子写 `state.json` 都是对的。
- bootstrap 脚本可在容器里测试（三个环境变量开关），冒烟覆盖幂等和三条失败路径，并做了真实 SSH 登录。
- 镜像里不带主机密钥，`ssh.socket` 被 mask，`ssh.service` 带内核命令行条件，构建模式不会意外起 sshd。
- 对 v2 镜像给出可读的拒绝信息（`image.rs:294`）。

### 4.2 缺陷清单

| # | 严重度 | 问题 | 证据 | 修复 | 工作量 |
|---|---|---|---|---|---|
| L1 | 高 | **孤儿 VM**。`env.json` 只在 `up` 成功末尾写（`manager.rs:281`）；helper 用 `setsid` 脱离会话（`launcher.rs:82`）。`up` 等待期间被 Ctrl-C 或崩溃，helper 继续跑，`status`/`down` 报“没有这个环境”。再次 `up` 会直接删除 `state.json`（`:187`）并启动第二个 helper，指向同一块克隆盘 | 【推断】 | 启动 helper 后立即写 `env.json`（`state=starting` + pid）；`up` 开头读 `state.json` 的 pid，活着就先停掉或拒绝 | 0.5 人日 |
| L2 | 高 | **pid 复用误杀**。判活只有 `kill(pid, 0)`（`process.rs:49`）。宿主重启后 `env.json` 仍写 running，pid 若被别的进程占用：`up` 会当成“已在运行”直接返回一个不存在的环境（`:168-176`）；`down` 会对它发 SIGTERM，60 s 后 SIGKILL（`:335`、`:346`） | 【推断】 | 判活时同时核对 `state.json` 的 `pid` + `boot_id`，并确认进程是 `sysemble-vm serve`（`ps -o command=` 或 `proc_pidpath`） | 0.5 人日 |
| L3 | 高 | **克隆盘与镜像脱钩**。见 §3.4。幂等判断也只比较 `env.yaml` 和 spec 的哈希，不含镜像 | `Serve.swift:172-174`、`manager.rs:168-171` | 状态目录写 `base.json`（ref + `disk.sha256`）；不一致时报错并给出重建办法；镜像摘要并入幂等判断 | 0.5 人日 |
| L4 | 中 | **MAC 随机**。见 §3.4 | `VZVM.swift:236-237` | 每个 env 生成并持久化一个本地管理 MAC，传给 helper | 0.5 人日 |
| L5 | 中 | **锁的回收有竞态**。两个进程同时看到陈旧锁，各自删除再创建，可能都认为自己持有 | `state.rs:380-415` | 改用 `flock`（进程退出自动释放，无需回收逻辑） | 0.25 人日 |
| L6 | 中 | 登录目录是 `/home/dev` 而非 `/work` | B 报告 | 镜像加 `/etc/profile.d/sysemble-workdir.sh`：交互式登录且 `/work` 已挂载时 `cd /work` | 0.25 人日 |
| L7 | 中 | env 变量名未校验 | `exec.rs:86` | 见 §3.5 | 0.1 人日 |
| L8 | 中 | exec 超时不杀远端进程 | `exec.rs:257-275` | 见 §3.5；可随 P2-b | 0.25 人日 |
| L9 | 低 | `status` 不探测 SSH，IP 失效时仍报 running | `manager.rs:288-318` | 加 `--probe` 选项或在输出里标注“未探测” | 0.25 人日 |
| L10 | 低 | helper 无 power assertion | `Serve.swift`、`Runner.swift` | `ProcessInfo.beginActivity`；同时解决 P1 的构建耗时波动 | 0.25 人日 |
| L11 | 低 | guest 可写 control 目录，`ip.txt` 决定宿主 SSH 连向哪里 | 设计 | 校验 IP 落在 VZ NAT 网段内 | 0.1 人日 |

**这些是“小修”还是契约问题？** L6、L7 是小修。helper 发现依赖 `SYSEMBLE_VM_HELPER` 本身没问题（有同级目录和 `.app` 布局两个回退），真正的问题是 §3.7 的打包。L1–L3 不是契约问题，但它们决定 `env.json`/`state.json` 里要多存什么，所以应在合并前定，否则合并后就是状态文件的兼容问题。

### 4.3 测试覆盖

| 失败路径 | 是否覆盖 | 测试 |
|---|---|---|
| bootstrap 写 `failed` | 是 | `up_reports_the_guest_bootstrap_failure` |
| helper 提前退出 | 是 | `up_reports_a_helper_that_exits_early` |
| 就绪超时（退出码 4） | 是 | `up_times_out_with_exit_code_four`、CLI `env_up_timeout_exits_4` |
| SSH 不健康 | 是 | `up_reports_unhealthy_ssh` |
| 旧镜像（无 `dev` 段）拒绝 | 是 | `rejects_a_v2_manifest_without_a_dev_section` |
| 重复 up（幂等）、配置变化拒绝 | 是 | `up_is_idempotent…`、`up_rejects_a_configuration_change_while_running` |
| 重复 down、SIGTERM 无效升级 SIGKILL | 是 | `down_stops_the_helper_and_is_idempotent`、`down_escalates_to_sigkill…` |
| stale 状态 | 是 | `status_reports_running_stopped_and_stale` |
| exec 截断、超时、非零、255 | 是 | `exec.rs` 用假 ssh 脚本 |
| **`up` 中途被打断后的残留** | **否** | — |
| **pid 被无关进程复用** | **否** | — |
| **镜像变了但克隆盘还在** | **否** | — |
| **IP 变化** | **否** | — |
| **密钥轮换**（换 `ssh.key` 后再 up） | **否** | bootstrap 侧支持，宿主侧无测试 |
| **并发 up/down 抢锁** | 部分 | 只测了“活锁拒绝”和“陈旧锁回收”，没测竞态 |
| Swift `serve` 的行为 | 仅静态 | `vm_test.sh` 新增 13 项都是参数/源码 grep；真实行为只有一次 E2E |

单测数量充足，缺的恰好是 §4.2 高严重度的那几条——这不是巧合，没想到的场景既没实现也没测试。

### 4.4 集成债

| 项 | 性质 | 处理 |
|---|---|---|
| A10 失败 | **不只是允许列表**。A10 检查的是“未提交改动是否落在允许目录”，提交后工作区干净就必然通过；而且 `acceptance/run.sh` 根本不在 CI 里。真正暴露的是它把 `spec/` 和 `examples/` 写成冻结目录（`run.sh:541`），这条规则在 P2 已经过时 | 删除“冻结目录”判断，保留“运行前后工作区不变”；兼容性改由“旧示例仍通过校验”来保证（`validate.py` 已在做）。并把 acceptance 加进 CI |
| CI `vm-image` 未加 `--smoke` | 机械改动 | 改 `ci.yml` |
| 根 workspace 的 clippy/fmt 不在 CI | 新 crate 5,590 行没有静态门禁 | `rust` job 加两步 |
| shell 单测不在 CI | 约 9,657 行测试只在本机跑 | 新增一个 job 跑 `builders/debian/tests`、`tools/tests`、`bundle_test.sh` |
| 文档漂移 | P2 workplan 仍写 `dev.profile`/`dev.image`、`sysemble-dev:0.3.0`、`pgrep -fl sysemble-agent`（`:37`、`:78-79`、`:144`、`:278`）；ADR 0003 `:133` 同 | 随 D3 一并改 |
| bundle 0.2.0 vs 镜像 0.3.0 | `--verify` 只查包内自洽，所以仍通过 | 合并时在 HANDOVER 标明；重打放在 D2 之后 |

### 4.5 体积与镜像内容

把 rustc/cargo/build-essential 放进基础镜像有三个问题：所有只用构建功能的人多背约 770 MiB；Debian trixie 的 rustc 是 1.85.1，宿主是 1.100，差距只会越来越大；工具链版本被绑死在引擎 VM 的版本号上。D2 的方向正确。

D2 落地时有一个需要先验证的点：**dev 用户用 rootless podman 跑工具链容器**。这需要 `uidmap`、`passt`（或 `slirp4netns`）、uid 501 的 subuid/subgid 范围，以及 `--userns=keep-id` 下 `/work`（virtiofs）的属主是否仍然正确【未验证】。在它验证之前，P2-a 的验收不应依赖任何语言工具链——基础环境的验收用 `git --version`、`/work` 读写和属主就够了。

---

## 5. 可行性矩阵

| 能力 | 现有证据 | 主要风险 | 建议 |
|---|---|---|---|
| macOS 上 SSH 直连 env | 【报告】一次 E2E | IP 漂移、休眠、多 VM、VPN 均未测 | **P2**：修 L1–L4 后补休眠/多 env 实测 |
| `env exec` | 后端已有，无 CLI | 流式输出、远端超时 | **P2-b**，合并后立即做 |
| 在 env 里跑构建器（`sysemble build`） | 无 | guest 内需要 root（mmdebstrap、loop 设备）；dev 无 sudo | **P2**，最高价值：需要一个受控的提权路径（例如只允许经 podman 特权容器跑引擎镜像） |
| x86_64 镜像构建（Rosetta） | 【报告】223–435 s，minimal 规格 | 桌面类规格（KDE，数百个包）耗时未测，可能到 20–40 分钟；swap/调度波动 | **P2**：补 power assertion 后测 XFCE/KDE 规格 |
| L2 boot-check（VM 内启动验证） | 无 | x86_64 只能 TCG；嵌套虚拟化取决于芯片 | **P2**：一次 spike |
| 可复现构建（pin 生效） | 无 | 需接 snapshot.debian.org；构建时间戳 | **P2**（两个月内） |
| 证据导出（SBOM/摘要/来源） | 无 | 范围容易膨胀 | **P2**：v0 只做包清单（CycloneDX）+ 产物摘要 + spec/plan 摘要；签名 P3 |
| 工具链经 OCI（D2） | 无 | rootless podman + virtiofs 属主 | **P2**：先 spike |
| `env reset` | 无 | 无快照，只能删盘重克隆 | **P2**，简单 |
| 端口转发 | 无；guest IP 可直连 | — | **不做**（D1） |
| vsock 后端 | 无 | — | **不做**，除非出现硬需求 |
| MCP | 无 | 权限模型、与 Lima 重叠 | **P3**：CLI 稳定后做薄封装 |
| profile 目录（5 个） | 无 | 长期维护负担 | **不做**（D2） |
| `.app` 跨机分发 | 本机可用 | 仓库路径依赖、无 Developer ID | **P2**：自包含修复；证书见问题 1 |
| CI 覆盖 VZ 路径 | 无 | 公共仓库 + 自托管 runner 的安全性 | **P2**：见 §8 |
| arm64 目标 | 无（构建器无分支） | GRUB/内核包/EFI 名都要改 | **P3** |
| Linux 宿主的 env | 无 | — | **P3**：容器后端或 Lima |
| Windows 宿主 | 未验证 | 全新一套 | **P3 或不做** |
| Windows 应用层（Wine/RemoteApp/Looking Glass） | 仅 spec 字段 | 与新定位无关 | **不做**，从 README 移除 |
| L0/L3/L4 base（Alpine、remaster、LFS） | 仅枚举值 | 每个都是一套构建器 | **不做**，从 README 移除 |
| GPU/USB 直通 | 无 | VZ 不支持通用直通 | **不做** |
| 气隙/离线构建 | 无；依赖在线源 | 需本地镜像源 | **P3**，有真实用户再说 |
| 硬件闭环 / HIL | 无 | 无硬件、无用户 | **不做**（伪需求） |

---

## 6. 替代方案对比

### 6.1 方案

| 方案 | 做法 | 得到什么 | 失去什么 | 迁移成本 |
|---|---|---|---|---|
| **A. 现路线**（全栈自研） | 自研 VZ helper、bootstrap、env 运行时、构建器、打包 | 完全可控；零外部依赖；已有可运行代码 | 五套技术栈单人维护；运行时与 Lima 等重复建设 | 0 |
| **B. Lima 作运行时** | `sysemble env` 变成 `limactl` 的薄封装，或直接让用户用 Lima；Sysemble 只做 spec/build/verify | 免费得到 Linux/Windows 宿主、端口转发、快照、文件排除、MCP；有社区维护 | “单 `.app` 零依赖”不再成立（需装 Lima）；构建模式的 VZ helper 仍要保留或迁移 | 中：env 约 5,600 行 Rust + 664 行 Swift 大部分作废；1–2 周 |
| **C. devcontainer.json 作运行时契约** | 不自造 `env.yaml`，读 `devcontainer.json`，在 guest 的 podman 里起容器 | 复用现成规范和大量现成镜像/feature；IDE 天然支持 | 规范面很宽，只能实现子集；VM 级资源（CPU/内存）不在规范里，仍需少量自有配置 | 中：与 D2 方向一致，可渐进 |
| **D. 远程 Linux 构建机** | Mac 只做客户端，构建和 boot-check 在一台 x86_64 Linux 上跑 | 原生速度、KVM、真正的启动验证；CI 本来就是这个形态 | 违背本地优先；需要用户有第二台机器或云主机 | 低：`ExecBackend` 加一个指向任意 SSH 主机的实现即可 |
| **E. mkosi 替换 bash 构建器** | 构建器内部改为生成 mkosi 配置并调用 | 直接得到 LUKS、UKI、签名、多发行版、可复现相关能力；少维护约 3,500 行 bash | `builders/**` 的“冻结契约”要重谈；安装器、live ISO 的现有逻辑要迁移；mkosi 版本演进快 | 高：2–4 周，且要重跑全部 smoke |
| **F. Apple container** | 用 `container machine` 提供环境 | 系统级支持 | 仅 macOS 26；内存不回收；项目尚新【外部】 | 观望 |

### 6.2 取舍

- **不建议现在切到 B**。VZ helper 只有约 2,900 行且已经能用，它同时支撑构建模式和打包；切换的收益主要在 Sysemble 已决定不做的功能上（端口、Windows、MCP）。但 D1 的含义是“helper 到此为止”：以后凡是 Lima 已有的运行时功能，默认答案是不做或接 Lima。
- **C 与 D2 应该合流**。D2 说“复用 OCI/devcontainer 镜像”，那 `env.yaml` 里将来描述工具链的字段就应该直接是一个 OCI 镜像引用或一个 `devcontainer.json` 路径，而不是 Sysemble 自己的 profile 枚举。
- **D 值得作为第二个 `ExecBackend`**。成本很低，而且能立刻解决 L2 boot-check 和桌面规格构建耗时两个难题。它不替代本地路径，是给有 Linux 机器的人一个更快的选项。
- **E 是最大的潜在简化，也是最大的重构**。在 buildspec→构建器落差补齐之前不应启动；但补齐时每加一个功能（LUKS、UKI、Secure Boot）都应先问“mkosi 是不是已经做了”。建议 P3 做一次有时间上限的评估。

### 6.3 自研 / 复用 / 购买

| 能力 | 建议 | 理由 |
|---|---|---|
| spec 模型、plan、校验 | 自研（保留） | 核心差异化，质量好 |
| boot-check / install-check | 自研（保留） | 少见且已验证；是“验证”定位的根基 |
| Debian 构建器 | 自研（保留），P3 评估 mkosi | 已能用；但别再往 bash 里加大功能 |
| VZ helper | 自研（冻结范围） | 小、可控；不再扩展 |
| env 运行时 | 自研（最小集） | up/down/status/exec/reset 即止 |
| 工具链 / profile | **复用** OCI、devcontainer | D2 |
| 端口转发、快照、文件排除、跨平台运行时 | **复用** Lima（需要时） | D1 |
| SBOM 生成 | **复用**（如 syft，或 `dpkg-query` 转 CycloneDX） | 不值得自写 |
| 签名 / provenance | **复用** cosign、in-toto 格式 | P3 |
| MCP SDK | **复用** 官方 SDK | P3 |
| 代码签名与公证 | **购买** Apple Developer Program | 分发的唯一正路 |
| CI 的 Mac 真机 | 自托管（自己的机器）或购买托管 Mac | 见 §8 |

---

## 7. 风险清单（按严重度）

### 严重

| # | 类别 | 风险 | 说明 | 缓解 |
|---|---|---|---|---|
| R1 | 产品 / 信誉 | **对外描述与实现不符** | README `:21`、`:27`、`:30-33`、`:45-46` 以现在时描述三端运行、对话生成 spec、每个产物都启动验证、Windows 应用、签名 SBOM、约 20 个工具的 MCP、SQLite 证据库——均不存在。公开仓库，这是最容易被外人第一眼否定的地方 | §10；P0 重写 README |
| R2 | 技术 | **spec 被静默部分执行** | §3.3。用户写了 LUKS、用户、固定源，得到的镜像没有这些，也没有任何提示 | `plan` 输出 unimplemented 警告；arch 不匹配报错 |
| R3 | 安全 | **env 不是沙箱却容易被当成沙箱** | 仓库读写挂载含 `.git`：guest 内进程可写 `.git/hooks`、`.git/config`，宿主下次执行 git 即运行其内容。出网经 NAT 不受限，guest 可访问宿主网桥地址和局域网。ADR 0003 `:148` 写“host-only 网段”，实际是 NAT | 文档明确“不是安全边界”；默认把 `.git` 以只读方式单独处理或提供 `repo.access: ro`；出网策略列为后续 |
| R4 | 协作 / 安全 | **执行侧自动批准 + 持有 push 权限** | BATON.md §5：Harness 审批默认 `allow`。用户已同意由 DeepSeek 推送（它有完整 GitHub 登录态）。一条写错边界的任务就可能直接改写远端 | 推送只走专用 session，只执行主脑给出的精确命令清单；禁止 `--force`；`main` 开分支保护；或改走 PR |
| R5 | 工程 | **VZ 路径无 CI，证据来自实现者** | P2-a 的全部价值路径（serve → bootstrap → SSH）只有一次由实现 session 自己跑的 E2E | 独立验收（C）；一条命令可重跑的 E2E 脚本；自托管 runner |
| R6 | 交付 | **`.app` 不自包含** | §3.7 | 打包构建器；资源优先 |

### 高

| # | 类别 | 风险 | 缓解 |
|---|---|---|---|
| R7 | 工程 | P2-a 生命周期缺陷 L1–L3（孤儿 VM、误杀、盘镜像脱钩） | 合并前修 |
| R8 | 组织 | **单人 + 8 天 + 5.7 万行 agent 代码**。没有人逐行读过全部代码；验收报告也是 agent 写的。五种技术栈（Rust、Swift、bash、Tauri/JS、镜像构建） | 收窄范围（D1/D2）；把 shell 测试纳入 CI；关键路径保留人工抽查 |
| R9 | 交付 | 无 Developer ID，跨机被 Gatekeeper 拦截 | §11 问题 1 |
| R10 | 产品 | **用户为什么要换**。已有 devcontainer/OrbStack/Lima 的人换到 Sysemble env 得不到新东西 | D1：不争这个场景；只面向“要构建并验证系统镜像”的人 |
| R11 | 技术 | 构建产物未启动验证（L2）却写着 `boot.mode=uefi` | L2 boot-check spike |
| R12 | 合规 | 军用/特殊设备定位无任何支撑（无 SBOM 代码、无用户、无评估方接触） | D1 已定删除 |

### 中

| # | 类别 | 风险 | 缓解 |
|---|---|---|---|
| R13 | 技术 | DHCP 租约累积、IP 漂移、休眠后失联 | 持久 MAC；power assertion；实测 |
| R14 | 技术 | 镜像版本并存无 GC；每个 env 一块最大 12 GiB 的稀疏盘；构建克隆盘留在输出目录 | `env reset`/`env rm`；GC |
| R15 | 技术 | Rosetta 依赖 | 据报道 Linux VM 场景继续支持【外部】；保留 QEMU user-mode 兜底 |
| R16 | 合规 | App 内分发 Debian 磁盘镜像即分发 GPL 等许可的二进制，可能有提供源码或书面要约的义务 | **不作结论**；对外分发前请懂许可的人确认 |
| R17 | 工程 | TUI smoke flake、macOS runner 排队、`api.github.com` DNS 偶发失败 | 已记录；flake 不放宽断言 |
| R18 | 协作 | 跨 session 契约由主脑手写，容易自相矛盾 | 本轮已发生一次：我给 A 的 spec 要求 home 为 `/home/dev`，给 B 的验收要求登录即 `/work`。契约应写成一份共享文件，两边引用同一处 |
| R19 | 协作 | 执行链路的可靠性 | 本轮观察到：一次 DeepSeek 传输错误使 run 标记为 failed（实际代码已写完）、一次设备断连、`dsh_read_session` 偶发报错。长任务需要可恢复的检查点和不依赖模型自述的证据 |
| R20 | 产品 | 一周内定位已经转过一次（Windows 应用桌面 → AI 环境平台），今天又收窄一次 | 把定位写进 README 并保持至少一个里程碑不动 |

---

## 8. 建议

工作量单位是“人日”，按 agent 执行 + 主脑审阅估算。负责人：用户 / 主脑 / A（镜像 session）/ B（运行时 session）/ C（验收 session）。

### P0（立即，合并 P2-a 之前或同时）

| # | 事项 | 工作量 | 影响 | 负责人 |
|---|---|---|---|---|
| P0-1 | 落实 D3：`dev.env` 移出 `sysemble-core`，`env.yaml` 瘦身（§9.2） | 0.5 | 高 | B |
| P0-2 | 落实 D2：镜像去掉 rustc/cargo/build-essential，清单去掉 `toolchain`，加登录目录脚本（§9.1） | 0.5 | 高 | A |
| P0-3 | 修 L1、L2、L3、L7；顺手修 L4、L5 | 2 | 高 | B |
| P0-4 | v3 镜像构建模式真实回归（`real_vm`） | 0.1 | 高 | 主脑下发，B 执行 |
| P0-5 | CI：`vm-image` 加 `--smoke`；`rust` job 加 clippy/fmt；A10 去掉冻结目录判断 | 0.5 | 中 | 主脑 |
| P0-6 | 文档同步：P2 workplan、ADR 0003（契约段、“host-only”措辞、删军用节）、HANDOVER（标明 App 不含 env、bundle 0.2.0） | 0.5 | 中 | 主脑 |
| P0-7 | 独立验收 P2-a（更新后的检查项，见 §9.4） | 0.5 | 高 | C |
| P0-8 | 推送护栏：专用 session、精确命令、分支保护 | 0.1 | 高 | 用户 + 主脑 |

### P1（两周内）

| # | 事项 | 工作量 | 影响 | 负责人 |
|---|---|---|---|---|
| P1-1 | **README 重写**：只写已实现的；未实现的统一放“规划”一节（§10） | 0.5 | 高 | 主脑起草，用户定稿 |
| P1-2 | `plan` 输出 unimplemented 警告；arch 不匹配报错 | 1 | 高 | B |
| P1-3 | P2-b：`env exec`（流式输出、远端超时、ControlMaster、`--json`） | 2 | 高 | B |
| P1-4 | 可重跑的 E2E：`tools/env-e2e.sh`（up → exec → 属主 → down → 再 up），产出 JSON 证据 | 1 | 高 | B |
| P1-5 | 自托管 runner：本机注册为 GitHub runner，新 job 只在 `workflow_dispatch` 和 `push` 到 `main` 时触发，**不响应 `pull_request`** | 0.5 | 高 | 用户 + 主脑 |
| P1-6 | `.app` 自包含：构建器和 guest 脚本进 Resources；发现顺序资源优先 | 1.5 | 高 | 桌面 session |
| P1-7 | 用瘦身后的 v3 重打 bundle 和 `.app`；脚本校验 bundle 与镜像版本一致 | 0.5 | 中 | A |
| P1-8 | CI 新增 shell 测试 job 和 acceptance job | 0.5 | 中 | 主脑 |
| P1-9 | helper 加 power assertion；补休眠/唤醒、两个 env 并存的实测 | 1 | 中 | B |

### P2（两个月内）

| # | 事项 | 工作量 | 影响 | 负责人 |
|---|---|---|---|---|
| P2-1 | **`sysemble build` / `sysemble verify`**：CLI 在 env 里跑构建器和 boot-check（先解决 guest 内的受控提权） | 5 | 很高 | B |
| P2-2 | L2 boot-check spike：嵌套虚拟化是否可用；x86_64 用 TCG 的耗时 | 1 | 高 | B |
| P2-3 | 构建器落实 `system.users`、`system.hostname`、`locale`、`timezone` | 3 | 高 | 构建器 session |
| P2-4 | `base.pin` 生效（快照源）+ 两次构建摘要对比 | 3 | 高 | 构建器 session |
| P2-5 | 证据 v0：包清单（CycloneDX）+ 产物/spec/plan 摘要 + 引擎镜像摘要，一个 JSON | 3 | 高 | B |
| P2-6 | 工具链经 OCI 的 spike（rootless podman + `/work` 属主），通过后定 `env.yaml` 的工具链字段 | 2 | 中 | A + B |
| P2-7 | `env reset` / `env rm` / 旧镜像版本 GC | 2 | 中 | B |
| P2-8 | Developer ID + 公证流水线（取决于问题 1）；统一 bundle id | 2 | 中 | 用户 + 桌面 session |
| P2-9 | 远程 Linux 主机作为第二个 `ExecBackend` | 2 | 中 | B |
| P2-10 | 桌面规格（XFCE/KDE）经 engine-in-VM 的耗时实测 | 0.5 | 中 | B |

### P3（以后，有真实需求再做）

| 事项 | 触发条件 |
|---|---|
| MCP（薄封装：plan/build/verify/evidence） | CLI 的 build/verify 稳定 |
| mkosi 评估（限时 3 天） | 要加 LUKS/UKI/Secure Boot 之前 |
| arm64 目标 | 有人要给 arm64 板子或云主机出镜像 |
| Linux 宿主的 env（容器或 Lima） | 有 Linux 用户 |
| 签名、provenance、OCI 发布 | 有第二个使用者 |
| Windows 宿主 | 有 Windows 用户且前面都稳定 |
| 构建模式（`run` + agent）退役 | `sysemble build` 经 env 跑通 |

### 现在应该停止 / 简化 / 补前置

**停止**：军用/特殊设备叙事；Windows 应用层、L0/L3/L4 base 的对外描述；自建 profile 目录；端口代理、vsock、FUSE、GUI env 面板；在实现之前往 schema 里加字段；对没有消费者的接口用“冻结”一词。

**简化**：`env.yaml` 到最小集；镜像回到“构建引擎 + sshd”；五层模型改成三段加工作台；helper 功能到此为止。

**补前置**：README 说实话；`plan` 说实话；VZ 路径的可重跑证据；`.app` 自包含；CLI 有 build。

---

## 9. 对 P2-a 的具体修改（可直接变成任务）

### 9.1 P2-a1（镜像，A session）

| # | 任务 | 验收 |
|---|---|---|
| A-1 | `GUEST_INCLUDE` 去掉 `build-essential,rustc,cargo`，保留 `openssh-server,git`（`in-container-build.sh:56`） | 镜像实际占用回到约 750–800 MiB；包数约 210–215 |
| A-2 | 清单 `dev.toolchain` 改为只记录 `git` 和 `sshd` 版本，或整段移除；`build-image.sh --verify` 和 `image_test.sh` 同步 | `--verify` 通过；测试不再断言 rustc |
| A-3 | 新增 `/etc/profile.d/sysemble-workdir.sh`：交互式登录、`/work` 是挂载点时 `cd /work` | 冒烟断言文件存在且内容正确；真实 E2E `ssh … pwd` 输出 `/work`；非交互 `ssh … pwd` 仍是 home |
| A-4 | 删除 bootstrap 里的 `SetEnv CARGO_TARGET_DIR`（`sysemble-bootstrap:278`）。工具链不在基础镜像里，这条配置属于将来的工具链层 | sshd 配置只剩 6 项；`sshd -t` 通过 |
| A-5 | bootstrap 遇到“用户已存在但 uid/gid 不同”时，错误信息提示删除该 env 的克隆盘 | 冒烟覆盖 |
| A-6 | diskcheck 去掉 rustc 检查；README 的体积数字用新实测值 | 文档与实测一致 |

A 不需要改 control 协议和清单的其余字段。

### 9.2 P2-a2（运行时，B session）

**契约（D3）**：

```yaml
# env.yaml — sysemble/env/v1（最小集）
apiVersion: sysemble/env/v1
name: dev                      # ^[a-z][a-z0-9-]{0,31}$
runtime: vm                    # 可省略，默认 vm
image: sysemble-vm:0.3.0       # 可省略；ref 或目录路径；默认取当前内置版本
spec: buildspec.yaml           # 可选：这个环境是为构建哪个 spec 服务的（只记录路径和摘要）
repo:
  path: .                      # 相对 env.yaml；挂到 /work，读写
resources:
  cpus: 4                      # 1–8
  memory_mb: 8192              # 2048–16384
ssh:
  key: null                    # 可省略：按环境生成
```

- 删除：`ports`、`idle_timeout_minutes`、`evidence`、`resources.disk_gb`、`repo.access`、`repo.mount`、`ssh.user`（固定为 `dev`，由镜像清单给出）。
- `profile` 暂不进 v1。D2 之后“profile”的含义要等 P2-6 的 spike 才能定（很可能是一个 OCI 引用），现在加进去等于再冻结一个未实现字段。这是对 D3“直接写 profile/image”的一处收窄，理由同 D3 本身。
- JSON 输出同步删除 `ports`、`profile`；`spec`、`spec_sha256` 在未指定时为 `null`。

| # | 任务 | 验收 |
|---|---|---|
| B-1 | 回退 `sysemble-core` 的全部改动（`DevEnv`、`EnvProfile`、`is_image_ref` 导出、相关测试）和 `spec/buildspec.schema.json` 的改动；`is_image_ref` 挪进 `sysemble-env`（`image.rs`、`envfile.rs` 在用） | `git diff HEAD -- crates/sysemble-core spec/buildspec.schema.json` 为空；桌面 93 通过不变 |
| B-2 | `envfile.rs`、`spec/env.schema.json`、`image.rs` 按上面的最小集重写；镜像解析顺序：`--image-dir` > `env.yaml image` > 内置默认 | 每条校验规则有正反例；未知字段（包括被删的 `ports` 等）报错 |
| B-3 | `examples/dev-rust` 改为 `examples/env-basic`：只有 `env.yaml`、一个小脚本和 README；不带 buildspec | `validate.py` 通过；README 步骤可照做 |
| B-4 | L1：启动 helper 后立即写 `env.json`（`state=starting`、pid）；`up` 开头检查 `state.json` 的 pid | 新单测：模拟 `up` 在等待中被打断，随后 `status` 能看到、`down` 能停掉、再次 `up` 不会起第二个 helper |
| B-5 | L2：判活核对 `state.json` 的 `pid`+`boot_id` 以及进程命令行 | 新单测：pid 存活但不是 helper 时，`status` 报 stale，`down` 不发信号 |
| B-6 | L3：状态目录写 `base.json`（ref、`disk.sha256`）；`serve` 或 manager 在复用克隆盘前比对；镜像摘要并入幂等判断 | 新单测：换镜像后 `up` 报错并提示处理办法 |
| B-7 | L4：每个 env 生成并持久化 MAC；`serve` 新增 `--mac`，设置 `VZMACAddress` | `vm_test.sh` 静态断言；真实 E2E 两次 `up` 的 guest IP 相同 |
| B-8 | L5：锁改用 `flock` | 现有锁测试改写后通过 |
| B-9 | L7：env 变量名校验 | 单测覆盖非法键 |
| B-10 | L11：校验 `ip.txt` 在 `192.168.64.0/24`（或从宿主网桥读网段） | 单测 |
| B-11 | 真实 E2E 重跑（瘦身镜像）：见 §9.4 的检查项 | 原样输出进报告 |

### 9.3 主脑

| # | 任务 |
|---|---|
| O-1 | 把 A/B 共用的契约写成一份文件（建议 `docs/plan/P2-a-contract.md`），两边的任务都引用它，避免再出现 R18 |
| O-2 | `ci.yml`：`vm-image` 加 `--smoke`；`rust` 加 clippy、fmt |
| O-3 | `tests/acceptance/run.sh`：去掉冻结目录判断，允许列表加 `crates/sysemble-env/*`、`examples/*`、`spec/*`、根 `Cargo.toml` |
| O-4 | 文档：P2 workplan §3、§6；ADR 0003 §4.2–4.7（删）、§5、§6；HANDOVER §9、§10 |
| O-5 | 下发 `real_vm` 回归；审阅 diff；组织提交（建议拆三个提交：镜像、运行时、CI+文档） |
| O-6 | 推送经专用 session，命令逐条给定，推送后盯 11 个 job |

### 9.4 P2-a3（独立验收，C session）检查项

1. `env up`（带 `--image-dir`，以及装到默认路径后不带）到 SSH 可用的耗时。
2. `ssh … pwd`（交互）为 `/work`；`whoami` 为 `dev`；`id` 的 uid/gid 等于宿主。
3. 宿主和 guest 互建文件，属主两边都正确。
4. guest 内 `pgrep -a sysemble` 为空（**不是** `pgrep sysemble-agent`，后者匹配不到任何东西）。
5. `status --json` 字段齐全；`down` 后 helper 进程消失、克隆盘保留；再 `down` 幂等。
6. 再次 `up` 的 guest IP 与上次相同（验证持久 MAC）。
7. 打断测试：`up` 等待期间 Ctrl-C，然后 `status`、`down`、`up`。
8. 用 v2 镜像目录 `up` 被拒绝；换镜像后复用旧盘被拒绝。
9. **构建模式回归**：`real_vm` 用 v3 镜像通过，guest 日志里有 agent、没有 sshd。
10. 重跑根 workspace、桌面、`vm_test`、`image_test --docker --smoke`、acceptance。

### 9.5 合并前最小清单

- [ ] A-1 至 A-4（镜像瘦身 + 登录目录）
- [ ] B-1 至 B-3（契约按 D3）
- [ ] B-4、B-5、B-6（L1–L3）
- [ ] B-9（L7）
- [ ] 瘦身镜像下的真实 E2E（B-11）
- [ ] 构建模式真实回归（v3 + `real_vm`）
- [ ] C 的独立验收报告 `docs/acceptance/P2-a.md`
- [ ] `ci.yml`：`--smoke`、clippy、fmt
- [ ] A10：去掉冻结目录判断
- [ ] P2 workplan 与 ADR 0003 同步 D1–D3
- [ ] HANDOVER 标明：bundle/.app 仍是 0.2.0，不含 env
- [ ] 推送护栏就位

B-7（MAC）、B-8（flock）、B-10 建议一起做，但不阻塞合并。

**P2-b 是否开始**：合并后立即开始。**bundle/.app 重打是否先于 P2-b**：不必先于，但应并行，且必须在 P1-6（自包含）之后；否则重打出来的 App 还是只能在本机用。

---

## 10. 对外表述与禁语

### 可以说（有证据）

- “用一份声明式 spec 在本机构建 Debian 系统镜像、live ISO 和安装器，并在 QEMU 里做启动断言。”（CI 四个 smoke job）
- “在 Apple Silicon Mac 上不装 Docker 也能构建 x86_64 镜像（经 Virtualization.framework 和 Rosetta）。”——需加“目前仅在开发机上验证”。
- “提供可通过 SSH 进入的 Linux 工作环境，用于构建和验证。”——P2-a 合并并经独立验收之后。
- “早期原型 / v0.0.x / 单人项目。”
- “规划中：证据导出、可复现构建、MCP 接口。”——必须带“规划中”。

### 需要改写

| 现表述 | 问题 | 改为 |
|---|---|---|
| “面向 AI 的 Linux 开发环境供给与验证平台” | “平台”“供给”暗示通用环境产品，与 D1 不符 | “可被 agent 驱动的 Linux 系统镜像构建与验证工具” |
| “runs on Windows, macOS, and Linux”（README `:21`） | Windows 未验证，Linux 桌面未验证 | “目前在 Apple Silicon macOS 上开发和验证；构建器在 Linux CI 上运行” |
| “Every artifact is booted in QEMU”（`:30`） | VM 路径的产物没有启动验证 | “CI 构建的产物会启动验证；Mac 本地构建的产物暂未验证” |
| “single `.app`，无需其他依赖” | 依赖编译机的仓库路径 | 修复前不提；修复后加“未公证，需手动放行” |
| “5 秒起环境” | 量的是到 SSH | 可以提，但写明口径，不作为卖点 |
| “可复现” | pin 未生效 | “plan 是确定性的；构建的可复现在规划中” |
| “沙箱”“隔离环境” | 不是安全边界 | “独立的 Linux 虚拟机；不提供安全隔离保证” |
| “host-only 网段”（ADR 0003 `:148`） | 实为 NAT，guest 可出网 | “VZ NAT 网段；宿主可直连 guest，guest 可访问外网” |

### 不能说

- README `:27` 对话生成 spec、`:31` Windows 应用四模式、`:32` 签名 spec 与 SBOM、`:33` MCP 约 20 个工具、`:45-46` 引擎守护进程与 SQLite 证据库、`:103` 起的 bundle 与 `sysemble verify`——全部不存在，应移到“规划”或删除。
- L0–L4 base 谱系、LFS、Alpine/Arch/Fedora/Nix 后端——只有枚举值。
- 任何“军用”“军规”“认证”“合规”“等保”“气隙可用”“硬件闭环”的说法。ADR 0003 §4.7 的禁语规则本身写得对，但 §4.2 的角色表把十类能力以现在时列为“Sysemble 的价值”，其中没有一项有实现。按 D1 整节删除，最多保留一句：“证据导出（SBOM、摘要、来源）在规划中，不构成任何认证结论。”
- “安全”“加固”作为产品属性——`security.hardening` 目前只多装一个包。
- “团队可用”“可分发”——未公证，且 R16 未确认。

本评审不对认证、HIL、EMC、出口管制、密级作任何结论；上面只判断“现有证据能支撑什么措辞”。

---

## 11. 需要用户拍板的问题

D1–D3 已定。还有以下五个：

**问题 1：现在买 Apple Developer Program 吗？**
推荐：**暂不买**，等 P1-6（`.app` 自包含）完成、在第二台 Mac 上手动放行验证通过后再买。理由：现在即使公证了，App 换台机器也跑不起来；证书解决不了这个。在此之前的现实分发路径是“源码构建”和“右键打开 / `xattr`”，面向的也只是愿意折腾的早期使用者。代价：两个月内没有可以直接发给别人的安装包。

**问题 2：把你自己的 Mac 注册成 GitHub 自托管 runner 吗？**
推荐：**注册，但严格限制触发**——只响应 `workflow_dispatch` 和对 `main` 的 push，不响应 `pull_request`。公共仓库上让外部 PR 触发自托管 runner 等于让陌生人在你的机器上执行代码。代价：你的机器要常开才有 VZ 回归；不开的时候 VZ 路径仍无 CI。备选是每次合并前手动跑 `tools/env-e2e.sh` 并把输出贴进验收文档。

**问题 3：README 现在就重写，还是等 P2-a 合并后？**
推荐：**现在**，与 P2-a 合并同一批推送。它是公开仓库的门面，也是 R1。改动只是删减和挪到“规划”一节，不依赖任何代码。代价：README 会显得比现在“小”很多——这正是目的。

**问题 4：Windows 应用层、L0/L3/L4 base、团队 bundle 这些原始设想，正式放弃还是保留为远期？**
推荐：**从 README 和 roadmap 移除，buildspec schema 里的字段保留但由 `plan` 报 unimplemented**。删 schema 字段会破坏 `sysemble/v1` 和现有示例，不值得；但继续在门面上展示它们会让人误判项目范围。ADR-0003（Windows 模式）、ADR-0004（团队 bundle）标为“搁置”。代价：项目的原始卖点（“Windows 软件像本地软件一样打开”）不再出现在对外材料里。

**问题 5：由 DeepSeek 推送，护栏用哪一种？**
推荐：**专用推送 session + 精确命令清单 + `main` 分支保护（禁止 force push）**。主脑给出逐条的 `git add <具体路径>`、`git commit -m …`、`git push origin main`，session 不得自行增删。备选更稳但更慢：推到分支开 PR，由你在网页上点合并。考虑到审批是 `allow`，如果你希望每次推送前亲自看一眼，选 PR。

---

## 12. 附录

### 12.1 本轮独立重跑的结果【实测】

由只读 Harness session 执行，运行前后 `git status` 均为 35 条，`git diff --shortstat` 均为 `27 files changed, 2684 insertions(+), 133 deletions(-)`。

| 命令 | 结果 |
|---|---|
| `git log -1 --oneline` | `70212b0 Docs: assign P2-a work to Opus and add the startup prompt` |
| `cargo test --workspace` | 165 通过 / 0 失败 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 警告 |
| `cargo fmt --all -- --check` | 通过 |
| 桌面 `cargo test` | 93 通过 / 2 ignored |
| `vm_test.sh` | 72 通过 / 0 失败 |
| `image_test.sh`（静态） | 257 通过 / 2 跳过 |
| `build-image.sh --verify` | 清单合法（0.3.0） |
| `tools/validate.py` | 全部合法 |
| `tests/acceptance/run.sh` | 16 通过 / A10 失败 |
| `build-bundle.sh --verify` | 通过，`vm_version 0.2.0` |
| `ls ~/Library/Application Support/Sysemble/engine-vm/` | 不存在 |
| `pgrep -fl sysemble-vm` | 无进程 |
| `du -sh engine/vm/image/build/disk.img` | 1.4G |

未重跑：真实 VZ 启动、四个 smoke 构建、shell 单测、`image_test --docker --smoke`。

### 12.2 关键代码证据

| 结论 | 位置 |
|---|---|
| `env.json` 只在成功末尾写 | `crates/sysemble-env/src/manager.rs:281` |
| 再次 `up` 直接删 `state.json` | `manager.rs:187` |
| 幂等判断只比较两个哈希和 pid 存活 | `manager.rs:168-176` |
| `down` 对记录的 pid 发 SIGTERM / SIGKILL | `manager.rs:335`、`:346` |
| 判活仅 `kill(pid, 0)` | `process.rs:49` |
| helper 用 `setsid` 脱离 | `launcher.rs:82` |
| 锁：`create_new` + 陈旧回收 | `state.rs:380-415` |
| env 键未校验 | `exec.rs:86` |
| 超时只杀本地 ssh | `exec.rs:257-275` |
| 默认镜像写死 | `image.rs:31` |
| 克隆盘存在即复用 | `engine/vm/macos/Sources/sysemble-vm/Serve.swift:172-174` |
| serve 网络未设 MAC | `VZVM.swift:236-237` |
| 基础镜像包列表 | `engine/vm/image/in-container-build.sh:56` |
| bootstrap 注入 `CARGO_TARGET_DIR` | `engine/vm/guest/sysemble-bootstrap:278` |
| 桌面编译期仓库路径 | `apps/desktop/src-tauri/src/lib.rs:28-30` |
| 构建器查找 | `apps/desktop/src-tauri/src/build.rs:715-739`、`:779-797` |
| bundle 发现先看仓库 | `apps/desktop/src-tauri/src/install.rs:441` |
| hostname 取自 spec 名 | `builders/debian/build.sh:400-413` |
| `mmdebstrap` 调用无源/无架构参数 | `builders/debian/build.sh:1075-1076` |
| plan 记录字段 | `builders/debian/lib.sh:564-600` |
| 登录断言是字符串匹配 | `tools/boot-check.sh:229` |
| A10 冻结目录 | `tests/acceptance/run.sh:541` |
| `env.yaml` 的 `spec` 必填 | `spec/env.schema.json:8` |
| 示例 buildspec 与 env 不符 | `examples/dev-rust/buildspec.yaml:13`、`:23`、`:41` |
| README 超前表述 | `README.md:21`、`:27`、`:30-33`、`:45-46` |
| 军用角色表 | `docs/design/0003-positioning.md:66-81` |
| “host-only” | `docs/design/0003-positioning.md:148` |
| workplan 与决定不一致 | `docs/plan/P2-env-workplan.md:37`、`:78-79`、`:144`、`:278` |
| CI 触发 | `.github/workflows/ci.yml:3-5`（push + pull_request） |

### 12.3 CI 与历史证据【报告】

| run | 提交 | 结果 |
|---|---|---|
| 46476139111 | `e028dd4` | 11/11（代码基线） |
| 46495847251 | `25765a5` | 11/11（文档） |
| 46468595535 | `089640f` | 11/11（P1-e5 验收所用） |
| — | `72a416a`、`70212b0` | 文档提交，未确认 |
| — | 在途 P2-a | 未经 CI |

P1-e5 验收：P1–P8 通过，1 项 BLOCKED（GUI 首启安装点击）。

### 12.4 A/B session 报告的数字【报告】

- A：静态 257、`--docker` 310、加冒烟 313；冒烟 50 条断言；构建 93 s；镜像实际 1,517,223,936 B，280 包。
- B：首次 `up` 5.1 s，复用克隆盘 5.1 s；`whoami=dev`，uid/gid 501:20；`pgrep -a sysemble` 为空；`nc` 到 guest:22 成功；`status` 退出码 0/3；`down` 幂等。

### 12.5 外部资料

| 主题 | 来源 |
|---|---|
| Lima 2.0 的 MCP 工具与 AI 场景 | https://www.cncf.io/blog/2025/12/11/lima-v2-0-new-features-for-secure-ai-workflows/ |
| Lima 2.3（`--sync-exclude`、Windows 驱动、快照） | https://cncf.io/blog/2026/11/08/lima-v2-3-native-on-windows-vmnet-on-linux-and-menu-tui |
| Apple container 1.0 的 container machine | https://theregister.com/devops/2026/06/11/apple-gives-mac-devs-a-wsl-ish-thing-to-call-their-own/5254153 |
| Apple Containerization 框架 | https://github.com/apple/containerization |
| OrbStack 隔离机器 | https://docs.orbstack.dev/machines/isolated |
| 云端 agent 沙箱对比（E2B、Daytona） | https://www.morphllm.com/comparisons/e2b-vs-daytona |
| Docker Cloud Sandboxes | https://www.docker.com/blog/introducing-cloud-sandboxes/ |
| Rosetta 淘汰计划与 Linux VM 例外 | https://www.macrumors.com/2026/02/16/macos-tahoe-26-4-rosetta-2-warnings ；https://developer.apple.com/forums/thread/787530 |
| macOS DHCP 默认租期与 Softnet | https://github.com/cirruslabs/softnet |
| VZ NAT 模式 VM 间无隔离 | https://cirrus-ci.org/blog/2022/07/07/isolating-network-between-tarts-macos-virtual-machines |
| vmnet DHCP 保留地址 | https://developer.apple.com/forums/thread/822025 |
| 嵌套虚拟化（macOS 15、M3 起） | https://github.com/utmapp/UTM/issues/6700 ；https://lwn.net/Articles/1038896 |
| mkosi 现状 | https://tracker.debian.org/pkg/mkosi |
| mkosi / debos / LinuxKit 对比 | https://www.pistack.xyz/posts/2026-11-07-mkosi-vs-debos-vs-linuxkit-reproducible-os-image-builders/ |

### 12.6 假设清单

1. 本机是 M3 或更新的芯片（依据：验收文档记录 10 个 CPU 核心，设备名含 MacBook Air）。影响：嵌套虚拟化是否可用。需要 `sysctl machdep.cpu.brand_string` 确认。
2. 两块 VZ 配置同时挂同一个磁盘镜像会失败而不是损坏数据。影响：L1 的后果严重度。未查证。
3. zstd 压缩比在 v3 上与 v2 相近（约 0.33）。影响：§3.7 的体积估算。
4. `mmdebstrap --variant=minbase` 产出的 root 账户不可密码登录。影响：“镜像无可登录账户”的结论。未在真实镜像上尝试登录。
5. 宿主一天内高频 up/down 会耗尽 /24 的 DHCP 地址。依据是默认租期一天和每次随机 MAC；未实测。
6. `arch: aarch64` 的 spec 经现有构建器会产出 x86_64 镜像并在 `artifact.json` 里标为 aarch64。未构建验证。
7. rootless podman 在 guest 里对 virtiofs 挂载的属主映射可以用 `--userns=keep-id` 解决。D2 的落地依赖它，未验证。
8. Apple 对 Linux VM 内 Rosetta 的持续支持以媒体转述为准，未找到 Apple 的一手文档原文。

### 12.7 与上一轮执行摘要的差异

通读全仓库后，有两处判断比上一轮摘要更重，一处需要修正：

- **新增**：buildspec 与构建器的落差（判断 2）和 `.app` 的仓库路径依赖（判断 4）。上一轮只读了 P2 相关代码，没有发现。
- **修正**：上一轮说“独有的是 spec → 可启动镜像 + boot 验证”。更准确的说法是：每一层都有成熟的开源替代（mkosi、debos），少见的是把它们整合成 Mac 本地、可被 agent 驱动、带启动验证的闭环。护城河比上一轮说的更窄。
- **不变**：调整后继续；P2-a 修复后合并。
