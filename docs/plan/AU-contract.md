# AU 契约：从外面看一块系统盘

- 状态：**施工中**（2026-12-26）。用户的要求（原话）：“我需要在 sysemble 软件的层面加入这些专业的检测能力，让 sysemble 可以提供给一个在开发中的系统和对于 debian 一样甚至更好的检测能力”。
- 依据：2026-12-26 的实测（第 1 节）；设计 0014（封闭判定）、0025（平级被测机）、0035（从外面看端口）、0036 §10（“从静止的盘上读……要在一台封闭机器里只读挂上盘”）；MP2b 契约（检验机）。
- **2026-12-26 用户的决定**（原话）：“我们既然需要通用那么最好的方案是重写”。照此改了四处：公认的要求改写成我们自己的要求表，默认就跑（第 10 条）；OpenSCAP 退成要了才跑的附加项（第 12 条）；镜像默认不带它（第 7 条）；不再从它的内容里挑一份“通用规则”。
- 设计文档在做完后写成 `docs/design/0038-audit.md`；本文件是分工时大家共同照着做的那一份。

## 1. 为什么这样做

现成的检查软件是给已知的发行版写的。2026-12-26 用一个自己拼的小系统（内核加 BusyBox）埋了六处问题去试：

| 埋的问题 | Lynis 3.1.8 | OpenSCAP 现成规则 | OpenSCAP 单写的规则 | EMBA 2.0.6 的两个模块 | nmap 7.94 |
| --- | --- | --- | --- | --- | --- |
| 第二个用户编号为 0 的账户（口令锁着） | 报 | 不适用 | 不报（规则放过锁着的） | 报 | |
| root 空口令 | 说都有口令 | 不适用 | 报 | 不报 | |
| `/etc/shadow` 人人可读 | 不报 | 不适用 | 报 | 报 | |
| 藏着的 setuid 外壳 | 不报 | 不适用 | 报（自己写的规则） | 报 | |
| 开机起 telnet，给 root 外壳 | 说没装 | 不适用 | 报（自己写的规则） | 不报 | 报 |
| `/etc/inittab` 人人可改 | 不报 | 不适用 | **说通过**：离线时它没认出分区，什么都没看 | 报 | |

三条结论，后面每一条都从这里来：

1. **没有软件包数据库的系统，要由造它的人说明它应该是什么样**（说明书）。没写在上面的就是问题。
2. **“通过”先要证明自己看得见**：每条规则在这个系统的副本上先认出一处埋进去的缺陷，它说的“通过”才算数。
3. 现成规则的好处是大家认识它的编号和取值，坏处是只认识自己的发行版。把两样分开：**要求（查什么、多少算对、对应哪条公开标准）拿过来，写成我们自己的表；怎么查由我们自己写**，不靠发行版的名字、软件包数据库或现成的目录布局。

一份公开的规则库（SCAP Security Guide 0.1.83）给 Debian 13 写了 802 条，逐条数过：455 条与发行版无关（文件权限与属主 229、内核编译选项 67、内核运行参数 68、内核模块 16、挂载选项 26、分区 11、账户 17、SSH 21），347 条是围着某个发行版的软件包、服务、审计守护进程、PAM、图形界面写的。前一类重写，后一类不重写。三年里（0.1.71 到 0.1.83）前一类要求的取值只有 6 条改过，新增 125 条几乎都是文件权限：内容变得慢，维护的主要是“新加了什么”，用脚本列出来（第 20 条）。

## 2. 用户看到什么

```yaml
# system.yaml —— 说明书，造系统的 agent 写，人看
apiVersion: sysemble.dev/system/v1
name: Fieldbox
version: "0.3"
components:
  - {name: busybox, version: 1.36.1, license: GPL-2.0-only, files: [/bin/, /sbin/]}
accounts:
  root: {uid: 0, login: none}
ports: [8080]
privileged: []
shared_directories: [/tmp]
```

