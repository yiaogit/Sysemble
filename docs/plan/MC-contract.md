# MC 契约：声明、带对照的判定、检验的确认

- 状态：已实现；真机检查 R760–R771 在一台 Mac 上通过（2026-12-24，`docs/acceptance/MC-real-machine.md`）。
- 依据：证据链的形状约定（声明、对照、确认三节）；M2 契约 L8–L10、设计 0014（封闭判定）、MP 契约第 10 条（没有出口的网卡）、MV 契约（只经 App 的方法怎样登记）。
- 一句话：agent 说“做好了”，这里回答四件事——它说了什么、这件事在它动手之前是不是已经成立、检验自己查不查得出毛病、检验有没有人认过。

## 0. 先更正一个前提

现有的判定**不判工位的状态**。`verify.run` 判的是检验定义点名的镜像（从共享目录里取出的一份），开始时打的那个检查点只是“来源”一栏，不进检验机。所以“把同一份检验放到动手之前的检查点上再跑一次”在原来的格式里没有意义：检查点里没有共享目录里的镜像，两边会判同一份东西。

补上的最小一块是**让工位自己当被测机**（第 1 节）。对照、探测只对这种检验成立；点名镜像的检验照旧用 `verify.run`，也可以被声明引用，但没有对照。

## 1. 被测机是工位自己：`backend: workspace`

1. 被测机定义多一种 `backend`：

   ```yaml
   apiVersion: sysemble.dev/target/v1
   backend: workspace
   image: checkpoint      # 只能是这个词：所判的那个检查点的盘
   arch: aarch64          # 可省，就是工位自己的架构；写了就必须与它相同（x86_64 宿主上是 x86_64）
   memory_mb: 2048        # 可省；还可以写 cpus、boot_timeout_s，别的都不能写
   ```

2. 所判的机器：检查点的盘克隆一份，用这台工位的内核与初始内存盘启动，用后即删。检查点与工位的盘都不被写。
3. **封闭由宿主保证，不靠客户机。** 工位的盘是 agent 有 root 的盘，启动脚本可能已经改过，所以不能用检验机现有的办法（NAT 网卡加客户机里的过滤规则）。这台机器的网卡另一头在运行时手里（与平级被测机相同的转发器）：只有运行时能连进去的 SSH 端口，它发出的别的帧一律丢掉。没有共享目录（`/work` 不在），没有窗口、没有剪贴板。它有一个只属于这一次的控制目录（启动握手用），用后删除。
4. 地址、网关、网卡地址与工位里相同，这样状态里按网关写的防火墙规则在检验时照样成立。
5. 检验里能写的步骤：`boot`、`wait stage`、送进去的 `copy`、`assert exec`、`assert file_sha256`、`sbom`（设计 0036）、`fault power_cut`（只有 `after_s`）。`boot` 返回时运行时已经登录过，`wait stage` 因此立刻成立，`limitations` 记一条。`copy` 的文件每个任务只取一次进产物库，各台机器用同一份，证据的 `inputs.files` 里有摘要。其余（取出来的 `copy`、等文字的 `wait`、`input`、`assert serial|text|stage`、`when_serial`）回 `SYSEMBLE_INVALID_ARGUMENT`，`details` 带 `backend`、`step`。只有 `check/v1`。`exec` 以工位的用户执行（与 `env.exec` 相同，可以 `sudo -n`）。`boot` 等到能登录为止，不等所有服务起完；检验要自己等（例如 `systemctl is-system-running --wait`）。
6. `verify.run` 接受它：判当前状态（自动检查点；打不成就失败，因为没有东西可判——对点名镜像的检验，打不成只记一条限制，照旧）。`check.run`、`target.up`、`bisect.run`、`verify.run --baseline` 不接受，回 `SYSEMBLE_INVALID_ARGUMENT`。
7. 证据：格式不变。`environment: virtualized`，`machine.boot` 以 `linux, workspace checkpoint` 开头，`base_image` 是工位的镜像，`origin.checkpoint` 就是所判的检查点。`machine.arch` 是这台机器实际的架构，取自宿主而不是定义：定义不写 `arch` 时，两种宿主上定义的摘要相同，只有这里分得开。

## 2. 对照：`verify.compare`

