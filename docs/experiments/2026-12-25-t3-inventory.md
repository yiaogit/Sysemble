# 软件清单在 Fedora、Arch、Alpine 上对不对

- 日期：2026-12-25（UTC）。
- 为什么做：设计 0036 的清单只在 Debian 的真系统上取过，rpm、pacman、apk 三种只用替身程序测过。
- 结论：**三种系统上都一致。** 每次取的清单与包管理器用另一种问法列出的，一个不多、一个不少，名字、版本、体系结构都相同。没有发现要改的地方。
- 做成了测试：`crates/sysemble-runtime/tests/real_inventory.rs`，平时跳过，要 podman 和网络。原始输出在 [2026-12-25-t3-inventory/output.txt](2026-12-25-t3-inventory/output.txt)。

## 1. 做法

系统在容器里（podman 6.2.1，CachyOS 宿主，x86_64），用的是产品自己的 `inventory::take`：同一套查询、分页、摘要、解析，只是命令经 `podman exec` 执行，不经 SSH。一条命令的输出照样最多收 64 KiB。

每个系统取几次：原样、多装一些之后、删掉一个之后；每次连取两遍，两份 CycloneDX 文件逐字节相同。对照的问法与清单自己的查询不同：

| 系统 | 清单的查询 | 对照一 | 对照二 |
|---|---|---|---|
| Fedora 43 | `rpm -qa --qf …` | `rpm -qa` 的默认写法 | `dnf repoquery --installed`，含 epoch |
| Arch Linux | `pacman -Q` | `/var/lib/pacman/local` 里的目录名 | `pacman -Qi` 的名字 |
| Alpine 3.23 与 edge | 直接读 `installed` 文件 | `apk list --installed`，含体系结构 | `apk info -v` |

## 2. 结果

| 系统 | 原样 | 多装之后 | 删掉一个之后 |
|---|---|---|---|
| Fedora 43 | 141 | 5357 | 5351 |
| Arch Linux | 137 | 184 | 181 |
| Alpine 3.23 | 16 | 66，再装一批后 2869 | 62 |
| Alpine edge | 16 | 66，再装一批后 2882 | 62 |

删掉一个包，数目少了不止一个，因为包管理器把跟着它来的也删了。

- Fedora 的 5357 个包列出来有 290 KB，要分七次取；Alpine 的约 107 KB，分三次。两种都完整。
- Fedora 另有一把签名公钥，和包放在一起（`gpg-pubkey`），没有算进包里，记在 `left_out`，数目与 `rpm -qa gpg-pubkey` 相同。
- 带 epoch 的包（Fedora 的 NetworkManager，Arch 也有）版本写对了。
- Alpine edge 的数据库还在 `/lib/apk/db/installed`，没有搬。

## 3. 没有做的

- 没有在封闭判定里走一遍：那要这三种系统的虚拟机镜像。经 SSH 的那一段与系统无关，在 Debian 上走过。
- 只有 x86_64。
- openSUSE 与 RHEL 系的老版本（Berkeley DB 格式的 rpm 数据库）没有试。
