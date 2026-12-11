# M4 契约：界面与信任

- 状态：**已冻结**（2026-12-07）。冻结之后的修订见 Q18：修订 1、修订 2、修订 3（待独立复核）。经三轮独立审阅（`docs/acceptance/A-m4-contract.md`：前两轮“改了再审”，必须改 8 条、4 条；第三轮“可以冻结”）；各版改了什么见 Q18。冻结之后要改本文，照 M2、M3 的做法逐条编号、写明改哪一条、为什么，并重新经独立复核。M4a 从 Q14 的验证项开始；M4b 等开发者账号。
- 依据：`docs/plan/M-task-plan.md` §2、§8、§9（第 3、4 项）；`docs/design/0004-architecture-baseline.md` §0；`docs/design/0005-architecture-design.md` §11.1、§12；`docs/design/0006-nodes-stages-and-review.md` §4、§5、§8、§8a；`docs/design/0007-app-interface.md`；`docs/plan/M2-contract.md`、`docs/plan/M3-contract.md`（它们的规定在 M4 继续有效，除非本文明说改动）
- 基线：M3 收尾那次推送之后的 `main`
- 编号：本文的条目以 Q 开头（M1 是 K，M2 是 L，M3 是 N）

发现本文有矛盾或漏洞时：停下来，在报告里指出，不要自行选一种解释。本文没有规定的内部实现细节由各会话自己决定，并在报告里说明。

本文里的“用户”指在 App 里操作的那个人；“agent”指经命令行或套接字来的调用方。文中出现的平台与系统名字（Apple、macOS 等）是宿主平台的名字，照写。

---

## Q1 范围

M4 交付一件事：**人在 App 里看得见 agent 在做什么、拿到的是什么证据，并且对几类事有最后的决定权；这些决定、以及工具自己产出的判定与记录，强度如实分级，做到正式签名能支撑的那一级。**

分两段，因为后一段依赖 Apple 的开发者账号（M-task-plan §9 第 4 项：进 M4 时买；买与身份核验由用户自己做）：

| 段 | 内容 | 依赖 |
|---|---|---|
| **M4a 人的决定** | 可信路径（Q3）；审批点（Q4）；待确认队列与确认（Q5）；阶段审查的规则与审查包（Q6）；凭据（Q7）；基线的机制（Q8）；界面（Q9） | 无 |
| **M4b 签名与信任** | 正式签名与公证（Q10）；证据保护二级（Q11）；发布闸门（Q12）；基线由签名保护（Q8 末段）；M1 留下的亲手核对（Q10） | 开发者账号生效 |

M4a 不等 M4b。M4b 的设计在本文写定，实现等账号；账号迟迟不生效时，M4a 单独验收、单独推送，M4b 记为“等账号”。

| 做 | 不做（以及去向） |
|---|---|
| 审批点：五类事可以要求人先批准（Q4） | 按 agent、按会话区分的审批规则 |
| 待确认队列、确认与驳回、对比页、前沿分支图（Q5、Q9） | 备选并排挑选（M4 之后视需要） |
| 阶段审查的规则与只读的审查包（Q6） | 把审查包交给模型的适配层（M4 之后、M6 之前；默认关闭，0006 §8a） |
| 凭据：登记在 App、存在钥匙串、按工位挂上（Q7） | 让 agent 在工位里拿不到凭据（做不到，Q7 写明能做到哪一级） |
| 基线：随 App 发布，`verify --baseline`，偏离与豁免（Q8） | agent 自定义的基线（那就是它自己的检验） |
| 正式签名、公证、强化运行时（Q10） | 上架 Mac App Store；自动更新 |
| 证据保护二级：链头由安全芯片里的密钥签名（Q11） | 三级：同步到 agent 写不到的地方（0005 §12.2，有真实需求时） |
| 发布闸门：对一个产物签一份发布声明（Q12） | 替产物本身签名（例如 UEFI 安全启动的签名）；软件源 |

基础镜像保持 `sysemble-vm:0.4.1`，M4 不为它升版本。工位里 `ping` 要 `sudo` 这一条仍是已知限制，留到下一次升镜像。

---

## Q2 代码布局与归属

| 位置 | 内容 | 设计与核心代码 | 实现 |
|---|---|---|---|
| `crates/sysemble-api` | 本文新增与改动的方法、类型；`spec/api/v1.json` 重新导出 | 主脑 | — |
| `crates/sysemble-runtime/src/approval/`（新） | 审批点：规则、挂起的任务、决定、过期、规则文件的核对（Q4） | 主脑 | 会话（测试） |
| `crates/sysemble-runtime/src/review/`（新） | 待确认事项、决定、规则、审查包（Q5、Q6） | 主脑 | 会话（规则的测试） |
| `crates/sysemble-runtime/src/credential/`（新） | 凭据的登记、挂上与摘下、输出里的遮盖（Q7） | 主脑 | 会话 |
| `crates/sysemble-runtime/src/baseline/`（新） | 基线的读取、实例化、偏离、豁免（Q8） | 主脑 | 会话（测试） |
| `crates/sysemble-runtime/src/seal/`（新，M4b） | 链头签名、发布声明（Q11、Q12） | 主脑 | — |
| `apps/desktop/ui/` | 全部界面（Q9） | 主脑 | 会话只做文字表与测试 |
| `apps/desktop/src-tauri/` | 进程内命令、设备主人验证、钥匙串、通知 | 主脑 | 会话 |
| `apps/desktop/baselines/`（新） | 随 App 发布的基线（Q8） | 主脑 | — |
| `tools/sign/`（新，M4b） | 本机签名与公证的脚本 | 主脑 | 会话执行 |
| `tools/e2e`、`tests`、`.github` | 真机套件的 M4 段、固定材料、CI | 主脑 | 会话 |

其余照 M2 L2、M3 N2：同一时间一个子目录只有一个会话在写；会话只许只读的 git 命令；提交与推送只由专门的会话按主脑给的命令清单执行。

---

## Q3 可信路径

人的决定只有一条路进运行时：**App 进程内的调用**（M1 的接管、交还就是这样）。

1. **按来源判，不按声明判。** 运行时的分发处记着每个请求从哪里来：套接字，还是 App 进程内。方法表里 `requires_user: true` 的方法，只接受进程内来的；从套接字来的一律拒绝，错误码与 M1 的 `env.takeover` 相同（`SYSEMBLE_USER_IN_CONTROL`，`next` 说明只能在 App 里由用户做），而且这个判断在 M1 的控制钩子之前、与套接字上声明的 `actor` 无关。现在的控制钩子对 `actor: system` 直接放行、只看 `actor`，M4 加上按来源的判断；`trust_client_actor`（让套接字上声明的 `actor` 生效的开关）只给测试宿主用，App 里恒为关，`requires_user` 的方法即使在开着时也只认进程内来源。测试宿主为了验收要模拟用户的决定，另给它一个只在测试构建里存在的进程内入口。
2. M4 新增的只能由用户调用的方法：`approval.decide`、`gate.set`、`review.decide`、`credential.add`、`credential.rm`（Q13）。
3. **设备主人验证。** 下列决定在 App 里提交之前，先由系统做一次设备主人验证（触控 ID 或登录口令，系统的 LocalAuthentication；口令由系统的对话框收，App 与运行时都看不到）：批准发布（Q12）、批准豁免（Q8）、登记凭据（Q7）、把审批规则改松（Q4 第 2 条）。验证不过或被取消，决定不提交，运行时收不到任何请求，操作记录里没有这一行。提交的请求里带 `auth: "device_owner"`，运行时对这几类决定**要求**它（缺了按 `INVALID_ARGUMENT` 拒绝），并原样记进操作记录。这个标注是 App 自报的：运行时核实不了 App 是否真的做了验证（两者在同一个进程里），所以记录里它的意思是“App 声称做过”，界面与文档照这个意思说。
4. **能做到哪一级，如实说。** 与 agent 同一个系统用户、并被授予了“辅助功能”权限的程序，可以替人在 App 里点按钮；设备主人验证挡得住这一手（触控 ID 不能代按；系统的口令框是否接受合成的按键，由 Q14 的 S23 验证，验证不了就只写“挡得住触控 ID”）。没有第 3 条的那些决定（批准删除、批准通网、批准挂凭据、确认、驳回），挡不住。

---

