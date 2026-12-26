# 报出来的话对不对：七块真盘，121 种（2026-12-26）

第 8 遍里七个系统（flatcar 读不了）一共报了约 500 处问题，去掉重复是 121 种话。请另开的一个 AI agent（不是真人，没有参与写规则）一种一种核对：事实对不对，后面那句“会怎样”在那块盘上成不成立。没有给他看规则的代码，也没有告诉他哪些是我们编的。他拿到的是七块盘的拷贝（设置、脚本、内核的配置都有内容，编译好的程序只有头 4 KB）和在真盘上用别的程序看到的东西。

核对的是这一天 16:46（世界时）收下的句子；另有两个 agent 把规则的 156 行各想了一遍（`2026-12-26-rows-a`、`2026-12-26-rows-b`），照他们改的那一轮在这之后，所以这里说的有几条当时已经改过。

**结果：121 种里 20 种不成立，1 种说的不是那回事，36 种说得不够准。** 单看一项几乎都对，错在同一块盘上另有一样东西使那件事不会发生。全部照着改了，改了什么写在[记录](../../experiments/2026-12-26-generality-mend.md)里，守着它们的测试写在[账本](../README.md)里。每一种的判断和依据在 [`2026-12-26-seven-systems.json`](2026-12-26-seven-systems.json)。

下面是他的报告全文，一字未改，只拿掉了开头一行署名，标题降了一级。报告里的 `/tmp/…` 是当时的工作目录，不在库里。

## 121 种话的核对结果

- 121 种都判了，写成 150 条（同一种在不同系统上结论不同的分开写），在 `/tmp/jw/judge.json`。
- **wrong 有 20 种，not_meant 有 1 种。** 另有 14 种在某些系统上是有意这样做的（on_purpose），其余成立。
- 说得不够准的有 37 种，列在第三节。
- 事实部分几乎都对。出错的多是后面那句“会怎样”。

20 种 wrong 分三类：

| 哪一类 | 哪几种 |
|---|---|
| 整条不该报：要求其实已经做到，或那件事不会发生 | 8（alpine）、12（alpine）、20（fedora）、26（rocky）、42、62、65（fedora、rocky）、69（alpine）、95、104、109、111（都是 raspios） |
| 要求确实没做到，但后面那句（或其中一半）不成立 | 7、13（debian、ubuntu、fedora、rocky）、28（debian、rocky）、121（fedora）、50（ubuntu）、66（fedora） |
| 只错其中几处 | 3（15 处里 4 处）、43（17 处里 4 处） |

### 一、wrong

#### 第 109 种，raspios：内核停下以后没人管（`CONFIG_PANIC_TIMEOUT=0`）
- 错在哪：句子自己写了“除非有正在用的看门狗”。这里正好有。
- 证据：`usr/lib/systemd/system.conf.d/40-rpi-enable-watchdog.conf:2` 是 `RuntimeWatchdogSec=1m`；两份内核配置的 4486 行 `CONFIG_BCM2835_WDT=y`；28 份设备树都有这个硬件。内核停下以后，一分钟内就重启。
- 怎么改：改条件。systemd 设了 `RuntimeWatchdogSec=`、看门狗的驱动也在，就算做到。

#### 第 26 种，rocky：同一句话
- 错在哪：rocky 有备用内核，停下以后会存盘再重启。debian、ubuntu、fedora 上这句话成立。
- 证据：`kdump.service` 在 `multi-user.target.wants` 里；启动参数有 `crashkernel=1G-4G:192M,…`；`etc/kdump.conf` 没有改结束后的动作，默认是 reboot（136、146 行的说明）。
- 怎么改：改条件，`crashkernel=` 和 `kdump.service` 都在就算做到。内存不到 1 GB 时不留备用内核，那时句子仍成立。

