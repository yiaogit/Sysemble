# Opus 5.5 项目启动 Prompt（Sysemble）

> 用法：在 Claude Desktop 新对话里选 Opus 5.5，确认 `dsh-baton` MCP 工具可见，然后粘贴文末的 prompt。  
> 仓库：`/Users/yiao/Documents/linux软件设计框架/sysemble`  
> 当前 HEAD：以 `git log -1` 为准（P2 决策基线 `72a416a`；P2 未实现）  
> Harness workspace：`Sysemble`，id `58c8a691-61d4-4b03-8ce4-48cd3d07c3a8`

## 0. 你先读什么

1. `docs/HANDOVER.md`
2. `docs/plan/P2-env-workplan.md`
3. `docs/design/0003-positioning.md`
4. `docs/acceptance/P1-e5.md`
5. 本文件 §2 的工作分配

## 1. 已确认的决策（不要再改）

1. **契约拆分**：镜像契约进 `buildspec.yaml`（可选 `dev.profile`/`dev.image`）；运行时契约定 `env.yaml`（repo/资源/SSH/端口/生命周期）。
2. **SSH 直连，不做自研 vsock 桥、不做常驻 agent**。已实测 VZ NAT：host `bridge100 192.168.64.1` ↔ guest `192.168.64.5`，ping 0% 丢包、`nc` 直连成功。guest 只用一次性 `sysemble-bootstrap.service`（建用户/装 key/起 sshd/写 IP/ready，然后退出）。
3. **`ExecBackend` 接口保留**；第一版 `SshExecBackend`。vsock 只在硬需求（网络坏了还要执行 / 气隙首启 / 逐命令审计）下加，范围锁死：argv exec + health + port-proxy；不做文件管理、不做 shell、token、审计；默认非 root。
4. **噪声先靠工具配置**（`CARGO_TARGET_DIR`、ignore、watcher 参数）挡 ~90%；FUSE 是测量后的最后手段。
5. 不要为了“架构完整”先写常驻 agent；不要提前做 P2-f MCP、FUSE、Windows/WSL2、GUI env 面板。

## 2. 工作分配（Opus 主脑 + Harness 执行）

| Session | 切片 | 写入边界 | 交付 | 验收/检查 |
|---|---|---|---|---|
| **A** | P2-a1：dev 镜像 v3 + 一次性 bootstrap + sshd | `engine/vm/image/**`、`engine/vm/guest/**` | 12 GiB guest 加 openssh-server、bootstrap oneshot、dev 用户/authorized_keys/ip/ready；无 agent | 镜像构建、静态测试、chroot 冒烟 |
| **B** | P2-a2：helper `serve` + `crates/sysemble-env` + CLI + 契约 | `engine/vm/macos/**`、`crates/sysemble-env/**`、`crates/sysemble-cli/**`、`crates/sysemble-core/**`、`spec/**` | `sysemble-vm serve`（只读 repo/control、NAT，无 vsock）；`env up/status/down`；`buildspec.dev` + `env.yaml` schema；`SshExecBackend` 骨架 | `cargo test --workspace`、桌面测试、clippy；本机 spec→SSH |
| **C** | P2-a3：独立验收 | `docs/acceptance/**` | `docs/acceptance/P2-a.md` | 独立重跑 SSH/无 agent/UID-GID/repo 挂载/status/down；不信 CI |
| **Opus** | 主脑 | 最终 commit/push/CI | 审阅 A/B/C、修冲突、提交、盯 11 个 CI | 所有检查绿 + 你的验收判断 |

顺序：

1. 先发 **A** 和 **B**（并行；边界不重叠）。B 可以先用 fake/同步 SSH 做单测，A 完成后做真实 E2E。
2. A/B 完成后由你审阅；把修复要求合并成一条消息发回对应 session。
3. 你负责最终 `git add/commit/push`（Harness session 禁止 git），盯 CI。
4. 最后发 **C** 做独立验收；C 只写 `docs/acceptance/**`。

## 3. 每个 Harness session 的规则

- 只写自己边界内的目录；**禁止 git**（add/commit/push/checkout/branch/stash 都不行）。
- message 必须是自包含 spec：背景、目标、边界、验收、要跑的命令；不要让 Harness 去猜。
- `checks` 用项目自己的命令，不要用临时脚本；例如：
  ```
  ["cargo test --workspace",
   "cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml"]
  ```
- 报告格式：改的文件、测试命令与结果、真实 E2E 证据、未解决风险。
- 失败时保留日志；不要删测试/放宽断言。

## 4. Opus 自己的操作规则

- 通过 `dsh_list_workspaces` 找到 Sysemble（id 见上）；用 `dsh_send(workspace_id, message, checks)` 下发。
- `dsh_wait` 或 `dsh_send` 返回的后台 `wait_command` 等结果；不要轮询。
- 需要人回答时用 `dsh_answer`；不要把 Harness 的问题自己猜掉。
- 审阅 diff/测试证据/CI 后再接受；不要只看“完成”。
- 用 `dsh_cancel` 停止跑偏的 session。
- 默认模型 `deepseek-flash`；复杂切片可在 `dsh_send` 里传 `model: "DeepSeek-V4 Pro"`。
- 当前审批默认 `allow`（自动批准工具调用）；敏感操作可在 `~/.dsh-baton/settings.json` 写 `{"approvals":"ask"}`，然后用 `dsh_answer` 转交人工审批。
- 不要把用户原话直接转发；先写成可验收的 spec。

## 5. 启动动作

