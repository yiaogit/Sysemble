# Sysemble 项目交接（M1 完成后）

> 给接手的模型 / harness：这是一份自包含交接文档。先读 §2 必读清单，再读 [PROGRESS](plan/PROGRESS.md)；HEAD 以 `git log -1` 为准。
>
> **M1 已完成并推送，独立验收结论是“有条件通过”**：运行时产品没有阻塞级缺陷；条件是用户亲手完成 [M1 验收 §9](acceptance/M1.md) 的 App 界面清单（安装、首次 doctor/skill、Stations 接管/交还、退出确认、托盘、强杀恢复）。在这些人工项完成前，不要写成无条件通过。

## 0. TL;DR

- 定位：Sysemble 是给 AI agent 用的 Linux 系统开发工位和检验台。系统怎么设计、怎么构筑由 agent 决定；Sysemble 提供它自己不具备的能力（可回退的虚拟机、检验、证据、时间/规模/破坏性条件）和需要保护的部分（宿主边界、密钥、操作记录、人的接管）。
- M1 的状态：App 进程内托管运行时，命令行是经本机 Unix 套接字的瘦客户端。`env up/status/down` 与 `env exec/run`、检查点/恢复/重置、任务、差异、控制权、操作记录、gc、doctor 都已落地；差异在一台临时检验机（`runner/`）里比较。命令行本地的 `validate/plan/stages/version` 保留。**M2 才实现检验定义的执行、封闭判定与证据链。**
- 基础镜像是 `sysemble-vm:0.4.1`；App 包已把运行时所需的 helper、镜像、命令行和 guest 工具放在包内。App 仍是 ad-hoc 签名、未公证。
- CI 当前是 **12 个作业**，M1 推送后全部通过（记录见 [M1 验收](acceptance/M1.md) §2；HEAD 与运行号以 `git log -1`/Actions 为准）。
- 下一步是 **M2 检验台**。在起草 M2 契约前，先完成 [M-task-plan §4](plan/M-task-plan.md) 的三个验证项：**S7**（三台虚拟机的内存）、**S8**（宿主文字识别的准确率）、**S2**（宿主平级虚拟机的画面）。
- **没有 Apple Developer ID**：`.app` 仍是 ad-hoc、未公证；本机可运行，跨机分发会被 Gatekeeper 拦截。M4 再决定是否购买账号。

## 1. 仓库与环境

| 项 | 值 |
|---|---|
| 仓库 | `https://github.com/yiaogit/Sysemble`（public，main） |
| 本地 | `/Users/yiao/Documents/linux软件设计框架/sysemble`（路径含中文；shell 必须加引号） |
| 当前 HEAD | 以 `git log -1` 为准 |
| 工作区 | 以 `git status` 为准；未提交的验收/PROGRESS 由主脑处理 |
| 主机 | macOS 26.6.2（`sw_vers`），arm64 Apple Silicon |
| Rust | 1.100.0（`rustc --version`）；`CARGO_HOME=/Users/yiao/Documents/linux软件设计框架/.tools/cargo`，`RUSTUP_HOME=.../.tools/rustup` |
| Node/npm | Node v25.2.1 / npm 11.6.2（无 pnpm）；桌面 UI 是原生 HTML/JS，不是 React |
| Docker | Docker 29.1.2（`docker --version`）；需要时先 `open -a Docker` 并等待 `docker info` |
| Linux/root | 本机**没有** Linux/root、mmdebstrap、qemu、OVMF；真实构建在 CI 或 VZ VM 内 |
| Apple 证书 | **没有 Developer ID / App Store Connect key**（`security find-identity` 为 0） |
| GitHub 账号 | `gh auth` 活动账号是 `yiaogit`；`tonyelos` 也登录着，推送前先确认活动账号 |
| 推送命令 | `git -c credential.helper= -c credential.helper='!gh auth git-credential' push origin main` |
| 预推送钩子 | 是否安装用 `ls -l .git/hooks/pre-push` 查看；安装用 `bash tools/hooks/install.sh` |

本机工具链注意事项：

