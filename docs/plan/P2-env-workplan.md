# P2 工作分解：Linux 开发环境供给（env up / exec / ports / reset / evidence）

- 日期：2026-11-30
- 基线：`e028dd4`（P1-e5 打包完成；brief 写的 `8c13d59` 之后又落了 P1-e5，资产更多）
- 定位：见 [ADR 0003](../design/0003-positioning.md)；本文件只定义 P2 的实现契约
- 原则：**增量长**——保留 P0/P1 的构建、ISO、安装器、boot-check、容器/VM 引擎；新增环境运行时与工具链目录，不重写

## 1. 目标与判定

**目标**：`spec → sysemble env up → SSH 可登录 → exec 可执行 → 证据可导出`，5 分钟内完成（本机、已安装引擎镜像）。

**P2-a 判定**：一条命令从 `examples/dev-rust.yaml` 起 VM，输出可直接执行的 SSH 命令，登录后 `rustc --version` 与 `pwd=/work` 正确；`env status --json` 可读；`env down` 干净停止。

**总判定**：
- 环境可执行、可重置、可验证；
- 工具链按 profile 供给；
- 证据可归档；
- 现有 61 + builder 131/312/201 + tools 40/15/20 + desktop 93 测试不回归，CI 11 job 绿。

## 2. 架构

```
┌──────────────────────────────────────────────────────────────┐
│ CLI / MCP / 桌面（P2-f 后置）                                │
│  sysemble env up|down|status|exec|ports|reset|evidence       │
└───────────────────────┬──────────────────────────────────────┘
                        │ Rust: crates/sysemble-env
┌───────────────────────▼──────────────────────────────────────┐
│ EnvManager                                                   │
│  spec.env 解析 · 状态目录 · SSH 执行 · 端口清单 · 证据       │
│  backend: vm（macOS VZ） / container（P2 后置）              │
└───────────────────────┬──────────────────────────────────────┘
                        │ spawn / SIGTERM / 读 state JSON
┌───────────────────────▼──────────────────────────────────────┐
│ sysemble-vm serve（Swift，长驻）                             │
│  VZ VM · virtiofs repo(rw)/control(rw)/rosetta · vsock       │
│  host 127.0.0.1 端口 → vsock 1024 → guest 127.0.0.1:port     │
└───────────────────────┬──────────────────────────────────────┘
                        │ vsock
┌───────────────────────▼──────────────────────────────────────┐
│ guest: sysemble-agent（最小 C 桥）+ sshd + dev 用户          │
│  vsock:1024 --[2B guest port]--> 127.0.0.1:<port>            │
│  control/uid_gid · authorized_keys · ready                   │
└──────────────────────────────────────────────────────────────┘
```

**关键事实**：Virtualization.framework 的 NAT 只允许 guest 出站，**没有 host→guest 端口转发 API**（SDK 实测无线程转发接口）。因此 SSH/端口必须经一个**最小传输桥**：

- guest 侧 `sysemble-agent` 只做 vsock→TCP 的字节转发，不提供 exec/文件/权限 API；
- 宿主 helper 监听 `127.0.0.1` 端口，连 vsock，转发到 guest；
- **exec 仍走 SSH**（`env exec` = `ssh` 包装），符合“SSH 优先、agent 最小化”。

## 3. 冻结接口

### 3.1 spec `env` 段（buildspec 可选，向后兼容）

```yaml
apiVersion: sysemble/v1
# ... 现有 target/modules ...
env:
  name: dev                     # ^[a-z][a-z0-9-]{0,31}$
  runtime: vm                   # vm（macOS）；container/local 后置
  profile: rust                 # base|rust|python-ml|cpp-graphics|kernel-bsp|embedded
  image: sysemble-dev:0.3.0     # 可选；缺省按 profile
  repo:
    path: .                     # 相对 spec 目录；绝对路径允许
    mount: /work
    access: rw                  # rw|ro
  resources: {cpus: 4, memory_mb: 8192, disk_gb: 20}
  ssh: {user: dev, host_port: 0}   # 0=自动
  ports:
    - {host: 3000, guest: 3000}
  idle_timeout_minutes: 120
  evidence: {enabled: true}
```

