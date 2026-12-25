# 两种宿主互相核对对方的证据包

- 日期：2026-12-25（UTC）。
- 为什么做：证据包要能拿到别的机器上核对。这里在一种宿主上导出，在另一种上核对，两个方向都做。
- 数据目录：[2026-12-25-evidence-exchange/](2026-12-25-evidence-exchange/)。
- 现状：Linux 的两份在 Mac 上核对过，都成立；各改一个字节，都不成立。**Mac 给 Linux 的那份还没有。**

## 1. 有什么

| 目录 | 在哪里导出 | 判的是什么 | 结论 | 签名 |
|---|---|---|---|---|
| `linux-packet-filter` | CachyOS，x86_64 | 随仓库发布的基线检验 `packet-filter-power-cut/check.workspace.yaml`，前后对照里“之后”的那一次 | 通过 | 没有 |
| `linux-signed` | 同上 | 真机整套 EV 段自己的检验，它故意去找一行不会出现的文字 | **未通过**，本来就该这样 | 整套临时生成的测试钥匙，用完即弃 |

判的都是测试专用的工位，镜像是仓库里的构建脚本用公开的 Debian 13 软件包做的，由 `tools/e2e/runtime_real.sh` 的 BLW 与 EV 两段产生。

第一份的检验与被测机定义两边相同（定义不写 `arch`），所以 Mac 上判同一份检验时，`verdict.json` 里 `check.sha256` 与证据里 `inputs.target_sha256` 应当和这里一样，`machine.arch` 则不同。

## 2. 怎样核对

在仓库的根目录：

```sh
cargo build --release -p sysemble-verify
cd docs/experiments/2026-12-25-evidence-exchange
../../../target/release/sysemble-verify linux-packet-filter
../../../target/release/sysemble-verify linux-signed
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

核对的结果：

| 包 | 在哪里核对 | `sysemble-verify` | 改一个字节 | 不用本软件 |
|---|---|---|---|---|
| `linux-packet-filter` | 导出它的 Linux 机器；一台 Mac | 全部成立 | 不成立，退出码 1 | `shasum` 对得上 |
| `linux-signed` | 同上 | 全部成立 | 不成立，退出码 1 | `shasum` 与 `ssh-keygen` 都对得上 |

## 3. 放进来之前查过什么

逐个文件查过，没有宿主的用户名、家目录、主机名、网卡的地址与 MAC、`machine-id`，也没有私钥。会看到、而不属于这几样的：

- `dev`、`/home/dev`、`sysemble-vm`：工位镜像自带的用户与主机名，每个工位都一样。
- `192.168.64.1`、`192.168.64.200`：工位自己的虚拟网段，代码里写死的。
- `machine.host`：宿主的内核版本与发行版的名字，证据本来就要写。
- 签名的那份里有测试钥匙的公钥。
- 串口记录里有 Linux 内核自己打印的两个上游作者的邮箱。

`*.raw` 在仓库里默认不收，这个目录另外放行；少一个文件，核对就不通过。
