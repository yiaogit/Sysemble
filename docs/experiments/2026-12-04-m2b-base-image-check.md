# M2-B：0.4.1 基础镜像的核对与基线

- 日期：2026-12-04
- 运行工位：`sysemble-vm:0.4.1`，2 vCPU / 2048 MiB，临时 `SYSEMBLE_HOME=/tmp/m2b/home`；工位里**没有**装任何程序。
- 结论：L3 的模拟器、固件、驱动程序都在；PNG 可由 QMP 的 `screendump` 以 `format: "png"` 直接给出；配置盘用镜像里已有的 `/usr/sbin/mkfs.vfat` + `mcopy` 做好，口令 SSH 可用；`scp` 成功，`sftp` 一次失败后用 `scp` 完成。第 5、6、7 条都做到了。

## 1. 环境

- 宿主：arm64 macOS，`macOS 26.6.2`（build `25G83`）。
- 运行时：`target/debug/sysemble` + `target/debug/sysemble-testhost`；helper `engine/vm/macos/.build/release/sysemble-vm`；基础镜像目录 `engine/vm/image/build`，`sysemble-vm:0.4.1`。
- 被测镜像：`https://cloud.debian.org/images/cloud/bookworm/20261130-2678/debian-12-genericcloud-amd64-20261130-2678.qcow2`，sha256 `7830dc4929f42b44d4add48fa23a326c25924669bd9628d42f903de45fbf2008`（`cloud.qcow2` 下载后核对）。
- 测试用户：`m2btest` / 测试口令 `m2bpass`（**测试值，只存在于临时虚拟机**）。配置盘 `cidata` 的 user-data/meta-data 来源在 [`engine/vm/spikes/m2b-base-image/seed/`](../../engine/vm/spikes/m2b-base-image/seed/)。
- 原始大文件在 `target/reports/m2b-raw/`；仓库里的 `raw/` 只留小结果与片段，清单见 [`raw/OMITTED.md`](../../engine/vm/spikes/m2b-base-image/raw/OMITTED.md)。

## 2. 第 1 条：东西在不在、版本对不对

| 东西 | 在不在 | 版本 / 实际 | 证据 |
|---|---|---|---|
| `qemu-system-x86_64` | 在 | 10.0.13（Debian `1:10.0.13+ds-0+deb13u1`） | `probe.out` |
| `qemu-system-aarch64` | 在 | 10.0.13 | `probe.out` |
| `qemu-img` | 在 | 10.0.13 | `probe.out` |
| OVMF code `/usr/share/OVMF/OVMF_CODE_4M.fd` | 在 | 3,653,632 bytes | `probe.out` |
| OVMF vars `/usr/share/OVMF/OVMF_VARS_4M.fd` | 在 | 540,672 bytes | `probe.out` |
| AAVMF code `/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd` | 在 | 67,108,864 bytes | `probe.out` |
| AAVMF vars `/usr/share/AAVMF/AAVMF_VARS.fd` | 在 | 67,108,864 bytes | `probe.out` |
| `git` | 在 | **2.47.3**（≥2.35） | `probe.out` |
| `ssh` | 在 | `OpenSSH_10.0p2 Debian-7+deb13u4` | `probe.out` |
| 包数 | — | **287**（`dpkg-query -f '.\n' -W \| wc -l`） | `probe.out` |

镜像清单 `engine/vm/image/build/sysemble-vm.json` 的 `tools` 列出的四个固件路径与上表逐一对应；清单写的模拟器版本 10.0.13 也与程序自报一致。

## 3. 第 2 条：封闭检验机用的是不是同一份镜像

- 代码：`crates/sysemble-runtime/src/runner/mod.rs:239` 的
  `let image = self.supervisor.resolve_image(None)`，随后在 `:267`
  把 `image.dir.clone()` 交给 helper 的 `HelperSpec.image_dir`。
- `resolve_image` 在 `crates/sysemble-runtime/src/supervisor/mod.rs:1314`；
  它解析的是同一个运行时镜像目录（`home/images/<ref>` 或开发镜像目录），
  没有另建一份检验机镜像。
- **没有实测**（没有在检验机里执行命令来读它的镜像）；依据是上面两处代码。
- 结论：检验机与工位使用同一个镜像目录（`sysemble-vm:0.4.1`）。

## 4. 第 3 条：基线

宿主量 `engine/vm/image/build/disk.img`：

```text
apparent=12884901888 bytes
du -h: 1.0G        du -k: 1025072 KiB
```

工位从 `env up` 发出到 ready（每次新建、无仓库、2 vCPU/2048 MiB）：

| # | 秒 |
|---:|---:|
| 1 | 8.279 |
| 2 | 8.494 |
| 3 | 8.058 |

三个数是外部墙钟（`date +%s.%N` 前后差）。

## 5. 第 4 条：驱动要用的程序在不在

`command -v` 结果（完整原文 `probe.out`）：

| 程序 | 结果 | 程序 | 结果 |
|---|---|---|---|
| qemu-system-x86_64 | 有 | qemu-system-aarch64 | 有 |
| qemu-img | 有 | qemu-nbd | 有 |
| ssh | 有 | scp | 有 |
| sftp | 有 | ssh-keygen | 有 |
| socat | 有 | setsid | 有 |
| timeout | 有 | nohup | 有 |
| kill | 有（shell builtin） | sha256sum | 有 |
| cksum | 有 | base64 | 有 |
| xxd | **无** | od | 有 |
| mkfs.vfat | **无（PATH）**；`/usr/sbin/mkfs.vfat` 存在 | mcopy | 有 |
| mmd | 有 | sgdisk | **无** |
| truncate | 有 | dd | 有 |
| python3 | 有 | sshpass | **无** |
| genisoimage | **无** | xorriso | **无** |
| cloud-localds | **无** | nc | **无** |