#### 第 20 种，fedora：同样大小的内存不从几处来（`CONFIG_RANDOM_KMALLOC_CACHES`）
- 错在哪：已经做到了，只是选项改了名。
- 证据：`boot/config-7.2.11-300.fc45.aarch64:1189`、`:1190` 是 `CONFIG_KMALLOC_PARTITION_CACHES=y` 和 `CONFIG_KMALLOC_PARTITION_RANDOM=y`；内核源码 `mm/Kconfig` 237 到 304 行说旧名字只留作过渡。
- 怎么改：改条件，新旧名字有一个是 y 就算做到。alpine 上确实没开，但括号里也该写新名字。

#### 第 95 种，raspios：第一次开机时随机数可能很少
- 错在哪：每块树莓派都有产生随机数的硬件，驱动就在内核里。
- 证据：两份配置的 3792、3794 行 `CONFIG_HW_RANDOM_BCM2835=y`、`CONFIG_HW_RANDOM_IPROC_RNG200=y`；28 份设备树每一份都有对应的硬件。
- 怎么改：改条件，这类驱动编进内核时不报。

#### 第 104 种，raspios：发现数据坏了，写一行就继续
- 错在哪：它根本不查，所以也不会写。
- 证据：查的代码要 `CONFIG_LIST_HARDENED` 才有，这里没有开（9161、9162 行），那正是第 105 种。
- 怎么改：改条件，`LIST_HARDENED` 没开时不报这一条。ubuntu、alpine 的同一句（第 47 种）成立。

#### 第 111 种，raspios：程序想放弃读写文件的权利，做不到
- 错在哪：做得到，只是麻烦。要求的“不靠 root 把自己关起来”已经能做。
- 证据：两份配置 218 行 `CONFIG_USER_NS=y`，还有 `CONFIG_SECCOMP_FILTER=y`；盘上没有关掉它们。
- 怎么改：改句子。`A program can give up rights to files only the hard way, by way of a user namespace.`

#### 第 8 种，alpine：有 root 的钥匙就能进
- 错在哪：root 在 alpine 上有钥匙也进不来。
- 证据：`etc/shadow` 里 root 是 `!*`，表示锁着；这个 sshd 不带 PAM（`lib/apk/db/installed` 里它不依赖 libpam）。这种情况 OpenSSH 直接拒绝（10.6p2 的 `auth.c:108`）：https://github.com/openssh/openssh-portable/tree/V_10_6_P2 。能登录的 alpine 账号特意写成 `*`。
- 怎么改：改条件，不用 PAM 而 root 的密码以 `!` 开头时不报。另外四个开着 SSH 的系统用 PAM，句子成立。

#### 第 12 种，alpine：能登录的人可以借它去连别的机器
- 错在哪：转发已经关了。
- 证据：`etc/ssh/sshd_config:93` `AllowTcpForwarding no`，94、95 行是 `GatewayPorts no`、`X11Forwarding no`。
- 怎么改：改条件，有 `AllowTcpForwarding no` 就算做到。剩下没关的只有 Unix 套接字和 ssh-agent。

#### 第 65 种，fedora、rocky：每次连接能多猜几次密码
- 错在哪：开过一次机以后不收密码，没有东西可猜。
- 证据：`etc/cloud/cloud.cfg` 里 `ssh_pwauth: false`（fedora 15 行、rocky 16 行），cloud-init 会写 `PasswordAuthentication no`（`cc_set_passwords.py:80-90`）；`50-redhat.conf:3` 关了另一种问密码的办法。
- 怎么改：改条件，把 `ssh_pwauth: false` 当作不收密码。debian、ubuntu 不收密码，就没有报这一条。

#### 第 13 种，debian、ubuntu、fedora、rocky：以后有了密码或钥匙的账号都能登录
- 错在哪：只错一半。这四个系统不收密码，只有“有了钥匙”成立。
- 证据：debian `sshd_config:57`、`:64`；ubuntu `sshd_config.d/60-cloudimg-settings.conf:1`、`sshd_config:85`；fedora、rocky 同上一条。
- 怎么改：改句子，不收密码时只说钥匙：`Every account that gets a key later can log in from the network …`

