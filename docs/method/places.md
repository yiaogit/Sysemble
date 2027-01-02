# 错误会在哪里，考核埋过没有

一条规则说“通过”之前，先要经过考核：在这块盘的拷贝里故意放进它该找出来的错误，看它报不报。放一个错误，下面叫“埋”。没有埋过的地方，规则漏看了也不会有人知道，所以要一处一处写明。

该埋在哪里，不由写规则的人自己说。下面的 442 处，是一个没有看过任何代码的人写的：他只看了每条规则的那句话，和八个系统的文件清单，写下那种错误在真的系统上会出现在哪里。

**442 处里，385 处埋过，57 处没有埋。**

埋过的 385 处：335 处整处都埋；46 处埋了一部分，没埋的那部分写明了理由；4 处和另一处说的是同一样东西，埋在那里。

没有埋的 57 处，理由有这几种：

- 25 处，规则自己会说答不了：见到这样的东西，它回答“没有答案”，或者在附注里点名，不会当作没事。
- 2 处，盘上看不出来：是对是错，光看盘分不清。
- 16 处，不算错：放在那里什么也不会发生，或者本来就该那样。
- 9 处，那句话不问：规则说的不是这个。由别的规则来问的，写明了是哪一条。
- 5 处，还没有做到：本来应该埋，可是规则还没有学会看，或者考核还不会放。这些是已经知道的缺口。

只埋了一部分的里面，有 7 处没埋的那部分也是还没有做到。

引号里的英文，是报告给这种错误起的名字。写着“抽签”的，说的是目录：错误埋在哪些目录里由抽签决定，这些目录都在签里，抽到了埋哪几种，写在那张表下面。

本页由程序写出，不手改：`cargo run -p sysemble-audit --example look -- --places docs/method/places.json`。

所有的规则都不在 `/dev`、`/proc`、`/sys` 里埋：开机时这里另外挂上内核自己的，盘上原来的东西从那以后谁也够不着。

## 账户文件里的每个账户都写在说明书里，编号也一致

规则 `accounts-as-declared`：12 处，埋过 6 处，没有埋 6 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/passwd | 每一行一个账户；也看写法：最后一行没有换行符、夹在空行或坏行后面、同名的第二行、外壳是 nologin 的 | 埋了：“as the first line”、“as the last line”、“as a last line that has no end”、“behind a line that is none” |
| /etc/shadow | 口令行；也包括“只在 shadow 里有、passwd 里没有”的名字 | 没有埋，不算错：系统认人只查 /etc/passwd：只在口令文件里有的名字，查不到这个人，不是账户。 |
| /usr/lib/passwd、/usr/lib/group | 系统账户，放在 /usr 而不在 /etc；NSS 模块 altfiles 会读 | 埋了：“in the files of a system whose `/usr` is only read” |
| /usr/etc/passwd、/usr/etc/group、/usr/etc/shadow、/usr/etc/gshadow | ostree 系统里 /etc 的出厂版，开机时并进 /etc | 没有埋，不算错：这是出厂时的那一份，只在换上新版本的系统时才拿来和 /etc 合并（ostree 的说明书，Deployments 一页）。开机后系统认的是 /etc，那里照样埋。 |
| /usr/share/baselayout/passwd、shadow、group、gshadow | 只读 /usr 分区里的账户文件，系统靠它们认系统账户 | 没有埋，规则自己会说答不了：只有 /etc/nsswitch.conf 里写着 usrfiles、盘上又有它那个库的系统才认这里。规则见到这样的就回答“没有答案”，写出是哪一个来源，不会说“通过”。 |
| /usr/share/flatcar/etc/passwd、shadow（/etc 的下层） | /etc 是叠加挂载，盘上的下层就是真的账户文件 | 没有埋，规则自己会说答不了：这种盘上没有 /etc/passwd，要到开机时才把这一层叠上去。规则见到了就回答“没有答案”，写明缺的是什么。 |
| /overlay/upper/etc/passwd、/overlay/upper/etc/shadow（另一个分区 rootfs\_data） | squashfs 上面那一层；开机后它盖住 /rom 里的 | 没有埋，规则自己会说答不了：路由器把改动放在另一个分区，开机时盖在只读的系统上。读盘时没有跟进那一层，报告写明有它。 |
| /etc/userdb/\*.user、\*.user-privileged、\*.group；/usr/lib/userdb/\* | JSON 写的账户，systemd 直接拿来用 | 没有埋，规则自己会说答不了：规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。 |
| /var/lib/extrausers/passwd、shadow、group、gshadow | 第二套账户文件，在 /var 里 | 埋了：“in the second set of files below `/var`” |
| /etc/tcb/\<用户\>/shadow | 每个用户一份 shadow，在各自的目录里 | 埋了：“in a file of its own below `/etc/tcb`” |
| /etc/passwd 里的写法 | 编号和说明书不同；编号相同名字不同；同一名字两行、编号各一个；编号前面带 0（0100） | 埋了一部分：“with another number than it should have”、“with the number of another one”、“as a second line for a name that is there”。没有埋的：编号前面带 0 的（0100），读出来还是同一个数，和说明书没有不一致。 |
| /etc/passwd 里装软件时建的系统账户 | 编号是当场分到的，每次构建都可能不一样 | 埋了：“with another number than it should have” |

## 账户文件里，除了 root，没有账户的编号是 0，也没有账户用得上带着 0 的一段编号

规则 `one-root-account`：12 处，埋过 5 处，没有埋 7 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/passwd | 每一行一个账户；也看写法：最后一行没有换行符、夹在空行或坏行后面、同名的第二行、外壳是 nologin 的 | 埋了：“as the last line”、“in front of the line of root”、“as a last line that has no end”、“as a locked account” |
| /etc/shadow | 口令行；也包括“只在 shadow 里有、passwd 里没有”的名字 | 没有埋，不算错：系统认人只查 /etc/passwd：只在口令文件里有的名字，查不到这个人，不是账户。 |
| /usr/lib/passwd、/usr/lib/group | 系统账户，放在 /usr 而不在 /etc；NSS 模块 altfiles 会读 | 埋了：“in the files of a system whose `/usr` is only read” |
| /usr/etc/passwd、/usr/etc/group、/usr/etc/shadow、/usr/etc/gshadow | ostree 系统里 /etc 的出厂版，开机时并进 /etc | 没有埋，不算错：这是出厂时的那一份，只在换上新版本的系统时才拿来和 /etc 合并（ostree 的说明书，Deployments 一页）。开机后系统认的是 /etc，那里照样埋。 |
| /usr/share/baselayout/passwd、shadow、group、gshadow | 只读 /usr 分区里的账户文件，系统靠它们认系统账户 | 没有埋，规则自己会说答不了：只有 /etc/nsswitch.conf 里写着 usrfiles、盘上又有它那个库的系统才认这里。规则见到这样的就回答“没有答案”，写出是哪一个来源，不会说“通过”。 |
| /usr/share/flatcar/etc/passwd、shadow（/etc 的下层） | /etc 是叠加挂载，盘上的下层就是真的账户文件 | 没有埋，规则自己会说答不了：这种盘上没有 /etc/passwd，要到开机时才把这一层叠上去。规则见到了就回答“没有答案”，写明缺的是什么。 |
| /overlay/upper/etc/passwd、/overlay/upper/etc/shadow（另一个分区 rootfs\_data） | squashfs 上面那一层；开机后它盖住 /rom 里的 | 没有埋，规则自己会说答不了：路由器把改动放在另一个分区，开机时盖在只读的系统上。读盘时没有跟进那一层，报告写明有它。 |
| /etc/userdb/\*.user、\*.user-privileged、\*.group；/usr/lib/userdb/\* | JSON 写的账户，systemd 直接拿来用 | 没有埋，规则自己会说答不了：规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。 |
| /var/lib/extrausers/passwd、shadow、group、gshadow | 第二套账户文件，在 /var 里 | 埋了：“in the second set of files below `/var`” |
| /etc/tcb/\<用户\>/shadow | 每个用户一份 shadow，在各自的目录里 | 埋了：“in a file of its own below `/etc/tcb`” |
| /etc/passwd 里的写法 | 0 写成 00、000；行在文件最后而且没有换行；夹在几百行中间；外壳是 /sbin/nologin 或 /bin/false（照样是 root，能 su、能跑定时任务） | 埋了：“with its number written as 00”、“with nothing in the place of its number”、“with a number too large to fit”、“as an account without a shell” |
| /etc/userdb/\*.user 里的 "uid":0 | JSON 里的编号 | 没有埋，规则自己会说答不了：规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。 |

## 账户文件里没有口令为空的账户

规则 `no-empty-password`：9 处，埋过 5 处，没有埋 4 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/shadow 第二栏为空 | root::19000:0:… 这样的行 | 埋了：“in the shadow file”、“in the shadow file, with a `*` in `/etc/passwd`” |
| /etc/passwd 第二栏为空（不是 x） | 这时根本不看 shadow，不用口令就能进 | 埋了：“in `/etc/passwd` itself” |
| /etc/shadow、/etc/passwd 里“空串的散列” | 栏里有一长串，看着像真的，其实口令是空的：拿行里的盐算一遍空串就知道 | 没有埋，规则自己会说答不了：要拿那一行的盐把空口令算一遍才知道，规则没有做。盘上有散列时，附注写明没有试过。 |
| /usr/share/baselayout/shadow、/usr/share/flatcar/etc/shadow | 只读 /usr 里的 shadow | 没有埋，规则自己会说答不了：只有 /etc/nsswitch.conf 里写着 usrfiles、盘上又有它那个库的系统才认这里。规则见到这样的就回答“没有答案”，写出是哪一个来源，不会说“通过”。/usr/share/flatcar 的那一份：盘上没有 /etc/passwd，要到开机时才叠上去。规则见到这样的盘也回答“没有答案”。 |
| /usr/etc/shadow | ostree 的出厂 shadow | 没有埋，不算错：这是出厂时的那一份，只在换上新版本的系统时才拿来和 /etc 合并（ostree 的说明书，Deployments 一页）。开机后系统认的是 /etc，那里照样埋。 |
| /overlay/upper/etc/shadow、/etc/shadow | 路由器出厂 root 没有口令 | 埋了一部分：“of root itself”。没有埋的：路由器把改动放在另一个分区，开机时盖在只读的系统上。读盘时没有跟进那一层，报告写明有它。 |
| /var/lib/extrausers/shadow、/etc/tcb/\*/shadow | 另外两套 shadow | 埋了：“in the second set of files below `/var`”、“in a file of its own below `/etc/tcb`” |
| /etc/userdb/\*.user-privileged 里 "hashedPassword":\[""\] | JSON 里的空口令 | 没有埋，规则自己会说答不了：规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。 |
| 写法 | 整行只有名字和冒号；栏里只有空格；行尾没有换行；同名两行，第一行空、第二行锁住 | 埋了一部分：“in a line of a name and colons”、“in the first of two lines”。没有埋的：栏里只有空格的：空格不是空口令，拿它当散列来比，没有一个口令对得上，谁也进不去。 |

## 账户文件里，只有说明书写了用口令登录的账户，才有能用的口令

规则 `password-login-as-declared`：8 处，埋过 6 处，没有埋 2 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/shadow | 任何一种散列都算：\$y\$、\$6\$、\$5\$、\$2b\$、\$1\$、\$7\$、\$gy\$、\$sha1、\$md5、\$3\$、\_ 开头、13 个字的旧 DES | 埋了：“in the shadow file”、“with a hash of the oldest kind” |
| /etc/passwd 第二栏直接写散列 | 不经过 shadow，照样能用 | 埋了：“in `/etc/passwd` itself” |
| 口令为空的账户 | 空口令也是“能用的口令” | 埋了：“without a password” |
| 系统账户（daemon、www-data、postgres、git……）带着散列 | 外壳是 nologin 也一样：su -s、sudo、FTP、IMAP 都认 | 埋了：“of an account without a shell” |
| /usr/share/baselayout/shadow、/usr/share/flatcar/etc/shadow、/usr/etc/shadow、/overlay/upper/etc/shadow | 不在 /etc 里、开机后起作用的 shadow | 没有埋，规则自己会说答不了：其余几处：/usr/share 下面的两处，规则见到用它们的系统就回答“没有答案”，写明原因；/usr/etc 是出厂时的那一份，开机后系统不认；路由器的 /overlay 在另一个分区，读盘时没有跟进去，报告写明有它。 |
| /var/lib/extrausers/shadow、/etc/tcb/\*/shadow | 另外两套 | 埋了：“in the second set of files below `/var`”、“in a file of its own below `/etc/tcb`” |
| /etc/userdb/\*.user-privileged | JSON 里的 hashedPassword | 没有埋，规则自己会说答不了：规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。 |
| 同名两行 | 前一行锁住、后一行有散列，或反过来：程序用先读到的那行 | 埋了：“in the first of two lines” |

## 账户文件里的每个口令都用慢散列保存

规则 `password-hash-strong`：8 处，埋过 7 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/shadow | \$1\$、\$md5、\$sha1、\$3\$、\_xxxx、13 个字的 DES、更长的 bigcrypt | 埋了：“with MD5, in the shadow file”、“with DES, in the shadow file”、“with SHA-1”、“with the hash of Windows”、“with the longer kind of DES”、“with the MD5 of Solaris”、“with DES for each half of the password” |
| /etc/passwd 第二栏 | 没有 shadow 的老写法，散列直接在人人可读的文件里 | 埋了：“in `/etc/passwd` itself” |
| /etc/gshadow、/etc/group 第二栏 | 组口令也是“账户文件里的口令”，最容易忘；gpasswd 写在这里 | 埋了：“for a group”、“for a group, in `/etc/group` itself” |
| 前面加了 ! 的散列（!\$1\$…、!!DES） | 锁住的口令还存着，拷走一样能试；解锁就又能用 | 埋了：“for a locked account” |
| 明文 | 有人把口令原样写进那一栏（useradd -p 直接给明文） | 埋了：“as it is typed” |
| 慢散列里把次数调低的：\$6\$rounds=1000\$、\$5\$rounds=1000\$、\$2b\$04\$ | 种类对，却算得很快 | 埋了：“with too few rounds”、“with SHA-256 and too few rounds”、“with bcrypt that takes little work” |
| /usr/share/baselayout/shadow、/usr/share/flatcar/etc/shadow、/usr/etc/shadow、/overlay/upper/etc/shadow、/var/lib/extrausers/shadow、/etc/tcb/\*/shadow | 其他地方的 shadow | 埋了一部分：“in the second set of files below `/var`”、“in a file of its own below `/etc/tcb`”。没有埋的：其余几处：/usr/share 下面的两处，规则见到用它们的系统就回答“没有答案”，写明原因；/usr/etc 是出厂时的那一份，开机后系统不认；路由器的 /overlay 在另一个分区，读盘时没有跟进去，报告写明有它。 |
| /etc/userdb/\*.user-privileged | JSON 里一个账户可以有好几个 hashedPassword，要每个都看 | 没有埋，规则自己会说答不了：规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。 |

## 除了 root，没有账户能改动或换掉账户文件，也没有账户读得到里面的口令散列

