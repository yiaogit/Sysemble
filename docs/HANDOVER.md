# Sysemble 项目交接（2026-12-01）

> 给接手的模型 / harness：这是一份自包含交接文档。先读 §2 必读清单，再读 [PROGRESS](plan/PROGRESS.md)；HEAD 以 `git log -1` 为准。**M0 已完成并通过独立验收，下一步是 M1（App 成为运行时）。**

## 0. TL;DR

- 定位已由 [0004 §0](design/0004-architecture-baseline.md) 重新确定：Sysemble 是给 AI agent 用的 Linux 系统开发工位和检验台。系统怎么设计、怎么构筑由 agent 决定；Sysemble 只保留 agent 自己不具备的能力和需要保护的部分。
- M0 已完成并通过独立验收（[P2-a](acceptance/P2-a.md)）：`sysemble env up/status/down`、瘦身后的 0.3.0 基础镜像、真机端到端脚本、推送前钩子。CI 的 11 个任务不变。
- 五个设计验证项（S6、S9、S10、S11、S13）已完成并写回 [0005](design/0005-architecture-design.md)：检查点、差异、收尾、Tauri 常驻运行时、接口定义生成。
- 下一步是 M1：App 成为运行时，命令行改为瘦客户端；[M1 契约](plan/M1-contract.md) 已冻结。
- **没有 Apple Developer ID**：`.app` 仍是 ad-hoc 签名、未公证；本机可运行，跨机分发会被 Gatekeeper 拦截。进 M4 时再买账号。

## 1. 仓库与环境

| 项 | 值 |
|---|---|
| 仓库 | `https://github.com/yiaogit/Sysemble`（public，main） |
| 本地 | `/Users/yiao/Documents/linux软件设计框架/sysemble`（路径含中文，代码用 `OsString`；shell 必须加引号） |
| 当前 HEAD | 以 `git log -1` 为准 |
| 工作区 | M0 提交后应为干净 |
| 主机 | macOS 26.6.2 arm64（Darwin 25.6.0），Apple Silicon |
| Rust | 1.100，`CARGO_HOME=/Users/yiao/Documents/linux软件设计框架/.tools/cargo`，`RUSTUP_HOME=.../.tools/rustup` |
| Node/npm | Node 25.2.1 / npm 11.6.2（无 pnpm）；桌面 UI 是原生 HTML/JS，不是 React |
| Docker | Docker Desktop 29.1.2；**需要时先 `open -a Docker` 并等待 `docker info`** |
| Linux/root | 本机**没有** Linux/root、mmdebstrap、qemu、OVMF；真实构建只能在 CI 或 VZ VM 内 |
| Apple 证书 | **没有 Developer ID / App Store Connect key**（`security find-identity` 为 0） |
| GitHub 账号 | `gh auth` 活动账号是 `yiaogit`；`tonyelos` 也登录着，推送前先确认活动账号 |
| 推送命令 | `git -c credential.helper= -c credential.helper='!gh auth git-credential' push origin main` |
| 预推送钩子 | **未安装**；需要时 `bash tools/hooks/install.sh`（见 §7） |

本机工具链注意事项：

- 工具链在仓库旁的 `../.tools`，不在默认 `PATH`。Harness 会话里直接跑 `cargo` 可能得到 127；用 `$CARGO_HOME/bin/cargo`，或把 `$CARGO_HOME/bin` 加到 `PATH`。
- Python 校验依赖是临时目录 `/tmp/pylibs314`（`jsonschema==4.23.0` + `pyyaml`），可能被系统清理；重建：
  ```bash
  /opt/homebrew/bin/python3 -m pip install --target /tmp/pylibs314 'jsonschema==4.23.0' pyyaml
  ```
- `api.github.com` 的 DNS 偶尔失败（`github.com` 正常）。临时 workaround 见 §8.3。
- 仓库根有大量构建产物（`target/`、`out/`、`engine/*/build/`、`engine/vm/bundle/{build,dist}/`），均被 gitignore；不要提交。

## 2. 必读清单（按顺序）