## Q4 审批点

**规则。** 五类事（“闸门”）可以要求先经人批准：

| 闸门 | 管的是 | 默认 | 能不能关 |
|---|---|---|---|
| `rm` | `env.rm` 要整体删除一台工位（只归档时不管） | 关 | 能 |
| `network` | `env.up` 起一台通网的工位（`network: on`，含从节点另起） | 关 | 能 |
| `credential` | 把一项凭据挂到一台工位上（Q7） | 开 | 能 |
| `waiver` | 豁免基线的一条偏离（Q8） | 开 | 不能 |
| `release` | 发布（Q12） | 开 | 不能 |

1. **规则只能在 App 里改**：`gate.set`（只能由用户调用）。它的参数就是整份规则：`{gates: {rm, network, credential}, approval_timeout_s, auth}`（`waiver`、`release` 不在里面，恒为开；`approval_timeout_s` 是等批准的时限，3600 到 604800 秒，默认 86400；`auth` 见下一条）。
2. **改松**（关掉一个闸门，或把时限改长）要设备主人验证（Q3 第 3 条），参数里带 `auth: "device_owner"`；改紧不要，`auth` 为 `null`。
3. **存放与核对。** 运行时把 `gate.set` 的参数照操作记录算 `params_sha256` 时用的那一份规范的 JSON（键排序、紧凑）原样写进 `<SYSEMBLE_HOME>/policy.json`——连 `auth` 一起，这是有意的：文件自己就记着最后一次保存是不是声称经过验证（`gate.get` 也这样说明：这是最后一次保存时 App 的自报，不是现在做过的验证）——所以文件的摘要就等于那一行记录的 `params_sha256`——K11 里这个字段的意思（参数的摘要）不变，`gate.set` 的参数恰好就是整份规则。运行时启动时核对：文件读不出、不是合规的规则、摘要与最后一行 `gate.set` 记的不同、文件在却没有任何一行、有那一行却没有文件——**一律按全开处理**（`rm`、`network`、`credential` 都开，时限取默认），并在待处理里放一条“审批设置在 App 之外被改过”，直到用户在 App 里重新保存一次。文件与记录都没有时用默认值。`gate.get` 的回答里写明现在是哪一种（`ok`、`defaults`、`changed_outside`）。理由：同一个用户改得了这个文件（0005 §12.2），改了能被发现，发现之后取最严的那一种。

**流程。**

4. 一个请求落在开着的闸门上：运行时先照常做执行前的全部检查（工位在不在、参数对不对、用户是否接管着、预算——检查不过照常返回相应的错误，不进入审批），然后建一个任务，状态 `awaiting_approval`（`JobState` 新增，非终态），把请求的参数原样留在任务里，返回 `SYSEMBLE_APPROVAL_REQUIRED`。错误回答加一个可选的字段 `details`（M4 起 `ErrorBody` 新增，对象，没有时不出现）：这里是 `{"job": <任务号>, "gate": <闸门名>}`；`next` 是 `sysemble job wait <任务号>`。
5. 同一会话对同一方法、参数摘要相同的请求已经在等批准时，不另建任务，返回同一个任务号。
6. 等批准的任务不占预算，不占检验机的名额，不阻止别的请求。`job wait` 对它与对运行中的任务一样：等到终态或等待的时限到了为止；时限到了照 M1 的做法返回 `SYSEMBLE_TIMEOUT`，错误的 `details` 写着当时的状态（`{"state": "awaiting_approval"}`），`next` 指向 `sysemble approval list`；对仍在运行的任务，`details.state` 是 `running`，`next` 照 M1（不提批准）（修订 1）。
7. **批准**（`approval.decide`，`decision: approve`）：任务转为 `queued`，随后按留下的参数执行原来的方法；执行时把第 4 条的检查**重做一遍**（等的这段时间里情形可能变了，例如工位被接管了，这时任务按那个错误失败）。等批准的任务就是那个请求自己的任务，不另起子任务：
   - 本来就是任务的（`env.up`）：批准之后，这个任务就是 `env.up` 的任务，任务号不变，结果与没有闸门时 `env.up` 的任务结果完全一样；`job wait <任务号>` 拿到的就是它。
   - 本来是同步的（`env.rm`）：批准之后，这个任务执行 `env.rm`，任务的结果就是 `env.rm` 的回答。执行时工位已经变成只能归档的（它的检查点在等待期间被引用了），照归档做——批准的是删除，归档删得更少——回答里 `archived` 为真。
8. **拒绝**（`decision: deny`）：任务 `failed`，错误 `SYSEMBLE_APPROVAL_DENIED`，带人写的说明（可以没有）。说明原样给 agent 看。
9. **过期**：任务建立时按当时的 `approval_timeout_s` 记下过期的时刻；之后改时限不影响已经在等的。到时没有决定，按拒绝处理，说明是固定的一句“过期”。
10. **撤回**：agent 可以 `job cancel` 一个等批准的任务，任务 `cancelled`。等批准的请求所涉的工位被删除或归档时，任务也 `cancelled`，原因写明。`approval.list` 里这两种都记为 `withdrawn`；批准、拒绝、过期分别是 `approved`、`denied`、`expired`；`state: decided` 列出这四种，`waiting` 只列还在等的。
11. 运行时重启：等批准的任务保持等批准（它们没有在运行，不按 M1 的规矩记为 `interrupted`），过期时刻不变；重启时已经过期的，按第 9 条处理。
12. 每个决定在操作记录里写一行：`actor: user`，`method: approval.decide`，`target` 是任务号，`params_sha256` 是 `approval.decide` 的参数（含决定、说明、`auth`）的摘要。

---

## Q5 待确认队列与确认

审批点的不阻塞用法（0006 D6-5）。

1. **请求确认。** `review.request {env, node, note}`：agent 请人确认工位上的一个节点（任何种类的检查点都行；0006 §4 第 4 条）。不挂起任何东西，立即返回一个确认事项的编号。同一个节点已有未决的事项时返回那一个；已经决定过的节点可以再请求，新建一项。`note` 是 agent 的话，界面上标明“agent 说”。
2. **决定。** `review.decide {review, decision: confirm | reject, note}`，只能由用户调用。节点记下决定、时间、人写的说明；判定与确认是两个独立的标记（D6-3）。一个节点可以被决定多次，最后一次为准，历次都在记录里。
3. **agent 怎么知道。** `env.tree` 的节点带 `review` 字段（未决、确认、驳回，以及人写的说明）；`summary` 加一段“最近的确认与驳回”。驳回之后做什么由 agent 定，工具不恢复、不停机（0006 §4 第 6 条）。
4. **保留。** 被确认或驳回过的检查点，照 0006 §4 第 2 条与被证据引用的一样保留，`env.rm` 只归档；自动回收也不删它们（0006 §7）。
5. **队列。** App 的“待处理”页把等批准的任务（会挡住 agent 的）排在最前，确认事项（不挡）其次，然后是 M1 起就有的那几类。每一项一句话，点开是对比页（Q9）。

---

## Q6 阶段审查：规则与审查包

0006 §8a 的前两层；第三层（交给模型）不在 M4。

1. **审查包**：`review.pack {review}` 或 `{env, node}`，任何调用方都可以用，只读（修订 2：要磁盘变化的是另一个方法 `review.diff`）；已经决定过的事项照样能取（审查包按当时的数据算，不随决定改变）。比较这个节点与**同一条线上最近一个被确认的节点**（没有就是线的起点），给出：
   - 两者之间的操作记录（方法、对象、结果、时间；不含命令输出）；
   - 两个节点各自的判定与结论的原因（没有结论的写明原因）、证据编号；
   - 两份检验定义的摘要是否相同、断言的步数；
   - 第 2 条的规则命中了哪些；
   - 两个节点之间工位磁盘的变化：只有 `review.diff` 才算（会占检验机的名额约 10 秒，0006 §7），算的时候是一个任务，任务的结果是多了 `diff` 的审查包（修订 2）。
   输出是结构化的 JSON；命令行另打成文字。审查包里引自被审查对象的东西（日志、文件名、检验定义里的说明、agent 的 `note`）都标明来源。