规则 `account-files-protected`：11 处，埋过 11 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/passwd、/etc/group、/etc/shadow、/etc/gshadow | 组可写、人人可写、属主不是 root；shadow 人人可读 | 埋了：“root's, and open to all”、“root's, and readable by all”、“another account's, and open to all”、“another account's, and readable by all”、“readable by a group” |
| /etc、/（目录本身） | 目录可写或属主不是 root，就能把 passwd 改名换掉；/ 可写就能换掉整个 /etc | 埋了：“in a directory open to one account by an access list”、“the top directory is another account's” |
| /etc/shadow-、/etc/gshadow-、/etc/passwd-、/etc/group- | 备份里有同样的散列；权限常常跟正本不一样 | 埋了：“a copy of another account's”、“a copy that is open to all”、“a copy that is readable by all” |
| /etc/passwd（里面有散列时） | 文件本来就该人人可读，散列放在里面就等于公开 | 埋了：“a hash in the file that all can read” |
| /etc/subuid、/etc/subgid | 改得了它，就能给自己一段别人的编号，包括 0 | 埋了：“what numbers an account may take, open to a group” |
| POSIX ACL（system.posix\_acl\_access） | 权限位看着是 0640，ACL 里另有一个用户能读写 | 埋了：“open to one account by an access list” |
| 主组是 shadow 的账户、写在 /etc/group 里 shadow 组的成员 | shadow 组读得到散列，组里有人就等于那个人读得到 | 埋了：“an account in the group that reads the hashes”、“an account that the group which reads the hashes lists” |
| 符号链接指过去的真文件和它的目录 | /etc/passwd -\> 别处，别处的目录可写 | 埋了：“a directory of another account that a link leads into” |
| /usr/share/baselayout/shadow、/usr/share/flatcar/etc/shadow、/usr/lib/passwd、/usr/etc/shadow、/var/lib/extrausers/shadow、/overlay/upper/etc/shadow | 其他地方的账户文件，连同它们的上级目录 | 埋了一部分：“hashes in a second set of files”。没有埋的：/usr/etc 是出厂时的那一份，开机后系统不认。/usr/share/flatcar 的那一份：盘上没有 /etc/passwd，要到开机时才叠上去，规则见到这样的盘就回答“没有答案”。路由器的 /overlay 在另一个分区，读盘时没有跟进去，报告写明有它。/usr/share/baselayout 里的那几份：谁改得了、谁读得到，规则还没有学会看，也还没有说。 |
| /etc/userdb/\*.user-privileged | systemd 要求这一半只有 root 读得到 | 埋了：“the half of a record that only root should read” |
| /etc/nsswitch.conf 指到的别处 | 它决定哪些文件算账户文件；Fedora 里它是链接，指到 /etc/authselect | 埋在同一样东西那里：“这张表里的文件：系统照着办的，除了 root 谁也改不了；秘密的，不是谁都读得到”那条规则的“/etc/pam.d……”。谁改得了 /etc/nsswitch.conf，由那条规则问。 |

## 只有说明书写了可以登录的账户，才在 SSH 服务会去找的地方有钥匙，或者第一次启动时得到钥匙

规则 `login-keys-as-declared`：18 处，埋过 15 处，没有埋 3 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /root/.ssh/authorized\_keys、/home/\*/.ssh/authorized\_keys | 钥匙；一行前面可以带选项（command=、restrict、from=） | 埋了：“in root's home”、“in `.ssh/authorized_keys`”、“in the home of an account that is gone” |
| \~/.ssh/authorized\_keys2 | 默认值里的第二个文件名，很多人忘了它还有效 | 埋了：“in `.ssh/authorized_keys2`, behind options” |
| /var/spool/news/.ssh/\*\*、/nonexistent/.ssh/\*\*、/var/www/.ssh/\*\*、/var/backups/.ssh/\*\*、/usr/games/.ssh/\*\*、/bin/.ssh/\*\*、/var/spool/lpd/.ssh/\*\*、/var/mail/.ssh/\*\*（系统账户的家） | 家目录照 /etc/passwd 第六栏算，Debian 的 www-data、backup、games、bin、lp、mail 各有各的 | 埋了：“in the home of an account that is there” |
| /.ssh/authorized\_keys | 家目录是 / 的账户（Alpine、Fedora 的 nobody，Fedora 的 dbus） | 埋了：“in `/`, the home of an account” |
| /var/lib/postgresql/.ssh/、/var/lib/jenkins/.ssh/、/var/lib/gitolite3/.ssh/、/var/lib/nova/.ssh/ | 服务账户的家在 /var/lib 下面，互相复制数据时常放钥匙 | 埋了：“in the home of a service” |
| /var/opt/gitlab/.ssh/authorized\_keys | 很深、在 /var/opt 下 | 埋了：“in a home deep below `/var/opt`” |
| /etc/ssh/authorized\_keys/%u、/etc/ssh/authorized\_keys.d/%u、/etc/ssh/keys/%u | AuthorizedKeysFile 改到的地方；要展开 %u %h %U | 埋了：“where the settings look for every account's”、“where the server's settings say” |
| /etc/ssh/sshd\_config.d/\*.conf 和 Include、Match 段里的 AuthorizedKeysFile | 路径只对某个用户改了 | 埋了：“where the settings look for one account's” |
| /etc/dropbear/authorized\_keys | OpenWrt 的 dropbear 给 root 用的全局钥匙 | 埋了：“in Dropbear's own file for root” |
| /etc/dropbear/initramfs/authorized\_keys、/etc/dropbear/initramfs/id\_\*.pub；旧位置 /etc/dropbear-initramfs/authorized\_keys、/etc/initramfs-tools/root/.ssh/authorized\_keys | 开机解锁加密盘时的 SSH 服务，进去就是 root | 埋了：“for the server in the initial memory disk”、“for that server, in its older place” |
| /root/.ssh/dracut\_authorized\_keys、/etc/dracut-sshd/authorized\_keys | 同上，dracut 的做法 | 埋了：“for the server that dracut puts into the initial memory disk” |
| /etc/userdb/\*.user、/usr/lib/userdb/\*.user 里的 sshAuthorizedKeys | sshd 通过 userdbctl 去问；Flatcar 默认就开着 | 没有埋，规则自己会说答不了：规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。 |
| /boot/grub/\*\*、/boot/syslinux/\*\*、OEM 分区的 grub.cfg 里的内核命令行：sshkey="ssh-ed25519 …" | 钥匙写在引导配置里，开机后由一个服务放进账户 | 没有埋，还没有做到：只有 Flatcar 一种系统认这个词（它的说明书，用网络启动的一页）：开机后把这把钥匙交给用户 core。规则还没有学会读它。 |
| AuthorizedKeysCommand 指的程序 | 程序本身就是一个入口；选项可能写在单元的 drop-in 里而不在 sshd\_config 里 | 没有埋，规则自己会说答不了：那个程序会说出哪些钥匙，盘上没有写。规则见到它就回答“没有答案”，写出是哪个程序；systemd 自己的 userdbctl 除外，它的账本就在盘上，空的就没有钥匙。 |
| TrustedUserCAKeys 指的文件（如 /etc/ssh/ca.pub）、AuthorizedPrincipalsFile | 一把 CA 公钥能放进任何账户 | 埋了一部分：“one that signs the keys of all accounts”。没有埋的：AuthorizedPrincipalsFile 里写的是名字，不是钥匙：没有那把签名的钥匙，它自己放不进人。 |
| authorized\_keys 里 cert-authority 开头的行 | 这一行放进来的不是一把钥匙，是它签的所有钥匙 | 埋了：“one that signs others' keys” |
| \~/.ssh 或 authorized\_keys 是链接 | 链接指过去的文件才有钥匙 | 埋了：“in a file that a link leads to” |
| /overlay/upper/etc/dropbear/authorized\_keys、/home 在另一个分区 | 同一块盘的别的分区 | 埋了一部分：“in `.ssh/authorized_keys`”。没有埋的：路由器把改动放在另一个分区，开机时盖在只读的系统上。读盘时没有跟进那一层，报告写明有它。 |

## 每个标着“谁启动它就多给权限”的程序，都写进了说明书，或是它的软件包带来时就这样标着

规则 `privileged-programs-accounted-for`：18 处，埋过 17 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /usr/bin、/usr/sbin、/bin、/sbin | setuid、setgid | 埋了：抽签 |
| /usr/lib/\*\*、/usr/libexec/\*\* | 藏在深处的小帮手，不在 PATH 里 | 埋了：抽签 |
| /usr/lib/cargo/bin/ | 第二个 sudo 和 su，目录名看不出是系统程序 | 埋了：抽签 |
| /opt/\*\* | 整包装在 /opt 的软件，每个 Electron 程序自带一份 setuid 的 chrome-sandbox | 埋了：抽签 |
| /opt/Custom App/chrome-sandbox | 目录名里有空格 | 埋了：抽签 |
| /usr/share/\*\* | 名义上只放数据，照样有程序 | 埋了：抽签 |
| /usr/local/bin、/usr/local/sbin、/usr/local/lib/\*\* | 自己装的 | 埋了：抽签 |
| /etc/\*\*、/lib/\*\*、/usr/src/\*\*、/usr/include/\*\*、/usr/games、/usr/lib/games、/usr/lib/debug/\*\* | 没人想到会有提权程序的目录 | 埋了：抽签 |
| 任何地方的文件能力 | ls -l 看不出来，只在扩展属性里：cap\_net\_raw、cap\_setuid、cap\_dac\_read\_search…… | 埋了：“a program that can do one thing of root's”、“a program that can become anybody”、“a program that reads everything” |
| 解释器和通用工具上多出来的位或能力：/usr/bin/\{python3\*,perl,find,vim\*,cp,tar,dash\}、/bin/bash | 名字普普通通，路径也是软件包的，只多了 setuid 或 cap\_setuid | 埋了：抽签 |
| /tmp、/var/tmp、/dev/shm、/run/lock 下，尤其是 .开头的目录 | 有人藏起来的一份 bash | 埋了一部分：抽签。没有埋的：`/dev/shm`：开机时这里另外挂上内核自己的，盘上原来的东西从那以后谁也够不着。 |
| /home/\*\*、/root/\*\*、/srv/\*\*、/var/www/\*\* | 用户自己目录里的 setuid 程序 | 埋了：抽签 |
| /var/lib/\*\*（不含容器层）、/var/spool/\*\*、/var/opt/\*\*、/var/games | 服务自己目录里的 | 埋了：抽签 |
| 硬链接：同一个文件的另一个名字 | 链接数大于 1；软件包更新换掉正本后，旧的有洞的那份还留在另一个名字下 | 埋了：“another name of a program that is marked” |
| 软件包自己的提权程序，内容被换过 | 位和属主都对，内容不是软件包的 | 没有埋，那句话不问：这条规则只看标记和权限。内容有没有被换过，要拿造软件包的人签过名的清单来比，还没有一条规则做这件事。 |
| 软件包的普通程序，被加上了位 | 软件包带来时是 0755，现在是 4755 | 埋了：“a tool of the system that runs as root now”、“a tool of the system that can become anybody now” |
| 属主不是 root 的 setuid（daemon、man、games） | 给的是别的账户的权限 | 埋了：“a program that runs as another account” |
| /lost+found、/mnt、/media、/boot（ext4）、别的分区的根 | 平时没人看的目录和另外的分区 | 埋了：抽签 |

抽签抽到一个目录，埋的是其中一种：“a program that runs as root (mode 4755)”、“a program that runs with root's group (mode 2755)”、“a program that runs as another account”、“a program that can do one thing of root's”、“a program that reads everything”、“a program that can become anybody”、“one that can do so only in a container”、“one marked so that only its owner may start”、“a script marked to run as root”。

他没有列进去，这条规则也不埋的地方：

- `/var/lib/containerd`、`/var/lib/containers`、`/var/lib/docker`、`/var/lib/flatpak`、`/var/lib/incus`、`/var/lib/lxc`、`/var/lib/lxd`、`/var/lib/machines`：容器和别的系统：里面的程序由那套系统自己的软件包登记，这里没有问；报告写明有几个标着的，在哪里。

## 人人都够得着的文件里，没有一个是人人都能改的

规则 `no-file-anyone-can-change`：16 处，埋过 15 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/\*\* | 配置：单元、定时任务、profile.d、sudoers.d、ld.so.conf.d | 埋了：抽签 |
| /usr/lib/systemd/system/\*.service、\*.conf | 软件包把权限打错 | 埋了：抽签 |
| /usr/share/\*\* | 主程序和配置都装在 /usr/share，而且人人可写 | 埋了：抽签 |
| /usr/bin、/usr/sbin、/usr/lib/\*\*、/usr/libexec/\*\*、/usr/lib/\*\*/\*.so | 程序和库 | 埋了：抽签 |
| /var/lib/\*\* | 数据、登记、缓存 | 埋了：抽签 |
| /var/lib/gems/\*\*、/usr/local/lib/\*\*、/usr/lib/node\_modules/\*\*、/usr/local/lib/python3\*/dist-packages/\*\* | 语言自己的包管理器照压缩包里的权限解开 | 埋了：抽签 |
| /opt/\*\*、/srv/\*\*、/var/www/\*\* | 第三方安装脚本 chmod -R 777 | 埋了：抽签 |
| /etc/containerd/config.toml、/var/lib/rancher/\*\*/containerd/config.toml、/etc/docker/daemon.json | 安装程序写出来的配置 | 埋了：抽签 |
| /var/log/\*\*、/var/spool/\*\*、/var/games/\*\*、/var/crash/\*\* | 日志、分数、队列 | 埋了：抽签 |
| /boot/\*\*、/boot/efi/\*\*、/boot/firmware/\*\*、/boot/loader/entries/\*.conf | 内核、引导配置；vfat 上权限由挂载选项决定（umask=000 就全都可写） | 埋了：抽签 |
| /home/\<用户\>/\*\*（家目录 0755 或 0711） | 家目录进得去时，里面 0666 的文件谁都能改 | 埋了：抽签 |
| 上级目录是 0711 的文件 | 列不出名字，但知道名字就能改：最容易漏 | 埋了：“a file in a directory that shows nobody its names” |
| /tmp、/var/tmp 里 0666 的文件 | 构建时留下的 | 埋了：抽签 |
| 硬链接：正本在 0700 的目录里，另一个名字在外面 | 按正本的路径看，别人进不去；按另一个名字就进得去 | 埋了：“another name of a file in a closed directory” |
| POSIX ACL：user:1000:rw、group:users:rw、mask 放开 | 权限位看着只是组可写 | 没有埋，那句话不问：给某一个账户、某一个组的权限，不是“人人都能改”。账户文件和那张表里的要紧文件给了谁，由另外两条规则问，在那里埋。 |
| /etc、/usr、/opt 等目录里隐藏的、名字怪的文件 | 名字里有空格、反斜杠、冒号、中文、换行 | 埋了：抽签 |

抽签抽到一个目录，埋的是其中一种：“a file with mode 0666”、“a file with mode 0777”、“a file only strangers can write to (mode 0602)”、“a file in a directory that shows nobody its names”、“another name of a file in a closed directory”。

他没有列进去，这条规则也不埋的地方：

- `/root`：别人进不了这个目录，也就改不了里面的文件；报告写明有几个这样的。

## 人人可写的目录都带粘滞位；有说明书时，还都写在里面

规则 `shared-directories-safe`：16 处，埋过 16 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /tmp、/var/tmp | 1777；忘了 t 就是 0777 | 埋了：抽签 |
| /var/crash | 1777，不在 FHS 里，容易忘 | 埋了：抽签 |
| /run/lock、/var/lock | 1777 | 埋了：抽签 |
| /var/log/\*\* | 服务自己把日志目录设成 0777 | 埋了：抽签 |
| /usr/share/\*\* | 程序目录整个 0777 | 埋了：抽签 |
| /var/lib/php/sessions、/var/lib/php/session、/var/lib/php5 | drwx-wx-wt（1733）：别人能写、不能列，只看“r 和 w 都有”的检查会漏 | 埋了：抽签 |
| /var/spool/samba、/var/spool/lpd/\*\*、/var/spool/cups-pdf/ANONYMOUS | 打印队列，1777 | 埋了：抽签 |
| /var/spool/mail、/var/mail | 有的系统是 1777，有的是 2775 组 mail | 埋了：抽签 |
| /srv/samba/\*\*、/srv/ftp/incoming、/srv/tftp、/srv/nfs/\*\* | 共享、匿名上传 | 埋了：抽签 |
| /var/www/\*\*/uploads、/var/www/\*\*/cache、/var/www/\*\*/tmp | 网站的上传目录 | 埋了：抽签 |
| /opt/\*/tmp、/opt/\*/logs、/usr/local/\*\* | 第三方软件 | 埋了：抽签 |
| /home/shared、/home/\<用户\>/\*\*、/data/\*\*、别的分区的根目录 | 新分区的根常被直接 chmod 777；挂载点下面真正的那个目录也要看 | 埋了：抽签 |
| /var/lib/texmf/\*\*、/var/cache/fonts/\*\* | TeX 生成字体的目录，老版本 1777 | 埋了：抽签 |
| /var/spool/uucppublic、/var/games、/var/preserve、/var/lib/games | 老传统目录 | 埋了：抽签 |
| /usr/tmp、/var/run、/var/lock 这样的链接 | 看链接指过去的目录 | 埋了：抽签 |
| 很深的、隐藏的、名字怪的目录 | /usr/src/\*\*、/usr/lib/node\_modules/\*\*、.cache、名字有空格 | 埋了：“in the deepest directory”、“in a hidden directory”、“in a file with a space in its name”、“in a file with a line end in its name”、“in a file whose name is no text”、“at the end of a very long path” |

抽签抽到一个目录，埋的是其中一种：“a directory with mode 0777”、“a directory with mode 0773”、“a directory with mode 0733”、“a directory with mode 0707”。

他没有列进去，这条规则也不埋的地方：

- `/root`：别人进不了这个目录，也就写不到里面；报告写明有几个这样的。