1. [0004 架构基线](design/0004-architecture-baseline.md)——**先读 §0**（职责划分、取舍规则）；§1、§14 是定位和已定事项。
2. [0005 架构设计](design/0005-architecture-design.md)——部件、进程、接口、工位、检验、证据；§2 是总览，§17 是新增决定。
3. [M-task-plan](plan/M-task-plan.md)——M0–M6 里程碑、M1 工作包、§1 工作规则。
4. [M1-contract](plan/M1-contract.md)——M1 的代码布局、协议、方法表、磁盘布局（K1–K12）。
5. [PROGRESS](plan/PROGRESS.md)——主脑台账，记录 M0 每一步的数字、结论和“主脑的工作备忘”。
6. [P2-a 验收](acceptance/P2-a.md)——M0 独立验收：H1–H17 通过、H18 记录、10 条非阻塞问题和 §4 的结果表。
7. [评审报告](reviews/2026-11-30-opus-architecture-review.md)——§2.2 能力清单、§3.3 buildspec 落差、§3.7 打包、§10 对外表述。

历史材料：[0003 定位](design/0003-positioning.md) 的定位一节已被 0004 取代；[P2-env-workplan](plan/P2-env-workplan.md) 的 P2-a 契约由 M0 契约修订、P2-b 及以后由 M-task-plan 取代，保留作历史记录。

代码入口：

- `crates/sysemble-core/src/{model,plan,validate}.rs`
- `crates/sysemble-cli/src/{main,args,output}.rs`
- `crates/sysemble-env/src/**`（运行时共享库：envfile、image、network、keys、launcher、process、error）
- `engine/vm/macos/**`（Swift helper：`probe`/`run`/`serve`）
- `engine/vm/image/**`、`engine/vm/guest/**`（0.3.0 基础镜像与一次性引导）
- `builders/debian/{build.sh,lib.sh}`（冻结契约，不要改）
- `apps/desktop/src-tauri/src/**` + `apps/desktop/ui/**`（当前仍是构建向导）
- `tools/e2e/runtime_real.sh`、`tools/hooks/**`（运行时真机 E2E 和推送前钩子）
- `tests/acceptance/run.sh`、`tools/validate.py`（验收与 schema）

## 3. 新定位（摘要）

Sysemble 是给 AI agent 用的 **Linux 系统开发工位和检验台**。agent 负责系统架构、基础系统选择、分区/启动、构建方式和界面设计；Sysemble 只做 agent 自己不具备或需要被保护的事：

- agent 不具备：时间与规模（重复启动、矩阵、长时间运行）、破坏性条件（断电、断网、写满、时钟跳变）、多台被测机及其链路、跨会话记忆（历史库、回归二分）、稳定的眼和手、可几秒回退的工位。
- 需要保护：判定与证据由工具产生、宿主边界、密钥与发布闸门、操作记录、人的接管与审批。

取舍规则（0004 §0）：一样东西留在 Sysemble 里，当且仅当 agent 自己不具备，或者它需要被保护；其余交给 agent。Debian 构建器、buildspec、模板降为可选参考路径，不再是主路径。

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
| **M0** | 契约冻结；0.3.0 瘦身镜像（781 MiB、223 包）；`env up/status/down`；真机 E2E；推送前钩子；README/roadmap/交接更新 | [P2-a 验收](acceptance/P2-a.md)（历史）、`tools/hooks` 91 项、`tests/acceptance` 17/17；真机脚本已由 `runtime_real.sh` 取代 |

M0 的提交以 `git log` 为准，本文件不抄提交号。

## 5. 当前架构

**现状（M0）**：命令行直接编排虚拟机。`sysemble env up` 读取 `env.yaml`，启动 helper `sysemble-vm serve`，由 Virtualization.framework 起一台 arm64 Debian 工位，经 SSH 使用；`status`/`down` 管理同一台工位。`crates/sysemble-env` 是库，命令行是编排者，不经过 App。基础镜像是 0.3.0（781 MiB、223 包）。桌面 App 仍是构建向导，不认识 env。

