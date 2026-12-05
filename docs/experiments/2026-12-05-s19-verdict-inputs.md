# S19：判定要用的两件事

- 日期：2026-12-05；HEAD `7096df8`；开始 `git status --short --untracked-files=all | grep -v '^?? target/' | wc -l` 为 **0**，结束为 **1**（只多本记录）。
- 只量，不改源码；文中没有口令原文。

## 第一部分：从共享目录取文件（只在这台 Mac 上）

镜像相对 `/tmp/m21r/repo` 的路径：`out/cloud.qcow2`；`ls -l` **347,668,480 bytes**；`du -k` **339,520 KiB**。

### 第一遍

```text
s19 fclonefileat-present True
s19 image-bytes 347668480 blocks-on-disk-bytes 347668480 links 1
s19 same-volume-as-scratch True
s19 clone-ok seconds 0.0004
s19 sha256 7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008 bytes 347668480 seconds 0.148 MiB-per-second 2237.7
s19 clone-bytes 347668480 clone-blocks-on-disk-bytes 347668480 clone-links 1
s19 copy-and-hash seconds 0.195 same-digest True
s19 clone-kept-old-content True
s19 symlink-open refused errno 62 ELOOP
s19 pipe-open refused errno 22 after-seconds 0.0
s19 second-name links 2
s19 sparse-bytes 4294967296 sparse-blocks-on-disk-bytes 1048576
s19 seek-data-first 2147483648 then-hole-at 2148532224
s19 sparse-clone result 0 seconds 0.0002
s19 sparse-clone-blocks-on-disk-bytes 1048576
s19 sparse-sha256 seconds 1.719 MiB-per-second 2382.2
s19 done
```

### 第二遍

```text
s19 fclonefileat-present True
s19 image-bytes 347668480 blocks-on-disk-bytes 347668480 links 1
s19 same-volume-as-scratch True
s19 clone-ok seconds 0.0001
s19 sha256 7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008 bytes 347668480 seconds 0.129 MiB-per-second 2576.2
s19 clone-bytes 347668480 clone-blocks-on-disk-bytes 347668480 clone-links 1
s19 copy-and-hash seconds 0.163 same-digest True
s19 clone-kept-old-content True
s19 symlink-open refused errno 62 ELOOP
s19 pipe-open refused errno 22 after-seconds 0.0
s19 second-name links 2
s19 sparse-bytes 4294967296 sparse-blocks-on-disk-bytes 1048576
s19 seek-data-first 2147483648 then-hole-at 2148532224
s19 sparse-clone result 0 seconds 0.0002
s19 sparse-clone-blocks-on-disk-bytes 1048576
s19 sparse-sha256 seconds 1.622 MiB-per-second 2525.2
s19 done
```

### 系统命令与卷

`time shasum -a 256 /tmp/m21r/repo/out/cloud.qcow2`：摘要 `7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008`，real **0.680 s**。

```text
Filesystem      Size    Used   Avail Capacity iused ifree %iused  Mounted on
/dev/disk3s5   460Gi   322Gi   100Gi    77%    2.7M  1.1G    0%   /System/Volumes/Data
/dev/disk3s5   460Gi   322Gi   100Gi    77%    2.7M  1.1G    0%   /System/Volumes/Data
/dev/disk3s5   460Gi   322Gi   100Gi    77%    2.7M  1.1G    0%   /System/Volumes/Data
```

三个路径都在 `/dev/disk3s5`（同一个卷）。`sysctl -n hw.model hw.memsize`：`Mac16,12`，**17,179,869,184 bytes**。

第一部分的期望/实际：`clone-kept-old-content` 两遍都是 True；`symlink-open refused errno 62 ELOOP`；`pipe-open refused errno 22 after-seconds 0.0`；`second-name links 2`。全部符合。

## 第二部分：共享目录只读的工位

`t-main.yaml` 的 `memory_mb: 1024`，所以 `<M> = max(2048, 1024 + 1024) = 2048`。实际命令：

```text
env up --name dev --repo /tmp/m21r/repo --repo-mode ro --memory-mb 2048 --wait=300 --json
```

启动 **8.741 s**，rc 0。

### 只读确认

```text
$ touch /work/s19-probe; echo rc=$?
touch: cannot touch '/work/s19-probe': Operation not permitted
rc=1
$ mount | grep " /work "
sysemble-repo on /work type virtiofs (rw,relatime)
$ free -m
               total        used        free      shared  buff/cache   available
Mem:            1972         187        1752           0          96        1784
```

