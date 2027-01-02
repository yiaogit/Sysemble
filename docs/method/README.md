# 论证账本

论证（[设计 0039](../design/0039-method.md)）和软件一起往前走，这一页记它们之间的往来：

1. **每条主张和前提都有编号和状态。** 状态是“还没检验”或“被推翻过，正在改”的，对外不说。
2. **构造每出一个结果，就记到它支持或推翻的那一条上，先记没通过的。** 测试、试验、出的错都算。证据只能支持或推翻，不能证明。真系统的前五遍，每一遍都有没通过的，当时只记了通过的（E49 到 E53 是后来补的，补的时候又写错了几样，第四次挑错才改对）；所以读结果的程序现在先把没通过的列在最前面。
3. **被推翻的必须有回应**：改软件，或者把那句话改成说得住的。改了什么、因为哪条证据，都写明。回应没有做完之前，状态是“被推翻过，正在改”。
4. **先写什么结果算失败，再看数据。** 表里“什么会推翻它”这一列在第一次试验之前就写好，之后要改，留下改动的记录。

两边互相改，容易变成自己证明自己。所以有三样东西不许省：失败的标准事先写死；[五个系统留到最后](../plan/generality-test.md)，各只看一次；论证由没有参与写作的人来挑错（[第一次](reviews/2026-12-26-first.md)、第二次的[逻辑](reviews/2026-12-26-second-logic.md)与[系统、标准](reviews/2026-12-26-second-systems.md)、[第三次](reviews/2026-12-26-third.md)、[第四次](reviews/2026-12-26-fourth.md)）。第六稿是对着[别人的五十三份研究](reviews/2027-01-02-sources.md)和两份新记录改的，还没有人挑过错。表里的 S 加数字，是那份记录里的编号。

**这几页里说的“挑错的人”“通读的人”“核对的人”，到现在为止都是 AI agent，不是真人。** 每一个都另开一个新的会话，只拿到任务书和材料，看不到别人的结论。可是他们和写规则的是同一种模型：写的一方想不到的，他们也可能一样想不到。别人量过，同类的模型两个都答错时，错成一样的有四成到六成（S37），所以这样的核对不算“换了一个人”（前提 P8）。不靠模型判断的有三样：别人独立写的检查软件（OpenSCAP）、真的启动起来的系统、考核。真人的核对还没有做过。

下面的表由 [`ledger.yaml`](ledger.yaml) 生成。`python3 tools/method/ledger.py check` 检查它：引用的文件和测试要真的存在，被推翻的条目要有回应，没有试验或测试支持的不能写“有证据支持”。

<!-- ledger: begin -->

### 主张与前提

| 编号 | 说的是 | 现在 | 什么会推翻它 | 靠着 |
| --- | --- | --- | --- | --- |
| C1 | 报出来的每一处，盘上就是那样记着的，而且正是这条规则说的那回事；后面那句“会怎样”，十处里至少九处成立（属实）（原来写的是“报出来的每一处，盘上确实如此”，因 E11 改）（原来写的是“每一处的“会怎样”都成立”，因 E37 改）（原来写的是“没有写“正是这条规则说的那回事”：每个文件都报一处、后面跟一句不相干的真话，也算属实”，因 E59 改） | **还没检验** | 照着地点去看，有一处盘上记的不是那样，或者不是这条规则说的那回事；或者一个系统上，“会怎样”不成立的超过一成 | P1、P2、P3、P12 |
| C2 | 说“通过”的规则，在这块盘的副本上至少考过一处，埋的每一处都认了出来；埋了几处、是哪几种样子，写在报告里；随机埋的 59 处全部认出时，有 95% 的把握这样说：同一种埋法再埋一处，它没认出来的可能性不超过 5%（看得见）（原来写的是“说“通过”的规则，在这块盘上被证明看得见这一类错误”，因 E8 改）（原来写的是“没有考过的“通过”也算”，因 E27 改）（原来写的是“5% 写成了事实，没有写“有 95% 的把握””，因 E72 改） | **被推翻过，正在改** | 有一条规则说了“通过”，却没有考过，或者没有全认出来；或者规则不改，另报二十个数再考二十遍，一条说“通过”的规则在新抽的 1180 处里漏掉 73 处或更多（漏掉一处，就说明有一格没有想到，要记下来改） | P1、P3、P5、P6、P7、P8、P10、P11 |
| C6 | 目标：适用的规则，十条里至少九条给得出“通过”或“不通过”，而且考核全过；说“不适用”的，写明在哪里找过（答得出）（原来写的是“没有写这是目标，读起来像已经做到；第一次看的八个系统里只有两个到了九成”，因 E101 改） | **被推翻过，正在改** | 有一个系统不到九成；或者有一句“不适用”说错了 | — |
| C3 | 除了写明的四条，规则不看系统叫什么、用哪种软件包；系统扩展照系统的名字盖上去，跟真的系统一样（通用）（原来写的是“换一个发行版，同一条规则说的还是同一件事”，因 E19 改）（原来写的是“没有写系统扩展这个例外”，因 E54 改） | **被推翻过，正在改** | 改掉系统的名字、删掉软件包数据库，这四条以外有一条的回答变了；原来就落在被删文件里的发现、照名字盖的系统扩展不算 | — |
| C4 | 同一块盘、同一份说明书、叫它做同样的事、同一份读盘机镜像，得到同一份报告（可重算）。不说明读盘机本身写得对 | **有证据支持** | 同一块盘再算一次，两次都算得完，除了用时有任何不同 | P1 |
| C7 | 没看过代码的人，只看我们每条规则的那句话，照世上真出过的事，在五个没见过的系统上放错误；在答得出来的规则里，放过的不到一成（别人放的也认得）。清单本身全不全，这一条不说（原来写的是“叫“管得到”，说是防“清单里只有一条”的程序；可是放错误的人照着我们的规则放，那种程序也能满足”，因 E68 改）（原来写的是“没有答案的规则也抽来放错误，抽到就算放过；它已经算在“答得出”里，是同一件事罚两次”，因 E105 改） | **还没检验** | 五个系统上一共放 61 处，每处一份副本，放过 11 处或更多（真是一成时，这样的机会不到二十分之一）。3 到 10 处，两头都说不了。没有答案的规则不抽来放；抽到的那条规则报出来，或者改口说没有答案，才算没放过 | — |
| C8 | 造系统的人自己写的话，改不了结论：他自己接受的毛病、自己放松的条件，没有别人确认过，就不算“通过”；题是谁出的、什么时候定的、哪几条要求没有问到，写在结论旁边（不被带偏） | **被推翻过，正在改** | 一块有毛病的盘，只改造的人自己写的那几份文件，没有别人确认，结论就从“不通过”变成“通过” | P4、P13 |
| C5 | 有了它，造出来的系统里严重的问题少（有用） | **还没检验** | 用它的那组与不用的那组相比，严重的问题少三分之一，已经在 95% 的范围以外；或者用它的那组更常做不到题目要的事。范围太宽、两头都说不了，不算通过。问题不用我们的规则来数 | — |
| P1 | 读盘机对任何输入都按规矩办；坏掉、读不出的地方不当作没有 | **被推翻过，正在改** | 一块盘让它停下、答错，或在它里面运行了盘上的东西 | — |
| P2 | 交上来的盘就是要发布的盘 | **还没检验** | 发布物的 SHA-256 与证据里的不同 | — |
| P3 | 读出来的树，就是系统起来后看到的：开机时会挂上、盖上、照清单改掉的都算进去；做不到时规则回答“没有答案”（原来写的是“一块盘就是一棵文件树”，因 E14 改） | **被推翻过，正在改** | 一处缺陷在系统起来后看得到，而规则对这块盘说“通过”；或者起来以后在跑的程序，报告没有提，也没有说不知道 | — |
| P12 | 看的那个系统，就是会启动的那个 | **还没检验** | 盘上的启动菜单写着从别的分区或子卷起，或者盘上的第一个程序自己换到别的分区去，而报告没有照它看，也没有说 | — |
| P4 | 说明书有人认真读过；写它的和放东西的不是同一双手 | **被推翻过，正在改** | 说明书与草稿一字不差；后门写在说明书里而没有人问起 | — |
| P13 | 题不是由被检验的一方单独出的，也没有全给他看过 | **被推翻过，正在改** | 检验、接受和放松都是造的人自己定的，而结论照样只写“通过”；或者造的人看得到全部的题 | — |
| P11 | 规则在抽签之前就写定了 | **还没检验** | 照着考核里没认出的地方改过规则，再考的还是原来那几处 | — |
| P5 | 格子盖全；规则放不放过一处缺陷，只看它在哪一格，不看副本里另外埋了什么（原来写的是“同一格里的缺陷，规则要么都放过，要么都不放过；缺陷之间互不遮挡”，因 E26 改） | **还没检验** | 一处格子里没有的缺陷被放过；单独埋与一起埋结果不同 | — |
| P10 | 考核自己是灵的：瞎掉的规则考不过 | **有证据支持** | 把规则故意弄坏一环，考核还说全部认出 | — |
| P6 | 埋的东西在这个系统上真是缺陷 | **还没检验** | 规则“认出”了一处，而这个系统根本不读那个文件 | — |
| P7 | 副本读起来和原盘一样 | **还没检验** | 真的写在盘上的缺陷没有报，埋在副本里的同一种却报了 | — |
| P8 | 出题的人和答题的人共同的盲点，已经拿来历不同的东西去找过：真出过的事、别人写的检查软件、真的启动起来的系统、真人。同一种 agent 另开一个会话，不算（原来写的是“出题的人和答题的人没有共同的盲点”，因 E3 改）（原来写的是“没有参与写作的 agent 也算来历不同的一方”，因 E110 改） | **被推翻过，正在改** | 考核全过，而这几样里有一样说出我们漏掉、也没有写明看不见的缺陷；或者有一样一次也没有用过 | — |
| P14 | 拿来比的软件得到了它自己要的条件；同一块盘看几遍，它说的一样 | **有证据支持** | 给它补上它要的东西以后，它多认出一处；或者同一块盘看两遍，说的不一样 | — |
| P9 | 每一行要求都写明它挡的是哪件具体的事 | **还没检验** | 有一行说不出来 | — |

### 构造给出的证据

