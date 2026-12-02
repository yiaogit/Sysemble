> 历史记录：其中的直连命令与环境变量已被 M1 的运行时取代。

# P2 工作分解：Linux 开发环境供给（env up / exec / ports / reset / evidence）

> **历史记录（2026-12-01）：** P2-a 的契约已由 [`M0-contract.md`](M0-contract.md) 修订；P2-b 及以后的部分已被 [`M-task-plan.md`](M-task-plan.md) 取代。本文保留作历史记录。

- 日期：2026-11-30
- 基线：`7d77cc0`（P2 文档 + dsh-baton 接入）
- 定位：[ADR 0003](../design/0003-positioning.md)
- 原则：**增量长**——保留 P0/P1 构建、ISO、安装器、boot-check、容器/VM 引擎；新增环境运行时与工具链目录

## 0. 本轮已确认的决定（2026-11-30）

1. **契约拆分**：**镜像契约进 `buildspec.yaml`**（image/profile/image ref），**运行时契约定 `env.yaml`**（repo、资源、SSH、端口、生命周期、证据开关）。
2. **SSH 优先，不做自研 vsock 桥**：P2 第一版用 SSH 直连 VZ guest；`ExecBackend` 接口留好；只有出现“网络坏了还要执行 / 气隙首启 / 逐命令审计”的硬需求才加 vsock。
3. **vsock 若加，范围锁死**：argv exec + health + port-proxy；**不做**文件管理、不做 shell、token、审计；默认非 root。
4. **不要为了架构完整先写常驻 agent**。
5. **噪声先靠工具配置**：`CARGO_TARGET_DIR`、ignore 配置、watcher 参数挡掉 ~90%；FUSE 是测量后的最后手段。
6. **VZ NAT 连通性已实测**（2026-11-30，本机 macOS 26.6.2）：
   - guest `192.168.64.5/24`，gateway `192.168.64.1`；
   - host `bridge100` = `192.168.64.1/24`；
   - host `ping` guest 0% 丢包；`nc -vz guest 9999` 成功。
   - 结论：**host→guest 可直连**，SSH/端口不需要 vsock，也不需要常驻 agent。

## 1. 目标与判定

**目标**：`buildspec（镜像） + env.yaml（运行时） → sysemble env up → SSH 可登录 → exec 可执行 → 证据可导出`，5 分钟内完成（本机、已安装引擎镜像）。

**P2-a 判定**：
- `examples/dev-rust/buildspec.yaml` + `env.yaml` 一条命令起 VM；
- 输出可直接执行的 `ssh -i <key> dev@192.168.64.x`；
- 登录后 `pwd=/work`、`rustc --version`、宿主 touch 文件属主正确；
- 宿主可直接访问 guest 的端口；
- guest 内**没有** `sysemble-agent` 常驻进程（只有标准 sshd/systemd）；
- `env status --json`、`env down` 干净。

## 2. 架构

```
buildspec.yaml (镜像契约)          env.yaml (运行时契约)
  dev.profile / dev.image            name / spec / runtime / repo
  target / modules / build           resources / ssh / ports / idle / evidence
          │                                   │
          └──────────┬────────────────────────┘
                     ▼
              sysemble env up
                     │
          crates/sysemble-env (EnvManager)
            ├─ 解析 env.yaml + buildspec.dev
            ├─ 状态目录 / 密钥 / 证据
            ├─ SshExecBackend (ExecBackend::Ssh)
            └─ 启动 sysemble-vm serve
                     │
          engine/vm/macos: sysemble-vm serve
            ├─ VZ VM（12 GiB 稀疏盘，APFS clone）
            ├─ virtiofs: repo → /work (rw)
            ├─ virtiofs: control → /run/sysemble (rw, 一次性 bootstrap)
            └─ NAT: host bridge100 192.168.64.1 ↔ guest 192.168.64.x
                     │
          guest（无常驻 agent）
            ├─ fstab 挂 /work、/run/sysemble
            ├─ sysemble-bootstrap.service (oneshot)
            │   读 uid_gid + authorized_keys
            │   建 dev 用户、装 key、启动 sshd、写 ip/ready，然后退出
            └─ sshd:22（host 直连）
```

