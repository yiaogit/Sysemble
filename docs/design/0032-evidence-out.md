# 0032 证据带出去：导出包、报告、签名与独立核对

- 状态：已实现；真机检查 R780–R789 在一台 Mac 上通过（2026-12-24，`docs/acceptance/MC-real-machine.md`）。依据：`EVIDENCE-CHAIN` 第 4 节、0014（封闭判定）、0017（审批点）。
- 给谁用：拿着结论去说服别人的人，和从来不装这个软件、却要判断“这件事真的做过没有”的审阅人。

## 1. 要解决的事

封闭判定的证据一直留在运行时自己的目录里，界面上只看得到摘要的前几位，出不去。审阅人要的是三样：一份读得懂的报告；一份能用普通工具核对的原始记录；一个他信得过的签名——是客户自己的钥匙，不是我们的。

证据本身的格式（`evidence/e<N>/`）一个字节都不改。导出是在它外面包一层。

## 2. 包的样子（格式，别人会依赖它）

```
<目录>/
  report.html          给人看的报告，一个文件，不带脚本，不引用外部资源
  verdict.json         结论，给程序读；format = sysemble.dev/evidence-bundle/v1
  claims.json          指向这条证据的声明；没有就没有这个文件
  history.jsonl        操作记录的链里覆盖这次判定的一段
  evidence/            证据目录 e<N> 的逐字节副本（manifest.json、check.yaml、target.yaml、steps/、serial/、frames/ …）
  MANIFEST.sha256      上面每个文件一行
  MANIFEST.sha256.sig  签过名才有
  SIGNERS              签过名才有
```

`MANIFEST.sha256`：每行 `<64 位小写十六进制><两个空格><相对路径>\n`，按路径的字节排序，不含它自己、`.sig` 与 `SIGNERS`。`shasum -a 256 -c MANIFEST.sha256` 直接能用。路径里有控制字符或反斜杠的证据不导出（那种行 `shasum` 有另一套转义），返回 `SYSEMBLE_INVALID_ARGUMENT` 并写明是哪个文件。

**版本。** `verdict.json` 的 `format` 是整个包的版本。加字段不换版本，读的一方要忽略不认识的字段；删字段、改含义换成 `/v2`。核对程序遇到不认识的 `format` 判为不通过，不猜。

### 2.1 `verdict.json`

| 字段 | 内容 |
|---|---|
| `format` | `sysemble.dev/evidence-bundle/v1` |
| `evidence`、`job`、`created_at` | 证据编号、产生它的任务、写清单的时刻 |
| `exported_at`、`runtime_version` | 导出的时刻、做判定的运行时版本 |
| `verdict`、`reason`、`tally` | `pass`、`fail`、`inconclusive`；没有结论时的原因；各多少次 |
| `machine` | `workspace`、`checkpoint`、`checkpoint_sha256`（判的是工位自己的盘时，那块盘的摘要，见 0034 第 10 节；别的判定与老的证据是 `null`）、`stage`、`environment`（`simulated`、`virtualized`）、`base_image`、`base_image_sha256`、`images`（主盘与现成的盘：`role`、`path`、`sha256`、`size`）、`targets`（被测机的名字）、`checker`（判定另起了检验机时：`image`、`broken`、`file` 指向 `evidence/checker/checker.json`；没有是 `null`） |
| `check` | `path`（判定时给的文件名，老证据是 `null`）、`sha256`（判定时读到的原文的摘要）、`file`（包里的副本）、`file_sha256`、`masked`（封存时遮过凭据的值，两个摘要因此不同）、`confirmed`（`true`、`false`；没有确认记录可查时 `null`）、`confirmed_at`、`security_baseline`（§5，没有是 `null`） |
| `runs[]` | `run`、`verdict`、`reason`、`steps[]` |
| `runs[].steps[]` | `index`、`kind`、`target`、`verdict`、`reason`、`detail`、`started_at`、`finished_at`、`exit_code`、`files`（这一步留下的文件在包里的路径）、`sbom`（软件清单的记录，设计 0036；别的步骤是 `null`） |
| `started_at`、`finished_at` | 第一步开始、最后一步结束 |
| `comparison` | 前后对照：`role`（这条证据是 `base` 还是 `head`）、`base`、`head`（各 `{evidence, result}`）、`effect`；没有是 `null` |
| `sbom_diff` | 前后两边的软件清单差在哪里，每台被测机一项：`target`、`difference`（`evidence.sbom_diff` 的结果；不是两边都有清单时 `null`）。没有对照时 `null`（设计 0036） |
| `limitations` | 判定自己写下的限制，原样 |
| `registered` | 登记在链上的那一行：`seq`、`at`、`digest`（证据目录的摘要）、`hash` |