```sh
sysemble audit dev out/disk.raw --system system.yaml      # 几秒，给造系统的 agent 反复用
sysemble audit dev out/disk.raw --draft system.yaml       # 从盘上写一份说明书的草稿，人再删改
sysemble audit dev out/disk.raw --findings all.jsonl      # 找出来的每一处写成文件，一行一处
sysemble audit dev out/disk.raw --draw 417                # 缺陷埋在哪里，由这个数、盘和规则程序一起决定
sysemble audit --rules                                    # 有哪些规则
```

```yaml
# 检验里的一步；封闭判定里做，留证据
- audit: {system: system.yaml}
- audit: {system: system.yaml, fail_on: high}
# 附加项，要了才跑：发行版自己的现成规则
- audit: {openscap: {profile: cis_level1_server, must_pass: [accounts_no_uid_except_zero]}}
# 正在运行的机器：全部 65535 个 TCP 端口里，除了这几个都不许开着
- assert: {probe: {tcp_only: [22, 8080]}}
```

## 3. 各条

### 看的是什么

1. **看的是交上来的那块盘，不是跑过以后的。** 检验点名的被测机的 `image`，还没有启动过的那一份；`backend: workspace` 的检验看的是被判定的状态的盘。不需要系统起得来，也与它是哪种处理器的无关。
2. **只收裸盘**：GPT、MBR，或整块盘就是一个文件系统。qcow2 等在方法阶段拒绝，写明怎么转。
3. **根文件系统是会启动的那一个**：说明书写了 `root_partition` 就用它；不写时，看盘上的启动菜单没有人选时起哪一项，照它的 `root=` 与 `rootflags=subvol=`；菜单什么也没说，才挨个挂上各分区，取编号最小的、有 `/etc/passwd` 或（`/sbin/init`、`/init`、`/usr/lib/systemd/systemd` 之一）的一个。盘上另外还有系统、或者从盘上定不下来会起哪一个，在 `limits` 里写明；菜单说的根不在这块盘上，没有一条规则说“通过”；菜单说的分区读不出来，报错，不拿别的顶替（2026-12-26 改：原来总是取编号最小的，而启动的可能是另一个）。系统从来不挂的分区，只在那里找内核和启动菜单，找到的写明在哪个分区，别的不看。再把**这个系统起来时自己会挂的东西**都只读挂到位，照它的 fstab、systemd 的挂载单元与启动脚本里的 `mount` 命令：别的分区、绑定挂载（bind）、叠加（overlay）、systemd 按用途认出来的分区；挂上以后再问一遍，直到没有新的（单元可能就在另一个分区的 `/usr` 上）（2026-12-26 改：原来只照 fstab 挂分区，别的一声不响地跳过；第二次挑错的人用一行 bind 换掉 `/etc`，账户规则全说通过，而系统真的起来后 root 没有口令）。挂不上、而那个位置上又有看过的文件时，看到的就不是系统会看到的，没有一条规则说“通过”；那个位置是空的，写进 `limits`，而挂的东西就在这块盘上时（文件里的文件系统、读不了的分区），说“每一个文件都如何”的规则没有答案；东西在别的盘上或别的机器上的，只写明。
4. **挂法**：`ro,nodev,nosuid,noexec`；没写完的日志在副本上补完（2026-12-26 改：原来写的是 `noload`，那样看到的是一棵谁也不会去跑的树；0039 的挑错者造出了反例）。补不了时规则不说“通过”。认的文件系统：ext4、vfat、squashfs、erofs、xfs、btrfs、f2fs（内核有哪些就认哪些，写进镜像清单）。LVM、LUKS、只在初始内存盘里的系统：这一版不看，写明。

### 在哪里看

