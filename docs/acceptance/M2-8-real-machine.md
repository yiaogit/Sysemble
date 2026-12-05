# M2-8 真机：保存点、恢复、差异

> 这一轮的不符之处在第二轮重做，见文末。

- 日期：2026-12-05；HEAD `dfec62a`；开始/结束指纹 **`0c1a12b6fe537323`**。材料 `/tmp/m21r/repo/t-main.yaml` 在。
- 构建：`cargo build`（`CARGO_HOME=/tmp/m22-cargo`）、`tools/build-guest.sh`、`engine/vm/macos/build.sh` 成功；工位工具 sha256 `abb545946c4b24944b4e868db28252bd276b64941bbe8c940185042579cba6c9`。
- 新的 `SYSEMBLE_HOME=/tmp/m21r/home14`；共享目录 `/tmp/m21r/repo`。
- 记录里“测试口令”指临时镜像的测试口令；原文没有写进本文、命令行、交回或文件名。

## A. 脚本：直接测工具

**没做到/部分不符合。** 脚本输出全文：

```text
# 1. a disk with a partition table: ext4 with a system, a small ext4, vfat, nothing, xfs
ok 1 - the disk is made
# 2. a target on it: started with the real emulator, stopped, disks kept
ok 2 - a stopped target with an overlay, a blank disk and firmware variables
# 3. the first save point
ok 3 - t1 holds exact copies, with the digests it reported
# 4. the disk changes as a run and a power cut would leave it
ok 4 - the current disk has a journal waiting to be replayed
# 5. compare t1 with now
  compared partitions of main are []
  skipped is [{'disk': 'disk-1', 'partition': 0, 'reason': 'no filesystem this tool mounts (first bytes 0000000000000000)'}, {'disk': 'main', 'partition': 1, 'reason': 'cannot open /dev/nbd1p1: No such file or directory (os error 2)'}, {'disk': 'main', 'partition': 2, 'reason': 'cannot open /dev/nbd1p2: No such file or directory (os error 2)'}, {'disk': 'main', 'partition': 3, 'reason': 'cannot open /dev/nbd1p3: No such file or directory (os error 2)'}, {'disk': 'main', 'partition': 4, 'reason': 'no filesystem this tool mounts (first bytes 0000000000000000)'}, {'disk': 'main', 'partition': 5, 'reason': 'cannot open /dev/nbd1p5: No such file or directory (os error 2)'}]
  partition 2 was not skipped for a failed mount: 'cannot open /dev/nbd1p2: No such file or directory (os error 2)'
target_saves_root: FAILED: the comparison is not what was done to the disk
```

- **停在 #5 比较**；`ok` **4 项**，最后一行是 `target_saves_root: FAILED: the comparison is not what was done to the disk`。
- 脚本总共 **2.868 s**（历史里 `env.exec` 的 `duration_ms`）。
- 三条现场命令输出（`a-diagnostics.txt`）：`findmnt` 没有 `sysemble-saves-root`；`/sys/block/nbd*/pid` 无输出；`/var/tmp` 无 `saves-root`；dmesg 尾部只有 nbd 的 `NBD_DISCONNECT` / `Disconnected due to user request`。脚本退出时自行清理，没有手工清。

## B. 经命令行：契约验收第 12 条

1. **符合。** `up --file t-main.yaml` 成功；`wait --stage login` 30.81 s（serial）；`echo $HOME` 为 `/home/m2btest`。
2. **符合。** 运行时 `target checkpoint dev` → rc **75**、0.05 s，stderr 含 `target down dev --keep`。
3. **符合。** `down --keep` 后 stopped；文本 status 没有 `checkpoints` 行（空）。
4. **符合。** `target checkpoint dev` → 一行 `t1`、rc 0、**0.08 s**；status 有 `checkpoints: t1`。
5. **不符合。** `up`、`wait` 均成功；`exec 'echo made-after-t1 > ~/m28-l13.txt; sync; echo done'` 连续三次都失败：

```text
rc 72 SYSEMBLE_GUEST_UNREACHABLE: could not log in ... kex_exchange_identification: read: Connection reset by peer
```

串口显示 `ssh.service` 反复 `Failed to start`：
`[FAILED] Failed to start ssh.servic… - OpenBSD Secure Shell server.`，所以文件没有创建。三次重试分别记在 `b5-write*.err`，最后仍 `down --keep`。

6. **不符合。** `target diff dev --from t1 --wait` rc 0、**1.56 s**，但实际：

```text
  job        jn6eteyg26v
  state      succeeded
  exit_code  0
target diff: t1 -> now
firmware variables: changed
skipped: disk-1, partition 0: no filesystem this tool mounts (first bytes 0000000000000000)
skipped: main, partition 1: cannot open /dev/nbd1p1: No such file or directory (os error 2)
skipped: main, partition 14: no filesystem this tool mounts (first bytes 5256be1b81e83901)
skipped: main, partition 15: cannot open /dev/nbd1p15: No such file or directory (os error 2)
```

