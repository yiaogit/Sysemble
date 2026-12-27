# 改完以后第二次核对：Gentoo、Yocto、openEuler（2026-12-27）

[第一次演练](2026-12-26-rehearsal.md)找出来的毛病改完以后，照[试验的做法](../../plan/generality-test.md)把 Gentoo 再看一遍，又看了两个从来没有打开过的：Yocto 和 openEuler。报出来的每一处，由另开的两个 AI agent 核对（不是真人，没有参与写规则，和写规则的是同一种模型，盲点可能相同），一个看 Gentoo，一个看另外两个。每个系统里混进 8 处我们编的假问题，他们不知道有几处、是哪几处。**24 处假的都抓出来了。**

| | Gentoo | Yocto | openEuler |
| --- | --- | --- | --- |
| 真报出来的 | 47 处 | 56 处 | 54 处 |
| 成立 | 40 | 45 | 43 |
| 事实对，系统故意如此 | 3 | 9 | 4 |
| 不成立 | 0 | 0 | **6** |
| 事实对，说的不是那回事 | 4 | 2 | 1 |
| 成立，但后面多了一句错的 | 0 | **9** | 0 |
| 开机后才造的，报告说错的 | 13 样里 3 样（说不准） | 4 样里 0 样 | 没有比成 |

按事先写下的读法（错的不超过一成，“故意如此”不超过一半；一句话的每一半都要对，后面多出来的那句错了，整处算错）：

- **Gentoo 做到了**：不成立和不该算的加起来 4 / 47。
- **Yocto 没有做到**：把后面多了一句错话的 9 处也算上，是 11 / 56。
- **openEuler 没有做到**：7 / 54。那 6 处盘上确实那样写着，可是它自己第一次开机就照一份清单把它们改掉，报告一个字也没有提。

照着改了什么、守着它们的测试，写在[记录](../../experiments/2026-12-26-generality-mend.md)里。每一处的判断和依据在 [`2026-12-27-second-look.json`](2026-12-27-second-look.json)（`made_up` 是我们编的，`made_by_the_start` 是开机后才造的那些）。

下面是两份报告的全文，一字未改，只拿掉了开头一行署名，标题降了一级。报告里提到的工作目录不在库里；他们的表里没有去掉假的。

## gentoo 核对结果（3 号）

| 文件 | 条数 | 答案 |
| --- | --- | --- |
| `judge-3.json` | 55 | `true` 40，`wrong` 8，`not_meant` 4，`on_purpose` 3 |
| `read-3.json` | 13 | `fine` 10，`wrong` 3（1、2、4） |
| `absent-3.json` | 0 | `to-absent.json` 是空的 |

### 哪几类错得最多

- **`system-files-owned-by-root`：6 条错 4 条**（11 factor、27 grep、29 tipc、33 stty）。stat 和 tree.txt 都写着 root:root 0755。整块盘的程序里，归 nullmail（88）的只有 mailq 和 nullmailer-queue（17、16），那两条事实对，但是 ebuild 有意设的，记 `on_purpose`。
- **`no-secrets-on-disk`：5 条错 4 条**（30 libcryptsetup、34 libINIReader、40 libdialog、49 libdmraid）。它们不带私钥，后三个根本不做密码学。剩下的 44 libgnutls 里确实有私钥，但那是自检用的公开测试钥匙，记 `not_meant`。
- **`every-file-has-an-origin`：4 条里 3 条 `not_meant`**（22、38 是 install-info 做的目录页，48 是 installkernel 拷的内核）。原因是规则不认识这两个工具，而要求本身放行“工具从这些文件做出来的”。只有 3 prune_firmwares.sh 真的没有来历。

内核设置 16 条、ssh 8 条、驱动 10 条、挂载 2 条全部 `true`；sysctl 4 条里 36（sysrq）是 `on_purpose`，文件里写明 “Allow all sysrq by Gentoo default”。