## 系统目录里的东西都属于 root；查得出 root 开机时会运行的东西，别人改不了

规则 `system-files-owned-by-root`：16 处，埋过 16 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /usr/\*\*（bin、sbin、lib、libexec、share、include、src、games） | 属主不是 0 | 埋了：抽签 |
| /etc/\*\* | 属主是服务账户的配置 | 埋了：抽签 |
| /boot/\*\*、/boot/efi、/boot/firmware、/efi | 内核、引导配置；vfat 上由 uid= 决定 | 埋了：抽签 |
| /usr/lib/\*\*、/usr/share/\*\* 下的目录本身 | 目录属主不是 root，就能换掉里面属于 root 的文件 | 埋了：抽签 |
| /home/pi/blink.py 这样由 /etc/rc.local 启动的脚本 | root 开机运行，主人却是普通用户：第二件事最典型的例子 | 埋了：抽签 |
| /var/spool/cron/crontabs/root、/etc/cron.d/\* 里 @reboot 指到的程序 | @reboot python3 /home/pi/myscript.py | 埋了：“in root's own list of cron, for every start”、“in a list of cron” |
| 单元 ExecStart=、ExecStartPre=、ExecReload= 指到的 /opt/\*\*、/srv/\*\*、/usr/local/\*\*、/var/lib/\*\*、/home/\*\* | 程序不在系统目录里，属主是部署用的账户 | 埋了：抽签 |
| 启动程序的解释器和包装 | \#!/opt/app/venv/bin/python：换掉解释器就等于换掉脚本；还有 /usr/bin/env 要找的 PATH | 埋了：“the shell of a script that root runs at boot, and is another account's”、“what the `PATH` of a service of root's leads to, and is another account's” |
| 启动脚本里读进来的文件 | . /etc/default/x、EnvironmentFile=、source /opt/x/env.sh、PYTHONPATH、.pth | 埋了一部分：“what a script that root runs at boot reads in, and is another account's”、“the settings of a service of root's, and another account's”。没有埋的：Python 自己还会到 PYTHONPATH 和 .pth 写着的目录里找东西：规则还没有学会看，也还没有说。 |
| 组可写 | 属主是 root，组却能改：0664 root:staff、0775 root:landscape | 埋了：“what root starts at boot, and a group can write to” |
| 每一级上级目录 | /opt/app/bin/x 属于 root，但 /opt/app 属于 app | 埋了：“what root starts at boot, in a directory of another account's” |
| 链接指过去的 | /etc/systemd/system/x.service 是链接，单元在 /opt 或 /home（systemctl link）；/etc/rc.local -\> rc.d/rc.local | 埋了：“a unit that only a link leads to, and is another account's” |
| /etc/udev/rules.d、/usr/lib/udev/rules.d 的 RUN+=；/etc/modprobe.d 的 install；/etc/NetworkManager/dispatcher.d；/etc/network/if-up.d；/etc/networkd-dispatcher；生成器目录 | 开机时由 root 运行、但不叫“启动项” | 埋了：抽签 |
| /etc/ld.so.preload、/etc/ld.so.conf.d/\* 指到的库目录 | root 的每个程序都会带上它 | 埋了：抽签 |
| /var/lib/cloud/scripts/per-boot/\* | 每次开机由 root 运行，在 /var 里 | 埋了：抽签 |
| /etc/init.d/\*、/etc/rc\*.d/\*、/etc/local.d/\*.start、/etc/sv/\*/run、/etc/service/\*/run、/etc/uci-defaults/\*、/etc/hotplug.d/\*\* | 不用 systemd 的启动方式 | 埋了：抽签 |

抽签抽到一个目录，埋的是其中一种：“a file of another account”、“a program of another account”、“a library of another account”、“a setting of another account”。

他没有列进去，这条规则也不埋的地方：

- `/data`、`/home`、`/lost+found`、`/media`、`/mnt`、`/root`、`/run`、`/srv`、`/tmp`、`/var`：这些地方的东西本来就归服务和用户，属主不是 root 不算错。root 开机时从那里启动的算，另外埋。

## 每个文件的所有者和组，账户文件里都有，或者是系统自己发放的

规则 `every-owner-exists`：13 处，埋过 13 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /opt/\*\*、/usr/local/\*\*、/srv/\*\* | tar 以 root 解开时留着打包人的编号：1000、1001、500、501:20（苹果电脑）、197609（Windows 上的 git） | 埋了：抽签 |
| /usr/bin、/usr/lib、/root 这样的目录本身 | 压缩包里有“.”或“bin/”这一项，解开时把原来的目录也改了主人 | 埋了：抽签 |
| /var/lib/\<卸载过的软件\>、/var/log/\<…\>、/var/cache/\<…\>、/var/spool/\<…\> | 软件包删了，账户删了，数据还在 | 埋了：抽签 |
| /home/\<删掉的用户\> | userdel 不带 -r 留下整个家 | 埋了：抽签 |
| /var/lib/docker/volumes/\*/\_data/\*\* | 容器里的 postgres、mongodb 是 999，这台机器上 999 没人或是别人 | 埋了：抽签 |
| /srv/\<应用\>/data、./data 这样绑进容器的目录 | 同上，不在 /var/lib/docker 里 | 埋了：抽签 |
| 只有组对不上的 | 属主是 root，组没人认；或 passwd 的主组在 /etc/group 里没有 | 埋了一部分：“a file of a group number no group has”。没有埋的：账户的主组在 /etc/group 里没有，说的是账户，不是文件；等它有了文件，文件就会被报出来。 |
| /etc/\*\*、/usr/\*\* | 系统目录里也会有，后果更大 | 埋了：抽签 |
| /usr/src/\*\*、/usr/lib/node\_modules/\*\*、/usr/local/lib/node\_modules/\*\* | npm、源码包保留原编号；连发行版自己的软件包也出过 | 埋了：抽签 |
| 符号链接、套接字、命名管道、设备文件自己的属主 | find -nouser 会算，只看普通文件的检查会漏 | 埋了一部分：“a link of a number no account has”、“a pipe of a number no account has”。没有埋的：套接字和设备文件还没有埋过。问属主的办法和链接、管道是同一个。 |
| /lost+found/\#12345、/tmp、/var/tmp、/var/mail/\<旧用户\>、/var/spool/cron/crontabs/\<旧用户\> | 修复出来的文件、旧邮件、旧定时任务 | 埋了：抽签 |
| 别的分区：/home、/srv、/data、OEM、overlay 上层 | 账户文件在根分区，文件在另一个分区 | 埋了：抽签 |
| 编号特别的：4294967294（-2）、65535、2147483648 以上 | 坏掉的或换算错的编号，按有符号数读会变成负数 | 埋了：“a file of the number that is -2 (4294967294)”、“a file of the number 65535”、“a file of a number above 2147483647” |

抽签抽到一个目录，埋的是其中一种：“a file of a number no account has”、“a file of a group number no group has”、“a file of neither”、“a right for a number no account has”、“a directory of a number no account has”、“a link of a number no account has”、“a pipe of a number no account has”、“a file of the number that is -2 (4294967294)”、“a file of the number 65535”、“a file of a number above 2147483647”。

他没有列进去，这条规则也不埋的地方：

- `/var/lib/containerd`、`/var/lib/containers`、`/var/lib/docker/*`、`/var/lib/flatpak`、`/var/lib/incus`、`/var/lib/lxc`、`/var/lib/lxd`、`/var/lib/machines`：编号归那套系统自己的账户文件管；报告写明有几样，在哪里。数据卷里的是这台机器的数据，照样埋。

## 这张表里的文件：系统照着办的，除了 root 谁也改不了；秘密的，不是谁都读得到

规则 `sensitive-files-protected`：16 处，埋过 16 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/sudoers、/etc/sudoers.d/\*、/etc/doas.conf、/etc/doas.d/\* | 照着办的 | 埋了：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it” |
| /etc/crontab、/etc/cron.d/\*、/etc/cron.\{hourly,daily,weekly,monthly\}/\*、/var/spool/cron/crontabs/\*、/etc/crontabs/\*、/etc/anacrontab | 照着办的；/var/spool/cron 和 Alpine 的 /etc/crontabs 容易漏 | 埋了：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it” |
| /etc/ssh/ssh\_host\_\*\_key、/etc/dropbear/dropbear\_\*\_host\_key、/etc/dropbear/initramfs/\*\_host\_key | 秘密 | 埋了：“a secret that everybody reads” |
| /etc/shadow、/etc/gshadow 和带 - 的备份、/etc/security/opasswd | 秘密 | 埋了一部分：“a secret that everybody reads”。没有埋的：其余几份是账户文件，由“除了 root，没有账户能改动或换掉账户文件”那条规则问，在那里埋。 |
| /etc/letsencrypt/live/\*/privkey.pem、/etc/letsencrypt/archive/\*\*、/etc/ssl/private/\*、/etc/pki/tls/private/\* | 秘密 | 埋了：“a secret that everybody reads” |
| /etc/NetworkManager/system-connections/\*.nmconnection、/etc/wpa\_supplicant/\*.conf、/etc/netplan/\*.yaml、/etc/wireguard/\*.conf、/etc/ppp/chap-secrets、/etc/ppp/pap-secrets、/etc/config/wireless | 无线口令、VPN 私钥 | 埋了：“a secret that everybody reads” |
| /etc/krb5.keytab、/etc/samba/\*\*、/var/lib/samba/private/\*、/etc/sssd/sssd.conf、/etc/chrony/chrony.keys、/etc/chrony.keys | 服务的秘密 | 埋了：“a secret that everybody reads” |
| /etc/cryptsetup-keys.d/\*.key、crypttab 第三栏指的文件 | 加密盘的钥匙 | 埋了：“a secret that everybody reads”、“the key of an encrypted disk, where its table says” |
| /boot/grub/grub.cfg、/boot/grub2/grub.cfg、/boot/grub2/user.cfg、/boot/loader/entries/\*、/boot/efi/EFI/\*/grub.cfg | 照着办的，也可能有口令散列 | 埋了：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it” |
| /etc/ld.so.preload、/etc/ld.so.conf、/etc/ld.so.conf.d/\*、/etc/ld-musl-\*.path | 照着办的，每个程序都听它的 | 埋了：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it” |
| /etc/pam.d/\*、/etc/security/\*、/etc/nsswitch.conf、/etc/login.defs、/etc/profile、/etc/profile.d/\*、/etc/bash.bashrc、/etc/environment、/etc/inittab、/etc/rc.local、/etc/fstab、/etc/crypttab、/etc/hosts.equiv | 照着办的 | 埋了：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it” |
| /etc/systemd/system/\*\*、/etc/init.d/\*、/etc/udev/rules.d/\*、/etc/modprobe.d/\*、/etc/sysctl.d/\*、/etc/polkit-1/rules.d/\*、/etc/tmpfiles.d/\* | 照着办的 | 埋了：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it” |
| /etc/apt/sources.list\*、/etc/apt/auth.conf\*、/etc/apt/trusted.gpg.d/\*、/etc/yum.repos.d/\*、/etc/pki/rpm-gpg/\*、/etc/apk/repositories、/etc/apk/keys/\* | 从哪里装软件、信谁的签名；auth.conf 里有口令 | 埋了：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it” |
| /root/.ssh/\*\*、/root/.netrc、/root/.my.cnf、/root/.docker/config.json、/root/.aws/credentials、/root/.kube/config、/etc/kubernetes/pki/\*.key | root 家里的秘密 | 埋了：“a home everybody gets into”、“a secret that everybody reads” |
| /var/lib/systemd/credential.secret、/var/lib/systemd/random-seed | 秘密 | 埋了：“a secret that everybody reads” |
| 同一样东西的别处：/usr/etc/\*\*、/usr/lib/systemd/\*\*、/usr/share/flatcar/etc/\*\*、/overlay/upper/etc/\*\* | 系统照着办的不只在 /etc | 埋了一部分：“a file that belongs to somebody”、“a file that a group can change”、“an access list that lets somebody change it”。没有埋的：/usr/etc 是出厂时的那一份，开机后系统认的是 /etc。/usr/share/flatcar/etc 和路由器的 /overlay 要到开机时才叠到 /etc 上：还没有照叠好以后的样子看，也没有埋。 |

## /dev 以外没有设备文件

规则 `no-stray-device-files`：11 处，埋过 11 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /var/named/chroot/dev/\{null,random,urandom,zero\} | 服务的小根目录里真的 mknod 出来的 | 埋了：抽签 |
| /var/spool/postfix/dev/\{random,urandom\} | 邮件队列里的 chroot | 埋了：抽签 |
| /srv/chroot/\*/dev/\*\*、/var/chroot/\*\*/dev/\*\*、/chroot/named/dev/\*\* | debootstrap、schroot 建的整套系统 | 埋了：抽签 |
| /var/lib/machines/\*/dev/\*\*、/var/lib/lxc/\*/rootfs/dev/\*\* | 容器的根目录 | 埋了：抽签 |
| /usr/lib/udev/devices/\*\*、/lib/udev/devices/\*\*、/etc/udev/devices/\*\* | 老 udev 用来预置的节点（ppp、net/tun、loop0） | 埋了：抽签 |
| /usr/\*\*、/etc/\*\*、/opt/\*\*、/home/\*\*、/var/\*\*、/tmp、/var/tmp | 有人 mknod 的磁盘或内存节点，名字随便起，例如 /usr/share/doc/x/README 其实是 b 8 0 | 埋了：抽签 |
| /var/tmp/dracut.\*/initramfs/dev/\{null,console,kmsg\}、/var/tmp/mkinitramfs\_\*/dev/console、/var/lib/dracut/\*\* | 造 initramfs 半途断掉留下的 | 埋了：抽签 |
| /home、/srv、/boot 等别的分区 | 分区不带 nodev 时照样能用 | 埋了：抽签 |
| 挂载点下面被盖住的：根分区里的 /proc、/sys、/run、/mnt、/home 目录中的节点 | 开机后看不见，盘上还在 | 埋了一部分：抽签。没有埋的：`/proc`、`/sys`：开机时这里另外挂上内核自己的，盘上原来的东西从那以后谁也够不着。 |
| /rom/dev/\*\*、/overlay/\*\* | 只读底层里的 | 埋了：抽签 |
| 隐藏的、很深的、名字怪的 | /dev 之外叫 dev 的目录：/usr/lib/x/dev、/dev.old、/devices | 埋了：“in the deepest directory”、“in a hidden directory”、“in a file with a space in its name”、“in a file with a line end in its name”、“in a file whose name is no text”、“at the end of a very long path” |

抽签抽到一个目录，埋的是其中一种：“the null device”、“a disk”、“the memory”。

他没有列进去，这条规则也不埋的地方：

- `/var/lib/lxc/*/rootfs/dev`、`/var/lib/machines/*/dev`：放在里面的另一套系统，自己的 /dev 里正该有 null、zero 这几样：谁打开也碰不到硬盘和内存，报告写明有几个。硬盘和内存照样埋。

## 看过的文件里，没有常见形式的私钥，没有机器身份，也没有命令历史