没有 `main, partition 1 (ext4)` 那一段，也没有 `<家目录>/m28-l13.txt`；**根分区在 `skipped` 里**。JSON（1,645 bytes）里 `firmware_vars:"changed"`；`skipped` 四项同上；`timings_ms`：

```json
{"compare":0.0,"dismantle":78.0,"expose":1292.0,"host_total":1424,"mount":0.0,"total":1377.0}
```

7. **符合。** `restore t1` rc 0、**0.08 s**，两行 `restored t1` / `the disks are back to t1; boot numbers and logs continue`。
8. **部分不符合。** `up`、`wait` 成功，但 `ls ~/m28-l13.txt` 仍是 rc 72 `GUEST_UNREACHABLE`（不是文件不在的普通非 0）；`status --json` 的 `checkpoints` 仍是 `["t1"]`。
9. **符合。** 停着后：
   - `restore t9` rc 68、0.09 s，消息含 `t9` 与 `it has: t1`。
   - `diff --from t1 --to t1` rc 64、0.01 s。
   - `restore c1` rc 64、0.00 s，消息指出名字格式。
   - `diff --from t1`（不带 `--wait`）rc 0，给出任务号 `j5uolng6ln2`；`job wait` rc 0、0.01 s，结果与第 6 步同形（同样四项 skipped）。第一次解析任务号时把下一行 `sysemble` 也带进去了，得到 `job '... sysemble'` rc 68；用正确任务号重试成功。
10. **符合。** `history --json` 27 条；`target.checkpoint`、`target.restore`、`target.diff` 都在（含 `checkpoint: dev -> t1`、`restore: t1 -> t1`、`diff: t1`、`checkpoint` 的 BUSY 记录）。

## C. 2 GiB 空盘

**没做到。** `target up` 成功；`wait --stage login` **20.4 s**；`target exec dev -- lsblk` rc **72**、0.20 s：

```text
error: SYSEMBLE_GUEST_UNREACHABLE: could not log in ... Connection reset by peer
```

无法在运行中的被测机里认出那块空盘，因此没有执行 `dd`；没有向任何盘写 2 GiB，C2–C6 不做。

## 收尾

`target down`、`sudo rm -f /var/tmp/m28r-guest`、`rm -rf /work/m28r`、`env rm dev`、testhost 停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。

开始/结束 HEAD **`dfec62a`**；指纹 **`0c1a12b6fe537323`**；`git status --short --untracked-files=all` 从 **42** 行变为 **43** 行（只多本记录）。

## 量到的数

| 项 | 数 |
|---|---:|
| A 脚本 | 2.868 s；4 个 ok，第 5 项 FAILED |
| B1 登录 | 30.81 s |
| B2 BUSY checkpoint | 0.05 s |
| B4 checkpoint t1 | 0.08 s |
| B5 三次 exec 写文件 | 均 `GUEST_UNREACHABLE` |
| B6 diff（文本 / JSON） | 1.56 s / 1.50 s |
| B6 diff timings_ms | total 1377.0（expose 1292.0，dismantle 78.0，host_total 1424） |
| B7 restore | 0.08 s |
| B8 up/wait | 失败 exec；status checkpoints `t1` |
| B9 t9 / same / c1 / job wait | 0.09 / 0.01 / 0.00 / 0.01 s |
| C1 登录 / lsblk | 20.4 s / 0.20 s，lsblk 失败 |
| C 2 GiB 写入 | 没做到 |

## 与期望不同

- A 脚本 #5 失败：`compared partitions of main are []`，`main` 的 p1/p2/p3/p5 都因 `cannot open /dev/nbd1p1` 等被跳过；只过了 4 项。
- B5 写文件失败：被测机 `ssh.service` 启动失败（串口 `Failed to start ssh.service`），不是命令本身返回；B8、C1 同样受影响。
- B6 根分区进了 `skipped`，没有显示 `m28-l13.txt`；`firmware_vars` 是 `changed`。
- C 无法执行。

## 第二轮（2026-12-05）

- HEAD `dfec62a`；开始/结束指纹 **`0a3c5691996f9fd5`**；材料在。重新跑了 `cargo build`、`tools/build-guest.sh`、`engine/vm/macos/build.sh`；工位工具 sha256 `417ff0cf0b2ea7bd77b8c524da8323b5c7fd91077351870516b55d68c8a3af08`。新的 `SYSEMBLE_HOME=/tmp/m21r/home15`。
- 口令原文没有写进本文、命令行或文件名。

## A. 脚本：直接测工具

**没做到。** 脚本输出全文：

```text
# 1. a disk with a partition table: ext4 with a system, a small ext4, vfat, nothing, xfs
ok 1 - the disk is made
# 2. a target on it: started with the real emulator, stopped, disks kept
ok 2 - a stopped target with an overlay, a blank disk and firmware variables
# 3. the first save point
ok 3 - t1 holds exact copies, with the digests it reported
# 4. the disk changes as a run and a power cut would leave it
ok 4 - the current disk has a journal waiting to be replayed
# 5. compare t1 with now
target_saves_root: FAILED: diff: {"error":{"code":"internal","message":"cannot protect /var/tmp/sysemble-saves-root.gufTHz/state/diff.tmp/m-main-1: Read-only file system (os error 30)"}}
```

