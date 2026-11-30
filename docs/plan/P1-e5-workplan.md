# P1-e5 工作分解：L2 engine-in-VM 持久化 + 一体化打包

> E6a/E6b spike 已证明 Rosetta + podman + 现有 amd64 引擎镜像可在 arm64 VZ guest 内真实构建 x86_64 qcow2。本阶段把它做成产品路径，并把“所有环境与内容”装进一个 `.app`。
>
> **签名策略（2026-11-30 确认）**：当前没有 Apple Developer ID。默认 **ad-hoc 签名、不公证**，产物本机可运行；签名身份参数化为 `SYSEMBLE_CODESIGN_IDENTITY`（默认 `-`），未来有证书再启用 Developer ID + notarization。分发给他人仍会被 Gatekeeper 拦截，文档必须写明。

- 日期：2026-11-30
- 基线：`8c13d59`
- 关联：ADR 0002、P1-e6a/e6b workplan

## 1. 架构

```
Sysemble.app (ad-hoc 或 Developer ID)
  Contents/MacOS/sysemble
  Contents/Helpers/sysemble-vm               # VZ helper
  Contents/Resources/engine-vm/
    sysemble-vm.json                         # image v2 manifest
    disk.img.zst                             # 12 GiB 稀疏盘压缩
    vmlinuz / initrd.img
    engine-image.tar                         # 114 MiB OCI archive
  ↓ 首启安装（稀疏解压 + sha256）
~/Library/Application Support/Sysemble/engine-vm/<version>/
  disk.img  vmlinuz  initrd.img  engine-image.tar  installed.json
  ↓ 每次执行构建
VZ VM: 12 GiB disk, virtiofs repo/out/rosetta/engine
  guest agent → binfmt(POCF) + podman load + podman run amd64 engine image
  → build.sh --execute → x86_64 artifact.json + disk.qcow2 → /export
```

## 2. 冻结接口

### 2.1 VM 镜像 v2（`engine/vm/image/build/`）

- `version` = `0.2.0`；disk **12 GiB** 稀疏；guest 预装 `podman`、`binfmt-support`、`file`。
- manifest 增加：
  ```json
  "guest": { "agent_unit": "...", "minimal_build": "engine/vm/guest/minimal-build.sh",
             "engine_build": "engine/vm/guest/engine-build.sh", "build_mode": "engine-in-vm" },
  "engine": { "image": "sysemble-engine:0.1.0", "archive": "engine-image.tar" }
  ```
- **不在镜像内预装引擎镜像**（避免构建期依赖 amd64 Docker）；`engine-image.tar` 作为独立 bundle 资源，helper 以只读 share 挂给 guest。
- guest agent：挂 `/work`、`/export`；若存在 `rosetta` share，则挂 `/mnt/rosetta` 并用 `update-binfmts` 注册（POCF），失败则记录但 ready 继续（minimal arm64 路径不受影响）。

### 2.2 helper

- `run --engine-image <tar>`：把 tar 所在目录以只读 virtiofs tag `sysemble-engine` 挂到 `/engine`；guest 路径 `/engine/<basename>`。
- `--rosetta`（已有）、`--job`（已有）组合使用。
- `probe --json` 增加 `build_mode`（从 manifest 读）。
- 默认 job 行为不变（E4 兼容）；engine-in-VM 由桌面显式传 `--job`。

### 2.3 桌面 VM 构建（engine-in-VM）

- `vm-job.sh`（桌面写入 out，冻结内容）：
  ```bash
  bash /work/engine/vm/guest/engine-build.sh \
    --plan /export/plan.json --out /out --export /export \
    --engine-image /engine/<basename>
  ```
- helper argv 增加 `--rosetta --engine-image <tar> --job vm-job.sh`（仅当 manifest `build_mode=engine-in-vm`）。
- 引擎镜像 tar 发现顺序：`SYSEMBLE_ENGINE_IMAGE_TAR` → `<repo>/engine/image/build/engine-image.tar` → `~/Library/Application Support/Sysemble/engine-vm/<version>/engine-image.tar`；缺失则 VM 不可用（回落容器），reason 指向导出/安装步骤。
- `engine_info`：vm reason 加 `engine-in-vm`；`image` 用 `sysemble-vm:0.2.0`。

### 2.4 guest `engine-build.sh`

1. 校验 `/mnt/rosetta` 与 `/proc/sys/fs/binfmt_misc/rosetta`（enabled）；否则失败并提示。
2. `podman image exists sysemble-engine:0.1.0 || podman load -i <archive>`。
3. `podman run --rm --privileged --network host --platform linux/amd64 -v /work:/work:ro -v /export:/export <image> bash /work/engine/runtime/container-entry.sh --plan /export/plan.json --out /out --export /export --mode execute`。
4. 断言 `artifact.json.arch=x86_64`；清理容器与 netavark helper；打印 `VM-ENGINE-BUILD: complete`。

