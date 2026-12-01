# ADR 0003：Sysemble 定位——面向 AI 的 Linux 开发环境供给与验证平台

> **历史记录（2026-12-01）：** 本文的定位一节已被 [`0004-architecture-baseline.md`](0004-architecture-baseline.md) 取代；§4.7 的措辞规则仍然有效。

- 状态：**提议（P2 起点）**，需产品确认后更新 README/roadmap
- 日期：2026-11-30
- 基线：`e028dd4`（P1-e5 打包完成）
- 关联：`docs/plan/P2-env-workplan.md`、ADR 0002（VM 封装）

## 1. 新定义

**Sysemble 是面向 AI 的 Linux 开发环境供给与验证平台。**

它以 spec 声明工具链与系统，按需提供**可执行、可重置、可验证**的 Linux 环境，让 harness / Agent 通过 CLI / API / MCP 调用，而不是让 AI 自己安装环境；同时它也是 **Linux 开发工具集合的平台**——C/C++、Rust、Python、内核/BSP、图形/合成器、嵌入式等以 profile 供给。

一句话：

> 用一份 spec 换一个可执行、可重置、可验证的 Linux 开发环境；工具链按 profile 供给，结果带证据。

## 2. 与旧定义的区别

| 维度 | 旧定位 | 新定位 |
|---|---|---|
| 核心对象 | 一次性构建的 Linux 镜像 | 持续可调用的开发环境 + 镜像/ISO/安装产物 |
| 生命周期 | Build 一次，退出 | `env up / exec / status / ports / reset / evidence` 长期可用 |
| 使用者 | 人操作 GUI/CLI | harness / Agent 通过 CLI/API/MCP 调用，人可复核 |
| 价值 | 镜像可复现 | 环境可复现 + 工具链目录 + 验证证据 |
| 构建 | 全部能力 | **仍是核心能力，不删不弱化**；构建成为 `env exec(build.sh)` 的一类任务 |

现有 P0/P1 的 rootfs、GRUB/UEFI、ISO、安装器、boot-check、容器/VM 引擎继续保留；新定位是**在其上增加运行时与目录层**，不是替换。

## 3. 五层能力模型

```
接口层   CLI / MCP / 本地 API：env, exec, ports, verify
验证层   工具链版本、服务、测试、镜像 digest、证据
运行时   VM/容器：挂载 repo、exec、端口、重置
镜像层   spec → dev 镜像 / 可启动镜像 / ISO
目录层   工具链 profile：cpp-graphics / kernel-bsp / rust / python-ml / embedded
```

- 接口层先 CLI（P2-a..e），MCP 后置（P2-f）。
- 验证层不是“跑一次测试”，而是产出可归档证据（P2-g）。
- 运行时优先 macOS VZ VM；Linux 容器/本地后端复用 P1 能力。
- 镜像层区分 **dev 镜像**（长期开发环境）与 **可启动镜像/ISO**（交付物）。
- 目录层是工具链 profile 的元数据 + 镜像变体，不是包管理器替代品。

## 4. 角色与边界

### 4.1 通用边界

**做：**
- 环境生命周期（up/down/status/reset）
- 工具链 profile 供给
- repo 挂载与 `exec`
- 端口转发与能力清单
- 构建、安装、ISO、boot 验证
- 证据导出（SBOM/CVE/provenance/digest/签名位）
- CLI；MCP 后置

**不做：**
- IDE / LSP / 补全 / 聊天 / 文件管理器
- 通用云沙箱、多租户 SaaS
- 模型托管 / Agent 框架
- 替代 Yocto/Buildroot 的全能嵌入式构建器
- macOS 上承诺 GPU/USB 直通或原生快照

### 4.2 军用/特殊设备角色表

> 本节定义“谁用、Sysemble 提供什么、明确不承担什么”。任何超出此表的承诺都必须先改 ADR 并通过第三方证据。

| 角色 | Sysemble 的价值 | 边界（不承担） |
|---|---|---|
| 应用开发者 | 可复现环境 + 测试 | 不替代 IDE |
| 系统集成 | 服务/用户/安全基线固化、镜像交付 | 不替代 Ansible/配置管理 |
| 图形/合成器 | 桌面镜像、GPU 驱动包、图形启动断言 | 不提供 GPU 直通、合成器调试 |
| 内核/BSP | 内核变体、DTB/firmware 打包、启动验证 | 不提供 kgdb/ftrace 工作流、HIL |
| 安全认证/评估 | SBOM/CVE/来源/签名/基线证据导出 | 不出认证结论、不签字 |
| 供应链/配置管理 | 可复现构建、基线、变更记录 | 不做采购、CCB、断供管理 |
| 硬件/实机测试 | 硬件 profile、设备代理、实机证据 | 不做环境试验、EMC、可靠性判定 |
| 现场运维/后勤 | A/B、离线更新、恢复镜像 | 不做 RMA、备件、密钥托管 |
| 法务/出口 | 来源与许可证记录 | 不做出口分类、许可 |
| 数据/密级 | 气隙构建、离线交付 | 不做密级处理、跨域 |

### 4.3 对 Sysemble 的硬要求（没做到就不能宣称“军用可用”）

1. **证据可导出**：CycloneDX SBOM、CVE 结果、构建来源（provenance）、artifact 摘要、签名，能被评估方直接读。
2. **配置基线**：每个镜像对应不可变 spec + 依赖快照 + 工具链版本。
3. **长周期可复现**：源码/包/工具链可归档，不能只依赖在线 mirror（当前 live mirror 是缺口）。
4. **离线/气隙**：本地引擎、签名离线更新、无云依赖。
5. **硬件闭环**：硬件 profile + 设备侧测试代理 + 实机证据。
6. **可信启动**：Secure Boot、dm-verity、measured boot、A/B 回滚。
7. **变更追踪**：谁改了 spec、为什么、影响哪些镜像。