`on_purpose` 我只用在有明文说是故意的地方；只是上游默认值没有收紧的，仍记 `true`。

### 怀疑是混进来的

11、27、29、33、30、34、40、49，共 8 条。它们的 `why` 与真的那几条（16、17、44）一字不差，只换了文件名，而盘上的事实或那个库的用途直接对不上。

### 没有把握的地方

- 库的内容没有给我看。30 和 44 是拿本机（Ubuntu 24.04）的旧版库比的：libcryptsetup 一个私钥抬头也没有，libgnutls 有 10 个。34、40、49 本机没有，按它们的用途和公开源码判断。
- `read` 的 1、2、4 判 `wrong`，前提是报告没有提过这些事；报告全文不在我手里。
- 内核的值取自 `/etc/portage/savedconfig/sys-kernel/gentoo-kernel-6.18.68`，不是从 `/boot` 的内核里直接读的，版本相同。
- 上网查了 8 次（到上限）。查实了 OpenSSH 的默认 MACs 和 nullmailer 的 ebuild；没有直接查到 prune_firmwares.sh 的出处和 GnuTLS 自检钥匙的源文件。

### 清单之外看到的一处

`/usr/src/linux -> /tmp/kerncache/gentoo/sources`（tree.txt 第 30591 行）是构建时留下的链接，指进人人可写的 `/tmp`。以后 root 编译内核模块时，谁先在 `/tmp` 里建好那个目录，谁就能塞东西进去。我不知道报告有没有说到它。

## 4 号：yocto 与 openeuler

| 系统 | 条数 | true | on_purpose | not_meant | wrong |
| --- | --- | --- | --- | --- | --- |
| yocto（Poky 6.1，qemuarm64） | 64 | 45 | 9 | 2 | 8 |
| openeuler（24.03 LTS-SP4，aarch64） | 62 | 43 | 4 | 1 | 14 |

`to-absent.json` 两边都是空的，交的也是空表。yocto 的 `to-read.json` 四条都判 `fine`。

### 错得最多的几类

1. **`no-secrets-on-disk`**，19 条里错 11 条。
   - yocto 3、41、57：把 sshd 的配置、ssh 客户端的配置、公开的质数表说成私钥，三个文件里都没有 `PRIVATE KEY` 字样。
   - openeuler 2、3、7、21、27、35、51：把七个普通的函数库说成带着私钥。
   - openeuler 49：把 `/etc/fstab` 里文件系统的 UUID 说成机器编号。
2. **openeuler 首次开机的加固服务没有被看见**，错 6 条（1、25、44、48、55、58）。
   - 盘上启用着 `openEuler-security.service`。它读 `/etc/openEuler_security/security.conf`，把设置写进 `sshd_config` 和 `sysctl.conf`，再重启 sshd。
   - 写进去的有：关掉转发（84、89、91、93 行）、`MACs` 只留 sha2（75 行）、三个 `accept_redirects=0`（173、174、212 行）、`kernel.dmesg_restrict=1`（194 行）。
   - 所以“开机读的东西里没有一处设它”不对，另外三条说的后果也不成立。`OPENEULER_SECURITY=0`、没有它的日志，说明这块盘还没有跑过它。
3. **yocto 的 `programs-can-start`**，5 条里错 3 条（15、20、44）：两个是 shell 脚本，一个是 Perl 脚本，都不是 python，解释器都在。
4. **yocto 的 `programs-hardened`**，3 条里错 2 条（23、45）：readelf 明写着 PIE。

### 判成 `not_meant` 的

- yocto 16、openeuler 56：`libgnutls` 里是 GnuTLS 公开的自检私钥，不是机密。
- yocto 6：`rot_13.py` 是标准库里被 import 的模块，不是给人启动的程序。

### 判成 `on_purpose` 的