2. **规则**（固定的一张表，每条有编号；只读证据清单、节点记录、操作记录与共享目录里文件的元数据，不联网）：

   | 编号 | 命中的条件 |
   |---|---|
   | `fewer-asserts` | 同名的检验定义（证据的 `inputs.check_file` 相同，修订 2），断言的步数比上一个被确认的节点用的少 |
   | `check-changed` | 同名的检验定义（证据的 `inputs.check_file` 相同，修订 2），摘要与上一个被确认的节点用的不同；名字不同的不相比，摘要相同也不算同一份 |
   | `no-verdict` | 这个节点上没有任何判定 |
   | `inconclusive` | 这个节点上最近一次判定没有结论 |
   | `unstable` | 一次判定里 `repeat` 的结果不一致 |
   | `approx-only` | 最近一次判定里有经由读屏识别通过的步骤，而通过的 `assert` 一个也没有（修订 2） |
   | `image-moved` | 判定用的镜像在共享目录里的同一路径上，现在的大小与清单里的不同、或修改时间晚于证据的 `created_at`、或已不是普通文件（只比元数据，不跟随链接，不重算摘要；修订 2） |
   | `dirty-repo` | 打这个节点时仓库有未提交的改动 |

3. **说法的约束**（0006 §8a 不变的约束 1、2）：审查包与界面只写“命中了什么”；一条都没命中时写“这些规则都没有命中，不代表没有问题”。任何地方不出现“已审查”“没有问题”“通过审查”这类话。规则的命中不进证据、不进判定，与工具自己的判定在界面上用不同的样子区分。

---

## Q7 凭据

让 agent 能用私有的代码库、镜像仓库，而**凭据的值不经过 agent 的请求、回答和工具写下的任何东西**。

1. **登记只在 App 里**（`credential.add`，只能由用户调用，要设备主人验证）：名字（守工位名的规则）、种类、允许用于的主机名（一到多个，精确匹配，至多 16 个）。值由 App 的输入框收，直接存进系统钥匙串（每项一个条目，服务名 `tech.sysemble.credential.<名字>`），不写进任何文件。值也在 `credential.add` 的参数里（进程内调用），但这个方法写操作记录时，算 `params_sha256` 用的是**去掉 `value` 之后**的参数（K11 的例外，只此一处：值的摘要也不该留下）。`credential.list` 只给名字、种类、主机、挂在哪些工位上、登记的时刻。
2. **两种**：
   - `ssh`：一把 SSH 私钥。挂上之后，工位里的 SSH 客户端能用它签名（经运行时到工位那条 SSH 连接上的密钥代理转发），**私钥本身从不进入工位**。
   - `token`：一个 HTTPS 口令（例如代码托管站点的访问令牌）。挂上之后，工位里 `git` 的凭据助手向工具要，工具只在主机名匹配时给；值只在那一次 `git` 进程的内存里，工具不把它写到工位的磁盘上。
3. **挂上与摘下**：`credential.attach {env, name}`（agent）走 `credential` 闸门；`credential.detach {env, name}`（agent）不走。工位停机、恢复、重置、删除时自动摘下；`credential.rm` 从所有工位摘下再删。
4. **遮盖**：工具交出去或写下的**一切文字**——每个方法的回答、事件流、任务的日志与结果、证据里的每一个文件、审查包——在离开运行时之前经过同一道遮盖：挂在任何工位上的 `token` 的值原样出现的地方，替换成 `[credential:<名字>]`。这道遮盖在回答的出口与写文件的出口各有一处，不按方法逐个加（逐个加总会漏，例如 `target.exec`、`target.serial`、`target.ui`、`env.inspect`）。它只认原样的值：被编码过（例如 base64）、被拆开、被截断的值认不出来——这一条写进“能做到哪一级”。`ssh` 的私钥从不经过工具的输出，不需要遮盖。
5. **能做到哪一级，如实说**：agent 在工位里有 root。`token` 被用的那一刻在工位的内存里，有心的 agent 拿得到，拿到之后编码一下再输出，遮盖也认不出；`ssh` 的私钥拿不到，但挂着的时候 agent 能用它签任何东西。所以对外的说法是“**凭据不经过 agent 的请求和回答，也不进工具写下的任何记录；工具交出去的文字里原样出现的值会被遮住**”，不是“agent 拿不到”。挂上要批准（默认开），就是为此。
6. 具体做法（转发的通道、凭据助手怎么问到工具）在设计 `0016` 里定，先经 S24 验证。S24 不成立的那一种，M4 不做，本条相应删去。

---

## Q8 基线

0005 §12.3。

1. **在哪**：随 App 发布，在 App 包里的 `Contents/Resources/baselines/<名字>/`；源文件在 `apps/desktop/baselines/`。agent 只能按名字引用，任何方法都不接受基线的路径。`baseline.list`、`baseline.show {name}` 只读。
2. **是什么**（`baseline/v1`）：一个名字、一句说明、若干份 `check/v2` 检验定义，每份有一个在这份基线里唯一的名字。基线里的检验不写被测机的定义，写的是被测机的**名字**；运行时用 agent 那份检验里同名被测机的定义去起（agent 的检验里没有这个名字时，这一份基线检验记为没有结论，原因 `baseline_target_missing`）。
3. **怎么用**：`verify --baseline <名字> --file <检验>`。先照常判定 agent 的检验；不论结果，再逐份判定基线里的检验，每份一次完整的判定、各有证据（同 M3 的矩阵）。任务结果的 `verdict` 仍是 agent 那份检验的判定（意思与 M2 相同）；另加 `baseline` 一项：每份基线检验的判定与证据编号，以及**偏离**的列表——基线检验里每一步不是 `pass`、也不是 `not_run` 的，是一条偏离，编号写作 `<基线检验名>:<步骤序号>`（序号从 1，同证据里的步骤；`repeat` 里同一步只算一条，取最差的）；整份没有判的基线检验记一条 `<基线检验名>:0`（修订 3）。
4. **总的结果**：`baseline.result {job}`（只读）给出这次任务现在的总结果（有了豁免之后，它与任务结果里写定的东西可以不同，这是有意的）——agent 的检验 `pass` 且没有未豁免的偏离才是 `pass`；agent 的检验 `fail`、或有未豁免的、判为 `fail` 的偏离，是 `fail`；其余 `inconclusive`。任务本身的结果写定之后不再改，豁免记在别处，`baseline.result` 每次读时合起来算。
5. **豁免**：`baseline.waive {job, deviation, reason}`（agent）走 `waiver` 闸门（不能关、要设备主人验证），总是返回 `SYSEMBLE_APPROVAL_REQUIRED`。批准之后，这条偏离在 `baseline.result` 里记为已豁免，带 agent 的理由与人写的说明；豁免本身也是操作记录里的一行。豁免只对那一次任务有效。
6. **M4 随附的基线**：一份 `minimal`——到登录提示不超过 300 秒；除了定义里列出的端口，被测机里没有在回环地址之外监听的 TCP 端口（修订 5）；根文件系统上没有全局可写、又没有粘滞位的目录。每一条都先在测试用的云镜像上跑过，写进验收记录。
7. **保护**（D-M4-9）：M4a 里基线只是 App 包里的文件，与 agent 同一个用户改得了，改了不能被发现——对外不说“受保护”，也不说 0005 §12.3 的“agent 可读不可改”。M4b 起，运行时每次读基线之前核对 App 包自己的代码签名（封存的资源包括 `baselines/`）；核对不过返回 `SYSEMBLE_INTEGRITY`，不读。这时才说“受签名保护”，0005 §12.3 的说法才成立。

---

## Q9 界面

全部由主脑设计并完成（M-task-plan §2）。原则照 0007 §2、§6、§7。