8. 参数 `{env, check, base, head?}`，耗时操作，返回任务号；任务结果 `{check, check_sha256, check_confirmed, base:{checkpoint, evidence, result}, head:{…}, effect}`。
9. 检验文件与被测机定义只在方法里读一次，两边用的是同一份内容；摘要写进记录。要送进去的文件同样只取一次。
10. `base` 必须是 `head` 的祖先（沿检查点的 `parent`）。不是祖先的两个状态之间的差别不是“这段工作”造成的。`head` 省略时是当前状态的自动检查点，在 `base` 的判定**之前**打，这样判的是提出请求时的状态。`base` 与 `head` 相同是参数错误。
11. 两台机器一前一后，不同时存在；内存预算按一台算；整个对照占着“一次一个判定”的位置。

    **之前那一边判过一次就不再判（2026-12-26 加）。** 动手之前的状态不会变，同一份检验每问一次就重判一次只是等待。以下全都相同，才拿以前那一次的判定：检查点的盘的摘要；检验文件、被测机定义、要送进去的文件的摘要；工位镜像的摘要；检验机（运行时的版本、助手程序与它的版本、模拟器的版本、内存、处理器数、内核与初始内存盘、宿主系统），助手用到的程序自判定以后没有换过；重复的次数。拿来的只能是以前一次**对照**里实际判过的一边（探测里带缺陷的那种不行），要有结论，证据的每个文件要与登记的摘要一致。有一样不同、或有一样查不出来，就现判。用了以前的判定时，结果里那一边多一个 `judged_at`（那份证据的时间），记录里写明是哪份证据、哪天判的，App 也显示。有 `audit` 步骤的检验总是现判：答案还看读盘机的镜像（规则在里面）和系统说明书。`fresh: true`（`--fresh`）总是现判，之后以新的这一次为准。动手之后的那一边每次都现判。
12. `effect`：

    | base | head | effect |
    | --- | --- | --- |
    | 不过 | 过 | `caused` |
    | 过 | 过 | `already_true` |
    | 过 | 不过 | `regressed` |
    | 不过 | 不过 | `refuted` |
    | 任一边没有结论 | | `inconclusive` |

13. 任务的退出码：`caused`、`already_true` 是 0，`refuted`、`regressed` 是 1，`inconclusive` 是 2。
14. 取消：正在判的那一边照判定的规矩收尾（有证据就登记）；另一边不再开始，结果里是 `null`，`effect` 是 `inconclusive`。任一边在机器准备好之前失败：任务以那个错误结束，已登记的那一边的证据留着，记录记为 `failed`。每条路径上机器与它的目录都删掉。

## 3. 探测：`verify.probe`

15. 参数 `{env, check, defect?}`，耗时操作。结果 `{check, check_sha256, check_confirmed, defect:{name, description, file, sha256}, control:{checkpoint, evidence, result}, evidence, result, sensitive, why?}`。被测机可以是 `backend: workspace`，也可以是镜像（模拟的、平级的都行；平级的要求检验本来就进被测机，见 MP2b）。只接受 `check/v1`。
16. **先跑不带缺陷的一次（`control`）。** 在这个状态上本来就不过的检验（例如钉住的摘要过时了），加了缺陷再不过说明不了什么：`control` 没过时不跑第二次，`sensitive` 是 `null`，`why` 是 “the check does not pass on the unmodified state”。这一次总是现跑，不借用以前的判定：探测判的是此刻新打的检查点（或此刻取出的镜像），以前没有判定判过这一个状态。
17. 同一个状态再克隆一份。缺陷是**插进检验里的一步**：第一个既不是 `boot` 也不是 `wait` 的步骤之前，以 root 执行，随后 `sync`，限时 60 秒。它像别的步骤一样记在证据里——命令的第一行写明这是故意造的已知缺陷，后面是脚本全文，还有输出与退出码。所以这份证据的步骤比 `check.yaml` 多一步。工位与镜像不受影响。
18. 不过 → `sensitive: true`；还是过 → `false`；缺陷那一步没成、检验没有结论、或两次之间取到的输入变了 → `null`，`why` 说明。任务的退出码依次是 0、1、2。
19. 缺陷脚本：`/work` 下的一个文件，不超过 32 KiB，由 `/bin/sh` 执行，开头的注释里有两行：

    ```sh
    #!/bin/sh
    # defect: firewall-not-loaded
    # breaks: the firewall's rules are not loaded at boot
    ```

    名字的规则同工位名；说明一行，不超过 200 字符。`defect` 省略时读检验文件旁边的 `meta.json`（`format` 是 `sysemble.dev/check-meta/v1`，`check` 是这份检验的文件名），取它的 `defect`，路径相对于那个目录，不能跳出去；没有这个文件回 `SYSEMBLE_NOT_FOUND`，内容不对回 `SYSEMBLE_INVALID_ARGUMENT`。
