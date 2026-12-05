# M2-7 真机：在被测机里执行命令与进出文件

- 日期：2026-12-04/05
- 开始：HEAD **`6be1e74`**，指纹 **`21cc43d4c7147768`**，`/tmp/m21r` 与材料都在。
- 构建：`cargo build` 使用 `/tmp/m22-cargo`；`tools/build-guest.sh` 与 `engine/vm/macos/build.sh` 成功。`SYSEMBLE_HOME=/tmp/m21r/home10`；共享目录 `/tmp/m21r/repo`。
- 记录里的“测试口令”指只为这套临时镜像造的口令；它的原文没有出现在本记录、文件名或命令行里。

## 第 2 步：定义与启动：符合

`t-main.yaml` 已有 `access.ssh`，用户 `m2btest`，口令为测试口令；没有另写定义。关键内容：

```yaml
apiVersion: sysemble.dev/target/v1
image: out/cloud.qcow2
arch: x86_64
firmware: uefi
memory_mb: 1024
disks:
  - {size_gb: 1}
  - {image: out/seed.img, readonly: true}
access:
  ssh: {user: m2btest, password: <测试口令>}
```

- `target up` 0.27 s，rc 0；`wait --stage login` 28.26 s，`reached login after 28.2 s (ocr)`。
- `target exec dev -- 'id -un; uname -m'`：rc 0，**1.18 s**；stdout：

```text
m2btest
x86_64
```

stderr 空。

## 第 3 步：耗时：符合

连续 5 次 `target exec dev -- true`：

| # | real (s) |
|---:|---:|
| 1 | 0.60 |
| 2 | 0.58 |
| 3 | 0.55 |
| 4 | 0.55 |
| 5 | 0.58 |

都 rc 0，远小于 3 秒。

## 第 4 步：退出码：符合

| 命令 | 进程 rc | 输出 |
|---|---:|---|
| `exit 3` | 3 | 无 |
| `exit 255` | 255 | 无 |
| `kill -9 $$` | 255 | 无 |
| `printf out; printf err >&2; exit 3`（`--json`） | 3 | 下面 JSON |

```json
{"data":{"channel":"ssh","duration_ms":76,"exit_code":3,"stderr":"err","stderr_dropped_bytes":0,"stdout":"out","stdout_dropped_bytes":0},"job":null,"ok":true,"warnings":[]}
```

## 第 5 步：一项与多项：符合

`target exec dev -- 'echo $HOME | wc -c'` → `14`（rc 0）。
`target exec dev -- echo 'a  b' '$HOME' "it's"` → 一行：

```text
a  b $HOME it's
```

## 第 6 步：输出很长：符合

`head -c 200000 /dev/zero | tr "\0" x` 重定向到文件：rc 0、0.66 s；文件 **65,536 bytes**；stderr 一行：

```text
stdout dropped: 134464 bytes
```

## 第 7 步：时限：符合

`target exec dev --timeout 2 -- 'sleep 30'`：rc **70**，**2.11 s**，消息：

```text
error: SYSEMBLE_TIMEOUT: not finished within 2 s; the command may still be running in the target
next: give it longer: --timeout <seconds>
retryable: yes
```

紧接着 `target exec dev -- 'pgrep -x sleep | wc -l'`：rc 0，**0.61 s**，输出 **1**。

## 第 8 步：文件进出：符合

工位里 1 MiB 随机文件：sha256 `be26c2fbf3a7d6d7072c67c194811e56e6387e01b6644609841218bdf0511287`。

- `target copy dev --src m27-blob.bin --to "/tmp/a b'c.bin"`：0.65 s，rc 0，`copied 1048576 bytes, sha256 be26c2fbf3a7`。
- 被测机里 `sha256sum "/tmp/a b'c.bin"`：同一摘要。
- `target copy dev --from "/tmp/a b'c.bin" --dst m27-back.bin`：0.61 s；`cmp` rc 0。
- `target copy --json`：

