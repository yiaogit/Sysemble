# Sysemble

**定位：** Sysemble 要做的是给 AI agent 用的 Linux 系统开发工位和检验台——agent 负责设计和构筑系统，Sysemble 提供它自己不具备的手段：可回退的虚拟机、把造出来的系统启动起来检验、留下证据。这是目标；目前实现到哪一步见下面的“现状”。

**English:** Sysemble aims to be a Linux system development workbench and proving ground for AI agents: the agent designs and builds the system, and Sysemble supplies what the agent cannot do itself — a rollback-capable VM, booting and inspecting the built system, and keeping the evidence. This is the goal; see "现状" below for what exists today.

早期项目。下面只列已经实现、并且能在仓库里找到证据的能力；方向一节是计划，不是现状。

---

## 现状

| 现在能做什么 | 在哪个平台 | 证据 |
| --- | --- | --- |
| `sysemble validate` / `plan`：校验 `buildspec.yaml`，生成确定性 plan。plan 只支持 Debian/Ubuntu 族 base，其他 base 明确报不支持。 | macOS 开发机与 Linux CI（Rust CLI） | [crates/sysemble-cli/tests/cli.rs](crates/sysemble-cli/tests/cli.rs)、[.github/workflows/ci.yml](.github/workflows/ci.yml)（`schema`、`rust`）、[docs/acceptance/P0.md](docs/acceptance/P0.md) |
| 从 spec 构建 x86_64 Debian 磁盘镜像（GPT/ESP/GRUB/UEFI，qcow2 或 raw），在 QEMU 里做启动断言；CI 验的是 minimal 与 XFCE 桌面。 | Linux CI（需要 root、mmdebstrap、QEMU/OVMF） | [builders/debian/build.sh](builders/debian/build.sh)、[.github/workflows/ci.yml](.github/workflows/ci.yml)（`boot-smoke`、`desktop-smoke`）、[docs/acceptance/P0-b.md](docs/acceptance/P0-b.md)、[P0-c.md](docs/acceptance/P0-c.md)、[P0-d1.md](docs/acceptance/P0-d1.md) |
| 构建 x86_64 live ISO，在 QEMU 里从光盘启动并断言。 | Linux CI（同上） | [.github/workflows/ci.yml](.github/workflows/ci.yml)（`live-smoke`）、[docs/acceptance/P0-d2.md](docs/acceptance/P0-d2.md) |
| 构建 x86_64 无头安装器（live ISO → 空白磁盘 → 从磁盘启动）；另有 TUI 安装器冒烟（有已知超时抖动）。 | Linux CI（同上） | [.github/workflows/ci.yml](.github/workflows/ci.yml)（`install-smoke`、`tui-install-smoke`）、[docs/acceptance/P0-d3.md](docs/acceptance/P0-d3.md) |
| `sysemble env up/status/down`：创建、查询、停止一台可 SSH 进入的 Linux 工位；同一时间只支持一台工位（验收实测两台并存会抢同一个地址）；真实启动依赖开发机上的 helper 与镜像。仅在开发树里可用，尚未打进 App。 | Apple 芯片 macOS（Virtualization.framework） | [docs/acceptance/P2-a.md](docs/acceptance/P2-a.md)（独立验收记录）、[tools/e2e/env_real.sh](tools/e2e/env_real.sh)（真实虚拟机端到端脚本，只在 Apple 芯片的开发机上经推送前钩子运行，不在 CI 里运行）、[crates/sysemble-cli/tests/cli.rs](crates/sysemble-cli/tests/cli.rs)、[crates/sysemble-env/src/manager.rs](crates/sysemble-env/src/manager.rs)、[engine/vm/macos/tests/vm_test.sh](engine/vm/macos/tests/vm_test.sh)、[.github/workflows/ci.yml](.github/workflows/ci.yml)（`vm-image` 的 `--smoke`；CI 里只有容器内的引导冒烟，不启动虚拟机） |
| 桌面 App：构建向导——读入 spec、validate/plan、启动/取消构建、看日志、探测引擎并做首启安装。打出的 `.app` 依赖本机源码树，不能直接拿到别的机器上用。 | macOS（Apple 芯片开发机；其他机器未验证） | [apps/desktop/src-tauri/tests/](apps/desktop/src-tauri/tests/)、[.github/workflows/ci.yml](.github/workflows/ci.yml)（`desktop-check`）、[docs/acceptance/P1-a.md](docs/acceptance/P1-a.md)、[P1-e4.md](docs/acceptance/P1-e4.md)、[P1-e5.md](docs/acceptance/P1-e5.md) |