#### 第 69 种，alpine：人人能读 System.map（0755）
- 错在哪：开机以后只有 root 能读。
- 证据：`/boot` 是 vfat，存不下权限；`etc/fstab:3` 用 `uid=0,gid=0,umask=077` 挂它。
- 怎么改：改条件，vfat 上的文件按 fstab 的 uid、gid、umask、fmask 算权限。

#### 第 28 种（debian、rocky）、第 121 种（fedora）：每个程序都能碰到老的、漏洞多的终端驱动
- 错在哪：那些老驱动不在盘上。
- 证据：debian 的 `modules.alias` 里只有 `pps_ldisc` 一个（1387 行）；rocky 只多一个 `serport`（3140 行），普通程序用不了它；fedora 的盘上也只有这两个能这样装入。n_gsm、n_hdlc、slip、ppp、hci_uart 都没有。
- 怎么改：改条件，看盘上有哪些 `tty-ldisc-*`，有才报，并写出名字。raspios 上成立：那里有 6pack、mkiss、slip、ppp、slcan、hci_uart。

#### 第 66 种，fedora：任何程序都能用 CAN
- 错在哪：编进内核的只是空架子，现在没有程序能用。
- 证据：`CONFIG_CAN=y`，但 can-raw、can-bcm、can-isotp、can-j1939 都是 `=m`（2067 到 2071 行），盘上一个也没有。
- 怎么改：改条件，编进内核时再看这几种在不在。ubuntu、raspios 的同一句（第 49 种）成立。

#### 第 50 种，ubuntu：离得够近的人能用无线电碰到它
- 错在哪：没有东西把蓝牙打开。
- 证据：盘上没有 bluetoothd、btmgmt、hciconfig；内核找到蓝牙以后没人用就自己关掉（`net/bluetooth/hci_core.c:2800`、`hci_sync.c:6437`）。
- 怎么改：改句子，加上“有程序把它打开以后”。raspios 上成立，而且是有意的。

#### 第 7 种，debian、ubuntu、raspios：装载程序填进去的东西一直可写（没有 RELRO）
- 错在哪：33 处全是 klibc 的程序，启动时没有谁往里填东西。前一半（不是 PIE）是对的。
- 证据：33 个文件的程序头里都没有 DYNAMIC 这一段；`evidence.txt` 写着 statically linked，没有 NEEDED。
- 怎么改：改条件，没有 DYNAMIC 段的程序不说 RELRO。这 33 处并进第 6 种。

#### 第 62 种，fedora、raspios：下面的文件没有谁登记过
- 错在哪：几乎都有出处。
- 证据：
  - raspios `/boot/firmware/`：440 个文件里 434 个和包里的文件、或 `/boot` 里的内核同名同大小，能读的都逐字节比过，相同。复制它们的是 `etc/kernel/postinst.d/z50-raspi-firmware` 和 raspi-firmware 的 postinst。没有出处的只有 6 个：cmdline.txt、config.txt、issue.txt、meta-data、network-config、user-data。
  - fedora `/usr/lib/fontconfig/cache/`：五个文件名正好是五个字体目录名的 md5，是 fc-cache 做的。
  - fedora `/usr/lib/sysimage/libdnf5/comps_groups/`：是 dnf5 自己的记录，和旁边 `groups.toml` 对得上。
- 怎么改：改条件。和包里某个文件内容相同的算有出处；fc-cache、dnf5 记进“工具做出来的”那张表。

#### 第 42 种，ubuntu、raspios：三个 `cached_setup_*.sh` 没有谁登记过
- 错在哪：是 console-setup 包的 `setupcon` 写的，正是要求里的第三种情况。
- 证据：全文就在 `usr/bin/setupcon` 里（ubuntu 994 到 1033 行，raspios 958 到 997 行），由 `console-setup.postinst:133` 运行。
- 怎么改：改条件，把 setupcon 记进那张表。