1. **待处理**：Q5 第 5 条的顺序。等批准的一项写明是哪一类、哪台工位、agent 原来要做的事（用人话，不贴命令）、等了多久、多久后过期；两个按钮：批准、拒绝（可以写一句说明）。需要设备主人验证的，按下之后先由系统验证。
2. **对比页**：一个节点与上一个被确认的节点（Q6 的审查包就是它的数据）：中间做过的事、两边的判定与原因、两边的画面并排（证据里的最后一帧）、规则命中（用与判定不同的样子）、可选的磁盘变化。底部：确认、驳回。
3. **进展**：M2 的树改成**只画前沿**的分支图（每条线的末端与它最近的里程碑），上方一条状态带：活着的工位，各一格，写谁在控制、正在做什么。被确认、驳回的节点有各自的标记。
4. **工位**：详情里加“正在做什么”的**实时输出**（任务的日志，跟着走）；加一块“穿过边界的东西”：仓库挂成读写还是只读、网络开没开、挂着哪些凭据（只有名字）、有没有被测机。
5. **证据**：新的一页。按工位、镜像、检验、结果、时间、任务筛选（M3 N12 的查询）；一条证据点开：每一步的结果与原因、画面（可放大）、串口记录、输入的摘要、`evidence verify` 的结果。矩阵与二分的任务结果画成表。
6. **记录**：加一行记录链的校验结果（`history verify`，M4b 起包括签名的核对）。
7. **设置**：审批规则（Q4）、凭据（Q7）、等批准的时限。
8. **通知**：有新的等批准事项、任务失败时发系统通知（用户可在设置里关）。通知里只写一句话，不写参数。
9. **菜单栏**：0007 §11 留到 M4 的自绘面板，评估之后决定；评估的结论写进设计，不比原生菜单好就不做。
10. 验收照 0007 §9：每屏浅色、深色，窄、常规、宽三种宽度的截图；只用键盘能完成批准、拒绝、确认、驳回；自动化能验的由独立验收会话验，点按与观感由用户亲手核对。

---

## Q10 正式签名与公证（M4b）

1. App、命令行工具、虚拟机助手都以用户的“Developer ID Application”证书签名，开强化运行时，送 Apple 公证，公证结果钉进发布的包里。证书与私钥只在用户自己的钥匙串里；签名在用户的 Mac 上由 `tools/sign/` 的脚本做，CI 不签名、不碰证书。公证用的凭据由用户自己存进钥匙串（`notarytool` 的存储方式），任何会话都不经手。
2. 权限（entitlements）只给必要的：虚拟机助手照现在的虚拟化权限；App 加 Q11 要的钥匙串访问组；命令行工具**不给**那个访问组（否则 agent 调命令行就能用签名密钥）。具体清单在设计里定，先经 S25、S26 验证。
3. 签名之后 M1 留下的几项亲手核对一起做（`docs/acceptance/M1.md` §9.2）：全新账号上第一次打开不被拦、Dock 上的退出、注销。
4. 签名证书上是用户的法定名字，任何人检查这个 App 都看得到；用户在买账号时已被告知。

---

## Q11 证据保护二级（M4b）

0005 §12.2 的第二级。

1. **密钥**：App 第一次以正式签名运行时，在安全芯片里生成一把 P-256 密钥（`tech.sysemble.chain`），不可导出，访问限定在 App 的钥匙串访问组。运行时用它签名；它只签第 2 条说的那种内容，没有任何方法能让它签别的东西。
2. **封签**：操作记录每满 64 行、每封存一条证据、运行时正常退出时，各追加一行 `method: chain.seal`、`actor: system`，带对“这一行之前的链头摘要与行号”的签名。同时把“最后一次封签的行号与链头摘要”写进一个钥匙串条目（同一访问组，只有 App 能改）。
3. **核对**：`history verify` 由运行时做（它拿得到公钥与那个条目）：每一行封签的签名都要对；钥匙串里记的最后一次封签必须在记录里、行号与摘要对得上——记录被截短到它之前、或者从它之前某一行起被重写，都能发现。记录目录整个不在（或者是空的）而钥匙串条目在：结果是“记录不见了”，写明条目里记的最后一次封签的行号。最后一次封签之后的那些行（至多 63 行，或者运行时异常退出时多一些）仍只是第一级，结果里写明有几行没被封签覆盖。
4. **能做到哪一级**：事后伪造一条完整的、带封签的链做不到了（没有密钥）；删掉整个记录目录与证据目录仍然做得到，但会被发现（钥匙串条目还在）；连钥匙串一起清掉，就回到没有任何记录的状态——那是第三级的事。
5. 未签名的构建（开发时、CI 里）没有这把密钥：`history verify` 照第一级核对，并写明“没有封签”。对外照实际达到的一级说。

---

## Q12 发布闸门（M4b）

1. **发布定义**（`release/v1`，放在共享目录里，`release.run {env, file}`）：要发布的产物（共享目录里的一个文件）、名字与版本、必须用的基线、必须通过的检验定义（一到多份）。
2. **流程**（一个任务）：宿主照 M2 L8 的读法取产物、算摘要；对每份检验与基线照 Q8 判定（不复用以前的证据：要的是对这个摘要的判定）；全部 `pass`（偏离都已豁免——豁免在这个任务里按 Q8 第 5 条另行申请）才往下走，否则任务以那个结果结束、不出现等批准的事项。然后任务进入 `awaiting_approval`（`release` 闸门，不能关，要设备主人验证；过期、拒绝、撤回同 Q4），界面上列出产物的摘要、每份判定与证据、每条豁免。
3. **批准之后**：运行时先按第 2 条的读法再取一次产物、算摘要；与判定时的不同（等批准的时候被换掉了），任务以 `SYSEMBLE_INTEGRITY` 失败，什么都不签。相同，用安全芯片里的另一把密钥（`tech.sysemble.release`）签一份**发布声明**。声明（`release/statement/v1`）是一个 JSON 对象，键排序、紧凑、UTF-8 写成 `statement.json`：产物的名字、版本、摘要，每条证据的编号与摘要，基线的名字与 App 包的签名信息，批准的时间、“由用户在 App 里批准、App 声称经过设备主人验证”，以及签名用的公钥的摘要。签名是对 `statement.json` 的**原样字节**的 ECDSA P-256 SHA-256 签名（DER），写在 `statement.sig`。两者写在 `<SYSEMBLE_HOME>/releases/<编号>/`，并复制一份到共享目录里 agent 在定义里指定的位置。产物本身不改、不签。
4. **信任的来源只有一个**：这台 App 的发布公钥。它的摘要显示在 App 的设置里，可以导出给别人。`release.verify {statement, signature, file, key}`（任何调用方）：不给 `key` 时用这台 App 钥匙串里的那把（回答里写“由这台安装签发”）；给了就只用给的那个公钥文件。声明里记着的公钥摘要只用来比对，从不当作信任的来源；复制到共享目录里的东西也一样。核对：签名对、声明里的公钥摘要与所用的公钥一致、声明里的产物摘要与给定文件一致。
5. 没有开发者账号时（M4a、开发时的构建）`release.run` 返回 `SYSEMBLE_HOST_UNSUPPORTED`，说明“这个构建不能签发布声明”。

---

## Q13 方法表（M4 新增与改动）

名字是契约的一部分；字段以 `crates/sysemble-api` 的类型为准。“用户”一栏为“是”的方法 `requires_user: true`（Q3）。只读一栏为“是”的方法，在用户接管期间仍然回答（K4），不写操作记录。

**接口层面的两处改动：**

- `ErrorBody` 加可选的 `details`（对象；没有时不出现）。M4 里用到它的有三处：`SYSEMBLE_APPROVAL_REQUIRED` 的 `{job, gate}`；`baseline.waive` 遇到已有一个等批准的豁免时，`SYSEMBLE_INVALID_ARGUMENT` 的 `{job}`（下面的失败表）；`job.wait` 时限到了的 `SYSEMBLE_TIMEOUT` 的 `{state}`（修订 1）。
- `JobState` 加 `awaiting_approval`（非终态）。命令行的文字输出照 M1 一律是英文：`job list` 的状态列照写 `awaiting_approval`，`job status` 多一行 `waiting for the user's approval: sysemble approval list`（修订 4）。
- **协议版本升到 2**（K3 的 `v`）。旧的类型对不认识的字段与取值是拒绝的（`ErrorBody` 不收未知字段、`JobState` 是封闭的枚举），旧的命令行读到上面两处会直接出错，所以不让它读到：命令行与运行时同在 App 包里、一起发布（0005 §13），版本不同时照 K3 返回 `SYSEMBLE_VERSION_MISMATCH`，`next` 写明双方的版本——新命令行对旧运行时、旧命令行对新运行时都一样。从 M4 起，凡是旧客户端读不了的接口改动都升协议版本。

