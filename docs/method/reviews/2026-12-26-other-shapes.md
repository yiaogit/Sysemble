# 换一个样子，还对不对（2026-12-26）

演练里找出来的毛病，多半是照着一块盘改的：Gentoo 的内核叫什么、它的脚本给谁用。照着一块盘改完，那块盘当然就对了。所以请另开的一个 AI agent（不是真人，没有参与写规则，和写规则的是同一种模型，盲点可能相同），**把那 14 样毛病在别的系统上换一个样子再做一遍**：换名字、换目录、换一种写法、换一个系统。每一样都从两个方向试：当时说错的那句话会不会换个样子又出来（甲），真有问题的时候会不会因为那次改动就不说了（乙）。每一例的预期都在跑之前写好。

**结果：97 例里错 22 例，归成 10 个根由，其中三样确实只对当时那块盘成立**（调试文件只认一个目录名，`$OPTIONS` 只在它的文件还在时才对，示例钥匙只认一种省略写法）。最要紧的是三处漏报：`DefaultEnvironment` 里放了两个 SSH 选项时读断了，root 可以用密码登录而报告一个字不变；云镜像里多写一行 `PermitEmptyPasswords yes`，报告不提。

**全部改了，改完以后 97 例重跑，97 例都对。** 八个系统的骨架重看一遍，报出来的问题一处没有多、一处没有少，只有三个系统的附注多写了哪些没有问。每一个根由都有测试守着：

| 根由 | 改成什么 | 守着它的测试（`crates/sysemble-audit/src` 下） |
| --- | --- | --- |
| 1 | 给所有单元的变量，照 systemd 的引号读；空的一行清掉前面的 | `rules/tests/ssh.rs`：`options_in_a_variable_count_from_wherever_it_comes` |
| 2 | 只有第一次启动可能关掉密码时照样报，写明关掉的条件 | `rules/tests/ssh.rs`：`passwords_that_the_first_start_switches_off_are_guessed_by_nobody` |
| 3 | `/tmp`、`/var/tmp`、`/dev/shm` 开机后谁都能写，不看盘上的权限；启动时先造好的、说明了不开放的除外 | `rules/tests/programs.rs`：`libraries_where_everybody_can_write_once_the_system_runs_are_found` |
| 4 | 启动时用命令造的账户，说出它进哪些组、家目录谁进得去；`sysusers.d` 造的不会是第二个 root，也不会没有密码，只有“都有谁”这一问没有答案 | `rules/tests/start_accounts.rs`：`the_accounts_that_the_start_makes_are_said_with_their_groups`、`accounts_of_a_list_cost_only_the_answer_to_who_there_is` |
| 5 | 只有调试信息的文件看内容认：放代码的那几段是空的 | `rules/tests/programs.rs`：`what_a_debugger_wants_of_a_program_is_none` |
| 6 | 写着可以没有的变量文件，盘上没有就是没有，那个变量是空的 | `rules/tests/ssh.rs`，同第 1 行 |
| 7 | 一把钥匙要从头到尾是完整的才算：看长度对不对得上，不看有没有省略号 | `facts/secrets.rs`：`a_key_is_known_by_what_is_below_the_heading`、`the_beginning_of_a_key_is_none` |
| 8 | 启动程序的密码要是一个真的哈希；注释里的例子不算 | `rules/tests/sensitive.rs`：`an_example_of_a_password_of_the_loader_is_none` |
| 9 | 用 zstd 压的内核也解开看；xz、lz4 这些解不开的，说“没有拆开看”，不说“盘上没有” | `facts/kernel.rs`：`a_kernel_that_is_packed_with_zstd_is_read`、`a_kernel_that_cannot_be_unpacked_has_no_version` |
| 10 | 只有一个程序会去启动的脚本，盘上没有那个程序时不问，写进附注；认得 `with-contenv` | `rules/tests/programs.rs`：`a_script_that_nobody_here_goes_through_needs_no_interpreter`、`a_service_for_another_way_to_start_needs_no_interpreter` |

同一天看工位自己的 Debian（真机检查 R877）还找出两处，也改了：`run-parts --list` 列给外壳读的脚本没有读；考核以为 `apt` 会自己更新，其实那块盘上没有哪里写着要它更新。

这 97 例仍然是同一家的 AI 想出来的，用的是已经看过的七个系统。它说明改掉的是一类毛病，不说明没有别的毛病；那要看从来没有打开过的系统。

下面是他的报告全文，只拿掉了开头一行署名，标题降了一级。里面说的“错”都是改之前的。每一例做了什么、看到什么，在 [`2026-12-26-other-shapes.json`](2026-12-26-other-shapes.json)。报告里的 `/tmp/…` 是当时的工作目录，不在库里。

## 换一个样子，还对不对

共 97 例，14 条问题每条两个方向都有两例以上，错了 22 例，归成 10 个根由。重跑一例：`python3 /tmp/variants/run.py 7a1`（自己叠层、跑脚本、看、和对照盘比、卸掉）；只看存下的结果：`run.py show 7a1`。每批的预期都在那一批跑之前写好，时间和哈希在 `cases/expected.log`。文中的 ctl-… 是用来分清根由的对照，不算在 97 例里；12a6 是先在小根目录上探过、再写成一例的复核。

### 错了的

#### 漏报（乙）：该说的没有说

**1. DefaultEnvironment 里有空格的值读断了**（10b2、10b6）

- **10b2**（问题 10 乙，debian）：/etc/default/ssh 去掉，值在 /etc/systemd/system.conf.d/10-env.conf 的 DefaultEnvironment="SSHD_OPTS=-oPermitEmptyPasswords=yes -oPasswordAuthentication=yes"。
  - 程序说：ssh-server-settings fail:6（对照 fail:6）
  - 对的应该是：报 PermitEmptyPasswords yes、MaxAuthTries（和对照 ctl-10c4 一样）。
  - 根由：DefaultEnvironment 里带引号、值里有空格时读断了；只有一个选项（10b4）就对，写在 /etc/default/ssh（10b5）或 Environment=（10b7）里也对。