步骤的参数不在 `verdict.json` 里重复，原文在 `evidence/check.yaml` 与 `evidence/manifest.json`。

### 2.2 `history.jsonl`

从这次判定的第一行（任务号相同的最早一行）的**前一行**，到登记这条证据的那一行（`evidence.seal`），一行不缺。属于这次判定的行原样给出；夹在中间的别的行（别的工位、别人的命令）只给 `{"seq", "prev", "hash", "withheld": true}`：足够接上链，不把与此无关的内容带出去。开头的那一行也总是这样给。

一行的 `hash` 是：去掉 `hash` 字段、键按字节排序、不带空白的 JSON 的 SHA-256。每行的 `prev` 是上一行的 `hash`，`seq` 逐一加一。`evidence.seal` 那一行的 `params_sha256` 就是 `evidence/` 目录的摘要：目录下每个文件一行 `<sha256>  <相对 evidence/ 的路径>\n`，按路径字节排序，整段再算 SHA-256。所以链、目录、结论三样互相咬住。

### 2.3 `claims.json`

`{"format": "sysemble.dev/evidence-claims/v1", "evidence": "e7", "claims": [...]}`，每条照 `claim.list` 给的原样，只取 `head` 或 `baseline` 指向这条证据的。

### 2.4 `SIGNERS`

一行 OpenSSH 的 allowed signers：`<身份> namespaces="sysemble-evidence" <钥匙类型> <公钥>`。包里带的这一份只说明“谁自称签了”；审阅人应当用自己手里的那一份（`--signers`）。

## 3. 导出

`evidence.export {id, out, format?, lang?}`，命令行 `sysemble evidence export <编号> --out <目录> [--format bundle|junit|sarif] [--lang zh|en|es]`。

- 运行时的记录只读。导出前重算证据目录的摘要，与链上登记的比；导出后用核对程序的同一份代码把包自查一遍，不通过就不留下。
- `out` 可以不存在，也可以是空目录；不能在运行时自己的目录里（先解开符号链接再判断），不能有 `..`，不覆盖任何东西。先写在旁边的临时目录里，写完改名，所以不会留下半个包。
- 别的包带来的记录按公开的方法去问：声明问 `claim.list`，确认问 `check.status`，前后对照先看产生证据的任务是不是 `verify.compare`、再看声明。方法不在或没有答案，就当没有这项记录，对应的字段是 `null`，不报错。确认只认内容：`confirmed_sha256` 与判定时读到的检验文件一致才算确认过，文件后来改了不影响。
- 操作记录里一行：`export: e7 -> manifest=<清单的摘要>`，目标是证据编号。签名靠这一行认出“这是我导出的那个包”（§6）。

**不带出秘密。** 封存时已经做的：当时挂着的凭据的值在每个文件里遮掉，被测机定义里的密码换成 `<redacted>`。导出时再看一遍：现在挂着的凭据的值如果出现在任何要写出去的文件里（凭据可能是封存之后才挂的），整个导出拒绝，`SYSEMBLE_PROTECTED`。不在导出时替它遮：证据不在出门的路上改。报告里 `input: {type: …}` 只写敲了多少个字符。**挡不住的**：检验文件里直接写着的文字、命令自己打印出来的别的秘密、编码过的值。它们会原样出去；检验文件里不要写密码。