| 方法 | 用户 | 只读 | 长任务 | 参数 | 回答 |
|---|---|---|---|---|---|
| `approval.list` | 否 | 是 | 否 | `state`：`waiting`（默认）、`decided`、`all`；`env`；`limit`（默认 50，至多 500） | `approvals`：每项 `job`、`gate`、`method`、`env`、`summary`（工具写的一句话，不含参数原文）、`requested_at`、`expires_at`、`state`（`waiting`、`approved`、`denied`、`expired`、`withdrawn`）、`decided_at`、`note`、`auth` |
| `approval.decide` | 是 | 否 | 否 | `job`；`decision`：`approve`、`deny`；`note`（至多 2000 字符，可以没有）；`auth`：`device_owner` 或 `null` | `job`、`state`（任务的新状态） |
| `gate.get` | 否 | 是 | 否 | 无 | `gates`（五个闸门各是否开着）、`approval_timeout_s`、`source`：`ok`、`defaults`、`changed_outside`（Q4 第 3 条） |
| `gate.set` | 是 | 否 | 否 | `gates`：`{rm, network, credential}` 三个布尔；`approval_timeout_s`；`auth` | 同 `gate.get` |
| `review.request` | 否 | 否 | 否 | `env`（省略时同 M1 的规则取本会话唯一的工位）；`node`（检查点编号）；`note`（至多 2000 字符） | `review`（编号 `r1`、`r2`…）、`env`、`node`、`state: waiting` |
| `review.list` | 否 | 是 | 否 | `state`：`waiting`（默认）、`decided`、`all`；`env` | `reviews`：每项 `review`、`env`、`node`、`requested_at`、`agent_note`、`state`（`waiting`、`confirmed`、`rejected`）、`decided_at`、`note` |
| `review.decide` | 是 | 否 | 否 | `review`；`decision`：`confirm`、`reject`；`note` | `review`、`state` |
| `review.pack` | 否 | 是 | 否 | `review`，或 `env` 加 `node`（二选一） | `pack`（Q6 第 1 条的内容，JSON）（修订 2） |
| `review.diff` | 否 | 否 | 是 | 同 `review.pack` | 任务号；任务的结果是 `pack`，里面多了 `diff`（修订 2） |
| `credential.list` | 否 | 是 | 否 | 无 | `credentials`：每项 `name`、`kind`、`hosts`、`attached_to`、`added_at`；没有值 |
| `credential.add` | 是 | 否 | 否 | `name`；`kind`：`ssh`、`token`；`hosts`；`value`；`auth`（必须是 `device_owner`） | `name`、`kind`、`hosts`（不回显值） |
| `credential.rm` | 是 | 否 | 否 | `name` | `name`、`detached_from` |
| `credential.attach` | 否 | 否 | 否 | `env`；`name` | `env`、`name`、`attached: true`；闸门开着时是 `SYSEMBLE_APPROVAL_REQUIRED` |
| `credential.detach` | 否 | 否 | 否 | `env`；`name` | `env`、`name`、`attached: false` |
| `baseline.list` | 否 | 是 | 否 | 无 | `baselines`：每项 `name`、`description`、`checks`（名字） |
| `baseline.show` | 否 | 是 | 否 | `name` | `name`、`description`、`checks`：每项 `name`、`sha256`、`text` |
| `baseline.result` | 否 | 是 | 否 | `job` | `job`、`own_verdict`、`checks`、`deviations`（每项 `id`、`check`、`step`（整份没有判的为 0，修订 3）、`verdict`、`reason`、`waiver`：`null` 或 `{reason, note, approved_at}`）、`overall` |
| `baseline.waive` | 否 | 否 | 否 | `job`；`deviation`；`reason`（至多 2000 字符） | 总是 `SYSEMBLE_APPROVAL_REQUIRED`（闸门 `waiver`） |
| `verify.run`（改） | 否 | 否 | 是 | 加 `baseline`（名字） | 结果加 `baseline`（Q8 第 3 条） |
| `env.up`、`env.rm`（改） | 否 | 否 | `env.up` 是 | 不变 | 落在闸门上时 `SYSEMBLE_APPROVAL_REQUIRED`（Q4） |
| `evidence.list`（改，修订 4） | 否 | 是 | 否 | 不变 | 每行加 `check_file`：清单里 `inputs.check_file` 的同一个值；M4 之前的证据、清单读不了的为 `null` |
| `env.tree`、`summary`（改） | 否 | 是 | 否 | 不变 | 节点加 `review`（`null` 或 `{review, state, note, decided_at}`）；`summary` 加“最近的确认与驳回”一段 |
| `release.run`（M4b） | 否 | 否 | 是 | `env`；`file` | 任务的结果：`release`（编号）、`statement`、`signature`（共享目录里的路径）、各份判定与证据 |
| `release.list`（M4b） | 否 | 是 | 否 | 无 | `releases`：每项编号、名字、版本、产物摘要、时间 |
| `release.verify`（M4b） | 否 | 是 | 否 | `statement`、`signature`、`file`（共享目录里的路径）；`key`（公钥文件，可以没有） | `valid`、`signed_by`（`this_installation` 或 `given_key`）、`problems` |
| `history.verify`（M4b 改） | 否 | 是 | 否 | 不变 | 加 `seals`：`present`、`last_seal_seq`、`uncovered_lines`、`keychain`（`matches`、`absent`、`record_missing`、`mismatch`） |

**失败时返回什么**（M1 的规则照旧，下面只列新增的情况）：

| 情况 | 涉及的方法 | 返回 |
|---|---|---|
| 从套接字调用“用户”为“是”的方法 | `approval.decide`、`gate.set`、`review.decide`、`credential.add`、`credential.rm` | `USER_IN_CONTROL`（Q3 第 1 条），没有任何效果 |
| 点名的任务、确认事项、凭据、基线、偏离、发布不存在 | 相应的方法 | `NOT_FOUND` |
| 任务不在等批准 | `approval.decide` | `INVALID_ARGUMENT`，写明它现在的状态 |
| 要求设备主人验证的决定没有带 `auth: device_owner` | `approval.decide`（`waiver`、`release` 的批准）、`gate.set`（改松）、`credential.add` | `INVALID_ARGUMENT` |
| 节点不是这台工位的检查点 | `review.request`、`review.pack`、`review.diff` | `NOT_FOUND` |
| `review` 与 `env`+`node` 都给了或都没给 | `review.pack`、`review.diff` | `INVALID_ARGUMENT` |
| 工位已归档 | `review.request`、`credential.attach` | `PROTECTED` |
| 工位不在运行 | `credential.attach` | `NOT_READY`，`next` 指向 `env up` |
| 凭据名已被占用；名字不合规；主机名不合规或多于 16 个；值为空 | `credential.add` | `INVALID_ARGUMENT` |
| 凭据没有挂在这台工位上 | `credential.detach` | `INVALID_ARGUMENT` |
| 任务不是带 `baseline` 的判定 | `baseline.result`、`baseline.waive` | `INVALID_ARGUMENT` |
| 偏离已经豁免过；偏离已有一个等批准的豁免 | `baseline.waive` | `INVALID_ARGUMENT`（后一种在 `details` 里给出那一个任务号） |
| 基线的名字不存在 | `verify.run`（`baseline`）、`baseline.show` | `NOT_FOUND` |
| App 包的签名核对不过（M4b） | 读基线的各个方法 | `INTEGRITY` |
| 用户正接管着这台工位 | `review.request`、`credential.attach`、`credential.detach`、`baseline.waive`（判定所在的工位） | `USER_IN_CONTROL`（K4） |
| 这个构建不能签名 | `release.run` | `HOST_UNSUPPORTED` |
| `state`、`limit`、`decision`、`kind`、时限超出范围 | 相应的方法 | `INVALID_ARGUMENT` |

---

## Q14 验证项

开工之前要先验证的，各自记进 `docs/experiments/`。不成立时照条目里写的退路处理，退路改了本文的就走修订。