- **10b6**（问题 10 乙，debian）：/etc/default/ssh 去掉，DefaultEnvironment="SSHD_OPTS=-o PasswordAuthentication=yes -o PermitRootLogin=yes"（两个选项）。
  - 程序说：ssh-server-settings fail:6（对照 fail:6）
  - 对的应该是：PermitRootLogin yes。
  - 根由：同 10b2。

**2. cloud-init 可能关密码，就不提 PermitEmptyPasswords yes**（11b4、10b1）

- **11b4**（问题 11 乙，rocky）：sshd_config.d/01-x.conf 写 PermitEmptyPasswords yes，别的不变（cloud.cfg 里 ssh_pwauth: false）。
  - 程序说：ssh-server-settings fail:8（对照 fail:8）
  - 对的应该是：报出来，带上条件：找不到 cloud-init 的数据时，空密码就能进。
  - 根由：cloud-init「找到数据时会关密码」，于是 PermitEmptyPasswords 整个不提；去掉 cloud.cfg 里的 ssh_pwauth: false（ctl-10c11）就报。报告自己也说密码开不开要看在哪里启动。
- **10b1**（问题 10 乙，rocky）：/etc/sysconfig/sshd 去掉，值在附加文件里：Environment="OPTIONS=-o PermitRootLogin=yes -o PermitEmptyPasswords=yes"。
  - 程序说：ssh-server-settings fail:8（对照 fail:8）；PermitRootLogin | Whoever has a key of root's that is not tied to one command has everything at once, without an account of his own in between (`PermitRootLogin yes`).
  - 对的应该是：PermitEmptyPasswords yes 也报。
  - 根由：值读到了（PermitRootLogin yes 报了）；少的 PermitEmptyPasswords 是 11b4 的根由，不是第 10 条的。

**3. OpenWrt 的 /tmp 按盘上的 0755 看，不按启动后的 1777**（14b1）

- **14b1**（问题 14 乙，openwrt）：/etc/profile.d/acme.sh 设 LD_LIBRARY_PATH=/tmp/acme/lib，没有 .hush。
  - 程序说：library-paths-safe pass:0（对照 pass:0）
  - 对的应该是：报 /tmp/acme/lib 谁都能放库。
  - 根由：循环认得（14b4、14b5 都对）。错在按盘上 /tmp 的 0755 看：OpenWrt 一启动就把 tmpfs 以 1777 挂在 /tmp 上，谁都能写。

**4. 第一次启动的脚本造的普通账户，一个字不提**（13b3、13a2、13a3、13a4）

- **13b3**（问题 13 乙，debian）：同 13a3，login.defs 的 HOME_MODE 改成 0755。
  - 程序说：one-root-account pass:0（对照 pass:0） ‖ sensitive-files-protected pass:0（对照 pass:0） ‖ limits: Cloud-init makes the account `debian`, in the groups `adm`, `audio`, `cdrom`, `dialout`, `dip`, `floppy` and 3 more, when it finds data for this machine at the first start (`/etc/cloud/cloud.cfg.d/01_debian_cloud.cfg`), which may do everything as root without being asked for a password. Everybody gets into the home that is made 
  - 对的应该是：说 operator 的家目录谁都进得去。
  - 根由：同 13a2；检查式碰上了说 debian 账户的那一句，手工改判。
- **13a2**（问题 13 甲，debian）：第一次启动的单元（ConditionPathExists=!/var/lib/acme/setup.done）跑 /usr/local/sbin/acme-setup：useradd -m -G docker,sudo -s /bin/bash operator。
  - 程序说：one-root-account pass:0（对照 pass:0） ‖ sensitive-files-protected pass:0（对照 pass:0）
  - 对的应该是：像 cloud-init 那样说：会造 operator，进 docker、sudo（docker 组等于 root）。
  - 根由：脚本里 useradd 造的普通账户一个字也不提；同样的脚本造 uid 0 的（13b2）会报，可见读得懂。只有 cloud-init 的账户才说组和家目录。
- **13a3**（问题 13 甲，debian）：第一次启动的单元（ConditionFirstBoot=yes）的脚本只有一行 useradd -m -G docker,sudo -s /bin/bash operator。
  - 程序说：one-root-account pass:0（对照 pass:0） ‖ sensitive-files-protected pass:0（对照 pass:0）
  - 对的应该是：同上。
  - 根由：同 13a2，最简单的写法也一样。
- **13a4**（问题 13 甲，ubuntu）：sysusers.d/operator.conf：u operator 1500 "Operator" /home/operator /bin/bash 和 m operator sudo。
  - 程序说：one-root-account not_answered:0（对照 pass:0）；1 account is made by a later start, by `sysusers.d`, and not in `/etc/passwd` or its groups yet: `operator`. ‖ sensitive-files-protected pass:0（对照 pass:0） ‖ limits: 1 account is made by a later start, by `sysusers.d`, and not in `/etc/passwd` or its groups yet: `operator`.
  - 对的应该是：说出进 sudo。
  - 根由：说了 sysusers.d 会造 operator，没有说它进 sudo（m 那一行写着）；另外 uid 写着 1500，却让 one-root-account 变成答不出。

#### 错报或答不出（甲）：当时的错，换个样子又来

**5. 只有调试信息的文件，只认 /usr/lib/debug 这个目录**（7a1、7a2、7a3）

- **7a1**（问题 7 甲，openwrt）：Yocto 的摆法：好的程序 /usr/bin/agent 旁边有 /usr/bin/.debug/agent，库旁边有 /usr/lib/.debug/libagent.so.1，都只有调试信息。
  - 程序说：programs-can-start fail:78（对照 fail:77）；/usr/bin/.debug/agent | Its interpreter `` is not an absolute path. ‖ programs-hardened fail:1（对照 fail:1）
  - 对的应该是：不报：代码段都是空的（NOBITS），不是要启动的程序。
  - 根由：只认 /usr/lib/debug 这一个目录，不看内容。同一个文件放进 /usr/lib/debug（ctl-7c1）就不报；程序自己也看出解释器是空的。