20. 带缺陷的一次的“不过”是意料之中的：不算声明的证据，也不出现在 `summary` 的“上一次没过的判定”里；对照的 `base` 一边同此。判工位状态的，`limitations` 里另有一条写明施加了哪个缺陷。
21. 对照与探测里每一边只执行一次定义里写的 `repeat`；探测恒为一次。

## 4. 声明

22. `claim.add {env, text, check, base?}` → `{id}`。`text` 一行，1–500 字符；`check` 要读得出、解析得了；`base` 要在、并且是当前头检查点的祖先或它本身。编号 `k1`、`k2`…，不重用。agent 或用户都可以加，`by` 照调用者的身份记。
23. `claim.withdraw {env, id}`：撤回的仍列出（`withdrawn_at`、`withdrawn_by`），不进计数。撤回两次成功且不变。
24. `claim.list {env}` 只读。每条现算，不存结果：
    - 撤回的带 `withdrawn: true`，否则 `withdrawn: false`。
    - `check_sha256`：检验文件**现在**的摘要；读不出是 `null`。只认同一摘要的证据——判定之后改过检验，那次判定对这条声明就作废，直到重跑。
    - `head`：最新一份对得上的证据。不算：对照的 `base` 一边、探测带缺陷的一次、没做完的对照与探测留下的、二分与矩阵与基线的；判工位状态的，所判的检查点还要在当前这条线上（恢复到更早的检查点之后，后来的证据不再代表现在）。
    - `baseline`：写了 `base` 时，是同一摘要在 `base` 上的最新证据；没写时，取最近一次对照的 `base` 一边。与 `head` 是同一份证据时，`head` 视为没有。
    - `sensitive`：同一摘要最近一次做完的探测；没有是 `null`。
25. `effect`，自上而下取第一个成立的：没有 `head`、或它没有结论 → `no_evidence`；`head` 不过 → `baseline` 过则 `regressed`，否则 `refuted`；`head` 过而没有 `baseline`、或它没有结论 → `no_evidence`（`head` 仍列出：检验现在过，但不知道是不是这次工作造成的）；检验没有被人确认 → `unconfirmed_check`；`baseline` 不过 → `caused`，过 → `already_true`。坏消息不受确认与否影响。
26. `counts`：六种 `effect` 的条数。`env.status` 与 `env.handback` 的结果末尾各多一项 `claims`（同样的计数），没有未撤回的声明时没有这一项。

## 5. 确认检验

27. `check.confirm {env, path, sha256?}`：`requires_user`，没有命令行入口。记下内容的摘要、时间、谁、路径。App 应当带上它给人看的那份内容（`check.show`）的 `sha256`：与现在的内容不同时回 `SYSEMBLE_INVALID_ARGUMENT`，什么都不记——人认的只能是看过的那一份。先把内容留底（`workspaces/<工位>/confirmed-checks/<sha256>`），再记确认。
28. `check.status {env, path}` → `{sha256, confirmed, confirmed_sha256, confirmed_at, changed_since_confirmed}`。
29. 确认认内容不认路径：摘要对得上就是确认过。改动文件即失效；改回原样又成立。
29a. `check.show {env, path}` → `check.status` 的各项加 `content`（现在的全文）与 `confirmed_content`（最近一次确认的那一版，与现在不同时才有）。**从不截短**：截短的一份会让人确认没看见的部分。超过 64 KiB、经符号链接、有第二个名字的文件照读定义文件的规矩回 `SYSEMBLE_NOT_FOUND`；不是 UTF-8 文本、含控制字符或改变书写方向的字符的回 `SYSEMBLE_INVALID_ARGUMENT`，也不能确认。工位的共享目录之外的路径读不到。
30. `verify.run` 的任务结果、对照、探测、声明都带 `check_confirmed`（得出结果的那一刻）。证据清单不带：格式不变，而且确认可以发生在判定之后。

## 6. 记录放在哪