5. **读盘机**：另起一台平级虚拟机，与检验机同一个辅助进程、同一个驱动（`PeerDriver`，`preloaded`，`attached` 的两块 `Data` 盘），没有网卡，不进窗口账。看完自己关机，用完即弃。它从不执行被看的系统里的任何程序，也没有任何凭据。
6. **三块盘**：`vda` 是读盘机镜像的克隆；`vdb` 是被看的盘的克隆（用完就删，原件不动）；`vdc` 是交换盘（`sysemble_audit::job`：前 16 MiB 是任务，后面是答案，没有文件系统）。没有网络、没有串口协议：串口上印的都当杂音，留末尾给人看。
7. **镜像** `sysemble-reader:<版本>`：`reader.img`（ESP 里一个统一内核映像，第二个分区是只读的根，里面是 `sysemble-guest`）与 `sysemble-reader.json`（名字、版本、协议号、大小、SHA-256、体系结构、认得哪些文件系统）。默认**不带** OpenSCAP；`build-reader.sh --with-openscap` 造的那一份另有 `oscap`、它的库与规则内容，清单里多出 `oscap` 与内容的版本、内容清单。找法、验法与检验机镜像一样：配置里的目录、`SYSEMBLE_READER_IMAGE_DIR`、`$SYSEMBLE_HOME/images/sysemble-reader-<版本>`、App 的 `Resources/images/…`、`engine/vm/reader/build`。没有时：方法阶段 `SYSEMBLE_HOST_UNSUPPORTED`，写明找过哪里、怎么造。
8. **只有造镜像时联网**；看盘时什么都不下载，断网的机器上一样能用。
9. 1536 MiB、2 个处理器，进内存预算，名字 `reader:<任务号>`，不占台数。时限 600 秒，可取消。

### 怎样判

10. **规则**在 `sysemble-audit::catalogue`，名字一旦发布不改。每条规则四种结果：`pass`、`fail`、`not_applicable`（系统里没有它说的东西，或缺说明书）、`not_answered`。后两种不是通过。
    - **一条规则可以是一张要求表**（内核运行参数、不需要的驱动、挂载选项、敏感文件的权限、内核编译选项、SSH 的设置）：每一行是一个要求——查什么、多少算对、严重程度、公开标准的编号（`references`）、它从哪几条上游规则来（`upstream`）。行也有名字，发布后不改。
    - 结果里除了不成立的（`findings`，每处带它自己的 `references`），还写**成立的行**（`held`）与**没有答案的行**（`unanswered`）。没有查的不算查过。每条 `pass` 写明看过多少个什么（`looked_at`），每个 `not_applicable` 在 `note` 里写明在哪里找过。
    - 标准的正文不抄，只写编号：说的是“与它有关”，不是“符合它”。上游的规则按 BSD-3-Clause 取其要求与取值，出处与许可写在 `crates/sysemble-audit/THIRD-PARTY.md`；GPL 的检查软件不抄代码、不抄表、不抄字句。
11. **考核**：读盘机把被看的根盖上一层内存里的可写层，埋缺陷，再跑一遍。在文件里找东西的规则随机埋 59 处，每个难找的位置再各一处；对象少的规则每种写法各一处；要求表用得着的每行一处。全部认出才是 `noticed`，少认一处就是 `missed`；没有办法埋的是 `not_examined`；报告写埋了几处、认出几处、是哪几种样子。**考过以后，`missed` 与 `not_examined` 的 `pass` 改成 `not_answered`**，`note` 写原因（2026-12-26 第三次挑错以后改）；`fail` 与 `not_applicable` 不变；不考核时规则的回答不变，写明一条也没有考过。考核在第二层上做，第一遍的结果不受影响。（理由：0039 定理 5、6。原来写的是各埋一处。）2026-12-26 第二次挑错以后加的：
    - **考场不由规则自己划。** 位置的名单由考核自己列，不用规则走目录的那段代码；一条规则该在哪些地方找，照它的那句话在考核这边另写一份，不从规则的代码里取。两份名单里目录的个数不一样，就写明，所有“每一个都如何”的规则回答“没有答案”。根下面的每个目录另外各埋一处。
    - **每条规则的缺陷用一份自己的副本**，别的规则的不放进来；另抽 5 处，每处一份副本，里面只有这一处。单独的有一处认不出，就是 `missed`；单独时认得出、和别的埋在一起时认不出的，算认出，写明。两个数在报告里分开写。
    - **有一份副本什么也不埋**，全部规则都问一遍，回答必须与原盘一样；不一样的规则是 `not_examined`。
    - **埋下去的先验一遍**：在不在、权限与主人是不是要的那样、别人到不到得了。放不成的换个地方；换不了的不算埋过，写明是哪一种。
    - **抽签的数**由四样东西算出：盘上全部文件的名字、规则程序自己的 SHA-256、规则的名字、要求检查的人报的一个数（`draw`，不写是 0）。四样都在报告里，别人算得出同样的位置。不用时钟和真的随机数。封闭判定里没有人来报，由运行时在取下盘的副本以后向操作系统要一个，写进报告。
    - **比的是写出来的报告**，不是内存里的东西；规则的代码里不出现埋的东西的名字。找出来的全部地方另存一份（`findings.jsonl`，在证据的 `steps/<序号>/audit/` 里；命令行用 `--findings <文件>` 要），报告里每条规则印前 50 处。