## 4. 报告

`report.html` 是一个文件：样式写在里面，没有脚本，不引用任何外部资源，页头另有一条内容策略禁止脚本与加载。白底黑字，浏览器里打印就是 PDF。中文、英文、西班牙文三份词表在 `crates/sysemble-runtime/src/bundle/text/`，测试保证三份的键与占位一致。西班牙文只是报告的语言，工具自己仍然只有中文与英文；命令行的 `--lang es` 只在 `evidence export` 上成立。

依次是：结论与它的意思、要证明什么（声明、安全要求）、在哪台机器的哪个状态上、用哪份检验（摘要、有没有人认可过）、逐步的结果、前后对照、限制、怎样自己核对。没有的记录照实写没有，例如没有前后对照时写明“这个结果说的是现在怎样，不说明这是由这件事带来的”。

来自机器、检验文件与代理的文字全部转义；控制字符与改变书写方向的字符换成替代符。命令与输出最长显示 600 个字符，全文在 `evidence/` 里。

## 5. 两种标准格式

两种都只写一个文件，不带签名，也不能拿来代替包：它们是给流水线看的摘要。

**`junit.xml`。** 一份检验文件一个 `testsuite`，每次执行的每一步一个 `testcase`；`fail` 是 `failure`，`inconclusive` 是 `skipped`，说明里先写原因。`properties` 里有证据编号、结论、工位、检查点、环境、检验文件与证据的摘要。整体结论没有体现在任何一步上时（例如一条断言也没有），另加一个名为 `verdict` 的用例，免得看起来全绿。许多流水线把 `skipped` 当作没有问题：要拦住没有结论的判定，看属性 `sysemble.verdict`。

**`results.sarif`（2.1.0）。** 只对带安全基线标记的检验有意义，没有标记返回 `SYSEMBLE_INVALID_ARGUMENT`。标记是检验文件顶层的一个可选字段，执行时不看它，`check/v1`、`check/v2` 都可以写：

```yaml
security_baseline:
  id: ssh-no-root-login        # 必填，规则编号
  title: 不允许 root 登录        # 可选
  level: error                 # 可选：error（默认）、warning、note
```

检验是规则，每个没有通过的步骤是一条结果，位置是 `<工位>:<检查点>[/<被测机>][<文件路径>]`。通过的步骤不出结果；没有结论的步骤写进 `invocations[].toolExecutionNotifications`，整体没有结论时 `executionSuccessful` 是 `false`。

## 6. 用客户的钥匙签名

`evidence.sign {dir, key, identity?}`，命令行 `sysemble evidence sign <目录> --key <公钥或钥匙文件> [--identity <名字>]`。

用 OpenSSH 的签名格式，命名空间 `sysemble-evidence`，签的是 `MANIFEST.sha256`。签名由用户自己的 `ssh-keygen -Y sign` 做，代理里的钥匙、硬件钥匙、磁盘上的钥匙都行。运行时只打开 `.pub`；给的是钥匙文件时读它旁边的 `.pub`，从不打开没有 `.pub` 后缀的文件。清单的内容经标准输入交给 `ssh-keygen`，签的就是核对过的那些字节。120 秒内没有签成（没有碰硬件钥匙、没有输口令）算超时。签完先自己核对一遍，再写 `.sig` 与 `SIGNERS`，都不覆盖已有的文件。

**签名是一次授权。** 0017 里“发布声明的签名”（闸门 `release`、方法 `release.run`）只有声明，没有实现。这里没有去占用它，在审批框架里新加一种闸门 `evidence_sign`，排在最后，恒为开，批准要 `auth: device_owner`，与 `waiver`、`release` 同一条规则。`gate.get` 的结果没有加这一项（那个形状没有改）。无论谁来请求，`evidence.sign` 都不直接回答，总是变成一个等批准的任务；App 里人自己点“签名”也走这条路，由外壳先做设备主人验证，再替他批准，验证没有通过就把请求关掉。

