# 0036 软件清单：封闭副本里装着什么

- 状态：已实现；真机检查 R830–R839 在一台 Mac 上通过，只覆盖 Debian（2026-12-24，`docs/acceptance/MC-real-machine.md`）。依据：0014（封闭判定）、0032（证据带出去）、MP2b 契约（检验机）。
- 给谁用：审阅人想知道被判定的那份镜像里有哪些软件，而且要出自产生结论的同一次封闭运行，不是作者手写的一张表。

## 1. 检验里的一步

```yaml
- sbom: {}                       # 只记录
- sbom:
    target: server               # check/v2 有几台被测机时写，与别的步骤相同
    expect:
      absent: [telnetd]          # 一个都不能装着
      present: [openssh-server]  # 都要装着
```

- 没有 `expect`：只记录，从不判为 `fail`，也不算断言。整份检验里只有它时，结论是 `inconclusive`／`no_assert`，清单照样留下。
- 有 `expect`：是断言。名字是包管理器写的完整名字，没有通配、没有版本；空的 `expect`、重复的名字、同一个名字两边都写，开始之前拒绝。每一条不成立的都写进说明。
- 取不到清单：`inconclusive`，原因是新加的 `no_inventory`，说明里写为什么；后面的步骤照常做。登录不进（`no_access`）、被测机没在运行（`target_exited`）、检验机自己坏了（`tool_error`）照原来的原因。查询超时在 `assert exec` 里是 `fail`，在这里不是：没问出来不等于系统不对。
- 一份检验里，每台被测机最多一步 `sbom`（第二份会盖掉第一份的文件），多写当场拒绝。

## 2. 问什么：固定的只读查询

查询写在运行时里（`crates/sysemble-runtime/src/inventory/queries.rs`），检验文件加不进任何东西。

| 来源 | 库在不在，看哪里 | 问法 |
|---|---|---|
| 系统自己 | `/etc/os-release`，没有就 `/usr/lib/os-release` | 前 16 KiB |
| dpkg | `/var/lib/dpkg/status` 不空 | `dpkg-query -W -f '${Package}\t${Version}\t${Architecture}\t${Status}\n'` |
| rpm | `rpm --eval %{_dbpath}`、`/usr/lib/sysimage/rpm`、`/var/lib/rpm` 里有 `rpmdb.sqlite`、`Packages.db` 或 `Packages` | `rpm -qa --qf '%{NAME}\t%{EPOCH}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n'` |
| pacman | `/var/lib/pacman/local/ALPM_DB_VERSION` | `pacman -Q` |
| apk | `/lib/apk/db/installed`，没有就 `/usr/lib/apk/db/installed` | 用 `sed` 取库里的 `P:`、`V:`、`A:` 行 |

- **以库为准，不以程序为准。** Debian 上可以装着 `rpm` 命令，Arch 上可以装着 `dpkg`，它们没有库，不算来源。先看库也避免 `rpm` 在没有库的系统上顺手建一个。
- 有库而没有读它的程序（精简镜像常把 `dpkg` 删掉），整步没有结论：写一份缺了它的清单等于说谎。不止一种包管理器时每一种各算一个来源；有一种答不完整，同样整步没有结论。
- apk 读的是库文件，因为 `apk info -v` 不给体系结构，而且“名字-版本”连在一起，带数字的名字分不清。
- 命令是 `/bin/sh -c '…'` 一个词，登录外壳是什么都一样；`PATH` 前面放系统目录，`LC_ALL=C`。不要 root。被测机里要有 `sha256sum`、`head`、`tail`、`sed`（coreutils 或 busybox 都行）。

**一次问不完。** 一条命令的输出最多带回 64 KiB，而大系统的列表有几百 KiB。所以分两种命令：先一条“普查”，说哪几种库在、每一种的整份列表的 SHA-256；再一页一页取，每页 48 000 字节，最多 64 页（约三百万字节，五万个包）。每份列表的末尾有一行程序的退出码。拼起来的摘要与普查的不同（取的当中系统正在装包）、没有末行、退出码不是 0，都没有清单。每条命令限时 300 秒。

不走“写到文件再拷出来”：那要在被测机里写东西。查询自己不写任何文件；工位副本那条路执行任何一条命令都会在 `/tmp` 里放一个用完即删的目录（MC 契约），`sbom` 也一样。