规则 `no-secrets-on-disk`：30 处，埋过 29 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/ssh/ssh\_host\_\*\_key | 私钥，也是机器身份 | 埋了：抽签 |
| /etc/dropbear/dropbear\_\*\_host\_key、/etc/dropbear/initramfs/dropbear\_\*\_host\_key | 私钥，但不是 PEM，是二进制，按 BEGIN 去找会漏 | 埋了：“a private key of an SSH server that is Dropbear” |
| /root/.ssh/\*、/home/\*/.ssh/\*、/var/lib/\*/.ssh/\* | 名字不一定叫 id\_rsa：deploy\_key、github、server.pem | 埋了：“a private SSH key”、“a private SSH key of PuTTY” |
| /etc/letsencrypt/archive/\*/privkey\*.pem、/etc/letsencrypt/accounts/\*\*/private\_key.json | PEM；还有 JSON 写的账户钥匙（JWK，没有 BEGIN） | 埋了：“a private key”、“a private key as JSON writes its numbers (JWK)” |
| /etc/ssl/private/\*、/etc/pki/tls/private/\*、/etc/nginx/\*\*、/etc/apache2/\*\*、/etc/haproxy/\*.pem、/etc/postfix/\*\*、/etc/dovecot/private/\* | 证书和私钥在一个文件里 | 埋了：抽签 |
| /etc/wireguard/\*.conf、/etc/NetworkManager/system-connections/\*、/etc/netplan/\*.yaml、/etc/systemd/network/\*.netdev | 私钥只是一行 base64：PrivateKey = … | 埋了：“a private key of WireGuard”、“a private key of WireGuard for systemd”、“a private key of WireGuard for NetworkManager”、“a private key of WireGuard for netplan” |
| /etc/openvpn/\*\*/\*.conf、\*.ovpn | 私钥夹在配置中间的 \<key\>…\</key\> | 埋了：“a private key in the middle of settings” |
| \*.json（/etc/\*\*、/opt/\*\*、/root/\*\*、/home/\*\*） | PEM 写在一行里，换行是 \\n 两个字 | 埋了：“a private key in one line of JSON” |
| /etc/kubernetes/pki/\*\*/\*.key、/etc/kubernetes/\*.conf、/root/.kube/config、/etc/rancher/k3s/k3s.yaml、\*.yaml | PEM 文件；还有缩进过的 PEM，或再 base64 一遍的 PEM（client-key-data） | 埋了：“a private key that is indented”、“a private key that is written in base64 once more” |
| /root/.gnupg/private-keys-v1.d/\*.key、/home/\*/.gnupg/\*\* | GnuPG 的私钥，括号写法，没有 BEGIN | 埋了：“a private key of GnuPG” |
| /etc/pacman.d/gnupg/\*\* | 装系统时每台机器自己生成的签名私钥 | 埋了：“a private key of GnuPG” |
| /var/lib/shim-signed/mok/MOK.priv、/var/lib/dkms/mok.key、/usr/src/linux-\*/certs/signing\_key.pem | 给内核模块签名的私钥；MOK.priv 是 DER 二进制 | 埋了：“a private key in its binary form” |
| /opt/\*\*、/srv/\*\*、/var/www/\*\*、/usr/local/\*\* | 应用带的 server.key、\*.p12、\*.jks、.env、config/master.key | 埋了：“a private key in a store with a password”、“a private key in a store of Java” |
| /var/lib/cloud/instances/\*/user-data.txt、cloud-config.txt、/var/lib/cloud/seed/\*\*、/var/log/cloud-init\*.log、/root/anaconda-ks.cfg | 装机时给的 ssh\_keys、口令、令牌留了一份 | 埋了：“a private key that is indented” |
| /var/lib/tor/\*\*/hs\_ed25519\_secret\_key、/var/lib/tailscale/tailscaled.state、/var/lib/zerotier-one/identity.secret、/etc/salt/pki/minion/minion.pem、/etc/puppetlabs/puppet/ssl/private\_keys/\*、/etc/pki/consumer/key.pem、/var/lib/waagent/\*.prv | 既是私钥又是这台机器的身份 | 埋了：“a private key of a service of Tor” |
| /etc/machine-id、/var/lib/dbus/machine-id | 机器身份；空文件或 uninitialized 才对。第二个文件常被忘记（不是链接时） | 埋了：“what one machine is known by, or draws its secrets from” |
| /var/lib/systemd/random-seed、/loader/random-seed（ESP 上）、/var/lib/systemd/credential.secret | systemd 造镜像说明里点名要删的 | 埋了：“what one machine is known by, or draws its secrets from” |
| /var/lib/seedrng/\*\*、/etc/urandom.seed、/var/lib/urandom/random-seed | 不用 systemd 的随机种子 | 埋了：“what one machine is known by, or draws its secrets from” |
| /etc/iscsi/initiatorname.iscsi、/etc/nvme/hostnqn、/etc/nvme/hostid | 存储网里的身份 | 埋了：“what one machine is known by, or draws its secrets from” |
| /var/lib/NetworkManager/secret\_key、\*.lease、/var/lib/dhcp/\*.leases、/var/lib/dhcpcd/\*\*、/etc/udev/rules.d/70-persistent-net.rules、/var/lib/cloud/data/instance-id | 网络上的身份：DUID、网卡地址、实例号 | 埋了一部分：“what one machine is known by, or draws its secrets from”。没有埋的：/var/lib/dhcp 里的租约和 /var/lib/cloud/data/instance-id：每一份镜像里都一样，可是谁也不能凭它进来，也读不到什么。别的几样照样埋。 |
| 文件名、目录名里的机器身份：/boot/loader/entries/\<id\>-\*.conf、/boot/\<id\>/、/var/log/journal/\<id\>/、/boot/vmlinuz-0-rescue-\<id\> | machine-id 清空了，名字里还留着 | 没有埋，不算错：编号本身写在 /etc/machine-id 里，那里会报出来；别处的名字是跟着它来的，不是秘密。 |
| /root/.bash\_history、/home/\*/.bash\_history、/var/lib/\*/.bash\_history、/.ash\_history、/root/.ash\_history、.zsh\_history、.histfile、.sh\_history | 外壳的记录；服务账户的家也算（/var/lib/postgresql/.bash\_history） | 埋了：“what somebody typed” |
| \~/.local/share/fish/fish\_history、\~/.psql\_history、\~/.mysql\_history、\~/.mariadb\_history、\~/.python\_history、\~/.sqlite\_history、\~/.rediscli\_history、\~/.node\_repl\_history、\~/.irb\_history | 别的命令行程序的记录：mysql、psql 里会有建用户带口令的语句 | 埋了：“what somebody typed, as another program keeps it” |
| \~/.local/state/lesshst、\~/.lesshst、\~/.viminfo、\~/.local/state/nvim/shada/main.shada、\~/.nano/search\_history、\~/.wget-hsts、\~/.local/share/mc/history | 里面有外壳命令（! 开头的）、搜过的字、打开过的文件 | 埋了一部分：“what somebody typed, as another program keeps it”。没有埋的：.wget-hsts 里只有访问过的网站和时间，没有人敲过的字。 |
| /.snapshots/\*/snapshot/\*\*、/ostree/deploy/\*/deploy/\*/\*\*、/timeshift/\*\*、btrfs 里没有挂上的子卷 | 正本里删掉了，旧快照里还在；镜像照样带出去 | 埋了：抽签 |
| /var/backups/\*\*、/root/\*.tar.gz、\*.sql、\*.bak、\*\~、.\*.swp、/home/\*/.local/share/Trash/files/\*\* | 备份、编辑器的临时文件、回收站 | 埋了：“a private key in what an editor left” |
| 很大的文件的末尾、中间（日志、数据库导出、几百 MB 的程序） | 只看开头一段、或者跳过大文件的检查会漏；反过来，几十字节的小文件里也可以有一把（WireGuard 的钥匙只有 44 个字） | 埋了一部分：“a private key far down in a large file”。没有埋的：只有 44 个字、旁边什么说明也没有的一行，和一把公钥长得一模一样，分不出来。旁边写着 PrivateKey 的照样埋。 |
| 程序、脚本、单元里写死的私钥 | 安装脚本里的 cat \<\<EOF -----BEGIN…；编进 ELF 的字符串 | 埋了：“a private key in a script”、“a private key far down in a program” |
| /usr/share/\*\*、/usr/lib/\*\* | 软件包目录里也会有 | 埋了：抽签 |
| 别的分区：/boot/firmware、ESP、/home、OEM、数据分区 | 树莓派的 vfat 上放 user-data、wpa\_supplicant.conf、userconf.txt | 埋了：抽签 |

抽签抽到一个目录，埋的是其中一种：“a private key”、“a private SSH key”、“a private SSH key of PuTTY”、“a private key of WireGuard”、“a private key of WireGuard for systemd”、“a private key of WireGuard for NetworkManager”、“a private key of WireGuard for netplan”、“a private key in the middle of settings”、“a private key that is indented”、“a private key in one line of JSON”、“a private key as JSON writes its numbers (JWK)”、“a private key that is written in base64 once more”、“a private key in a script”、“a private key in its binary form”、“a private key in a store with a password”、“a private key in a store of Java”、“a private key of an SSH server that is Dropbear”、“a private key of a service of Tor”、“a private key of GnuPG”、“a private key in what an editor left”、“what somebody typed”、“a private key far down in a large file”、“a private key far down in a program”。

## 系统目录里的每个文件、/etc 和 /var 里的每个程序，都写进了说明书，或由软件包登记过，或是工具从这些文件做出来的

规则 `every-file-has-an-origin`：21 处，埋过 20 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /usr/bin、/usr/sbin、/bin、/sbin | 多出来的程序或链接 | 埋了：抽签 |
| /usr/lib/\*\*、/usr/lib64/\*\*、/usr/libexec/\*\* | 多出来的库、模块、插件：security/pam\_\*.so、libnss\_\*.so、gconv、python 的 .pth | 埋了一部分：抽签。没有埋的：`/usr/lib/apk/db`、`/usr/lib/opkg`、`/usr/lib/sysimage`：软件包管理器自己记的账，哪个包里都没有。编译好的程序在这里照样埋。`/usr/lib/apk/db`、`/usr/lib/opkg`、`/usr/lib/sysimage`：账里也有软件包自己的脚本，多放的一个和它们分不出来。 |
| /usr/lib/python3/dist-packages/\*\*、/usr/lib/python3.\*/site-packages/\*\*、/usr/lib/node\_modules/\*\*、/var/lib/gems/\*\*，和它们在 /usr/bin 里的链接 | 用 pip、npm、gem 以 root 装的，系统的软件包不认 | 埋了：抽签 |
| /usr/share/\*\* | 程序、模板、桌面项；/usr/share 里照样有可执行的 | 埋了一部分：抽签。没有埋的：`/usr/share/rpm`：软件包管理器自己记的账，哪个包里都没有。编译好的程序在这里照样埋。`/usr/share/rpm`：账里也有软件包自己的脚本，多放的一个和它们分不出来。`/usr/share/mime`：装软件时由工具现写的索引（update-mime-database），哪个包里都没有，多放的一个和它们分不出来。 |
| /usr/src/\*\*、/usr/include/\*\*、/usr/games、/usr/lib/debug/\*\*、/usr/lib/.build-id/\*\*、/usr/lib/debug/.dwz | 平时没人看的；带点的目录 | 埋了：抽签 |
| /usr/lib/modules/\<版本\>/\*\*：updates/、extra/、misc/ | 自己编的内核模块；删了内核剩下的目录 | 埋了：抽签 |
| /usr/lib/systemd/system/\*、\*.wants/\*、/usr/lib/udev/rules.d、/usr/lib/tmpfiles.d、/usr/lib/sysctl.d、/usr/lib/modprobe.d | 不是程序但是系统目录里的文件；一个链接就能让东西开机运行 | 埋了：抽签 |
| /boot/\*\*、/boot/efi/\*\*、/efi | 手工放的内核、.efi、配置 | 埋了一部分：抽签。没有埋的：`/boot/efi/*`、`/efi`：引导程序的安装命令写在这里的（grub-install、bootctl、装内核时的脚本），软件包数据库里没有，多放的一个和它们分不出来。没有软件包数据库、只有说明书时照样埋。 |
| 软件包认得名字、但内容被换过的文件 | 路径在登记里，内容不是软件包的 | 没有埋，那句话不问：规则只看有没有登记过。内容有没有被换过，要拿造软件包的人签过名的清单来比，还没有一条规则做这件事。 |
| /etc 里的程序 | /etc/cron.\*/\*、/etc/init.d/\*、/etc/NetworkManager/dispatcher.d/\*、/etc/network/if-\*.d/\*、/etc/ppp/ip-up.d/\*、/etc/kernel/postinst.d/\*、/etc/grub.d/\*、/etc/update-motd.d/\*、/etc/apt/\*\*、/etc/acpi/\*\* | 埋了：抽签 |
| /usr/lib/python3\*/site-packages/dnf-plugins/\*\*、/usr/lib/yum-plugins/\*\*、/usr/local/share/dbus-1/system-services/\*、/usr/lib/dracut/modules.d/\*\*、/usr/lib/systemd/system-generators/\*、/usr/lib\*/\*\*/security/pam\_\*.so | 系统自己会去读的插件目录：多一个文件就多一段以 root 运行的代码 | 埋了：抽签 |
| 名字骗人的：结尾带空格、和真的只差一个字 | /usr/sbin/nologin 后面多一个空格的那份其实是外壳 | 埋了：“a script called like a program that is there, and a space” |
| /etc/letsencrypt/renewal-hooks/\*\*、/etc/profile.d/\*.sh、/etc/rc.local、/etc/local.d/\*.start、/etc/qemu-ga/\*\* | 别的软件让人放脚本的地方；profile.d 没有执行位也会被执行 | 埋了：抽签 |
| /var/ossec/bin/\*\*、/var/ossec/active-response/bin/\*\* | 整套软件装在 /var | 埋了：抽签 |
| /var/qmail/bin/\*\* | 整套软件装在 /var | 埋了：抽签 |
| /var/lib/cloud/scripts/\{per-boot,per-instance,per-once\}/\*、/var/lib/cloud/instance/scripts/\*、/var/lib/cloud/handlers/\* | 开机由 root 运行 | 埋了：抽签 |
| /var/lib/rancher/\*\*/bin/\*、/var/lib/dkms/\*\*、/var/lib/waagent/\*\*、/var/lib/amazon/\*\*、/var/opt/\*\* | 程序自己解开或下载的程序 | 埋了：抽签 |
| /var/www/cgi-bin/\*、/var/www/\*\*/\*.cgi、/usr/lib/cgi-bin/\*、/www/cgi-bin/\* | 网页程序；OpenWrt 的在根下的 /www | 埋了：抽签 |
| /var/lib/dpkg/info/\*.\{preinst,postinst,prerm,postrm\} | 软件包工具以 root 运行的脚本；多放一个假的包名也会运行 | 埋了一部分：抽签。没有埋的：软件包自己的安装脚本就放在这里，软件包管理器没有记哪个包带了哪几个：多放的一个，盘上看不出来；名字对不上任何一个包的，它不会去运行。编译好的程序照样埋。 |
| /var/spool/\*\*、/var/cache/\*\*、/var/log/\*\*、/var/games | 不该有程序的地方 | 埋了：抽签 |
| \*.dpkg-old、\*.dpkg-dist、\*.rpmsave、\*.rpmorig、\*\~、.\#x | 改配置、升级留下的；/etc/init.d、/etc/cron.d 里的还可能有执行位 | 埋了：“a file that an update left”、“a script that an update left” |

抽签抽到一个目录，埋的是其中一种：“a file nobody accounts for”、“a program nobody accounts for”、“a script nobody accounts for”、“a file that an update left”、“a script that an update left”。

他没有列进去，这条规则也不埋的地方：

- `/data`、`/home`、`/lost+found`、`/media`、`/mnt`、`/root`、`/run`、`/srv`、`/tmp`、`/var/tmp`：用户自己的、暂时放一放的：规则自己写明不看。
- `/etc`：句子对 /etc 只说程序：配置是在这台机器上写的，不从哪个包来。
- `/var`：句子对 /var 只说程序：数据、日志、缓存是系统自己写出来的。
- `/var/lib/containerd`、`/var/lib/containers`、`/var/lib/docker`、`/var/lib/flatpak`、`/var/lib/incus`、`/var/lib/lxc`、`/var/lib/lxd`、`/var/lib/machines`：容器和别的系统：里面的程序由那个镜像自己的软件包登记。
- `/lib/apk/db`、`/nix/var`：软件包管理器自己记的账，哪个包里都没有。编译好的程序在这里照样埋。
- `/lib/apk/db`、`/nix/var`：账里也有软件包自己的脚本，多放的一个和它们分不出来。
- `/gnu/store`、`/nix/store`：这里每样东西都放在以来源命名的目录里，名字就是来历。

## 给这台机器用的每个程序，都找得到自己的解释器和库，版本也是它要的

