# Sysemble 项目交接（2026-11-30）

> 给接手的模型 / harness：这是一份自包含交接文档。先读 §2 必读清单，再按 §12 的 60 分钟 checklist 开工。**当前没有运行中的子代理；工作区干净；HEAD 以 `git log -1` 为准（P2 决策基线 `72a416a`）。P2 只写了定位、计划与决策，没有写实现。**

## 0. TL;DR

- Sysemble 正在从“构建 Linux 镜像的工具”转型为 **面向 AI 的 Linux 开发环境供给与验证平台**（新定位见 [ADR 0003](design/0003-positioning.md)）。
- P0/P1 已交付：CLI validate/plan、真实 Debian rootfs、GPT/GRUB/UEFI、QEMU boot-check、live ISO、无头 + TUI 安装器、Tauri 壳、docker/podman 容器引擎、VZ 引擎 VM、engine-in-VM（Rosetta + podman）真实构建 x86_64 qcow2、单 `.app` + 首启安装。
- 代码基线 `e028dd4` 的 CI **11/11 绿**；最新文档提交 `72a416a` 的 docs-only run 在排队/可能遇到已知 TUI flake（见 §8）。
- **没有 Apple Developer ID**：`.app` 是 ad-hoc 签名、未公证；本机可运行，跨机分发会被 Gatekeeper 拦截。
- P2 决策已确认（§11）；P2-a0（VZ NAT 直连）已完成；下一步 P2-a1/a2，工作分配见 §15 与 [OPUS-START](OPUS-START.md)。

## 1. 仓库与环境

| 项 | 值 |
|---|---|
| 仓库 | `https://github.com/yiaogit/Sysemble`（public，main） |
| 本地 | `/Users/yiao/Documents/linux软件设计框架/sysemble`（路径含中文，代码用 `OsString`；shell 必须加引号） |
| 当前 HEAD | `72a416a`（P2 决策文档）；代码基线 `e028dd4` |
| 工作区 | 干净（`git status` 无输出） |
| 主机 | macOS 26.6.2 arm64（Darwin 25.6.0），Apple Silicon |
| Rust | 1.100，`CARGO_HOME=/Users/yiao/Documents/linux软件设计框架/.tools/cargo`，`RUSTUP_HOME=.../.tools/rustup` |
| Node/npm | Node 25 / npm 11（无 pnpm）；桌面 UI 是原生 HTML/JS，不是 React |
| Docker | Docker Desktop 29.1.2；**需要时先 `open -a Docker` 并等待 `docker info`** |
| Linux/root | 本机**没有** Linux/root、mmdebstrap、qemu、OVMF；真实构建只能在 CI 或 VZ VM 内 |
| Apple 证书 | **没有 Developer ID / App Store Connect key** |
| GitHub 账号 | `gh auth` 活动账号是 `yiaogit`（不是 tonyelos） |
| 推送命令 | `git -c credential.helper= -c credential.helper='!gh auth git-credential' push origin main` |

本机工具链注意事项：

- Python 校验依赖是临时目录 `/tmp/pylibs314`（`jsonschema==4.23.0` + `pyyaml`），可能被系统清理；重建：
  ```bash
  /opt/homebrew/bin/python3 -m pip install --target /tmp/pylibs314 'jsonschema==4.23.0' pyyaml
  ```
- `api.github.com` 的 DNS 偶尔失败（`github.com` 正常）。临时 workaround：用 DoH 解析 + `curl --resolve` + `gh auth token`（见 §8.3）。
- 仓库根有 `.tools` 之外的大量构建产物（`target/`、`out/`、`engine/*/build/`、`engine/vm/bundle/{build,dist}/`），均被 gitignore；不要提交。

## 2. 必读清单（按顺序）

