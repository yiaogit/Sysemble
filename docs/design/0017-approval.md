# 0017 审批点的做法

- 状态：主脑的设计，M4a 的第一个工作包。依据：`docs/plan/M4-contract.md` Q3、Q4、Q13、Q15（已冻结）。本文只定契约没有写到的内部做法；与契约冲突时以契约为准，并回到主脑。

## 1. 要解决的事

契约 Q4 规定了外面看得见的样子：落在开着的闸门上的请求先做完执行前的检查，再变成一个 `awaiting_approval` 的任务；批准之后**同一个任务**按留下的参数执行原来的方法，`env.up` 的任务号不变、结果与没有闸门时一样；拒绝、过期、撤回、工位被删、运行时重启各有规定。本文定三件事：闸门在分发的哪一步拦、等批准的请求存在哪里、批准之后怎么在同一个任务号里执行。

## 2. 在分发的哪一步拦

分发（`server/dispatch.rs`）现在的顺序是：认方法 → 就绪 → 控制钩子 → 参数校验 → 处理函数 → 写操作记录。审批插在“参数校验”与“处理函数”之间：

1. 按来源判 `requires_user`（Q3 第 1 条）放在控制钩子之前：请求从套接字来、方法 `requires_user`，返回 `USER_IN_CONTROL`。进程内入口另有标记，不看 `actor`。
2. 参数校验通过后，问这个方法“这一次要不要过闸门”（`server/approvals.rs` 的 `intercept`）。只有五个方法会答“要”：

| 方法 | 闸门 | 什么时候算 | 在哪一包 |
|---|---|---|---|
| `env.up` | `network` | 合出来的配置里网络是开的（含 `from` 继承来的） | M4a 第一包 |
| `env.rm` | `rm` | `nodes::keep::rm_plan` 算出来是整体删除（只归档时不算） | M4a 第一包 |
| `baseline.waive` | `waiver` | 总是（0019 §4） | M4a 第一包 |
| `credential.attach` | `credential` | 总是 | 随 Q7（凭据）一起做；第一包里 `credential` 闸门只有规则（开关、规则文件、`gate.get`），还没有会落到它上面的方法 |
| `release.run` | `release` | 不在这里：它在判定都通过之后才进入等批准（§5） | M4b |

3. 闸门开着：调这个方法的“只检查”函数（`up_wants_network` 里的 `up_checks`、`rm_would_remove`、`waive_checks`；Q7 的 `attach_checks` 随 Q7）。它与处理函数开头那一段是同一份代码（处理函数先调它，再往下做），所以“执行前的全部检查”不会与真的执行分叉。检查不过，照常返回那个错误，不进入审批。
4. 检查通过：建等批准的任务（§3），返回 `SYSEMBLE_APPROVAL_REQUIRED`，`details: {job, gate}`，`next: sysemble job wait <任务号>`。这一行操作记录照常写，`result` 是那个错误码。

“只检查”的函数不占任何东西（不预约工位、不占预算、不占检验机名额）：等批准的任务不占资源（Q4 第 6 条）。

## 3. 等批准的请求存在哪里

就存在任务里。任务的记录（`jobs/<任务号>/job.json`）加一项 `approval`：

```json
{"gate": "network", "method": "env.up", "params": {...}, "session": "s-…",
 "cwd": "/…", "agent": "…", "summary": "起一台通网的工位 dev",
 "requested_at": "…", "expires_at": "…",
 "decision": null}
```

- `params` 是参数校验之后、规范化的那一份，与操作记录里算 `params_sha256` 的是同一份。
- `summary` 由运行时写，一句话，不贴参数原文（界面与 `approval.list` 用它）。
- `decision` 在决定之后填：`{"by": "user", "decision": "approve" | "deny", "note": "…", "auth": "device_owner" | null, "at": "…"}`；过期填 `{"by": "expiry", …}`；撤回填 `{"by": "agent" | "workspace_removed", …}`。

任务的状态是 `awaiting_approval`。任务的其余字段（`created_at`、`env`、`session`）照常。

**重启。** 运行时恢复任务清单时（`JobManager::recover`），`awaiting_approval` 的任务保持原状，不记为 `interrupted`（Q4 第 11 条）；已经过了 `expires_at` 的，按过期处理。

**过期。** 任务管理器现有的看守循环（每隔一段时间刷新运行中的任务）顺带看等批准的任务，过了 `expires_at` 就按拒绝处理，说明固定为“过期”。精度是那个循环的间隔（秒级），够用。