- 停在 **#5**；**4 个 ok**；最后一行是上面那句 `FAILED: diff: ... Read-only file system`。
- 这次没有 `skipped is […]` 行（在 diff 内部错误之前就退出了），所以无法贴。
- 三条现场命令：无 `sysemble-saves-root` 挂载、无 nbd pid、无 `/var/tmp` 的 `saves-root`；dmesg 尾部显示 nbd0/nbd1 的断开与 `unable to read partition table`（`a-diagnostics.txt`）。脚本退出时自行清理。
- 脚本总耗时**没量到**：外层 `time` 文件为空，`set -e` 在脚本 rc 1 时提前退出；历史 `env.exec` 也未记录本次（A 的输出仍可对时，但时间未写入）。

## B. 经命令行：契约验收第 12 条

1. **符合。** `up`、`wait` 30.47 s；`$HOME` 为 `/home/m2btest`；新增 `exec 'sync; echo synced'` → `synced`。
2. **符合。** 运行时 checkpoint rc 75、0.04 s，stderr 含 `target down dev --keep`。
3. **符合。** down 后 stopped；checkpoints 空。
4. **符合。** checkpoint 输出 `t1`、rc 0、0.10 s；status 有 `t1`。
5. **符合。** up no file、wait 20.7 s；`exec 'echo made-after-t1 > ~/m28-l13.txt; sync; echo done'` rc 0、输出 `done`；`down --keep` 成功。**先 sync 后 SSH 没有再失败。**
6. **不符合。** `diff dev --from t1 --wait` rc 79、1.76 s：

```text
waiting for job j7gefe7skox; Ctrl-C only stops waiting, the job continues; use `sysemble job cancel j7gefe7skox` to cancel
job: j7gefe7skox
error: SYSEMBLE_INTERNAL: the target driver failed (Internal): cannot protect /var/tmp/sysemble-target/diff.tmp/m-main-1: Read-only file system (os error 30)
retryable: no
```

没有 `target diff: t1 -> now`、没有根分区段、没有 `m28-l13.txt`；`firmware_vars` 没有可记的值（job 失败）。JSON 也是同一错误（`b6-diff.json`）。
7. **符合。** restore t1 rc 0、0.10 s；两行 `restored t1` / `the disks are back to t1; boot numbers and logs continue`。
8. **符合。** up、wait 20.5 s；`ls ~/m28-l13.txt` rc 2（`No such file or directory`）；status `checkpoints:["t1"]`、`state:"running"`。
9. **符合。** 停着后：`restore t9` rc 68、0.09 s；`diff t1 --to t1` rc 64、0.02 s；`restore c1` rc 64、0.00 s；`diff t1`（不带 `--wait`）给出任务号 `jqcobd59uf0`；`job wait` **rc 79**，同一 `Read-only file system` 错误（不是第 6 步同形的成功结果）。
10. **符合。** `history --json` 22 条；含 `target.checkpoint`、`target.restore`、`target.diff` 记录（`checkpoint: dev -> t1`、`restore: t1 -> t1`、`diff: t1`、checkpoint 的 BUSY 记录）。

## C. 2 GiB 空盘

**部分不符合 / 没有 2 GiB。**

- C1：登录 21.3 s；`lsblk` 只有空盘 **vdb 1,073,741,824 bytes（1 GiB）**；vda 是主盘，vdc 是 8 MiB 配置盘。没有 2 GiB 的空盘。按要求只写 vdb：

```text
$ sudo dd if=/dev/urandom of=/dev/vdb bs=1M count=2048 oflag=direct; sync; echo written
rc 0, real 13.08
dd: error writing '/dev/vdb': No space left on device
1025+0 records in
1024+0 records out
1073741824 bytes (1.1 GB, 1.0 GiB) copied, 12.2745 s, 87.5 MB/s
written
```

实际只写了 **1 GiB**，第 1025 个记录就 `No space left`；没有向主盘或配置盘写。
- C2：down 后 `disk-1.qcow2` **1,074,135,040 bytes**；overlay 22,085,632；`df` 的 `/var/tmp` 可用 9,743,802,368 bytes。
- C3：第一次“checkpoint 后台 + status/up”时 checkpoint 抢跑失败（`checkpoint_rc=75`，up 已启动）；重做时先起 checkpoint 再 0.05 s 后 status/up：
  - `checkpoint` rc 0、输出 **`t2`**；
  - `status` rc 0、state `stopped`；
  - `up` rc **75** `SYSEMBLE_BUSY: the target is busy with another operation`。
- C4：`diff t1 --wait` rc 79、1.76 s，同一个 `cannot protect ... Read-only file system`；没有输出可看的 skipped 行。
- C5：restore t1 0.12 s；up 成功；wait login 21.6 s；down 成功。
- C6：status rc 68；`/var/tmp/sysemble-target` 不存在（`ls` rc 2）。

## D. 查因：不 sync 就停