- 工具链在仓库旁的 `../.tools`，不在默认 `PATH`；用 `$CARGO_HOME/bin/cargo`，或把 `$CARGO_HOME/bin` 加到 `PATH`。
- Docker 只在需要容器验证时启动；`/tmp` 下的测试树、`target/`、`out/`、`engine/*/build/`、`engine/vm/bundle/{build,dist}/` 都不提交。
- Python 校验依赖可临时装在 `/tmp`；`tools/validate.py` 的依赖以脚本报错为准。

## 2. 必读清单（按顺序）

1. [0004 架构基线](design/0004-architecture-baseline.md)——先读 §0（职责划分、取舍规则）；§1、§14 是定位和已定事项。
2. [0005 架构设计](design/0005-architecture-design.md)——部件、进程、接口、工位、检验、证据；§2 是总览，§17 是新增决定。
3. [M-task-plan](plan/M-task-plan.md)——M0–M6 里程碑；§5.3 是 M1 九条验收；§6 是 M2；§4 的 S7/S8/S2 是 M2 契约前验证项。
4. [M1-contract](plan/M1-contract.md)——M1 的代码布局、协议、方法表、磁盘布局和 K1–K16 及补充。
5. [M1 独立验收](acceptance/M1.md)——M1 的结论、问题分级、真机证据、已知限制和用户人眼清单。
6. [PROGRESS](plan/PROGRESS.md)——主脑台账；2026-12-02 各节记录 M1 完成、推送、CI 与验收。
7. [P2-a 验收](acceptance/P2-a.md)（历史）、[评审报告](reviews/2026-11-30-opus-architecture-review.md)（历史架构评审）。

历史材料：[0003 定位](design/0003-positioning.md) 的定位一节已被 0004 取代；[P2-env-workplan](plan/P2-env-workplan.md)、[P1-e4 workplan](plan/P1-e4-workplan.md) 是历史计划，已在开头标注。

## 3. 当前架构

**运行时（App）**：桌面 App 进程内托管 `sysemble-runtime`。运行时拥有：

- 工位生命周期（`env.up/list/status/down/rm/finish/takeover/handback`）、helper 启动与停止；
- 执行端（`exec`、`run`、检查点、恢复、重置、差异、后台任务）；
- 工位所有权、预算、地址租约、操作记录、历史校验；
- `doctor` 的运行时检查和 `gc` 的回收；
- 本机 Unix socket：默认 `$SYSEMBLE_HOME/run/api.sock`，路径过长时使用 `/tmp/sysemble-<uid>/api-<摘要>.sock`，实际路径写在 `run/api.sock.path`。

M1 的 `env.diff` 会临时起一台 `runner/` 检验机（基础镜像克隆、只读挂载两个检查点盘）跑 guest 差异工具，随后销毁；它**不是** M2 的通用检验执行器/封闭判定/证据链——那些仍在 M2。

**命令行**：`sysemble` 是瘦客户端，经上述 socket 发送一行一个 JSON 请求；`env`、`job`、`history`、`gc`、`doctor` 等按方法登记表生成命令树、参数解析和帮助。`validate`、`plan`、`stages`、`version` 仍在命令行本地执行，不经过运行时。

**各 crate 的职责**（以源码为准）：

| 路径 | 职责 |
|---|---|
| `crates/sysemble-core` | buildspec 模型、校验、plan |
| `crates/sysemble-api` | 协议信封、方法登记表、错误码、JSON Schema 导出、`base64` 共享函数 |
| `crates/sysemble-runtime` | 监管器、执行端、任务、检查点/恢复、差异、操作记录、doctor、gc、服务器/socket |
| `crates/sysemble-cli` | 瘦客户端、命令树/帮助、本地 `validate/plan/stages/version`、`doctor` 本地半 |
| `crates/sysemble-env` | 已瘦身的共享库：`envfile`、`image`、`network`、`keys`、`launcher`、`process`、`error`；直连 manager/state/exec 已删 |
| `crates/sysemble-testhost` | 测试宿主：启动 in-process 运行时、假 helper/SSH 替身、socket |
| `crates/sysemble-guest` | guest 内一次性工具（检查点冻结、差异采集等） |
| `engine/vm/macos` | Swift helper `sysemble-vm`：VZ 生命周期、控制通道、SSH |
| `apps/desktop` | Tauri App：托管运行时、Setup、Stations/工位列表、控制权、托盘、退出确认、构建向导 |

