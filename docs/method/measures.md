# 对所有操作系统的 51 项要求：哪些能从盘上说点什么

欧洲正在制定的操作系统安全标准 [ETSI EN 304 626 V1.0.1（草案，2026 年 8 月）](https://www.etsi.org/deliver/etsi_en/304600_304699/304626/01.00.01_20/en_304626v010001ev.pdf)不问系统是谁造的、用什么造的。它有 51 项措施，每一项都写了怎样评定。

- **不是每个系统都要做到 51 项**：专用的系统起码要做到 7 项，通用的 26 项；另有十二种情形（例如连着公共网络、便携的机器会丢会被偷），各自再加几项。“只管”一栏是措施自己写明的范围，“—”是没有写。
- **“怎样才能答”是照草案自己的评定办法归的**：5 项只读文档，1 项读文档再对照公开的漏洞名单，3 项看程序或设置再对照文档，42 项要让系统跑起来。没有一项光看盘就能答完。
- **“看盘能先说的”是我们的规则**：它们说不成立，是那一项在这个系统上做得不够的一个迹象；它们说通过，那一项仍然没有答完。“—”是现在一条也没有。
- 这不是符合性的声明。草案还没有定稿，编号会变。要求那一栏是我们自己的说法，不是标准的原文。
- 本页由程序写出，不手改：`cargo run -p sysemble-audit --example look -- --measures`。

| 编号 | 要求 | 只管 | 怎样才能答 | 看盘能先说的 |
| --- | --- | --- | --- | --- |
| MI-KEVM | 写明已知的、可被利用的漏洞怎样处理 | — | 读文档，再对照公开的漏洞名单 | — |
| MI-KEVT | 发布之前测过已知的、可被利用的漏洞 | — | 让系统跑起来：装一台新的，从已知漏洞里挑最要紧的来试 | — |
| MI-RRIS | 写明对别的设备还剩什么风险 | — | 只读文档 | — |
| MI-MNET | 系统往网络上发的东西有限度 | — | 看程序或设置，再对照文档 | — |
| MI-ADEF | 出厂状态下，碰要紧的东西要先得到许可 | — | 让系统跑起来：不以任何身份去碰每一样要紧的东西 | `ssh-server-settings` 的 2 行 |
| MI-PDDI-1 | 写明每一个调试与管理的入口 | 要装进别的产品里的 | 让系统跑起来：照文档关掉每一个，再不经许可去试 | — |
| MI-PDDI-2 | 系统里的程序没有许可就用不了这些入口 | — | 让系统跑起来：以普通用户的身份去用 | `kernel-settings` 的 5 行、`kernel-runtime-settings` 的 1 行 |
| MI-PDDI-3 | 从网络上来的也用不了 | 能经网络调试或管理的 | 让系统跑起来：从外面把每个端口都问一遍 | `no-remote-shell-at-boot`、`ssh-server-settings` 的 3 行 |
| MI-KEVD | 写明怎样安全地更新，包括第一次使用时 | 能更新的 | 只读文档 | — |
| MI-KEVA | 出厂就能安全地更新 | 能更新的 | 让系统跑起来：让它自己更新一次 | — |
| MI-SCUE | 它所在的环境（例如单位的管理系统）送来的更新，收得进来 | — | 让系统跑起来：给它一份验得明的更新，和一份验不明的 | — |
| MI-SUVI | 装更新之前，核对来源与完整 | 能更新的 | 让系统跑起来：给它一份被改过的，和一份别人签的 | `kernel-settings` 的 3 行 |
| MI-SUDP | 没有许可退不回旧版本 | 能更新的 | 让系统跑起来：给它一份旧版本 | — |
| MI-SUAR | 有意退回旧版本，要得到许可 | 让用户退回旧版本的 | 让系统跑起来：以普通用户的身份要求退回 | — |
| MI-RAUT | 它依赖的远端服务要证明自己是谁 | 靠远端处理数据的 | 让系统跑起来：换一个冒充的服务，改动它说的话，把旧的话重放一遍 | — |
| MI-AUTH-1 | 要用系统，先登录 | 有登录入口的 | 让系统跑起来：每个入口都试一次不登录 | `no-empty-password`、`no-remote-shell-at-boot`、`ssh-server-settings` 的 5 行 |
| MI-AUTH-2 | 不是给所有人用的功能，要有相应的权限 | 有登录入口的 | 让系统跑起来：以普通用户的身份去用 | `ssh-server-settings` 的 2 行 |
| MI-LCKT | 猜口令会被拖慢或挡住 | 有登录入口的 | 让系统跑起来：接连输错口令 | `ssh-server-settings` 的 2 行 |
| MI-CRED | 口令与钥匙保管得好，太弱的不收 | 存着、或者收口令与钥匙的 | 让系统跑起来：设一个很弱的口令 | `no-empty-password`、`password-hash-strong`、`account-files-protected`、`sensitive-files-protected` 的 2 行、`no-secrets-on-disk`、`ssh-server-settings` 的 2 行 |
| MI-ACCS | 谁能做什么，与写明的一致 | 不同的人有不同权限的 | 让系统跑起来：每项权限各试两次：有权的人一次，没有的一次 | `accounts-as-declared`、`one-root-account`、`password-login-as-declared`、`login-keys-as-declared`、`sensitive-files-protected` 的 1 行 |
| MI-PRIV | 权限分开，谁也不能不声不响地变大 | 权限不止一级的 | 让系统跑起来：试着让自己的权限变大 | `one-root-account`、`privileged-programs-accounted-for`、`system-files-owned-by-root`、`sensitive-files-protected` 的 8 行、`library-paths-safe`、`ssh-server-settings` 的 2 行、`kernel-settings` 的 1 行 |
| MI-SESS | 会话结束了就真的结束 | 登录后保持着会话的 | 让系统跑起来：退出之后再用一次 | — |
| MI-ACSD | 存下来的数据，别人读不到也改不了 | — | 让系统跑起来：去读、去写另一个用户的文件 | `account-files-protected`、`no-file-anyone-can-change`、`kernel-settings` 的 1 行、`kernel-runtime-settings` 的 1 行 |
| MI-ENST | 存下来的数据可以加密 | 存着用户数据的 | 让系统跑起来：打开它，再从另一台机器读这块盘 | — |
| MI-CDTX | 它发出去的用户数据，别人读不到 | 它自己发的，不含用户自己的操作 | 让系统跑起来：在旁边听 | — |
| MI-RRDC | 写明发出去的数据还剩什么风险 | 它自己发的，不含用户自己的操作 | 只读文档 | — |
| MI-ENTX | 发出去的数据是加密的 | 它自己发的，不含用户自己的操作 | 让系统跑起来：在旁边听 | — |
| MI-CRYP | 用的密码学不过时 | — | 看程序或设置，再对照文档 | `password-hash-strong`、`ssh-server-settings` 的 4 行、`kernel-settings` 的 2 行 |
| MI-DCST | 存下来的数据坏了，察觉得到 | — | 让系统跑起来：弄坏存着的一块 | — |
| MI-INTS | 存下来的数据若有防篡改，用的是合格的办法 | 给存下来的数据加了防篡改的 | 让系统跑起来：看运行着的系统用的是哪一种办法 | — |
| MI-INTT | 发出去的数据被改动，察觉得到 | 它自己发的，不含用户自己的操作 | 让系统跑起来：在路上改动它 | — |
| MI-DJST | 写明用到哪些数据、为什么 | — | 让系统跑起来：照出厂的样子让它跑，列出它用到的数据 | — |
| MI-AVNT | 被大量请求冲击时，网络功能还在 | — | 让系统跑起来：真的冲一次 | `ssh-server-settings` 的 2 行、`kernel-settings` 的 1 行 |
| MI-CSFR | 要紧的服务坏了会重新起来 | — | 让系统跑起来：把它杀掉 | `kernel-settings` 的 2 行、`kernel-runtime-settings` 的 1 行 |
| MI-RLIM | 谁也不能把大家要用的占光 | — | 让系统跑起来：以普通用户的身份去占光内存、进程与硬盘 | `ssh-server-settings` 的 2 行、`kernel-runtime-settings` 的 2 行 |
| MI-PRIO | 要紧的先来 | — | 让系统跑起来：在重负荷下量 | — |
| MI-RRDS | 写明被冲垮的风险还剩多少 | — | 只读文档 | — |
| MI-RTDL | 防护不会让它错过时限 | 写明了时限的 | 让系统跑起来：防护都开着，量时限 | — |
| MI-RTRY | 远端服务不在时，它应付得过去 | 靠远端处理数据的 | 让系统跑起来：把那个服务拿掉 | — |
| MI-ISO-1 | 系统各部分之间有守得住的边界 | — | 让系统跑起来：每道边界各试两次：有许可一次，没有一次 | `kernel-settings` 的 7 行、`kernel-runtime-settings` 的 7 行 |
| MI-ISO-2 | 一个进程碰不到另一个的内存与设备 | 同时跑不止一个进程的 | 让系统跑起来：去读另一个进程的内存 | `no-stray-device-files`、`kernel-settings` 的 24 行、`kernel-runtime-settings` 的 2 行 |
| MI-ISO-3 | 一个用户的进程碰不到另一个用户的 | 不止一个账户的 | 让系统跑起来：对另一个用户的进程发信号、跟踪、读取 | — |
| MI-ISO-4 | 出厂状态下，用户之间的数据互相看不到 | 不止一个账户的 | 让系统跑起来：建两个新用户，互相去读 | `no-file-anyone-can-change`、`shared-directories-safe`、`every-owner-exists`、`sensitive-files-protected` 的 1 行、`kernel-settings` 的 1 行、`kernel-runtime-settings` 的 2 行 |
| MI-ISO-5 | 不同的事要不同的权限 | 通用的系统 | 让系统跑起来：每一级都试一次没有许可的 | `kernel-settings` 的 2 行 |
| MI-ISO-6 | 该堵的处理器侧信道堵上了 | — | 让系统跑起来：读内核对每一种的说明 | `kernel-settings` 的 5 行、`kernel-runtime-settings` 的 1 行 |
| MI-ISO-7 | 程序编译时带上防护，错误更难被利用 | 用要编译的语言写的程序 | 看程序或设置，再对照文档 | `programs-hardened`、`kernel-settings` 的 16 行、`kernel-runtime-settings` 的 2 行 |
| MI-LOGG | 与安全有关的事记进日志，日志里没有秘密 | — | 让系统跑起来：让每一种都发生一次，再读日志 | `ssh-server-settings` 的 1 行 |
| MI-SDEL | 用户彻底删掉的，经这个系统再也拿不回来 | 用户能存东西进去的 | 让系统跑起来：写进一样东西，彻底删掉，再向系统要它 | — |
| MI-RRSD | 写明删除之后还可能剩下什么 | 用户能存东西进去的 | 只读文档 | — |
| MI-SDRF | 用户能安全地取走自己的数据 | 用户能存东西进去的 | 让系统跑起来：取一次自己的，再试一次别人的 | — |
| MI-SDTR | 写明数据搬到别的系统时怎样保护 | 用户能把数据搬到别处的 | 让系统跑起来：真的搬一次，在路上试着读、试着改 | — |