- D1：`up --file`、login 28.48 s；wait 返回到 down 发出 **0.061 s**；`down --keep`。
- D2：up、login 21.3 s；三次 `exec -- true` 全部 **rc 0**。第一次**没有复现**。
- 重复 D1：up --file、login 32.0 s；wait 到 down **0.084 s**；down --keep。
- 重复 D2：up、login 21.3 s；`exec -- true` **rc 72** `SYSEMBLE_GUEST_UNREACHABLE`，连续三次都失败。**复现。**
- 串口最后 20 行有 `[FAILED] Failed to start ssh.servic… - OpenBSD Secure Shell server.`。
- `target down --keep` 后运行 `m2-8-why-no-login.sh`，全文：

```text
== root partition: /dev/nbd0p1
== /etc/ssh (size, time, name)
   
4096 2026-12-05 06:19:00.432000000 .
4096 2026-12-05 06:18:52.552000000 ..
573928 2026-05-05 10:26:56.000000000 moduli
1650 2026-05-05 10:26:56.000000000 ssh_config
4096 2026-05-05 10:26:56.000000000 ssh_config.d
0 2026-12-05 06:19:00.368000000 ssh_host_dsa_key
0 2026-12-05 06:19:00.368000000 ssh_host_dsa_key.pub
0 2026-12-05 06:19:00.396000000 ssh_host_ecdsa_key
0 2026-12-05 06:19:00.396000000 ssh_host_ecdsa_key.pub
0 2026-12-05 06:19:00.432000000 ssh_host_ed25519_key
0 2026-12-05 06:19:00.432000000 ssh_host_ed25519_key.pub
0 2026-12-05 06:19:00.124000000 ssh_host_rsa_key
0 2026-12-05 06:19:00.128000000 ssh_host_rsa_key.pub
342 2020-02-28 15:44:52.000000000 ssh_import_id
3245 2026-11-30 04:46:09.210728891 sshd_config
4096 2026-12-05 06:19:02.456000000 sshd_config.d
== host key files that are empty
/etc/ssh/ssh_host_ed25519_key
/etc/ssh/ssh_host_ed25519_key.pub
/etc/ssh/ssh_host_ecdsa_key
/etc/ssh/ssh_host_dsa_key.pub
/etc/ssh/ssh_host_rsa_key.pub
/etc/ssh/ssh_host_ecdsa_key.pub
/etc/ssh/ssh_host_rsa_key
/etc/ssh/ssh_host_dsa_key
== other empty regular files changed in the last boot or two, under /etc and /var/lib (first 40)
/etc/ssh/ssh_host_ed25519_key
/etc/ssh/ssh_host_ed25519_key.pub
/etc/ssh/ssh_host_ecdsa_key
/etc/ssh/ssh_host_dsa_key.pub
/etc/ssh/ssh_host_rsa_key.pub
/etc/ssh/ssh_host_ecdsa_key.pub
/etc/ssh/ssh_host_rsa_key
/etc/ssh/ssh_host_dsa_key
/var/lib/systemd/timers/stamp-apt-daily-upgrade.timer
/var/lib/systemd/timers/stamp-man-db.timer
/var/lib/systemd/timers/stamp-fstrim.timer
/var/lib/systemd/timers/stamp-e2scrub_all.timer
/var/lib/systemd/timers/stamp-apt-daily.timer
/var/lib/cloud/instances/m2b-config-01/vendor-data.txt
/var/lib/cloud/instances/m2b-config-01/sem/config_set_passwords
/var/lib/cloud/instances/m2b-config-01/sem/config_grub_dpkg
/var/lib/cloud/instances/m2b-config-01/sem/config_locale
/var/lib/cloud/instances/m2b-config-01/sem/config_ssh_import_id
/var/lib/cloud/instances/m2b-config-01/vendor-data2.txt
== what the ssh service wrote to the target's journal (last 30 lines)
Dec 05 06:19:23 m2b-test sshd[339]: sshd: no hostkeys available -- exiting.
Dec 05 06:19:23 m2b-test systemd[1]: ssh.service: Control process exited, code=exited, status=1/FAILURE
Dec 05 06:19:23 m2b-test systemd[1]: ssh.service: Failed with result 'exit-code'.
Dec 05 06:19:23 m2b-test systemd[1]: Failed to start ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:23 m2b-test systemd[1]: ssh.service: Scheduled restart job, restart counter is at 2.
Dec 05 06:19:23 m2b-test systemd[1]: Stopped ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:23 m2b-test systemd[1]: Starting ssh.service - OpenBSD Secure Shell server...
Dec 05 06:19:23 m2b-test sshd[343]: sshd: no hostkeys available -- exiting.
Dec 05 06:19:23 m2b-test systemd[1]: ssh.service: Control process exited, code=exited, status=1/FAILURE
Dec 05 06:19:23 m2b-test systemd[1]: ssh.service: Failed with result 'exit-code'.
Dec 05 06:19:23 m2b-test systemd[1]: Failed to start ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:24 m2b-test systemd[1]: ssh.service: Scheduled restart job, restart counter is at 3.
Dec 05 06:19:24 m2b-test systemd[1]: Stopped ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:24 m2b-test systemd[1]: Starting ssh.service - OpenBSD Secure Shell server...
Dec 05 06:19:24 m2b-test sshd[345]: sshd: no hostkeys available -- exiting.
Dec 05 06:19:24 m2b-test systemd[1]: ssh.service: Control process exited, code=exited, status=1/FAILURE
Dec 05 06:19:24 m2b-test systemd[1]: ssh.service: Failed with result 'exit-code'.
Dec 05 06:19:24 m2b-test systemd[1]: Failed to start ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:24 m2b-test systemd[1]: ssh.service: Scheduled restart job, restart counter is at 4.
Dec 05 06:19:24 m2b-test systemd[1]: Stopped ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:24 m2b-test systemd[1]: Starting ssh.service - OpenBSD Secure Shell server...
Dec 05 06:19:24 m2b-test sshd[350]: sshd: no hostkeys available -- exiting.
Dec 05 06:19:24 m2b-test systemd[1]: ssh.service: Control process exited, code=exited, status=1/FAILURE
Dec 05 06:19:24 m2b-test systemd[1]: ssh.service: Failed with result 'exit-code'.
Dec 05 06:19:24 m2b-test systemd[1]: Failed to start ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:24 m2b-test systemd[1]: ssh.service: Scheduled restart job, restart counter is at 5.
Dec 05 06:19:25 m2b-test systemd[1]: Stopped ssh.service - OpenBSD Secure Shell server.
Dec 05 06:19:25 m2b-test systemd[1]: Start request repeated too quickly.
Dec 05 06:19:25 m2b-test systemd[1]: ssh.service: Failed with result 'exit-code'.
Dec 05 06:19:25 m2b-test systemd[1]: Failed to start ssh.service - OpenBSD Secure Shell server.
== done
```