**批准的是什么。** 请求那一刻的清单摘要与钥匙指纹写进等批准的请求，也写在给人看的那句话里；放行时重新核对，任何一样变了就不签。

**只签自己导出过的包。** 包各部分互相吻合还不够：报告与声明没有别处可对，有人可以改写报告再重做一份清单。所以签名之前在操作记录里找 `evidence.export` 的那一行，清单的摘要必须一字不差，否则 `SYSEMBLE_PROTECTED`。要签别处来的包，用上面同一条 `ssh-keygen` 命令自己签。

签成之后另有一行 `evidence.sign`，目标是证据编号，`params_sha256` 是清单的摘要，说明里有钥匙的指纹。

## 7. 独立的核对程序

`sysemble-verify <目录> [--signers <文件>] [--lang en|zh|es]`，单独一个小包 `crates/sysemble-verify`，只依赖 `serde_json` 与 `sha2`，不依赖运行时与接口包。Linux 的安装包里有它；怎样单独拿它用，见 [crates/sysemble-verify/README.md](../../crates/sysemble-verify/README.md)。运行时反过来用它的格式定义与自查。

| 核对什么 | 不成立的情形 |
|---|---|
| 文件 | 清单读不懂、没有排序、路径不老实；少了、变了、多了文件；有符号链接。`.DS_Store` 只提一句，不算多出来的 |
| 操作记录 | 某行的 hash 与内容不符；`prev` 或 `seq` 接不上；最后一行没有登记这条证据；登记的摘要与 `evidence/` 不符；与 `verdict.json` 写的登记不是同一行 |
| 结论 | 不认识的 `format`；`verdict.json` 的任何一项与 `evidence/manifest.json` 不符；检验文件不是当时执行的那一份；声明与前后对照里关于这条证据的话与结论不符 |
| 签名 | 有 `.sig` 时：核对不过、签名人不在名单上。给了 `--signers` 却没有签名、或者有 `SIGNERS` 却没有签名，也不成立 |

退出码：全部成立 0，有不成立的 1，命令写错 2。没有签名、也没有给 `--signers` 时可以是 0，但会写明“没有人为这个包作保”。

## 8. 一个包证明不了什么

- 它证明的是：各项记录彼此吻合，签名之后没有变过，以及签的人是谁。
- 没有签名的包谁都可以从头伪造一个：链是自洽的，但没有锚在外面。要防这一点，看签名，或者向给包的人要同一行操作记录（报告末尾写着行号与 hash）。签名说的也只是“这个人愿意作保”。
- 运行时所在的电脑如果本身不可信，记录一开始就可以是假的。
- 它不证明检验问的是对的问题。检验文件在包里，要读。
- 只给了 hash 的行，内容核对不了，只能核对它们在链上的位置。
- `confirmed`、`effect`、声明的文字是导出那一刻运行时的说法，核对程序只核对它们与这条证据不矛盾。
- 在同一个机器状态上重放判定，是后面的包。

## 9. 测试与限度

自动测试：核对程序对手工按格式造的包（不经过运行时）验各种篡改；运行时的导出、报告、两种格式、秘密、记录的取用；经套接字的导出、签名、批准前后换包与换钥匙。签名测试用临时目录里现做的钥匙，没有 `ssh-keygen` 时写明跳过。

真机检查是 `tools/e2e/lib/ev_segment.sh` 的 R780–R789（`--only EV`），需要真的虚拟机。硬件钥匙与带口令的钥匙没有自动测试：口令由用户自己的 askpass 程序或代理来问，运行时没有终端。

自己定的取舍：

1. 证据目录整个原样放在 `evidence/` 下，而不是挑几个文件平铺：这样包里的文件能直接与链上登记的摘要对上。代价是帧多的证据包会大。
2. 历史片段里别人的行只给 hash。代价是审阅人看不到同一时间别的工位在做什么，换来的是不把无关的命令行带出去。
3. 签名不能由运行时替人判断内容，只能保证签的是它自己导出的那一份。
