# 开机时让东西跑起来的写法：我们认得的

规则说“我们认得的几种启动写法里，没有出现这份名单上的程序”，认得的就是下面这些。表里没有的写法，规则不知道，也不会说；那是漏报的一个来处，见[论证](../design/0039-method.md)定理 1 和定理 5。

- **读**：命令读得出来，规则逐条看。
- **说**：命令本来读得出来，我们没有读。报告点出是哪个文件，用到它的规则回答“没有答案”。
- **注**：那个文件是一个程序或一份镜像，它会做什么，盘上没有写。报告点出它的名字，回答只管其余的。

规则说的是系统启动时的样子。停止一个服务、让它重读设置、关机、睡眠、更新软件包或整个系统的时候才做的事，不是启动的一部分：读得出来的照样算，因为下一次启动时它已经做过了；只有跑起来才知道的，只写在报告的“没有看的”里，不让规则失去答案。

本页由程序写出，不手改：`cargo run -p sysemble-audit --example look -- --ways`。

| 写法 | 写在哪里 | 怎样对待 |
| --- | --- | --- |
| a command of a unit | every `Exec…=` line of a service, in all places of units, and the text a shell in one is given by `StandardInput=` | 读 |
| a command of a socket | every `Exec…=` line of a socket | 读 |
| a unit another one asks for | `Wants=`, `Requires=`, `BindsTo=`, `Upholds=`, `Sockets=`, `RequiresMountsFor=`, `WantsMountsFor=`, and the directories `.wants`, `.requires`, `.upholds` | 读 |
| a unit started when another one fails or ends | `OnFailure=`, `OnSuccess=` | 读 |
| a unit behind a timer, a path or a socket | `Unit=`, `Service=`, or the same name | 读 |
| a file dropped in beside a unit | `a-b.service.d`, `a-.service.d`, `service.d`, those of a template and of every other name of the unit | 读 |
| a unit switched on by a preset at the first start | `system-preset/*.preset`, where `/etc/machine-id` says that this start is the first | 读 |
| a unit started over the bus | `dbus-1/system-services/*.service`: `SystemdService=`, or `Exec=` without systemd | 读 |
| a unit started by a command | `systemctl start`, `restart`, `isolate`, and for the next start `enable`, `add-wants`, `set-default`, `update-rc.d`, `insserv`, `chkconfig`, `rc-update add`, in anything that is started | 读 |
| something switched on that is not known | the same with a name that only the running system knows | 说 |
| a unit for a line of the fstab | `systemd-remount-fs.service`, `systemd-fsck@.service`, `systemd-growfs@.service`, `systemd-makefs@.service`, by the fields of `/etc/fstab` | 读 |
| a program for an encrypted disk | `/etc/crypttab`: `keyscript=`, and systemd's own for its lines and for those of `/etc/veritytab` and `/etc/integritytab` | 读 |
| a unit whose files are an image | `RootImage=` | 注 |
| a generator that is a script | `system-generators/*`, `user-generators/*` | 读 |
| a generator that is a program | `system-generators/*`, but for systemd's own | 注 |
| a generator of the environment | `system-environment-generators/*`, `user-environment-generators/*` | 读 |
| a hook for sleeping or shutting down | `system-sleep/*`, `system-shutdown/*` | 读 |
| a unit for sleeping or shutting down | what `reboot.target`, `poweroff.target`, `halt.target`, `kexec.target`, `sleep.target` and the like ask for | 读 |
| an update that waits for the next start | `/system-update`, `/etc/system-update`: what `system-update.target` asks for | 读 |
| a unit of a user who lingers | `/var/lib/systemd/linger`, and the units of that user | 读 |
| a unit of every user | `/etc/systemd/user`, `/usr/lib/systemd/user` | 读 |
| a word on the kernel's line | `init=`, `systemd.run=`, `systemd.wants=`, `systemd.unit=`, `systemd.debug_shell`, `single` and the like, `console=` | 读 |
| a word of an entry that may not be the one that starts | the same, where two boot loaders say different things | 说 |
| an initial memory disk | the `initrd` of an entry, `initrd=` on the kernel's line, `initramfs` in `config.txt`, a section of a program for the firmware | 注 |
| a boot loader whose settings are not read | `refind.conf`, `lilo.conf`, `zipl.conf`, `yaboot.conf`, `elilo.conf`, `startup.nsh`, a `boot.scr` that is no plain script | 说 |
| a rule of udev | `udev/rules.d/*.rules`: `RUN`, `PROGRAM`, `IMPORT{program}`, `ENV{REMOVE_CMD}` | 读 |
| a unit a rule of udev asks for | `udev/rules.d/*.rules`: `ENV{SYSTEMD_WANTS}` | 读 |
| a line for BusyBox's mdev | `/etc/mdev.conf` | 读 |
| a line for loading or removing a module | `modprobe.d/*.conf`: `install`, `remove` | 读 |
| a program the kernel is told to start | `kernel.core_pattern`, `kernel.modprobe`, `kernel.hotplug`, `kernel.poweroff_cmd` in `sysctl.d`, or written to `/proc/sys`, `release_agent` of the control groups, and `systemd.early_core_pattern=` | 读 |
| a program the kernel starts by its name | `/sbin/modprobe`, `/sbin/poweroff`, `/sbin/bridge-stp` and the like, where that is a script | 读 |
| a script for the initial memory disk | `/etc/initramfs-tools/scripts/*/*`, `/etc/initramfs-tools/hooks/*` | 读 |
| an interpreter for a kind of files | `binfmt.d/*.conf`, or written to `/proc/sys/fs/binfmt_misc/register` | 读 |
| a program that fetches a key for the kernel | `/etc/request-key.conf`, `/etc/request-key.d/*.conf` | 读 |
| a program that mounts | the file system's name in the fstab and in units: `fuse`, `/sbin/mount.<name>`, `/sbin/fsck.<name>`, `/sbin/mkfs.<name>` | 读 |
| a line for an interface | `/etc/network/interfaces` and what it reads in: `up`, `down` and the like | 读 |
| a script for an interface | `/etc/network/if-*.d/*`, `/usr/libexec/ifupdown-ng/*`, `/sbin/ifup-local` and the like | 读 |
| a script of a dispatcher | those of networkd-dispatcher and of NetworkManager | 读 |
| a hook of a DHCP client | those of dhclient, dhcpcd and udhcpc | 读 |
| a script of pppd | `/etc/ppp/ip-up` and the like | 读 |
| a line of a crontab | `/etc/crontab`, `/etc/cron.d/*`, and the crontabs of accounts | 读 |
| a script of cron | `/etc/cron.daily/*` and the like | 读 |
| a line of anacron | `/etc/anacrontab` | 读 |
| a job of at | `/var/spool/cron/atjobs`, `/var/spool/at` | 读 |
| a line of incron | `/etc/incron.d/*`, `/var/spool/incron/*` | 读 |
| an answer of acpid | `/etc/acpi/events/*` | 读 |
| a key of triggerhappy | `/etc/triggerhappy/triggers.d/*.conf` | 读 |
| a service of inetd | `/etc/inetd.conf`, `/etc/xinetd.d/*` | 读 |
| a program of a supervisor | the settings of supervisord, monit and watchdog, and the scripts of tuned | 读 |
| a hook of an updater of images | `/etc/rauc/system.conf`, `/etc/mender/scripts/*`, `/etc/swupdate.cfg`, `swupdate/conf.d/*` | 读 |
| a script of logrotate | `/etc/logrotate.d/*`, between `postrotate` and `endscript` | 读 |
| a hook of the package manager | `/etc/apt/apt.conf.d/*`: `…-Invoke`, `/etc/dpkg/dpkg.cfg.d/*`: `…-invoke`, `status-logger`, and `/etc/kernel/*.d/*` | 读 |
| a map of autofs that is a program | `/etc/auto.master` | 读 |
| a program of the desktop | `/etc/xdg/autostart/*.desktop`, `/etc/X11/Xsession.d/*`, and the scripts of gdm, lightdm and sddm | 读 |
| a command of the SSH server | `sshd_config`: `AuthorizedKeysCommand`, `AuthorizedPrincipalsCommand`, `ForceCommand`, `Subsystem`; `/etc/ssh/sshrc` | 读 |
| a program at a login | `/etc/pam.d/*`, `/etc/pam.conf`: `pam_exec.so`, and `/etc/update-motd.d/*` for `pam_motd.so` | 读 |
| the profile of a login | `/etc/profile` and what the other shells have like it, and root's own files of the kind | 读 |
| a program that gets a mail | `/etc/aliases`: what stands behind a `|` | 读 |
| a program of the system log | the settings of rsyslog (`binary=`, `^`) and of syslog-ng (`program()`) | 读 |
| a command of the SNMP server | `/etc/snmp/snmpd.conf`: `extend`, `exec`, `sh`, `pass`, `pass_persist` | 读 |
| a command of cloud-init | `runcmd` and `bootcmd` in its settings and in a seed, and user data that is a script | 读 |
| a script of cloud-init | `/var/lib/cloud/scripts/per-*/*` | 读 |
| a file, a link or a copy that is made at the start | `tmpfiles.d/*.conf`, `write_files` of cloud-init, start scripts that write, copy, move, link or change one of the files named here, and units whose `StandardOutput=` is one, where they say what is in it | 读 |
| a file written at the start | the same where only the running system knows what is in it: fetched, unpacked, out of a place that is empty before | 说 |
| a unit of ignition | `/usr/lib/ignition/*.ign`, `/boot/ignition/*.ign`, where the next start is the first | 读 |
| a kept credential | `/etc/credstore/*`, `LoadCredential=`, `SetCredential=`, the kernel's line: `agetty.autologin`, `login.noauth`, `sysctl.extra`, `udev.rules.*` | 读 |
| a kept credential that is not read | the same: `tmpfiles.extra`, `sysusers.extra`, `fstab.extra`, `systemd.extra-unit.*`, `systemd.unit-dropin.*`, and one that is encrypted, also with rules of udev; `loader/credentials/*.cred` and `*.efi.extra.d/*.cred` where the boot partition is mounted | 说 |
| a line of the inittab | `/etc/inittab`, but for those that wait for the shutdown, for keys or for the power; `/etc/initscript` | 读 |
| a numbered script | `/etc/init.d/S??*`, `/etc/rc?.d/S??*` | 读 |
| rc.local | `/etc/rc.local`, `/etc/rc.d/rc.local` | 读 |
| a service of OpenRC | `/etc/runlevels/*/*`, what these need and want, `/etc/local.d/*.start` | 读 |
| the settings of the services of OpenRC | `/etc/conf.d/*`, `/etc/rc.conf`, `/etc/rc.conf.d/*.conf`: what stands in them besides settings | 读 |
| a script that reads others in | the one that stands behind `#!` in them: `/etc/rc.common` | 读 |
| a service of runit or s6 | `run`, `finish`, `log/run` or `up` in a directory for each service, `/etc/cont-init.d/*`; and below `/service`, or where `svscan` and `runsvdir` are told | 读 |
| a service of dinit | `/etc/dinit.d/*` | 读 |
| a line of finit | `/etc/finit.conf`, `/etc/finit.d/*.conf` | 读 |
| a job of upstart | `/etc/init/*.conf` | 读 |
| a service of OpenWrt | `/etc/preinit`, `/lib/preinit/*`, `/etc/rc.d/S??*`, `/etc/uci-defaults/*`, `/etc/hotplug.d/*/*` | 读 |
| the profile of a login without a password | `/etc/profile`, `~/.profile`, where a console logs somebody in by itself | 读 |
| a program of a snap | `snap run` in anything that is started | 注 |
| a name in other settings | any file in `/etc`, `/usr/local/etc` and `/opt` that is in none of these rows and names what a rule looks for like a command | 注 |
| a container or a machine in this one | `/var/lib/docker/containers`, `/etc/containers/systemd`, `systemd-nspawn`, `/etc/libvirt/*/autostart`, `/etc/kubernetes/manifests` | 说 |

## 名单上的程序

按名字认，也认指到它们的软链接。换了名字、做同样事情的程序，规则不知道。

| 做什么 | 名字 |
| --- | --- |
| takes logins as they are typed | `telnetd`, `in.telnetd`, `utelnetd`, `rlogind`, `in.rlogind`, `rshd`, `in.rshd`, `rexecd`, `in.rexecd`, `ftpd`, `in.ftpd`, `vsftpd`, `proftpd`, `pure-ftpd`, `bftpd` |
| connects the network with another program | `nc`, `ncat`, `netcat`, `nc.traditional`, `nc.openbsd`, `socat`, `tcpsvd`, `tcpserver`, `websocketd` |
| gives out a shell in a browser | `ttyd`, `gotty`, `shellinaboxd`, `wetty` |
| gives out an editor with a terminal in a browser | `code-server`, `openvscode-server`, `jupyter`, `jupyter-lab`, `jupyter-notebook`, `jupyter-server` |