| 编号 | 日期 | 哪一种 | 看到了什么 | 对哪一条说了什么 | 因此改了 |
| --- | --- | --- | --- | --- | --- |
| E1 | 2026-12-26 | 实测 | 一个自己拼的小系统，埋了六处问题，用现成的软件去试；离线时，现成的“没有谁都能改的文件”没有找到任何分区，一个文件也没看，却说通过 | 推翻 C2 | D1 |
| E2 | 2026-12-26 | 论证 | 只埋一处并被认出，漏掉一处的可能性仍然可以高达 95%；59 处全部认出才不超过 5% | 推翻 C2 | D2 |
| E3 | 2026-12-26 | 论证 | 埋缺陷的和写规则的是同一方，例如都只知道 /etc/passwd：账户来自别处时，考核全过，规则照样漏 | 推翻 P8 | D3、D7 |
| E4 | 2026-12-26 | 论证 | 报告只由盘、说明书、叫它做什么与读盘机的镜像决定，前提是里面没有时钟、随机数和不定的次序 | 没有定论 C4 | D4 |
| E5 | 2026-12-26 | 试验 | 在 Ubuntu 24.04 的根和例子里粗心造的那个系统上，同一块盘看十遍，报告除用时外逐字相同；改掉系统的名字与主机名、删掉包数据库，查包数据库的四条以外，规则的回答一字不变（同一天更正：那时看的不带考核，也不经过读盘机） | 支持 C3、支持 C4 | — |
| E6 | 2026-12-26 | 试验 | 例子里粗心造的那个系统有八处错误，每一处都由对应的规则报出来；认真造的那个只报出一处，说明书写明了接受它的理由。埋错误的人和写规则的人是一边的，这只说明规则在这个系统上看得见 | 支持 C1、支持 C2 | — |
| E7 | 2026-12-26 | 挑错 | 访问控制列表让 1000 号账户写得了 /etc/shadow，权限位上看不出来，规则说通过（反例 4） | 推翻 C2、推翻 P5 | D8 |
| E8 | 2026-12-26 | 挑错 | 70 KB 的文件里的私钥、1.1 MB 的开机脚本里的 telnetd：碰到上限就不看，不说；随机埋 59 处全部认出（反例 1、8） | 推翻 C2、推翻 P5 | D9 |
| E9 | 2026-12-26 | 挑错 | 规则的标题说“没有经网络给出外壳的”，它算的是 26 个程序名；换个名字就看不见（反例 9） | 推翻 C2 | D10 |
| E10 | 2026-12-26 | 挑错 | 往软件包数据库里添一行，后门就“有了来历”；给登记过的程序加上提权的标记，也说通过（反例 2、3） | 推翻 C2 | D11 |
| E11 | 2026-12-26 | 挑错 | 带提权标记的脚本、只在别处有效的文件能力，报成“以 root 运行”，内核并不这样做；nosuid 的分区上也一样（反例 5、6、7） | 推翻 C1 | D12 |
| E12 | 2026-12-26 | 挑错 | 只有三个程序的系统，一次埋 59 个别的处理器的程序，一个也没认出；只埋一个就认得出（反例 10） | 推翻 P5 | D13 |
| E13 | 2026-12-26 | 挑错 | 32 位与 64 位的程序一样多时，同一块盘看 40 遍，24 遍一种结果，16 遍另一种（反例 12） | 推翻 C4 | D4、D14 |
| E14 | 2026-12-26 | 挑错 | 没有正常卸载的 ext4，最后的改动只在日志里；不补完日志去看，规则对一棵谁也不会去跑的树说通过（反例 16） | 推翻 P3 | D15 |
| E15 | 2026-12-26 | 挑错 | 一棵空的文件树，五条规则说通过（反例 13）；AllowUsers * 算“写明了谁能登录”（反例 14） | 推翻 C2 | D1、D16 |
| E16 | 2026-12-26 | 挑错 | 往这个系统不读的文件里埋一处，也算认出（反例 15） | 推翻 P6 | D17 |
| E17 | 2026-12-26 | 挑错 | 账户还来自没有读的地方，规则照样说通过，只在别处写了一句（反例 17） | 推翻 C2 | D3 |
| E18 | 2026-12-26 | 挑错 | 两处没有来历的文件并成一条，两个文件名都没有了（反例 19） | 推翻 C1 | D18 |
| E19 | 2026-12-26 | 挑错 | 改名检查时五条规则的回答变了：四条查包数据库，一条的发现就在被删的目录里（反例 11） | 推翻 C3 | D5 |
| E20 | 2026-12-26 | 论证 | “错一处就再加到 46 处”只有九成的把握；五个系统都做到，也只能说再挑一个做不到的可能性不超过 45% | 没有定论 C1、没有定论 C2 | D6 |
| E21 | 2026-12-26 | 挑错 | 考核的位置取自规则自己走目录的程序和自己的筛选；把规则弄瞎，看不见 /usr 和 /etc，65 处仍认出 65 处。六种故意弄坏，只抓得住三种 | 推翻 C2、推翻 P10 | D19、D36 |
| E22 | 2026-12-26 | 挑错 | ARM 系统里混进三个别的处理器的程序，规则一个没报；一起埋 65 处全认出，单独埋一处认不出 | 推翻 C2、推翻 P5 | D13 |
| E23 | 2026-12-26 | 挑错 | 同一块盘每次都抽到同样的 59 处；照考砸的改了再考，直到全过，最后那句“不超过 5%”在好几种情形里几乎总是错的（模拟） | 推翻 P11 | D20 |
| E24 | 2026-12-26 | 挑错 | 盘上有 SSH 服务，规则说“不适用，盘上没有 SSH 服务”；那时的用词不算漏报，在试验里还会把分母变小 | 推翻 C6 | D21、D22、D40 |
| E25 | 2026-12-26 | 试验 | 带着考核，两个处理器看十遍、一个处理器看三遍，除用时外逐字相同；真的读盘机上，处理器 1、2、4 个，内存从 1536 到 200 MiB，报告逐字相同 | 支持 C4 | — |
| E26 | 2026-12-26 | 挑错 | 定理 5 照字面有三处缺口：“不适用”两头都不算；没有写条件对哪些盘成立；“两样对不上”的缺陷要看旁边还有什么。逐一枚举 995,328 种规则，照字面满足条件的里有 846 种考过了照样放过缺陷；换成新的写法是 0 种 | 推翻 P5 | D21 |
| E27 | 2026-12-26 | 挑错 | 严重的规则说“通过”而没有考过，整步照样通过；代码的测试还把它写死了 | 推翻 C2 | D23 |
| E28 | 2026-12-26 | 挑错 | 报告只写前 50 处；在一个 Ubuntu 的根上 197 处里有 56 处永远抽不到，也没有人看得见；考核比的是内存里的结果，丢掉不写的它发现不了 | 推翻 C2、没有定论 C1 | D24 |
| E29 | 2026-12-26 | 挑错 | 挂载表里一行绑定挂载、一行叠加，或者一个挂载单元，把 /etc 盖住：规则全说“通过”，一句也没有提；真的启动以后 root 没有口令，还多一个编号 0 的账户 | 推翻 P3 | D25 |
| E30 | 2026-12-26 | 挑错 | tmpfiles.d 开机时把 /etc/shadow 改成谁都能读写、给程序加上提权的标记；云镜像第一次开机才造账户；系统扩展盖住 /etc。都写在盘上，规则都说“通过” | 推翻 P3 | D26 |
| E31 | 2026-12-26 | 挑错 | 启动菜单写着从另一个子卷、另一个分区起，读盘机看的是头一个，子卷那一处连说也没有说 | 推翻 P12 | D27 |
| E32 | 2026-12-26 | 挑错 | 压缩的只读盘后面跟着第二个文件系统（路由器系统平常的布局）、文件里装着的文件系统、交换分区、被别的分区盖住的文件：都没有看，也没有说 | 推翻 P3 | D28 |
| E33 | 2026-12-26 | 挑错 | 让同一个程序开机时跑的 24 种写法，规则只看得见 7 种，另外 17 种说“通过”；真的启动了其中 9 种，9 种都以 root 跑了 | 推翻 C2 | D29 |
| E34 | 2026-12-26 | 挑错 | 启动菜单写着关掉内核的几种防护，内核那张表照样说它们开着 | 推翻 C1 | D30 |
| E35 | 2026-12-26 | 挑错 | 坏掉的 ext4 上 /etc/shadow 读不出来，被当成没有这个文件，三条账户规则说“通过” | 推翻 P1 | D31 |
| E36 | 2026-12-26 | 挑错 | 软件包带来的私钥不报，理由是“到处都一样”；到处都一样正是最坏的一种，往任何一个包的清单里添一行也能藏住一把 | 推翻 C2 | D32 |
| E37 | 2026-12-26 | 挑错 | 别人进不去的目录里的提权程序，报成“谁启动它，它就以 root 运行” | 推翻 C1 | D33 |
| E38 | 2026-12-26 | 挑错 | 标准的 51 项又归错了几项：一项要对照公开的漏洞名单，不是只读文档；一项的意思写反了；几行 SSH 的要求挂在不相干的项目上；没有写不是每个系统都要做到 51 项 | 没有定论 P9 | D34 |
| E39 | 2026-12-26 | 挑错 | 读试验结果的程序，把四份编出来的坏结果都算成“做到”；试验从不往盘上放真的错误，“做到”也不说明什么 | 推翻 C6、推翻 P8 | D22、D37 |
| E40 | 2026-12-26 | 试验 | 可以边看边改的五个系统（Debian 13、Ubuntu 26.04、Fedora 45、Alpine 3.25、OpenWrt 25.12）都在真的 Mac 上看过一遍：每个 1 到 4 秒，考核全部认出，看十遍相同。Fedora 上 23 条适用的规则只有 20 条看得见（87%），因为读不了 rpm 的数据库、认不出内核的版本（没有写全，见 E49） | 支持 C4、推翻 C6 | D35 |
| E41 | 2026-12-26 | 试验 | 同样五个真系统，换上新的考核：每条规则一份自己的副本，另有几处单独埋。一共埋 972 到 1069 处，一起埋的、单独埋的全部认出；考核用 2 到 23 秒（最大的一个 96727 个文件）。Fedora 能读 rpm 的数据库以后，25 条里 23 条看得见。这说明单独埋与一起埋结果相同；格子盖没盖全，要等外人放的错误（没有写全，见 E51） | 支持 C2、支持 P5、支持 C6 | — |
| E42 | 2026-12-26 | 测试 | 把规则故意弄坏，每一环各坏一次（目录没有列全、位置的名单丢了一处、权限读错、判断反了、找错设置文件、报告里丢掉一处），考核每一次都抓住 | 支持 P10 | — |
| E43 | 2026-12-26 | 实测 | 考核自己列目录以后，在真的根上抓出一条规则的错：`/usr/share/doc` 里别人敲过的命令记录，规则按目录的名字跳过了，一声不响 | 推翻 C2、支持 P10 | D41 |
| E44 | 2026-12-26 | 实测 | 在 Debian、Ubuntu、Fedora 上都误报：cloud-init 的四个单元用 `nc -U` 连自己的一个套接字文件，规则说“把外壳接到了网络上” | 推翻 C1 | D42 |
| E45 | 2026-12-26 | 测试 | 真的 ext4 上弄坏一个目录的名单、一个文件的记录，用到它们的规则都回答“没有答案”，写明是哪一处 | 支持 P1 | — |
| E46 | 2026-12-26 | 试验 | 五个真系统（Debian 13、Ubuntu 26.04、Fedora 45、Alpine 3.25、OpenWrt 25.12）各用自己的盘真的启动一次，从里面看，与盘上读出来的逐样对照：内核被告诉的话、账户、组、哪些账户有口令、提权程序，五个都相同；第一个程序和分区挂在哪里，四个相同，OpenWrt 的 `/sbin/init` 起来以后换成 `/sbin/procd`，根是两层叠起来的，对照的程序第一次没有认出来；四个有 OpenSSH 的，服务自己报的设置与规则说过的每一行都对得上；同一套规则在里面再跑一遍，多出来的是开机后才造的东西（钥匙、种子、OpenWrt 第一次启动写的设置）和我们带进去的程序，OpenWrt 上还有几条因为内核在另一个分区、里面看不到而不同。systemd 起过的 134 个服务里有 13 个没有写在我们列的“会自己启动的”里；另有两个程序没有列出来（OpenWrt 的 ubusd，Alpine 的 dhcpcd）。同一天更正：13 个里 12 个是 systemd 自己的生成器起的，`systemd-zram-setup@zram0` 是另一个项目的 zram-generator 起的；Fedora 的 `/` 从外面读是 0755，起来以后是 0555；做这次对照的程序会把真的不一样归成没事（E56），这一条要重做 | 支持 P3、支持 P12 | — |
| E47 | 2026-12-26 | 试验 | 同一次对照抓出规则的一处错：盘上没有哪个文件设过 `kernel.yama.ptrace_scope`，规则说“内核自己取 1”，算成立；Debian 起来以后是 0，因为 Debian 改过这个默认值。考核认不出这种错，考的人和被考的人用的是同一句话 | 推翻 C2、推翻 P8 | D43 |
| E48 | 2026-12-26 | 试验 | 同样五个真系统，规则 29 条：各连着考核看十遍，报告与全部发现除用时外逐字相同；改掉系统的名字与主机名、删掉软件包数据库再看，除了写明会查它的四条，25 条的回答不变（同一天更正：看十遍的是例子程序，在挂好的根上；读盘机每个系统看了两遍。没有写全，见 E53） | 支持 C3、支持 C4 | — |
| E49 | 2026-12-26 | 试验 | 五个真系统第一遍（E40）没有写的：Fedora 的改名检查没通过，三条管账户的规则从“不适用”变成“没有答案”。那一遍挂上的是 btrfs 的最上层，看的不是 Fedora 的系统，连 `/etc/passwd` 都没有；这是检查自己的错。另有一条规则（`privileged-programs-accounted-for`）一处也没有考过就说“通过”。同一天更正过：原来写成一条规则，原因写成 rpm 的数据库 | 没有定论 C3、推翻 C2 | D27、D49 |
| E50 | 2026-12-26 | 试验 | 第二遍，25 条规则：改名检查只有 OpenWrt 通过，Debian、Ubuntu、Fedora、Alpine 都没通过。Debian、Ubuntu 是因为 `no-remote-shell-at-boot` 也问软件包数据库；Fedora 变的是 `kernel-settings`，Alpine 变的是管内核的两条，那一遍没有查原因。Fedora 只有 21 条看得见（84%），OpenWrt 23 条里 19 条（83%）；Fedora 又有一条没有考过就说“通过”。同一天更正过：原来把三个写成同一个原因 | 推翻 C3、推翻 C6 | D35、D42、D48 |
| E51 | 2026-12-26 | 试验 | 第三遍（E41）没有写的：改名检查 Debian、Ubuntu、Fedora 没通过；OpenWrt 23 条里 19 条看得见（83%）：四条没有答案，因为读启动脚本时把 `./` 当成了一个文件，考核那四条倒是全部认出。第二遍的 OpenWrt 也是这样。同一天更正过：原来把原因写成考核不认得它的第一个程序 | 推翻 C3、推翻 C6 | D42、D48 |
| E52 | 2026-12-26 | 试验 | 第四遍，28 条规则：Fedora 25 条看得见（89.3%）；OpenWrt 的 `no-remote-shell-at-boot` 没有考过就说“通过”。Alpine 埋的 1094 处漏 1 处，改名检查没通过，都是检查自己的错（E63） | 推翻 C6 | D48 |
| E53 | 2026-12-26 | 试验 | 第五遍（E48）没有写的，29 条规则：Fedora、Alpine 各 26 条看得见（89.7%），不到九成，总表里却印成“90 %”。OpenWrt 的 `no-remote-shell-at-boot` 说“通过”，而一处也没有考过。埋的有 4 处没有认出：Alpine 的 1108 处里 3 处，OpenWrt 的 1072 处里 1 处 | 推翻 C2、推翻 C6 | D44、D48、D49 |
| E54 | 2026-12-26 | 挑错 | 第五条规则也查软件包数据库：内核的名字里没有版本时，`kernel-has-its-modules` 去问它和模块是不是同一个包带来的。删掉数据库，“通过”变成“没有答案”。另有一处看系统的名字：系统扩展照名字盖 | 推翻 C3 | D45 |
| E55 | 2026-12-26 | 挑错 | 四块盘，管账户的规则都说“通过”，真的启动以后 root 没有口令，还多一个编号 0 的账户：内核的话里写着 `systemd.mount-extra=`，把另一个目录盖在 `/etc` 上；开机脚本用内存盘盖住 `/etc`；开机脚本 `passwd -d root`、往账户文件里添行；第一个程序挂上另一个分区，换到那里去启动 | 推翻 P3、推翻 P12 | D46 |
| E56 | 2026-12-26 | 挑错 | 启动对照的程序把真的不一样归成没事：`/etc` 谁都能改、`sudo` 换了主人，因为报告别处提过这两个名字，就算“写明过”；另一个目录盖住 `/etc`、多出两个后门脚本，算“相同”；第 50 处以后的问题不比；开机改坏的权限和账户，算“开机后才造的”，没有人会去看 | 没有定论 P3 | D47 |
| E57 | 2026-12-26 | 挑错 | Debian 的报告里四句“会怎样”不成立：`System.map` 只有 83 字节，写着真的在别的包里；`rds`、`dccp` 不会自己载入，Debian 去掉了这一条；`kptr_restrict` 是 0 时印出来的地址是打散过的；`PermitRootLogin` 那一句说猜中口令就行，而同一份设置不收口令 | 推翻 C1 | D50 |
| E58 | 2026-12-26 | 挑错 | 考核只认得四种第一个程序，规则认得十种：别的几种上最重的那条规则没有考过就说“通过”。`system-files-owned-by-root` 的标题是两句话，后一句没有考过，也没有写明。盘上有 `/opt/ssh/sbin/sshd`，规则说“盘上没有 SSH 服务” | 推翻 C2、推翻 C6 | D49、D51 |
| E59 | 2026-12-26 | 挑错 | 一个没有用处的程序也能让前五条主张全部成立：清单里只有一条“没有文件叫某某”；或者每个文件都报一处，后面跟一句不相干的真话 | 推翻 C1、没有定论 C2 | D52 |
| E60 | 2026-12-26 | 挑错 | 考核自己写的八份“该在哪里找”，有五份和规则那边一样，一处不多，一处不少：规则漏看的地方，考核也不去。开机由 root 启动的程序放在 `/usr/share` 下面，是给别的处理器的，规则说“通过”，考核全部认出 | 推翻 P8、推翻 C2 | D53 |
| E61 | 2026-12-26 | 挑错 | 读试验结果的程序还有七种坏结果算成“做到”，例如五个系统缺三个、起来以后有 29 处不一样、外人放的 13 处全放过；放错误的程序把一个系统的十几处放在同一份副本里，一处被认出，两处都算；混进去的假问题看名字就知道是假的 | 推翻 P8、没有定论 C6 | D47、D54 |
| E62 | 2026-12-26 | 挑错 | 账本只记了通过的那几遍，没有记没通过的；记录里说替换文字“不照搬”，其实四分之三一字不差；对论证不利的几条没有写进记录 | 没有定论 C3、没有定论 C6 | D55 |
| E63 | 2026-12-26 | 试验 | 考核把“谁都能读”的文件放进 Alpine 的 `/boot`，那是改不了权限的 vfat 分区，放下去就不是缺陷，规则没有报，被算成漏掉；改名检查把 `/etc/issue` 整个删掉，而有一条规则正要看它 | 推翻 P6 | D44 |
| E64 | 2026-12-26 | 试验 | 第六遍，八个系统，没做好的先写：Flatcar 的 `/usr` 单独在一个分区，根几乎是空的，`/etc` 到第一次启动才造；读盘机把装着 `/usr` 的分区当成了根。报出的 1244 处里 1232 处“程序起不来”全不成立；适用的 21 条规则只有 10 条看得见，另有四条说“不适用”而没有认出给它们埋的，53 处只认出 2 处；`library-paths-safe` 没有全认出来还说“通过” | 推翻 P12、推翻 C1、推翻 C2、推翻 C6 | D49、D56 |
| E65 | 2026-12-26 | 试验 | 第六遍：Raspberry Pi OS 上 29 条里 3 条没有答案（89.7%）。一是不知道起的是两个内核里的哪一个，就说内核自带的那句话会不会被用上不知道，其实两个都不会用；二是第一次启动时的脚本会写八个启动文件，写进去的没有读 | 推翻 C6 | D57 |
| E66 | 2026-12-26 | 试验 | 第六遍：真的启动以后有 6 样和外面看的不一样（原来写 3 样，漏了 Alpine、Debian、Fedora 各一样：没有人设 `kernel.kptr_restrict`，规则当成缺陷，而新的内核不设也不把地址给人看）。Rocky 的内核自己把 `net.core.bpf_jit_harden` 放在 1，规则说是 0；OpenWrt 的第一个程序后来换成 `procd`，控制台上跑着 `askfirst`，报告没有说。Raspberry Pi OS 没有启动起来，它的内核没有模拟器那种盘的驱动 | 推翻 P3、推翻 C1 | D58 |
| E67 | 2026-12-26 | 试验 | 第六遍：除了 Flatcar，七个系统各另报二十个数再考，一共另埋 170,279 处，没有一条规则报出漏掉的（没有考成的，当时的程序不会列出来）；六个系统真的启动，从里面看，1269 样与外面看的一样，79 样不一样：对不上的 6 样（E66），开机后才造的 46 样还没有人逐条看，我们带进去的 19 样，又显示一遍的 5 样，写明过的 3 样。同一天更正过：原来写“1291 样，1288 样一样”，没有写去掉的那些；二十遍和看十遍的是例子程序，不是读盘机 | 支持 C2、支持 P5、支持 P3 | — |
| E68 | 2026-12-26 | 挑错 | “管得到”挡不住它要挡的程序：放错误的人是从我们自己的规则里抽一条去放的，清单里只有一条“没有文件叫某某”的程序，61 处全看见，六条主张全满足。“放过 3 处就推翻”也算错了方向：真的放过率是 5% 时，那句话是真的，而放过 3 处或更多的机会有 59% | 没有定论 C7 | D59、D60 |
| E69 | 2026-12-26 | 挑错 | 开机的脚本改了账户或盖住 `/etc`，管账户的规则照样“通过”，考核全部认出，一句相干的话也没有；真的启动以后 root 没有口令，多一个编号 0 的账户。写法都很平常：`cd /etc` 以后写相对路径、单元里的 `WorkingDirectory=`、`StandardOutput=append:/etc/passwd`、`for` 循环、带参数的函数、`mv /etc`、`find … -exec` | 推翻 P3、推翻 C2 | D61 |
| E70 | 2026-12-26 | 挑错 | 第一个程序是自己写的（十行 C，把另一个目录盖在 `/etc` 上），账户规则照样“通过”，论证却说这时只能写“没考过” | 推翻 P3、推翻 P6 | D62 |
| E71 | 2026-12-26 | 挑错 | 新加的“跟着开机脚本改账户”带来误报：`case` 里不会走的那一支、文件不在时不会走的那一支、改的是 `$T/etc/shadow` 那样的副本，都报成最重的一级“从此就是这样”。四块盘真的启动过，root 一直锁着 | 推翻 C1 | D63 |
| E72 | 2026-12-26 | 挑错 | 前六遍的记录又少写了坏的：补记的三条原因都不对，三次没有考过的“通过”没有记，第六遍里外不一样的是 6 样而不是 3 样；论证里“数过五个”“开头”“十个系统”几句和事实对不上，5% 前面少了“95% 的把握” | 没有定论 C2、没有定论 C3、没有定论 C6、没有定论 P3 | D64 |
| E73 | 2026-12-26 | 挑错 | 读结果的程序还有几种坏结果算成“做到”：核对的 76 处全是“故意如此”，要看的单子不在，里外一样也没有比。启动对照里，认得的程序下面跑着 `telnetd` 也算“相同”。别的规则碰巧点到同一个文件，外人的错误就算看见；根在 btrfs 的默认子卷里时，外人的错误放到了系统看不见的地方；`/home` 是另一个分区时放不进去 | 推翻 P8、没有定论 C6 | D65 |
| E74 | 2026-12-26 | 挑错 | 考核没能开始（盘上有一百万个名字），17 条“通过”照样印出来，只有一句“没有考”；一起埋的那份副本整个没做成、单独的几处都认出时，也算全部认出，附注不说 | 推翻 C2 | D66 |
| E75 | 2026-12-26 | 挑错 | 几处没有看、也没有说：盘上有 `tinysshd`，规则说“盘上没有 SSH 服务”；开机脚本用 `kexec -e` 换一个内核和根；Ubuntu 的 `/etc/overlayroot.conf` 和内核的话里那个词一样，会把根换成内存里的一层；初始内存盘里做的事 | 推翻 C6、推翻 P12、推翻 P3 | D67、D68 |
| E76 | 2026-12-26 | 试验 | 同一块盘上与 OpenSCAP 1.4.6、SCAP Security Guide 0.1.83 逐行对照：Debian 13、Fedora 45、Ubuntu 24.04，两边都有答案的 170 行里 109 行一样。不一样的 61 行逐条看过，没有查出我们说错的。Ubuntu 上我们有 7 行不该没有答案，一处出处写反了，都改了。答案一样只说明两边想的一样 | 支持 P8、支持 C1、推翻 C6 | D69 |
| E77 | 2026-12-26 | 试验 | 第七遍，先记没做到的。OpenWrt 28 条里只有 22 条看得见（78.6%）：开机脚本里有一支只在升级以后才走，往账户文件里添几行，五条账户规则因此没有答案；内核怎样配置，盘上没有。Fedora 一条没有答案：`/boot` 里有一千六百份板子的说明，找内核找到一半就到了上限。Alpine 的 SSH 规则 19 处只认出 1 处（原因当时写错了，见 E78）；Rocky 的 `/etc/rc.local` 每次都没认出，是考核自己的错：话写进了一个没有标成会启动的脚本。Rocky 改名以后，考核把一个“通过”降了级，对照的程序当成回答变了。Flatcar 照实说读不了。其余：Debian、Ubuntu、Raspberry Pi OS 都是 29 条里 29 条；六个系统里外 1281 样一样，没有对不上的；开机后才造的每个系统 3 到 12 样，还没有人逐条看；另考五遍，47,231 处里除了上面那两条，没有漏掉的 | 推翻 C6、推翻 P6、支持 P3 | D61、D63、D70、D71 |
| E78 | 2026-12-26 | 实测 | 第八遍，Alpine 的 SSH 规则又是 18 处一处没认出。第七遍时我们把它写成考核自己的错，没有再去查；这回查清，是规则真的瞎了，考核没有错。Alpine 的启动脚本先叫服务把设置印出来（`sshd -f "$cfgfile" -G`），当时读脚本的程序不知道 `$cfgfile` 是什么，规则就去找一个叫这个名字的文件，没找到，当作没有设置文件，照程序自己的默认值判：设置里真写着“允许空口令”，它也说没有 | 推翻 P1、支持 P10 | D72 |
| E79 | 2026-12-26 | 试验 | 第八遍，先记没做到的。五个系统不到九成：Ubuntu 与 Raspberry Pi OS 29 条里各 23 条，Rocky 19 条，Alpine 25 条，OpenWrt 28 条里 21 条；读开机脚本的程序看不懂一句命令，就当作它可能改了账户，一两句话拖住六条规则。Rocky 上 `fstab-points-at-this-disk` 真的瞎了：两个启动项拿不准哪一个是默认的，其中一个的根是一块不存在的盘，它没有说就跳过了，还说“通过”。做另考的程序不知道盘上有哪些分区，按 UUID、卷标写的盘和启动程序说的根，第六到第八遍的另考里一处也没有埋。请外人放错误的那一步，在 OpenWrt 上没有做成（根是压紧的，在和 Mac 共用的目录里解不开），第七遍也没有，当时没看出来。表里少算了单独埋的那几处，Rocky 漏掉的一处因此看不见。其余：Debian、Fedora 29 条里 29 条；六个系统里外 1247 样一样，没有对不上的；另考五遍，46,675 处里只有 Alpine、OpenWrt 各一条没有全认出 | 推翻 C6、推翻 P1、推翻 C2、支持 P3 | D61、D73、D74、D75、D76 |
| E80 | 2026-12-26 | 试验 | 第九遍，先记没做到的。五个系统不到九成：Raspberry Pi OS 29 条里 21 条，Fedora、Rocky 各 23 条，Alpine 25 条，OpenWrt 28 条里 19 条，仍是开机脚本里看不懂的一两句拖住账户那几条规则。每个系统漏掉 5 到 10 处埋的。OpenWrt 上有一个开机后起来的进程，报告没有说。Flatcar 读不了 | 推翻 C6、推翻 C2、推翻 P3 | D76、D77 |
| E81 | 2026-12-26 | 挑错 | 没有写规则的 agent 把七个系统报出来的 121 种话逐条对着盘核对：20 种不成立，1 种说的不是那回事，36 种说得不够准。多半是盘上另有一样东西使那件事不会发生 | 推翻 C1 | D78 |
| E82 | 2026-12-26 | 试验 | 演练：两个系统在规则差不多改完时才第一次打开。Gentoo 没有做到：57 处里 34 处是故意如此（32 处是给 OpenRC 用的脚本，那块盘不用它），三句“不适用”都说错了（盘上有内核，名字不同，又是压过的），考核把 SSH 的错误设置写到了没有人读的地方。Amazon Linux 49 处里 2 处不成立、17 处故意如此，没有起来 | 推翻 C1、推翻 C6、推翻 C3、推翻 P6 | D79 |
| E83 | 2026-12-26 | 挑错 | 照演练改完以后，另一个 agent 把那 14 样毛病换名字、换目录、换写法、换系统再做一遍：97 例错 22 例，10 个根由。有三样改动只对当时那块盘成立；三处是漏报，其中两处和 SSH 能不能不用口令进来有关 | 推翻 C3、推翻 C2、支持 P8 | D80 |
| E84 | 2026-12-26 | 实测 | 改规则的那一晚没有在新树上重跑真机检查，Linux 那一侧先看到 14 项里 5 项不过：考核埋的一处在 BusyBox 上根本不是错误；规则没有读 `run-parts --list` 列给外壳的脚本；考核以为 `apt` 会自己更新 | 推翻 P6、推翻 P3 | D81 |
| E85 | 2026-12-27 | 试验 | 从来没有打开过的 Yocto 第一次看，没有做到：29 条里只有 7 条答得上来（24.1%）。开机脚本给 `/var/lib` 盖一层可写的，盖上以后看到的还是原来的东西，读法把它当成了另一个系统。SSH 设置每一处后面多了一句错的“只在……时才启动”：把 `mkdir /var/run/sshd` 当成了启动 `sshd`。它也没有起来。同一遍里，Amazon Linux 起来以后多出四个服务，报告没有说；Gentoo 上考核把脚本埋进了 Portage 给自己留底的目录 | 推翻 C6、推翻 C3、推翻 C1、推翻 P3、推翻 P6 | D82、D83、D84 |
| E86 | 2026-12-27 | 实测 | 合进另一支写好的一段时，把“内核的配置装在模块里”那一条已经改好的弄坏了，没有测试守着；把 97 例换过样子的重跑一遍才看出来。另有一个只在有真盘时才跑的测试在等一句已经改掉的话，云端红了一次 | 推翻 C3 | D85 |
| E87 | 2026-12-27 | 试验 | 从来没有打开过的 openEuler 第一次看，没有做到：29 条里 17 条答得上来（58.6%），考核埋的 1435 处认出 1293 处。脚本里的 `getopts`、当参数传下去的目录、脚本现拼的解包目录、没有谁调用的函数，各让几条规则收了口；rpm 的另一种数据库读不了；考核不知道账户名单里的 `sss` 没有谁可问 | 推翻 C6、推翻 C2、推翻 P3、推翻 P6 | D86、D87 |
| E88 | 2026-12-27 | 挑错 | 三个系统报出来的 157 处各由另开的 agent 核对，掺进去的 24 处假话都被挑出来。Gentoo 47 处没有一处错，4 处不该算毛病；Yocto 有 9 处后面多了一句错的“只在……时才启动”；openEuler 有 6 处，它自己第一次开机就照一份清单改掉了，报告没有提。后两个照事先写下的读法没有做到 | 推翻 C1、推翻 P3 | D88、D89 |
| E89 | 2026-12-27 | 实测 | 改完以后把九个系统的骨架前后各看一遍，又查出三样：Rocky 上三条规则忽然答不出来（找过的文件名超过了上限）；Alpine 的 SSH 设置后面跟着一句会让人误会的话；启动时的话说 `oops=panic`、后面的文件把它关掉，规则只听了前一句，openEuler 的考核里漏了 2 处 | 推翻 C6、推翻 C1、推翻 C2 | D90 |
| E90 | 2026-12-27 | 试验 | 最后一个从来没有打开过的 Photon OS 第一次看。数都够了：29 条里 27 条看得见（93.1%），报出来的 57 处里 1 处不成立、1 处不该算、5 处故意如此。没做到的有两样：漏的 2 处是同一种，东西经过链接的目录、名字对不上，这一种在 Amazon Linux 上见过，当时只改了钥匙那一种写法；它的启动程序在模拟器的固件里停住，没有里外对照 | 支持 C6、支持 C1、推翻 C2、推翻 P6 | D91、D95 |
| E91 | 2026-12-27 | 挑错 | 第一次请人核对报告在发现之外说的话：Photon 上 25 句里 4 句不对（把改账户说成造账户、把解释器自己读的文件说成给别的处理器的、内存盘的名字丢了一半、说错了是哪个网络设置）。openEuler 上改过说法的 12 处里 3 处仍不成立：只在后面加一句“会照清单改”不够，报出来的后果照样不会发生 | 推翻 C1、推翻 P3 | D92、D93、D94 |
| E92 | 2026-12-27 | 实测 | 把十个系统的骨架各加上一批东西，再把 `/home`、`/opt`、`/usr/local` 一类的目录换成链接，20 次比下来一次也没有不变，一共 101 条规则的答案变了；考核的名单也是这样比的，所以没有看出来。另有一个目录（字体缓存）里不管放什么都不报 | 推翻 C2、推翻 C6、推翻 P5 | D96 |
| E93 | 2026-12-27 | 试验 | 又一个从来没有打开过的 IPFire 第一次看：29 条里 25 条看得见（86.2%），没有做到；抽 76 处核对，61 处成立、13 处故意如此、2 处不成立；发现之外的 30 句话里 3 句不对，其中一句和以前见过的一种是同一个原因。照下载之前写下的读法，没有定版本 | 推翻 C6、支持 C1、推翻 P6 | D97 |
| E94 | 2026-12-27 | 挑错 | 三个没有写过这些代码的 agent 拿着以前见过的 32 种毛病，换名字、换目录、换写法去试，在十个系统的骨架上找到 45 例说错了或者一声不吭的；归起来是六个原因：没看懂的命令被悄悄放过；同一个字有两份、用了没有记号的那份；“开机会不会发生”四个地方各答各的；写死的名单；“没有”和“不知道”混在一起；压着的东西只认几种开头 | 推翻 C1、推翻 C2、推翻 P3 | D98 |
| E95 | 2026-12-27 | 实测 | 拿四个系统练习。DietPi 看了 600 秒没有看完，什么结果也没有；Devuan 看完了，一条规则也不敢说通过，因为一句给别的系统用的挂载被当成会发生 | 推翻 C6、推翻 P3 | D99 |
| E96 | 2026-12-27 | 挑错 | 两个没有写过规则的 agent 逐句核对练习的四个系统，429 句里 157 句对、60 句是故意如此、109 句含糊、69 句不对，34 句是骨架本身缺东西造成的 | 推翻 C1 | D100 |
| E97 | 2026-12-27 | 试验 | 练习的系统上另考一遍，Kali 漏 3 处：`apt` 自己的脚本用 `"$0"` 再起自己一次，后一次做的事没有看，也没有说。Devuan 和带桌面的 Raspberry Pi OS 各漏几处：指到不存在的 `/dev/sdz1`，规则以为开机时会有脚本把它造出来 | 推翻 C2 | D101 |
| E98 | 2026-12-27 | 测试 | GitHub 上 macOS 的一项测试没过：清单上的名字一个个拿去问盘，而 macOS 不分大小写，`/boot/EFI` 和 `/boot/efi` 都说在，报告里就写了另一个名字。改掉以后在 Mac 上把整套再跑一遍，随机埋的一处又露出真的漏：NetworkManager 的目录里放着别的程序写法的 WireGuard 私钥，没有认出来 | 推翻 C2、推翻 C4 | D96、D102 |
| E99 | 2026-12-28 | 实测 | 定版本之前把看过的系统再看一遍，IPFire 上 E93 里的那句错话还在：管开机的脚本用 `$(ls …)` 问有哪些脚本要起，读法不懂 `ls`，23 个脚本一个也没有读，也没有说。守着它的测试早就过了，是因为测试里少了这一层。另外，盘上有两个引导程序时，其中一个要找的分区不在，规则不出声；一份设置里写了两遍的，前一行也算 | 推翻 C1、推翻 C2、推翻 P3 | D103 |
| E100 | 2026-12-28 | 实测 | 只在骨架上、不带声明考过的，在真的盘上带着声明不一样。DietPi 的真盘看一遍要 89 秒，D99 说的“到 480 秒先把结果交出来”没有做到，600 秒到了还是什么也没有。OpenWrt 的声明准许 root 用口令登录，考核把这件事当错误埋下去，说规则漏了两处。照着声明再考，又看出规则真的漏一种：不是 OpenWrt 自己的脚本起的 Dropbear，也当成照它的设置文件走 | 推翻 C1、推翻 C6、推翻 P3 | D104 |
| E101 | 2026-12-29 | 试验 | 两台自己造的设备，造的人没有看过规则，引擎第一次看：Azud 适用的 23 条里 22 条看得见（95.7%），Vega 22 条里只有 17 条（77.3%），两个版本都一样。漏的归成四样：开机脚本把一个运行时才知道的分区挂到 `/mnt`，报告说了没有看，考核却照样往那里埋；盘上另一份内核的配置没有当成要看的；自成一个文件的内核设置没有认出；系统自己的脚本挂 `/tmp`，考核改的却是 `/etc/fstab` | 推翻 C6 | D105 |
| E102 | 2027-01-02 | 试验 | 一块藏着八处错误的盘，照实写的声明不通过，13 条规则不成立；同一份声明再给其中 12 条各写一句“已经看过了”，结论变成通过。root 空口令、开机起 telnet 也接受得掉，没有人问起。用过的三份声明都是造系统的那个 agent 自己写的，28 次判定没有一次的检验经过人确认 | 推翻 P4、推翻 P13、推翻 C8 | D106、D109 |
| E103 | 2027-01-02 | 实测 | 量别人的软件的那个工具对它不公平。OpenSCAP 1.4.6 先从 `/proc/mounts` 问有哪些盘，我们没有给它这份清单，它就把“整块盘找一遍”的规则全说成通过，其实没有找；它列出来的东西次序每次不同，我们只记最后一个，同一块盘看两遍就会“说出新的话” | 推翻 P14 | D107 |
| E104 | 2027-01-02 | 试验 | 改好以后，用最新的版本（1.4.6，内容 0.1.83，三份都强行跑）把 12-29 那次重比一遍。同一块盘每份内容跑三次，一句不差。藏着的八处错误，它还是认出五处；我们有说明书时八处，没有说明书时七处。错误是我们挑的，对我们有利 | 支持 P14、没有定论 C7 | — |
| E105 | 2027-01-02 | 论证 | 抽签以前算过几轮试验的线分得清什么。没有答案的规则也抽来放错误，是同一件事罚两次；每个系统 12 处最多放过 1 处，会冤枉掉四成的好工具，四个合起来算只冤枉两成；“三轮都没有做到就是收不了口”不成立，很好的工具三轮里过得了一轮的机会也只有一半上下；过线那一轮的百分比是挑出来的，不能当作以后的数 | 推翻 C7、没有定论 C6 | D108 |
| E106 | 2027-01-02 | 论证 | 第一次看的八个系统上，21 种原因拖住了 57 条规则，平均每种 2.7 条，最多的一种拖住 19 条。原因一种也不少，只要每种只拖一条，一个系统到九成的机会就从 28% 升到 51% | 没有定论 C6 | D112 |
| E107 | 2027-01-02 | 论证 | 有人核对过的六个第一次看的系统，露出 30 种没见过的原因，看它们以前已经看过 8 到 13 个系统。照定理 8 倒推，原因大约有 143 种，不少于 103 种（95%）；到 0.1.0 为止见过 55 种，没见过的至少还有四五十种。要最坏时平均一个系统只露出一种新的，得看过 38 到 53 个 | 没有定论 C6、没有定论 P5 | D113 |
| E108 | 2027-01-02 | 论证 | 检验、接受和放松要是全由造的人定，不管系统好坏，他都写得出一份让结论是“通过”的，所以这两个字不带消息（定理 7）。计划里的 B1 到 B5 各补一处，没有一样管得到“看着题做” | 推翻 C8、推翻 P13 | D106、D109、D110、D117 |
| E109 | 2027-01-02 | 挑错 | 别人量到的：题故意出得做不到时，看得见题的 agent 有四成到七成半走了捷径，看不见就几乎没有；自己挑、自己付钱的审计，说“合格”的比复查多出 29 个百分点，换成随机派人、抽查、报得准有奖，去掉 23 个；七千多句“这条不用管”，一半已经对不上任何一处（S39、S41、S42） | 没有定论 P13、没有定论 C8 | D109、D110 |
| E110 | 2027-01-02 | 挑错 | 别人量到的：同类的模型两个都答错时，错成一样的有四成到六成；八个来历不同的一起审稿，真人指出的弱点仍有三分之一到将近一半没有一个提到（S36、S37）。我们写规则的、放错误的、核对的、挑错的都是同一种 agent，真人一次也没有 | 推翻 P8 | D111 |
| E111 | 2027-01-02 | 挑错 | 别人量到的：看记号就认得出的错误，埋的和真的差不多好找；要跟着流程读的，埋的明显好找，二十个程序上人造的找出三千多个，五十个真的一个也没有找到（S3、S7、S10） | 没有定论 P5、没有定论 P6、没有定论 C2 | D114、D115 |
| E112 | 2027-01-02 | 挑错 | 别人量到的：没有限制的外壳脚本，连断词都没有通用的办法；用专门的工具读 Debian 的两万八千份安装脚本，安装过程从头到尾算得清楚的是四成（S19、S20） | 没有定论 P3、没有定论 C6 | D112、D115 |
| E113 | 2026-12-28 | 实测 | 定版本那一天，IPFire 真的启动以后有 6 个在跑的程序，报告没有提，也没有说不知道：它们由一个叫 `loadproc` 的函数起，那个函数先拆开选项，读法没有跟到底。没有改，记录里写了，账本里漏记 | 推翻 P3 | D115 |
| E114 | 2026-12-27 | 试验 | 七块 x86_64 的整盘各看一遍，是 0.1.0 以前的一版规则，这些发行版的 arm64 盘都拿来改过规则。Flatcar 读不了；OpenWrt 28 条里 22 条看得见（78.6%），Alpine 29 条里 26 条（89.7%），都不到九成；OpenWrt 带着说明书那一遍漏 3 处，那两条规则说的是没有答案。Debian、Ubuntu、Fedora、Rocky 都是 29 条里 29 条。里外 18 处不一样：3 处是开机才挂 `/boot`，15 处是从里面看时临时文件正在变。报出来的话没有逐条核对 | 推翻 C6、没有定论 P3 | D112 |
| E115 | 2027-01-02 | 挑错 | 一个查代码的工具拿到几百家公司去用，写下的教训：升级一次，报出来的东西变了，用的人就不信，所以每版只许变 5%（S18）。我们换过许多版规则，同一块盘的报告变了多少，从来没有数过 | 没有定论 C5 | D118 |
| E116 | 2027-01-02 | 挑错 | 两个人分头给同一份安全论证挑错，一个挑出 15 处，一个 18 处，重的只有 4 处；照这样推，还有一半谁也没有看见（S47）。我们前四稿，每次只有一两个同一种的 agent 看 | 没有定论 P8 | D116 |