1. [ADR 0003 新定位](design/0003-positioning.md)——定义、五层模型、军用/特殊设备边界与措辞规则。
2. [P2 env workplan](plan/P2-env-workplan.md)——下一步架构、接口、切片、风险。
3. [OPUS-START](OPUS-START.md)——Opus 主脑的工作分配与 dsh_send 模板。
4. [ADR 0002 VM 封装](design/0002-vm-packaging.md)——bundle/安装器/签名/兼容。
5. [P1-e5 验收](acceptance/P1-e5.md)——最近一次独立验收（P1–P8 PASS，1 BLOCKED）与所有已知问题。
6. `README.md`、`docs/roadmap.md`——**仍是旧定位**，P2 开工后需要更新（见 §10）。
7. 代码入口：
   - `crates/sysemble-core/src/{model,plan,validate}.rs`
   - `crates/sysemble-cli/src/{main,args,output}.rs`
   - `builders/debian/{build.sh,lib.sh}`（冻结契约，不要改）
   - `engine/image/**`（amd64 OCI 引擎镜像）、`engine/runtime/container-entry.sh`
   - `engine/vm/image/**`（arm64 VM 镜像 v2）、`engine/vm/guest/**`（agent/engine-build）
   - `engine/vm/macos/**`（Swift VZ helper；`run`/`probe`/`--rosetta`/`--engine-image`/`--job`）
   - `apps/desktop/src-tauri/src/{engine.rs,build.rs,install.rs,lib.rs}` + `apps/desktop/ui/**`
   - `engine/vm/bundle/**`（bundle + `.app` 打包）
   - `tools/*.sh`（boot/install/TUI 检查）

## 3. 新定位（摘要）

**Sysemble = 环境供给层 + 工具链目录 + 构建/验证/交付。**

五层：接口（CLI/MCP）→ 验证（工具链/服务/测试/证据）→ 运行时（VM/容器：repo、exec、端口、重置）→ 镜像（dev 镜像 / 可启动镜像 / ISO）→ 目录（profile：cpp-graphics / kernel-bsp / rust / python-ml / embedded）。

旧定位（构建镜像）的能力**不删不弱化**；构建变成 `env exec(build.sh)` 的一类任务。

军用/特殊设备：Sysemble 只做**证据导出与基线**（SBOM/CVE/provenance/digest/签名位），**不做**认证、HIL、EMC、出口许可、密级处理；文档禁止“军规/已认证”措辞，除非有第三方证据。

## 4. 已完成（按阶段）

| 阶段 | 内容 | 证据 |
|---|---|---|
| P0 | validate/plan、真实 Debian rootfs、GPT/GRUB/UEFI、QEMU boot、live ISO、无头安装 | `docs/acceptance/P0*.md`，CI `boot/live/install-smoke` |
| P1-a/b/c | Tauri 壳、构建控制/日志/取消、六层视图/diff | `acceptance/P1-a.md`，桌面测试 |
| P1-e1 | `engine_info` 能力探测与 Build 门控 | `plan/P1-e1-workplan.md` |
| P1-e2 | 版本化 amd64 引擎镜像 + docker/podman 容器后端（CI 容器内 build+boot） | `acceptance/P1-e2a/b.md`，`engine-check` |
| P1-e3 | Apple Silicon VZ 引擎 VM（arm64 guest、virtiofs、最小构建） | `acceptance/P1-e3.md` |
| P1-e4 | 桌面 VM 后端：`kind=vm`、execute 走 helper、取消 | `acceptance/P1-e4.md` |
| P1-e6a/b | Rosetta for Linux spike；engine-in-VM 真实构建 x86_64 qcow2 | `engine/vm/spikes/**`，ADR 0002 |
| P1-e5 | VM v2（12 GiB、podman/binfmt/Rosetta）、桌面 x86_64、bundle、首启安装、ad-hoc `.app` | `acceptance/P1-e5.md`，`plan/P1-e5-workplan.md` |
| P2 文档 | 新定位 + env 计划 | `19dcc7c`（本交接） |

关键提交（从新到旧）：`19dcc7c` P2 docs → `e028dd4` CI macos-latest → `25cc411` P1-e5 acceptance/fixes → `089640f` bundle/app → `d4b790b` VM v2/desktop x86 → `8c13d59` E6b → `65c99b2` E6a → `8043070` deflake → `86b8245` E4 → `347705f` E3 → `9e1823f` E2 → `0e5550d` E2 acceptance → `f998cfd` E3 acceptance。