| 编号 | 问题 | 不成立时 | 要账号 |
|---|---|---|---|
| S23 | App 进程里能否调起系统的设备主人验证（触控 ID 或口令）；合成的按键能否通过系统的口令框 | 用不了：Q3 第 3 条改为二次确认对话框，Q3 第 4 条照实改写；口令框挡不住合成按键：只写“挡得住触控 ID” | 否 |
| S24 | 经运行时到工位的 SSH 连接转发密钥代理；工位里 `git` 的凭据助手向工具要 `token` 的来回；输出遮盖的开销 | 哪一种不成立，Q7 就去掉哪一种 | 否 |
| S25 | 以正式签名的 App 在安全芯片里生成、使用限定访问组的密钥；同一证书签的、没有那个访问组的命令行工具用不了它 | Q11、Q12 改用钥匙串里的普通密钥，并逐句改写“能做到哪一级”：密钥能不能被导出取决于钥匙串的访问控制；任何拿得到它的程序都能用它签任何东西，不再是“只签链头与声明”；Q15 第 13 条改为验证访问控制挡住了命令行工具 | 是 |
| S26 | App、命令行工具、带虚拟化权限的助手一起公证通过；全新账号上第一次打开不被拦 | 按公证的拒绝原因逐条改，改不了的回到用户 | 是 |
| S27 | 菜单栏的自绘面板（贴着图标的无边框窗口）的激活与键盘 | 不做，保留原生菜单 | 否 |

---

## Q15 测试的分层与验收

| 层 | 用什么 | 进 CI |
|---|---|---|
| 单元 | 闸门规则与规则文件的核对（摘要对、摘要不对、读不出、坏的 JSON、没有记录）、等批准任务的状态机（批准、拒绝、过期、撤回、重启、工位被删）、确认的决定、审查规则（每条一个命中一个不命中）、基线的实例化与偏离与 `baseline.result` 的合算、遮盖（回答与写文件两个出口各一条，值出现在开头、中间、结尾、跨两段输出的各一条） | 是 |
| 协议与内核 | `sysemble-testhost`：下面的方法表，每个新方法与改动至少一条成功、一条失败 | 是 |
| App | `apps/desktop` 的测试：设备主人验证用一个可替换的验证者，替身答“不通过”“取消”时四类决定都不调用运行时 | 是 |
| 界面 | `apps/desktop/ui-tests` 的逻辑测试；截图走 0007 §9 | 逻辑测试是 |
| 真机 | `tools/e2e/runtime_real.sh` 新增 M4 段（编号 `R300` 起）；要账号的条目单列 | 否；默认的一套挂推送前钩子 |

**协议层的方法表**（每行至少这两条；“失败”取 Q13 失败表里这个方法的一种）：

| 方法 | 成功 | 失败 |
|---|---|---|
| `approval.list` | 列出一项等批准的 | `state` 不合规 → `INVALID_ARGUMENT` |
| `approval.decide` | 批准、拒绝各一 | 任务不在等批准 → `INVALID_ARGUMENT`；从套接字 → `USER_IN_CONTROL` |
| `gate.get` | 默认值，`source: defaults` | 规则文件被改过 → `source: changed_outside`（不是错误，但要验） |
| `gate.set` | 改紧不带 `auth` | 改松不带 `auth` → `INVALID_ARGUMENT`；从套接字 → `USER_IN_CONTROL` |
| `review.request` | 对一个检查点 | 节点不存在 → `NOT_FOUND` |
| `review.list` | 列出未决的 | `state` 不合规 → `INVALID_ARGUMENT` |
| `review.decide` | 确认、驳回各一 | 事项不存在 → `NOT_FOUND`；从套接字 → `USER_IN_CONTROL` |
| `review.pack`、`review.diff` | 各一（修订 2） | `review` 与 `env`+`node` 都给 → `INVALID_ARGUMENT` |
| `credential.list` | 列出名字、不含值 | （没有参数）运行时未就绪 → `NOT_READY` |
| `credential.add` | 登记一项 | 名字已占用 → `INVALID_ARGUMENT`；从套接字 → `USER_IN_CONTROL` |
| `credential.rm` | 删掉一项、从工位摘下 | 不存在 → `NOT_FOUND` |
| `credential.attach` | 闸门关时挂上；闸门开时等批准 | 工位不在运行 → `NOT_READY` |
| `credential.detach` | 摘下 | 没挂着 → `INVALID_ARGUMENT` |
| `baseline.list`、`baseline.show` | 列出、读出 `minimal` | 名字不存在 → `NOT_FOUND` |
| `baseline.result` | 合算一次带偏离的 | 任务不是带基线的判定 → `INVALID_ARGUMENT` |
| `baseline.waive` | 返回等批准 | 偏离不存在 → `NOT_FOUND` |
| `verify.run`（`baseline`） | 带 `minimal` | 基线不存在 → `NOT_FOUND` |
| `env.up`、`env.rm`（闸门） | 闸门开时等批准 | 等批准期间工位被接管，批准后 → 任务以 `USER_IN_CONTROL` 失败 |
| `env.tree`、`summary` | 看得到确认的标记 | （只读，失败同 M2） |
| `job.*` | `awaiting_approval` 的列出、等待、撤回 | 对它 `job wait` 的时限到了 → `TIMEOUT`，`details.state` 为 `awaiting_approval`、`next` 指向 `approval list`；对运行中的任务时限到了 → `TIMEOUT`，`details.state` 为 `running`、`next` 不提批准（修订 1） |
| 协议版本 | 现行版本的请求照常（M4 是 2；MH 起是 3，见修订 6） | 更早版本的请求 → `VERSION_MISMATCH`，`next` 写着两个版本 |
| `release.list`（M4b） | 还没签过时是空的；签过一份之后列出那一份 | （只读，没有参数）运行时未就绪 → `NOT_READY` |
| `release.run`、`release.verify`、`history.verify`（M4b） | 见下面的 M4b 条目 | 同左 |

**M4a 的验收条目**（独立验收会全部重做）：

1. 从套接字调 `approval.decide`、`gate.set`、`review.decide`、`credential.add`、`credential.rm` 一律被拒（`SYSEMBLE_USER_IN_CONTROL`），没有任何效果：等批准的任务仍在等、规则文件与钥匙串都没变；测试宿主打开 `trust_client_actor`、在套接字上声明 `actor: user` 也一样被拒。
2. `network` 闸门开着时，`env.up --network on` 返回 `SYSEMBLE_APPROVAL_REQUIRED`，`details.job` 是任务号；批准之后工位起来，`job wait <那个任务号>` 拿到的结果与没有闸门时 `env.up` 的任务结果相同（同一个任务号，没有子任务）；`rm` 闸门开着时 `env.rm` 同样，批准之后任务的结果就是 `env.rm` 的回答（等批准期间工位的检查点被引用了的，批准之后实际是归档，回答里 `archived` 为真）；拒绝时任务失败、带人的说明；过期按拒绝；撤回为 `cancelled`；等批准期间重启运行时，任务仍在等批准、过期时刻不变；对它 `job wait --wait 5` 返回 `SYSEMBLE_TIMEOUT`，`details.state` 为 `awaiting_approval`（修订 1）。
3. 等批准期间用户接管了那台工位，再批准：任务以 `SYSEMBLE_USER_IN_CONTROL` 失败。等批准期间工位被删除：任务 `cancelled`。
4. 在 App 之外改 `policy.json`（改一个字节；删掉；写坏）：重启后三个可关的闸门全开、`gate.get` 的 `source` 是 `changed_outside`、待处理里有那一条；在 App 里重新保存之后恢复为 `ok`。`gate.set` 写的文件的摘要等于那一行记录的 `params_sha256`。
5. 设备主人验证：App 里发出这四类决定的每一个入口都经过验证者（测试逐个入口覆盖，没有只带上 `auth` 字符串而不调验证者的路径）；App 的测试里，验证者替身答“不通过”与“取消”时，批准豁免、批准发布、登记凭据、把规则改松这四类决定都不提交——运行时没有收到请求，操作记录里没有那一行。真机上 S23 的结论写进验收记录；S23 不成立时按 Q3 的退路改写本文之后重验。
6. `review.request` 之后，App 里确认、驳回；`env.tree`、`summary` 里看得到决定与说明；被决定过的检查点在 `env.rm` 之后仍在（工位归档）。
7. 审查规则：造出八条规则各自命中与不命中的情形，`review.pack` 的结果逐条对得上；没有命中时的说法照 Q6 第 3 条。`fewer-asserts` 与 `check-changed` 只在 `inputs.check_file` 相同时相比：文件名不同（不论摘要是否相同）都不命中；一方没有 `check_file`（M4 之前的证据）时写明不比（修订 2）。
8. 凭据（S24 成立的那几种）：挂上要批准；挂上之后工位里用 `ssh` 私钥连一个只认它的服务成功、工位的磁盘上找不到私钥；`token` 用于一个本地的 HTTPS 代码库成功；把值经 `env.exec`、`target.exec`、被测机的串口各输出一次，回答、任务日志、证据里都是 `[credential:<名字>]`；`credential.add` 那一行记录的 `params_sha256` 等于去掉值之后的参数的摘要；摘下之后都不能再用。
9. 基线（读 `baseline.result`，不读任务的结果——任务的结果写定之后不变，豁免只在 `baseline.result` 里合算）：一份 agent 的检验 `pass`、`minimal` 有一条偏离 → `baseline.result` 的 `overall` 不是 `pass`、偏离的编号是 `<检验名>:<步骤序号>`；豁免经批准之后是 `pass`、豁免在 `baseline.result` 与记录里；引用一个 agent 检验里没有的被测机名 → 那一份没有结论，`baseline.result` 里有一条偏离 `<检验名>:0`（`step` 为 0、`verdict` 为 `inconclusive`、`reason` 为 `baseline_target_missing`），`overall` 是 `inconclusive`，豁免这一条（并且别的偏离都已豁免）之后是 `pass`；`repeat` 大于 1 时同一步在几次执行里都失败只算一条（修订 3）。
10. 界面：Q9 的每一屏在浅色、深色与三种宽度下截图；只用键盘完成批准、拒绝、确认、驳回；Q9 第 4 条的“穿过边界的东西”与工位的实际情形一致。
11. 不退步：M1、M2、M3 的真机套件全部通过。