```json
{"data":{"bytes":1048576,"sha256":"be26c2fbf3a7d6d7072c67c194811e56e6387e01b6644609841218bdf0511287"},"job":null,"ok":true,"warnings":[]}
```

## 第 9 步：四种失败与两种参数错：符合

- `--src m27-none.bin --to /tmp/x`：rc 68，`in the workspace ... /work/m27-none.bin`（第一次手误把 `missing` 当成参数，rc 2；重做后 rc 68）。
- `--from /tmp/m27-none --dst m27-x.bin`：rc 68，`in the target ... cat: /tmp/m27-none: No such file or directory`。
- `--src m27-blob.bin --to /nonexistent/dir/x`：rc 68，`in the target ... Directory nonexistent`。
- `--from "/tmp/a b'c.bin" --dst no/such/dir/x`：rc 68，`in the workspace ... destination directory does not exist: /work/no/such/dir`。
- `--src m27-blob.bin --to relative/path`：rc 64，`must be an absolute path inside the target`。
- `--src ../m27-blob.bin --to /tmp/x`：rc 64，`must be a path under /work (not absolute, no ..)`。

## 第 10 步：两条同时跑：符合

两条 `sleep 6; echo done` 同时起；1 秒后 `target status` **0.11 s**，`target exec -- true` **0.62 s**；总耗时 **6.762 s**；两条都 rc 0、输出 `done`。

## 第 11 步：执行到一半停机：符合

后台 `target exec --timeout 60 -- 'sleep 40'`，3 秒后 `target down --keep`：

- `target down` **0.08 s**，`kept:true`。
- 后台 exec 在 `down` 之后 **0.162 s** 结束，进程 rc **78**，消息：

```text
error: SYSEMBLE_TARGET_EXITED: the target of `dev` is not running: how the emulator ended is not known
--- the last 20 line(s) of its serial output ---
...
Debian GNU/Linux 12 m2b-test ttyS0

m2b-test login:
next: start it again on the same disk: sysemble target up dev; or remove it: sysemble target down dev
retryable: no
```

## 第 12 步：停着的时候：符合

`target exec true` 与 `target copy --src m27-blob.bin --to /tmp/x` 都是 rc **78**、0.07 s，带串口最后 20 行；`target down` 后 `target exec true` rc **68** `SYSEMBLE_NOT_FOUND`、0.02 s。

## 第 13 步：登录不上、没有通道：符合

- `t-wrong.yaml`（口令 `definitely-wrong`）：`up` 成功，`wait login` 32.23 s；`target exec -- true` rc **72**，**1.99 s**：

```text
error: SYSEMBLE_GUEST_UNREACHABLE: could not log in to the target of `dev`: the SSH connection to the target failed: m2btest@127.0.0.1: Permission denied (publickey,password).
next: see how far it has booted: sysemble target status dev; sysemble target serial dev --tail 50
retryable: yes
```

- 没有 `access` 的 `t-noaccess.yaml`：`up` 成功，`exec -- true` rc **64**、0.06 s，消息 `has no access in its definition`，`next` 说明加 `access.ssh`。

## 第 14 步：口令没有留下来：符合（补查后）

用 `t-main.yaml` 再 `up`、等到登录、`exec true`、`copy m27-blob.bin --to /tmp/pw-x.bin` 都成功；被测机仍在运行。

- 宿主：直接按定义读出口令后 `grep -rl -- "$P" "$SYSEMBLE_HOME"` 因 `run/api.sock` 报 `Operation not supported on socket`；加 `--exclude=api.sock` 重做。结果**两处**：

```text
/tmp/m21r/home10/targets/dev/target.yaml
/tmp/m21r/home10/workspaces/dev/vm-disk.img
```

第二处是工位磁盘镜像：里面装着工位磁盘，而工位磁盘里有被测机的状态目录和覆盖层；不是工具另外生成的文件。