- D4 三条检查都无输出（`findmnt`、nbd pid、`/var/tmp` 的 `m28-why`）。
- D5 `target down`；`target status` rc 68。

## 量到的数

| 项 | 数 |
|---|---:|
| A 脚本 | 未量到；4 个 ok，#5 失败 |
| B1 登录 / sync | 30.47 s / rc 0 |
| B2 BUSY checkpoint | 0.04 s |
| B4 checkpoint t1 | 0.10 s |
| B5 up/登录/write | 20.7 s / rc 0 |
| B6 diff | 1.76 s，`SYSEMBLE_INTERNAL` |
| B7 restore | 0.10 s |
| B8 up/登录/ls | 20.5 s / rc 2 |
| B9 t9 / same / c1 / job wait | 0.09 / 0.02 / 0.00 / 0.01 s（job wait rc 79） |
| C 1 GiB dd | 13.08 s，1,073,741,824 bytes，No space |
| C3 checkpoint t2 | 无计时；status rc 0，up rc 75 |
| C4 diff | 1.76 s，`SYSEMBLE_INTERNAL` |
| C5 restore / 登录 | 0.12 s / 21.6 s |
| D1 登录 / down 间隔 | 28.48 s / 0.061 s |
| D2（第一次）exec true ×3 | 都 rc 0，未复现 |
| D 重复登录 / 间隔 / exec | 32.0 s / 0.084 s / rc 72，复现 |
| D 脚本 / 收尾 | 0.52 s；无残留 |

## 与期望不同

- A 脚本 #5 没通过，4 个 ok；错误是 `cannot protect .../diff.tmp/m-main-1: Read-only file system`，没有 `skipped is` 行。
- B6 diff 与 B9 job wait 都是 `SYSEMBLE_INTERNAL`，同一句 `Read-only file system`；`firmware_vars` 没有可记值。
- C 空盘只有 **1 GiB**，不是 2 GiB；`dd count=2048` 只写了 1 GiB，报 `No space left`。
- C3 第一次“同时”checkpoint 被 up 抢跑（checkpoint rc 75）；重做先起 checkpoint 才得到 `t2`，status stopped，up BUSY。
- D 第一次没复现；重复时复现：`ssh.service` 日志为 `sshd: no hostkeys available -- exiting.`，`/etc/ssh/ssh_host_*` 八个文件都是 0 字节。

## 第三轮（2026-12-05）

- HEAD `dfec62a`；开始/结束指纹 **`e2afbfcd61b722c5`**；重新跑了三条构建命令；工位工具 sha256 `22294ce7a8fb8d74c172c8de06688eed31a67d3207bdab115acd3d8c63e0a653`。`SYSEMBLE_HOME=/tmp/m21r/home16`。
- 口令原文没有写进本文、命令行或文件名；这一轮不做 D。

## A. 脚本：直接测工具