- 宿主到 guest 的 TCP 直接走 `bridge100`；`env ports` 显示 guest IP:port。
- 不再实现 vsock、不再有 `sysemble-agent` 常驻进程。
- 未来若加 vsock，只作为 `ExecBackend` 的另一实现，不改变上层契约。

## 3. 冻结接口

### 3.1 镜像契约：`buildspec.yaml`

在现有 buildspec 上增加**可选** `dev` 段（镜像/工具链），不改旧字段：

```yaml
apiVersion: sysemble/v1
# target / modules / ... 保持
dev:
  profile: rust                 # base|rust|python-ml|cpp-graphics|kernel-bsp|embedded
  image: sysemble-dev:0.3.0     # 期望的 dev 镜像 ref；可省略，按 profile 默认
```

- `dev` 只描述“要什么镜像/工具链”；不描述 repo/端口/SSH 等运行时。
- `sysemble validate/plan` 对无 `dev` 的旧 spec 完全兼容。
- `dev.image` 由 P2-d 的 profile 构建产出；P2-a 可用预构建镜像。

### 3.2 运行时契约：`env.yaml`

```yaml
apiVersion: sysemble/env/v1
name: dev                       # ^[a-z][a-z0-9-]{0,31}$
spec: buildspec.yaml            # 相对 env.yaml；镜像契约来源
runtime: vm                     # vm（macOS）；container/local 后置
image: null                     # 可选覆盖 dev.image（调试/预构建镜像）
repo:
  path: .                       # 相对 env.yaml
  mount: /work
  access: rw                    # rw|ro
resources: {cpus: 4, memory_mb: 8192, disk_gb: 20}
ssh:
  user: dev
  key: ~/.ssh/id_ed25519        # 可省略：按环境生成
ports:
  - {host: 3000, guest: 3000}   # 宿主直接访问 guest IP:3000
idle_timeout_minutes: 120
evidence:
  enabled: true
  out: evidence
```

- `env.yaml` **不重复**镜像内容；必须通过 `spec` 引用 buildspec（或显式 `image`）。
- 校验：`name` 正则；`runtime=vm`；user≠root；repo path 存在；access 枚举；资源范围（cpus 1–8、mem 2048–16384、disk 8–64）；ports 1–65535 去重；`spec` 相对路径存在且可解析；`dev` 或 `image` 至少一个。
- 默认查找：`--env <path>`，否则当前目录 `env.yaml`；`spec` 相对 `env.yaml` 目录解析。

### 3.3 CLI

```
sysemble env up      --env <env.yaml> [--json] [--timeout 300]
sysemble env status  [--name <env>] [--json]
sysemble env down    [--name <env>] [--json]
sysemble env exec    [--name <env>] [--timeout 120] [--max-bytes 1048576] -- <argv...>
sysemble env ports   [--name <env>] [--json]
sysemble env reset   [--name <env>] [--yes] [--json]      # P2-e
sysemble env evidence --name <env> --out <dir> [--json]   # P2-g
```

退出码：0 成功；1 spec/env 错误；2 用法；3 环境未运行；4 超时；5 SSH/远端非零（`exec` 用 JSON 的 exit_code，不把远端非零当 CLI 错误）。