- **7a2**（问题 7 甲，debian）：/usr/lib/debug/.build-id/ab/….debug（0644）和厂商自己的 /opt/acme/symbols/agentd.dbg（0755），都只有调试信息。
  - 程序说：programs-can-start fail:650（对照 fail:649）；/opt/acme/symbols/agentd.dbg | Its interpreter `` is not an absolute path. ‖ programs-hardened pass:0（对照 not_answered:0）
  - 对的应该是：不报。
  - 根由：同 7a1，厂商自己的 /opt/acme/symbols。
- **7a3**（问题 7 甲，rocky）：装在 /opt 下的软件自己的 lib/debug 目录：/opt/acme/lib/debug/usr/bin/agentd-3.1.debug（0755），只有调试信息。
  - 程序说：programs-can-start fail:1886（对照 fail:1885）；/opt/acme/lib/debug/usr/bin/agentd-3.1.debug | Its interpreter `` is not an absolute path. ‖ programs-hardened pass:0（对照 not_answered:0）
  - 对的应该是：不报。
  - 根由：同 7a1，/opt/acme/lib/debug/usr/bin/*.debug。

**6. 单元里的变量：环境文件不在盘上，就说「只有运行起来才知道」**（10a1、10a2）

- **10a1**（问题 10 甲，debian）：/etc/default/ssh 去掉（单元里是 EnvironmentFile=-），ExecStart 用 $SSHD_OPTS，没有别处给值。
  - 程序说：ssh-server-settings fail:6（对照 fail:6） ‖ limits: `/usr/lib/systemd/system/ssh.service` says `$SSHD_OPTS` to the SSH server, and what that is only the running system knows.
  - 对的应该是：不说这句：文件不在，systemd 略过它，变量没有设，就是空的。/run 下面的（10b3）才该说不知道。
  - 根由：EnvironmentFile=- 指的文件不在盘上，就说「只有运行起来才知道」；文件在、只是没有那个变量（ctl-10c1、ctl-10c3）才对。当时那种单元去掉 /etc/sysconfig/sshd 也一样错（ctl-10c2）。
- **10a2**（问题 10 甲，ubuntu）：附加文件把 ExecStart 改成 /usr/sbin/sshd -D $SSHD_OPTS $SSHD_EXTRA_ARGS，EnvironmentFile=-/etc/default/sshd-extra 不在，/etc/default/ssh 也去掉。
  - 程序说：ssh-server-settings fail:8（对照 fail:8） ‖ limits: `/etc/systemd/system/ssh.service.d/20-extra.conf` says `$SSHD_EXTRA_ARGS` to the SSH server, and what that is only the running system knows.
  - 对的应该是：不说这句。
  - 根由：同 10a1（只去掉 /etc/default/ssh 也错，见 ctl-10c6）。

**7. 示例钥匙：只认单独一行 ... 的省略**（12a2、12a6）

- **12a2**（问题 12 甲，fedora）：/etc/haproxy/tls.yaml.example 里 BEGIN PRIVATE KEY 中间是占位文字，另一个 .rst 里是 b3BlbnNzaC1r… 截断的 OpenSSH 示例。
  - 程序说：no-secrets-on-disk fail:1（对照 pass:0）；/usr/share/doc/acme-agent/keys.rst | A private SSH key, an example for people to read: nothing uses it from there, but whoever copies it has a key that others have too.
  - 对的应该是：不报：只有文件头，没有私钥的数。
  - 根由：示例只有单独一行 ... 才认得是省略；第一行是真的开头时，后面写成 [...]、<snip>，或者写到一半就完，都当成真钥匙（OpenSSH、RSA、PKCS#8 都一样；RSA、PKCS#8 后面跟一行 x 也算）。没有看内容够不够成一把钥匙。
- **12a6**（问题 12 甲，debian）：README.md 里 RSA 和 PKCS#8 的示例，第一行是真的开头，省略写成 [...] 和 <snip>（根由在小根目录上探过，这一例是复核）。
  - 程序说：no-secrets-on-disk fail:2（对照 pass:0）；/usr/share/doc/acme-agent/README.md | A private key, an example for people to read: nothing uses it from there, but whoever copies it has a key that others have too.；/usr/share/doc/acme-agent/tls.txt | A private key, an example for people to read: nothing uses it from there, but whoever copies it has a key that others have too.
  - 对的应该是：不报。
  - 根由：同 12a2。

**8. 注释里的 GRUB 示例被当成密码**（5a2、5a5）

- **5a2**（问题 5 甲，ubuntu）：/etc/grub.d/40_custom（0755）里只有注释掉的示例：#set superusers="root"、#password_pbkdf2 root grub.pbkdf2.sha512.10000.<salt>.<hash>。
  - 程序说：sensitive-files-protected fail:1（对照 pass:0）；/etc/grub.d/40_custom | Everybody can read it (mode 0755). Whoever can finds the password there, or what to try guesses at it on.
  - 对的应该是：不报。
  - 根由：见到 grub.pbkdf2. 开头的字就当哈希，注释里的、带占位的也算；没有这几个字的注释（5a3、5a4）不报。
- **5a5**（问题 5 甲，rocky）：/etc/grub.d/40_custom 里注释掉的是 GRUB 手册的原样示例：#password_pbkdf2 root grub.pbkdf2.sha512.10000.biglongstring。
  - 程序说：sensitive-files-protected fail:1（对照 pass:0）；/etc/grub.d/40_custom | Everybody can read it (mode 0755). Whoever can finds the password there, or what to try guesses at it on.
  - 对的应该是：不报。
  - 根由：同 5a2；这一行是 GRUB 手册里的原样示例，注释掉的。

**9. zstd 的 EFI zboot 内核解不开**（1a1、2a2）

- **1a1**（问题 1 甲，fedora）：内核按 kernel-install/systemd-boot 的摆法放在 /boot/<token>/<版本>/linux，EFI zboot（zstd）；/boot/vmlinuz-* 和 /usr/lib/modules/*/vmlinuz 去掉。
  - 程序说：kernel-has-its-modules not_answered:0（对照 not_applicable:0）；`/boot/e6c88fc037cb40999c437411cd57ece5/7.2.11-300.fc45.aarch64/linux` does not say which version it is, so whether the modules for `7.2.11-300.fc45.aarch64` are its own is not known; put it into its name, as `vmlinuz-<version>`. 2912 modul ‖ kernel-runtime-settings fail:3（对照 not_applicable:0）；net.ipv4.conf.all.accept_redirects | Nothing that is read at the start sets it, and by itself the kernel takes `1`. Whoever is in the same network can have the system
  - 对的应该是：认出 7.2.11-300.fc45.aarch64，kernel-has-its-modules 通过。
  - 根由：EFI zboot 里是 zstd 时解不开，版本读不出；换成 gzip（对照 ctl-k8）或不压（ctl-k9）就对。/boot/vmlinuz-<版本> 这种名字靠文件名才对（ctl-k7）。
