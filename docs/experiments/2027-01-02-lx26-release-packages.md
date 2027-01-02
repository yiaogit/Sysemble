# LX26：0.1.0 的两个 Linux 包，在干净的系统里从装到卸

2027-01-02（UTC）。包从标签 `v0.1.0`（`7640f3e`）做，就是发布页上的那两个文件：

| 文件 | 大小 | SHA-256 |
|---|---|---|
| `sysemble_0.1.0_amd64.deb` | 549139032 | `4aaf4e46495d95cc9e673d1d01ee73ff9d56f416bdbf90aa3ecee1d8217b7bcc` |
| `sysemble-0.1.0-1-x86_64.pkg.tar.zst` | 556165795 | `8212df55ed63b31b47cb76c583a6467a95d73bb347ad623e229490e0f67011ee` |

`pack-linux.sh` 给 `.deb` 起的名字是 `sysemble_0.1.0-1_amd64.deb`；放上去时照自述文件里写的改成上面那个，内容没有动。传上去以后又从发布页下载了一遍，两个都和 `SHA256SUMS` 对得上。

**结论：三个系统上每一步都过，卸掉以后包里的文件一个不剩。**

## 做法

在 LX16 的那台机器上（btrfs，有 KVM），每个系统一个干净的容器，把 `/dev/kvm` 给它。`clean.sh` 用 root 装包，只装包和它写明的依赖；然后一个普通用户照 `use.py` 做头几件事；最后卸掉，看留下什么。屏幕是虚拟的。

```sh
STATE=/somewhere/on/btrfs bash docs/experiments/2027-01-02-lx26-release-packages/trial.sh deb DIRECTORY-WITH-THE-PACKAGES
```

## 结果

| 看什么 | Debian 13.8 | Ubuntu 26.04.1 | Arch |
|---|---|---|---|
| 装得上 | 是 | 是 | 是 |
| 第一条命令带起 App | 不到 1 秒 | 不到 1 秒 | 不到 1 秒 |
| 紧接着就起工位 | 退出码 75：镜像正在安装，稍后再试 | 同左 | 同左 |
| 镜像就位，`doctor` 全过 | 17 秒 | 17 秒 | 17 秒 |
| 起一台工位 | 7 秒 | 7 秒 | 6 秒 |
| 在里面造出 `checks/examples/new-system` 的盘 | 2 秒 | 2 秒 | 2 秒 |
| `sysemble audit` 看这块盘 | 4 秒，通过 | 4 秒，通过 | 4 秒，通过 |
| `sysemble verify`，封闭判定 | 4 秒，通过 | 4 秒，通过 | 4 秒，通过 |
| 证据核对、导出，`sysemble-verify` 认 | 是 | 是 | 是 |
| 停掉、删掉工位；App 退出 | 没有留下进程 | 没有留下进程 | 没有留下进程 |
| 卸掉以后包里的文件 | 一个不剩 | 一个不剩 | 一个不剩 |

用户自己的 `~/.local/share/sysemble` 留着，约 1.5 GB，里面大部分是解开的镜像。

`engine/vm/bundle/tests/linux_package_test.sh`（App 的窗口、通知、菜单，在虚拟屏幕上；不起工位）在这三个系统上也各跑了一遍，都是 14 过、0 失败。

## 要知道的

- 在容器里 virtiofsd 用不了它自己的沙箱，工位起来时照实提醒了。
- 那台机器刚更新过内核、还没有重启，容器用不了 overlay 和自己的网络，所以用的是整份拷贝的存储和主机的网络。包和里面的程序不受影响。

没有试的：从旧版本升级；真的桌面（LX25 用的是更早的包）；直接装在电脑上的 Debian 和 Ubuntu；ext4。