## 4. 资产与产物

| 路径 | 现状 | 依据/是否提交 |
|---|---|---|
| `engine/vm/image/build/` | 基础镜像 `sysemble-vm:0.4.1`；`disk.img` 逻辑 12 GiB；清单 `disk.sha256=3995eab0…5832` | [M1 验收](acceptance/M1.md) §2；不提交 |
| `apps/desktop/dist/Sysemble.app` | M1 最终包，512.1 MiB，包内 helper/镜像/命令行/guest 工具；ad-hoc 签名、未公证 | [M1 验收](acceptance/M1.md)；不提交 |
| `engine/vm/bundle/build/` | 打包中间产物（gitignore） | 不提交 |
| `~/Library/Application Support/Sysemble/` | 用户安装后的镜像、工位、密钥与记录 | 本机用户数据 |

运行时/工位部分已自包含；构建向导仍保留对仓库 `builders/` 的构建路径回退（`apps/desktop/src-tauri/src/host/options.rs` 的 `repo_root`），这部分不是运行时工位能力的依赖。具体包大小、包数、摘要只在 [M1 验收](acceptance/M1.md) 与清单文件里引用；不要把旧版数字复制到别处。

## 5. 验证命令

先设置工具链：

```bash
cd "/Users/yiao/Documents/linux软件设计框架/sysemble"
export CARGO_HOME="$PWD/../.tools/cargo"
export RUSTUP_HOME="$PWD/../.tools/rustup"
export PATH="$CARGO_HOME/bin:$PATH"
```

根工作区与桌面（数字以本次命令实际输出为准，见 §7）：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

真机端到端（Apple 芯片 macOS；需要 helper、镜像和 testhost）：

```bash
bash tools/e2e/runtime_real.sh                 # 完整套件（M1 验收 §13.4 实测 9m45s）
bash tools/e2e/runtime_real.sh --only R01,R04  # 只跑指定编号
bash tools/e2e/runtime_real.sh --keep          # 失败/调查时保留 /tmp 树
bash tools/e2e/runtime_real.sh --long          # 20 分钟后台任务
bash tools/e2e/runtime_real.sh --project       # 克隆并构建一个真实 C 项目
```

脚本在 `target/debug/{sysemble,sysemble-testhost}` 缺失时会构建 CLI/testhost（cargo build）；它不会构建 helper/镜像，helper/镜像不存在时 SKIP。**R45（冻结中强杀运行时）在脚本里固定 SKIP**，是已登记的未自动化项；SKIP 不是通过。

钩子自身测试：`bash tools/hooks/tests/pre_push_test.sh`。镜像/helper/bundle 的验证命令以 `engine/vm/**/tests/**` 和 `engine/vm/bundle/*.sh --verify` 的输出为准。

## 6. CI 与预推送钩子

### CI

当前 `.github/workflows/ci.yml` 有 **12 个作业**：

`schema`、`rust`、`macos`、`boot-smoke`、`desktop-smoke`、`live-smoke`、`install-smoke`、`desktop-check`、`engine-check`、`vm-image`、`vm-helper`、`tui-install-smoke`。

- `rust`：根 workspace 的 fmt → clippy → test（Linux x86_64）。
- `macos`：macOS workspace 的 fmt/clippy/test。
- 其余作业覆盖 schema、构建/启动/安装冒烟、桌面、引擎、VM 镜像、helper 和 TUI。
- 推送后看 Actions 的 12 个作业是否全绿，并核对 artifact/日志；不要只看绿灯。

### 预推送钩子

`tools/hooks/pre-push`（安装器：`bash tools/hooks/install.sh`）在推送前按 `Cargo.toml/Cargo.lock`、`crates/`、`engine/vm/{macos,guest,image}/`、`spec/env.schema.json`、`tools/e2e/`、`examples/env-basic/` 的 HEAD tree 和镜像 `disk.sha256` 计算指纹。指纹与上次通过记录相同就不跑；输入变了才跑。默认构建 `cargo build -p sysemble-cli` + `bash engine/vm/macos/build.sh`，然后跑冒烟一档（下面的修订；修订之前是整套 `bash tools/e2e/runtime_real.sh`）。