12. **OpenSCAP 是附加项，要了才跑**：`openscap` 不写＝不跑；`{}`＝跑、只记录；`{profile, must_pass}`＝点名的几条参与判定。同一个挂好的根、离线方式，内容按 os-release 选；这个系统没有对应的现成内容、或镜像不带 OpenSCAP 时，写明没有跑成的原因，不拿别的发行版的内容顶替。埋的缺陷它也要认：认不出的，它的 `pass` 不算数。
13. **一步的结论**：
    - `fail`：有严重程度不低于 `fail_on`（缺省 `medium`）、没有被接受的问题；或 `must_pass` 里有一条是 `fail`。
    - `inconclusive`／`not_read`（新的原因）：读不出盘、找不到根、读盘机坏了或超时、`must_pass` 里有一条没有给出 `pass` 或 `fail`、有一条不低于 `fail_on` 的规则 `not_answered`、或者没有考核（没有考过、没有全部认出的“通过”都没有东西支持，考过以后它们就是 `not_answered`；2026-12-26 改：原来没有考过的“通过”也算通过，第二次挑错的考4）。一条不适用的规则如果没有认出为它埋的，也是 `inconclusive`。`audit.run` 不考核时（`exam: false`）因此最多是 `inconclusive`。`must_pass` 点名的是别人的规则，多数没有办法替它们埋：说了 `pass` 而没有考过的，照样算数，结论那句话里写明有几条没有考过。
    - 其余 `pass`。`fail` 优先于 `inconclusive`。
14. **接受**：说明书的 `accept` 写明规则、哪一处、理由；证据里照样列出，标着理由。
15. **`audit` 是断言**，`has_assert` 为真。一份检验每台被测机最多一步 `audit`。

### 留下什么

16. 证据：`audit.json`（几台被测机时 `audit.<被测机>.json`）就是读盘机的 `report.json` 原文；`steps/<n>/audit/`：`system.json`（用的说明书）、`openscap/arf.xml.gz`、`openscap/results.txt`、`console.log`（末尾 64 KiB）、`reader.json`（镜像名、版本、摘要、耗时）。`manifest.json` 这一步多一项 `audit`：`file`、`sha256`、`counts`、`declared`、`root`、`openscap`（内容、版本、profile）、`statement`。说明书是输入文件，角色 `system`。
17. 自测（`check run`）与 `audit.run` 用同一条路，不留证据；报告在任务结果里。
18. 导出的报告里这一步有一张表：不成立的规则、各处、相关的公开要求；考核没通过的规则单列；写明这一步证明不了什么。

### 正在运行的机器：全部 TCP 端口

19. **`assert: {probe: {tcp_only: [...]}}`**：由运行时自己在平级被测机的网卡另一头问遍 65535 个 TCP 端口（0035 的检验机一次只问点名的一个）。开着、不在名单上的就是不通过；名单上没有开的不管（要它开着，另写 `{tcp, expect: open}`）。机器在网上一声都没应过（连“这个地址是谁”都没人答）时，端口的沉默说明不了什么，是 `inconclusive`；应过、只是把端口的询问丢掉不理的，算没有开。记录里写开着的、关着的个数、没有回音的个数。只有 `backend: peer`；`emulated` 与工位自己在方法阶段拒绝。不需要检验机。

