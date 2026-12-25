# LX0 的脚本与原始输出

说明与结论见 [`../2026-12-25-lx0-linux-host.md`](../2026-12-25-lx0-linux-host.md)。

| 文件 | 内容 |
|---|---|
| `lx.py` | 起虚拟机、QMP、SSH 的公用部分 |
| `trials.py` | 各个试验 |
| `init`、`init2` | 试验用客户机的启动脚本 |
| `connect.py`、`tcp.py` | 给 `ssh` 用的转接 |
| `results.txt` | 全部试验的原始输出；本机路径换成了 `<repo>` |

脚本会在自己所在的目录里写 `state/`（约 2 GB，稀疏文件），所以要先复制到 `target/lx0/` 再跑，不要在这里直接跑。