**看不懂的一行不跳过。** 解析时有一行不合格式，整步没有结论，说明里写第几行。

不列入清单、只计数的（`left_out`）：dpkg 里只剩配置文件或只有名字的条目，rpm 库里的 `gpg-pubkey`（那是公钥，不是软件）。装到一半的 dpkg 包列入：它的文件已经在盘上。

## 3. 走哪条路

与这次判定的 `assert exec` 同一条路，记在 `via` 里：

- `guest`：没有另外的机器在中间。工位自己的状态（`backend: workspace`）的封闭副本里，运行时像执行别的检验命令那样直接登录进去问，以工位的用户身份；模拟的被测机，由运行它的那台机器（封闭判定的检验机，自测时是工位）里的工具经 SSH 去问。
- `checker`：平级被测机的判定里另起的检验机，经被测机的 SSH。全部查询（257 条）在配检验机时随附载放进去，串口上只有它们的摘要，与别的命令相同。

检验里有 `sbom` 而被测机是平级的，就要起检验机、要有 `access.ssh`；没有进出通道的照 MP2b 第 2 条拒绝。

## 4. 证据里多了什么

```
sbom.cdx.json                       清单；检验有几台被测机时是 sbom.<被测机>.cdx.json
steps/<n>/sbom/os-release           原始回答
steps/<n>/sbom/{dpkg,rpm,pacman,apk}.txt
steps/<n>/sbom/checker-<k>.json     经检验机时，每问一次一份记录（别的步骤仍是 steps/<n>/checker.json）
```

`repeat` 大于 1 时，清单在 `run-<r>/` 下，原始回答在 `steps/run-<r>/<n>/` 下。

清单（`manifest.json`）里这一步多一个字段 `sbom`（别的步骤没有它，旧证据的字节不变）：`file`、`sha256`、`components`（个数）、`os`、`sources`（`name`、`packages`、`left_out`、`query`、`output_sha256`）、`via`、`statement`。`expect` 不成立时照样有。自测的任务结果里也有这一项，`file` 是 `null`：自测不留文件。

系统没有 os-release 时照样出清单：不编发行版，操作系统写 `linux`，purl 里没有发行版那一段，“限制”里记一条。

## 5. 格式：CycloneDX 1.5 JSON

- `metadata.component`：`type: operating-system`，`name` 是 os-release 的 `ID`，`version` 是 `VERSION_ID`（没有就不写），`description` 是 `PRETTY_NAME`。
- `components[]`：`type: library`，`name`、`version`、`purl`，`bom-ref` 与 `purl` 相同。
- purl：`pkg:deb/<ID>/<名字>@<版本>?arch=…`、`pkg:rpm/…@<版本>-<发布号>?arch=…&epoch=…`、`pkg:alpm/…`（pacman 不报告体系结构，不写）、`pkg:apk/…`。`+` 写成 `%2B`，冒号不转。rpm 的 `version` 带 epoch（`1:3.2.1-2.fc40`），purl 里 epoch 是单独一项。
- `compositions` 写 `aggregate: incomplete`，`metadata.properties` 里有那句说明：文件单独流出去时也看得出它不是全部。

**同样的软件包，逐字节相同。** 字段的次序由结构定（不靠 map 的次序），按 purl 的字节排序并去重，没有时间，没有运行时的版本，不写走的哪条路；`serialNumber` 是除它自己之外全文的 SHA-256 做成的 UUID（第 8 版）。测试里有一份全文对照。

用 `serde_json` 自己写，没有加依赖。

**拿官方的模式核对过（2026-12-26），不用改。** `tools/check-sbom-schema.py` 把清单对着 CycloneDX 1.5 官方的 `bom-1.5.schema.json` 核对，另看模式里只用文字写的两条：`bom-ref` 不重复，`compositions` 指到的东西在文件里。模式下载到临时目录、核对摘要，不进仓库；没有网络时说“跳过”。
- 真的封闭判定写出来的四份（Debian 13 的虚拟机，324 到 467 个包）：都合。
- 用同一段代码、照四种包管理器的输出写的样本，加上没有 os-release 和一个包也没有的两种：都合。rpm、pacman、apk 只有样本，没有拿真系统上取的清单核对过。
- 反过来，类型写错、缺名字、序号不成形、多一个字段、编号重复、指到没有的东西，脚本都说得出来。