校验：用户不能是 root；host_port 0 或 1024–65535 且不冲突；ports 去重；repo 路径存在；profile 枚举；资源范围（cpus 1–8、memory 2048–16384、disk 8–64）。`env` 缺省时构建命令不受影响；`env up` 报可读错误并提示添加 env 段。

### 3.2 CLI（先 CLI，MCP 后置）

```
sysemble env up      --spec <path> [--name <env>] [--json] [--timeout 300]
sysemble env status  [--name <env>] [--json]
sysemble env down    [--name <env>] [--json]
sysemble env exec    [--name <env>] [--timeout 120] [--max-bytes 1048576] -- <cmd...>
sysemble env ports   [--name <env>] [--json]
sysemble env reset   [--name <env>] [--yes] [--json]      # P2-e
sysemble env evidence --name <env> --out <dir> [--json]   # P2-g
```

退出码：0 成功；1 spec/env 错误；2 用法；3 环境未运行；4 超时；5 SSH/远端非零（`exec` 用 JSON 的 exit_code，不把远端非零当 CLI 错误）。`--name` 缺省取 spec `env.name`。

### 3.3 状态与 JSON（`sysemble/env/v1`）

`env up --json`：

```json
{
  "apiVersion": "sysemble/env/v1",
  "name": "dev",
  "id": "dev-6f1c2a",
  "state": "running",
  "runtime": "vm",
  "profile": "rust",
  "spec": "/abs/buildspec.yaml",
  "spec_sha256": "…",
  "repo": {"host": "/abs", "guest": "/work", "access": "rw", "host_uid": 501, "host_gid": 20},
  "image": "sysemble-dev:0.3.0",
  "ssh": {"host": "127.0.0.1", "port": 49152, "user": "dev",
          "command": "ssh -p 49152 dev@127.0.0.1", "known_hosts": "…"},
  "ports": [{"host": 3000, "guest": 3000}],
  "started_at": "2026-11-30T…Z",
  "state_dir": "/Users/…/Library/Application Support/Sysemble/envs/dev"
}
```

`env exec --json`：

```json
{"apiVersion":"sysemble/env/v1","env":"dev","command":["rustc","--version"],
 "exit_code":0,"stdout":"rustc 1.100.0\n","stderr":"","duration_ms":42,
 "truncated":false}
```

限制：stdout/stderr 各 1 MiB 默认上限；超时发送 SIGTERM/SIGKILL；不合并流；远端非零 exit_code 原样返回。

### 3.4 状态目录

```text
~/Library/Application Support/Sysemble/envs/<name>/
  env.json            # EnvRecord，原子写
  vm-disk.img         # 从基础镜像 clone 的开发盘（12 GiB 稀疏）
  ssh/id_ed25519{,.pub}
  known_hosts
  control/            # 传给 guest，rw（/run/sysemble）
    authorized_keys
    uid_gid           # "<uid>:<gid>:<user>"
    ready             # guest 写
    agent.log
  logs/serial.log
  logs/helper.log
```

基础镜像仍来自 `~/Library/Application Support/Sysemble/engine-vm/<vm-version>/`（安装器管理），只读；每个 env clone 一份，reset 时删 clone 重 clone。

### 3.5 helper `serve`（engine/vm/macos）

```
sysemble-vm serve --image-dir <dir> --repo <dir> --state-dir <dir>
                  --name <env> --control-dir <dir>
                  --forward <host>:<guest> [--forward ...]
                  [--cpus 4] [--memory-mb 8192]
                  [--ready-timeout 180] [--json]
```

- 长驻前台；SIGTERM → 停 VM、关闭监听、原子写 `state.json`，exit 0。
- vm 配置：repo rw `/work`、control rw `/run/sysemble`、rosetta、vsock、NAT、serial log。
- host 监听仅 `127.0.0.1`；每个 forward 建 listener，accept 后 `VZVirtioSocketDevice.connect(toPort: 1024)`，发 2 字节大端 guest 端口，然后双向 relay。
- 就绪：`control/ready` 出现 + 至少一个 SSH forward 收到 banner（或 `ssh -o ConnectTimeout=2 … true` 由 CLI 做）。helper 本身只保证端口监听与 ready。
- `state.json`：`{state, pid, boot_id, forwards, serial_log, started_at, ready}`，原子写。