**修订（2026-12-24）：分成两档。** 推送要同时有两份通过记录：

1. **冒烟一档**：`bash tools/e2e/runtime_real.sh --smoke`，一张写死的检查单（`R01`–`R04`、`R518`、`R605`–`R608`，理由写在脚本里 `SMOKE_IDS` 的上面），目标约十分钟，实际用时还没有在真机上量过。记录要对应**正在推送的那个提交**的输入（按指纹比，所以只改文档不用重跑）；没有记录时钩子自己跑。推送的提交不是当前检出的、又没有记录时拒绝。
2. **整套**：在正在推送的提交或它的祖先上通过，而且不早于 24 小时（`SYSEMBLE_E2E_FULL_MAX_HOURS` 可改，单位小时）。由 `bash tools/e2e/nightly.sh` 跑整套并记录，打算每晚跑一次；它不会自己定时，要有人或有定时任务去跑。只有 `--long` 与 `--on-screen` 才做的检查可以跳过，别的跳过都不算通过。

冒烟通过而整套的记录没有、过期或不在祖先上：拒绝，并说明怎样取得。两份都没有：先跑冒烟，再拒绝并要求跑整套。整套跑哪些检查没有变。**照旧不许跳过推送前的真机检查**（[M-task-plan-v3](plan/M-task-plan-v3.md) 开头的不变约束）；下面列的跳过办法只是钩子的机制，不是许可，这次没有新增。

- 非 macOS/非 Apple Silicon/没有 cargo 或 swift 的主机会打印 SKIP 并放行，但**不写通过记录**。
- 真机脚本输出任何 SKIP（当前是 R45）都不写通过记录，下次推送会重跑。
- `SYSEMBLE_E2E=skip`/`git push --no-verify` 可跳过；`SYSEMBLE_E2E=force` 强制重跑。
- 工作区中指纹路径有未提交改动时测试工作区，但不写通过记录。
- 是否已安装以 `ls -l .git/hooks/pre-push` 为准；不要假设。

## 7. 本次核对的测试记录

本次文档修订在 **2026-12-02** 亲自跑过：

