# LX10 与 Debian 稳定版的脚本与原始输出

说明与结论见 [`../2026-12-25-lx10-debian-net-fd.md`](../2026-12-25-lx10-debian-net-fd.md)。

| 文件 | 内容 |
|---|---|
| `cable/` | 小程序：把运行时的转发器接在描述符 3 的另一头，再启动辅助进程 |
| `lx10.py`、`lx10.txt` | 整个辅助进程经 `--net-fd` 起真机，以及同时开两台；原始输出 |
| `debian/Containerfile`、`debian/run.sh` | Debian 13 的容器，在里面跑 `engine/vm/linux/tests/control_test.py` |
| `debian/no-userns.json` | 禁止建用户空间的 seccomp 规则 |
| `debian/full.txt`、`debian/sandbox.txt`、`debian/no-userns.txt` | 三种条件下的原始输出；本机路径换成了 `<repo>`，过长的行截断了 |

重跑：先造好镜像。`cable/` 用 `cargo build --release --target-dir <别处>` 编译，再执行

```sh
LX10_CABLE=<cable> SYSEMBLE_VM_HELPER=<sysemble-vm> SYSEMBLE_VM_IMAGE_DIR=<镜像目录> python3 lx10.py
```

容器的那部分要把 `debian/` 里的文件和一份能在 Debian 13 上运行的 `sysemble-vm` 放进仓库的 `target/l2/debian/`，用 `podman build -t localhost/sysemble-debian-trial .` 造好容器，再执行 `./run.sh full --`。