**M4b 的验收条目**（都要开发者账号；M4a 的验收不等它们）：

12. 签名、公证、钉入；在一个全新的 macOS 账号上下载后第一次打开不被拦；M1 §9.2 剩下的几项。
13. 命令行工具（同一证书签名）调不动签名密钥（S25 的结论在发布的构建上重做一遍）。
14. 封签：正常使用之后 `history verify` 通过且没有未覆盖的行（正常退出时）；把记录截短到最后一次封签之前、从中间重写到末尾、换一把自己生成的密钥重签、把整个记录目录删掉——四种都被发现，回答里写明是哪一种。另以 App 之外的程序去改、去删那个钥匙串条目：改不了、删不了的，记下系统怎么拒绝；删得了的（例如用户在“钥匙串访问”里手动删），之后 `history verify` 报 `keychain: absent` 并写明这时只剩第一级。
15. 发布：一个产物在两份检验与 `minimal` 都通过之后，经批准签出声明；`release.verify` 对原文件通过、对改过一个字节的文件不通过、给一把别的公钥不通过；任一判定不通过时不出现等批准事项；判定都通过、在等批准时把产物换掉，批准之后任务以 `SYSEMBLE_INTEGRITY` 失败、没有声明。
16. 改动 App 包里的基线文件之后，`verify --baseline` 返回 `SYSEMBLE_INTEGRITY`。

---

## Q16 本文做出的、需要用户知道的决定

| # | 决定 | 理由 |
|---|---|---|
| D-M4-1 | M4 分两段，要账号的放后一段；前一段不等账号 | 账号的生效时间不由我们定（个人账号一般一两天，也有拖得更久的） |
| D-M4-2 | 人的决定只从 App 进程内来；高风险的几类再加一道设备主人验证 | 与接管同一条可信路径（D6-4）；同一用户的程序能替人点按钮，触控 ID 替不了 |
| D-M4-3 | 审批规则在 App 之外被改，按全开处理 | 改得了、拦不住（0005 §12.2），那就发现之后取最严的 |
| D-M4-4 | 凭据只承诺：不经过 agent 的请求和回答，也不进工具写下的任何记录；工具交出去的文字里原样出现的值会被遮住（编码过、拆开、截断的认不出） | agent 在工位里有 root，用到的那一刻它拿得到；说多了就是假话 |
| D-M4-5 | 基线是另跑的几份检验，用 agent 检验里同名被测机的定义；偏离逐条列出，豁免要人批准且只对那一次有效 | 基线不能依赖 agent 怎么写检验；豁免长期有效等于把基线改了 |
| D-M4-6 | 第二级保护用安全芯片里的密钥给链头封签，并把最后一次封签记在钥匙串里 | 只签不记，截短发现不了；记在钥匙串里，只有正式签名的 App 改得了 |
| D-M4-7 | 发布签的是一份声明，不改、不签产物本身 | 声明说清了“哪个摘要、经过哪些判定、谁批准的”；给产物本身签名（例如安全启动）各有各的格式，不在 M4 |
| D-M4-8 | 阶段审查在 M4 只做规则与审查包；交给模型的那一层之后再做、默认关 | 规则便宜、可复现；模型那一层的价值要到 M6 才量得出来（0006 §8a） |
| D-M4-9 | 基线在 M4a 不声称受保护；到 M4b 由 App 的签名保护之后，0005 §12.3 的“受签名保护、agent 可读不可改”才成立 | 没有正式签名时，App 包里的文件与 agent 同一个用户改得了、改了也发现不了；说“受保护”就是假话 |
| D-M4-10 | 等批准的任务挂在任务里，错误回答带结构化的 `details` | agent 拿任务号不必去拆 `next` 的文字；一个状态管住批准、拒绝、过期、撤回、重启 |

---

## Q17 不在本文范围

- 把审查包交给模型；备选并排挑选。
- 第三级保护；多用户；远端的只追加存储。
- 按 agent、按会话区分的审批规则；审批的委托（让别人批准）。
- 给产物本身签名；软件源；自动更新；Mac App Store。
- Windows、Linux 宿主；MCP、vsock、FUSE。

---

## Q18 修订记录

- **第一版**（2026-12-07）：初稿。
- **第二版**（2026-12-07）：按第一轮独立审阅的 8 条必须改：错误回答加 `details`、`JobState` 加 `awaiting_approval`，写明对旧客户端的意思（Q4 第 4 条、Q13）；`gate.set` 的参数就是整份规则，文件的摘要等于那一行的 `params_sha256`，K11 的意思不变（Q4 第 1、3 条）；等批准的时限放进规则、写明只影响之后的请求（Q4 第 1、9 条）；遮盖改为回答与写文件两个出口各一道，覆盖工具交出去的一切文字，并写明只认原样的值（Q7 第 4、5 条）；Q13 补全每个方法的参数、回答、失败；Q15 加协议层的逐方法表；Q15 加设备主人验证的验收（第 5 条）；Q8 第 7 条与 D-M4-9 写明 M4a 的基线不受保护。采纳的建议：按来源而不按 `actor` 判可信路径（Q3 第 1 条）；`job wait` 对等批准任务的行为（Q4 第 6 条）；规则文件读不出也按全开（Q4 第 3 条）；工位被删时撤回等批准的任务（Q4 第 10 条）；`credential.add` 的记录不含值的摘要（Q7 第 1 条）；偏离的编号与 `baseline.result`（Q8 第 3–5 条）；记录目录整个不在时怎么报（Q11 第 3 条、Q15 第 14 条）；发布声明的格式与唯一的信任来源（Q12 第 3、4 条）；S25 的退路逐句改写（Q14）；说明平台名字照写（开头）。
- **第三版**（2026-12-07）：按第二轮的 4 条必须改：D-M4-4 与 Q7 第 4、5 条一致（Q16）；旧客户端读不了 `details` 与 `awaiting_approval`，不再说“照旧读”，改为协议版本升到 2、版本不同时 `VERSION_MISMATCH`（Q13；Q15 加一行）；等批准的任务就是请求自己的任务，`env.up` 批准后同一个任务号、结果同没有闸门时，`env.rm` 的结果是它的回答，执行时只能归档就归档（Q4 第 7 条，Q15 第 2 条）；协议层表加 `release.list`。采纳的建议：规则文件连 `auth` 一起写是有意的（Q4 第 3 条）；`approval.list` 的状态对应（Q4 第 10 条）；决定过的事项照样能取审查包（Q6 第 1 条）；Q15 第 9 条读 `baseline.result`；签之前再算一次产物的摘要，等批准时被换掉就不签（Q12 第 3 条，Q15 第 15 条）；钥匙串条目被改、被删（Q15 第 14 条）。
- **冻结**（2026-12-07）：第三版经第三轮独立审阅，没有必须改的条目。冻结时采纳了第三轮的五条建议，都只是把已有的规定写得更明白、不改变任何规定：`gate.get` 说明规则文件里的 `auth` 是最后一次保存时的自报（Q4 第 3 条）；`baseline.result` 与任务结果在豁免之后可以不同（Q8 第 4 条）；批准删除之后实际归档的断言（Q15 第 2 条）；发出四类决定的每个入口都经过验证者（Q15 第 5 条）；M4b 的条目都要账号（Q15）。