### 3.6 guest `sysemble-agent`（最小 C）

- AF_VSOCK，监听 1024；每连接读 2 字节目标端口 → `connect(127.0.0.1:<port>)` → `poll` 双向转发；连接数上限 32，空闲 10 分钟关闭。
- systemd unit `sysemble-agent.service`；启动时读 `/run/sysemble/uid_gid`，确保用户存在（同数值 uid/gid）、`/home/<user>` 归属、`.ssh/authorized_keys` 安装、sshd 启动、写 `ready`。
- **不提供** exec/文件/包管理 API；这些走 SSH。

### 3.7 镜像 v3（dev）

- 在 v2 基础上加：`openssh-server`、`build-essential`/`pkg-config`/`git`/`curl`、`sudo`、`gcc`（编译 agent）。
- 默认用户 `dev`（uid/gid 启动时按宿主调整）；sshd 仅监听 127.0.0.1（通过 agent 转发），禁用密码、root 登录；`AllowUsers dev`。
- 工具链 profile 通过扩展包集/`/opt` 清单供给（P2-d）；P2-a 只要求 `rust` profile 的 `rustc/cargo` 可执行。

## 4. 切片

| 切片 | 内容 | 边界 | 验收 |
|---|---|---|---|
| **P2-a0**（spike） | VZ vsock 连通性 + agent 桥最小验证 | `engine/vm/spikes/**` | guest 内 `nc`/agent 可从宿主连到 guest sshd banner |
| **P2-a1** | dev 镜像 v3（sshd/agent/用户供给）+ agent C + 构建测试 | `engine/vm/image/**`、`engine/vm/guest/**`、`engine/vm/agent/**` | 镜像构建、静态测试、chroot 冒烟 |
| **P2-a2** | helper `serve` + vsock 代理 + `crates/sysemble-env` + CLI env up/down/status + spec env 段 | `engine/vm/macos/**`、`crates/sysemble-env/**`、`crates/sysemble-cli/**`、`spec/**` | 本机 5 分钟内 spec→SSH；status JSON；down 干净 |
| P2-b | `env exec`（SSH 包装、结构化结果、超时/截断） | `crates/sysemble-env/**`、`crates/sysemble-cli/**` | `cargo test` 远端 exit/stdout/stderr |
| P2-c | 端口转发 + 能力清单（工具链版本、sshd、端口） | `engine/vm/macos/**`、`crates/sysemble-env/**` | 宿主访问 guest:3000 |
| P2-d | dev profiles（rust/python-ml/cpp-graphics/kernel-bsp/embedded）+ 版本断言 | `engine/vm/image/**`、`spec/**`、`crates/sysemble-env/**` | 每 profile 版本正确、可编译最小例 |
| P2-e | `env reset`（停 VM、删 clone、重 clone、冷启动） | `crates/sysemble-env/**`、`engine/vm/macos/**` | 改坏后 reset 恢复；repo 不受影响 |
| P2-f | 本地 MCP（env/exec/verify，三态权限） | 新 `crates/sysemble-mcp/**`（后定） | harness create/exec/reset |
| P2-g | `env evidence`（JSON：spec digest、镜像 digest、工具链、命令、端口、断言、SBOM/CVE 位） | `crates/sysemble-env/**`、`tools/**` | 可归档 JSON，评估方可读 |

**P2-a 拆两个子代理**：a1 镜像+agent（不依赖 Rust/serve），a2 helper+Rust/CLI（可先用假 agent/端口冒烟）；a0 spike 可由主线程或 a1 顺带完成，若 vsock 不通立即停下改方案。

## 5. 验收与测试

### 5.1 P2-a