`mkfs.vfat` 不在工位用户 PATH（`/usr/sbin` 不在 `PATH`），但 `/usr/sbin/mkfs.vfat` 是一个现有可执行文件；第 6 条使用绝对路径，没有安装。

## 6. 第 5 条：模拟器截屏直接给 PNG

- 第一次用 HMP `screendump /work/frame1.png`：QEMU 没有报错，但文件开头是 `50360a...`（**PPM P6**），不是 PNG；这是“这种调用给不出 PNG”的原始事实（文件保留为 `frame1-ppm.ppm`）。
- 改用 QMP：`-qmp unix:/work/qmp.sock`，发送
  `{"execute":"screendump","arguments":{"filename":"/work/frame1.png","format":"png"}}`；
  QMP 返回 `{"return": {}}`，得到真 PNG：

| 文件 | 前 8 字节 | 宽×高 | sha256 |
|---|---|---|---|
| frame1.png | `89504e470d0a1a0a` | 720×400 | `782658cadd64bca0a08ef9c672eaa9d83280a0d0fea1adad8fb77d36f287c23d` |
| frame2.png | `89504e470d0a1a0a` | 720×400 | `92f0127202e5d58ac114282640b6f649ec3af524d7a94109c38226c9895dbf94` |

两次相隔约 3 秒，文件不相同（`same false`），QMP 两次都返回 `{"return":{}}`。原始在 `frame1.png`、`frame2.png`、`qmp1.out`、`qmp2.out`。

**结论：做到**（QMP 的 `format:"png"`；HMP 的 `.png` 扩展名不够）。

## 7. 第 6 条：用现有程序做配置盘

- 创建一个 8 MiB 文件；`/usr/sbin/mkfs.vfat -n cidata cidata.img` 输出 `mkfs.fat 4.2`，并警告 lowercase label；`mlabel -s` 读回 **`Volume label is cidata`**。
- 用 `mcopy -i cidata.img user-data ::user-data`、`mcopy ... meta-data ::meta-data`（没有用 cloud-localds/ISO 工具）。
- 以全新覆盖层 `cloudrun.qcow2` 为根盘，`cidata.img` 作第二块只读盘启动；串口出现 `m2b-test login:` 的时间从 QEMU 启动算是 **25.119 s**（`serial-config2.log`、`config-run2.log`）。
- 用第 7 条的 askpass 方式以 `m2btest` 登录：`id -un` 输出 `m2btest`，`rc=0`；配置盘生效。
- 原始：`user-data`、`meta-data`、`cidata.img`、`serial-config*.log`。

## 8. 第 7 条：不装 `sshpass`，口令 SSH

使用 `/work/askpass.sh`（打印测试口令）、`SSH_ASKPASS_REQUIRE=force`、`setsid -w`、标准输入 `/dev/null`：

- `ssh ... m2btest@127.0.0.1 'id -un; echo rc=$?'` → **`m2btest` / `rc=0`**（`ssh2.out`、`ssh2.err`）。
- `scp` 上传后再取回：上传/下载两个文件 sha256 都是 `74dd5cc4cfa6f0cd619dbdd028f4fdb147c9fb1eb60369deac5e7a3b93dc9ee1`（`scp.out`、`scp.err`）。
- `sftp -b` 一次失败：`m2btest@127.0.0.1: Permission denied (publickey,password)`（`sftp.err`）；按任务“sftp 或 scp”，改用 `scp` 成功。这个失败保留。

**结论：做到（`scp` 路径）**；`sftp` 路径没做到，原因为上。

## 9. 第 8 条：脚本与怎么跑

仓库里的 [`engine/vm/spikes/m2b-base-image/`](../../engine/vm/spikes/m2b-base-image/)：

- `host/run.sh`：宿主入口，起临时 testhost/工位，把 `scripts/` 和 `seed/` 复制到 `/tmp/m2b/stage`，在工位里依次跑三个脚本；不装程序。
- `scripts/check-tools.sh`：第 1/4 条的版本、固件、包数、`command -v`。
- `scripts/png-screendump.sh`：下载镜像、QMP 截两张 PNG，打印文件头/宽高/摘要。
- `scripts/config-disk-ssh.sh`：`/usr/sbin/mkfs.vfat` + `mcopy` 做配置盘，启动、等登录、askpass 的 `id` 与 `scp`。
- `seed/user-data`、`seed/meta-data`：测试用户/口令；口令是测试值，只存在于临时虚拟机。

运行方法见 [`README.md`](../../engine/vm/spikes/m2b-base-image/README.md)。脚本只调用镜像已有的程序；第 6 条使用 `/usr/sbin/mkfs.vfat` 的绝对路径。

## 10. 没做到 / 已知问题

- HMP 的 `screendump` 即使文件名 `.png` 也写 PPM；必须使用 QMP 的 `format:"png"`。这是使用方式的坑，不是“给不出 PNG”。
- `mkfs.vfat` 不在 `PATH`，`command -v` 为无；绝对路径存在，第 6 条用它完成。若后续脚本只看 `PATH` 会误判。
- `xxd`、`sgdisk`、`sshpass`、`genisoimage`、`xorriso`、`cloud-localds`、`nc` 不在；目前不需要它们（`od` 可用于头部，`scp` 可代替 `sftp`/`sshpass`）。
- 第 2 条没有实测检验机镜像，只依据代码；如果要在检验机里实测，需要先在检验机里执行命令，本轮没有做。
- 未改任何产品代码；工位里没有 `apt-get`/安装。