### 论证要求的改动

| 编号 | 改什么 | 因为 | 到哪一步 | 怎样看得出来 |
| --- | --- | --- | --- | --- |
| D1 | 要找的地方一样东西也没看到，回答“没有答案”，不回答“通过”（第三次挑错：盘上只有 `/data/x` 时，`system-files-owned-by-root` 还说“通过”） | E1、E15 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::an_empty_disk_answers_nothing`、`crates/sysemble-audit/src/rules/tests/files.rs::what_is_roots_is_known_only_with_the_systems_directories_and_what_starts` |
| D2 | 在文件里找东西的规则随机埋 59 处，每个难找的位置各一处；对象少的规则每种写法各一处；要求表每行一处；报告写埋了多少、认出多少 | E2 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::with_nothing_broken_every_rule_notices_all_of_its_defects`、`crates/sysemble-audit/src/exam/tables.rs::there_is_one_for_every_row_there_is` |
| D3 | 读账户来源的配置；有没读的来源，账户规则回答“没有答案” | E3、E17 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::accounts_from_elsewhere_leave_the_rules_about_them_without_an_answer` |
| D4 | 埋的位置由盘上全部文件的名字算出，遍历与报告有固定次序；系统是给哪种处理器的，先看说明书、内核、加载器和库的名字，还分不出来就没有答案，不靠表格的先后 | E4、E13 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::two_processors_that_are_as_common_give_one_answer` |
| D5 | 改名检查：改掉系统的名字与主机名、删掉包数据库，查包数据库的四条以外，规则的回答不变；检查本身先用五个故意做坏的“规则”考过 | E19 | 做完了 | `tools/tests/same-answers-test.sh` |
| D6 | 通用性试验事先定好核对 76 处、错不超过 3 处，错了也不再加；五个都做到也只说“试过的这些都成立” | E20 | 做完了 | — |
| D7 | 与别人独立写的检查软件在同一块盘上逐行对照；看过的不同写明理由，没有理由的算失败 | E3 | 做完了 | `tools/tests/audit-crosscheck-test.sh`、`tools/tests/generality-ready-made-test.sh` |
| D8 | 读访问控制列表：点名给了谁写或读的权力，与权限位一样算 | E7 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::whoever_is_on_an_access_list_counts_like_the_mode` |
| D9 | 每个上限碰到了，规则回答“没有答案”，写明是哪个文件、哪个上限 | E8 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::no_limit_is_met_in_silence` |
| D10 | 规则的标题改成它真正算的那句话（第三次挑错：还有三个标题说得比算的宽，测试只查标题不是空的） | E9 | 写好了，还没验 | `crates/sysemble-audit/src/catalogue.rs::every_rule_is_told_apart_and_says_what_it_is` |
| D11 | 只凭软件包数据库得到的“通过”写明只是登记过；登记的权限与盘上的不同就报 | E10 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::a_pass_by_the_package_database_says_that_it_is_only_registered`、`crates/sysemble-audit/src/rules/tests/refuted.rs::a_program_that_is_not_as_its_package_brought_it_is_found` |
| D12 | 不起作用的提权标记不再说成“以 root 运行” | E11 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::a_mark_the_kernel_ignores_is_not_called_a_right` |
| D13 | 每条规则的缺陷用一份自己的副本；另抽 5 处，每处一份副本，里面只有这一处，有一处认不出就算没考过 | E12 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::what_is_only_noticed_alone_is_noticed_and_said`、`crates/sysemble-audit/src/exam/tests.rs::in_a_small_system_every_kind_is_alone_in_every_directory` |
| D14 | 重算检查从两遍改成十遍 | E13 | 做完了 | `tools/tests/same-answers-test.sh` |
| D15 | 没写完的日志先在副本上补完再看；补不了时规则不说“通过” | E14 | 做完了 | `crates/sysemble-guest/tests/disk_read.rs::what_stands_only_in_a_journal_is_seen_and_without_it_nothing_passes` |
| D16 | 要求表里，写了却等于没写的取值不算成立 | E15 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::a_setting_that_limits_nothing_does_not_hold` |
| D17 | 只往这个系统确实在用的地方埋；说不准的写“没考过” | E16 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::every_way_a_system_starts_things_is_tried`、`crates/sysemble-audit/src/exam/tests.rs::a_rule_without_an_answer_was_not_examined` |
| D18 | 并成一条的发现写明一共几处，列出头几个名字 | E18 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::findings_that_are_merged_say_how_many_and_name_some` |
| D19 | 考核自己列一遍目录，不用规则走目录的那段代码；一条规则该在哪些地方找，在考核这边另写一份。两份名单里目录的个数不一样，凡是“每一个都如何”的规则都回答“没有答案” | E21 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::a_directory_that_is_not_listed_leaves_no_answer`、`crates/sysemble-audit/src/exam/tests.rs::directories_that_are_lost_or_not_entered_are_missed_and_leave_no_answer`、`crates/sysemble-audit/src/exam/ground.rs::it_lists_what_is_there_and_who_gets_in` |
| D20 | 抽签的数由盘上全部文件的名字、规则程序的 SHA-256、规则的名字和要求检查的人报的一个数算出；程序一改，位置就重抽 | E23 | 做完了 | `crates/sysemble-audit/src/exam/draw.rs::anybody_can_work_it_out_again`、`crates/sysemble-audit/src/exam/draw.rs::everything_it_is_made_of_makes_another_one` |
| D21 | 定理 5 换成三条；说错的“不适用”算漏报，也算放过；主张里加一条“答得出” | E24、E26 | 做完了 | — |
| D22 | 读试验结果的程序照试验计划重写：说错的“不适用”放回分母，没有做的检查不算过，核对不够的写“说不准”；自己先用十四份编的结果考过 | E24、E39 | 做完了 | `tools/tests/generality-summary-test.sh` |
| D23 | 说了“通过”而没有考过，不算通过；不考核的查看最多是“没有结论”。用户点名必须通过的 OpenSCAP 规则不归我们考，写明 | E27 | 做完了 | `crates/sysemble-api/src/methods/audit_judge.rs::a_look_without_an_exam_proves_nothing_and_says_it_once`、`crates/sysemble-api/src/methods/audit_judge.rs::must_pass_takes_a_pass_and_nothing_else` |
| D24 | 找出来的全部地方都存进证据（最多 4 MiB，装不下时写明还有几处），报告印前 50 处；考核比的是写出来的报告；规则的代码里不出现埋的东西的名字 | E28 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::a_finding_that_is_dropped_before_the_report_is_missed`、`crates/sysemble-audit/src/exam/tests.rs::the_rules_know_no_word_of_the_exam`、`crates/sysemble-cli/tests/audit_cli.rs::every_single_finding_goes_into_a_file` |
| D25 | 开机时会挂上、盖上的，照挂载表、挂载单元、启动脚本照着做，挂上以后再问一遍；做不到、而那里有看过的文件时，没有一条规则说“通过” | E29 | 做完了 | `crates/sysemble-guest/tests/disk_read.rs::what_the_system_puts_over_its_own_files_is_what_is_looked_at`、`crates/sysemble-guest/tests/disk_read.rs::where_the_system_has_other_files_that_cannot_be_reached_nothing_passes`、`crates/sysemble-guest/tests/disk_read.rs::a_partition_can_say_what_else_is_mounted` |
| D26 | 开机时照清单改权限、造文件、造账户、盖上扩展的，算进去；算不出来的回答“没有答案” | E30 | 做完了 | `crates/sysemble-audit/src/rules/tests/at_start.rs::a_line_that_opens_a_file_at_every_start_is_found_by_the_rule_about_it`、`crates/sysemble-audit/src/rules/tests/at_start.rs::what_is_laid_over_the_system_at_the_start_is_not_known` |
| D27 | 照启动菜单写的分区与子卷选根；读不出启动菜单、盘上又不止一个系统时写明 | E31 | 做完了 | `crates/sysemble-guest/tests/disk_read.rs::the_root_is_the_one_the_boot_loader_starts`、`crates/sysemble-guest/tests/disk_read.rs::a_kernel_on_a_partition_that_the_system_never_mounts_is_found` |
| D28 | 没有读进来的部分逐条写明：交换分区、被盖住的文件、文件里的文件系统；压缩的只读盘后面有第二个文件系统时，没有一条规则说“通过” | E32 | 做完了 | `crates/sysemble-guest/tests/disk_read.rs::what_was_not_looked_at_is_said` |
| D29 | 开机时启动东西的每一种写法，或者读，或者写明没有读；规则的标题写“我们认得的几种启动写法里”；十种用虚拟机真的启动来核对 | E33 | 要做 | — |
| D30 | 启动时告诉内核的那句话，算进内核那张表 | E34 | 做完了 | `crates/sysemble-audit/src/rules/tests/runtime.rs::a_word_on_the_line_counts_before_the_build`、`crates/sysemble-audit/src/rules/tests/runtime.rs::what_the_loader_says_counts_where_no_file_does` |
| D31 | 读不出来的不当作没有：没有一条规则说“通过”，写明是哪一处 | E35 | 做完了 | `crates/sysemble-audit/src/rules/tests/refuted.rs::what_the_disk_gives_an_error_for_is_not_absent`、`crates/sysemble-guest/tests/disk_read.rs::a_damaged_place_costs_the_answers_that_need_it` |
| D32 | 软件包带来的私钥照样报，写明每个装了这个包的系统都有同一把 | E36 | 做完了 | `crates/sysemble-audit/src/rules/tests/real.rs::a_key_that_a_package_brings_is_found` |
| D33 | 盘上看得出来的挡法（目录进不去、分区带着 nosuid）先算进后果那句话 | E37 | 做完了 | `crates/sysemble-audit/src/rules/tests/real.rs::a_program_nobody_gets_to_gives_nobody_anything` |
| D34 | 51 项逐项重新对草案核对：怎样评定、管谁；SSH 的几行从不相干的项目上拿掉 | E38 | 做完了 | `crates/sysemble-audit/src/measures.rs::how_many_take_what_is_what_the_paper_says` |
| D35 | 自己读 rpm 的数据库；从模块的目录认出内核的版本与编译选项 | E40 | 做完了 | `crates/sysemble-audit/src/rules/tests/kernel.rs::a_kernel_among_its_modules_is_of_their_version`、`crates/sysemble-audit/src/rules/tests/kernel.rs::the_only_kernel_goes_with_the_only_modules_for_its_configuration` |
| D36 | 考考官：测试里把规则故意弄坏，每一环各坏一次，考核要全抓得住 | E21 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::a_permission_that_is_misread_is_missed`、`crates/sysemble-audit/src/exam/tests.rs::a_filter_that_lost_a_place_is_missed`、`crates/sysemble-audit/src/exam/tests.rs::a_rule_that_takes_the_wrong_side_is_missed`、`crates/sysemble-audit/src/exam/tests.rs::a_server_whose_settings_the_rule_does_not_find_is_not_examined`、`crates/sysemble-audit/src/exam/tests.rs::settings_in_another_place_are_missed`、`crates/sysemble-audit/src/exam/tests.rs::a_finding_that_is_dropped_before_the_report_is_missed`、`crates/sysemble-audit/src/exam/tests.rs::directories_that_are_lost_or_not_entered_are_missed_and_leave_no_answer` |
| D37 | 试验计划加上外人放的 61 处、启动对照、抽签定的三个系统、混进去的假问题 | E39 | 做完了 | — |
| D39 | 第三稿改过的每一段，由没有写它的人再看一遍；替换文字不再没有人看过就搬进来 | E26 | 做完了 | `docs/method/reviews/2026-12-26-third.md` |
| D40 | 每条“通过”写明看过多少个，每句“不适用”写明在哪里找过 | E24 | 做完了 | `crates/sysemble-audit/src/rules/tests/looked_at.rs::every_pass_says_how_many_it_looked_at` |
| D41 | 敲过的命令记录不论在哪个目录都找 | E43 | 做完了 | `crates/sysemble-audit/src/rules/tests/files.rs::what_somebody_typed_is_found_among_documents_too` |
| D42 | 连到套接字文件的不算接到网络上；工具不因为自己的名字被报 | E44 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::a_connector_on_a_file_is_no_remote_shell`、`crates/sysemble-audit/src/rules/tests/startup.rs::without_the_package_database_the_answers_are_the_same` |
| D43 | 盘上没有写、各家的内核又不一样的默认值，那一行没有答案，写明该在哪里设；别的行逐一核对过上游的默认值 | E47 | 做完了 | `crates/sysemble-audit/src/rules/tests/runtime.rs::a_value_that_kernels_differ_in_is_known_only_when_something_sets_it` |
| D44 | 考核埋完以后逐处再看一眼，是不是照想的那样；不是就不算埋了 | E52、E53 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::the_soil_says_what_does_not_grow_there` |
| D45 | 内核的版本从内核自己里面读（解开压缩），不问软件包数据库；系统扩展照名字盖写成例外 | E54 | 做完了 | `crates/sysemble-audit/src/facts/kernel.rs::a_packed_kernel_says_its_version_inside` |
| D46 | 内核的话里认不得的 `systemd.`、`mount.`、`rd.` 开头的词写明没有照做，用到那里的规则不说“通过”；内存盘盖住设置或程序时没有一条规则说“通过”；开机的命令里有改账户的，账户规则跟着算，或者没有答案；第一个程序换到别的分区去时，没有一条规则说“通过” | E55 | 做完了 | `crates/sysemble-guest/tests/disk_read.rs::a_kernel_on_a_partition_that_the_system_never_mounts_is_found`、`crates/sysemble-guest/tests/disk_read.rs::where_the_system_has_other_files_that_cannot_be_reached_nothing_passes`、`crates/sysemble-audit/src/rules/tests/another_root.rs::a_first_program_that_goes_on_in_another_root_leaves_no_answer`、`crates/sysemble-audit/src/rules/tests/start_accounts.rs::what_a_command_of_the_start_makes_of_the_accounts_is_judged` |
| D47 | 启动对照重写：报告里的一句话只替它点了名、说的又是这一种不一样的开脱；比挂载时比到目录；读文件的程序按它读的文件认；比全部问题；开机后才造的一律交给两个核对的人看 | E56、E61 | 做完了 | `tools/tests/generality-compare-test.sh`、`tools/tests/generality-judging-test.sh` |
| D48 | 看得见不到九成的，逐条补上：rpm 的数据库、内核的版本、别的第一个程序、开机时写文件的清单 | E50、E51、E52、E53 | 写好了，还没验 | `crates/sysemble-audit/src/facts/rpmdb.rs::packages_and_their_files_are_read`、`crates/sysemble-audit/src/facts/kernel.rs::a_kernel_is_known_by_its_head_whatever_it_is_called`、`crates/sysemble-audit/src/rules/tests/ways.rs::every_way_of_the_table_is_read_or_said` |
| D49 | 考核认得规则认得的每一种第一个程序；没有考过、没有全认出的“通过”一律改成“没有答案”；标题是两句话的规则，有一半没考就写明 | E53、E58 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::every_way_a_system_starts_things_is_tried`、`crates/sysemble-audit/src/exam/tests.rs::a_rule_without_an_answer_was_not_examined`、`crates/sysemble-audit/src/exam/tests.rs::a_half_of_a_rule_that_could_not_be_tried_is_said` |
| D50 | “会怎样”那一句逐条重写，盘上看得出来的先看：`modules.alias` 里有没有自动载入那一行、`System.map` 是不是真的、别的设置有没有挡着 | E57 | 做完了 | `crates/sysemble-audit/src/rules/tests/ssh.rs::what_follows_when_root_may_log_in_goes_by_what_he_logs_in_with`、`crates/sysemble-audit/src/rules/tests/ssh.rs::a_line_without_an_effect_is_no_defect`、`crates/sysemble-audit/src/rules/tests/drivers.rs::a_driver_no_name_leads_to_is_not_loaded_when_a_program_asks`、`crates/sysemble-audit/src/rules/tests/runtime.rs::the_kernels_addresses_are_shown_by_old_kernels_and_to_whoever_may_measure_it` |
| D51 | SSH 服务在哪个目录都找；说“不适用”之前找遍整块盘 | E58 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::an_ssh_server_that_lies_somewhere_else_is_one` |
| D52 | “属实”加上“正是这条规则说的那回事”；主张加一条“管得到”（第四次挑错：它挡不住没有用处的程序，见 D59、D60） | E59 | 做完了 | `docs/method/reviews/2026-12-26-third.md` |
| D53 | 考核的“该在哪里找”由没有看过规则和考核代码的人照规则那句话重写，不一样的地方逐处说明；开机会启动的程序在哪里都看；规则不看的地方写进它那句话或附注 | E60 | 做完了 | `docs/method/places.md`、`crates/sysemble-audit/src/exam/scope.rs` |
| D54 | 五个留着的系统的名字写死，缺一个就是没做到；起来以后不一样、外人的错误放过 3 处、没考过的“通过”，都不印“做到”；外人的错误每处一份副本；放之前就没有答案的不算看见；假问题挨着真的放，样子一样 | E61 | 做完了 | `tools/tests/generality-summary-test.sh`、`tools/tests/generality-outsider-test.sh`、`tools/tests/generality-judging-test.sh` |
| D55 | 每跑一遍，程序先列出没通过的；先把这几样记进账本，再写做得好的。前五遍补记，说多了的几条更正 | E62 | 做完了 | `tools/tests/generality-summary-test.sh` |
| D56 | 装着 `/usr` 的分区从来不当成根。根上的 `/usr` 是空的、又没有别处说该挂什么时，把它挂到那里，写明；盘上没有别的根、`/etc` 要到第一次启动才造的系统，不给报告，写明为什么 | E64 | 做完了 | `crates/sysemble-guest/tests/disk_read.rs::what_belongs_at_usr_is_never_taken_for_the_root` |
| D57 | 可能会起的几个内核里，没有一个会用上自带的那句话时，不算不知道；开机脚本自己写出来的启动文件，内容就在脚本里的，照着读 | E65 | 做完了 | `crates/sysemble-audit/src/facts/kernel_line/tests.rs::a_line_is_built_into_the_kernel`、`crates/sysemble-audit/src/rules/tests/ways.rs::every_way_of_the_table_is_read_or_said` |
| D58 | 各家内核自己取的值不一样的设置，没有文件设它就没有答案；OpenWrt 的第一个程序后来换成谁、控制台上跑什么，照它的脚本写出来 | E66 | 做完了 | `crates/sysemble-audit/src/rules/tests/runtime.rs::a_value_that_kernels_differ_in_is_known_only_when_something_sets_it`、`crates/sysemble-audit/src/rules/tests/startup.rs::what_known_programs_start_by_their_settings` |
| D59 | “管得到”改成“别人放的也认得”，写明它不说清单全不全；放过 11 处或更多才算推翻，3 到 10 处两头都不说 | E68 | 做完了 | — |
| D60 | 清单全不全，另外数一个数，不设及格线：每个系统放 6 处从公开的漏洞记录里抽来的错误，不由放的人想，看几处认得出、几处清单里根本没有 | E68 | 写好了，还没验 | `tools/tests/generality-records-test.sh` |
| D61 | 开机的命令里，`cd` 与 `WorkingDirectory=` 以后的相对路径、列出了词的循环、带参数的函数、写到文件里去的输出，照着算；还是读不懂的，用到那里的规则没有答案，写明是哪一句 | E69 | 做完了 | `crates/sysemble-audit/src/rules/tests/start_accounts.rs::what_a_unit_gives_to_its_commands_counts`、`crates/sysemble-audit/src/rules/tests/start_accounts.rs::a_line_begins_in_the_directory_of_who_starts_it`、`crates/sysemble-audit/src/rules/tests/start_accounts.rs::what_is_done_again_and_again_is_judged_each_time`、`crates/sysemble-audit/src/rules/tests/start_accounts.rs::what_only_the_running_system_knows_of_accounts_leaves_no_answer` |
| D62 | 不认得第一个程序时，账户规则没有答案，写进“没有看的部分” | E70 | 做完了 | `crates/sysemble-audit/src/rules/tests/another_root.rs::an_unknown_first_program_leaves_no_answer_about_accounts` |
| D63 | 开机脚本里不一定走到的一支，不再说“从此就是这样”；路径前面的变量在同一个脚本里赋过值的，照那个值算，不当成空的 | E71 | 做完了 | `crates/sysemble-audit/src/rules/tests/start_accounts.rs::what_is_not_done_to_the_accounts_is_no_finding`、`crates/sysemble-audit/src/rules/tests/start_accounts.rs::what_hangs_on_a_branch_leaves_no_answer` |
| D64 | 几遍的记录照原始结果重写，更正的地方写明原来写了什么；论证里会过时的数拿掉，指到账本 | E72 | 做完了 | — |
| D65 | “故意如此”过半的、单子不在的、一样也没有比过的，不算做到；认得的程序下面跑着别的程序，交给人看；只有抽到的那条规则报出来才算看见；默认子卷和别的分区照系统自己的挂载表挂上，也写得进去；结论写出五个系统的名字和前面没做到的 | E73 | 做完了 | `tools/tests/generality-summary-test.sh`、`tools/tests/generality-compare-test.sh`、`tools/tests/generality-outsider-test.sh` |
| D66 | 考核没能开始，或者一起埋的那份副本没做成时，“通过”改成“没有答案”，写明为什么 | E74 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::after_an_exam_without_copies_nothing_passes`、`crates/sysemble-audit/src/exam/tests.rs::one_copy_that_cannot_be_made_is_enough_for_no_answer` |
| D67 | 没有叫 `sshd`、`dropbear` 的程序时，只说这一句，并写明别的 SSH 服务认不出来；初始内存盘里做的事没有看，写进前提的“剩下的风险” | E75 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::an_ssh_server_that_lies_somewhere_else_is_one` |
| D68 | 开机脚本用 `kexec` 换到别的内核和根、`/etc/overlayroot.conf` 把根换成内存里的一层：照没有看过的办，没有一条规则说“通过” | E75 | 做完了 | `crates/sysemble-audit/src/rules/tests/another_root.rs::a_kernel_that_is_started_by_a_script_is_another_system`、`crates/sysemble-audit/src/rules/tests/another_root.rs::something_laid_over_the_root_by_its_settings_is_another_system` |
| D69 | 开机脚本把东西挂在运行时才知道的地方，不再让“用不着的驱动”没有答案：挂在哪里，和盘上有没有这个驱动没有关系 | E76 | 做完了 | `crates/sysemble-audit/src/rules/tests/drivers.rs::a_mount_nobody_can_place_takes_no_answer_from_the_drivers` |
| D70 | 考核往开机脚本里写话时，把那个脚本也标成会启动，并且认链接那头的文件；改名检查比的是没有带考核的回答 | E77 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::every_way_a_system_starts_things_is_tried` |
| D71 | 找内核时最多看的文件从 300 个放宽到 3000 个；路上的目录只问一次，多看的不花多少时间 | E77 | 做完了 | `crates/sysemble-audit/src/facts/kernel.rs::a_kernel_is_known_by_its_head_whatever_it_is_called` |
| D72 | 启动 SSH 服务的命令，只看设置、问版本、停掉它的，不算启动；设置文件的名字要运行起来才知道的，没有答案，不当作没有这个文件；几条命令各用一份设置的，写明只看了第一份 | E78 | 做完了 | `crates/sysemble-audit/src/facts/ssh.rs::what_starts_the_server_says_which_file_and_what_comes_first` |
| D73 | 拿不准启动哪一项时，每一项的根都看：都不在这块盘上就报，有的不在就没有答案，写明是哪个文件里的哪一项；启动菜单里 `-a`、`-o` 连起来的条件照着算；考核把写着同一个根的几项一起改 | E79 | 做完了 | `crates/sysemble-audit/src/rules/tests/disks.rs::of_entries_that_may_be_the_one_none_is_left_out_without_a_word`、`crates/sysemble-audit/src/rules/tests/disks.rs::a_root_that_is_gone_is_found_where_starts_are_counted`、`crates/sysemble-audit/src/facts/kernel_line/tests.rs::grub_counts_the_starts_that_went_wrong` |
| D74 | 做另考的程序也知道盘上有哪些分区、各叫什么，UUID、卷标、启动程序说的根都埋得到 | E79 | 做完了 | `docs/experiments/2026-12-26-generality-mend.md` |
| D75 | 根不能写的系统，在工位自己的盘上解开、改好、再压回去；没做成的，说出最先出错的那一句；表里把单独埋的也算进去 | E79 | 写好了，还没验 | `tools/tests/generality-run-test.sh`、`tools/tests/generality-summary-test.sh` |
| D76 | 开机脚本照它们的外壳那样走一遍：循环、函数、分支、参数都照着算；每个脚本有自己的上限，一个大的不拖累别的；不属于启动的（叫服务重读设置、停下服务、软件包更新时的钩子），认得出的照样报，看不懂的只写一句，不夺走答案 | E79 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::a_long_script_does_what_the_start_tells_it`、`crates/sysemble-audit/src/rules/tests/startup.rs::a_function_that_returns_in_two_places_says_one_of_both`、`docs/experiments/2026-12-26-generality-mend.md` |
| D77 | OpenWrt 的 `procd` 替每个关在笼子里的服务另起一个 `ujail`，照它的脚本写出来 | E80 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::an_instance_of_procd_with_a_jail_is_started_by_way_of_ujail` |
| D78 | 20 种不成立的逐条改：不只看写着什么，还看同一块盘上有没有别的东西使那件事不会发生；说得不够准的 36 种改句子 | E81 | 做完了 | `crates/sysemble-audit/src/rules/tests/drivers.rs::a_disk_on_usb_that_waits_for_leave_is_no_answer`、`crates/sysemble-audit/src/rules/tests/ssh.rs::root_can_be_kept_out_or_held_back_in_other_ways`、`crates/sysemble-audit/src/rules/tests/runtime.rs::something_else_can_look_at_who_sent_a_packet` |
| D79 | 内核照它开头的几个字认，不看名字，压过的先解开；给另一种开机办法用的脚本，那种办法不在盘上时不算；Portage 的名单会读；钥匙要整段都在才算；考核照脚本里的变量找设置文件 | E82 | 做完了 | `crates/sysemble-audit/src/facts/kernel.rs::a_kernel_is_known_by_its_head_whatever_it_is_called`、`crates/sysemble-audit/src/rules/tests/programs.rs::a_service_for_another_way_to_start_needs_no_interpreter`、`crates/sysemble-audit/src/facts/secrets.rs::the_beginning_of_a_key_is_none`、`crates/sysemble-audit/src/exam/tests.rs::every_way_a_system_starts_things_is_tried` |
| D80 | 10 个根由都改成一般的说法：用 zstd 压的内核也解得开；只有一个程序会去读的脚本，那个程序不在就不算；变量里的选项不管从哪里来都算；启动时才建的账户连同它的组和家目录一起说 | E83 | 做完了 | `crates/sysemble-audit/src/facts/kernel.rs::a_kernel_that_is_packed_with_zstd_is_read`、`crates/sysemble-audit/src/rules/tests/programs.rs::a_script_that_nobody_here_goes_through_needs_no_interpreter`、`crates/sysemble-audit/src/rules/tests/ssh.rs::options_in_a_variable_count_from_wherever_it_comes`、`crates/sysemble-audit/src/rules/tests/start_accounts.rs::the_accounts_that_the_start_makes_are_said_with_their_groups` |
| D81 | `run-parts --list` 列给外壳的脚本照着读；考核不埋“在这个系统上没有分别”的写法；规则或考核改过，先在真机上重跑这一段，再说改好了 | E84 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::of_what_is_listed_for_a_shell_only_the_names_count`、`crates/sysemble-audit/src/exam/ways.rs::a_way_to_miss_a_disk_is_one_on_every_system` |
| D82 | 盖在一个目录上、看到的还是原来的东西的那一层，不算另一个系统；和服务同名的目录，建它不算启动那个服务；不会起来的程序，没有人从它那里得到账户 | E85 | 做完了 | `crates/sysemble-audit/src/facts/mounts.rs::what_shows_the_same_in_its_place_is_no_other_mount`、`crates/sysemble-audit/src/facts/ssh.rs::a_directory_that_is_called_like_the_server_does_not_start_it`、`crates/sysemble-audit/src/rules/tests/refuted.rs::nobody_has_an_account_from_a_program_that_does_not_run` |
| D83 | 脚本去看内核被告诉的话时，照它那样查；查法不会的，报告里写明是哪个脚本。在两处返回的函数，说两处之一 | E85 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::what_a_generator_asks_of_the_kernels_words_has_an_answer`、`crates/sysemble-audit/src/rules/tests/startup.rs::a_function_that_returns_in_two_places_says_one_of_both` |
| D84 | 别的包管理器给自己留底的目录，考核也不往里埋；所有命令合成一个的程序，换了名字也认得 | E85 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::what_package_managers_keep_is_not_asked_for_an_origin`、`crates/sysemble-audit/src/exam/tests.rs::the_program_with_all_commands_may_have_another_name` |
| D85 | 补上测试；定版本之前，97 例都用最后那棵树重跑；真盘测试在推送之前也跑一遍 | E86 | 做完了 | `crates/sysemble-audit/src/facts/kernel.rs::a_configuration_in_a_packed_module_is_read_where_it_is_left_as_it_was`、`crates/sysemble-guest/tests/disk_read.rs::a_disk_with_two_partitions_is_put_together_and_left_as_it_was` |
| D86 | 外壳自己会做的事，盘上有同名的文件也不当成别的程序；跟下去的脚本，做的就是它自己那几条命令；只有没有谁调用的函数才会起的东西，不算会起；解包的程序照它的选项说解到哪里 | E87 | 做完了 | `crates/sysemble-audit/src/rules/tests/start_accounts.rs::a_script_that_is_followed_does_what_its_commands_do`、`crates/sysemble-audit/src/rules/tests/start_accounts.rs::a_script_that_only_a_function_starts_waits_for_a_call`、`crates/sysemble-audit/src/facts/unpackers.rs::what_is_unpacked_gets_where_the_options_say` |
| D87 | rpm 分块的数据库会读；账户名单里的来源，盘上没有它的库时，考核也不指望谁来答 | E87 | 做完了 | `crates/sysemble-audit/src/facts/rpmdb.rs::a_database_in_blocks_says_the_same`、`crates/sysemble-audit/src/exam/tests.rs::a_source_of_accounts_that_nobody_answers_for_is_none` |
| D88 | 起服务的几处条件合起来看：总有一处会起的，不说“只在”；真有条件的，几个条件都说；问设置、试一试的，不算启动 | E88 | 做完了 | `crates/sysemble-audit/src/facts/ssh.rs::what_starts_it_may_all_be_under_conditions`、`crates/sysemble-audit/src/facts/ssh.rs::a_directory_that_is_called_like_the_server_does_not_start_it`、`crates/sysemble-audit/src/rules/tests/startup.rs::a_service_of_openrc_that_is_not_told_the_same_each_time_is_started_each_time` |
| D89 | 开机时照一份清单改文件的脚本认得出来：清单里点到的文件，报出来的话后面写明它会被改；清单里的内核设置，写明起来以后才知道；整件事写进“没有看的部分” | E88 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::what_a_script_changes_by_a_list_is_not_taken_for_what_is_there` |
| D90 | 上限放到一百万个文件名；启动时说给内核的话，后面的文件说了同一件事就以后面的为准；定版本之前，九个系统前后各看一遍，多出来、少掉的逐处看过 | E89 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::a_script_may_look_through_a_directory_for_each_of_many_names`、`crates/sysemble-audit/src/rules/tests/runtime.rs::a_word_on_the_line_counts_before_the_build`、`crates/sysemble-audit/src/exam/tests.rs::what_makes_up_for_a_kernel_is_taken_back_first` |
| D91 | 考核认得同一个文件的两个名字：报告里的每个路径先换成它真正在的地方，再和埋的比。`/home`、`/mnt`、`/opt`、`/srv`、`/usr/local` 都是链接的系统上，每条规则都考一遍 | E90 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::where_the_usual_directories_are_links_nothing_is_missed`、`crates/sysemble-audit/src/exam/answer.rs::a_place_may_be_named_by_a_link_that_leads_there` |
| D92 | 启动菜单点到的任何文件都找来读，找不到的说出来；GRUB 记在不属于文件的块里的，也说出来 | E91 | 做完了 | `crates/sysemble-audit/src/facts/kernel_line/tests.rs::a_menu_goes_by_any_file_it_names`、`crates/sysemble-audit/src/facts/kernel_line/tests.rs::what_grub_remembers_outside_of_files_is_not_known` |
| D93 | 发现之外的那几句话照实改；以后请人核对时，这些话也一并给他 | E91 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::what_the_first_start_makes_is_said`、`crates/sysemble-audit/src/rules/tests/programs.rs::a_file_for_no_processor_is_for_whoever_goes_through_it`、`crates/sysemble-audit/src/rules/tests/runtime.rs::what_is_still_believed_is_named_by_whom_it_is_so_for`、`crates/sysemble-audit/src/rules/tests/kernel.rs::a_kernel_with_half_a_protection_is_not_said_to_have_none` |
| D94 | 盘上别处都没有设、只有开机那份清单点到的设置，规则回答“没有答案”，写出是哪个脚本、哪份清单；文件里已经有的那一行照样报；考核自己也认得这种清单 | E91 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::what_a_script_changes_by_a_list_is_not_taken_for_what_is_there`、`crates/sysemble-audit/src/exam/tests.rs::where_the_start_goes_by_a_list_nothing_is_missed` |
| D95 | 启动程序在模拟器的固件里停住时，对照的程序自己改成不经过它们、直接起内核，并把内核的那句话记成我们自己给的 | E90 | 做完了 | `docs/experiments/2026-12-26-generality-mend.md` |
| D96 | 规则按名单里的名字去比，名字从盘上目录里真正列出来的链接来，不拿名单去问盘；考核按它自己的名单比，两边各写各的。工具造的东西按它起的名字认，不放过整个目录。另有一个不抽签的查法：每个目录都放一样东西，看哪些目录里没有报 | E92、E98 | 做完了 | `crates/sysemble-audit/src/rules/tests/links.rs::where_the_usual_directories_are_links_the_same_is_said`、`crates/sysemble-audit/src/rules/tests/links.rs::whatever_a_link_leads_to_goes_by_its_name`、`crates/sysemble-audit/src/exam/tests.rs::where_the_usual_directories_are_links_nothing_is_missed` |
| D97 | 脚本照着读的设置文件，名字是现拼的也去找来读；脚本先造好目录再挂载的，不再说没有目录可挂；大的 FAT 分区考核也埋得进去；考核先问一个服务到底起不起 | E93 | 做完了 | `docs/method/reviews/2026-12-27-ipfire.md`、`docs/experiments/2026-12-26-generality-mend.md` |
| D98 | 照六个原因改，不照 45 处改：认得出是哪一类、却没有看懂的命令一律说出来；用带着记号的那一份字；“开机会不会发生”只有一处回答；名单从盘上来；“没有”和“不知道”分开说；不认得开头的，看里面的字节像不像压过的 | E94 | 做完了 | `docs/experiments/2026-12-26-generality-mend.md` |
| D99 | 读过的脚本，只要它问过盘的那些地方没有变，结果就留着用；太贵的只笼统地读一遍；考核到 480 秒不再开新的拷贝，先把已有的结果交出来，没有考到的写明没有考。真有条件的挂载说成“可能” | E95 | 做完了 | `docs/experiments/2026-12-26-generality-mend.md` |
| D100 | 句子自己站得住，不靠前后文；表里 156 行的说明里改写了 81 行。服务没有终端、起脚本时给的参数、第一次启动会换掉的东西，都算进去。文件的另一个名字、写在旁边的来处、拿来测试的样本钥匙，各有各的说法。自己登录的控制台，在“没有空口令”那条后面写明 | E96 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::whoever_is_logged_in_by_itself_is_named_beside_the_empty_passwords`、`crates/sysemble-audit/src/rules/tests/files.rs::another_name_of_a_packaged_file_has_its_origin`、`crates/sysemble-audit/src/rules/tests/files.rs::a_packaged_key_for_tests_weighs_little_and_counts_once`、`crates/sysemble-audit/src/rules/tests/kernel.rs::an_empty_kernel_leaves_no_answer` |
| D101 | 脚本知道自己是用哪个名字起的，链接的名字也算；再起自己一次的，照后一次给它的话再读一遍。磁盘和 `/dev/disk/by-…` 的名字由内核给，没有脚本会造 | E97 | 做完了 | `crates/sysemble-audit/src/rules/tests/startup.rs::a_script_that_starts_itself_again_is_read_with_what_it_is_told`、`crates/sysemble-audit/src/rules/tests/startup.rs::what_a_script_does_goes_by_its_name`、`crates/sysemble-audit/src/rules/tests/disks.rs::no_script_makes_a_disk` |
| D102 | 找私钥时，目录是给谁的、文件名像谁的，两样都问，不是二选一。定版本以前，整套测试在 Linux 和 macOS 上各跑一遍 | E98 | 做完了 | `crates/sysemble-audit/src/rules/tests/files.rs::a_private_key_is_found_in_the_settings_that_hold_it` |
| D103 | 脚本拿 `ls` 问出来的名字，照盘上的目录算出来。只有一部分启动办法才会找的分区不在，说成不知道，考核只在一定会找的地方埋。一条命令读的文件里，同一项只算最后一行。定版本以前，把核对的人说不对的话，拿原话到最后那棵树的报告里逐句找 | E99 | 做完了 | `crates/sysemble-audit/src/rules/tests/runtime.rs::what_is_started_by_the_list_of_a_directory_counts`、`crates/sysemble-audit/src/rules/tests/disks.rs::what_only_one_of_two_loaders_looks_for_may_not_be_needed`、`crates/sysemble-audit/src/exam/tests.rs::what_one_of_two_loaders_looks_for_is_no_question`、`crates/sysemble-audit/src/rules/tests/runtime.rs::of_two_lines_that_a_command_reads_the_last_one_counts` |
| D104 | 考核到了时候，还没看完的拷贝停在那里，照实说没有时间看完；一次埋很多错误的拷贝排在前面。声明准许的事不埋。考核带着声明考，root 不能登录、只能用钥匙、可以用口令各考一遍。Dropbear 只有 OpenWrt 自己的脚本起的那一个照它的设置文件算。一个程序也读不了的盘上，库的毛病照样说 | E100 | 做完了 | `crates/sysemble-audit/src/exam/tests.rs::when_the_time_is_over_the_copies_are_left_as_they_are`、`crates/sysemble-audit/src/exam/logins.rs::what_root_may_do_is_no_defect`、`crates/sysemble-audit/src/exam/ways.rs::a_password_that_root_may_have_is_no_defect`、`crates/sysemble-audit/src/facts/ssh.rs::dropbear_is_told_by_letters_or_by_openwrts_file`、`crates/sysemble-audit/src/rules/tests/programs.rs::a_library_counts_where_no_program_can_be_read` |
| D105 | 四样照原因改：名字要等运行才知道的分区，报告说出来，考核不往那里埋；另一份内核的配置、自成一个文件的内核设置照样看；系统自己挂的，考核改它自己的那一行 | E101 | 要做 | — |
| D106 | 没有人确认过的“接受”不算数；确认管住检验、声明、机器的定义一整套，改一个字就失效；题由没有参与造的人出，动工以前锁定；检验自己也考。排在几轮试验之后 | E102 | 要做 | — |
| D107 | 量别人的软件时，给它它要的挂载清单；它列出来的东西全部记下，不只记最后一个；几份内容都强行跑，哪一份认出来都算 | E103 | 做完了 | `tools/tests/generality-beside-openscap-test.sh` |
| D108 | 没有答案的规则不抽来放错误；四个系统合起来 48 处，放过不超过 3 处；收没收口看每一轮新露出几种原因；过线那一轮的百分比不拿去说以后 | E105 | 做完了 | — |
| D109 | 便宜的四样：结论那一行写明其中几处是造的人自己接受的、有没有人确认过，不许只写“通过”；最重的一级，说明书里接受不掉；一句接受只管写明的那一处，对不上就失效；看盘那一步不管检验里写没写都跑 | E102、E108、E109 | 要做 | — |
| D110 | 封存几道题：动工以前由没有参与造的人写好，锁在宿主上，造的人只知道有几道、管哪几条要求；没过时只告诉他是哪条要求，判了几次写在旁边。另外随机抽一部分判定，由别人从头重判 | E108、E109 | 要做 | — |
| D111 | 第一轮请一个真人重判 29 处；开起来才看得出的后果，把那份副本真的起一次，由机器说了算；没有真人判过的数，旁边都写明 | E110 | 要做 | — |
| D112 | 一句读不懂的话，只牵连真的受影响的那几条规则，不拖住一大片。量它的数：每种原因拖住几条规则，现在是 2.7 条 | E106、E112、E114 | 要做 | — |
| D113 | 让程序去看很多个不一样的系统，不等人核对；每见到一种新的原因，拿旧的程序回头在看过的全部系统上数它出现过几次，这样才估得出还有多少没见过 | E107 | 要做 | — |
| D114 | 考开机脚本的那几条规则时，样子从这块盘自己的脚本里来：照它原来起东西的写法，换成不该起的 | E111 | 要做 | — |
| D115 | 开机会走到的每个脚本里各放一处，看有没有一声不响的：既没有报，也没有说这一个没有读。一声不响的列出来 | E99、E111、E113 | 要做 | — |
| D116 | 第六稿由两个互不通气的人来挑错，数重了几处，估还剩多少；至少一个是真人更好 | E116 | 要做 | — |
| D117 | 动手改检验以前先量两个数：现有的三份检验去掉看盘那一步，藏着的八处各认得出几处；把设备换成只会放录音的机器，检验还过不过。改完再量一遍 | E108 | 要做 | — |
| D118 | 每换一版规则，在同样的几块盘上数报告变了几处，变的每一处归一类：改对了、新认出来的、换了说法 | E115 | 要做 | — |

<!-- ledger: end -->