- `cargo test --workspace`（默认并行，最终工作树）：**562 passed / 0 failed / 2 ignored**（最终工作树）。
- `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`：**135 passed / 0 failed / 2 ignored**。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`：通过。
- 定向 `cargo test -p sysemble-cli`：通过，包含指南命令存在性、`help`/`--help` 一致性和 `env --help` 完整性的测试。

不要照抄旧版 178/93/16/16 等数字；旧数字属于历史阶段。

## 8. 开发覆盖变量

只有两个开发覆盖，且都由运行时解析（命令行和 doctor 不各自读取）：

- `SYSEMBLE_VM_HELPER`：helper 可执行文件路径；开发树使用。
- `SYSEMBLE_VM_IMAGE_DIR`：镜像目录覆盖；按 K15 的顺序优先于 `$SYSEMBLE_HOME/images/<name>-<version>/`。

`doctor` 使用这两个覆盖时会在说明里标注。已删除、不要再使用：`SYSEMBLE_ENV_VIA_RUNTIME`、`SYSEMBLE_ENVS_DIR`、`SYSEMBLE_ENGINE_VM_ROOT`。

## 9. 已知限制与风险

依据 [M1 验收](acceptance/M1.md) §10：

1. **关闭外网的工位仍可访问宿主上的非 DNS 服务**：`network=off` 挡住非宿主出站和 DNS，但网关地址上的服务仍可达；这是当前出网规则的设计，不是“完全断网”。
2. **Dock 退出或注销没有确认**：App 菜单 Quit 有确认；Dock/注销走的系统退出路径不弹确认（系统会结束进程），强杀后 `run/` 可能留下无人持有的 socket/lock，重启可恢复；不能保证强杀时优雅关机。
3. **同大小同修改时间的文件改写**：默认 `env diff` 会比较 ctime，因此这种改写通常能发现；只有 ctime 也没有变化（同一时钟 tick 或 root 伪造 inode）时默认比较才会漏，这时用 `env diff --full`。旧文档说“同大小同 mtime 必须 `--full`”过宽，已纠正。
4. **未公证应用首次打开会被 Gatekeeper 拦一次**；ad-hoc 签名、无 Developer ID；跨机分发受限。
5. **App 被强杀后 `run/` 可能残留文件**：socket/lock 无持有者，重启可恢复；SIGKILL 无法执行清理。
6. **冻结中强杀运行时未自动化**：R45 固定 SKIP，不能作为已验证项；需要补测试或人工验证。
7. **无实机/HIL、无 Intel Mac 验证、无嵌套虚拟化/Android**；只在 macOS Virtualization.framework 的 arm64 guest 与 CI 的 QEMU 路径上验证。
8. **`.app` 的构建向导**仍依赖仓库 `builders/` 的构建路径回退；运行时/工位部分自包含。
9. **不是对恶意代码的隔离保证**：VM 不是对恶意代码的强隔离；仓库默认读写挂载，工位内操作可以改仓库。

## 10. 下一步（M2 前）

1. 用户完成 [M1 验收 §9](acceptance/M1.md) 的人工清单；任何与契约不符的现象按新问题定级。
2. 做 **S7、S8、S2** 三个验证项（见 [M-task-plan §4 的验证表](plan/M-task-plan.md)）：三台 VM 的内存、宿主文字识别准确率、宿主平级虚拟机的画面；结果写进对应验证记录。
3. 然后起草 **M2 契约**：被测机、检验定义、证据清单、`qemu` 驱动、眼和手（`ui`/`wait`/`input` 是 M2 能力，不是 M1 命令）。
4. M2 开始后处理仍然开着的验收遗留：R45 自动化（或让钩子识别已登记的已知跳过）、`env status` 的 warnings 在命令行人读输出里的呈现复查（见 [PROGRESS](plan/PROGRESS.md) 的 M1 验收后待办）。

## 11. 角色分工（历史与现状）

角色定义保留在 [M-task-plan §1.1](plan/M-task-plan.md)。M1 的实现会话已完成；现在只保留：

| 角色 | 负责 | 目录 |
|---|---|---|
| 主脑 | 契约、任务书、审阅、提交、CI | `docs/**`、`docs/plan/**` |
| 实现会话 | 按任务书写指定目录 | 任务书指定 |
| C | 独立验收 | `docs/acceptance/**` |
| P | 推送 | 只执行主脑给出的 git 命令 |

## 12. 历史（2026-12-02 之前）

- M0（P2-a）：`env up/status/down` 直连、0.3.0 瘦身镜像、真机 E2E、推送前钩子；已在 M1 切换到运行时并被 M1 验收取代。
- P0/P1：buildspec、Debian 镜像/QEMU 冒烟、live ISO、安装器、Tauri 构建向导、VZ helper/镜像、bundle/首启安装。证据见 `docs/acceptance/P0*.md`、`P1-*.md`；这些是历史阶段，不代表当前工位运行时。
- M1：运行时、瘦客户端、执行/任务/检查点/差异（临时检验机 `runner/`）、控制权、记录、gc/doctor、App 托管与打包。验收结论见 [M1 验收](acceptance/M1.md)。

## 13. 资料索引与术语

资料索引：定位/架构（0004、0005）、计划（M-task-plan、M1-contract、PROGRESS）、验收（M1、P2-a 历史）、评审（2026-11-30）、真机 E2E（`tools/e2e/runtime_real.sh`、`tools/hooks/**`）、VM/桌面/CI 目录见仓库结构。

- **工位**：一台 arm64 Linux 虚拟机，属于一个 agent 任务；CLI 名词仍是 `env`。
- **被测机 / 封闭检验机**：M2 的被检验目标与工具自己的、agent 进不去的判定环境。
- **检查点**：暂停后克隆的磁盘回退点（不保留内存）。
- **差异**：两个检查点之间的文件/包/服务/用户变化，默认看内容/大小/mtime/ctime，`--full` 做更完整比较。
- **证据**：可归档的输入摘要、产物摘要、断言、截图、日志；由工具产生。
- **engine-in-VM**：arm64 VZ guest 内用 podman+Rosetta 跑 amd64 引擎镜像，产出 x86_64 产物。