**目标（见 [0005 §2](design/0005-architecture-design.md)）**：App 进程内装 `sysemble-runtime`；命令行改为瘦客户端，经本机 Unix 套接字请求运行时。工位、封闭检验机、后台任务、控制权、操作记录和证据都归运行时，helper 只负责一台虚拟机。M1 契约见 [M1-contract](plan/M1-contract.md)。

## 6. 资产与产物

| 路径 | 大小/说明 | 是否提交 |
|---|---|---|
| `engine/vm/image/build/{disk.img,vmlinuz,initrd.img,sysemble-vm.json}` | 12 GiB 逻辑 / **781 MiB 实际**；0.3.0；**223 包**；`disk.sha256=805100f1581beae0bf945acb594fcd471214332c5e5f3e6cf7b67a66d47d2b0d` | 否（gitignore） |
| `engine/image/build/engine-image.tar` | 119,632,384 B（114 MiB，amd64 OCI archive） | 否 |
| `engine/vm/bundle/build/` | 419.6 MiB；`vm_version=0.2.0`，不含 env | 否 |
| `engine/vm/bundle/dist/Sysemble.app` | 431.9 MiB；0.2.0，ad-hoc；helper entitlement；依赖本机源码树 | 否 |
| `~/Library/Application Support/Sysemble/engine-vm/<ver>/` | 安装后约 921 MiB（0.2.0；12 GiB 稀疏盘实际约 736 MiB） | 本机用户数据 |
| CI artifacts | `engine-evidence`、`vm-image-evidence`、`boot-evidence*` | GitHub |

**bundle 和 `.app` 仍是 P1-e5 的 0.2.0**：没有 0.3.0 的 env 支持，也没有重打；`.app` 仍依赖 `builders/**` 和 `engine/vm/guest/**` 的本机源码树，不能换机器直接用。M1-13 会把 App 做成自包含。

## 7. 本机验证命令

```bash
cd "/Users/yiao/Documents/linux软件设计框架/sysemble"
export CARGO_HOME="$PWD/../.tools/cargo"
export RUSTUP_HOME="$PWD/../.tools/rustup"

# 根 workspace：178 passed / 0 failed
"$CARGO_HOME/bin/cargo" test --workspace

# 格式与静态检查：exit 0（CI rust 任务同样跑）
"$CARGO_HOME/bin/cargo" fmt --all -- --check
"$CARGO_HOME/bin/cargo" clippy --workspace --all-targets -- -D warnings

# 桌面：93 passed / 0 failed / 2 ignored
"$CARGO_HOME/bin/cargo" test --manifest-path apps/desktop/src-tauri/Cargo.toml
"$CARGO_HOME/bin/cargo" clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings

# 黑盒验收：17 passed / 0 failed / 0 blocked
PYTHONPATH=/tmp/pylibs314 bash tests/acceptance/run.sh

# schema 校验：10 个文件全 ok（需要 jsonschema/pyyaml；见 §1）
PYTHONPATH=/tmp/pylibs314 python3 tools/validate.py

# 容器引擎镜像测试：以输出为准（历史值不作为承诺）
bash engine/image/tests/image_test.sh
bash engine/image/tests/image_test.sh --docker

# VM 镜像 0.3.0：294 passed / 0 failed / 2 skipped；--docker --smoke：373 passed / 0 failed
bash engine/vm/image/tests/image_test.sh
bash engine/vm/image/tests/image_test.sh --docker --smoke

# VM helper 静态检查：77 passed / 0 failed（不启动 VM）
bash engine/vm/macos/tests/vm_test.sh

# 构建模式真机回归：80 passed / 0 failed（H17，需要 plan）
"$CARGO_HOME/bin/cargo" run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/plan.json
bash engine/vm/macos/tests/vm_test.sh --boot --plan /tmp/plan.json

# 真机端到端（Apple 芯片 macOS；需要 helper + 基础镜像）
bash tools/e2e/runtime_real.sh

# 推送前钩子自身的测试：91 passed / 0 failed（临时仓库 + 假脚本，不启动 VM）
bash tools/hooks/tests/pre_push_test.sh

# 安装推送前钩子（写入 .git/hooks/pre-push；不改 core.hooksPath）
bash tools/hooks/install.sh

# bundle / app 校验；以输出为准
bash engine/vm/bundle/build-bundle.sh --verify engine/vm/bundle/build
bash engine/vm/bundle/package-macos.sh --verify "$PWD/engine/vm/bundle/dist/Sysemble.app"

# 真实 x86_64 VM E2E（桌面 engine-in-VM，以输出为准）
"$CARGO_HOME/bin/cargo" test --release --test real_vm --manifest-path apps/desktop/src-tauri/Cargo.toml -- --ignored --nocapture

# 真实首启安装（以输出为准）
"$CARGO_HOME/bin/cargo" test --release --lib --manifest-path apps/desktop/src-tauri/Cargo.toml \
  install::tests::real_bundle_install -- --ignored --nocapture

# 打开打包 app（本机 ad-hoc）
open "$PWD/engine/vm/bundle/dist/Sysemble.app"
```

