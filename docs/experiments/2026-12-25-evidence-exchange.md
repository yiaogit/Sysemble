# 两种宿主互相核对对方的证据包

- 日期：2026-12-25（UTC）。
- 为什么做：证据包要能拿到别的机器上核对。这里在一种宿主上导出，在另一种上核对，两个方向都做。
- 数据目录：[2026-12-25-evidence-exchange/](2026-12-25-evidence-exchange/)。
- 现状：Linux 的两份在 Mac 上核对过，成立（§4）。Mac 的一份在 Linux 上核对过，也成立。

## 1. 有什么

| 目录 | 在哪里导出 | 判的是什么 | 结论 | 签名 |
|---|---|---|---|---|
| `linux-packet-filter` | CachyOS，x86_64 | 随仓库发布的基线检验 `packet-filter-power-cut/check.workspace.yaml`，前后对照里“之后”的那一次 | 通过 | 没有 |
| `mac-packet-filter` | macOS 27.3.1，Apple 芯片（aarch64） | 与上一行同一份检验，也是“之后”的那一次 | 通过 | 没有 |
| `linux-signed` | CachyOS，x86_64 | 真机整套 EV 段自己的检验，它故意去找一行不会出现的文字 | **未通过**，本来就该这样 | 整套临时生成的测试钥匙，用完即弃 |

判的都是测试专用的工位，镜像是仓库里的构建脚本用公开的 Debian 13 软件包做的，由 `tools/e2e/runtime_real.sh` 的 BLW 与 EV 两段产生。Mac 的那份用的是 BLW 段的 R840 与 R841 前半：做同样的事，再把结果导出。

前两份的检验与被测机定义相同（定义不写 `arch`），所以 `verdict.json` 里的 `check.sha256` 与证据里的 `inputs.target_sha256` 两边一样，`machine.arch` 不同。逐项比较在 §4。

## 2. 怎样核对

在仓库的根目录：

```sh
cargo build --release -p sysemble-verify
cd docs/experiments/2026-12-25-evidence-exchange
../../../target/release/sysemble-verify linux-packet-filter
../../../target/release/sysemble-verify linux-signed
../../../target/release/sysemble-verify mac-packet-filter
```

每份都应当写“全部成立”，退出码 0。这说的是包没有被动过，不是检验通过；检验的结论写在第一行。再各改一个字节（在副本上改），应当写“不成立”、点出改了的那个文件，退出码 1：

```sh
cp -R linux-packet-filter /tmp/changed
printf 'X' | dd of=/tmp/changed/evidence/steps/11/stdout bs=1 conv=notrunc 2>/dev/null
../../../target/release/sysemble-verify /tmp/changed
```

不用本软件也能核对。清单：

```sh
(cd linux-packet-filter && shasum -a 256 -c MANIFEST.sha256)
```

签名（`SIGNERS` 是包自己带的，只说明“谁自称签了”）：

```sh
(cd linux-signed && ssh-keygen -Y verify -f SIGNERS -I lab@example.invalid -n sysemble-evidence -s MANIFEST.sha256.sig < MANIFEST.sha256)
```

## 3. 放进来之前查过什么

逐个文件查过，没有宿主的用户名、家目录、主机名、网卡的地址与 MAC、`machine-id`（Mac 上是硬件 UUID 与序列号），也没有私钥。会看到、而不属于这几样的：

- `dev`、`/home/dev`、`sysemble-vm`：工位镜像自带的用户与主机名，每个工位都一样。
- `192.168.64.1`、`192.168.64.200`：工位自己的虚拟网段，代码里写死的。
- `machine.host`：宿主的系统名、版本与构建号，证据本来就要写。
- 签名的那份里有测试钥匙的公钥。
- 串口记录里有 Linux 内核自己打印的两个上游作者的邮箱。

`*.raw` 在仓库里默认不收，这个目录另外放行；少一个文件，核对就不通过。

## 4. 结果

**Linux 的两份，在 Mac 上核对**（2026-12-25 11:57 UTC，提交 `34e38e0`）：

| 做了什么 | `linux-packet-filter` | `linux-signed` |
|---|---|---|
| `sysemble-verify` | 全部成立，退出码 0 | 全部成立，退出码 0 |
| `shasum -a 256 -c` | 每一行都对得上 | 每一行都对得上 |
| `ssh-keygen -Y verify` | 没有签名 | 签名有效 |
| 改掉副本里的一个字节 | 不成立，退出码 1 | 没有试 |

**Mac 的一份，在 Linux 上核对**（2026-12-25 14:34 UTC，CachyOS，提交 `135a29b`）：

| 做了什么 | `mac-packet-filter` |
|---|---|
| `sysemble-verify` | 全部成立，退出码 0 |
| `sha256sum -c` | 14 行都对得上 |
| 改掉副本里的一个字节（`evidence/steps/11/stdout`） | 不成立，点出这个文件，退出码 1；其余三项仍成立 |

**同一份检验，两种宿主各判一次**，直接比 `linux-packet-filter` 与 `mac-packet-filter`：

| 项 | 比较 |
|---|---|
| 检验的摘要、被测机定义的摘要、检验用到的文件的摘要 | 相同 |
| 结论，以及 11 步里每一步的结论 | 相同，都通过 |
| 基础镜像的名字与版本 | 相同，`sysemble-vm:0.5.0` |
| 基础镜像的摘要 | 不同：两种处理器各有一份 |
| `machine.arch` | Linux 上是 `x86_64`，Mac 上是 `aarch64` |

两份 `verdict.json` 逐个字段比过（Linux 上又比了一次）：各 161 个，127 个相同；不同的 34 个是时刻、作业与工位的编号、登记的摘要、基础镜像与所判的盘的摘要，没有一个是结论、退出码或检验内容。

这说明的是：同一份检验不用改一个字，就能在两种处理器、两种宿主上判，拿到的证据能逐项对照。它不说明两台工位的盘相同，那是两份不同的盘。