### 4.4 不是 Sysemble 的责任

认证结论、审计签字、HIL 实验室、环境/EMC/可靠性试验、出口许可、密级处理、跨域、事件响应。

### 4.5 “够了”的判定标准

1. 每个角色在 Sysemble 之外有明确责任方。
2. Sysemble 输出能被评估方接受（SBOM/CVE/来源/签名/基线）。
3. 长周期可复现（归档源、工具链、离线重建）。
4. 至少一块目标板有实机证据。
5. 出口/密级有制度，不靠工具解决。

### 4.6 对路线图的影响

- **现在不要做**认证、HIL、GPU 直通、军标试验；只做接口与证据。
- P2-g（`env evidence`）优先级提高：先定 SBOM/来源/签名导出格式。
- P3 再加：归档源/工具链、A/B、Secure Boot、dm-verity、measured boot。
- 文档与 UI **不得**出现“军规/认证/已认证”等措辞，除非有第三方证据。

### 4.7 语言与声明规则

允许：
- “面向评估的证据导出”
- “可复现基线 / 气隙构建（规划）”
- “不构成认证结论”

禁止（除非第三方证书在手并逐字引用）：
- “军用级”“军规”“已认证”“符合 MIL-STD-*”
- “通过安全认证”“满足等级保护 X 级”
- 任何暗示 Sysemble 替代认证机构/审计方的表述。

## 5. 文件契约（冻结）

```
宿主 repo ──rw──► VM /work
   ▲                 │
   ├─ harness 编辑    └─ 工具链读写、构建
   └─ 任意编辑器打开
```

- **契约拆分（2026-11-30 决定）**：镜像契约进 `buildspec.yaml`（`dev.profile`/`dev.image`），运行时契约定 `env.yaml`（repo、资源、SSH、端口、生命周期）。
- repo 在宿主是**唯一真相**；Sysemble 不做文件管理/编辑。
- UID/GID 映射：guest 用户使用宿主数值 UID/GID（启动时由一次性 bootstrap 读取控制文件创建/调整），保证宿主文件归属正确。
- watch 类工具在 guest 内跑；宿主不跑文件监听。
- VZ NAT 已实测 host→guest 可直连（guest `192.168.64.x`，host `bridge100` `192.168.64.1`），因此 **SSH 直连，不需要 vsock/常驻 agent**。
- 排除 `.git`/`target`/`node_modules`：
  - 容器后端可用 bind mount 过滤；
  - VZ virtiofs 不能按路径过滤；P2 先挂整仓，用 `CARGO_TARGET_DIR`、ignore 配置、工具参数挡掉约 90% 噪声；**FUSE 是测量后的最后手段**。
- 临时改动必须回写 spec，否则不算数。

## 6. 安全与信任边界

- `exec` 等于给 AI 一个 shell：**本地 only**、默认非 root、命令超时/输出上限、destructive 命令需显式确认（MCP 三态权限）。
- 第一版 `exec` 走 SSH，`ExecBackend` 接口保留；**不做自研 vsock 桥、不做常驻 agent**。
- SSH 密钥按环境生成（ed25519），私钥仅宿主 `0600`，known_hosts 按环境隔离；guest sshd 禁密码/root 登录。
- guest 在 VZ 的 host-only `192.168.64.0/24` 网段，不暴露到局域网；端口由 guest sshd/服务监听，host 直连。
- vsock 只在“网络坏了还要执行 / 气隙首启 / 逐命令审计”的硬需求下增加，且范围锁死为 argv exec + health + port-proxy；不做文件管理/shell/token/审计，默认非 root。
- egress 策略后置；P2 先记录，不做网络隔离承诺。
- 不运行不可信 spec 的任意 hook；构建 hook 仍需显式确认。
- 证据只记录事实，不替代审计/认证。

## 7. 非目标（长期）

- IDE/LSP/补全/聊天/文件管理器
- 通用云沙箱/多租户
- 模型托管
- Yocto/Buildroot 替代
- macOS GPU/USB 直通、原生快照
- 认证/HIL/EMC/出口/密级工具化

## 8. 对现有文档/产品的影响

- README 首段与 “Why/What it does” 需改写为“环境供给”，保留构建能力章节。
- roadmap 的 P2 从 “Windows + Dev + MCP” 调整为 “Environment Supply”（Windows 顺延/并行）。
- 桌面 UI 文案从“构建工具”扩展到“环境”，但不在 P2 首切片改 GUI。
- 现有 `docs/acceptance/**` 保留；P2 验收另立。

## 9. 未决问题

1. **已决**：镜像契约进 `buildspec.yaml`（`dev` 段），运行时契约定 `env.yaml`；不再使用 `envspec.yaml`。
2. **已决**：VZ NAT 实测 host→guest 直连；第一版 SSH 直连，不做自研 vsock 桥/常驻 agent；`ExecBackend` 留接口。vsock 只在硬需求（网络坏、气隙首启、逐命令审计）下增加，范围锁死为 argv exec + health + port-proxy。
3. **已决**：噪声先用工具配置（`CARGO_TARGET_DIR`/ignore/watcher）挡；FUSE 测量后再评估。
4. Linux 宿主容器后端是否在 P2 一并实现，还是 macOS 先行？计划 macOS 先行、容器复用 P1。
5. 证据格式采用 CycloneDX + in-toto/SLSA 子集的程度；P2-g 定 schema。
6. 军用/特殊设备场景是否需要独立发行版/合规文档包；当前只做证据接口。