### 3.4 JSON（`sysemble/env/v1`）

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
  "env_file": "/abs/env.yaml",
  "repo": {"host": "/abs", "guest": "/work", "access": "rw", "host_uid": 501, "host_gid": 20},
  "image": "sysemble-dev:0.3.0",
  "ssh": {"host": "192.168.64.5", "port": 22, "user": "dev",
          "key": "/Users/…/envs/dev/ssh/id_ed25519",
          "known_hosts": "/Users/…/envs/dev/known_hosts",
          "command": "ssh -i … -p 22 dev@192.168.64.5"},
  "ports": [{"host": 3000, "guest": 3000, "url": "http://192.168.64.5:3000"}],
  "started_at": "2026-11-30T…Z",
  "state_dir": "/Users/…/Library/Application Support/Sysemble/envs/dev"
}
```

`env exec --json`：

```json
{"apiVersion":"sysemble/env/v1","env":"dev","argv":["rustc","--version"],
 "exit_code":0,"stdout":"rustc 1.100.0\n","stderr":"","duration_ms":42,
 "truncated":false}
```

限制：stdout/stderr 各 1 MiB 默认上限；超时 SIGTERM/SIGKILL；不合并流；远端非零原样返回。

### 3.5 状态目录

```text
~/Library/Application Support/Sysemble/envs/<name>/
  env.json              # EnvRecord，原子写
  vm-disk.img           # 从基础镜像 clone 的开发盘（12 GiB 稀疏）
  ssh/id_ed25519{,.pub}
  known_hosts
  control/              # 传给 guest，rw（/run/sysemble）
    authorized_keys
    uid_gid             # "<uid>:<gid>:<user>"
    ip.txt              # guest 写：guest 的 IPv4
    ready               # guest 写
    bootstrap.log
  logs/serial.log
  logs/helper.log
```

基础镜像来自 `~/Library/Application Support/Sysemble/engine-vm/<vm-version>/`（安装器管理），只读；每个 env clone 一份。

### 3.6 helper `serve`（engine/vm/macos）

```
sysemble-vm serve --image-dir <dir> --repo <dir> --control-dir <dir>
                  --state-dir <dir> --name <env>
                  [--cpus 4] [--memory-mb 8192]
                  [--ready-timeout 180] [--json]
```

- 长驻前台；SIGTERM → 停 VM、原子写 `state.json`，exit 0。
- VM 配置：repo rw `/work`、control rw `/run/sysemble`（一次性 bootstrap）、rosetta（可选）、NAT、serial log；**不配置 vsock/端口代理**。
- 就绪：`control/ready` 与 `control/ip.txt` 出现；helper 把 guest IP 写入 `state.json`，供 EnvManager 拼 SSH 命令。
- `state.json`：`{state, pid, boot_id, guest_ip, ssh_port, serial_log, started_at, ready}`，原子写。
- helper 不做 SSH 客户端；由 `sysemble-env` 的 `SshExecBackend` 执行。

### 3.7 guest 一次性 bootstrap（无常驻 agent）

镜像 v3 增加：
- `sysemble-bootstrap.service`（`Type=oneshot`，`RemainAfterExit=yes`）：
  1. `RequiresMountsFor=/work /run/sysemble`；
  2. 读 `/run/sysemble/uid_gid`，创建/调整 `dev` 用户（同宿主数值 uid/gid），`chown` home；
  3. 安装 `/run/sysemble/authorized_keys` 到 `~dev/.ssh/authorized_keys`（0600）；
  4. 写 `/etc/ssh/sshd_config.d/sysemble.conf`（`AllowUsers dev`、`PasswordAuthentication no`、`PermitRootLogin no`），启动 `sshd`；
  5. `ip -4 -o addr show scope global` 写 `/run/sysemble/ip.txt`；
  6. 写 `ready`，退出。
- 没有 `sysemble-agent`、没有 vsock、没有常驻 bridge 进程。
- 失败时写 `bootstrap.log` 并让 helper 超时报错；不要静默。

### 3.8 `ExecBackend` 接口（Rust，crates/sysemble-env）

```rust
pub trait ExecBackend: Send + Sync {
    fn exec(&self, req: ExecRequest) -> Result<ExecResult, EnvError>;
    fn health(&self) -> Result<Health, EnvError>;
}

pub struct ExecRequest {
    pub argv: Vec<String>,      // 第一版只支持 argv，不暴露 shell 字符串
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
    pub max_bytes: usize,
    pub stdin: Option<Vec<u8>>,
}