- 本机：`sysemble env up --spec examples/dev-rust.yaml --json` ≤ 300 s；输出的 `ssh.command` 可直接登录；`pwd=/work`、`rustc --version`、`whoami=dev`、宿主 touch 文件在 guest 可见且属主为宿主 uid。
- `env status --json` 字段完整；`env down` 后进程/监听消失、镜像保留；再次 up 复用/重建策略明确。
- 回归：根 61、桌面 93、builder 131/312/201、tools 40/15/20、acceptance 17/17；CI 11 job。
- 独立验收：`docs/acceptance/P2-a.md`，必须包含至少一次真实 SSH 会话与端口连通证据。

### 5.2 后续切片

- P2-b：exec 的 exit/stdout/stderr/超时/截断/注入安全；
- P2-c：`127.0.0.1:3000 → guest:3000`；
- P2-d：profile 版本矩阵；
- P2-e：reset 前后 disk sha/内容差异、repo 完整性；
- P2-f：MCP 三态权限（read/write/destructive）与确认；
- P2-g：evidence schema 冻结 + 样例 + 评估方可读性审查。

## 6. 兼容与不改动

- `builders/**` 冻结契约不改；构建仍可 `env exec -- bash builders/debian/build.sh ...`。
- 桌面 `BuildManager` 暂不改；P2-a 只新增 `sysemble-env` 与 CLI。后续把 BuildManager 委托给 EnvManager 时保持 IPC `start_build/get_build/...` 不变。
- Tauri crate 仍是独立 workspace；新 crate 进根 workspace。
- 现有 CI 11 job 必须绿；新增 crate 测试进 `rust` job。
- Windows/WSL2、Linux 容器后端、GUI env 面板不在 P2-a。

## 7. 风险

1. **VZ 无 inbound NAT**：已确认；必须 agent 桥。若 vsock 在 VZ guest 不可用（内核模块/设备），P2-a 需改方案（QEMU? 用户态 socket?），先做 a0 spike。
2. **UID/GID 映射**：guest 用户与宿主数值一致；若宿主 uid 与镜像已有用户冲突，需要 `-o`/调整；文件属主错误会破坏 repo。
3. **repo rw 安全**：guest 可写宿主仓库；exec 默认非 root，但仍是风险；文档与确认提示必须明确。
4. **exclude 无法在 virtiofs 生效**：`.git/target/node_modules` 只能通过工具配置规避；这是与 brief 的偏差，需在 P2-a 报告写清。
5. **SSH 经代理的延迟/稳定性**：banner/长连接/大文件；需要 keepalive、超时、重连策略。
6. **长驻 VM 资源**：8 GiB/4 vCPU；idle timeout；同时多 env 的资源上限。
7. **无 snapshot**：reset 只能删盘重建；P2-e 需验证 12 GiB clone 的耗时。
8. **安全**：exec 即 shell；MCP token/egress/destructive 确认后置但必须设计。
9. **CI 无法跑 VZ**：真实链路仅本机/用户 Mac；CI 只编译/单测/静态。
10. **spec schema 兼容**：`env` 必须可选，旧示例/测试不破坏。

## 8. 非目标（P2）

- IDE/LSP/补全/聊天/文件管理器；
- Windows app 模式、GPU/USB 直通、原生快照；
- 通用云沙箱/多租户；
- Yocto/Buildroot 替代；
- 认证/HIL/EMC/出口/密级工具化；
- Linux 容器后端（P2 后置）；
- GUI env 面板（P2 后置；先 CLI）。

## 9. 第一切片派工（待产品确认后执行）

1. **P2-a0 spike**（1 个子代理）：`engine/vm/spikes/vsock-*`，验证 host→vsock→guest TCP；失败则报告并停下。
2. **P2-a1**：dev 镜像 v3 + agent（`engine/vm/image/**`、`guest/**`、`agent/**`）。
3. **P2-a2**：helper serve + vsock proxy + `crates/sysemble-env` + CLI + spec env（`engine/vm/macos/**`、`crates/sysemble-env/**`、`crates/sysemble-cli/**`、`spec/**`）。
4. 本地 E2E：5 分钟 spec→SSH；独立验收写 `docs/acceptance/P2-a.md`；commit/push/CI。

> 本文件与 ADR 0003 是 P2 的起点；**未写实现代码**。等定位与接口确认后，按 §9 派工。