**同一请求不重复建。** 建之前在等批准的任务里找：同一会话、同一方法、`params` 摘要相同的，返回那一个的任务号（Q4 第 5 条）。

**工位被删或归档。** `env.rm` 与归档完成之后，把涉及那台工位的等批准任务记为 `cancelled`，`decision.by` 是 `workspace_removed`（Q4 第 10 条）。

## 4. 批准之后怎么在同一个任务号里执行

任务管理器现在只有“新建一个任务并起线程”（`spawn_host_job_on`）。加一个“在已有的等批准任务里起线程”（`start_held`）：把状态从 `awaiting_approval` 改成 `queued`，然后与 `spawn_host_job_on` 走同一段起线程、记结果的代码。为此把 `spawn_host_job_on` 拆成“建记录”与“起线程”两段，新建与放行共用后一段。

各方法放行之后跑什么：

- **同步的方法**（`env.rm`、`credential.attach`、`baseline.waive` 的“记下豁免”）：线程里调处理函数本身（它会先重做 §2 第 3 条的检查），回答就是任务的结果；出错就是任务的错误。
- **`env.up`**：`Supervisor::up` 拆成 `up_checks`（只检查）与 `up_start(spec, session, job)`（预约、起线程）。`job` 是 `None` 时照旧新建任务；是等批准的任务号时用 `start_held` 在那个任务里起。放行时先重做 `up_checks`，再 `up_start(…, Some(任务号))`。所以任务号不变，任务的结果就是 `run_up` 的结果，与没有闸门时一样（Q4 第 7 条）。

放行时的检查不过（例如工位在等待期间被接管了）：任务以那个错误 `failed`。

## 5. 发布：任务中途进入等批准

`release.run`（M4b）不是在请求时被拦：它先在任务里判定，全部通过之后任务自己进入 `awaiting_approval`。做法：任务的线程在那一点上写好 `approval`、把状态改成 `awaiting_approval`，然后在一个条件变量上等决定；批准、拒绝、过期、撤回都唤醒它。运行时重启时这个线程没了：恢复时发现一个 `kind` 为 `release.run`、状态 `awaiting_approval` 的任务，它的判定结果已经写在任务里，批准之后从“签名”那一步接着做（签名之前本来就要重新算产物的摘要，Q12 第 3 条）。细节在 M4b 的设计里定。

## 6. 规则文件

`approval::policy`：

- `Policy { gates: {rm, network, credential}, approval_timeout_s, auth }`，就是 `gate.set` 的参数。
- `load(home, oplog)`：读 `policy.json`，算摘要，与操作记录里最后一行 `gate.set` 的 `params_sha256` 比（Q4 第 3 条）。结果是 `Ok(policy)`、`Defaults`、`ChangedOutside`。后两种都给出生效的规则（默认值、全开）。
- 找“最后一行 `gate.set`”：操作记录的派生索引（M3 N12）里按方法查，取最后一条。
- `gate.set` 的处理函数：检查改松要 `auth`（与当前生效的规则比；当前是 `ChangedOutside` 时，任何保存都算“恢复”，改松与否按与全开比），把参数规范的 JSON 写到临时文件、同步、改名，再返回；操作记录由分发照常写。写文件与写记录之间运行时倒下：下次启动时文件的摘要对不上最后一行记录，按全开处理——是更严的一边，可以接受。

## 7. 可信路径的标记

`RequestContext` 加 `origin: Origin::{Socket, InProcess}`。套接字入口恒为 `Socket`；进程内入口（`Runtime::call_in_process`）为 `InProcess`。`requires_user` 的判断看 `origin`，不看 `actor`；`trust_client_actor` 只影响 `actor` 的记法，不影响这个判断。测试宿主要模拟用户的决定，走进程内入口：测试构建里给测试宿主开一个只在测试构建里编进去的进程内调用口（`#[cfg(any(test, feature = "test-host"))]`）。

## 8. 测试

单元：闸门判断（五个方法、开与关、`env.rm` 删除与归档）；规则文件的五种情形；等批准任务的建立、重复请求、批准、拒绝、过期、撤回、工位删除、重启后仍在、重启时已过期。协议层照 Q15 的表。`env.up` 放行之后任务号不变、结果与没有闸门时逐字段相同（对同一份参数各跑一次比较）。