注意：`cargo test --lib real_vm` **选不中**集成测试；要用 `--test real_vm`。真实 VM/安装测试带 `#[ignore]`，CI 不跑。桌面测试的探针 4 秒超时在并发负载下会失败，单独重跑；不要据此改产品，见 §9。

## 8. CI

11 个 job：`schema`、`rust`、`boot-smoke`、`desktop-smoke`、`live-smoke`、`install-smoke`、`desktop-check`、`engine-check`、`vm-image`、`vm-helper`、`tui-install-smoke`。M0 之后的实际 run/提交号以 `git log` 和 Actions 为准，本文件不抄。

- `rust`：除 `cargo test --workspace` 外，新增 `cargo fmt --all -- --check` 和 `cargo clippy --workspace --all-targets -- -D warnings`；顺序 fmt → clippy → test。
- `vm-image`：在 `ubuntu-24.04-arm` 构建 0.3.0 镜像并跑 `image_test.sh --docker --smoke`；只上传 manifest/kernel/initrd/日志，不上传 12 GiB disk。
- `vm-helper`：在 `macos-latest` 编译/签名/probe，跑 `vm_test.sh`（77 项）；**不启动 VM**（GitHub macOS runner 无嵌套虚拟化）。
- `tui-install-smoke`：已知 flake，安装阶段通过、重启后 kernel 在 1200 s 内未起来（QEMU/TCG 慢）；重跑可能通过。不要放宽断言，先看 runner 负载与 boot timeout。
- Git push 后 11 个任务全绿才算完成；验收要下载 artifact、重算 sha256、读日志，不只信 CI 绿灯。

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
/tmp/ghapi.sh /repos/yiaogit/Sysemble/actions/runs/<run-id>
```

把 `<run-id>` 换成实际值，不要照抄旧 id。

## 9. 已知问题与风险（按优先级）

1. **无 Developer ID / 未公证**：`.app` 只在本机可运行；其他 Mac 需右键 Open 或 `xattr -dr com.apple.quarantine`；对外分发被 Gatekeeper 拦截。M4 解决。
2. **同一时间只能有一台工位**（P2-a H18）：两台并存时两个 guest 拿到同一个地址（`192.168.64.9`），第二台 `up` 失败，第一台随后也不可达。M1 由运行时统一分配地址（M1-contract K6）。
3. **guest 新建文件的属组未映射**（P2-a 非阻塞 3）：guest 在 `/work` 里新建的文件回到宿主后 uid/属主正确，但 gid 丢失，属组不是用户的主组；宿主→guest 方向正常。
4. **桌面探针测试高负载下超时**（P2-a 非阻塞 8）：`probe_rejects_unsigned_unsupported_and_foreign_helpers` 的 4 秒探针在并发构建下失败；单独重跑 93/0/2。M1 改 App 时处理，不要据此改产品。
5. **buildspec 与构建器有落差**（评审 §3.3）：构建器只落实包列表、`meta.name`（hostname）、`target.output` 的 qcow2/raw/iso，以及 `desktop.session`/`dev.profiles` 的装包；其余字段不落实或只装包不配置。
6. **`.app` 不自包含**（评审 §3.7；P1-e5）：运行时要读本机源码树里的 `builders/debian/build.sh`、`engine/vm/guest/**` 等；换机器不可直接用。M1-13 处理。
7. **GUI 首启安装未自动化**（P1-e5 唯一 BLOCKED）：`Install engine` 的点击/进度/Retry 需人手动验证；安装库层真实测试已过。
8. **TUI 安装器周期性超时**（§8）；不要放宽断言。
9. **`exec` 目前用 `-tt`**：stdout/stderr 合流（M0 为了断连杀远端进程的代价）；M1 K7 改为进程组看门狗，恢复两路分离。
10. **x86_64 engine-in-VM 产物未做 VM 内 boot-check**：P1-e5 只验证了构建和哈希；对外说“可启动”前要补。
11. **磁盘/旧环境不自动 GC**：旧 env、安装版本、检查点会累积；M1-14 的 `gc` 处理。
12. **virtiofs 不能按路径排除** `.git`/`target`/`node_modules`：目前整仓挂载靠工具配置规避；FUSE 不在 M1 范围。
13. **Intel Mac 不支持 arm64 VZ**；没有实机、硬件直通或 HIL 验证；其他宿主没有验证。
14. **部分底层单元测试主要用替身**；真实信号/进程行为由 `runtime_real.sh` 覆盖（PROGRESS 备忘）。

## 10. 当前计划

| 里程碑 | 一句话 |
|---|---|
| **M0 地基** | 契约、瘦身镜像、env up/status/down、真机 E2E、推送前钩子；已完成并验收。 |
| **M1 运行时与工位** | App 成为运行时；命令行改客户端；执行、任务、检查点、差异、封闭检验机、控制权、记录。 |
| **M2 检验台** | 被测机（x86_64 和 arm64）、眼和手、启动阶段、检验定义、封闭判定与证据、重复、断电。 |
| **M3 规模与破坏** | 多机与虚拟网络、其余故障、矩阵、历史查询、回归二分。 |
| **M4 界面与信任** | 完整界面、正式签名、审批点、凭据注入、证据保护、受保护的基线、发布闸门。 |
| **M5 参考路径与更多目标** | 参考构建路径搬进工位、spec 带文件、参考设计、宿主平级被测机、Android、虚拟硬件档案、Linux 宿主。 |
| **M6 评测** | 在复杂场景里比较准确性、可持续维护性和开发时间。 |

**M1 第一波**（见 [M-task-plan §5.2](plan/M-task-plan.md)）：M1-1 运行时骨架（R）、M1-2 helper 扩展（H）、M1-3 基础镜像（A）并行；结束时测试宿主能起来、命令行原型能握手、helper 在父进程退出后自己关机。详细接口见 [M1-contract](plan/M1-contract.md)。

## 11. 已确认的决定

指向 [0004 §10](design/0004-architecture-baseline.md)、[0004 §14](design/0004-architecture-baseline.md)、[0005 §17](design/0005-architecture-design.md)。最要紧的几条：

1. **App 是运行时，命令行是瘦客户端**；agent 的命令必须经过正在运行的 App（0004 §14 第 2 条、§4.1）。
2. **工位用户默认有免密 sudo**，模板可关闭（0004 §14 第 1 条）。
3. **封闭检验机**：判定和差异在工具自己的虚拟机里产生，agent 进不去（0005 §17 D5-1）。
4. **取舍规则**：只留 agent 不具备或需要保护的能力；构建器/buildspec/模板降为可选参考（0004 §0）。
5. **复杂场景评测推迟**到功能大体齐全之后（0004 §0）。
6. **暂不买 Apple 开发者账号**；进 M4 时再定（M-task-plan §9 第 4 项）。

## 12. 接手 checklist

1. `cd` 仓库；`git log -1`；`git status` 确认 M0 提交后干净。
2. 按 §2 顺序读 0004 §0 → 0005 → M-task-plan → M1-contract → PROGRESS → P2-a 验收 → 评审报告。
3. 确认 `../.tools` 工具链可用；`bash tools/hooks/install.sh` 安装推送前钩子（或确认已装）；`git config --get core.hooksPath` 应为空。
4. 跑 §7 的根测试、桌面测试、验收、VM 镜像与 helper 测试、`runtime_real.sh`、钩子测试；具体数字以对应报告的当前值为准。
5. 看一次 CI 的 11 个 job；不要只看绿灯，下载 artifact 抽核对 sha256/日志。
6. 读 M1-contract K1–K12；按 M-task-plan §5.2 起草 M1 第一波任务书（R/H/A 三条）。
7. 每条任务书写清：目标、可写目录、验收、测试、不做什么；先契约后任务书。
8. 会话只写自己目录、禁止 git；主脑审阅/提交/CI。上游会话没结束（含复核）不要给下游发任务。
9. 提交/推送用 §1 的 credential helper；只推 main，不强推；盯 11 个 job。
10. 每波结束主脑审阅并提交；全部波次完成后开 C 做 M1-16 独立验收，不攒到最后。

## 13. 工作规则（必须遵守）

- **角色**：主脑写契约/任务书、审阅、组织提交和 CI；实现会话按任务书只写指定目录、不用 git；C 独立验收只写 `docs/acceptance/**`；P 只执行主脑给出的 git 命令；用户决定方向和花钱的事。
- **先契约，后任务书**；任务书自包含，不转述对话。两个以上会话对接的东西先写契约。
- **验收看行为，不看报告**；实现方说“已验证”的，由 C 重做一遍；不要只信 CI 绿。
- **只在 main 前进，不强推**；11 个 CI 任务全绿才算完成。
- **验证项先行**；设计里标“待验证”的，在依赖它的工作包之前做完，结果写 `docs/experiments/`。
- **一个子目录同一时间只有一个会话**；上游会话没结束（含复核）不要给下游发任务。任务书里写明被验产物的摘要，验收方开始/结束各核对一次。
- 工具链在 `../.tools`；cargo 不在默认 `PATH`。任务书和 `checks` 里写清 `CARGO_HOME`/`RUSTUP_HOME`/`PATH`。
- 构建目录和缓存放 `/tmp`；不要提交 `target/`、`out/`、`engine/*/build/`、`engine/vm/bundle/{build,dist}/`、12 GiB 镜像。
- macOS APFS 默认大小写不敏感：Debian rootfs 不要直接写宿主 bind mount（会 `PAM.7.gz`/`pam.7.gz` ELOOP）；容器内 `/out` 或 VM 内盘构建。
- 路径含中文/空格：Rust 用 `OsString`，shell 加引号；`bash 3.2` 兼容（macOS `/bin/bash`）。
- 不要为“绿”放宽断言；flake 记录并重跑，不删测试。TUI 的已知 flake 见 §8。
- MCP、vsock、FUSE 仍不做；图形界面已因“App 是运行时”移出“不做”清单。
- 需要用户决定的事（花钱、不可撤销又两可）不替用户决定。

## 14. 主脑控制

- 继续指定**已有会话**的唯一可靠办法：`dsh_call`，`name` 为 `dsh_send`，`arguments` 给 `session_id`、`message`、`checks`。直接调 `dsh_send` 时 `session_id` 会被忽略；新会话用 `dsh_send` 加 `workspace_id` 和 `new_session: true`。
- 工作区 id 和会话 id 见 [PROGRESS](plan/PROGRESS.md) 末尾“主脑的工作备忘”；**不要把会话 id 抄进交接或任务书**，指向 PROGRESS 即可。
- 一个会话的任务没有结束（包括它自己的复核阶段），不要给依赖它产物的下游会话发任务。
- `dsh_wait` 的结果可能极大（构建文件全列出）。超限时用 python 解析 JSON，只取 `ended` 的 `run_id`/`state`/`final_text`/`evidence.checks`，过滤 `/target/`、`/.build/`、`.cargo-home`。
- Harness 沙箱里 `cargo` 可能不在 `PATH`；交付任务时写明工具链位置或装到 `/tmp`。
- 仍需回到用户的事：进 M4 时的 Apple 开发者账号；任何不可撤销又两可的决定。

## 15. 工作分配

角色按 M-task-plan §1.1；会话标识见 PROGRESS，这里不抄。

| 角色 | 负责 | 目录 |
|---|---|---|
| 主脑 | 契约、任务书、审阅、提交、CI | `docs/**`、`docs/plan/**` |
| R | M1-1 运行时骨架、M1-4/5/6/8/11 | `crates/sysemble-runtime/**`、`crates/sysemble-testhost/**`、`crates/sysemble-api/**` |
| H | M1-2 helper 扩展 | `engine/vm/macos/**` |
| A | M1-3 基础镜像 | `engine/vm/image/**`、`engine/vm/guest/**` |
| K | M1-7 命令行客户端、M1-14 | `crates/sysemble-cli/**` |
| V | M1-9 封闭检验机、M1-10 差异 | `crates/sysemble-guest/**`、`crates/sysemble-runtime/src/{runner,diff}/**` |
| T | M1-12 App 外壳、M1-13 打包 | `apps/desktop/**`、`engine/vm/bundle/**`、`skills/**` |
| D | M1-15 真机测试、钩子、CI | `tools/hooks/**`、`tools/e2e/**`、`tests/**`、`.github/**` |
| C | M1-16 独立验收 | `docs/acceptance/**` |
| P | 推送 | 只执行主脑给出的 git 命令 |

**M1 第一波**：R（M1-1）、H（M1-2）、A（M1-3）并行；D 继续维护钩子/CI；C 在全部波次完成后按 M1-16 跑独立验收。同一子目录同一时间只有一个会话；上游未结束不发下游。

## 16. 资料索引

| 类型 | 文件 |
|---|---|
| 定位与架构 | `docs/design/0004-architecture-baseline.md`（§0 必读）、`docs/design/0005-architecture-design.md` |
| 计划 | `docs/plan/M-task-plan.md`、`docs/plan/M1-contract.md`、`docs/plan/M0-contract.md`、`docs/plan/PROGRESS.md` |
| 最近验收 | `docs/acceptance/P2-a.md`（M0）；历史：`P1-e5.md`、`P1-e2a/b.md`、`P1-e3/e4`、`P0*` |
| 评审 | `docs/reviews/2026-11-30-opus-architecture-review.md` |
| 历史定位/计划 | `docs/design/0003-positioning.md`、`docs/plan/P2-env-workplan.md`、`docs/plan/P1-*-workplan.md` |
| 真机 E2E / 钩子 | `tools/e2e/runtime_real.sh`、`tools/hooks/{pre-push,install.sh}`、`tools/hooks/tests/pre_push_test.sh` |
| VM | `engine/vm/{image,guest,macos,bundle,spikes}/**` |
| 桌面 | `apps/desktop/src-tauri/src/**`、`apps/desktop/ui/**` |
| 构建器 | `builders/debian/**`（冻结） |
| CI | `.github/workflows/ci.yml`（11 job） |
| 本机产物 | `.app`/bundle/image 路径见 §6 |

## 17. 术语

- **工位**：一台 arm64 Linux 虚拟机，属于一个 agent 任务；当前 CLI 名词仍是 `env`。
- **被测机**：为了检验而启动的另一台机器（镜像、开发板、Android）；生命周期从属于工位或检验机。
- **封闭检验机**：工具自己的虚拟机，agent 进不去；不挂仓库、默认不出网，只跑判定和差异。
- **证据**：一次构建/检验的可归档记录（输入摘要、产物摘要、断言、截图、日志），由工具产生和保存。
- **检查点**：暂停虚拟机后克隆磁盘得到的回退点；不保留内存状态。
- **差异**：比较两个检查点的文件、包、服务、用户变化；在封闭检验机里算，agent 改不了比较程序。
- **env**：M0 的 `env up/status/down`；M1 扩展为运行时管理下的工位全生命周期。
- **engine-in-VM**：arm64 VZ guest 内用 podman + Rosetta 跑现有 amd64 引擎镜像，产出 x86_64 构建物。
- **VZ / Rosetta / virtiofs / vsock**：Apple Virtualization.framework / x86_64 翻译 / 共享目录 / 主机-客机套接字（vsock 不在 M1 范围）。