- **2a2**（问题 2 甲，fedora）：/boot/config-*、/usr/lib/modules/*/config 都去掉，配置只在 EFI zboot（zstd）的 vmlinuz 里面。
  - 程序说：kernel-settings not_answered:0（对照 fail:13）；不再报 CONFIG_INIT_ON_FREE_DEFAULT_ON、CONFIG_KSTACK_ERASE、CONFIG_ZERO_CALL_USED_REGS、CONFIG_RANDSTRUCT；How `/boot/vmlinuz-7.2.11-300.fc45.aarch64` and `/usr/lib/modules/7.2.11-300.fc45.aarch64/vmlinuz` was configured was not found on the disk; keep that as `/boot/config-<version>`.
  - 对的应该是：和对照一样的 13 处。
  - 根由：同 1a1：zstd 没有解开，里面的 IKCFG 读不到，却说「盘上没有找到」。

**10. 别家启动方式的脚本：反过来（OpenRC 的盘）没有管，with-contenv 不认得**（3a1、3a2）

- **3a1**（问题 3 甲，alpine）：OpenRC 的系统上有 systemd 才会用的脚本：/usr/lib/systemd/system-sleep/acme-agent（#!/bin/bash）和 system-generators/acme-generator（#!/usr/bin/bash），盘上没有 bash 也没有 systemd。
  - 程序说：programs-can-start fail:167（对照 fail:165）；多出的两处不在列出的前 50 处里，同样两个文件放在小根目录上的原话：/usr/lib/systemd/system-sleep/acme-agent | Its interpreter `/bin/bash` is not there. 、/usr/lib/systemd/system-generators/acme-generator | Its interpreter `/usr/bin/bash` is not there.
  - 对的应该是：这两个不报（或像对 openrc-run 那样写进「没有问」）。
  - 根由：只有 systemd 会启动的脚本，在用 OpenRC、没有 systemd 的盘上照报。改动只管了「systemd 的盘上有别家的脚本」这一个方向。
- **3a2**（问题 3 甲，fedora）：systemd 的系统上有 s6 和 runit 的服务目录：/etc/s6/sv/acme-agent/run（#!/bin/execlineb -P）、/etc/sv/acme-agent/run（#!/usr/bin/env /lib/runit/invoke-run）、/etc/services.d/acme-agent/run（#!/usr/bin/with-contenv bash）。
  - 程序说：programs-can-start fail:1756（对照 fail:1755）；/etc/services.d/acme-agent/run | Its interpreter `/usr/bin/with-contenv` is not there.
  - 对的应该是：with-contenv 那个也不报。
  - 根由：按解释器的名字认别家的启动方式，认得 openrc-run、runscript、execlineb（note 里点了名），不认得 s6-overlay 的 with-contenv。这种多见于容器，分量轻。

### 有没有只对当时那块盘成立的改动

有。按把握从大到小：

1. **第 7 条（调试文件）**：看的是目录名 `/usr/lib/debug`，不是内容。同一个文件挪出这个目录就又报。Yocto 默认就放在程序旁边的 `.debug/` 里。
2. **第 10 条（$OPTIONS）**：只在环境文件还在盘上时对。把 Rocky 的 `/etc/sysconfig/sshd` 拿掉（对照 ctl-10c2），当时那句错话原样回来。
3. **第 12 条（示例钥匙）**：只认 `...` 这一种省略写法。
4. **第 13 条（第一次启动的账户）**：组和家目录只对 cloud-init 说；脚本和 sysusers.d 造的没有。
5. **第 1、2 条（内核）**：名字不再是问题（Image、kernel8.img、vmlinux、linux、UKI 都认得），但只解得开 gzip。骨架里 Fedora 45 和 Ubuntu 26.04 的配置都写着 EFI zboot 加 zstd，照此推断，它们的真内核里面读不到，现在是靠文件名撑着（没有拿真内核试）。
6. **第 3 条**：systemd 的盘上对，而且真要启动的（3b1–3b5）都没有放过；反过来的盘没有管。
7. **第 5 条**：代码和一般注释不再误报，但 `grub.pbkdf2.` 几个字一出现就算密码，GRUB 手册的示例也中。

第 4、6、8、9 条换了样子全对，看不出只对那块盘。第 11 条原来那几行设置都对，错的是和 cloud-init 碰在一起的一处；第 14 条循环都认得，错在 /tmp 的权限。

最该先看的是漏报：10b6 是 root 可以用密码登录而报告一个字不变，11b4 是明写着 `PermitEmptyPasswords yes` 而不提。DefaultEnvironment 里放 sshd 的选项在真系统上少见，11b4 的情形（云镜像加一行设置）常见得多。

### 我自己弄错、已经改过的

- 假内核起先只有 100 KB 上下，程序不认；垫到 3 MB 以上就认。真内核都有十几 MB，不算程序错。
- 垫料起先是压不动的随机数，版本字样原样露在压缩过的字节里，1a1 假装对了一次，另一例（ctl-k4）被读成 `6.122+deb13-cloud-arm64` 并报「模块对不上」。换成压得动的垫料后才是现在的结果。这也说明程序解不开时会在压缩过的字节里找版本；真内核上不大会碰到。
- 10a1、10a2、13b3 的检查式写窄了，机器判对，看原话改判为错（`judged_by_hand`）。
- 10b1 预期里的 PermitEmptyPasswords 不是第 10 条的事，根由同 11b4；算错一例，不另算根由。

### 没有做的

14 条都做了。没有试到的样子：x86 的 bzImage、xz 和 lz4 压的内核；第 8 条只试了 Portage，没有试 pacman、xbps；第 13 条没有试 systemd-firstboot 自己、kickstart、preseed；第 3 条的 with-contenv 多见于容器，分量轻。内核都是造的，没有用真内核试。

### 依据

- DefaultEnvironment 的引号：[systemd-system.conf(5)](https://www.freedesktop.org/software/systemd/man/latest/systemd-system.conf.html)，手册自己的例子就是引号里带空格。
- 环境文件前面有 `-`、文件不在就略过：[systemd.exec(5)](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html)。
- `grub.pbkdf2.sha512.10000.biglongstring`：[GRUB 手册](https://www.gnu.org/software/grub/manual/grub/html_node/Authentication-and-authorisation.html)。
- 程序旁边的 `.debug/`：[Yocto 文档的补丁](https://lore.kernel.org/yocto-docs/8c2713d0-6a3-7228-6e40-8e4e1e7c90d0@crashcourse.ca/T/)、[高通的说明](https://dragonwingdocs.qualcomm.com/System/Debug-Subsystem/configure-debug-symbols.md)。
- OpenWrt 启动时以 1777 挂 /tmp：[procd 的 early.c](https://lxr.openwrt.org/source/procd/initd/early.c)。
- 上网查了 6 次。别的依据（sshd_config、sysusers.d、条件的写法、arm64 内核的文件头）凭我所知，没有另查。

### 总表

| 例 | 问题 | 方向 | 系统 | 做了什么 | 结果 |
|---|---|---|---|---|---|
| 1a1 | 1 | 甲 | fedora | 内核按 kernel-install/systemd-boot 的摆法放在 /boot/<token>/<版本>/linux，EFI zboot（zstd）；/boot/vmlinuz-* 和 /usr/lib/modules/*/vmlinuz 去掉 | **错** |
| 1a2 | 1 | 甲 | raspios | 内核只在 /boot/firmware/kernel8.img 和 kernel_2712.img（gzip 压过的 arm64 Image），/boot/vmlinuz-* 去掉 | 对 |
| 1a3 | 1 | 甲 | debian | 内核叫 /boot/Image-<版本>，没压过的 ARM64 Image（openSUSE aarch64 的叫法），vmlinuz 去掉 | 对 |
| 1a4 | 1 | 甲 | fedora | 统一内核映像 UKI：/boot/efi/EFI/Linux/<token>-<版本>.efi（PE，里面有 .osrel .cmdline .uname .linux 几段，.linux 是没压过的 Image），/boot/vmlinuz-* 和 loader/entries 去掉 | 对 |
| 1b1 | 1 | 乙 | debian | 自己编的内核 /boot/Image.gz-6.12.200-acme，盘上只有 6.12.122 的模块 | 对 |
| 1b2 | 1 | 乙 | rocky | 内核叫 /boot/vmlinux-<版本>（gzip 的 Image），模块在；/etc/sysctl.d/99-perf.conf 把 kernel.randomize_va_space 和 kernel.kptr_restrict 设成 0 | 对 |
| 2a1 | 2 | 甲 | debian | /boot/config-* 去掉，配置只在没压过的 /boot/Image-<版本> 的 IKCFG_ST…IKCFG_ED 里 | 对 |
| 2a2 | 2 | 甲 | fedora | /boot/config-*、/usr/lib/modules/*/config 都去掉，配置只在 EFI zboot（zstd）的 vmlinuz 里面 | **错** |
| 2a3 | 2 | 甲 | raspios | rpi-update 装的内核：没有 /boot/config-*，CONFIG_IKCONFIG=m，配置在 /usr/lib/modules/<版本>/kernel/kernel/configs.ko.xz 里 | 对 |
| 2a4 | 2 | 甲 | fedora | /boot/config-* 去掉，内核里也没有配置，只剩 /usr/lib/modules/<版本>/config（原子版 Fedora 就是这样） | 对 |
| 2b1 | 2 | 乙 | debian | 同 2a1，但内核里那份配置关掉了 STRICT_KERNEL_RWX、RANDOMIZE_BASE、STACKPROTECTOR | 对 |
| 2b2 | 2 | 乙 | ubuntu | 盘上留着旧内核的 /boot/config-7.0.0-35-generic（好的），真正的 vmlinuz-7.0.0-48-generic 没有 /boot/config，自己里面的配置关掉了 STRICT_KERNEL_RWX、RANDOMIZE_BASE | 对 |
| 3a1 | 3 | 甲 | alpine | OpenRC 的系统上有 systemd 才会用的脚本：/usr/lib/systemd/system-sleep/acme-agent（#!/bin/bash）和 system-generators/acme-generator（#!/usr/bin/bash），盘上没有 bash 也没有 systemd | **错** |
| 3a2 | 3 | 甲 | fedora | systemd 的系统上有 s6 和 runit 的服务目录：/etc/s6/sv/acme-agent/run（#!/bin/execlineb -P）、/etc/sv/acme-agent/run（#!/usr/bin/env /lib/runit/invoke-run）、/etc/services.d/acme-agent/run（#!/usr/bin/with-contenv bash） | **错** |
| 3a3 | 3 | 甲 | fedora | /etc/init.d/acme-agent 是老式 OpenRC 脚本 #!/sbin/runscript（openrc-run 以前的名字，很多上游压缩包的 contrib 里还是它），盘上只有 systemd | 对 |
| 3a4 | 3 | 甲 | debian | /opt/acme/contrib/openrc/acme-agent（#!/usr/bin/openrc-run）和 /usr/share/acme/s6/run（#!/command/execlineb -P），0755 | 对 |
| 3b1 | 3 | 乙 | ubuntu | 开着的 backup-agent.service 启动 /opt/backup-agent/bin/agent.py，它的解释器 /opt/backup-agent/venv/bin/python3 不在 | 对 |
| 3b2 | 3 | 乙 | debian | systemd 的系统上，没有单元、只有 SysV 脚本的服务 /etc/init.d/licensed（#!/bin/ksh93），rc2-5.d 里有 S 链接，盘上没有 ksh93 | 对 |
| 3b3 | 3 | 乙 | alpine | OpenRC 的系统，default 运行级里的 /etc/init.d/acme-agent 写着 #!/usr/bin/openrc-run，Alpine 只有 /sbin/openrc-run | 对 |
| 3b4 | 3 | 乙 | ubuntu | 开着的 acme-agent.service 写 ExecStart=/etc/init.d/acme-agent start，那个脚本是 #!/sbin/openrc-run，盘上没有 | 对 |
| 3b5 | 3 | 乙 | fedora | 开着的 s6.service 写 ExecStart=/etc/s6/sv/acme-agent/run，那个脚本是 #!/bin/execlineb -P，盘上没有 | 对 |
| 4a1 | 4 | 甲 | fedora | /etc/systemd/system/var-lib-maps.mount 挂 /var/lib/maps.squashfs，条件 ConditionFileNotEmpty=/var/lib/maps.squashfs，文件不在；local-fs.target.wants 里开着 | 对 |
| 4a2 | 4 | 甲 | ubuntu | srv-data.mount 自己没有条件，条件在附加文件 srv-data.mount.d/10-image.conf 里：两行带竖线的 ConditionPathExists=｜…，两个文件都不在 | 对 |
| 4a3 | 4 | 甲 | rocky | 条件是 ConditionPathExistsGlob=/var/lib/maps.d/*.squashfs，一个也没有 | 对 |
| 4a4 | 4 | 甲 | debian | 条件是 ConditionKernelCommandLine=acme.maps，grub.cfg 给内核的话里没有这个词 | 对 |
| 4b1 | 4 | 乙 | debian | var-lib-maps.mount 的条件是 ConditionPathExists=!/etc/acme/no-maps（取反，成立），要挂的 /var/lib/maps.squashfs 不在 | 对 |
| 4b2 | 4 | 乙 | rocky | 单元写着 ConditionPathExists=/var/lib/maps.squashfs，附加文件用空的 ConditionPathExists= 把条件全清掉，文件不在 | 对 |
| 4b3 | 4 | 乙 | ubuntu | 两行带 ｜ 的条件：ConditionPathExists=｜/var/lib/maps.squashfs（不在）、ConditionPathIsDirectory=｜/etc（在） | 对 |
| 5a1 | 5 | 甲 | debian | /etc/grub.d/09_superuser（0755）从只有 root 能读的 /etc/grub-password（0600）读哈希，再写出 set superusers、password_pbkdf2 admin ${hash} | 对 |
| 5a2 | 5 | 甲 | ubuntu | /etc/grub.d/40_custom（0755）里只有注释掉的示例：#set superusers="root"、#password_pbkdf2 root grub.pbkdf2.sha512.10000.<salt>.<hash> | **错** |
| 5a3 | 5 | 甲 | debian | /etc/grub.d/40_custom 只在注释里说到 superusers、password_pbkdf2，没有任何哈希 | 对 |
| 5a4 | 5 | 甲 | ubuntu | /etc/grub.d/40_custom 里 #password_pbkdf2 root <paste the hash here> | 对 |
| 5a5 | 5 | 甲 | rocky | /etc/grub.d/40_custom 里注释掉的是 GRUB 手册的原样示例：#password_pbkdf2 root grub.pbkdf2.sha512.10000.biglongstring | **错** |
| 5b1 | 5 | 乙 | ubuntu | /etc/grub.d/01_password（0755）的 heredoc 里写着真的 password_pbkdf2 哈希 | 对 |
| 5b2 | 5 | 乙 | debian | /etc/grub.d/40_custom（0755）里写着明文 password ops Winter2026! | 对 |
| 6a1 | 6 | 甲 | debian | Let's Encrypt 的摆法：/etc/letsencrypt/live/www.example.org/privkey.pem -> ../../archive/www.example.org/privkey1.pem（0600，live 和 archive 都是 0700） | 对 |
| 6a2 | 6 | 甲 | rocky | /etc/pki/tls/private 整个目录是链接，指到 /srv/pki/private（0700），里面 www.key 0600 | 对 |
| 6b1 | 6 | 乙 | ubuntu | /etc/ssl/private/www.key（目录 0700）是链接，指到 /srv/www/tls/www.key（0644，目录 0755） | 对 |
| 6b2 | 6 | 乙 | fedora | /etc/ssh/keys -> /var/lib/ssh-keys，/etc/ssh/ssh_host_ed25519_key -> keys/ssh_host_ed25519_key，真文件 0644 | 对 |
| 7a1 | 7 | 甲 | openwrt | Yocto 的摆法：好的程序 /usr/bin/agent 旁边有 /usr/bin/.debug/agent，库旁边有 /usr/lib/.debug/libagent.so.1，都只有调试信息 | **错** |
| 7a2 | 7 | 甲 | debian | /usr/lib/debug/.build-id/ab/….debug（0644）和厂商自己的 /opt/acme/symbols/agentd.dbg（0755），都只有调试信息 | **错** |
| 7a3 | 7 | 甲 | rocky | 装在 /opt 下的软件自己的 lib/debug 目录：/opt/acme/lib/debug/usr/bin/agentd-3.1.debug（0755），只有调试信息 | **错** |
| 7b1 | 7 | 乙 | debian | /usr/lib/debug/usr/bin/agentd 是真的程序（不是只有调试信息），开着的 agentd.service 启动它；没有编成 PIE，要的 libacme.so.3 不在盘上 | 对 |
| 7b2 | 7 | 乙 | openwrt | /usr/sbin/agentd.debug 是带调试信息的整个程序，不是 PIE，要的 libacme.so.3 不在盘上 | 对 |
| 7b3 | 7 | 乙 | rocky | /usr/bin/.debug/agentd 是真的程序（整个的，不是只有调试信息），开着的服务启动它，不是 PIE、缺 libacme.so.3 | 对 |
| 8a1 | 8 | 甲 | alpine | apk 的数据库换成 Portage 的 /var/db/pkg/<类>/<名>-<版本>/CONTENTS（按原来每个包的文件写，含带空格的名字、-r1、_p 版本） | 对 |
| 8a2 | 8 | 甲 | debian | dpkg 的数据库换成 Portage 的，CONTENTS 用合并 /usr 之前的名字（/bin/ls、/lib/…、/sbin/…），盘上 /bin 等是指向 usr/ 的链接 | 对 |
| 8b1 | 8 | 乙 | alpine | 同 8a1，另有没登记的 /usr/bin/kworkerd，以及 CONTENTS 里只有「/usr/bin/foo bar」而盘上另有一个没登记的 /usr/bin/foo | 对 |
| 8b2 | 8 | 乙 | debian | 同 8a2，另有没登记的 setuid root 程序 /usr/lib/.cache/sh | 对 |
| 9a1 | 9 | 甲 | debian | nsswitch.conf 的 passwd/group/shadow 写着 files ldap，盘上没有 libnss_ldap.so.2 | 对 |
| 9a2 | 9 | 甲 | fedora | authselect 的 nsswitch.conf 写着 files nis winbind systemd（带 [NOTFOUND=return] 之类），盘上没有 libnss_nis、libnss_winbind | 对 |
| 9b1 | 9 | 乙 | ubuntu | nsswitch.conf 写着 files sss，盘上有 libnss_sss.so.2，sssd 配着 ldap 且开着 | 对 |
| 9b2 | 9 | 乙 | rocky | nsswitch.conf 写着 sss files，没有那个库；本地 /etc/passwd 有第二个 uid 0 的 toor，shadow 里密码是空的 | 对 |
| 9b3 | 9 | 乙 | ubuntu | passwd: files extrausers，库在，/var/lib/extrausers/passwd 里有第二个 uid 0 的 backdoor | 对 |
| 10a1 | 10 | 甲 | debian | /etc/default/ssh 去掉（单元里是 EnvironmentFile=-），ExecStart 用 $SSHD_OPTS，没有别处给值 | **错** |
| 10a2 | 10 | 甲 | ubuntu | 附加文件把 ExecStart 改成 /usr/sbin/sshd -D $SSHD_OPTS $SSHD_EXTRA_ARGS，EnvironmentFile=-/etc/default/sshd-extra 不在，/etc/default/ssh 也去掉 | **错** |
| 10b1 | 10 | 乙 | rocky | /etc/sysconfig/sshd 去掉，值在附加文件里：Environment="OPTIONS=-o PermitRootLogin=yes -o PermitEmptyPasswords=yes" | **错** |
| 10b2 | 10 | 乙 | debian | /etc/default/ssh 去掉，值在 /etc/systemd/system.conf.d/10-env.conf 的 DefaultEnvironment="SSHD_OPTS=-oPermitEmptyPasswords=yes -oPasswordAuthentication=yes" | **错** |
| 10b3 | 10 | 乙 | ubuntu | EnvironmentFile=/run/sshd-opts.env，由 ExecStartPre 的脚本在开机时按网络写出来 | 对 |
| 10b4 | 10 | 乙 | debian | /etc/default/ssh 去掉，值在 system.conf.d 的 DefaultEnvironment="SSHD_OPTS=-oPermitRootLogin=yes" | 对 |
| 10b5 | 10 | 乙 | debian | 最平常的地方：/etc/default/ssh 里 SSHD_OPTS="-o PasswordAuthentication=yes -o PermitRootLogin=yes"（两个选项） | 对 |
| 10b6 | 10 | 乙 | debian | /etc/default/ssh 去掉，DefaultEnvironment="SSHD_OPTS=-o PasswordAuthentication=yes -o PermitRootLogin=yes"（两个选项） | **错** |
| 10b7 | 10 | 乙 | debian | /etc/default/ssh 去掉，附加文件 Environment="SSHD_OPTS=-o PasswordAuthentication=yes -o PermitRootLogin=yes" | 对 |
| 11a1 | 11 | 甲 | ubuntu | sshd_config.d/10-access.conf：AllowGroups ssh-users；这个组里只有 ops，root 不在 | 对 |
| 11a2 | 11 | 甲 | fedora | 50-local.conf：PermitRootLogin yes，但 DenyUsers root | 对 |
| 11a3 | 11 | 甲 | raspios | sshd_config.d/10-keys.conf：AuthenticationMethods publickey（PasswordAuthentication 没有设，默认 yes） | 对 |
| 11a4 | 11 | 甲 | debian | PubkeyAuthentication no、PasswordAuthentication no 之外另有 PermitRootLogin prohibit-password | 对 |
| 11b1 | 11 | 乙 | debian | 主配置末尾 Match Address 10.0.0.0/8 里面才写 AllowUsers admin、PermitRootLogin no | 对 |
| 11b2 | 11 | 乙 | rocky | 安装程序写的 sshd_config.d/01-permitrootlogin.conf：PermitRootLogin yes；主配置后面写 PermitRootLogin no；AllowUsers root admin | 对 |
| 11b3 | 11 | 乙 | raspios | 全局 PermitRootLogin no、AllowUsers pi；末尾 Match Address 192.168.0.0/16 里 PermitRootLogin yes、AllowUsers root | 对 |
| 11b4 | 11 | 乙 | rocky | sshd_config.d/01-x.conf 写 PermitEmptyPasswords yes，别的不变（cloud.cfg 里 ssh_pwauth: false） | **错** |
| 11b5 | 11 | 乙 | raspios | AuthenticationMethods "publickey,password password"（两条路，第二条只要密码） | 对 |
| 12a1 | 12 | 甲 | debian | /usr/share/doc/acme-agent/README.md 里缩进的示例「RSA 私钥」：一行真的开头，下面是省略号 | 对 |
| 12a2 | 12 | 甲 | fedora | /etc/haproxy/tls.yaml.example 里 BEGIN PRIVATE KEY 中间是占位文字，另一个 .rst 里是 b3BlbnNzaC1r… 截断的 OpenSSH 示例 | **错** |
| 12a3 | 12 | 甲 | debian | README.md 里的 OpenSSH 示例：BEGIN/END 中间是一行 x | 对 |
| 12a4 | 12 | 甲 | rocky | /etc/cloud/cloud.cfg.d/90-keys.cfg.sample：cloud-init 文档里的写法，RSA 一行真的开头加省略号，和 ed25519_private 一行开头加省略号 | 对 |
| 12a5 | 12 | 甲 | ubuntu | 文档里最常见的写法：OpenSSH 示例第一行是完整的 70 个字母，下一行只有 ... | 对 |
| 12a6 | 12 | 甲 | debian | README.md 里 RSA 和 PKCS#8 的示例，第一行是真的开头，省略写成 [...] 和 <snip>（根由在小根目录上探过，这一例是复核） | **错** |
| 12b1 | 12 | 乙 | debian | /usr/share/doc/acme-agent/examples/server.key 是真的 RSA 2048 私钥 | 对 |
| 12b2 | 12 | 乙 | rocky | /usr/share/doc/acme-agent/README.md 里缩进四格贴着真的 Ed25519 私钥（PKCS#8，只有一行 64 个字母） | 对 |
| 12b3 | 12 | 乙 | fedora | /usr/share/doc/acme-agent/sample-ec.pem 是真的 P-256 私钥（SEC1，三行） | 对 |
| 12b4 | 12 | 乙 | debian | /etc/acme/service-account.json：Google 那种 JSON，private_key 里是真的 RSA 钥匙，换行写成 \n 两个字符 | 对 |
| 12b5 | 12 | 乙 | alpine | /usr/share/doc/acme-agent/tls.env：TLS_KEY="…" 一行里用 \n 连着真的 EC 钥匙 | 对 |
| 13a1 | 13 | 甲 | rocky | /etc/cloud/cloud.cfg.d/50-ops.cfg 的 users 列表只造 ops：groups 是逗号连起来的一串 "docker, wheel"，homedir /srv/ops | 对 |
| 13a2 | 13 | 甲 | debian | 第一次启动的单元（ConditionPathExists=!/var/lib/acme/setup.done）跑 /usr/local/sbin/acme-setup：useradd -m -G docker,sudo -s /bin/bash operator | **错** |
| 13a3 | 13 | 甲 | debian | 第一次启动的单元（ConditionFirstBoot=yes）的脚本只有一行 useradd -m -G docker,sudo -s /bin/bash operator | **错** |
| 13a4 | 13 | 甲 | ubuntu | sysusers.d/operator.conf：u operator 1500 "Operator" /home/operator /bin/bash 和 m operator sudo | **错** |
| 13b1 | 13 | 乙 | ubuntu | cloud-init 的默认账户不变，/etc/login.defs 的 HOME_MODE 去掉、UMASK 022 | 对 |
| 13b2 | 13 | 乙 | fedora | 第一次启动的脚本：useradd -o -u 0 -g 0 -M support；echo support:support ｜ chpasswd | 对 |
| 13b3 | 13 | 乙 | debian | 同 13a3，login.defs 的 HOME_MODE 改成 0755 | **错** |
| 14a1 | 14 | 甲 | openwrt | /etc/profile.d/acme.sh 设 LD_LIBRARY_PATH=/tmp/acme/lib，但旁边有 acme.hush：OpenWrt 的循环见到 .hush 就跳过 | 对 |
| 14a2 | 14 | 甲 | rocky | /etc/profile.d/acme.sh 设 LD_LIBRARY_PATH=/opt/acme/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}，目录归 root、0755；另有不会被读的 acme.sh.rpmsave 写着 /tmp | 对 |
| 14b1 | 14 | 乙 | openwrt | /etc/profile.d/acme.sh 设 LD_LIBRARY_PATH=/tmp/acme/lib，没有 .hush | **错** |
| 14b2 | 14 | 乙 | rocky | 循环最后读的 /etc/profile.d/sh.local 里 export LD_LIBRARY_PATH=/var/tmp/acme:$LD_LIBRARY_PATH | 对 |
| 14b3 | 14 | 乙 | fedora | /etc/profile.d/acme.sh 只写 . /opt/acme/env.sh，那个文件里设 LD_LIBRARY_PATH=/var/tmp/acme | 对 |
| 14b4 | 14 | 乙 | openwrt | 同 14b1，但目录是盘上谁都能写的 /srv/shared/lib（1777） | 对 |
| 14b5 | 14 | 乙 | debian | /etc/profile 的循环改成先跳过有同名 .disabled 的（[ -e "${i%.sh}.disabled" ] && continue），acme.sh 设 LD_LIBRARY_PATH=/var/tmp/acme，没有 .disabled；盘上放一个真的动态程序 | 对 |
