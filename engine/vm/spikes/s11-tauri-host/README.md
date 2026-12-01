# S11：Tauri v2 常驻菜单栏宿主（验证）

这是验证项 S11 的独立 spike，不是产品代码。它把设计 0005 §3.1/§4.1–§4.2 的
生命周期做成一个最小可运行的东西：

- `src/main.rs`：Tauri v2 应用。启动时先绑定 Unix 套接字，再起 Tauri；托盘菜单
  有“显示窗口 / 退出”；最后一个窗口关闭后进程继续活着；`--background` 不建窗口。
- `core/`：与界面无关的接口服务（Unix 套接字、一行 JSON、`getpeereid`、单实例
  probe、`busy` 阻止退出）。Tauri 应用和无窗口测试宿主共用这一份代码。
- `headless/`：不链接 Tauri/任何图形框架的测试宿主。
- `client/s11-client.sh`：最小客户端，`--launch` 在连不上时用 `open` 拉起 App。
- `bundle/package-spike.sh`：手工拼 `.app`（`Info.plist` + 可执行文件 + ad-hoc
  签名），不依赖 tauri-cli，做法参照 `engine/vm/bundle/package-macos.sh`。
- `exp/`：实验脚本与只读测量工具（`proc_pidinfo` 读 RSS，`lsappinfo` 查
  ApplicationType）。

构建目录与 cargo home 全部在 `/tmp/sysemble-spike-s11/`，仓库里不留 `target/`。
`Cargo.toml` 有空的 `[workspace]`，`core/` 和 `headless/` 各自也是独立的
workspace root（用 `exclude` 排除，避免嵌套 workspace 冲突）。

## 构建与运行

```bash
export CARGO_HOME=/tmp/sysemble-spike-s11/cargo
export RUSTUP_HOME=/tmp/sysemble-spike-s11/rustup
export CARGO_TARGET_DIR=/tmp/sysemble-spike-s11/target
export PATH="$CARGO_HOME/bin:$PATH"

cd engine/vm/spikes/s11-tauri-host
cargo build --release
bash bundle/package-spike.sh                 # -> /tmp/sysemble-spike-s11/S11Spike.app

client/s11-client.sh ping
client/s11-client.sh --launch state          # open -g -a ... --args --background
client/s11-client.sh --exec state            # 直接 exec 二进制（备选启动方式）

# 无窗口测试宿主
cd headless && cargo build
/tmp/sysemble-spike-s11/target/debug/s11-headless
```

已实现的接口方法：`ping`、`state`、`window.show`、`window.close`、`policy.set`、
`busy.set`、`quit`、`sleep`、`app.terminate`（实验用：调用 `[NSApp terminate:]`）、
`diag.open`（实验用：从 App 进程里跑 `open`，绕开 shell 沙箱）。

套接字：`/tmp/sysemble-spike-s11/run/api.sock`（目录 0700，套接字 0600，可用
`S11_RUN_DIR` 覆盖）。Tauri 版本与 `apps/desktop` 一致（2.12.7）。

实验结束后工具链、`target/` 和打出来的 `.app` 已按约定从 `/tmp/sysemble-spike-s11/`
清理（只留下日志）；重跑时按上面的变量重新安装工具链并构建即可。

完整结果见
[`docs/experiments/2026-12-01-s11-tauri-runtime-host.md`](../../../../docs/experiments/2026-12-01-s11-tauri-runtime-host.md)。