`touch` 被拒；`mount` 显示 `rw`；total 是 **1972**，不是 2048。

### pass.yaml

第一次 `check run dev --file m24/pass.yaml --wait`：**`SYSEMBLE_TIMEOUT`**，real **60.22 s**，默认 60 s 到点；job 仍在跑，随后 `job wait` 成功（另 0.76 s）。第一次任务的结果是 12 步全 pass，但命令行先超时。

第二次 `--wait=300 --json`：real **60.70 s**，rc 0，`state:"succeeded"`、`exit_code:0`、`verdict:"pass"`、`tally {pass:1}`；没有因 `/work` 只读而不成的步骤。

| # | kind | 结果 | 起 | 止 | 秒 |
|---:|---|---|---|---|---:|
| 1 | boot | pass | 12:24:47.472 | 12:24:47.568 | 0.1 |
| 2 | wait | pass | 12:24:47.568 | 12:25:20.690 | 33.1 |
| 3 | copy | pass | 12:25:20.690 | 12:25:21.854 | 1.2 |
| 4 | assert | pass | 12:25:21.854 | 12:25:22.414 | 0.6 |
| 5 | assert | pass | 12:25:22.414 | 12:25:22.965 | 0.6 |
| 6 | assert | pass | 12:25:22.965 | 12:25:23.533 | 0.6 |
| 7 | fault | pass | 12:25:23.533 | 12:25:25.831 | 2.3 |
| 8 | boot | pass | 12:25:25.831 | 12:25:25.979 | 0.1 |
| 9 | wait | pass | 12:25:25.979 | 12:25:46.787 | 20.8 |
| 10 | assert | pass | 12:25:46.787 | 12:25:47.889 | 1.1 |
| 11 | assert | pass | 12:25:47.889 | 12:25:47.943 | 0.1 |
| 12 | assert | pass | 12:25:47.943 | 12:25:48.005 | 0.1 |

与第一轮真机 A 段（56.01 s；step 2 27.9 s、step 9 20.4 s）并排：这一轮 **60.70 s**，step 2 **33.1 s**、step 9 **20.8 s**。

### 内存与 fail

- 自测后 `free -m`：total **1972**，used **885**，free **924**，available **1086**。
- `sudo dmesg | grep -i -E 'out of memory|oom-kill|killed process' | tail -5`：没有这样的行；`grep-rc=0` 是最后 `tail` 的退出码。
- `ps -o rss=,vsz=,comm= -C qemu-system-x86_64 -C qemu-system-aarch64`：`745432 3246568 qemu-system-x86`（RSS 745,432 KiB，VSZ 3,246,568 KiB）。
- `check run dev --file m24/fail.yaml --wait`：rc **1**、**30.46 s**，第 3 步 fail、第 4 步 not run。

## 与期望不同

1. `/work` 的 `mount` 显示 `virtiofs (rw,relatime)`，但 `touch` 被拒（`Operation not permitted`）；只读行为成立、挂载选项显示 rw。
2. `env up --memory-mb 2048` 后 `free -m` 的 total 是 **1972**，不是 2048。
3. 第一次 `check run ... --wait` 用默认 60 s 时 **先超时**；job 仍在跑，结果本身是 12 步全 pass。第二次用了 `--wait=300`。
4. 自测总耗时 **60.70 s**，比第一轮 A 段的 56.01 s 长约 4.7 s；step 2 33.1 s vs 27.9 s，step 9 20.8 s vs 20.4 s。
5. 没有因 `/work` 只读而失败的步骤。

## 量到的数

| 项 | 数 |
|---|---:|
| 镜像大小 / du | 347,668,480 / 339,520 KiB |
| clone 两遍 | 0.0004 / 0.0001 s |
| sha256 两遍 | 0.148 / 0.129 s；2237.7 / 2576.2 MiB/s |
| copy-and-hash | 0.195 / 0.163 s |
| shasum 系统命令 | 0.680 s |
| sparse sha256 | 1.719 / 1.622 s |
| env up ro | 8.741 s |
| pass 第一遍（超时） | 60.22 s，rc 70 |
| pass 第二遍 | 60.70 s，rc 0，12 pass |
| fail | 30.46 s，rc 1 |
| 被测机 free used / available | 885 / 1086 MiB |
| qemu RSS / VSZ | 745,432 / 3,246,568 KiB |

## 收尾

`target down`、`env rm dev`、testhost 停止；`pgrep` 无输出；`/tmp/s19` 已删除。开始/结束 HEAD `7096df8`；工作区行数 **0 / 1**，只多本记录。