## 5. 当前架构

```
Tauri 壳 (apps/desktop)
  engine_info ──► local(Linux root) / vm(macOS VZ) / container(docker,podman) / none
  start_build(execute)
    ├─ vm:  sysemble-vm run --image-dir … --repo … --out … --plan … --json
    │        [--rosetta --engine-image <tar> --job vm-job.sh]
    │        → VZ VM → guest agent → podman run amd64 engine image
    │        → container-entry.sh → build.sh → x86_64 artifact/disk.qcow2
    ├─ container: docker run --privileged --platform linux/amd64 …
    └─ local: bash builders/debian/build.sh …

打包 (engine/vm/bundle)
  build-bundle.sh → 419.6 MiB bundle (disk.img.zst + kernel/initrd + engine tar)
  package-macos.sh → 431.9 MiB Sysemble.app (ad-hoc, no notarization)
  首启 install.rs → ~/Library/Application Support/Sysemble/engine-vm/0.2.0
```

- VM 基础镜像：12 GiB 稀疏 ext4（实际 ~710 MiB），kernel 6.12.118+deb13-arm64，podman 5.4.2，Rosetta binfmt（POCF）。
- 宿主不要求 Docker（VM 路径）；容器后端仍是 Linux/无 Rosetta 时的兜底。
- 当前 desktop 的 Build 默认走 VM engine-in-VM；`dry-run` 仍走宿主 bash。
- 具体契约见 `plan/P1-e4-workplan.md` §2、`plan/P1-e5-workplan.md` §2、ADR 0002。

## 6. 资产与产物

| 路径 | 大小/说明 | 是否提交 |
|---|---|---|
| `engine/vm/image/build/{disk.img,vmlinuz,initrd.img,sysemble-vm.json}` | 12 GiB 逻辑 / 710 MiB 实际 + 36/34 MiB + manifest 0.2.0 | 否（gitignore） |
| `engine/image/build/engine-image.tar` | 119,632,384 B（114 MiB，OCI archive） | 否 |
| `engine/vm/bundle/build/` | 419.6 MiB（disk.img.zst 235.1 MiB） | 否 |
| `engine/vm/bundle/dist/Sysemble.app` | 431.9 MiB，ad-hoc；Helper entitlement | 否 |
| `~/Library/Application Support/Sysemble/engine-vm/<ver>/` | 安装后 ~921 MiB（12 GiB 稀疏盘实际 736 MiB） | 本机用户数据 |
| CI artifacts | `engine-evidence`、`vm-image-evidence`、`boot-evidence*` | GitHub |

`.app` 目录：`Contents/MacOS/sysemble`、`Contents/Helpers/sysemble-vm`、`Contents/Resources/engine-vm/{bundle.json,disk.img.zst,vmlinuz,initrd.img,engine-image.tar,sysemble-vm.json}`。

## 7. 本机验证命令

```bash
cd "/Users/yiao/Documents/linux软件设计框架/sysemble"
export CARGO_HOME=/Users/yiao/Documents/linux软件设计框架/.tools/cargo
export RUSTUP_HOME=/Users/yiao/Documents/linux软件设计框架/.tools/rustup

# 根 workspace：61
$CARGO_HOME/bin/cargo test --workspace

# 桌面：93 executed + 2 ignored（real_vm / real_bundle_install）
$CARGO_HOME/bin/cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
$CARGO_HOME/bin/cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings

# 验收：17/17
PYTHONPATH=/tmp/pylibs314 bash tests/acceptance/run.sh

# 引擎镜像（历史值 96 static / 117 docker，以输出为准）
bash engine/image/tests/image_test.sh
bash engine/image/tests/image_test.sh --docker

# VM 镜像 v2：148 static / 187 docker（CI）
bash engine/vm/image/tests/image_test.sh
bash engine/vm/image/tests/image_test.sh --docker

# VM helper：59
bash engine/vm/macos/tests/vm_test.sh

# bundle / app 校验
bash engine/vm/bundle/build-bundle.sh --verify engine/vm/bundle/build
bash engine/vm/bundle/package-macos.sh --verify "$PWD/engine/vm/bundle/dist/Sysemble.app"

# 真实 x86_64 VM E2E（约 3–5 分钟；需要本机镜像/helper）
$CARGO_HOME/bin/cargo test --release --test real_vm --manifest-path apps/desktop/src-tauri/Cargo.toml -- --ignored --nocapture

# 真实首启安装（约 30 s release；安装到 /tmp）
$CARGO_HOME/bin/cargo test --release --lib --manifest-path apps/desktop/src-tauri/Cargo.toml \
  install::tests::real_bundle_install -- --ignored --nocapture

# 打开打包 app（本机 ad-hoc）
open "$PWD/engine/vm/bundle/dist/Sysemble.app"
```

