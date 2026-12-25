# LX9 的脚本与原始输出

说明与结论见 [`../2026-12-25-lx9-net-fd.md`](../2026-12-25-lx9-net-fd.md)。

| 文件 | 内容 |
|---|---|
| `driver/` | 小程序：用辅助进程自己的网络代码起 QEMU；`lx9` 子命令在另一头接上运行时的转发器 |
| `common.py` | 状态目录、virtiofsd、SSH 等公用部分 |
| `lx9.py` | LX9 |
| `nets.py` | 断网与允许出网两种网络 |
| `startups.py` | 很多会话同时发起时，断开的那些是谁断的 |
| `probe1.py`、`probe2.py`、`offline.py` | 不起虚拟机，只看 passt 与 QEMU 对参数的反应 |
| `results.txt` | 全部原始输出；本机路径换成了 `<repo>` |

重跑：在 `driver/` 里执行 `cargo build --release --target-dir <别处>`，把得到的 `net-driver` 与脚本一起放进仓库的 `target/l2/net/`，先造好镜像，再执行 `python3 lx9.py` 与 `python3 nets.py`；后面可以跟要跑的那一段的名字。脚本会在自己所在的目录里写 `state/`，不要在这里直接跑。