- testhost 日志 `grep` 没有匹配（rc 1）。
- 工位里：`/var/tmp/sysemble-target/ssh/` **存在但是空的**；`/run/sysemble/target/` 为空，没有名字带 `login` 的文件。
- 但状态目录搜索命中：

```text
/var/tmp/sysemble-target/overlay.qcow2
```

这是被测系统自己的盘里的口令（补查证明它在我们做任何 `target exec`/`target copy` 之前就已经在覆盖层里）；不是工具写进去的。交换目录本身没有命中。

补查见下一节：命中都来自被测系统自己的盘，工具自己产生的文件里没有。未改任何产品代码。

## 收尾

- `target down`、`env exec dev -- rm -f /work/m27-blob.bin /work/m27-back.bin`、`env rm dev`、testhost 停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。
- 开始 HEAD **`6be1e74`**，指纹 **`21cc43d4c7147768`**；结束 HEAD **`6be1e74`**，指纹 **`21cc43d4c7147768`**；`git status --short --untracked-files=all` 从 49 行变为 **51 行**；除本记录外，多出的 `crates/sysemble-guest/tests/target_host_pair.rs` 是另一个任务正在加的测试文件，不是本任务写的。
- 没有改源码；原始输出在 `target/reports/m2-7-real/`。


## 第 14 步的补查

- 用上一轮构建的程序；新的 `SYSEMBLE_HOME=/tmp/m21r/home11`；没有重新构建、没有做开头指纹核对。
- 步骤：起 testhost、`env up dev`、`target up dev --file t-main.yaml`、`target wait dev --stage login`。

### 还没有任何 target exec / target copy 时

把测试口令从 `/work/t-main.yaml` 用 `awk` 写进工位临时文件 `/tmp/m27-pw`（命令行不含口令原文），再搜状态目录：

```text
$ sudo grep -c -a -F -f /tmp/m27-pw /var/tmp/sysemble-target/overlay.qcow2
7
```

**命中 7 次**。这说明口令在我们任何 `target exec`/`target copy` 之前就已经在被测机的覆盖层里。再搜状态目录下除 `overlay.qcow2` 与 `disk-*.qcow2` 之外的所有文件：

```text
$ find /var/tmp/sysemble-target -type f ! -name overlay.qcow2 ! -name "disk-*.qcow2" -print0 | xargs -0 grep -a -F -l -f /tmp/m27-pw
（无输出）
```

没有命中；工具自己的状态、串口日志、交换目录都没有这个口令。

### 做一次 exec 之后

`target exec dev -- true` rc 0；把临时文件用 `target copy` 送进被测机的 `/tmp/m27-p`，再执行：

```text
$ sudo grep -rlF -f /tmp/m27-p /var/lib/cloud /etc /var/log /home /root 2>/dev/null | head -20
```

文件名清单：

```text
/var/lib/cloud/instances/m2b-config-01/cloud-config.txt
/var/lib/cloud/instances/m2b-config-01/obj.pkl
/var/lib/cloud/instances/m2b-config-01/user-data.txt.i
/var/lib/cloud/instances/m2b-config-01/user-data.txt
```

这些是被测系统自己的初始化程序把首次启动的配置盘内容留在自己的盘上；`overlay.qcow2` 正是被测机的盘。工位 `vm-disk.img` 里出现它，是因为工位磁盘里装着这个状态目录/覆盖层，不是工具另做了一份。

随后删掉被测机里的 `/tmp/m27-p` 和工位里的 `/tmp/m27-pw`；`target down dev`、`env rm dev`、停 testhost；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。

### 结论

**工具自己产生的文件里没有；命中的是被测系统自己盘里的 `/var/lib/cloud/instances/m2b-config-01/` 下四个 cloud-init 文件，以及承载它的 `overlay.qcow2` 和工位 `vm-disk.img`。** 测试口令的原文没有写进本记录、交回或命令行。

## 补跑（代码改动之后）

