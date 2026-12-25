# 安全基线检验

[English](README.md) · [Español](README.es.md)

六份现成的检验，用于加固过的 Linux 机器。每一份都带着自己的“种下的缺陷”：一个小脚本，只破坏这份检验所查的那一条性质。在你的机器上通过、在带着缺陷的副本上不通过，这份检验才算证明了自己看得出问题。

**基线是起点，不是认证。** 它只说明六条性质在各自查到的范围内成立；机器的其余部分不能由此推出什么，也不声称符合任何已发布的标准。

| 检验 | 什么时候通过 | 它的缺陷 |
| --- | --- | --- |
| [packet-filter-power-cut](packet-filter-power-cut/README.md) | 断电之后包过滤规则与断电之前相同 | 非正常关机之后规则丢失 |
| [declared-tcp-ports](declared-tcp-ports/README.md) | 只有声明过的 TCP 端口有应答 | 有程序在 47021 端口监听 |
| [ssh-keys-only](ssh-keys-only/README.md) | SSH 只接受密钥 | 又接受口令了 |
| [privileged-programs](privileged-programs/README.md) | 声明的清单之外没有 setuid、setgid 程序，也没有文件能力 | 一个没有声明的 setuid 程序 |
| [services-after-reboot](services-after-reboot/README.md) | 重启之后声明的服务都在运行，没有失败的单元 | 一个每次启动都失败的单元 |
| [audit-disk-full](audit-disk-full/README.md) | 盘满时审计记录照样写下来 | 审计日志放在会被写满的盘上 |

每份检验自己的说明（英文）写明它证明什么、不证明什么、有哪些参数、机器里要有什么。

## 开始

1. 把 `checks/baseline/` 按同样的路径放进你的仓库。检验文件按这个路径引用脚本。
2. 在 `target.yaml` 里写上你的机器：镜像和 SSH 密钥。登录用户要是 root，或者能免口令 `sudo`。机器应当在 SSH 服务能应答之后才给出登录提示；来得太早的检验以“没有结论”结束，不算不通过。
3. 在各个 `params.conf` 里填本地的值：端口、特权程序、服务。默认值先读一遍再接受。
4. 把新的摘要写进检验文件：`sh checks/baseline/pin.sh`。

## 运行

| 方法 | 它说明什么 |
| --- | --- |
| `check.run`：`sysemble check run <工位> --file checks/baseline/ssh-keys-only/check.yaml --wait` | 干活时的自测，不留证据 |
| `verify.run`：`sysemble verify <工位> --file … --wait` | 封闭判定，带证据 |
| `verify.compare` | 同一份检验在干活之前与之后的状态上各跑一次：通过是不是这次工作带来的 |
| `verify.probe`，配这份检验的 `defect.sh` | 在带着缺陷的封闭副本上跑，必须不通过 |

`verify.compare` 判的是工位自己，用每份检验旁边的 `check.workspace.yaml`，见[比较之前与之后](#比较之前与之后)。`verify.probe` 两种文件都可以。

**平级被测机**（`backend: peer`）：这些检验经 SSH 进到机器里。所以封闭判定会另起一台检验机，需要它的镜像；没有镜像时判定被拒绝，并写明找过哪里。

只有不带缺陷时检验能通过，探测才说明问题。本来就不通过的检验，对什么都会“看出问题”。

## 目录里有什么

| 文件 | |
| --- | --- |
| `check.yaml` | 检验本身。它写着所拷入的两个文件的 SHA-256，所以确认这个文件的人也就确认了那两个文件的内容 |
| `guest.sh` | 在机器里做判断；回答以 `baseline: ok` 或 `baseline: FAIL` 开头 |
| `params.conf` | 本地的值，`KEY=value`。只读取，从不执行 |
| `defect.sh` | 种下的缺陷：第 2 行 `# defect: <名字>`，第 3 行 `# breaks: <一句话>`。**只用在封闭的副本里**，没有东西会把它撤掉 |
| `meta.json` | `security_baseline` 标记，以及上面各文件的名字 |
| `check.outside.yaml` | 两份检验有：从外面看同一条性质，由检验机来看（`assert: {probe: …}`）。它不拷入任何东西，只能在平级被测机的封闭判定里运行：用 `verify.run`，不能用 `check.run` |

标记写在检验文件自己里面：顶层一行 `security_baseline: {id: …, title: …}` 表示这是安全基线检验，导出的 `results.sarif` 用它的 `id` 作规则编号；执行时不看它。旁边的 `meta.json` 为只列出这个库的程序重复了这个标记，`"defect"` 是缺陷脚本的名字。

改了脚本或参数要再跑一次 `pin.sh`；`pin.sh --verify` 只说哪里对不上。检验文件自己的摘要也就变了，对旧内容的确认随之失效。这是有意的：参数不同，就是另一份检验。

## 限制

- 检验问的是机器里的程序（`nft`、`ss`、`sshd`、`getcap`、`systemctl`）。也就是由被测系统自己报告；自带工具会说谎的机器可能通过。从外面看的那两份补上其中一部分：点名的端口和 SSH 服务由检验机自己去看。
- 每份检验只看一个时刻，不是持续观察。
- 为带 systemd 的 Debian 系写的。缺工具时是说明原因的不通过，绝不会是通过。
- 不通过时，步骤的说明最多引用 200 个字符；完整输出在证据里。

## 比较之前与之后

平级被测机的盘不在任何检查点里，它在干活之前的状态没有留下。你加固的就是工位自己时，用每份检验的第二种写法 `check.workspace.yaml`：脚本、参数、`security_baseline` 都一样，只是用 `target.workspace.yaml` 代替 `target.yaml`。判的是一个检查点的封闭副本；工位不受影响，也不需要检验机。

1. 留住干活之前的状态：`sysemble env checkpoint <工位>`。
2. 让活干完。
3. `sysemble verify compare <工位> --check checks/baseline/packet-filter-power-cut/check.workspace.yaml --base <检查点> --wait`
4. `sysemble verify probe <工位> --check checks/baseline/packet-filter-power-cut/check.workspace.yaml --wait`（缺陷脚本由 `meta.json` 指明）。

`caused`：之前不通过，现在通过。`already_true`：不是这次工作带来的。

工位的特别之处：

- 封闭的副本里有 Sysemble 自己的启动脚本加的规则。`packet-filter-power-cut` 的参数把它的两张表排除在外（`IGNORE_TABLE`）；删掉这两行，没有包过滤的机器也会通过。
- 工位的 SSH 服务也由 Sysemble 在每次启动时设成只收密钥，所以 `ssh-keys-only` 的结果是 `already_true`，除非有什么把它改掉了。把工位的用户写进 `USER`：root 根本登录不了。
- 副本里没有 `/work`，也没有出口。依赖这两样的服务，在 `services-after-reboot` 里干活前后都会不通过。
- 工位的特权程序比小型服务器多，桌面也带来一些：第一次运行 `privileged-programs` 会列出来。
- `check.run` 与二分不接受这些文件。