### 2.5 封装 bundle

- `engine/image/export-image.sh`：`docker save` 引擎镜像到 `engine-image.tar` + sha256/JSON。
- `engine/vm/bundle/build-bundle.sh`：读 image v2 → zstd 压缩 disk → 复制 kernel/initrd/engine tar → `bundle/bundle.json`（版本、各文件 sha256/size、`min_app_version`）→ `--verify`。
- app 资源布局见 ADR 0002 §3；`Contents/Helpers/sysemble-vm`。
- 首启安装：Rust `zstd` 流式 + 稀疏 seek + 末尾 `set_len` + 整目录 `.tmp → rename`；安装目录含 4 个镜像文件 + `engine-image.tar` + `installed.json`。
- 打包脚本：`engine/vm/bundle/package-macos.sh` 构建 `.app`（不依赖 tauri-cli：手动 `Contents/{MacOS,Helpers,Resources}` + Info.plist），ad-hoc 签名 helper/app；`SYSEMBLE_CODESIGN_IDENTITY` 可切 Developer ID；`--verify` 检查 codesign/entitlement/布局。

## 3. 切片

| 切片 | 内容 | 边界 | 状态 |
|---|---|---|---|
| **E5a** VM v2 + guest | 12G、podman、binfmt、rosetta、engine-build、build-image/tests、helper `--engine-image`、`probe build_mode` | `engine/vm/image/**`、`engine/vm/guest/**`、`engine/vm/macos/**`、`engine/image/export-image.sh` | 已交付（镜像 12 GiB/710 MiB allocated；helper 59 测试；E2E x86_64 rc=0） |
| **E5b** 桌面 x86_64 | manifest 读取、tar 发现、job 写入、argv、UI、单测、真实 E2E | `apps/desktop/**` | 已交付（78 测试；E2E x86_64 272.7s rc=0） |
| **E5c** bundle + 首启安装 | bundle 脚本、Rust 安装器、Tauri 资源、测试 | `engine/vm/bundle/**`、`apps/desktop/**` | 已交付（bundle 419.6 MiB；安装 27.7 s；93 测试） |
| **E5d** `.app` 打包 | 手动 bundle、ad-hoc 签名、Gatekeeper 文档、验证脚本 | `engine/vm/bundle/**`、`scripts/**` | 已交付（431.9 MiB，ad-hoc，codesign 通过，启动 smoke 通过） |
| **E5e** 验收 | 无 Docker/无仓库的干净 Mac 流程（本机模拟）、产物哈希、CI | `docs/acceptance/**` | 已交付（P1–P8 PASS；GUI 点击 BLOCKED，见报告） |

## 4. 验收

| # | 检查 | 通过条件 |
|---|---|---|
| P1 | v2 镜像 | 12G 稀疏、podman/binfmt 存在、manifest v0.2.0 + build_mode、CI vm-image 绿 |
| P2 | helper | `--engine-image` 挂载 `/engine`；probe `build_mode`；46+ 测试全过；默认 job 不变 |
| P3 | 桌面 x86_64 E2E | BuildManager → VM → podman → `artifact.json arch=x86_64`、qcow2 sha 一致、无残留 |
| P4 | bundle | zstd/sha/清单可复现；`bundle.json` 校验通过 |
| P5 | 首启安装 | 从 bundle 安装到临时目录：稀疏（实际 ≪ 逻辑）、sha 一致、中断可重试、磁盘预检 10 GiB |
| P6 | `.app` | 手工组装后 `codesign --verify --deep --strict`、helper entitlement、`sysemble-vm probe` 从 app 内可运行 |
| P7 | 回归 | 根 61、桌面现有测试、acceptance 17/17、11 CI jobs |
| P8 | 验收报告 | `docs/acceptance/P1-e5.md`，明确 ad-hoc/未公证限制 |

## 5. 风险

1. 12 GiB 盘 + podman 使压缩包增大（待 v2 实测；预计 400–600 MiB）。
2. 无 Developer ID：`.app` 本机可运行，跨机器分发被 Gatekeeper 拦截；文档与验收必须如实写明。
3. 首次启动安装 12 GiB 稀疏解压（实际 ~0.8–1 GiB）耗时/中断恢复需实测。
4. 后台运行 wall time 波动（E6b 435 s）；打包后加 `ProcessInfo.beginActivity`/power assertion 再测。
5. Tauri 资源/签名手工脚本需在本机 `open` 验证；CI 无 macOS GUI 自动化。

## 6. 非目标

- Developer ID/notarization 实现（仅参数化）。
- Windows/WSL2、Intel、x86_64 ISO 的 L2 boot-check（后续）。
- 应用商店分发。