**符合。** 脚本退出码 **0**，共 **17 行 `ok`**，最后一行：
```text
# 1. a disk with a partition table: ext4 with a system, a small ext4, vfat, nothing, xfs
ok 1 - the disk is made
# 2. a target on it: started with the real emulator, stopped, disks kept
ok 2 - a stopped target with an overlay, a blank disk and firmware variables
# 3. the first save point
ok 3 - t1 holds exact copies, with the digests it reported
# 4. the disk changes as a run and a power cut would leave it
ok 4 - the current disk has a journal waiting to be replayed
# 5. compare t1 with now
ok 5 - the comparison lists exactly what was done, the journal-only file included, and changed nothing
ok 6 - a pair of which only the older side mounts is skipped and nothing stays mounted; two xfs states mount side by side
# 6. a second save point, and the two compared with each other
ok 7 - t1 against t2 gives the same list
# 7. back to t1
ok 8 - the disks are t1 again, byte for byte, and both save points are still there
# 8. a save point that was tampered with is refused and nothing changes
ok 9 - mismatch, and the current disks were not touched
# 9. a restore that is cut off after the first file is finished by the next command
ok 10 - rolled forward: all three files are t2
# 10. a restore that is cut off before the marker leaves the disks alone
ok 11 - not started: the disks are as they were
# 11. a comparison that is cut off while things are mounted is taken down by the next command
ok 12 - the next comparison cleared the leftovers and ran
# 12. a save that is cut off, twice, leaves no half save point
ok 13 - the next save is t4 and the two half ones are gone
# 13. a restore that is cut off right after its marker is finished by down --keep
ok 14 - down --keep rolled it forward: all three files are t1
# 14. no room: refused, and nothing is left or changed
ok 15 - no_space three times, and everything is as it was
# 15. a comparison that is told to stop leaves nothing, wherever it was
  (it ended with exit 143)
ok 16 - nothing mounted, nothing attached, and the next comparison runs
# 16. the target starts on the restored disks, and going down removes everything
ok 17 - down takes the leftovers and the save points with it
target_saves_root: all 17 checks passed
```
脚本外部计时：**16.238 s**（从发出到返回；脚本 rc 0，计时没有丢）。

## B. 经命令行：契约验收第 12 条

1. **符合。** `up`、`wait` 27.1 s；`$HOME=/home/m2btest`；`exec "sync; echo synced"` → `synced`。
2. **符合。** 运行时 checkpoint rc **75**、stderr 的 `next` 原样：
```text
error: SYSEMBLE_BUSY: the target of `dev` is running; save points are taken, restored and compared only while it is stopped
next: stop it and keep its disks: sysemble target down dev --keep (that is a power cut: what the target has not written to its disk yet is lost, so first run: sysemble target exec dev -- sync)
retryable: yes
```

3. **符合。** down 后 stopped；checkpoints 空。
4. **符合。** checkpoint 输出 `t1`、rc 0、**0.07 s**；status 有 `t1`。
5. **符合。** up、wait 20.8 s；`exec "echo made-after-t1 > ~/m28-l13.txt; sync; echo done"` rc 0、`done`；down keep。
6. **符合。** `diff dev --from t1 --wait` rc 0、**2.41 s**，全文：
```text
job        jge3r9dkpx6
  state      succeeded
  exit_code  0
target diff: t1 -> now
firmware variables: changed
main, partition 1 (ext4)
  files:
    added: 1
      /home/m2btest/m28-l13.txt
  packages (dpkg):
  services (systemd):
  accounts:
main, partition 15 (vfat), files only: no differences
skipped: disk-1, partition 0: no filesystem this tool mounts (first bytes 0000000000000000)
skipped: main, partition 14: no filesystem this tool mounts (first bytes 5256be1b81e83901)
```
```json
{
  "skipped": [
    {
      "disk": "disk-1",
      "partition": 0,
      "reason": "no filesystem this tool mounts (first bytes 0000000000000000)"
    },
    {
      "disk": "main",
      "partition": 14,
      "reason": "no filesystem this tool mounts (first bytes 5256be1b81e83901)"
    }
  ],
  "firmware_vars": "changed",
  "timings_ms": {
    "compare": 626.0,
    "dismantle": 46.0,
    "expose": 1537.0,
    "host_total": 2296,
    "mount": 53.0,
    "total": 2268.0
  }
}
```
   `--json` 全文存 `b6-diff.json`；根分区没有进 `skipped`。比较进行中在工位里 `findmnt ... grep diff.tmp` **没有输出**（已来不及），比较结束后再查也没有输出。