pub struct ExecResult {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub duration: Duration,
    pub truncated: bool,
}
```

- 第一版实现：`SshExecBackend`（`ssh` 子进程；argv 经安全 quoting，或通过 stdin 传脚本；不拼接用户字符串）。
- 预留：`VsockExecBackend`，只有硬需求才实现，范围锁死为 **argv exec + health + port-proxy**；不做文件管理/shell/token/审计；默认非 root。
- `health`：TCP 22 banner + 可选 `true`；超时/失败可读。
- 不在 P2-a 做端口代理；`env ports` 直接返回 guest IP:port（P2-c）。

## 4. 切片

| 切片 | 内容 | 边界 | 验收 |
|---|---|---|---|
| **P2-a0** | ~~vsock spike~~ → **VZ NAT 直连 spike** | `engine/vm/spikes/**` | 已完成：guest 192.168.64.5，host ping 0% 丢包、nc 直连 9999 成功 |
| **P2-a1** | dev 镜像 v3（sshd + bootstrap oneshot + dev 用户）+ 构建测试 | `engine/vm/image/**`、`engine/vm/guest/**` | 镜像构建、静态测试、chroot 冒烟；无 agent |
| **P2-a2** | helper `serve` + `crates/sysemble-env` + CLI `env up/down/status` + buildspec `dev` + `env.yaml` schema | `engine/vm/macos/**`、`crates/sysemble-env/**`、`crates/sysemble-cli/**`、`crates/sysemble-core/**`、`spec/**` | 本机 5 分钟 spec→SSH；status JSON；down 干净 |
| P2-b | `env exec`（`SshExecBackend`、argv、超时/截断） | `crates/sysemble-env/**`、`crates/sysemble-cli/**` | `cargo test` 远端 exit/stdout/stderr |
| P2-c | 端口 + 能力清单（工具链版本、sshd、guest IP） | `crates/sysemble-env/**`、`engine/vm/macos/**` | 宿主访问 guest:3000 |
| P2-d | dev profiles（rust/python-ml/cpp-graphics/kernel-bsp/embedded）+ 版本断言 | `engine/vm/image/**`、`spec/**`、`crates/sysemble-env/**` | 每 profile 版本正确、可编译最小例 |
| P2-e | `env reset`（停 VM、删 clone、重 clone、冷启动） | `crates/sysemble-env/**`、`engine/vm/macos/**` | 改坏后 reset 恢复；repo 不受影响 |
| P2-f | 本地 MCP（env/exec/verify，三态权限） | 新 `crates/sysemble-mcp/**`（后定） | harness create/exec/reset |
| P2-g | `env evidence`（JSON：spec/env digest、镜像 digest、工具链、命令、端口、断言、SBOM/CVE 位） | `crates/sysemble-env/**`、`tools/**` | 可归档 JSON |
| P2-h（仅硬需求） | vsock backend（可选） | `engine/vm/**`、`crates/sysemble-env/**` | argv exec/health/port-proxy；无 shell/审计/文件管理；默认非 root |

**P2-a 不再需要 vsock spike**；NAT 直连已在 2026-11-30 实测。

## 5. 噪声过滤（先工具配置，FUSE 最后）

VZ virtiofs 不能按路径排除 `.git/target/node_modules`，P2 第一版接受“整仓挂载”，用配置挡噪声：

- Rust：`CARGO_TARGET_DIR=/work/.sysemble/target`？不行，会写 repo；用 `/out/target`（guest 本地盘）或 `$HOME/.cache/target`；`CARGO_INCREMENTAL=0`（测量后决定）。
- Rust analyzer/clippy：工作区配置指向 `/out`；不索引 `.git`。
- Node：`NODE_PATH`/`pnpm` store 在 guest；watcher（chokidar/vite）显式 ignore `node_modules`；`NODE_OPTIONS=--no-warnings` 不影响。
- 搜索：`rg --glob '!node_modules' --glob '!.git' --glob '!target'`；不修改仓库 `.gitignore`。
- 测量：记录首次 `cargo build`/`cargo test` 的 wall、virtiofs IO、watch 事件数；只有噪声/性能不可接受时才评估 FUSE（P2 之后）。
- 文档必须写清：**排除语义是工具配置，不是挂载隔离**。

## 6. 验收与测试

### P2-a

- 本机：`sysemble env up --env env.yaml --json` ≤ 300 s；输出 `ssh.command` 可直接登录；`pwd=/work`、`rustc --version`、`whoami=dev`；宿主 `touch` 文件在 guest 可见且属主为宿主 uid。
- 宿主直连 guest IP；`env ports` 返回的 `url` 可访问（P2-c）。
- guest 内 `pgrep -fl sysemble-agent` 为空；只有 sshd/systemd。
- `env status --json` 字段完整；`env down` 后进程/VM 消失、磁盘保留。
- 回归：根 61、桌面 93、builder 131/312/201、tools 40/15/20、acceptance 17/17；CI 11 job。

## 7. 兼容与不改动

- `builders/**` 冻结；构建仍可 `env exec -- bash builders/debian/build.sh ...`。
- 桌面 `BuildManager` 暂不改；P2-a 只新增 `sysemble-env` 与 CLI；后续委托时保持 `start_build/get_build/...` IPC 不变。
- Tauri crate 独立 workspace；新 crate 进根 workspace。
- Windows/WSL2、Linux 容器后端、GUI env 面板不在 P2-a。

## 8. 风险

1. **guest IP 变化**：每次启动从 `control/ip.txt` 读取；SSH known_hosts 按环境隔离；IP 冲突/无网络时错误可读。
2. **UID/GID 映射**：guest 用户必须用宿主数值 uid/gid；冲突时 `-o`/调整；文件属主错误会污染 repo。
3. **repo rw 安全**：guest 可写宿主仓库；exec 默认非 root；文档/确认提示明确。
4. **无 vsock 的硬限制**：网络坏/气隙首启/逐命令审计场景下 SSH 不可用；这是**已接受**的第一版限制；只有硬需求才加 P2-h。
5. **噪声**：`.git/target/node_modules` 仍可见；先工具配置，FUSE 后置。
6. **SSH 依赖**：sshd 版本、key 权限、host key 校验；需固定测试。
7. **长驻 VM 资源**：8 GiB/4 vCPU；idle timeout；多 env 上限。
8. **无 snapshot**：reset 只能删盘重建；P2-e 验证 clone 耗时。
9. **CI 无法跑 VZ**：真实链路仅本机/用户 Mac；CI 只编译/单测/静态。
10. **spec/schema 兼容**：`dev` 可选；旧示例/测试不破坏。

## 9. 非目标（P2）

- IDE/LSP/补全/聊天/文件管理器；
- Windows app 模式、GPU/USB 直通、原生快照；
- 通用云沙箱/多租户；
- Yocto/Buildroot 替代；
- 认证/HIL/EMC/出口/密级工具化；
- vsock/常驻 agent（仅 P2-h 硬需求）；
- FUSE 路径过滤（测量后再说）；
- GUI env 面板（先 CLI）。

## 10. 第一切片派工（下一轮）

1. **P2-a0** 已完成（NAT 直连实测）。
2. **P2-a1**：dev 镜像 v3 + bootstrap oneshot + sshd（`engine/vm/image/**`、`engine/vm/guest/**`）。
3. **P2-a2**：helper `serve` + `crates/sysemble-env` + CLI + `buildspec.dev`/`env.yaml`（`engine/vm/macos/**`、`crates/sysemble-env/**`、`crates/sysemble-cli/**`、`crates/sysemble-core/**`、`spec/**`）。
4. 本地 E2E：5 分钟 spec→SSH；独立验收写 `docs/acceptance/P2-a.md`；commit/push/CI。

> 本文件与 ADR 0003 是 P2 的起点；**未写实现代码**。
