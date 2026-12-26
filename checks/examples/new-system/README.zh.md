# 例子：从零做出来的系统，还没启动就先看一遍

[English](README.md) · [Español](README.es.md)

找弱点的工具认识的是几个大发行版。自己造的系统没有软件包数据库，也没有它们认得的版本，得到的回答多半是“不适用”。这里换一个办法：由造系统的人写明它是什么，盘上有、说明书上没有的，就是问题。

[build.sh](build.sh) 造出 *Fieldbox* 的盘：一个很小的 Linux 系统，只有 BusyBox、几份配置和一张网页。[system.yaml](system.yaml) 是它的说明书：由哪些部件组成、各自放了哪些文件，有哪些账户、端口，哪些程序可以提权。系统本身不启动：另起一台没有网络的虚拟机，把盘的一份副本只读打开来看。所以第一次开机之前就能用，也不管它是给哪种处理器造的。

1. 把这个目录按同样的路径放进你的仓库。[target.yaml](target.yaml) 里的 `arch` 写系统是给哪种处理器的。
2. 在工位里造盘：
   `sysemble env exec <工位> -- sh /work/checks/examples/new-system/build.sh`
3. 造的过程中随时看，看几遍都行：
   `sysemble audit <工位> out/fieldbox.raw --system checks/examples/new-system/system.yaml`
4. 要留下证据，就做一次封闭判定：
   `sysemble verify <工位> --file checks/examples/new-system/check.yaml --wait`

**看它找出问题。** `build.sh careless` 造的是 `out/fieldbox-careless.raw`，里面有八处错误，系统照样能启动、能用，谁也不会发现。用同一条命令看这块盘：

| 错误 | 找出它的规则 |
| --- | --- |
| 多了一个和 root 权限一样的账户 | `one-root-account` |
| root 没有口令 | `no-empty-password` |
| 谁都能读 `/etc/shadow` | `account-files-protected` |
| 藏着一个让谁都能变成 root 的程序 | `privileged-programs-accounted-for` |
| 可以不加密地从网络登录 | `no-remote-shell-at-boot` |
| 开机运行什么，谁都能改 | `no-file-anyone-can-change` |
| 有个程序忘了带它要的库 | `programs-can-start` |
| 每一份系统都带着同一把私钥 | `no-secrets-on-disk` |

**用到你自己的系统上。** `sysemble audit <工位> <盘> --draft system.yaml` 照着盘写出说明书的草稿。请一行一行读过，把不该有的删掉：照抄盘上内容的说明书什么也查不出来。看过、决定留下的，写进 `accept` 并写明理由，证据里照样列着。全部规则用 `sysemble audit --rules` 看。

**“通过”什么时候才算数。** 一条规则说“通过”之前，先要在这块盘的另一份副本上，认出专门为它埋的一处错误。没认出来的会写明，这一步也就没有结论。

**它说明不了什么。** 看的是盘，不是运行着的系统：正在听的端口、正在生效的内核参数、开机后才生成的文件都不在里面。运行着的系统开着哪些端口，用 `assert: {probe: {tcp_only: [8080]}}` 看：除了它，别的 TCP 端口都不许开着。没有找到问题，只表示列出的规则没有找到，不等于系统安全，也不等于符合某个标准；规则旁边的公开要求编号说的是“与它有关”，不是“已经满足”。

设计：[0038](../../../docs/design/0038-audit.md)。