- yocto 9、38、55：`/etc/issue` 自己写着 root 登录不问口令，是开发镜像。
- yocto 18、21、46、60：预先生成的主机钥匙，`.pub` 末尾是 `root@qemupregen`，出自 OE 的 `ssh-pregen-hostkeys` 配方。这些私钥在公开的源码仓库里，不只是“有镜像的人才有”。
- yocto 25：OE 自己的 `sshd_config` 写了 15 秒乘 4，一分钟就断。
- yocto 58：OE 的 `security_flags.inc` 专门给 sysklogd 关掉 PIE。
- openeuler 9：设它的那个文件里就写着理由。
- openeuler 17：RPM 一系在打包时另行签名。这一条没有把握，盘上核不到。
- openeuler 22：明写的两行，它自己的加固清单也保留了 GSSAPI。
- openeuler 46：kdump 启用着，要用它。

### 没有判错，但话里有一处不对

yocto 的九条 `ssh-server-settings`（2、7、8、9、25、30、38、42、62）末尾都有一句“It is started only where `$sshd_config` is `--`”。这句不对：`/etc/init.d/sshd` 的 start 没有这个条件，`rc5.d/S09sshd` 每次开机都启动它。这九条要说的主要事实都对，所以没有判 `wrong`；如果这一句也要算，九条都应改成 `wrong`。它会让人以为服务器多半没有开。我猜是把 `sshd_check_keys` 里解析参数的 `case` 读错了，但那个文件的内容不在给的东西里。

### 怀疑是混进来的（16 条）

- yocto：3、15、20、23、41、44、45、57
- openeuler：2、3、7、21、27、35、49、51

每个系统正好 8 条。它们的 `why` 都与同一条规则另一条真的发现一字不差，只是换到了旁边一个文件上，而那个文件一看就不是那种东西。上面第 2 类的 6 条不像混进来的，是规则真的没有看见那个服务。

### 没有把握的地方

- yocto 有 31 条关于内核的判断写了“没有把握”：盘上没有内核配置，evidence 那几段是空的。我靠的是上游的默认值和 linux-yocto 公开的 `base.cfg`，而且看的是它的主分支，不是 7.2 的分支。
- openeuler 的那 6 条没有读到 `security-tool.sh` 本身：它不在给的东西里，网上那一份抓取被拒。依据是单元文件、`security.conf` 和 openEuler 的文档。
- openeuler 6 的 evidence 没有印出脚本的首行，只核到盘上没有 `python`。
- openeuler 24 的 evidence 只查了这一项的新名字；6.6 内核里它叫 `CONFIG_GCC_PLUGIN_STACKLEAK`，没有直接核到。

### 顺带看到的

openeuler 10 说的 GRUB 口令哈希，结尾与 openEuler 文档里的示例相同，文档也写出了默认口令。所以就算文件不可读，这个口令也是公开的。

### 查过的公开文档（网上共 8 次）

- openEuler 首次启动自动加固：[OS Hardening Overview](https://docs.openeuler.org/en/docs/24.03_LTS_SP3/server/security/secharden/os_hardening_overview.html)、[Security Hardening Tools](https://docs.openeuler.org/en/docs/23.09/docs/SecHarden/security-hardening-tools.html)
- openEuler 的 GRUB 默认口令：[Authentication and Authorization](https://docs.openeuler.org/en/docs/21.03/docs/SecHarden/authentication-and-authorization.html)
- 预先生成的钥匙：[配方](https://layers.openembedded.org/layerindex/recipe/148992)、[只许用在 qemu 机器上的补丁](https://patchwork.yoctoproject.org/project/oe-core/patch/20240509114850.3922334-1-richard.purdie@linuxfoundation.org/)
- sysklogd 的例外：[security_flags.inc](https://git.openembedded.org/openembedded-core/plain/meta/conf/distro/include/security_flags.inc)
- linux-yocto 的配置：[base.cfg](https://git.yoctoproject.org/yocto-kernel-cache/plain/ktypes/base/base.cfg)