### 怎样知道我们写得对

20. **与现成的软件对照**：在同一块 Debian、Ubuntu 盘上，把我们每一行的结果与它对应的上游规则（`upstream`）在 OpenSCAP 里的结果逐行比，一致多少、不一致的逐条写明谁对，公布在设计文档里。只在能跑 OpenSCAP 的发行版上比得了；全新的系统靠考核（第 11 条）。
21. **跟上游**：一个脚本比较上游的两个版本，列出与发行版无关的规则里新增、删掉、改了取值的，标出我们的表里有没有。它只列，改不改由人定。

## 4. 证明不了什么（写进记录、报告与 README）

- 看的是盘，不是运行着的系统：开机后才由程序写出来的文件、正在听的端口、运行中改掉的设置不在里面。端口要与 `assert probe` 一起用。
- “没有问题”只对列出的规则成立，不等于系统安全，也不等于符合某个标准；参考编号只说明有关。
- 恶意构造的文件系统可能攻破读盘机的内核并伪造结果；它碰不到别的东西，但这一次的结果就不可信。

## 5. 分工

| 份 | 内容 | 文件 |
| --- | --- | --- |
| A 规则 | 在限定的根里读文件；规则与要求表；考核；草稿 | `crates/sysemble-audit` |
| B 读盘机 | 镜像、初始程序、挂盘、`sysemble-guest disk read`、附加的 OpenSCAP | `engine/vm/reader`，`crates/sysemble-guest/src/disk` |
| C 运行时 | 接口、任务、检验步骤、证据、报告、命令行 | `crates/sysemble-{api,runtime,cli,verify}` |
| D 端口 | 第 19 条；例子 `checks/examples/new-system`；真机检查 R870–R879 | `crates/sysemble-{api,runtime}`，`tools/e2e` |
| 主 | 本契约、设计 0038、README、第 20、21 条、合并 | |

三份之间只经 `sysemble_audit::{system,job,report,catalogue}` 的类型与下面这几个函数说话：

```rust
// A 提供，B 调用（crates/sysemble-audit/src/lib.rs 里 re-export）
pub struct Look<'a> {
    pub root: &'a Path,                        // 挂好的根；读的时候不跟着链接走出去
    pub system: Option<&'a SystemDeclaration>,
    pub partitions: &'a [report::Partition],   // 给 fstab 那条规则
    pub partition_ids: &'a [PartitionId],      // 各分区的 UUID、PARTUUID、LABEL、PARTLABEL
    pub beside: &'a [Beside],                  // 系统从来不挂的分区上，启动菜单与内核
}
pub fn look(look: &Look) -> Seen;              // Seen { system: report::System, files, directories, bytes, rules: Vec<RuleResult>, limits }
pub fn examine<C: AsRef<Path>>(seen: &mut Seen, look: &Look, draw: &Draw, fresh: impl Fn() -> Result<C, String> + Sync)
    -> Result<Drawn, String>;                  // 考核：每要一次 `fresh` 得一份干净的、可写的副本
pub fn plant_for_published(look: &Look, draw: &Draw, copy: &Path)
    -> Result<Vec<&'static str>, String>;      // 给 OpenSCAP 的那一份副本埋：这些上游规则应当 fail
pub fn draft(look: &Look) -> SystemDeclaration;
pub fn requirements() -> Vec<Requirement>;     // 每张表的每一行，给 `audit --rules`、文档与第 20、21 条的脚本用
```

读盘机的答案里固定有 `report.json`；任务要草稿（`Job.draft`）时另有 `draft.json`；跑了 OpenSCAP 时有 `openscap/arf.xml.gz` 与 `openscap/results.txt`。读不出盘时答案里只有 `error.json`：`{"error": "<一句话>"}`。