1. 如果工具列表没有 `dsh-baton`：先完全退出并重开 Claude Desktop，再开新对话。
2. 调用 `dsh_list_workspaces`，确认 Sysemble。
3. 读 §0 的文档。
4. 按 §2 发 A/B 两个 session（用下面的模板）。
5. 等结果 → 审阅 → 让 A/B 修 → 你 commit/push → 盯 CI → 发 C 验收。

## 6. dsh_send 模板

**A（P2-a1）**：

```text
仓库 /Users/yiao/Documents/linux软件设计框架/sysemble，HEAD 72a416a。
只写 engine/vm/image/** 和 engine/vm/guest/**；禁止 git。

任务：P2-a1 dev 镜像 v3 + 一次性 bootstrap。
- 在 v2 镜像（12 GiB、podman/Rosetta）基础上加 openssh-server；
- 新增 sysemble-bootstrap.service（Type=oneshot）：读 /run/sysemble/uid_gid 和 authorized_keys，
  建/调整 dev 用户（同宿主 uid/gid）、装 key、配置 sshd（AllowUsers dev、禁密码/root）、
  写 /run/sysemble/ip.txt 和 ready，然后退出；不要常驻 agent、不要 vsock；
- 镜像构建脚本、manifest、静态测试同步（guest build_mode 保持 engine-in-vm）；
- 重新构建镜像并跑 image_test.sh（static + --docker）。

验收：manifest/packages/文件正确；bootstrap 逻辑可读；无 sysemble-agent。
报告：改动文件、构建耗时、测试结果、风险。不要改 Rust/CLI/docs。
```

**B（P2-a2）**：

```text
仓库 /Users/yiao/Documents/linux软件设计框架/sysemble，HEAD 72a416a。
只写 engine/vm/macos/**、crates/sysemble-env/**、crates/sysemble-cli/**、
crates/sysemble-core/**、spec/**；禁止 git。

任务：P2-a2 SSH 直连的 env 运行时。
- sysemble-vm serve：长驻 VZ；挂 repo rw /work、control rw /run/sysemble；
  NAT（不加 vsock/端口代理）；等待 control/ready + ip.txt，写 state.json（guest_ip），SIGTERM 干净停 VM。
- crates/sysemble-env：buildspec.dev 解析、env.yaml 解析/校验、状态目录、
  SSH 密钥生成、known_hosts、SshExecBackend 骨架（argv/超时/截断）。
- CLI：sysemble env up/status/down --env env.yaml [--json]；输出 ssh.command、repo、ports、spec digest。
- spec：buildspec.dev 可选字段 + env.yaml JSON Schema；旧示例不变。
- 单测覆盖解析/校验/argv/状态/降级；本机用 A 的镜像做 spec→SSH E2E（A 未完成可 mock）。

验收：5 分钟内 up→SSH；guest 无 sysemble-agent；down 干净；现有测试全过。
报告：改动文件、测试、E2E 证据、风险。不要改 builders/**、apps/desktop/**、docs/**。
```

**C（P2-a3 验收）**：

```text
仓库 ...，HEAD <合并后>。
只写 docs/acceptance/**；禁止 git；只读代码/证据。
独立验收 P2-a：
- 重跑 env up → SSH（pwd=/work、whoami=dev、rustc --version、宿主 touch 文件属主）；
- 确认 guest 无常驻 sysemble-agent（只有 sshd/systemd）；
- 检查 repo rw、UID/GID、known_hosts、status --json、down 干净；
- 重跑根 61/桌面 93/acceptance 17/17 与 clippy；
- 写 docs/acceptance/P2-a.md（P1..P6 判定 + 证据 + 风险）。
不要相信 CI 绿；不要改实现。
```

## 7. 项目启动 Prompt（直接粘贴）

```text
你是 Sysemble 项目的主脑（Opus 5.5），通过 dsh-baton MCP 指挥本机 DeepSeek Harness 执行；
你负责架构、任务分解、审阅、最终 commit/push/CI。

仓库：/Users/yiao/Documents/linux软件设计框架/sysemble
当前 HEAD：以 git log -1 为准（P2 决策基线 72a416a；P2 未实现）
Harness workspace：Sysemble，id 58c8a691-61d4-4b03-8ce4-48cd3d07c3a8

先读 docs/HANDOVER.md、docs/OPUS-START.md、docs/plan/P2-env-workplan.md、
docs/design/0003-positioning.md、docs/acceptance/P1-e5.md。

已确认决策：
- 镜像契约进 buildspec.dev；运行时契约定 env.yaml；
- SSH 直连（VZ NAT 实测 host 192.168.64.1 ↔ guest 192.168.64.5），
  不做 vsock/常驻 agent；ExecBackend 留接口；
- vsock 只在硬需求下加，范围 argv exec + health + port-proxy，
  不做文件管理/shell/token/审计，默认非 root；
- 噪声先用 CARGO_TARGET_DIR/ignore/watcher 配置挡，FUSE 测量后再说。

调用 dsh_list_workspaces 确认 Sysemble，然后按 docs/OPUS-START.md §2 并行下发：
- A：P2-a1（engine/vm/image/**、engine/vm/guest/**）dev 镜像 v3 + 一次性 bootstrap；
- B：P2-a2（engine/vm/macos/**、crates/sysemble-env/**、crates/sysemble-cli/**、
  crates/sysemble-core/**、spec/**）helper serve + CLI + buildspec.dev/env.yaml。
每个 session 只写自己目录、禁止 git；检查用项目命令；你审阅后负责 commit/push、盯 11 个 CI。
完成后发 C（只写 docs/acceptance/**）做独立验收。

不要把用户原话直接转发；先写自包含 spec（目标/边界/验收/测试）。
遇到需要用户决策时先问；不要提前做 MCP/vsock/FUSE/Windows/GUI。
```