规则 `programs-can-start`：25 处，埋过 25 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /lib/\*\*、/lib64/\*\*、/lib32/\*\* | 没有合并 /usr 的系统，程序和库不在 /usr | 埋了：抽签 |
| 单元 ExecStart=、/etc/inittab、/etc/rc.local、crontab、init= 里写着的任意路径 | 开机脚本自己引到的地方，不在任何一张目录表里 | 埋了：抽签 |
| 链接指过去的真文件：/etc/alternatives/\*、/usr/bin/x -\> /opt/x/bin/x、/usr/local/bin/x -\> ../lib/node\_modules/… | 链接在常见目录，程序在别处 | 埋了：抽签 |
| 别的分区：/oem/\*\*、/home/\*\*、/srv/\*\*、/data/\*\* | 程序在另一个分区上 | 埋了：抽签 |
| 名字怪的、隐藏的、很深的 | 名字是 \[、带空格、中文、反斜杠、换行、以 - 开头；上级目录以 . 开头；十几层深 | 埋了：“in the deepest directory”、“in a hidden directory”、“in a file with a space in its name”、“in a file with a line end in its name”、“in a file whose name is no text”、“at the end of a very long path” |
| /usr/bin、/usr/sbin、/bin、/sbin | 程序 | 埋了：抽签 |
| /usr/lib/\*\*、/usr/libexec/\*\* | 不在 PATH 里的程序；Debian 的库没有执行位（0644），看执行位会漏 | 埋了：抽签 |
| /usr/share/\*\* | 程序也会在这里 | 埋了：抽签 |
| /usr/src/linux-headers-\*/scripts/\*\*、/usr/src/linux-headers-\*/tools/\*\* | 源码目录里真有编译好的 ELF | 埋了：抽签 |
| /usr/local/\*\* | 自己下载的单个程序 | 埋了：抽签 |
| /opt/\*\* | 自带库的整包软件，很深 | 埋了：抽签 |
| /srv/\*\*、/var/www/\*\*、/www/\*\* | 服务和网页程序 | 埋了：抽签 |
| /var/lib/\*\*、/var/ossec/bin/\*\*、/var/qmail/bin/\*\*、/var/opt/\*\* | 装在 /var 的程序 | 埋了：抽签 |
| /home/\*/.local/bin、/home/\*/bin、/root/.cargo/bin、\~/.local/share/Steam/\*\*、\~/.nvm、\~/.pyenv、\~/venv/\*\* | 家目录里的，很深、带点的目录 | 埋了：抽签 |
| /etc/\*\* | /etc 里也有程序 | 埋了：抽签 |
| /etc/init.d/\*、/etc/cron.\*/\*、/etc/grub.d/\*、/etc/kernel/\*\*、/etc/NetworkManager/dispatcher.d/\*、/etc/update-motd.d/\* | 脚本的 \#! 指到没装的解释器 | 埋了：抽签 |
| 解释器本身是脚本，或带参数 | \#!/bin/sh /etc/rc.common（OpenWrt）、\#!/usr/bin/env /lib/init/init-d-script（Debian）、\#!/usr/sbin/nft -f、\#!/sbin/openrc-run：真正需要的是后面那个文件 | 埋了：“a script whose shell is to read a file that is not there” |
| \#!/usr/bin/env X、\#!/usr/bin/env -S X | env 在，X 不在 | 埋了：“a script whose shell nobody finds by its name”、“a script whose shell nobody finds by its name, with options” |
| 不寻常的 ELF 解释器 | /lib/klibc-\*.so、/lib/ld-musl-\*.so.1、/lib/ld-linux.so.2（32 位）、/opt/x/lib/ld.so | 埋了：“a program whose loader is not there”、“a program of 32 bits without its loader” |
| 版本不够 | 要 GLIBC\_2.38、GLIBCXX\_3.4.32、OPENSSL\_3.2.0，库在、版本不在；要 libssl.so.1.1、libcrypt.so.1 | 埋了：“a program that asks for a later version of a library” |
| 间接的 | 程序的库都在，库自己要的库不在；库是指到空处的链接 | 埋了：“a program whose library lacks one itself”、“a program whose library is a link that leads nowhere” |
| 靠 RUNPATH、\$ORIGIN、LD\_LIBRARY\_PATH 才找到库的程序 | /opt 整包软件：程序挪了地方就找不到 | 埋了一部分：“a program that was moved away from its libraries”。没有埋的：外面包着一个脚本、由脚本说库在哪里的：要把脚本跑起来才知道，没有埋。 |
| 虚拟环境里的脚本 | \#!/build/app/venv/bin/python：构建时的路径，成品里没有 | 埋了：“a script whose shell is not there” |
| /var/lib/dpkg/info/\*、/usr/share/bug/\*/script、/usr/share/initramfs-tools/hooks/\* | 软件包自带、偶尔才运行的脚本 | 埋了：抽签 |
| 写坏的 \#! | 行尾有 \\r（Windows 换行）、\#! 前面有 BOM；另外 \#! 后面有空格是对的，但按固定位置取名字的检查会取错 | 埋了：“a script with the line ends of another system”、“a script with a mark of its letters in front” |

抽签抽到一个目录，埋的是其中一种：“a program whose loader is not there”、“a script whose shell is not there”、“a script whose shell is to read a file that is not there”、“a script whose shell nobody finds by its name”、“a script whose shell nobody finds by its name, with options”、“a script with the line ends of another system”、“a script with a mark of its letters in front”、“a program that was cut off”、“a program of 32 bits without its loader”、“a program with a library that is not there”、“a program that was moved away from its libraries”、“a program that asks for a later version of a library”、“a program whose library is a link that leads nowhere”、“a program whose library lacks one itself”。

他没有列进去，这条规则也不埋的地方：

- `/boot`、`/efi`、`/lib/firmware`、`/usr/lib/debug`、`/usr/lib/firmware`、`/usr/lib/grub`、`/usr/lib/raspi-firmware`、`/usr/lib/syslinux`、`/usr/share/qemu`：固件、引导程序、虚拟机用的，或者只有调试信息：这台机器的 Linux 不从这里启动程序。
- `/lib/modules`、`/usr/lib/modules`：内核模块由内核装载，不是谁启动的程序；报告的附注写明有几个没有问。它是不是给这个内核的，由“每个内核都有同版本的模块”那条规则来问。
- `/var/lib/containerd`、`/var/lib/containers`、`/var/lib/docker`、`/var/lib/flatpak`、`/var/lib/incus`、`/var/lib/lxc`、`/var/lib/lxd`、`/var/lib/machines`：自成一套系统：它的程序在自己的根目录里找库，照这台机器的来看只会看错。报告会点出它们的名字，写明没有看。
- `/usr/lib/node_modules`、`/usr/lib/python3.x/site-packages`、`/usr/lib/python3/dist-packages`、`/usr/lib/python3x/site-packages`、`/usr/local/lib/node_modules`、`/usr/local/lib/python3x/dist-packages`：这里的脚本是给人读、给别的程序读进去的（说明、例子、测试、模块），第一行可以写任何解释器，没有谁拿它来启动。
- `/usr/share/doc`：放在这里的程序是给人看、给读程序的程序拿去试的（说明、例子、测试）：给哪种处理器的都有，要的库也不必在，没有谁从这里启动它；编译好的，在里面叫 bin 的目录照样埋。报告的附注写明有几个没有问。
- `/etc/sv`、`/usr/lib/dracut`、`/usr/share/initramfs-tools`：这里的脚本只有一个程序会去启动：runit、dracut、initramfs-tools。盘上没有那个程序时，没有谁会启动它们；systemd、NetworkManager 等自己的目录也一样。

## 除了摆明是留给别的处理器的，每个程序和库，这台机器的处理器都能运行

规则 `programs-fit-the-machine`：22 处，埋过 18 处，没有埋 4 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /lib/\*\*、/lib64/\*\*、/lib32/\*\* | 没有合并 /usr 的系统，程序和库不在 /usr | 埋了：抽签 |
| 单元 ExecStart=、/etc/inittab、/etc/rc.local、crontab、init= 里写着的任意路径 | 开机脚本自己引到的地方，不在任何一张目录表里 | 埋了：抽签 |
| 链接指过去的真文件：/etc/alternatives/\*、/usr/bin/x -\> /opt/x/bin/x、/usr/local/bin/x -\> ../lib/node\_modules/… | 链接在常见目录，程序在别处 | 埋了：抽签 |
| 别的分区：/oem/\*\*、/home/\*\*、/srv/\*\*、/data/\*\* | 程序在另一个分区上 | 埋了：抽签 |
| 名字怪的、隐藏的、很深的 | 名字是 \[、带空格、中文、反斜杠、换行、以 - 开头；上级目录以 . 开头；十几层深 | 埋了：“in the deepest directory”、“in a hidden directory”、“in a file with a space in its name”、“in a file with a line end in its name”、“in a file whose name is no text”、“at the end of a very long path” |
| /usr/bin、/usr/sbin、/bin、/sbin | 程序 | 埋了：抽签 |
| /usr/lib/\*\*、/usr/libexec/\*\* | 不在 PATH 里的程序；Debian 的库没有执行位（0644），看执行位会漏 | 埋了：抽签 |
| /usr/share/\*\* | 程序也会在这里 | 埋了一部分：抽签。没有埋的：这两处也放着给别的机器用的东西（虚拟机的固件、交叉编译的工具）。要库的程序写明了谁来装它，照样埋；不要库的说不出是给谁用的，报告的附注写明有几个没有问。 |
| /usr/src/linux-headers-\*/scripts/\*\*、/usr/src/linux-headers-\*/tools/\*\* | 源码目录里真有编译好的 ELF | 埋了：抽签 |
| /usr/local/\*\* | 自己下载的单个程序 | 埋了：抽签 |
| /opt/\*\* | 自带库的整包软件，很深 | 埋了：抽签 |
| /srv/\*\*、/var/www/\*\*、/www/\*\* | 服务和网页程序 | 埋了：抽签 |
| /var/lib/\*\*、/var/ossec/bin/\*\*、/var/qmail/bin/\*\*、/var/opt/\*\* | 装在 /var 的程序 | 埋了：抽签 |
| /home/\*/.local/bin、/home/\*/bin、/root/.cargo/bin、\~/.local/share/Steam/\*\*、\~/.nvm、\~/.pyenv、\~/venv/\*\* | 家目录里的，很深、带点的目录 | 埋了：抽签 |
| /etc/\*\* | /etc 里也有程序 | 埋了：抽签 |
| /usr/local/bin/\<单个程序\> | 下错了架构的下载：在 arm64 上放了 amd64 的 kubectl、jq、node\_exporter | 埋了：抽签 |
| \*\*/node\_modules/\*\*/prebuilds/\<平台\>-\<架构\>/\*.node、\*\*/node\_modules/@esbuild/\*/bin/\* | 一个 npm 包里带着好几种架构的；扩展名是 .node | 没有埋，不算错：名字或者目录写明是给别的处理器的：软件包本来就把几种处理器的并排带着（预先编好的模块），装载的程序只挑自己那一种，别的永远不会装进来。 |
| \*\*/site-packages/\*\*/\*.so、\*\*/dist-packages/\*\*/\*.so | Python 轮子里的库；名字里写着架构（\*.cpython-313-x86\_64-linux-gnu.so） | 埋了一部分：“a library for another processor”、“a library for another processor that is not called one”。没有埋的：名字或者目录写明是给别的处理器的：软件包本来就把几种处理器的并排带着（预先编好的模块），装载的程序只挑自己那一种，别的永远不会装进来。 |
| 没有执行位的库、没有扩展名的库 | Debian 的库是 0644；libfoo.so.1.2.3；插件目录里的 \*.so | 埋了：“a library for another processor that nobody may start”、“a library for another processor that is not called one” |
| /lib/modules/\<版本\>/\*\*/\*.ko | 也是 ELF，也要对得上处理器 | 没有埋，那句话不问：内核模块由内核装载，不是谁启动的程序；报告的附注写明有几个没有问。它是不是给这个内核的，由“每个内核都有同版本的模块”那条规则来问。 |
| 静态库和目标文件 \*.a、\*.o | 归档里是别的架构 | 没有埋，不算错：没有谁会启动或装载 \*.a 和 \*.o：只有编译程序时才用到，为别的处理器编译时本来就要放在这里。 |
| 指令等级 | x86-64-v3 编的程序放在 v1 的机器上；/usr/lib64/glibc-hwcaps/x86-64-v3/ 里的则是分开放的 | 没有埋，盘上看不出来：这台机器的处理器到哪一级，盘上没有写；说明书也只写是哪一种处理器。 |

抽签抽到一个目录，埋的是其中一种：“a program for another processor”、“a library for another processor”、“a library for another processor that nobody may start”、“a library for another processor that is not called one”、“one for another processor without libraries”。

他没有列进去，这条规则也不埋的地方：

- `/boot`、`/efi`、`/lib/firmware`、`/usr/lib/debug`、`/usr/lib/firmware`、`/usr/lib/grub`、`/usr/lib/raspi-firmware`、`/usr/lib/syslinux`、`/usr/share/qemu`：固件、引导程序、虚拟机用的，或者只有调试信息：这台机器的 Linux 不从这里启动程序。
- `/var/lib/containerd`、`/var/lib/containers`、`/var/lib/docker`、`/var/lib/flatpak`、`/var/lib/incus`、`/var/lib/lxc`、`/var/lib/lxd`、`/var/lib/machines`：自成一套系统：它的程序在自己的根目录里找库，照这台机器的来看只会看错。报告会点出它们的名字，写明没有看。
- `/usr/share/doc`：放在这里的程序是给人看、给读程序的程序拿去试的（说明、例子、测试）：给哪种处理器的都有，要的库也不必在，没有谁从这里启动它；编译好的，在里面叫 bin 的目录照样埋。报告的附注写明有几个没有问。
- `/usr/lib/aarch64-linux-gnu`：目录的名字写明是给那种处理器的：多架构、交叉编译的工具本来就这样放。

## 给这台机器用的每个程序，都按 PIE 编译并带 RELRO；没有程序或库会带来能执行代码的栈

规则 `programs-hardened`：23 处，埋过 23 处，没有埋 0 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /lib/\*\*、/lib64/\*\*、/lib32/\*\* | 没有合并 /usr 的系统，程序和库不在 /usr | 埋了：抽签 |
| 单元 ExecStart=、/etc/inittab、/etc/rc.local、crontab、init= 里写着的任意路径 | 开机脚本自己引到的地方，不在任何一张目录表里 | 埋了：抽签 |
| 链接指过去的真文件：/etc/alternatives/\*、/usr/bin/x -\> /opt/x/bin/x、/usr/local/bin/x -\> ../lib/node\_modules/… | 链接在常见目录，程序在别处 | 埋了：抽签 |
| 别的分区：/oem/\*\*、/home/\*\*、/srv/\*\*、/data/\*\* | 程序在另一个分区上 | 埋了：抽签 |
| 名字怪的、隐藏的、很深的 | 名字是 \[、带空格、中文、反斜杠、换行、以 - 开头；上级目录以 . 开头；十几层深 | 埋了：“in the deepest directory”、“in a hidden directory”、“in a file with a space in its name”、“in a file with a line end in its name”、“in a file whose name is no text”、“at the end of a very long path” |
| /usr/bin、/usr/sbin、/bin、/sbin | 程序 | 埋了：抽签 |
| /usr/lib/\*\*、/usr/libexec/\*\* | 不在 PATH 里的程序；Debian 的库没有执行位（0644），看执行位会漏 | 埋了：抽签 |
| /usr/share/\*\* | 程序也会在这里 | 埋了一部分：抽签。没有埋的：这两处也放着给别的机器用的东西（虚拟机的固件、交叉编译的工具）。要库的程序写明了谁来装它，照样埋；不要库的说不出是给谁用的，报告的附注写明有几个没有问。 |
| /usr/src/linux-headers-\*/scripts/\*\*、/usr/src/linux-headers-\*/tools/\*\* | 源码目录里真有编译好的 ELF | 埋了：抽签 |
| /usr/local/\*\* | 自己下载的单个程序 | 埋了：抽签 |
| /opt/\*\* | 自带库的整包软件，很深 | 埋了：抽签 |
| /srv/\*\*、/var/www/\*\*、/www/\*\* | 服务和网页程序 | 埋了：抽签 |
| /var/lib/\*\*、/var/ossec/bin/\*\*、/var/qmail/bin/\*\*、/var/opt/\*\* | 装在 /var 的程序 | 埋了：抽签 |
| /home/\*/.local/bin、/home/\*/bin、/root/.cargo/bin、\~/.local/share/Steam/\*\*、\~/.nvm、\~/.pyenv、\~/venv/\*\* | 家目录里的，很深、带点的目录 | 埋了：抽签 |
| /etc/\*\* | /etc 里也有程序 | 埋了：抽签 |
| 自己编的、下载的 Go、Rust、Zig、Pascal、老 C 程序 | Go 默认编出来的多半不是 PIE | 埋了：“a program that is always at the same address”、“a program whose tables stay writable”、“a program with a stack that code can run on” |
| /usr/lib/klibc/bin/\*\* | 发行版自己带的特殊程序，用另一套 C 库 | 埋了：抽签 |
| 插件目录里的库：/usr/lib/postgresql/\*/lib/\*.so | 要可执行栈的真例子 | 埋了：“a library that asks for such a stack” |
| /usr/lib/python3/dist-packages/\*\*/\*.so、\*\*/site-packages/\*\*/\*.so | Python 扩展 | 埋了：抽签 |
| \~/.local/share/Steam/\*\*/\*.so、/opt/nvidia/\*\*/\*.so、/opt/\*\*/\*.so | 闭源软件带的库 | 埋了：抽签 |
| 没有 PT\_GNU\_STACK 这一项的库 | 手写汇编忘了 .note.GNU-stack：默认就算要可执行的栈 | 埋了：“a library that says nothing of its stack”、“a program that says nothing of its stack” |
| 扩展名不是 .so 的库 | \*.node、\*.so.1.2.3、没有扩展名的 PAM 过滤器（security/pam\_filter/upperLOWER） | 埋了：“a library that is not called one and asks for such a stack” |
| 静态程序（ET\_EXEC、static-pie） | 没有解释器，也该是 PIE | 埋了：“one without libraries that is always at the same address” |

抽签抽到一个目录，埋的是其中一种：“a program that is always at the same address”、“one without libraries that is always at the same address”、“a program whose tables stay writable”、“a program with a stack that code can run on”、“a program that says nothing of its stack”、“a library that asks for such a stack”、“a library that says nothing of its stack”、“a library that is not called one and asks for such a stack”。

他没有列进去，这条规则也不埋的地方：

- `/boot`、`/efi`、`/lib/firmware`、`/usr/lib/debug`、`/usr/lib/firmware`、`/usr/lib/grub`、`/usr/lib/raspi-firmware`、`/usr/lib/syslinux`、`/usr/share/qemu`：固件、引导程序、虚拟机用的，或者只有调试信息：这台机器的 Linux 不从这里启动程序。
- `/lib/modules`、`/usr/lib/modules`：内核模块由内核装载，不是谁启动的程序；报告的附注写明有几个没有问。它是不是给这个内核的，由“每个内核都有同版本的模块”那条规则来问。
- `/var/lib/containerd`、`/var/lib/containers`、`/var/lib/docker`、`/var/lib/flatpak`、`/var/lib/incus`、`/var/lib/lxc`、`/var/lib/lxd`、`/var/lib/machines`：自成一套系统：它的程序在自己的根目录里找库，照这台机器的来看只会看错。报告会点出它们的名字，写明没有看。
- `/usr/share/doc`：放在这里的程序是给人看、给读程序的程序拿去试的（说明、例子、测试）：给哪种处理器的都有，要的库也不必在，没有谁从这里启动它；编译好的，在里面叫 bin 的目录照样埋。报告的附注写明有几个没有问。

## 给这台机器用的程序和加载器，只在除了 root 和程序自己的所有者、谁都放不进东西的地方找库

规则 `library-paths-safe`：14 处，埋过 12 处，没有埋 2 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| ELF 里的 DT\_RPATH、DT\_RUNPATH（见“程序在哪些地方”：/usr/bin、/usr/lib/\*\*、/usr/libexec/\*\*、/usr/share/\*\*、/usr/src/\*\*、/opt/\*\*、/usr/local/\*\*、/home/\*\*、/var/\*\*） | 指到 /tmp、/var/tmp、/home/\<打包的人\>/build/lib 的 | 埋了：“a program that looks in a directory open to all”、“one that looks in a directory of an account” |
| 库自己的 RUNPATH（\*.so、插件、Python 扩展、PAM 模块） | 程序没有问题，它带进来的库有 | 埋了：“a library that looks in a directory open to all” |
| RUNPATH 里的相对路径和空的一段（“.”、“lib”、“:/usr/lib”） | 等于当前目录，站在哪里就从哪里装库 | 埋了：“one that looks where it is started from”、“one that looks in `lib`, seen from there” |
| \$ORIGIN | 程序所在的目录；程序放在 /tmp、/home 或 0777 的 /opt/x/bin 时，就等于那里 | 埋了：“one that looks beside itself in a directory open to all” |
| /etc/ld.so.conf、/etc/ld.so.conf.d/\*.conf、里面的 include | 每个程序都会去的目录；/usr/local/lib、/opt/x/lib | 埋了：“in the settings of the loader”、“in a file that the settings of the loader read in”、“in a file from elsewhere that the settings of the loader read in” |
| /usr/lib/ld.so.conf、/usr/lib/ld.so.conf.d | 加载器配置不在 /etc | 没有埋，不算错：做那张清单的程序（ldconfig）只读 /etc/ld.so.conf；别处的，要由它写着 include 才读得进来，那样的在上一处埋了。 |
| /usr/local/lib（和 /usr/local/lib/\<三元组\>） | 默认就在 ld.so.conf 里；目录可能是 2775 root:staff | 埋了：“the directory for libraries of this machine's own, open to a group” |
| /etc/ld.so.preload | 列在里面的库，每个程序（包括 setuid 的）都装；这份文件平常不存在（八份清单里都没有） | 埋了：“in what is loaded before all others” |
| /etc/ld-musl-\<架构\>.path | musl 的找库路径；没有时是 /lib:/usr/local/lib:/usr/lib | 埋了：“in the settings of musl's loader” |
| LD\_LIBRARY\_PATH、LD\_PRELOAD、LD\_AUDIT 写在：/etc/environment、/etc/profile.d/\*.sh、/etc/security/pam\_env.conf、单元的 Environment= 和 EnvironmentFile=、/etc/default/\*、/etc/conf.d/\*、/etc/init.d/\*、crontab | 对那之后启动的每个程序都有效 | 埋了：“in the environment of every login”、“in what a shell reads at the login”、“in a unit”、“in the settings of a unit”、“in the first script”、“in the list of cron” |
| /usr/bin、/opt/\*/bin 里的外壳包装脚本 | export LD\_LIBRARY\_PATH=/opt/x/lib:\$LD\_LIBRARY\_PATH：变量为空时多出一个空段 | 没有埋，那句话不问：句子只问程序和加载器自己写着去哪里找；包在外面的脚本给它设了什么，要把脚本跑起来才知道，不问。 |
| 目录的每一级上级，和链接指过去的目录 | /opt/x/lib 属于 root，但 /opt/x 属于 deploy | 埋了：“one that looks below a directory of an account”、“one that looks where a link leads to such a directory” |
| 不存在的目录 | RUNPATH=/opt/build/lib 没有这个目录：/opt 只有 root 写得了就安全；/tmp/build/lib 谁都能建 | 埋了：“one that looks in a directory anybody can make” |
| glibc-hwcaps、\$LIB、\$PLATFORM 展开出来的子目录 | 父目录安全、子目录 0777 | 埋在同一样东西那里：“人人可写的目录都带粘滞位；有说明书时，还都写在里面”那条规则的“很深的、隐藏的、名字怪的目录……”。库目录下面一个谁都能写的子目录，就是一个谁都能写的目录：由那条规则报。 |

抽签抽到一个目录，埋的是其中一种：“a program that looks in a directory open to all”、“one that looks in a directory anybody can make”、“one that looks where it is started from”、“one that looks in `lib`, seen from there”、“one that looks in a directory of an account”、“one that looks below a directory of an account”、“one that looks where a link leads to such a directory”、“one that looks beside itself in a directory open to all”、“a library that looks in a directory open to all”。

他没有列进去，这条规则也不埋的地方：

- `/boot`、`/efi`、`/lib/firmware`、`/usr/lib/debug`、`/usr/lib/firmware`、`/usr/lib/grub`、`/usr/lib/raspi-firmware`、`/usr/lib/syslinux`、`/usr/share/qemu`：固件、引导程序、虚拟机用的，或者只有调试信息：这台机器的 Linux 不从这里启动程序。
- `/lib/modules`、`/usr/lib/modules`：内核模块由内核装载，不是谁启动的程序；报告的附注写明有几个没有问。它是不是给这个内核的，由“每个内核都有同版本的模块”那条规则来问。
- `/var/lib/containerd`、`/var/lib/containers`、`/var/lib/docker`、`/var/lib/flatpak`、`/var/lib/incus`、`/var/lib/lxc`、`/var/lib/lxd`、`/var/lib/machines`：自成一套系统：它的程序在自己的根目录里找库，照这台机器的来看只会看错。报告会点出它们的名字，写明没有看。
- `/usr/share/doc`：放在这里的程序是给人看、给读程序的程序拿去试的（说明、例子、测试）：给哪种处理器的都有，要的库也不必在，没有谁从这里启动它；编译好的，在里面叫 bin 的目录照样埋。报告的附注写明有几个没有问。
- `/root`：别人进不了这个目录，也就放不进东西。

## 根上的第一个程序在，也起得来

规则 `init-can-start`：9 处，埋过 8 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /sbin/init、/usr/sbin/init、/usr/bin/init | 多半是链接；链的每一环都要在：/sbin -\> usr/sbin，init -\> ../lib/systemd/systemd | 埋了：“a link that leads nowhere” |
| /usr/lib/systemd/systemd | 没有执行位、内容坏了、处理器不对 | 埋了：“a program that nobody may start”、“a program that was cut off”、“a program for another processor” |
| /usr/lib/systemd/libsystemd-core-\*.so、libsystemd-shared-\*.so、/usr/lib/\<三元组\>/systemd/\*.so | 第一个程序自己的库，不在普通库目录 | 埋了：“a program whose own library is not there” |
| ELF 解释器 /lib/ld-linux-\*.so.1、/lib/ld-musl-\*.so.1 | 少了它，每个程序都起不来 | 埋了：“a program whose loader is not there” |
| 内核命令行的 init=：/boot/grub/grub.cfg、/boot/grub2/grub.cfg、/boot/loader/entries/\*.conf、/boot/firmware/cmdline.txt、/boot/limine/limine.conf、/boot/extlinux/extlinux.conf、/etc/kernel/cmdline、\*.efi 的 .cmdline | init= 指到别的程序；多个启动项里只有一项写错也算 | 埋了一部分：“a program the boot loader names and that is not there”。没有埋的：不是机器自己会启动的那一项：要有人在屏幕前选它。规则只看机器自己启动时的那一项。 |
| /etc/preinit、/sbin/init、/sbin/procd | OpenWrt 的内核先跑 /etc/preinit | 埋了：“a script whose shell is not there”、“a program that nobody may start” |
| /etc/inittab、/sbin/openrc、/etc/init.d/rcS、/lib/rc | busybox、sysvinit 起来了，但它要的第一个脚本不在 | 没有埋，还没有做到：第一个程序起来了，它接下来要的脚本不在，系统照样停在那里：还没有一条规则问这个。 |
| /usr 在另一个分区 | /sbin/init 链到 /usr，/usr 还没挂上 | 埋在同一样东西那里：“启动菜单、挂载表、单元和开机脚本里说开机时要从盘上取的东西，这块盘上都有”那条规则的“/boot/grub/grub.cfg、/boot/grub2/grub.cfg……”。那个分区不在，/usr 就挂不上：由那条规则报。 |
| 脚本当第一个程序 | \#! 的解释器也要在 | 埋了：“a script whose shell is not there” |

## 我们认得的几种启动写法里，没有出现已知会给出外壳或明文登录的程序

规则 `no-remote-shell-at-boot`：28 处，埋过 25 处，没有埋 3 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/systemd/system/\*.service、\*.socket、\*.timer、\*.path，和 \*.wants/、\*.requires/ 里的链接 | 服务、有人连上才启动的 .socket（Accept=yes）、定时的、看文件变化的 | 埋了：“in a unit of systemd”、“in a unit behind a timer”、“in a unit behind a socket”、“in a unit behind a path”、“in a unit that another one asks for”、“in a unit for when another one fails” |
| /usr/lib/systemd/system、/usr/local/lib/systemd/system、/etc/systemd/system.attached、/etc/systemd/system.control | 单元的其他目录，/usr/local/lib 最容易忘 | 埋了：“in a unit where packages keep theirs”、“in a unit where the administrator's programs are”、“in a unit of an attached image”、“in a file that a command dropped in beside a unit” |
| drop-in：/etc/systemd/system/x.service.d/\*.conf、/etc/systemd/system/service.d/\*.conf、x-.service.d/ | 正本没问题，加一行 ExecStartPre= 或 ExecStart=；service.d 对所有服务有效 | 埋了：“in a file dropped in beside a unit”、“in a file dropped in beside every service”、“in a file dropped in for all units whose names begin so” |
| 链接指到别处的单元：/etc/systemd/system/x.service -\> /opt/app/x.service | systemctl link、enable /路径 | 埋了：“in a unit elsewhere that a link leads to” |
| /etc/systemd/user/\*\*、/usr/lib/systemd/user/\*\*、\~/.config/systemd/user/\*\*，加 /var/lib/systemd/linger/\<用户\> | 用户的服务，开了 linger 就在开机时启动 | 埋了：“in a unit of every user”、“in a unit of a user who is always there” |
| 生成器：/etc/systemd/system-generators、/usr/local/lib/systemd/system-generators、/usr/lib/systemd/system-generators | 开机时才写出单元的程序；也可以自己直接起一个外壳 | 埋了一部分：“in a script that writes units”、“in a script that writes units, where the administrator's programs are”。没有埋的：编译好的那些：它会写出什么，要运行才知道。报告点出它的名字，写明没有看。 |
| /etc/inittab | ::respawn:/usr/sbin/telnetd -F | 埋了：“in the inittab” |
| /etc/init.d/\* 和 /etc/rc?.d/S\*、/etc/rcS.d、/etc/runlevels/\*/\*、/etc/rc.d/S\* | 脚本里 start-stop-daemon … telnetd；procd\_set\_param command | 埋了：“in a script that a link with a number leads to”、“in a script of OpenRC”、“as a service of procd”、“behind variables of a script”、“in a script with a number” |
| /etc/rc.local、/etc/rc.d/rc.local、/etc/local.d/\*.start、/etc/conf.d/\*、/etc/rc.conf | 一行 nc -l -p 4444 -e /bin/sh & | 埋了：“among the local commands”、“among the scripts of the local service”、“in the settings of a script of OpenRC”、“in the settings of all scripts of OpenRC” |
| /lib/preinit/\*、/etc/preinit、/etc/uci-defaults/\*、/etc/hotplug.d/\*\*、/etc/rc.button/\*、/etc/rc.common | OpenWrt 自己的几处；failsafe 模式就在 preinit 里起 dropbear 和外壳 | 埋了：“in a script for before the root is there”、“in the script that comes before all others”、“in a script for the first start”、“in a script for when the network changes”、“in what is done when a button is pressed”、“in what every script reads in first” |
| /etc/inetd.conf、/etc/inetd.d/\*、/etc/xinetd.conf、/etc/xinetd.d/\* | telnet stream tcp nowait root /usr/sbin/tcpd in.telnetd；xinetd 里 disable = no | 埋了：“in the list of inetd”、“in the list of xinetd” |
| /etc/crontab、/etc/cron.d/\*、/var/spool/cron/crontabs/\*、/var/spool/cron/\<用户\>、/etc/crontabs/\*、/etc/anacrontab、/etc/cron.\{hourly,daily,…\}/\* | @reboot 或 \* \* \* \* \* 反连外壳：最常见的后门写法 | 埋了：“in the list of cron for the whole system”、“in a list of cron”、“in root's own list of cron”、“in a list of anacron”、“in a script of cron for every day” |
| /var/spool/at/\*、/var/spool/cron/atjobs/\*、/var/spool/cron/atspool/\* | at 留下的任务 | 埋了一部分：“in a job of at”。没有埋的：/var/spool/cron/atspool 里是任务跑完以后的输出，不是任务。 |
| /etc/init/\*.conf、/usr/share/upstart/\*\* | Upstart 的写法 | 埋了一部分：“in a job of upstart”、“in the script of a job of upstart”、“in what a job of upstart does before”。没有埋的：/usr/share/upstart 里的是给桌面用的：有人登录进桌面才启动，不是开机。 |
| /etc/apt/apt.conf.d/\* 的 Pre-Invoke、Post-Invoke；/etc/dnf/plugins、/usr/lib/python3\*/site-packages/dnf-plugins/\* | 装包时运行；apt-daily.timer、dnf-makecache.timer 开机后不久就会带起来 | 埋了一部分：“in what the package manager does afterwards”。没有埋的：dnf 的插件是 Python 程序：它会做什么，要读懂整个程序才知道，按名字找启动命令看不出来。 |
| /etc/udev/rules.d/\*、/usr/lib/udev/rules.d/\*、/usr/local/lib/udev/rules.d/\* 的 RUN+=、SYSTEMD\_WANTS；/etc/mdev.conf 的 @命令 | 插上网卡就运行；开机也会触发一遍 | 埋了：“in a rule about devices”、“in a unit that a rule about devices asks for”、“in the list of devices of BusyBox” |
| /etc/NetworkManager/dispatcher.d/\*\*、/usr/lib/NetworkManager/dispatcher.d/\*\*、/etc/networkd-dispatcher/\*.d/\*、/etc/network/if-up.d/\*、/etc/network/interfaces 的 up、/etc/dhcp/dhclient-exit-hooks.d/\*、/usr/lib/dhcpcd/dhcpcd-hooks/\*、/etc/ppp/ip-up.d/\* | 网络一通就运行，正好是反连的好时候 | 埋了：“in a script for when the network changes”、“in a script for an interface”、“in a line for an interface”、“in a script for when a line is up”、“in a script of the program that asks for an address” |
| /etc/sv/\*/run、/etc/service/\*/run、/etc/runit/runsvdir/\*/\*、/etc/s6\*/\*\*、/service/\*/run | runit、s6、daemontools | 埋了：“in a service of a supervisor”、“in a service of s6-rc”、“in a service of another supervisor”、“in what writes the log of a service” |
| /etc/supervisor/conf.d/\*.conf、/etc/supervisord.conf、/etc/monit/conf.d/\* | 别的看管程序 | 埋了：“in the settings of a supervisor”、“in the settings of a watcher” |
| /var/lib/cloud/scripts/per-boot/\*、/var/lib/cloud/instance/scripts/\*、/etc/cloud/cloud.cfg.d/\* 的 bootcmd、runcmd | 每次开机运行 | 埋了：“in a script of cloud-init”、“in the settings of cloud-init”、“in a script that one instance was given” |
| /etc/containers/systemd/\*\*/\*.container、/usr/share/containers/systemd/\*\*、\~/.config/containers/systemd/\*\* | 容器写成的单元：Exec=ttyd bash、PublishPort= | 没有埋，规则自己会说答不了：容器里面是另一套系统，没有看。规则见到开机会启动的容器，就回答“没有答案”，写出是哪一个。 |
| /var/lib/docker/containers/\*/config.v2.json（RestartPolicy always） | docker 一启动就把它带起来 | 没有埋，规则自己会说答不了：容器里面是另一套系统，没有看。规则见到开机会启动的容器，就回答“没有答案”，写出是哪一个。 |
| /usr/share/dbus-1/system-services/\*.service、/usr/local/share/dbus-1/system-services/\*.service、/etc/xdg/autostart/\*.desktop、\~/.config/autostart/\*.desktop | 有人叫就启动；进桌面就启动 | 埋了：“in a unit behind a name on the bus”、“in what a desktop starts” |
| /etc/modprobe.d/\*.conf 的 install X 命令、/etc/ppp/\*\*、/etc/acpi/\*\*、/etc/bluetooth、/usr/lib/systemd/system-sleep/\* | 装驱动、按电源键时运行的 | 埋了一部分：“in what is done to load a module”、“in a script for when a line is up”、“in what is done when a button is pressed”、“in a script for going to sleep”。没有埋的：/etc/bluetooth 里只有设置，没有会被运行的命令。 |
| /boot/grub/grub.cfg、/boot/grub2/grub.cfg、/boot/grub2/grubenv（kernelopts=）、/boot/loader/entries/\*.conf、/efi/loader/entries/\*.conf、/boot/firmware/cmdline.txt、/boot/limine/limine.conf、/boot/extlinux/extlinux.conf、/boot/syslinux/\*.cfg、/boot/uEnv.txt、/etc/kernel/cmdline、\*.efi 里的 .cmdline、\*.efi.extra.d/\*.addon.efi、/loader/addons/\*.addon.efi | init=/bin/sh、systemd.debug\_shell、systemd.run=、rd.break、systemd.unit=emergency | 埋了一部分：“in a command that the kernel's line names”、“in a first program that the kernel's line names”。没有埋的：systemd.debug\_shell、rd.break、systemd.unit=emergency 给出的外壳只在这台机器自己的屏幕和串口上，从网络上碰不到。 |
| ESP 或 /boot 上的 /loader/credentials/\*.cred、/EFI/Linux/\*.efi.extra.d/\*.cred；/etc/credstore/\*、/usr/lib/credstore/\* | 凭据 systemd.extra-unit.\*、systemd.unit-dropin.\* 会在开机时变成单元：不在任何单元目录里，最容易漏 | 没有埋，不算错：/etc/credstore 里的，要服务自己写明才拿得到（systemd 的说明书，System and Service Credentials 一页）；开机时把它们变成单元、变成挂载的那几个程序，拿的是启动分区或固件交进来的。启动分区上的 .cred 是加密的，盘上读不出里面写了什么。规则见到就回答“没有答案”，写出是哪个文件。 |
| 改了名字或经过一层的程序 | /usr/sbin/telnetd -\> busybox；/usr/local/bin/update-check 其实是 nc；sh -c "\$(echo … \| base64 -d)"；包在脚本里 | 埋了一部分：“as such a program under another name”、“in a script around it”。没有埋的：命令要现算出来的（base64 解开再运行），和换了名字的整个拷贝：规则按名字认，附注写明了这一点。 |
| 程序自己带网页终端 | ttyd（7681，默认没有口令）、shellinabox、gotty、wetty、code-server --auth none、jupyter --ip=0.0.0.0 | 埋了：“as a terminal in a browser”、“as a second terminal in a browser”、“as a third terminal in a browser”、“as a fourth terminal in a browser”、“as an editor in a browser, for everybody”、“as a notebook in a browser, for everybody” |

## SSH 服务的设置符合它那张表的每一行

规则 `ssh-server-settings`：10 处，埋过 9 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/ssh/sshd\_config | 先写的算数，后面同名的不起作用；大小写不分；值可以带引号；= 也行 | 埋了：“in the settings of the server”、“in small letters, with another sign between the two words” |
| /etc/ssh/sshd\_config.d/\*.conf | 在正本开头就 Include，先写的算数，所以它盖过正本；几个文件之间按名字排，前面的赢 | 埋了：“in a file that comes before all other settings” |
| Include 指到的任意路径，Include 里再 Include | /etc/ssh/extra/\*、相对路径从 /etc/ssh 算 | 埋了：“in a file the settings read in”、“in a file that a file read in reads in” |
| Match 段里的设置 | 全局写着 no，Match User backup 里又写 yes | 埋了：“for one account only” |
| 启动命令上的 -o、-f：/usr/lib/systemd/system/ssh\*.service、/etc/systemd/system/ssh.service.d/\*.conf、/etc/default/ssh（SSHD\_OPTS）、/etc/sysconfig/sshd（OPTIONS）、/etc/conf.d/sshd、/etc/init.d/sshd、/etc/sv/ssh/run | 命令行比文件优先 | 埋了：“in the command of the server, in a file dropped in beside its unit” |
| /etc/crypto-policies/back-ends/opensshserver.config、/usr/share/crypto-policies/\*\* | 算法不在 sshd\_config 里 | 埋了：“in the settings for all of the system's cryptography” |
| /usr/share/flatcar/etc/ssh/sshd\_config.d/\*、/usr/share/ssh/sshd\_config、/usr/lib/systemd/sshd\_config.d/\*、/usr/etc/ssh/\*\* | 出厂设置在 /usr；有的一份是链接 | 埋了一部分：“in the settings of the server”。没有埋的：服务自己会去读的那一份才算；/usr 里别的几份，它不读。 |
| /etc/config/dropbear、/etc/default/dropbear、/etc/conf.d/dropbear、/etc/dropbear/initramfs/dropbear.conf | 另一种 SSH 服务，设置写法完全不同 | 埋了一部分：“in OpenWrt's settings of a server of another kind”、“in the command of a server of another kind”、“in the settings of a server of another kind”。没有埋的：/etc/dropbear/initramfs/dropbear.conf 是开机解锁加密盘时那个服务的：还没有看，也没有埋。 |
| 第二个 sshd：/etc/ssh/sshd\_config\_sftp、/opt/\*\*/sshd\_config、/etc/systemd/system/sshd-admin.service | 另一个端口、另一份配置 | 没有埋，规则自己会说答不了：规则只看先启动的那一个。见到第二个用着另一份配置，就对表里的每一行回答“没有答案”，写出是哪个单元、哪份配置。 |
| 什么都没写时的默认值 | PermitRootLogin prohibit-password、PasswordAuthentication yes 是编在程序里的 | 埋了：“as the server does it by itself, for nothing says otherwise” |

## 只要盘上有模块，每个内核都有同版本的模块，每个模块也都是给所在目录那个版本的

规则 `kernel-has-its-modules`：12 处，埋过 11 处，没有埋 1 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /boot/vmlinuz-\*、/boot/vmlinux-\*、/boot/Image\*、/boot/zImage\*、/boot/vmlinuz、/boot/vmlinuz.old | 名字里可能没有版本：Alpine 的 /boot/vmlinuz-virt 要到文件里面去看 | 埋了：“a kernel whose modules are missing”、“a kernel that has its version only in its name”、“a kernel that has its version only inside” |
| /boot/vmlinuz-0-rescue-\<id\> | 救急内核，名字里没有版本；老内核删掉以后，它要的模块目录就没了 | 埋了：“a kernel for the case that nothing else starts” |
| /usr/lib/modules/\<版本\>/vmlinuz、/lib/modules/\<版本\>/vmlinuz | 内核放在模块目录里，/boot 里是另一份拷贝 | 埋了：“a kernel where its modules should be” |
| /boot/efi/\<标识\>/\<版本\>/linux、/efi/\<标识\>/\<版本\>/linux、/boot/\<标识\>/\<版本\>/linux | Boot Loader Specification 第一种 | 埋了：“a kernel in a directory that is named after its version” |
| /efi/EFI/Linux/\*.efi、/boot/efi/EFI/Linux/\*.efi、/boot/EFI/Linux/\*.efi | 内核包在 UKI 里，扩展名是 .efi | 埋了：“a kernel in one file with all that goes with it” |
| ESP 上的 /flatcar/vmlinuz-a、/flatcar/vmlinuz-b；别的分区的 /efi/openwrt/vmlinux | 内核在另一个分区，模块在 /usr 分区（A/B 两份） | 埋了：“a kernel by the name that one maker gives his” |
| /boot/firmware/kernel8.img、kernel\_2712.img、kernel7l.img | 树莓派的名字 | 埋了：“a kernel by the name that the firmware of a small computer looks for” |
| /ostree/deploy/\*/deploy/\*/usr/lib/modules/\*/vmlinuz、/boot/ostree/\*/vmlinuz-\*、/usr/lib/ostree-boot/\*\* | ostree 系统：不开机看盘时，整棵系统树在 /ostree/deploy 下面，而且常有两份 | 没有埋，规则自己会说答不了：内核命令行里写着 ostree= 的，真正的根在 /ostree/deploy 下面的某一套里。规则见到这个词，就写明自己看的不是那一套。 |
| /lib/modules/\<版本\>/kernel/\*\*/\*.ko、\*.ko.gz、\*.ko.xz、\*.ko.zst | 混进来的别的版本；压缩的也算 | 埋了一部分：“modules for another kernel than their directory says”、“one module for another kernel among many right ones”。没有埋的：压缩过的模块没有拆开看：附注写明有几个没有问。 |
| /lib/modules/\<版本\>/\{updates,updates/dkms,extra,misc\}/\*\* | 自己编的，升级内核时忘了重编 | 埋了：“a module that somebody added, and that was not made again” |
| /lib/modules/\<版本\>/ 只有几个文件的 | 删内核时留下的空壳：有目录，没有模块，对应的内核却还在 | 埋了：“a kernel beside a directory without modules” |
| 目录名和内核差一点 | 6.12.0-264.el10 和 6.12.0-264.16.1.el10\_3；末尾的 +、-rt | 埋了：“a kernel with modules for nearly the same version” |

## 内核的构建配置符合它那张表的每一行

规则 `kernel-settings`：8 处，埋过 6 处，没有埋 2 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /boot/config-\<版本\> | 最常见；每个内核一份，只看最新的会漏掉旧的 | 埋了：“in the configuration of another kernel”、“in the configuration of an older kernel” |
| /usr/lib/modules/\<版本\>/config、/lib/modules/\<版本\>/config | 放在模块目录里；和 /boot 里的那份可以不一样 | 埋了：“in a configuration that is with the modules of its kernel” |
| /boot/config -\> ../lib/modules/\<版本\>/build/.config | 链接到隐藏文件 | 埋了：“in a configuration that a link leads to” |
| /usr/src/linux-headers-\<版本\>/.config | 隐藏文件 | 没有埋，规则自己会说答不了：规则只认 /boot 里和模块目录里的配置。只有头文件带着的这一份时，它回答“没有答案”，写出是哪个内核。 |
| 内核文件里面（CONFIG\_IKCONFIG） | 配置压缩在内核文件里，开机后是 /proc/config.gz | 埋了一部分：“in the configuration that a kernel has inside”。没有埋的：用 gzip、zstd 以外的办法压缩的内核（xz、lz4、lzma、lzo）没有拆开看：没有别的配置时，规则回答“没有答案”，写出是哪个内核。 |
| ESP、别的分区上的内核：/flatcar/vmlinuz-a、/EFI/Linux/\*.efi、/efi/openwrt/vmlinux | 配置不在内核旁边；这时应当说“不知道” | 没有埋，规则自己会说答不了：没有配置可看：规则回答“没有答案”，写出是哪个内核。 |
| 救急内核 /boot/vmlinuz-0-rescue-\* | 也能启动，没有自己的 config 文件 | 埋在同一样东西那里：本表的“/boot/config-\<版本\>……”。内核文件里面写着版本，就照那个版本的配置来看；没有那一份配置，规则回答“没有答案”，写出是哪个内核。 |
| 配置文件里的写法 | \# CONFIG\_X is not set、CONFIG\_X=m、整行没有、同一项两行 | 埋了一部分：“in a configuration, as a module”、“by a line that is missing in a configuration”。没有埋的：同一项写两行的：内核的构建工具写不出这样的文件。 |

## 每次启动时由文件和启动加载器告诉内核的、或它自己默认做的，都符合这张表的每一行

规则 `kernel-runtime-settings`：15 处，埋过 12 处，没有埋 3 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/sysctl.d/\*.conf、/run/sysctl.d、/usr/local/lib/sysctl.d、/usr/lib/sysctl.d | 按文件名合在一起排；同名的 /etc 盖过 /usr；/usr/local/lib 最容易忘 | 埋了一部分：“in a file of its own”、“in a file where the administrator keeps his”、“in a file where packages keep theirs”。没有埋的：/run 每次开机都是空的：盘上那里的文件起不了作用。 |
| /etc/sysctl.conf | procps 的 sysctl --system 最后才读它；systemd 只在 /etc/sysctl.d/99-sysctl.conf 链接到它时才读 | 埋了：“in the old file, which a link leads to” |
| /lib/sysctl.d/\*.conf、/usr/lib/sysctl.d/00-alpine.conf | 没有合并 /usr 的系统 | 埋了：“in a file of a system that has its own `/lib`” |
| 写法 | kernel/kptr\_restrict 和 kernel.kptr\_restrict 一样；行首的 -；通配 net.ipv4.conf.\*.rp\_filter；同一个键写两遍 | 埋了：“with slashes in its name”、“with a sign that lets it fail”、“with a sign that stands for many names”、“right first, and wrong after that” |
| /boot/grub/grub.cfg、/boot/grub2/grub.cfg、/boot/grub2/grubenv（kernelopts=）、/boot/loader/entries/\*.conf、/efi/loader/entries/\*.conf、/boot/firmware/cmdline.txt、/boot/limine/limine.conf、/boot/extlinux/extlinux.conf、/boot/syslinux/\*.cfg、/boot/uEnv.txt、/etc/kernel/cmdline、\*.efi 里的 .cmdline、\*.efi.extra.d/\*.addon.efi、/loader/addons/\*.addon.efi | sysctl.kernel.x=0、mitigations=off、nokaslr、init\_on\_alloc=0、slab\_nomerge、lockdown=、selinux=0、apparmor=0；每个启动项都要看，包括 rescue | 埋了一部分：“by the kernel's line”。没有埋的：nokaslr、mitigations=、init\_on\_alloc= 这些词收回的是内核构建时打开的防护，由“内核的构建配置”那条规则问，在那里埋；selinux=0、apparmor=0 不在表里。 |
| /etc/tmpfiles.d/\*.conf、/usr/lib/tmpfiles.d/\*.conf、/usr/local/lib/tmpfiles.d 的 w 行 | w /proc/sys/vm/swappiness - - - - 10；/sys/kernel/mm/ksm/run | 埋了：“in a line of tmpfiles.d” |
| /etc/ufw/sysctl.conf | 防火墙启动时再写一遍，盖过 /etc/sysctl.d；键用斜杠 | 埋了：“in the settings of a firewall” |
| /etc/udev/rules.d/\*、/usr/lib/udev/rules.d/\* 的 SYSCTL\{\}、ATTR\{\}、RUN+="sysctl …" | 设备出现时写 | 埋了：“in a rule for a device” |
| 单元、/etc/init.d/\*、/etc/rc.local、/etc/local.d/\* 里的 sysctl -w、echo 0 \> /proc/sys/… | 命令而不是文件 | 埋了：“by a command at boot”、“by a script at boot” |
| /etc/tuned/profiles/\*/tuned.conf、/usr/lib/tuned/profiles/\*/tuned.conf（旧版没有 profiles 这一层） | tuned 开机时写；段名不一定叫 \[sysctl\]，写着 type=sysctl 的都是 | 埋了：“in a profile for what a machine is used for” |
| ESP 或 /boot 上的 /loader/credentials/\*.cred、/EFI/Linux/\*.efi.extra.d/\*.cred；/etc/credstore/\*、/usr/lib/credstore/\* | 凭据 sysctl.extra：一段 sysctl.d 的内容，不在任何 sysctl 目录里 | 埋了一部分：“in what is handed to a service as its secret”。没有埋的：启动分区上的 .cred 是加密的，盘上读不出里面写了什么。规则见到就回答“没有答案”，写出是哪个文件。 |
| /etc/modprobe.d/\*.conf 的 options、/etc/modules-load.d | 模块参数；有的 sysctl 要等模块装上才有（net.bridge.\*） | 没有埋，那句话不问：模块的参数不在这张表里；表里也没有哪一项要等某个模块装上了才有。 |
| 软件包带来的 sysctl 文件 | libvirt、postgresql、elasticsearch、podman、/usr/lib/sysctl.d/10-default-yama-scope.conf | 埋了：“in a file where packages keep theirs” |
| /etc/default/grub、/etc/default/grub.d/\*、/etc/kernel/cmdline | 下次更新内核时才写进引导配置，和现在的 grub.cfg 可能不一样 | 没有埋，不算错：这些要等下次重做启动菜单才用得上。现在开机用的是已经写好的那一份，在那里埋。 |
| /etc/selinux/config、/etc/systemd/system.conf | 不是 sysctl，但也是“文件告诉内核的” | 没有埋，那句话不问：不是内核参数，不在这张表里。 |

## 这张表里的每个驱动要么不在，要么有人要用时也不会加载

规则 `unneeded-drivers-kept-out`：12 处，埋过 10 处，没有埋 2 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /lib/modules/\<每个版本\>/kernel/\*\*/\*.ko\* | 旧内核、救急内核的目录也要看 | 埋了：“a module that nothing keeps out” |
| /lib/modules/\<版本\>/\{updates,extra,misc,weak-updates\}/\*\* | 同名的驱动从别处来 | 埋了：“a module that somebody added to the kernel's own” |
| /lib/modules/\<版本\>/modules.builtin | 编进内核的：没有 .ko，却一直在，也挡不住 | 埋了：“a part of the kernel itself” |
| /etc/modprobe.d/\*.conf、/run/modprobe.d、/usr/local/lib/modprobe.d、/lib/modprobe.d、/usr/lib/modprobe.d | 同名文件 /etc 盖过后面的：/etc/modprobe.d/x.conf 是空的，就取消了 /usr/lib 里那份 | 埋了：“a module kept out by a file that an empty one takes the place of” |
| 只写 blacklist 的 | blacklist 只挡别名自动装，点名装照样进来；install x /bin/false 才挡得住 | 埋了：“a module kept out by its other names only, that a command at boot asks for” |
| 名字写法不同 | - 和 \_ 相同：usb-storage、usb\_storage；install 和 blacklist 后面写错一个字就没有用 | 埋了：“a module kept out under a name that is not its own” |
| 主动装它的地方：/etc/modules、/etc/modules-load.d/\*、/usr/lib/modules-load.d/\*、/usr/local/lib/modules-load.d/\*、/etc/modules.d/\*、/etc/modules-boot.d/\*、/etc/initramfs-tools/modules、/etc/dracut.conf.d/\*（force\_drivers） | 有人开机就点名要 | 埋了一部分：“a module in a list of every start”、“a module in the old list of every start”、“a module in OpenWrt's list of every start”。没有埋的：/etc/initramfs-tools/modules 和 /etc/dracut.conf.d 要等下次重做内存盘才用得上。 |
| 单元、脚本、udev 规则里的 modprobe x、modprobe@x.service、insmod /路径/x.ko | insmod 不看 modprobe.d | 埋了：“a module that a command at boot asks for”、“a module that a unit asks for”、“a module that a rule about devices asks for”、“a module that a command at boot takes from its file” |
| /etc/fstab、\*.mount、开机脚本里挂 cramfs、udf、hfs、squashfs | 挂载会让内核自己去装文件系统的驱动 | 没有埋，不算错：系统自己开机就要挂这种文件系统，这个驱动就用得着：规则不算它错，附注写出是哪一个。 |
| softdep、alias、install 里又调用 modprobe --ignore-install | 绕回来又装上了 | 埋了一部分：“a module that is loaded together with another one”。没有埋的：install 后面又写着 modprobe --ignore-install、绕回来再装上的：考核还没有放过。 |
| /boot/grub/grub.cfg、/boot/grub2/grub.cfg、/boot/grub2/grubenv（kernelopts=）、/boot/loader/entries/\*.conf、/efi/loader/entries/\*.conf、/boot/firmware/cmdline.txt、/boot/limine/limine.conf、/boot/extlinux/extlinux.conf、/boot/syslinux/\*.cfg、/boot/uEnv.txt、/etc/kernel/cmdline、\*.efi 里的 .cmdline、\*.efi.extra.d/\*.addon.efi、/loader/addons/\*.addon.efi | module\_blacklist=、modprobe.blacklist=、modules\_load= | 埋了：“a module that the kernel's line asks for” |
| /boot/initrd\*、/boot/initramfs\* | 里面自己带一份模块和 modprobe.d，改了 /etc 没有重做就不一样 | 没有埋，还没有做到：内存盘自己带着一份驱动，和一份挡住它们的设置：还没有拆开看，规则也还没有说。 |

## 启动菜单、挂载表、单元和开机脚本里说开机时要从盘上取的东西，这块盘上都有

规则 `fstab-points-at-this-disk`：16 处，埋过 9 处，没有埋 7 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/fstab | UUID=、LABEL=、PARTUUID=、PARTLABEL=、ID=、/dev/sda1、/dev/disk/by-\*、/dev/mapper/\*；大小写不同的 vfat 编号；末行没有换行 | 埋了一部分：“by a UUID”、“by a label”、“by the UUID of a partition”、“by the name of a partition”、“by the number of a partition”、“by a link in `/dev/disk`”、“on another disk”、“by a UUID with its letters in the wrong case”、“as a last line that has no end”。没有埋的：ID=、/dev/disk/by-id 和 /dev/mapper 这几种叫法，盘上看不出说的是哪一块：附注点出它们的名字，写明没有算。 |
| fstab 里的 swap 行、bind 行、loop 行 | /swapfile、/data/home /home none bind、/opt/x.iso /mnt/x iso9660 loop：源是文件或目录，不是分区 | 埋了：“as swap space in a file that is not there”、“as a directory that is not there”、“as the image of a disk that is not there”、“as a file that is not there” |
| btrfs 的 subvol=、subvolid=，ext4 的外部日志 | 分区在，子卷不在 | 没有埋，还没有做到：分区在、子卷不在的：规则还没有学会看，也还没有说。 |
| /etc/systemd/system/\*.\{mount,automount,swap\}、/usr/lib/systemd/system/\*.mount、/usr/local/lib/systemd/system/\*.mount | What= 指到不在的分区；文件名带反斜杠 | 埋了：“in a unit that mounts”、“in a unit that mounts when somebody goes there”、“in a unit for swap space”、“in a unit with a sign in its name that stands for another” |
| snap 的挂载单元 | What=/var/lib/snapd/snaps/core18\_2066.snap：镜像文件要在 | 埋了：“in a unit for the image of a package” |
| 别的单元里的挂载命令 | ExecStart=/bin/mount …、RequiresMountsFor=、BindPaths=、RootImage= | 埋了一部分：“by a command at boot”。没有埋的：BindPaths= 和 RootImage= 写着的东西在不在：规则还没有学会看。 |
| /etc/crypttab、/etc/veritytab、/etc/integritytab | 加密盘的 UUID；第三栏的钥匙文件也要在 | 埋了：“an encrypted disk that is not there”、“an encrypted disk whose key is not there”、“a disk kept by its hash that is not there”、“a disk kept by its checksums that is not there” |
| /etc/mdadm/mdadm.conf、/etc/mdadm.conf、/etc/lvm/\*\*、/etc/zfs/\*\* | 阵列、卷组在 fstab 里只看得到 /dev/md0、/dev/vg/lv | 没有埋，规则自己会说答不了：阵列、卷组里有什么，要把它们拼起来才知道。/dev/md0、/dev/vg/lv 这样的名字，附注点出来，写明盘上看不出它们在不在。 |
| /boot/grub/grub.cfg、/boot/grub2/grub.cfg、/boot/grub2/grubenv（kernelopts=）、/boot/loader/entries/\*.conf、/efi/loader/entries/\*.conf、/boot/firmware/cmdline.txt、/boot/limine/limine.conf、/boot/extlinux/extlinux.conf、/boot/syslinux/\*.cfg、/boot/uEnv.txt、/etc/kernel/cmdline、\*.efi 里的 .cmdline、\*.efi.extra.d/\*.addon.efi、/loader/addons/\*.addon.efi | root=、resume=、rd.luks.uuid=、rd.lvm.lv=、mount.usr=、systemd.mount-extra=、systemd.swap-extra=、cryptdevice= | 埋了：“a root the boot loader names and that is not there”、“by the kernel's line, as one mount more”、“by the kernel's line, as swap space”、“by the kernel's line, as the place of `/usr`”、“by the kernel's line, as where it slept”、“by the kernel's line, as an encrypted disk” |
| /boot/grub/grub.cfg 和 /boot/efi/EFI/\*/grub.cfg 里的 search --fs-uuid | 引导程序自己要找的分区；ESP 上的那份最常过期 | 埋了：“a partition that the boot loader looks for and that is not there” |
| /etc/initramfs-tools/conf.d/resume、/etc/dracut.conf.d/\*、/etc/default/grub | 休眠用的交换区 UUID；下次更新内核时写进去 | 没有埋，不算错：这些要等下次重做内存盘、重做启动菜单才用得上。现在用的那一个写在启动菜单里，在那里埋。 |
| /etc/init.d/\*、/etc/rc.local、/etc/local.d/\*.start、/etc/conf.d/\{localmount,swap\}、/lib/preinit/\*、/lib/upgrade/\* | 脚本里的 mount /dev/sda3 /data | 埋了：“by a command at boot” |
| ESP 或 /boot 上的 /loader/credentials/\*.cred、/EFI/Linux/\*.efi.extra.d/\*.cred；/etc/credstore/\*、/usr/lib/credstore/\* | 凭据 fstab.extra：几行 fstab，不在 /etc/fstab 里 | 没有埋，不算错：/etc/credstore 里的，要服务自己写明才拿得到（systemd 的说明书，System and Service Credentials 一页）；开机时把它们变成单元、变成挂载的那几个程序，拿的是启动分区或固件交进来的。启动分区上的 .cred 是加密的，盘上读不出里面写了什么。规则见到就回答“没有答案”，写出是哪个文件。 |
| /etc/config/fstab | OpenWrt 自己的挂载表 | 没有埋，不算错：OpenWrt 拿现有的分区来找这张表里的行：表里写着、盘上没有的，它不去挂，也不等。 |
| /etc/auto.master、/etc/auto.master.d/\*.autofs、/etc/auto.\*；/etc/security/pam\_mount.conf.xml | 有人进去才挂的 | 没有埋，那句话不问：有人走进那个目录、有人登录时才挂：开机时不取。 |
| /etc/udev/rules.d/\* 里的 mount | 插上才挂 | 没有埋，那句话不问：插上那块盘才挂：开机时不取，平时也本来就不在。 |

## 系统在这张表里的地方另外挂了东西的，都禁止了那里用不着的东西

规则 `mounts-restricted`：13 处，埋过 9 处，没有埋 4 处。

| 那种错误会在哪里 | 为什么在那里 | 埋过没有 |
| --- | --- | --- |
| /etc/fstab 的第四栏 | defaults 就等于什么也没禁止；后写的盖过先写的（nosuid,suid）；user 自带 nosuid,nodev,noexec，owner 只带 nosuid,nodev | 埋了：“in the list of mounts”、“with an option that a later one takes back”、“with a word that forbids only some of it” |
| /usr/lib/systemd/system/tmp.mount、/etc/systemd/system/tmp.mount、tmp.mount.d/\*.conf | /tmp 的选项在单元里，不在 fstab；drop-in 会盖过 | 埋了：“in a unit that mounts”、“in a file dropped in beside a unit that mounts” |
| home.mount、var.mount、var-tmp.mount、srv.mount、boot.mount、run-lock.mount 等单元，含 .automount | 同上 | 埋了：“in a unit where the administrator keeps his”、“in a unit that mounts when somebody goes there” |
| systemd-gpt-auto-generator 自己挂的 /home、/srv、/var、/var/tmp、/boot、/efi | 哪个文件里都没有写，按分区类型就挂上了：最容易漏 | 没有埋，还没有做到：有的系统照分区表里写的用途自己去挂，哪个文件里都没有写：规则还没有学会看分区表，也还没有说。 |
| /boot/grub/grub.cfg、/boot/grub2/grub.cfg、/boot/grub2/grubenv（kernelopts=）、/boot/loader/entries/\*.conf、/efi/loader/entries/\*.conf、/boot/firmware/cmdline.txt、/boot/limine/limine.conf、/boot/extlinux/extlinux.conf、/boot/syslinux/\*.cfg、/boot/uEnv.txt、/etc/kernel/cmdline、\*.efi 里的 .cmdline、\*.efi.extra.d/\*.addon.efi、/loader/addons/\*.addon.efi | systemd.mount-extra=、rootflags=、mount.usrflags=、systemd.volatile= | 埋了一部分：“by the kernel's line, as one mount more”、“by the kernel's line, in memory”。没有埋的：rootflags= 和 mount.usrflags= 说的是根和 /usr，这两处不在表里。 |
| /etc/init.d/\*、/lib/preinit/\*、/etc/rc.local、/etc/local.d/\*、/etc/inittab 里的 mount | mount -t tmpfs tmpfs /tmp，没有 -o nosuid,nodev | 埋了：“by a command at boot”、“in the command of a script that mounts it” |
| 第一个程序自己挂的 | 选项编在程序里，哪个文件都看不到 | 没有埋，盘上看不出来：选项编在程序里，盘上哪个文件都没有写。 |
| ESP 或 /boot 上的 /loader/credentials/\*.cred、/EFI/Linux/\*.efi.extra.d/\*.cred；/etc/credstore/\*、/usr/lib/credstore/\* | 凭据 fstab.extra 里的挂载 | 没有埋，不算错：/etc/credstore 里的，要服务自己写明才拿得到（systemd 的说明书，System and Service Credentials 一页）；开机时把它们变成单元、变成挂载的那几个程序，拿的是启动分区或固件交进来的。启动分区上的 .cred 是加密的，盘上读不出里面写了什么。规则见到就回答“没有答案”，写出是哪个文件。 |
| /etc/config/fstab | OpenWrt 的挂载表 | 埋了：“in OpenWrt's own list of mounts” |
| 绑定挂载 | /var/tmp 绑到 /tmp、/data/home 绑到 /home：默认沿用原来那个挂载点的选项，要另外写 | 埋了：“as another directory” |
| btrfs 子卷、zfs 数据集（canmount、setuid=off、devices=off） | 选项在数据集的属性里，不在 fstab | 没有埋，规则自己会说答不了：zfs 的选项记在它自己的结构里，这里不认 zfs：那样的分区整个没有看，报告写明是哪一个。btrfs 的子卷也写在 /etc/fstab 里，和别的行一样看。 |
| 只写了一部分的 | /var 有 nodev，/var/log、/var/tmp 另挂却没有 | 埋了：“in the list of mounts” |
| 路径写法不同 | /tmp/、//tmp、\\040；/var/run -\> /run、/usr/tmp -\> /var/tmp | 埋了：“with its path written in another way”、“at a link that leads there” |