#### 第 43 种，17 处里的 4 处（ubuntu、alpine、rocky）
- 错在哪：这 4 处是包自己的脚本做的，另外 13 处成立。
- 证据：
  - ubuntu `ubuntu-text.plymouth`：`plymouth-theme-ubuntu-text.postinst` 28 到 32 行。
  - alpine `/lib/modules/7.3.9-0-virt/initramfs-suffix`：mkinitfs 的 trigger。
  - rocky `/boot/vmlinuz-0-rescue-…` 和它的 `.hmac`：由 `51-dracut-rescue.install` 复制，大小和校验和都与包里的内核相同。
- 怎么改：同第 62 种。

#### 第 3 种，15 处里的 4 处（fedora、rocky）
- 错在哪：不是钥匙，只有开头一行，后面是“...”。
- 证据：`module-docs/cc_ssh/example1.yaml` 和 `rtd/reference/yaml_examples/ssh.rst`。盘的拷贝里文档是空的，全文看的是同样大小的 cloud-init 25.1.4 原文件：https://github.com/canonical/cloud-init/tree/25.1.4/doc
- 怎么改：改条件，中间的 base64 解不开，或长度不合，就不报。

### 二、not_meant

#### 第 44 种，ubuntu：`source_shadow.py` 的解释器 `/usr/bin/python` 不在
- 错在哪：事实对，但没有程序因此起不来。它不是拿来启动的，是 apport 自己读进来执行的一段代码。
- 证据：`usr/lib/python3/dist-packages/apport/report.py:352`。
- 怎么改：改条件，`usr/share/apport/package-hooks` 下的文件不算程序。alpine 的 `e2scrub`、`e2scrub_all` 成立。

### 三、说得不够准的

**raspios 的 9 条 SSH（8、9、10、11、12、13、45、46、65）。** 这块盘上 SSH 没有开：`multi-user.target.wants` 里没有 `ssh.service`，要等 `/boot/firmware/ssh` 出现才打开。句子没有说。按最严的读法，它们现在都不会发生；我没有算进 wrong，因为系统自带打开它的办法。建议前面加 `Once somebody turns the server on:`，或先看服务开没开。