31. `workspaces/<工位>/claims.json`（声明、确认）与 `workspaces/<工位>/comparisons.json`（对照与探测），原子改写，权限 0600。工位里看不到这个目录。归档时保留，彻底删除时一起删；同名的新工位从空的开始。
31a. 一对证据怎样找到彼此：`evidence.list` 的行与 `evidence.get` 的结果多一项 `pair`：`{id, role, other, effect?, sensitive?}`。`role` 是 `base`、`head`、`control`、`defect`；`other` 是另一份证据的编号；同一对的 `id` 相同。它由运行时从 `comparisons.json` 现查，不写进证据，也不写进 `index/evidence.jsonl`。普通判定没有这一项。
32. 对照与探测在开始判之前先写一条 `running`，带任务号：运行时中途没了，留下的证据仍认得出不是普通判定。启动时把 `running` 改成 `interrupted`。
33. 文件读不出或解析不了：`claim.*`、`check.*`、`verify.compare|probe` 回 `SYSEMBLE_INTERNAL`，不当成空的去覆盖；`env.status` 与交还照常回答，没有 `claims` 一项。
34. 历史：`claim.add`、`claim.withdraw`、`check.confirm`、`verify.compare`、`verify.probe` 各一行（分派自动写的）。对照与探测做完时系统再写一行，方法名相同，`summary` 里是两边的证据编号与 `effect`（或 `sensitive`），`params_sha256` 是那条记录的摘要——这一对因此在哈希链里。

## 7. 错误

不新增错误码。检验或缺陷不合规定、点名镜像的检验拿来对照、`base` 不是祖先：`SYSEMBLE_INVALID_ARGUMENT`；工位、检查点、文件、声明不在：`SYSEMBLE_NOT_FOUND`；已有判定在进行：`SYSEMBLE_BUSY`；内存放不下：`SYSEMBLE_BUDGET_EXCEEDED`；用户接管期间 agent 来调用：`SYSEMBLE_USER_IN_CONTROL`。

## 8. App 显示什么

宿主命令：`claim_list`、`check_status`、`check_show`、`check_confirm {env, path, sha256?}`、`verify_compare {env, check, base}`（回任务号）。计数在快照里工位的 `status.claims`，不另设工位一级的 `claims`：页面看到那一项就不再问 `claim_list`。

声明一条一行：原话、`effect`、两边的判定、确认与否、是否证明过查得出毛病。`unconfirmed_check` 旁边是“看检验并确认”。交还的那一刻显示计数。

## 9. 验收

- Rust（替身）：四种 `effect`、改过检验后作废、确认被改动终止、探测三种结果、重启后仍在、祖先规则、取消、普通判定的证据不变。
- 真机：`tools/e2e/lib/cl_segment.sh`，R760–R771；R772（之前那一边只判一次，2026-12-26 加）。

## 10. 限制

- 声明只与它的检验一样可信。`caused` 的意思是“这份检验在这两个状态之间由不过变成过”，不证明意图，也不排除这段时间里别的改动。
- 所判的机器回答问题用的是它自己盘上的程序：有 root 的 agent 可以把 `nft` 或 shell 换成说谎的。检验机管住的是“判的时候没有人能插手、没有外援”，管不住被判的盘本身撒谎。
- 判定之后工位又变了而没有新的检查点时，`head` 仍是那次判定所见的状态。
- 平级被测机与模拟被测机的盘不在工位的检查点里（`target.checkpoint` 对平级被测机还没有），它们没有对照。等平级被测机能存档之后再补：MP2b 第 20 条已经保证检验机不问盘来自哪一个存档点。
- 断电是结束辅助进程：客户机已写出、宿主还没落盘的数据不会丢，比真的掉电宽松。
- 确认的是检验文件的内容；它指向的被测机定义不在摘要里（`backend: workspace` 时那份定义只能改大小）。

## 11. 修订

1. **重放。** 判工位自己状态的判定可以在另一台机器上重放（设计 0034 第 10 节）：导入的状态的盘代替检查点的盘，其余与第 1 节相同，不另设一种机器。对照的两边各自重放；探测只有不带缺陷的那一边（`control`）能重放。
2. **证据多一项**（更正第 7 条“格式不变”）：`machine.checkpoint_sha256`，所判的盘的摘要。加字段，不换版本；点名镜像的判定的证据一个字节不变。怎样算、花多少在设计 0034 第 10 节第 3 条。
