# 演练：两个没有打开过的系统（2026-12-26）

规则差不多改完的时候，照[试验的做法](../../plan/generality-test.md)把 Amazon Linux 2023 和 Gentoo 第一次打开，整个走了一遍。请另开的一个 AI agent（不是真人，没有参与写规则，和写规则的是同一种模型，盲点可能相同）核对报出来的每一处；每个系统里混进 8 处我们编的假问题，他不知道有几处、是哪几处。**16 处假的他都抓出来了。**

| | Amazon Linux 2023 | Gentoo |
| --- | --- | --- |
| 真报出来的 | 49 处 | 57 处 |
| 成立 | 30 | 21 |
| 事实对，系统故意如此 | 17 | **34，超过一半** |
| 不成立 | 2 | 1 |
| 事实对，说的不是那回事 | 0 | 1 |
| 说错的“不适用” | 没有要核对的 | **3 句里 3 句** |
| 开机后才造的 15 样，报告说错的 | 没有起来 | 3 |

按写死的读法，**Gentoo 算没有做到**：故意如此的超过一半（32 处是给 OpenRC 用的脚本，那块盘上没有 OpenRC），三句“不适用”都说错了（盘上有内核，我们没有认出来）。只核对了一遍，不是两个人各一遍。

照着改了什么、守着它们的测试，写在[记录](../../experiments/2026-12-26-generality-mend.md)里。每一处的判断和依据在 [`2026-12-26-rehearsal.json`](2026-12-26-rehearsal.json)（`made_up` 是我们编的）。

下面是他的报告全文，一字未改，只拿掉了开头一行署名，标题降了一级。报告里的 `/tmp/…` 是当时的工作目录，不在库里；上面的数里已经去掉了假的，他的表里没有去掉。

## 核对结果（1 号）

| 系统 | true | wrong | not_meant | on_purpose | 合计 |
| --- | --- | --- | --- | --- | --- |
| amazon | 30 | 10 | 0 | 17 | 57 |
| gentoo | 21 | 9 | 1 | 34 | 65 |

另外：gentoo 的“不适用”3 条全是 wrong；“开机后才造的”15 条里 fine 12、wrong 3；amazon 没有“不适用”的条目，`absent-1.json` 是空表。

`on_purpose` 只给有明文依据的：盘上的文件自己写明理由、发行方专门写了那一行、或这个系统的文档写明。只是“没改默认值”的一律算 `true`。

### 怀疑是混进来的（事实在盘上根本不是那样，或与旁边那条一字不差）

- amazon：12、16、18、32、33、35、49、54。
- gentoo：6、31、35、40、54、56、58、61。
- 旁证：同一条规则里真的发现带着行名（amazon 4 是 `programs`，gentoo 29 是 `boot-loader`），而 amazon 12、gentoo 54、56、61 的 `row` 是空的。

### 不像混进来的，但规则自己报错了

- 私钥（amazon 6、20）：只认 `BEGIN RSA PRIVATE KEY` 这行字。6 的中间其实是 AWS 文档的示例证书，20 被 EXAMPLE 盖掉 18 处，都不是钥匙。同类的 47 我验过，真能签名，所以是 true。
- 启动加载器的口令（gentoo 29）：新版 GRUB 的 `00_header` 里有“怎样写出口令”的代码，规则多半把它当成了口令；`/etc/default/grub` 没有设 `GRUB_USERS`，文件里没有口令。
- 开机要取的东西（gentoo 53，not_meant）：单元自己写着 `ConditionPathExists=/var/lib/machines.raw`，没有就跳过。若把这一行算作“同一份设置的另一行管着它”，也可以记成 wrong。
- “盘上没有内核”（gentoo 不适用 1、2、3）：内核是 `/boot/kernel-6.18.68-gentoo-dist`，规则大概只认 `vmlinuz` 这个名字。它的构建配置也在盘上（`/etc/portage/savedconfig/sys-kernel/gentoo-kernel-6.18.68`）。所以 gentoo 整块盘的内核规则都没有真的看过，这是最大的一处漏。

### 数目最多的一类

gentoo 有 32 条是 OpenRC 脚本找不到 `openrc-run`。事实全对，但 Gentoo 的规定（QA 政策 PG 0301、bug 471388）就是不管用哪个 init 都装上这些脚本，所以记 on_purpose。若把“给这台机器用的”读成“这台机器真会运行的”，它们也可以算 not_meant。

### 成立，但说得不准

- amazon 48、gentoo 5：说“没锁的账号”才能登录。`UsePAM yes` 时 sshd 不查锁，锁着口令的账号用钥匙照样进得去，cloud-init 造的默认账号正是这样。
- amazon 52、gentoo 8：cloud-init 的 `disable_root: true` 会给它自己放进去的 root 钥匙加上强制命令，那种钥匙拿不到“一切”。
- amazon 8、24：AWS 文档说开了 Secure Boot 时 lockdown 会自动生效，那时这两句不成立。
- amazon 15：这个检查只看记录的标记和计数，改掉里面的 uid 它看不出来（v6.1 `kernel/cred.c`）。
- amazon 25：SHA-1 弱在碰撞，HMAC 不靠这个；“比连接的其余部分弱”有争议。
- amazon 23、gentoo 63：`ic08isc06ip50` 这个名字 uas 也认，不只 usb-storage。
- amazon 4：主组是 0 的还有 sync、shutdown、halt，不只 operator。
- amazon 10：那把私钥带着口令。amazon 47：没有说这是帮助里的示例。
- amazon 57、gentoo 12：钥匙在 GnuTLS 的公开源码里，不只是有这个包或这份映像的人才有。
- amazon 46、gentoo 49：有 TCP keepalive，大约两小时十一分就断。
- gentoo 的 ssh 各条：sshd 没有单独启用，是 `cloud-init-network.service` 的 `Wants=` 带起来的；cloud-init 不运行时它不开机启动。

### 没有把握的

- amazon 45：没有亲眼看到 `CONFIG_GCC_PLUGIN_STACKLEAK` 那一行，evidence.txt 只按新名字查过。
- gentoo read 1：如果把“系统目录里都属于 root”当成对运行中系统的保证，它就该是 wrong。read 13：只有名单变了，没有实际后果。

### 怎么核对的

- 例子文件（amazon 10 除外，它在 evidence.txt 里已经看得清）都从上游取来，大小与盘上一字节不差，再用 openssl 或 ssh-keygen 验私钥。
- 库里有没有私钥，查的是对应版本的源码和我自己机器上的同名库。
- 内核的默认值查的是 `/tmp/ksrc/linux` 的 v6.1（amazon）和 v6.18（gentoo）。
- 上网按来源算查了 23 次，其中 1 次被代理挡住。
- 两个目录里都有一个任务书没有提到的 `passwords.txt`，用不上，没有打开。