7. **符合。** restore t1 rc 0、**0.11 s**；两行回执正确。
8. **符合。** up、wait 21.1 s；`ls ~/m28-l13.txt` rc 2（文件不在）；status `checkpoints:["t1"]`、running。
9. **符合。** `restore t9` 68/0.06 s；`diff t1 --to t1` 64/0.01 s；`restore c1` 64/0.00 s；`diff t1`（不带 `--wait`）给出任务号，`job wait` rc 0、结果与第 6 步同形（root 无差异、disk-1 被 skipped）。
10. **符合。** history 里 target 方法：
```text
4 target.up ok up: dev
5 target.exec ok exec: echo $HOME
6 target.exec ok exec: sync; echo synced
7 target.checkpoint SYSEMBLE_BUSY checkpoint: dev
8 target.down ok down: dev
9 target.checkpoint ok checkpoint: dev -> t1
10 target.up ok up: dev
11 target.exec ok exec: echo made-after-t1 > ~/m28-l13.txt; sync; echo done
12 target.down ok down: dev
13 target.diff ok diff: t1
14 target.diff ok diff: t1
15 target.restore ok restore: t1 -> t1
16 target.up ok up: dev
17 target.exec ok exec: ls ~/m28-l13.txt
18 target.down ok down: dev
19 target.restore SYSEMBLE_NOT_FOUND restore: t9
20 target.diff SYSEMBLE_INVALID_ARGUMENT diff: t1
21 target.diff ok diff: t1
22 target.diff ok diff: t1
25 target.up ok up: dev
26 target.exec ok exec: lsblk -b -o NAME,SIZE,TYPE,FSTYPE,MOUNTPOINT
27 target.exec ok exec: sudo dd if=/dev/urandom of=/dev/vdb bs=1M count=1000 oflag=direct; sync; echo written
28 target.down ok down: dev
31 target.up SYSEMBLE_BUSY up: dev
32 target.checkpoint ok checkpoint: dev -> t2
33 target.diff ok diff: t1
34 target.diff ok diff: t1
35 target.restore ok restore: t1 -> t1
36 target.up ok up: dev
37 target.down ok down: dev
```

## C. 空盘 1 GiB：写 1000 MiB

1. **符合。** up、wait 20.7 s；`lsblk` 的空盘是 **vdb 1,073,741,824 bytes（1 GiB）**。`dd ... count=1000`：rc 0、**12.90 s**，`written`，`1000+0 records out`、`1048576000 bytes`，没有 `No space left`。
2. **符合。** down keep；`disk-1.qcow2` 1,048,969,216 bytes、overlay 22,282,240；`/var/tmp` 可用 9,768,837,120 bytes。
3. **符合。** 先起 checkpoint，0.05 s 后 status/up：checkpoint rc 0、输出 **`t2`**；status rc 0、stopped；up rc **75** `SYSEMBLE_BUSY`。
4. **符合。** `diff t1 --wait` rc 0、**2.65 s**；根分区 `no differences`，空盘 `disk-1, partition 0` 在 `skipped`；timings：
```json
{
  "compare": 677.0,
  "dismantle": 145.0,
  "expose": 1553.0,
  "host_total": 2480,
  "mount": 60.0,
  "total": 2441.0
}
```
5. **符合。** restore t1 0.14 s；up；wait 21.0 s；down。
6. **符合。** status rc 68；`/var/tmp/sysemble-target` 不存在（`ls` rc 2）。

## 量到的数

| 项 | 数 |
|---|---:|
| A 脚本 | 16.238 s；17 个 ok |
| B1 登录 / sync | 27.1 s / rc 0 |
| B2 BUSY checkpoint | 无计时；next 含 sync |
| B4 checkpoint t1 | 0.07 s |
| B5 up/登录/write | 20.8 s / rc 0 |
| B6 diff | 2.41 s；timings total 2268 |
| B7 restore | 0.11 s |
| B8 up/登录/ls | 21.1 s / rc 2 |
| B9 t9 / same / c1 / job wait | 0.06 / 0.01 / 0.00 / 0.00 s |
| C 1000 MiB dd | 12.90 s |
| C3 checkpoint t2 | rc 0；status 0；up 75 |
| C4 diff | 2.65 s；timings total 2441 |
| C5 restore / 登录 | 0.14 s / 21.0 s |

## 与期望不同

- 第 6 步比较进行中 `findmnt` 没来得及看到 `diff.tmp` 挂载（比较约 2.4 s，命令返回后已结束）；结束后查也没有输出。
- 其余 A/B/C 各步都符合；这一轮没有做 D。


## 第四轮（2026-12-05，只重跑脚本）

- HEAD `dfec62a`；开始/结束指纹 **`a1ee58fb74ac78e2`**；三条构建命令重跑；工位工具 sha256 `22294ce7a8fb8d74c172c8de06688eed31a67d3207bdab115acd3d8c63e0a653`。`SYSEMBLE_HOME=/tmp/m21r/home17`。
- 只做 A 段；B、C、D 不做。口令原文没有写进本文、命令行或文件名。

## A. 脚本：直接测工具

### 第一遍