- HEAD `6be1e74`；开始/结束指纹都是 **`a7c7d344159a3833`**；重新构建了 `cargo build`、`tools/build-guest.sh`、`engine/vm/macos/build.sh`。新的 `SYSEMBLE_HOME=/tmp/m21r/home12`。
- 材料仍是 `/tmp/m21r/repo/t-main.yaml`；口令原文没有写进记录、命令行或文件名。

### 第 1 步：8 MiB 文件送进去：符合

工位里 8 MiB 随机文件 sha256 `ba58f913e19178d17fdc2d5edaf3430deec2b884098db6a30632d0f0c590db3e`。

```text
target copy dev --src m27c-blob.bin --to /tmp/m27c.bin
rc 0, real 1.96
copied 8388608 bytes, sha256 ba58f913e191
```

被测机里 `sha256sum /tmp/m27c.bin`：同一摘要。

### 第 2 步：送进不存在的目录：符合

```text
target copy dev --src m27c-blob.bin --to /nonexistent/dir/x
rc 68, real 0.58
error: SYSEMBLE_NOT_FOUND: in the target, `/nonexistent/dir/x` could not be written: ... Directory nonexistent
```

**0.58 s 返回**，没有卡在 8 MiB 的发送上。

### 第 3 步：源是符号链接：符合

```text
target copy dev --src m27c-link.bin --to /tmp/x
rc 64, real 0.06
error: SYSEMBLE_INVALID_ARGUMENT: the source is not a regular file
```

### 第 4 步：取回来：符合

`target copy --from /tmp/m27c.bin --dst m27c-back.bin`：0.83 s，`copied 8388608 bytes, sha256 ba58f913e191`；`cmp` rc 0。

### 第 5 步：执行到一半 `target down --keep`：符合

- 后台 `target exec --timeout 60 -- 'sleep 40'`，3 秒后 `target down --keep`：**0.15 s**。
- 后台 exec 在 down 后 **0.308 s** 结束，rc 78；消息第一行：

```text
error: SYSEMBLE_TARGET_EXITED: the target of `dev` is not running: it was stopped with `target down`
```

后面是串口最后 20 行。

### 第 6 步：停着时 exec：符合

`target exec dev -- true`：rc **78**、**0.16 s**；消息第一行与第 5 步相同：

```text
error: SYSEMBLE_TARGET_EXITED: the target of `dev` is not running: it was stopped with `target down`
```

### 第 7 步：整台拿掉：符合

- `target up dev`（原盘再启动）成功后等到登录。
- 后台 `target exec --timeout 120 -- 'sleep 100'`，3 秒后 `target down dev`（不带 `--keep`）：**0.14 s**。
- 后台 exec 在 down 后 **0.159 s** 结束，rc 78；消息：

```text
error: SYSEMBLE_TARGET_EXITED: the target of `dev` was taken down while this was running
next: start a new one: sysemble target up dev --file target.yaml
retryable: no
```

### 第 8 步：停了紧接着再起：符合（按允许的两种消息之一）

- `target up --file t-main.yaml` 后等到登录。
- 后台 `target exec --timeout 120 -- 'sleep 100'`，3 秒后连续执行 `target down --keep` 与 `target up dev`，两条命令合计 **0.281 s**，两条 rc 都是 0。
- 后台 exec 在命令开始后 **0.314 s** 结束，rc 78；消息第一行：

```text
error: SYSEMBLE_TARGET_EXITED: the target of `dev` is not running: it was stopped with `target down`
```

`next` 指向 `target up dev --file target.yaml`。紧接着 status 的 `state` 是 **running**（`started_at` 已更新）；即“消息说 stopped、同一时刻 status 显示 running”这一种允许的竞态，没有出现别的错误码。

### 收尾

`env exec dev -- rm -f /work/m27c-blob.bin /work/m27c-back.bin /work/m27c-link.bin`、`target down dev`、`env rm dev` 成功；testhost 停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。

开始与结束两项核对：HEAD **`6be1e74`**，指纹 **`a7c7d344159a3833`**。`git status --short --untracked-files=all` 结束比开始多本记录一行。