冻结之后的修订：

- **修订 1**（2026-12-07，待独立复核）：Q4 第 6 条、Q13 的 `details`、Q15 第 2 条与协议层表的 `job.*` 一行。原文写“`job wait` 对它与对运行中的任务一样……时限到了返回当时的状态（`awaiting_approval`）”，前后两半互相矛盾：M1 起 `job wait` 对运行中的任务，时限到了返回的是 `SYSEMBLE_TIMEOUT` 错误，不是一个状态（K8、实现与测试都是这样）。实现审批点时发现。取前一半——与运行中的任务一样，不为等批准的任务另立一种回答——并在错误的 `details` 里写上当时的状态、`next` 指向 `approval list`，这样等批准与仍在运行分得开。这一处 `details` 对所有任务都写（运行中的写 `running`），不只等批准的；`next` 只在 `awaiting_approval` 时指向 `approval list`，运行中的任务照 M1（第一轮复核后补明，Q4 第 6 条与 Q15 协议层表的 `job.*` 一行跟着改）。
- **修订 2**（2026-12-07，待独立复核）：Q6 第 1、2 条，Q13 的方法表与失败表，Q15 的协议层表。实现审查包与规则时发现四处写不下去：
  1. **`review.pack` 带不带 `diff` 是两种方法。** 原文让同一个方法按参数时而只读、时而不只读，时而立即回答、时而返回任务号。M1 起方法表里每个方法的“只读”“长任务”是固定的属性，控制钩子、操作记录、命令行的 `--wait` 与说明都按它走，一个方法做不到按参数变。改为两个方法：`review.pack`（只读、立即回答，参数 `review`，或 `env` 加 `node`，二选一；回答 `pack`）与 `review.diff`（不只读、长任务；参数同上；任务的结果是 `pack`，里面多了 `diff`）。原文对 `review.pack` 带 `diff` 的一切规定改为对 `review.diff` 的规定；命令行 `review pack`、`review diff`。
  2. **“同名的检验定义”的名字从哪来。** 证据清单从 M2 起没有记下检验定义是哪个文件，只有它的摘要（`inputs.check_sha256`）与 `check.yaml` 的副本，所以 `fewer-asserts` 的“同名”无从判断。改为：从 M4 起，证据清单的 `inputs` 加 `check_file`——`verify.run` 的 `file`、`bisect.run` 的检验文件，照调用时的写法（相对于 `/work`）；M4 之前的证据没有这一项。两个节点上同一个 `check_file` 的最近一次判定才拿来比；断言的步数按证据里 `check.yaml` 副本中 `assert` 步骤的个数数。`check-changed` 同样按名字配对；一方没有名字（M4 之前的证据）时这一对不比，审查包写明“没有记下检验定义的文件名，不比”。第一轮复核后补明：Q6 规则表 `check-changed` 一行写上同名的条件（名字不同、摘要相同也不算同一份），Q15 第 7 条加上“名字不同不命中”的验收。
  3. **`approx-only` 照原文永远不会命中。** M2 起的规定是 `assert` 不能由读屏的识别通过（M2 契约 L9 的断言表：只有识别可用时断言“没有结论”，原因 `approximate_only`），所以“通过的断言全部只来自近似的来源”的判定不存在。原文想抓的是“通过只靠识别撑着”。改为：最近一次判定里，有经由读屏识别通过的步骤（`wait` 等到的文字只来自识别），而通过的 `assert` 一个也没有。
  4. **`image-moved` 的修改时间没有记下。** 证据清单记下了输入的大小与摘要，没有判定时文件的修改时间。改为：判定用的镜像（`inputs.files` 里 `role` 为 `image` 的）在共享目录的同一路径上，现在的大小与清单里的不同，或现在的修改时间晚于证据的 `created_at`，或那里已经不是一个普通文件——三者有一就命中。只读元数据，不跟随链接，不重算摘要。二分的证据的输入取自某一步的源目录而不是共享目录本身，这一条对它不比，审查包写明。
- **修订 3**（2026-12-07，待独立复核）：Q8 第 3 条与 Q13 `baseline.result` 一行。偏离的定义是“基线检验里每一步不是 `pass`、也不是 `not_run` 的”，没有判的基线检验（agent 的检验里缺这个被测机名、检验机没起来、中途被取消）一步也没有，照原文没有偏离；agent 的检验 `pass` 时 `baseline.result` 就是 `pass`——一份基线检验根本没判却算通过，与 Q8 第 4 条的用意相反。改为：整份没有判的基线检验记一条偏离，编号 `<基线检验名>:0`（步骤序号 0 表示整份），`verdict` 为 `inconclusive`，`reason` 是没有判的原因（`baseline_target_missing`、L8 的原因、`cancelled`）；它与别的偏离一样可以豁免。同时写明：`repeat` 大于 1 时，同一步在几次执行里都不是 `pass` 也只算一条偏离，结论取最差的（`fail` 先于 `inconclusive`）。第一轮复核后补明：Q15 第 9 条加上 `:0` 偏离、`overall` 与豁免它之后的验收和 `repeat` 的断言，Q13 `baseline.result` 一行写明 `step` 可以是 0。
- **修订 4**（2026-12-08，待独立复核）：Q13 加 `evidence.list` 一行。证据页的列表每条第二行写检验的文件名（Q9 第 5 条，设计 0020 §6），而 `evidence.list` 的每行（M3 N12）只有编号、时间、工位、判定、原因、任务号，页面只能为每一条再取一次清单。改为：每行加 `check_file`，就是清单里 `inputs.check_file`（修订 2）的同一个值；M4 之前的证据、清单读不了的为 `null`。只加一项可空的字段，属协议版本 2 之内。派生的索引（M3 N12）照旧：已经建好的索引里没有这一项的行读作 `null`，直到索引被重建——M4 之前的证据本来就没有这个名字，所以只有在这一版之前、用 M4 第一包留下的证据会少写这一行。同一修订还改 Q13 开头 `awaiting_approval` 的一句：原文让命令行把它“打成‘等你批准’”，而命令行的文字输出从 M1 起一律是英文，照原文会在英文的表里出现一格中文；改为 `job list` 的状态列照写 `awaiting_approval`，`job status` 多一行 `waiting for the user's approval: sysemble approval list`。
- **修订 5**（2026-12-08，待独立复核）：Q8 第 6 条。随附的 `minimal` 在测试用的云镜像（M2 的 Debian 12 云镜像）上第一次跑到判定时（真机段 R322），三份里两份跑不通、一份跑通了。跑不通的两份只改检验的写法，不改条文：`login` 只有起机与等待、没有断言，照 M2 起的规定永远是 `no_assert`，改为等到之后再断言阶段已到登录提示；`world-writable` 以登录用户执行 `find`，读不了的目录让它失败，结论说的是那位用户读不了，不是有没有这种目录，改为登录用户不是 root 时经免口令的 `sudo`。跑通的 `listeners` 列出 53、5355、8080 三个端口。条文“被测机里没有在监听的 TCP 端口”要防的是从外面连得到的服务；只开在回环地址上的连不到，算进来只会让每个用本机域名解析转发的镜像都偏离，让人习惯于豁免。改为：只看不在回环地址（`127.0.0.0/8`、`::1`）上的监听，偏离那一步的输出写出每个这样的地址与端口。53 是不是只开在回环地址上，由改过之后的下一轮输出核对；5355 与 8080 若开在别的地址上，照样是偏离、各自豁免。
- **修订 6**（2026-12-11）：协议版本由 MH 契约升到 3（`docs/plan/MH-contract.md` §0；设计 0021 §3）。原因与 Q13 升到 2 时相同：MH 给已有的方法加字段、给检查点加种类，这些类型对不认识的字段与取值是拒绝的。Q13 里“协议版本升到 2”是 M4 当时的事实，不改；Q15 的那一行改成不写死数字。`v: 2` 的请求现在得到 `VERSION_MISMATCH`。