外部计时 **16.225 s**，退出码 **0**，**18 行 `ok`**，最后一行：
```text
# 1. a disk with a partition table: ext4 with a system, a small ext4, vfat, nothing, xfs
ok 1 - the disk is made
# 2. a target on it: started with the real emulator, stopped, disks kept
ok 2 - a stopped target with an overlay, a blank disk and firmware variables
# 3. the first save point
ok 3 - t1 holds exact copies, with the digests it reported
# 4. the disk changes as a run and a power cut would leave it
ok 4 - the current disk has a journal waiting to be replayed
# 5. compare t1 with now
ok 5 - the comparison lists exactly what was done, the journal-only file included, and changed nothing
ok 6 - a pair of which only the older side mounts is skipped and nothing stays mounted; two xfs states mount side by side
# 6. a second save point, and the two compared with each other
ok 7 - t1 against t2 gives the same list
# 7. back to t1
ok 8 - the disks are t1 again, byte for byte, and both save points are still there
# 8. a save point that was tampered with is refused and nothing changes
ok 9 - mismatch, and the current disks were not touched
# 9. a restore that is cut off after the first file is finished by the next command
ok 10 - rolled forward: all three files are t2
# 10. a restore that is cut off before the marker leaves the disks alone
ok 11 - not started: the disks are as they were
# 11. a comparison that is cut off while things are mounted is taken down by the next command
ok 12 - the next comparison cleared the leftovers and ran
# 12. a save that is cut off, twice, leaves no half save point
ok 13 - the next save is t4 and the two half ones are gone
# 13. a restore that is cut off right after its marker is finished by down --keep
ok 14 - down --keep rolled it forward: all three files are t1
# 14. a restore that is cut off after the last file, with only its marker left to remove
ok 15 - the marker was cleared and the next restore ran: all three files are t1
# 15. no room: refused, and nothing is left or changed
ok 16 - no_space three times, and everything is as it was
# 16. a comparison that is told to stop leaves nothing, wherever it was
  (it ended with exit 143)
ok 17 - nothing mounted, nothing attached, and the next comparison runs
# 17. the target starts on the restored disks, and going down removes everything
ok 18 - down takes the leftovers and the save points with it
target_saves_root: all 18 checks passed
```

### 第二遍（不重启工位）

外部计时 **16.235 s**，退出码 **0**，**18 行 `ok`**，最后一行：
```text
# 1. a disk with a partition table: ext4 with a system, a small ext4, vfat, nothing, xfs
ok 1 - the disk is made
# 2. a target on it: started with the real emulator, stopped, disks kept
ok 2 - a stopped target with an overlay, a blank disk and firmware variables
# 3. the first save point
ok 3 - t1 holds exact copies, with the digests it reported
# 4. the disk changes as a run and a power cut would leave it
ok 4 - the current disk has a journal waiting to be replayed
# 5. compare t1 with now
ok 5 - the comparison lists exactly what was done, the journal-only file included, and changed nothing
ok 6 - a pair of which only the older side mounts is skipped and nothing stays mounted; two xfs states mount side by side
# 6. a second save point, and the two compared with each other
ok 7 - t1 against t2 gives the same list
# 7. back to t1
ok 8 - the disks are t1 again, byte for byte, and both save points are still there
# 8. a save point that was tampered with is refused and nothing changes
ok 9 - mismatch, and the current disks were not touched
# 9. a restore that is cut off after the first file is finished by the next command
ok 10 - rolled forward: all three files are t2
# 10. a restore that is cut off before the marker leaves the disks alone
ok 11 - not started: the disks are as they were
# 11. a comparison that is cut off while things are mounted is taken down by the next command
ok 12 - the next comparison cleared the leftovers and ran
# 12. a save that is cut off, twice, leaves no half save point
ok 13 - the next save is t4 and the two half ones are gone
# 13. a restore that is cut off right after its marker is finished by down --keep
ok 14 - down --keep rolled it forward: all three files are t1
# 14. a restore that is cut off after the last file, with only its marker left to remove
ok 15 - the marker was cleared and the next restore ran: all three files are t1
# 15. no room: refused, and nothing is left or changed
ok 16 - no_space three times, and everything is as it was
# 16. a comparison that is told to stop leaves nothing, wherever it was
  (it ended with exit 143)
ok 17 - nothing mounted, nothing attached, and the next comparison runs
# 17. the target starts on the restored disks, and going down removes everything
ok 18 - down takes the leftovers and the save points with it
target_saves_root: all 18 checks passed
```

两遍都在没有留下东西的同一工位里重跑；第二次仍是 18/18。

### 与期望不同的地方

没有。任务说明里把新加的那一步写成了 `ok 14 - the marker was cleared and the next restore ran: all three files are t1`，那是任务说明的笔误：脚本的 `ok` 序号数的是检查项，不是步骤（第 5 步有两项），所以新的**第 14 步**在输出里是

```text
# 14. a restore that is cut off after the last file, with only its marker left to remove
ok 15 - the marker was cleared and the next restore ran: all three files are t1
```

两遍都是这样；`ok 14` 是它前面的第 13 步（`down --keep rolled it forward: all three files are t1`）。两遍都是 18 个 ok，脚本没有改。（这一小节在独立验收复核之后更正过：原先把第 13 步的 `ok 14` 当成了第 14 步。）

## 量到的数

| 项 | 数 |
|---|---:|
| 第一遍 | 16.225 s；18 个 ok |
| 第二遍 | 16.235 s；18 个 ok |
| 脚本最后一行（两遍） | `target_saves_root: all 18 checks passed` |
| 第 14 步（输出里的 `ok 15`） | `the marker was cleared and the next restore ran: all three files are t1` |

## 收尾

`/var/tmp/m28r-guest` 与 `/work/m28r` 清理、`env rm dev`、testhost 停止完成；`pgrep -fl "sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system"` 无输出。HEAD 与指纹未变。