CI 每次推送都跑样本那一套。

## 6. 两份清单的差

`evidence.sbom_diff {base, head, target?}`，命令行 `sysemble evidence sbom-diff <之前> <之后> [--target <名字>] [--json]`，只读，不记操作记录。

- 结果：`base`、`head`（各 `evidence`、`file`、`sha256`、`components`、`os`）、`added[]`、`removed[]`（`name`、`version`、`purl`）、`changed[]`（`name`、`from`、`to`、`arch`）、`same`、`statement`。
- 对照的键是包管理器、名字、体系结构。发行版不在键里：升级到下一个发行版是换版本，不是全删全装。
- 同名几个版本并存的（内核）按集合比：两边各只剩一个不同的才算换版本，否则算多了、少了。
- 读之前核对证据目录与登记的摘要、清单文件与步骤里记的摘要，不符是 `SYSEMBLE_INTEGRITY`。封存时遮过凭据的那份文件例外（“限制”里写着），与 `check.yaml` 同一条规则。
- 证据里有几台被测机的清单而没有写 `target`，拒绝并列出名字。重复执行的判定取第一次执行的那份。

## 7. 导出

- 包里照样带全部证据文件，所以清单与原始回答都在，`MANIFEST.sha256` 与登记的摘要都盖住它们。核对程序另外比一次：步骤记的摘要就是包里那个文件的摘要。
- 报告：有清单时多一节“被判定的系统里有哪些软件”（系统、个数、由谁报告、从哪里问的、文件与摘要、它不包括什么）。
- 前后对照（`verify.compare`，或声明里的一对）两边都有清单时，报告在对照下面列出差别，最多 500 行，全部在 `verdict.json` 的 `sbom_diff` 里。只有一边有时写明没有比较。没有对照时 `sbom_diff` 是 `null`。
- 差别是导出时由运行时算的。另一边的清单在另一条证据里，不在这个包里；报告写明它的编号与摘要，要重算就向给包的人要那一份。

## 8. 它证明不了什么

- 它说的是**封闭副本运行时，包管理器报告了什么**。手工拷进去的文件、`make install` 的程序、容器里的内容、pip、npm、cargo 等装的包都不在里面。这句话在记录、清单文件、报告、命令行的输出里都有。
- 由被测系统自己报告：包管理器或它的库被改过，清单就是错的。封闭判定保证的是没有人在判定当中动它，不保证它诚实。
- 不验证装着的文件与包管理器记的是否一致（`dpkg -V`、`rpm -V` 没有做）。
- 不匹配漏洞、不分析许可、不出 SPDX、清单不单独签名（包整个签）。

## 9. 测试与限度

自动测试：四种包管理器输出的解析（epoch、外来体系结构、多版本、怪名字、坏行）；全文与次序、重复无关；`expect`；查询在本机的外壳里对着一个临时目录里的小系统真跑，另对本机自己的 dpkg 真跑（没有就跳过）；替身被测机上的两条路、几台被测机、重复执行；差、报告三种语言、核对程序。普查与 apk 那条另外手工在只有 busybox 的根目录里跑通过一次。

真的 rpm、pacman 与 apk 系统在容器里对过：Fedora 43、Arch、Alpine 3.23 与 edge，清单与包管理器用别的问法列出的完全一致（`tests/real_inventory.rs`，平时跳过；[记录](../experiments/2026-12-25-t3-inventory.md)）。

没有跑过的：这几种系统经封闭判定取清单。真机检查（2026-12-24 通过）是 `tools/e2e/lib/sb_segment.sh` 的 R830–R839（`--only SB`），用 Debian 的镜像，只覆盖 dpkg；`guest` 那条路在 R834、R835、R837 的自测里和 R839 的 `verify.compare`（工位状态）里走。

## 10. 以后

- **从静止的盘上读包数据库**，不启动被判定的系统：不受运行中的系统说谎的影响，也能给没有 SSH 的机器出清单。要在一台封闭机器里只读挂上盘、自己解析 dpkg 的文本、rpm 的 sqlite／ndb、pacman 与 apk 的目录。与运行中报告的对一遍，两者不同本身就是发现。
- 各语言自己的包（锁文件、`dist-info`、`node_modules`），另列来源，不与系统包混在一起。
- `dpkg -V`、`rpm -V` 一类：装着的文件是否还是包里的那些。
