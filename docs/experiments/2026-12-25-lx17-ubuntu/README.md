# LX17 的脚本与原始输出

说明与结论见 [`../2026-12-25-lx17-ubuntu.md`](../2026-12-25-lx17-ubuntu.md)。

| 文件 | 内容 |
|---|---|
| `boot.sh`、`user-data.in` | 用 Ubuntu 24.04 的云镜像起一台能嵌套虚拟化的机器，用完就扔；镜像要先放在 `../images/ubuntu-24.04/`，并按发布者的 `SHA256SUMS` 核对过 |
| `in.sh`、`carry.sh`、`suite.sh` | 在那台机器里执行命令；把仓库、工位镜像、程序搬进去；在里面跑 `runtime_real.sh` |
| `stock.txt` | 三个程序全用发行版自带的：工位起不来 |
| `whole.txt` | 换上 virtiofsd 1.13.0 之后不带参数的一遍，跑到 R844 时停下 |
| `peers.txt` | 放宽内存账之后的 MP、EV、BL、SB、PRB、NW 六段 |
| `baseline.txt` | 补跑的 BLW 段 |
| `last.txt` | 补跑的 R539 |
| `outside.txt` | 运行时目录在用户主目录以外，改好之后 |
| `sandbox.txt` | virtiofsd 1.13.0 放在发行版的那个位置上 |
| `apparmor.txt` | 内核日志里两种 AppArmor 的拒绝，各取一条，去掉了时间与进程号 |

过长的行截断了。里面的用户名 `tester` 与地址都是那台临时机器自己的。