## 已知限制

- **buildspec 与构建器有落差。** 构建器真正落实的只有：`target.base`（只接受 `debian`，release 用于 mmdebstrap）、包列表、`meta.name`（只用作 hostname）、`target.output` 里的 qcow2/raw/iso；`desktop.session` 和 `dev.profiles` 只体现为装包或从包名反推。其余字段不落实，或只装包不配置：`system.hostname`、`system.users`、locale/timezone/keyboard/services、内核参数、`target.base.pin`/`mirror`、`target.arch`、`firmware`、`security.*` 的配置、`installer.type`、`verify.scenarios`、`sharing.*` 等。产物架构跟随构建器运行环境（CI 为 x86_64）。（[评审报告 §3.3](docs/reviews/2026-11-30-opus-architecture-review.md)）
- **`.app` 不自包含。** 运行时要读本机源码树里的 `builders/debian/build.sh`、`engine/vm/guest/*` 等；换一台机器不能直接用。（[评审报告 §3.7](docs/reviews/2026-11-30-opus-architecture-review.md)、[P1-e5 验收](docs/acceptance/P1-e5.md)）
- **没有正式签名。** `.app` 与 helper 是 ad-hoc 签名，没有 Developer ID，未公证；其他 Mac 上需要手动解除隔离。（[P1-e5 验收](docs/acceptance/P1-e5.md)）
- **只在虚拟环境里验证过。** Debian 产物在 QEMU 中启动，工位在 Virtualization.framework 中运行；没有实机、硬件直通或 HIL 验证。（[P0-b 验收](docs/acceptance/P0-b.md)、[P1-e5 验收](docs/acceptance/P1-e5.md)）
- **工位是独立虚拟机，但不构成对恶意代码的隔离保证。** 仓库默认以读写方式挂载，工位内的操作可以改仓库。（[ADR 0004 §9](docs/design/0004-architecture-baseline.md)）
- **同一时间只能有一台工位。** 两台并存时两个 guest 会拿到同一个地址（`192.168.64.9`），第二台 `up` 失败，随后第一台也 TCP 不可达；计划在 M1 由运行时统一分配地址。（[P2-a 验收 H18](docs/acceptance/P2-a.md)）
- **guest 新建文件的属组没有正确映射。** guest 在 `/work` 里新建的文件回到宿主后，属主（uid）正确，但属组不是用户的主组，gid 丢失。（[P2-a 验收 非阻塞问题 3](docs/acceptance/P2-a.md)）

## 快速开始

需要 Rust 工具链，以及 `jq` 或 `python3` 之一（构建器用它读 plan）。真实构建与启动断言在 CI（Linux）或已配置的 macOS VM 后端执行；下面的本地流程到 dry-run 为止。

```bash
cargo test --workspace
cargo run -q -p sysemble-cli -- validate examples/debian-kde-dev.yaml
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/sysemble-plan.json
bash builders/debian/build.sh --plan /tmp/sysemble-plan.json --out /tmp/sysemble-out --dry-run
```

真实构建见 `.github/workflows/ci.yml` 的 `boot-smoke`、`desktop-smoke`、`live-smoke`、`install-smoke`、`tui-install-smoke`：它们在 Linux runner 上以 root 跑 `mmdebstrap` 和 QEMU。完整黑盒验收是 `bash tests/acceptance/run.sh`（[P0-a 验收记录](docs/acceptance/P0.md)）。

## 方向（计划中）

计划与里程碑以 [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md) §2 为准；架构取舍见 [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md) §0。

- M1 运行时与工位
- M2 检验台
- M3 规模与破坏

M4–M6 见任务计划，不在本页展开。

## 仓库结构

| 目录 | 内容 |
| --- | --- |
| `docs/` | 架构决策、计划、评审与验收记录 |
| `spec/` | buildspec 与 env 的 JSON Schema |
| `examples/` | 可运行的 spec / env 示例 |
| `crates/` | Rust workspace：CLI、核心模型、env 运行时 |
| `builders/` | Debian 构建器与安装器资产 |
| `engine/` | 引擎镜像、VM 镜像、guest 脚本与 macOS helper |
| `apps/desktop/` | Tauri 桌面壳（独立 workspace） |
| `tools/` | 校验、启动/安装检查 |
| `tests/` | 黑盒验收套件 |

## 许可证

MIT。见 [LICENSE](LICENSE)。
