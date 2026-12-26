# 说会启动的，是不是真的启动了（2026-12-26）

报告里有几条规则要先知道：这台机器开机以后，会自己启动哪些东西。程序只看盘，不开机。所以要真的开一次机，看它说得对不对。

- **怎么做**：`tools/method/what-starts.sh`。拷一份系统，放进 48 个记号。每个记号换一种办法等着被启动，启动了就把自己的名字写到控制台上。先让程序看盘，写下它认为会启动哪些；再开机，看控制台上出现哪些。两张单子逐个比。
- **哪台机器**：Ubuntu 24.04 的一个小系统（systemd 255，带 cron、udev、D-Bus），内核 6.8.0，在 QEMU 里开机。处理器是模拟的，所以很慢。
- **看的是哪一版**：树 `c3029363`。逐个比的结果在[同名目录](2026-12-26-what-really-starts/compare.log)里。

## 没做好的

当天先开过一次机，27 个记号，都对得上。后来加到 48 个，第一次比有 4 个对不上：下面第 1、2 条各一个，第 4 条两个。第 3 条是再开机时看出来的。程序都改了，又开了一次机，后面写的结果是改过以后的。

1. **`run-parts` 后面写的不是完整的路径，就没有跟进去。** 脚本先 `cd` 到一个目录，再写 `run-parts parts`，里面的脚本启动了，程序没有说。
2. **旧式脚本关机时还会再跑一次，程序没有说。** `/etc/rc5.d` 里的脚本开机时带着 `start` 跑，关机时带着 `stop` 跑。
3. **`run-parts` 的目录里，没有执行权限的文件不会启动，程序说会。** 这是改第一条的时候带出来的。
4. **程序不分“一定会”和“看情况”。** 有两个记号它说了，其实没有启动：一个写在 `if` 里，条件是一个没有的文件；一个写在没有人叫的函数里。程序其实知道这是“看情况”，但印出来的单子上没有写。现在写出来了，这两个就不算错。

另外，中间有一次机器太忙，串口等不到，没有人被登录进去，跟登录有关的五个都没有启动。那一次不算，脚本改成等久一些。

## 结果

48 个记号：启动了 38 个，没有启动 10 个，跟程序说的都对得上。其中 3 个程序说的是“看情况”：1 个启动了，2 个没有。

**会启动的 38 个。** 括号里是记号的名字。

| 在哪里 | 怎样启动 |
| --- | --- |
| 服务自己写着 | 主命令（exec-start）；主命令之前先问一句的（exec-condition）；停下时的（exec-stop、exec-stop-post）；写在旁边的文件里，对名字开头一样的服务都算的（drop-in-by-prefix）；先换目录、再跑一个只写了名字的脚本（working-directory）；把自己说的话写成一个 cron 文件，cron 再照着启动（output-of-a-service） |
| 别的东西带起来 | 另一个服务失败以后（on-failure）、做完以后（on-success）；过一会儿（timer）；有了一个文件（path-exists）；打开一个套接字之前（socket-start-pre）；第一次开机时由预设打开（preset）；脚本里写着 `systemctl start`（systemctl-start）；内核命令行上点了名（kernel-line-wants） |
| 生成服务的程序，和旧式脚本 | 这种程序自己是一个脚本（generator）；只管环境变量的那种（environment-generator）；它写出来的服务（unit-by-a-generator）；`/etc/rc.local`（rc-local）；`/etc/rc5.d` 里的脚本，开机一次、关机一次（old-script-start、old-script-stop） |
| 脚本里面 | 先 `cd` 再跑（from-another-place）；一张单子里的每一个（one-of-a-list）；命令写在读进来的设置里（settings-read-in）；一个目录里的全部（all-of-a-directory） |
| 内核和设备 | 有程序崩溃时（core-pattern）；有设备出现时（udev-run、udev-systemd-wants）；挂载一种叫 `own` 的文件系统时（mount-helper） |
| 开机时才写出来的 | `tmpfiles.d` 写出一个 cron 文件（tmpfiles-crontab） |
| 登录 | 串口上自动登录的 root 读的文件（autologin-profile、profile-of-all、settings-of-the-shell）；登录时 PAM 跑的（login-module）；登录时显示的话是脚本写的（message-of-the-day）；一个用户不登录也留着的服务（unit-of-a-user） |
| 关机 | 关机时才要的服务（poweroff-target）；关机最后一步的目录（shutdown-hook） |

**不会启动的 10 个**：写好了没有打开（idle）；条件不成立（condition）；命令被旁边的文件清空（emptied-by-a-drop-in）；内核命令行挡住了（masked-by-the-kernels-line）；放在该放链接的目录里，自己却不是链接（no-link）；cron 文件开机时先被删掉（taken-away-by-tmpfiles）；没有执行权限（one-that-may-not-be-started）；写在脚本的 `exit` 后面（after-the-end）；写在走不到的那一支里（branch-not-taken）；写在没有人叫的函数里（function-nobody-calls）。后面这两个，程序说的是“看情况”。

**两个叠在 `/usr` 上的扩展**，里面有同一个文件：程序说 own-10 在 own-9 上面，真的也是。

## 没有试的

- 只有这一个系统、这一个版本。用 OpenRC、BusyBox、procd、runit 的，这里没有开过机；程序里关于它们的说法，靠说明书和一条条的小测试。
- 会改账户的命令，没有在这里比。那是另外用随机脚本真跑过的，写在 `src/facts/start_accounts.rs` 的开头。
- 内存盘里启动的、桌面登录以后启动的、要等几小时的定时任务、装载内核模块时跑的命令、`kexec`、真的机器。
- 编译好的程序自己再去启动什么，盘上看不出来，报告里只写它的名字。