注意：`cargo test --lib real_vm` **选不中**集成测试；要用 `--test real_vm`。真实 VM/安装测试带 `#[ignore]`，CI 不跑。

## 8. CI

11 个 job：`schema`、`rust`、`boot-smoke`、`desktop-smoke`、`live-smoke`、`install-smoke`、`desktop-check`、`engine-check`、`vm-image`、`vm-helper`、`tui-install-smoke`。

| run | 提交 | 状态 | 说明 |
|---|---|---|---|
| 72a416a | `72a416a` | docs-only，排队/可能 flake | P2 决策文档；代码与 e028dd4 相同 |
| [46495847251](https://github.com/yiaogit/Sysemble/actions/runs/46495847251) | `25765a5` | **11/11 success** | 交接文档；TUI 与 macOS helper 均通过 |
| [46476139111](https://github.com/yiaogit/Sysemble/actions/runs/46476139111) | `e028dd4` | **11/11 success** | 代码基线；vm-helper 在 macos-latest |
| 46479728234 | `19dcc7c` | docs-only，TUI fail + macOS queued（rerun 排队中） | 代码与 e028dd4 相同；TUI 是已知 flake |
| 46473637736 | `25cc411` | cancelled | macos-15 排队，已切 macos-latest |

- `vm-image` 在 `ubuntu-24.04-arm` 构建 v2 镜像并测试；不上传 12 GiB disk。
- `vm-helper` 在 `macos-latest`（macOS 26 arm64）编译/签名/probe/59 测试；**不启动 VM**（GitHub macOS runner 无嵌套虚拟化）。
- `tui-install-smoke` 是已知 flake：安装阶段通过，重启后 kernel 在 1200 s 内未起来（QEMU/TCG 慢）；重跑可能通过。若接手后持续失败，优先看 runner 负载与 boot timeout，不要放宽断言。
- GitHub macOS runner 容量会排队/秒取消；`macos-14` 已于 2026-11-02 退役，当前用 `macos-latest`。

### 8.3 GitHub API DNS workaround

```bash
cat > /tmp/ghapi.sh <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
ip=$(curl -sS --max-time 10 -H 'accept: application/dns-json' \
  'https://cloudflare-dns.com/dns-query?name=api.github.com&type=A' \
  | /opt/homebrew/bin/python3 -c 'import json,sys; print(json.load(sys.stdin)["Answer"][0]["data"])')
path=$1; shift
curl -sS --max-time 60 --resolve "api.github.com:443:$ip" \
  -H "Authorization: Bearer $(gh auth token)" \
  -H "Accept: application/vnd.github+json" \
  "https://api.github.com${path}" "$@"
EOF
chmod +x /tmp/ghapi.sh
/tmp/ghapi.sh /repos/yiaogit/Sysemble/actions/runs/46476139111
```

## 9. 已知问题与风险（按优先级）

1. **无 Developer ID / 未公证**：`.app` 只在本机可运行；其他 Mac 需右键 Open 或 `xattr -dr com.apple.quarantine`；对外分发被 Gatekeeper 拦截。这是发布阻塞项，不是代码 bug。
2. **GUI 首启安装未自动化**（P1-e5 验收唯一 BLOCKED）：`Install engine` 的点击/进度/Retry 需用户手动验证；安装库层真实测试已过（27.7 s）。
3. **L2 boot-check 未跑**：只验证了 x86_64 qcow2 构建与哈希，未在 VM 内 QEMU 启动；产品宣称“可启动”前要补。
4. **wall time / power assertion**：VM 构建 207–435 s 波动；未加 `ProcessInfo.beginActivity`/IOPMAssertion；后台运行可能受 App Nap/swap 影响。
5. **磁盘清理**：旧 env/安装版本不自动 GC；每次 VM 构建的 `vm-disk.img` 留在 out（约 1.4 GiB）；`--keep-disk` 尚未实现；ADR 已改为“未实现”。
6. **TUI smoke 周期性超时**（见 §8）；macOS runner 容量排队/取消。
7. **P2 决策已确认**（§11）；P2-a0 NAT 直连已完成；P2-a1/a2 尚未实现。
8. **VZ NAT 直连已实测**（host `192.168.64.1` ↔ guest `192.168.64.5`，ping/nc 通过）；第一版 SSH 直连、无常驻 agent。网络坏/气隙首启/逐命令审计场景不在第一版覆盖，只有硬需求才加 P2-h vsock（范围锁死）。
9. **virtiofs 无法按路径排除 `.git/target/node_modules`**：P2 计划先整仓挂载 + 工具配置规避；这是与 brief 的偏差。
10. **无 Intel/Windows 验证**：Intel 不支持 arm64 VZ；Windows/WSL2 未实现。
11. **README/roadmap 仍是旧定位**；P2 文档已指出需改，但尚未改（避免在定位未确认前动主叙事）。
12. **文档/产物版本**：VM 镜像 v2、bundle 419.6 MiB、app 431.9 MiB、install 921 MiB；后续改动需同步 ADR/验收数字。

## 10. 当前 P2 计划（决策已确认，未实现）

- [P2-env-workplan.md](plan/P2-env-workplan.md)：`env up/down/status/exec/ports/reset/evidence`。
- **契约拆分**：镜像契约进 `buildspec.yaml`（`dev.profile`/`dev.image`），运行时契约定 `env.yaml`（repo/资源/SSH/端口/生命周期）。
- **SSH 直连，不做自研 vsock 桥/常驻 agent**。2026-11-30 实测 VZ NAT host→guest 可直连：guest `192.168.64.5`，host `bridge100 192.168.64.1`，ping 0% 丢包、`nc` 直连成功。guest 用一次性 `sysemble-bootstrap.service` 配置 sshd/user 后退出。
- `ExecBackend` 接口保留；第一版 `SshExecBackend`。vsock 只在硬需求（网络坏、气隙首启、逐命令审计）下增加，范围锁死：argv exec + health + port-proxy；不做文件管理/shell/token/审计；默认非 root。
- P2-a：**a0 已完成**（NAT 直连实测）；**a1** dev 镜像 v3（sshd + bootstrap oneshot）；**a2** helper `serve` + `crates/sysemble-env` + CLI + `buildspec.dev`/`env.yaml`。
- 噪声：先用 `CARGO_TARGET_DIR`/ignore/watcher 配置挡 ~90%；FUSE 测量后再评估。
- 后续 b exec、c 端口、d profiles、e reset、f MCP、g evidence。
- 明确不做：IDE/LSP、云沙箱、GPU/USB 直通、认证/HIL/EMC/出口/密级工具化、常驻 agent。

## 11. 已确认的决定（2026-11-30）

1. **镜像契约进 buildspec，运行时契约定 `env.yaml`**（不再用 `envspec.yaml`）。
2. **先 SSH，不做自研 vsock 桥**；`ExecBackend` 留接口；只有硬需求才加 vsock，范围锁死 argv exec + health + port-proxy，不做文件管理/shell/token/审计，默认非 root。
3. **噪声先用工具配置挡**；FUSE 是测量后的最后手段。
4. **不为了架构完整先写常驻 agent**。
5. P2-a0 已完成（NAT 直连实测），下一步 a1/a2。

## 12. 接手 60 分钟 checklist

1. `cd` 仓库；`git pull`；确认 HEAD 与 `git status` 干净。
2. 按 §2 读文档（先 0003 + P2 workplan + OPUS-START + P1-e5 验收）。
3. `open -a Docker`，等 `docker info`。
4. 跑 §7 的根测试（61）、桌面测试（93 + 2 ignored）、acceptance（17/17）、clippy。
5. 打开 `engine/vm/bundle/dist/Sysemble.app`，手动点 Install engine（若未装）、再跑一次 Build；记录 GUI 是否顺滑（这是唯一 BLOCKED 项）。
6. 跑一次真实 VM E2E（§7 的 `--test real_vm --ignored`）确认 x86_64 产物；跑一次真实 bundle 安装。
7. 读 P2 workplan §3/§4；§11 的决定已确认，P2-a0 已完成。
8. 直接派 P2-a1/a2（或让 Opus 通过 dsh-baton 下发）；每个 session 只写自己目录、禁止 git；Opus/主线程集成/提交/CI。
9. 提交/推送用 §1 的 credential helper 命令；盯 11 个 CI job。
10. 关键切片完成后派独立验收，写 `docs/acceptance/P2-*.md`。

## 13. 工作规则（必须遵守）

- 子代理**只写自己目录**，禁止 `git`；主线程负责 commit/push/CI。
- `builders/debian/**` 是冻结契约，不要改行为；新增能力放 `crates/sysemble-env` / `engine/vm`。
- Tauri crate 是**独立 workspace**，用 `--manifest-path`，不要加进根 workspace。
- 不为了“绿”放宽断言；flake 要记录并重跑，不删测试。
- macOS APFS 默认大小写不敏感：任何 Debian rootfs 都不要直接写宿主 bind mount（会 `PAM.7.gz`/`pam.7.gz` ELOOP）；容器内 `/out` 或 VM 内盘构建。
- macOS runner 无嵌套虚拟化：VZ 真实启动只能在真机；CI 只编译/probe/静态测试。
- 不要提交 `engine/*/build/`、`engine/vm/bundle/{build,dist}/`、`out/`、`target/`；不要提交 6/12 GiB 镜像。
- 路径含中文/空格：Rust 用 `OsString`，shell 加引号；`bash 3.2` 兼容（macOS `/bin/bash`）。
- `SYMBLE_BUILDER` 是测试/替换钩子（历史拼写），不是产品开关。
- 已知坑：`findiso=` 是 ISO 文件路径（CD 用 `live-media-path=/live`）；boot.live 只认 `live-boot`/`live-media`/`squashfs`；桌面 marker unit 要有界重试；TUI 在 ttyS0 先停 `serial-getty@ttyS0`；A10 允许目录需随新目录更新（当前含 `engine/`、`apps/desktop`、`docs/design`、`docs/roadmap.md`）。
- 证据/验收：不要只信 CI 绿；下载 artifact、重算 sha256、读日志、重跑真实 E2E。

## 14. Opus 主脑控制（dsh-baton，2026-11-30 配置）

- `dsh-baton-host@0.6.19` 已安装并启用；MCP server 路径 `~/.dsh-baton/app/src/server.mjs`，socket `~/.dsh-baton/host.sock`。
- Sysemble 已注册为 Harness 工作区：`58c8a691-61d4-4b03-8ce4-48cd3d07c3a8`，路径即本仓库。
- Claude Desktop 的 `claude_desktop_config.json` 已加入 `dsh-baton`（备份 `*.bak-dsh-baton-20261130-204205`）；**需完全重启 Claude Desktop** 后在新对话里调用 `dsh_list_workspaces` 验证。
- Claude Code 的 `~/.claude.json` 由插件自动写入（备份 `~/.claude.json.bak-dsh-baton`）；当前机器没有 `claude` CLI，若用命令行版需另装。
- 操作手册、Opus 启动提示、模型/审批/安全说明：[docs/BATON.md](BATON.md)。
- 端到端自测：通过 MCP 发一个只回复 `BATON-OK` 的任务，返回 `BATON-OK`（session `session-d34b3d19-a36a-435c-bc9b-4d564dff3c78`）。

## 15. 工作分配（Opus 主脑，2026-11-30）

- 角色：**Opus 5.5 = 主脑**（架构、任务分解、审阅、最终 commit/push/CI）；**DeepSeek Harness = 执行 session**；用户 = 产品决策/验收。
- 详细 prompt、边界、dsh_send 模板：[OPUS-START.md](OPUS-START.md)。
- 第一步：Opus 调 `dsh_list_workspaces` 确认 Sysemble（id `58c8a691-…`），并行下发 A/B。

| Session | 切片 | 只写这些目录 | 交付 | 检查 |
|---|---|---|---|---|
| A | P2-a1 dev 镜像 v3 + 一次性 bootstrap | `engine/vm/image/**`、`engine/vm/guest/**` | sshd、bootstrap oneshot、dev 用户/key/ip/ready；无 agent | 镜像构建、image_test 静态/在线 |
| B | P2-a2 helper serve + EnvManager/CLI + 契约 | `engine/vm/macos/**`、`crates/sysemble-env/**`、`crates/sysemble-cli/**`、`crates/sysemble-core/**`、`spec/**` | `sysemble-vm serve`（无 vsock）、`env up/status/down`、`buildspec.dev`/`env.yaml`、`SshExecBackend` | `cargo test --workspace`、桌面测试、clippy、本机 spec→SSH |
| C | P2-a3 独立验收 | `docs/acceptance/**` | `P2-a.md` | 重跑 SSH/无 agent/UID-GID/status/down；不信 CI |
| Opus | 集成 | 最终 commit/push/CI | 审阅 A/B/C、修冲突、提交、盯 11 job | 全绿 + 你的判断 |

规则：session **禁止 git**；Opus 负责 commit/push；A/B 可并行（目录不重叠），B 的 E2E 等 A 的镜像；C 在合并后跑。不要提前做 P2-f/vsock/FUSE/Windows/GUI。

## 16. 资料索引

| 类型 | 文件 |
|---|---|
| 新定位 | `docs/design/0003-positioning.md` |
| 下一步计划 | `docs/plan/P2-env-workplan.md` |
| VM 封装 | `docs/design/0002-vm-packaging.md` |
| 最近验收 | `docs/acceptance/P1-e5.md`（另有 e2a/e2b/e3/e4、P0/P1-a） |
| 切片计划 | `docs/plan/P1-e{1,2,3,4,5,6a}-workplan.md`、`P2-env-workplan.md` |
| 引擎镜像 | `engine/image/**`、`engine/runtime/container-entry.sh` |
| VM | `engine/vm/{image,guest,macos,bundle,spikes}/**` |
| 桌面 | `apps/desktop/src-tauri/src/{engine,build,install,lib}.rs`、`apps/desktop/ui/**` |
| 构建器 | `builders/debian/**`（冻结） |
| CI | `.github/workflows/ci.yml`（11 job） |
| 本机产物 | `.app`/bundle/image 路径见 §6 |

## 17. 术语

- **local / container / vm**：`engine_info` 的三种后端；VM 为 macOS VZ，container 为 docker/podman amd64 引擎镜像。
- **engine-in-VM**：arm64 VZ guest 内用 podman + Rosetta 跑现有 amd64 引擎镜像，产出 x86_64 构建物。
- **dev 镜像 / profile**：P2 提供长期开发环境与按 profile 的工具链（尚未实现）。
- **env**：P2 的长期环境（up/exec/ports/reset/evidence），不是一次性 build。
- **evidence**：可归档的 JSON（spec digest、镜像 digest、工具链、命令、断言、SBOM/CVE 位）。
- **VZ / Rosetta / virtiofs / vsock**：Apple Virtualization.framework / x86_64 翻译 / 共享目录 / 主机-客机套接字。