| 第几种 | 哪里不准 | 建议 |
|---|---|---|
| 5 | 没说谁会启动它 | 加 `Only runit starts it, and runit is not installed.` |
| 9、64 | 用 aes-gcm、chacha20-poly1305 时根本不用 MAC | 加 `Only ciphers without a check of their own use it.` |
| 13（alpine） | 锁着的账号（`!`）只有钥匙还进不来 | 加 `once it is unlocked` |
| 15、92 | 每份配置都有 `CONFIG_INIT_STACK_ALL_ZERO=y`，忘了填的变量已经不会带出旧东西 | `What a call left there stays until it is written over; a call that reads past its own data gets it.` |
| 18 | 内核攒够以前不给，钥匙不会变弱，只会晚一点 | `Small systems can take longer at their first start until they can make their keys.` |
| 20（alpine） | 写的是旧名字 | 写 `CONFIG_KMALLOC_PARTITION_CACHES` |
| 24、107 | 开了也只查很粗的两样，改写过的表多半照样通过 | `One rough check of these lists is missing.` |
| 31 | 该像第 32 种那样提 Secure Boot（debian、ubuntu、fedora、rocky） | 加 `A machine with Secure Boot makes this kernel forbid most of it.` |
| 33、76 | 四块盘都没有能用的交换区，现在写不了 | 加 `There is no swap on this disk yet.` |
| 36 | ubuntu 的 `/etc/ufw/sysctl.conf` 其实写着 0，只是没有起作用；`net.ipv6.conf.all` 那一个本来就不起作用，IPv6 只看网卡自己的值 | 改成 `Nothing that is in use sets it`；IPv6 只报 default |
| 40 | 这些 .pyc 是从包里的 .py 做的，每个系统都有同样的钥匙 | 用第 41 种的那句话 |
| 55 | 只能挂在闪存芯片一类的设备上 | 加 `(from flash memory only)` |
| 56 | 设备要先说自己是磁盘，才许它读写内存 | `What is plugged in there and says it is a disk can …` |
| 57、84 | 驱动装入以后还要有人能挂载：root，或经 udisks2 的登录用户 | `Whoever gets to the machine and may mount can …` |
| 57（alpine） | 启动参数每次都装入它（`limine.conf:7`），modprobe.d 管不着 | 写明是启动参数装入的 |
| 59、80 | 不只启动器读 `/boot`，装内核的工具和 kdump 也读；alpine 上 umask=077，别人本来就进不去 | `Nothing is started from there; …` |
| 60 | 知道版本就能从公开的包里拿到同一个文件；“每次在不同的地方”要机器给一个随机的数才成立 | 加 `The package has the same file.` |
| 81、82 | 说轻了：root 没有密码，OpenWrt 又让空密码的 root 从 SSH 进来，不用猜；在控制台连名字也不用打 | `root has no password: whoever reaches port 22 is in.` |
| 85、90 | 发给程序的内存页一向是清空的 | `… can get to a program when the kernel forgets to fill what it hands over` |
| 101、103 | rpi-2712 只在 Pi 5、500、CM5 上用，那种处理器自己会拦 | 只列 rpi-v8 |
| 119、120 | `CONFIG_MODULE_SIG` 没有开，和第 118 种是同一个原因 | 只留第 118 种 |

### 四、有没有一整类靠不住

1. **“没有谁登记过”（42、43、62）靠不住。** 一共 472 个文件，455 个有出处。它认不出包的脚本复制的、或工具做出来的文件。先比内容，再报剩下的。
2. **SSH 这一类只看单独一项。** 没有看四样：服务开没开，第一次开机以后还收不收密码，账号锁没锁，旁边有没有别的设置已经管住。
3. **内核这一类，事实可靠，后果要看旁边。** 每一行配置我都对过，值没有错的，只有一处旧名字。后果出错都因为盘上另有东西：看门狗、备用内核、产生随机数的硬件、另一个没开的选项、不在盘上的驱动。
4. **驱动这一类，“在盘上、没有挡住”都对。** “谁都能用”“靠近就能碰到”要多看一步：真正干活的那几个模块在不在，有没有程序把它打开。
5. **私钥这一类可靠**，除了只有开头一行的那 4 处。它们都是试验或示范用的钥匙。

### 五、有意这样做的（on_purpose）

5、6（openwrt）、34、46、50（raspios）、57（alpine）、63、64、81、82、83、84、86、116。依据在 `judge.json`。有原话为证的几条：
- 64：`DEFAULT.pol` 写着 "SHA1 is allowed in HMAC where collision attacks do not matter"。
- 86：同一个文件的注释写着设成别的值 "will break programs"。
- 81：每次登录都提醒 "There is no root password defined on this device!"。

### 六、没有看到的，和做法上的说明

- 只看了拷贝，没有开机试过。
- 文档在拷贝里是空的，第 1、2、3、61 种的钥匙是拿同样大小的原文件或源码对的。
- fedora、rocky 的 rpm 库是空的，“没有包登记”只能按内容判断。
- ubuntu、fedora、raspios 的 `modules.alias` 是空的，驱动的名字是按另外三块盘和内核源码推出来的。
- `to-judge.json` 里有些条目不在 `unique.json` 里，我没有判。`/tmp/sk/out` 我看到了名字，没有打开。
- 上网 15 次。开头有几步我同时发了两三条读文件的命令，没有完全做到“一次一条”；没有编译，也没有整盘搜索。
