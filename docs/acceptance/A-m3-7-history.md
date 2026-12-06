# M3-7（历史与证据索引）独立验收

- 起点：提交 `c5fd939`；13 个被验文件指纹 `654eb0956622381631a883801d50c4b63245d30a615e58f2ad38da658889a43d`。
- 终点：同一提交；同一份文件指纹仍是 `654eb0956622381631a883801d50c4b63245d30a615e58f2ad38da658889a43d`。
- 构建目录 `/tmp/a37-target`；临时数据 `/tmp/a37`；只写了本记录。

## 结论

**不可推送。** 按月跳过、增量快照、派生索引的主体、筛选、性能、接口与检查都成立；但有两处必须改：**外部把日志文件改成同样长度**时增量快照不会发现（会拿旧快照回答）；**清单读不了的证据仍能被 `verdict` 选中**，而 N12 只允许它被 `workspace`、`job`、`since`、`until` 选中。

## 逐条核对

### 1. 按月跳过

- `history.query` 先按 `since`/`until` 算出月份，再用文件名 `YYYY-MM` 比较整月；范围外的整月文件 `continue`，不读（`oplog/read.rs:19-45`）。
- 不是 `YYYY-MM.jsonl` 的 `.jsonl` 文件照读；`until` 用 `timestamp > threshold` 排除，所以边界包含（`read.rs:88-91`）。
- `result` 的 `ok` / `error` 用 `(record.result == "ok") != want_ok`，与“error 指不是 ok”一致（`read.rs:93-98`）。
- `history.verify` 从 `list_files` 的全部文件逐行重算，没有月份跳过（`read.rs:126-...`）。
- 现有测试 `oplog/tests.rs` 里的跨月/`until`/`result` 用例全过；全包测试 1288/0/4。
- **小问题**：`is_month_file`（`oplog/mod.rs:500`）只检查 `YYYY-MM` 的形状，不检查月份是否 01–12；`2026-99.jsonl` 会被当成月份文件，可能被跳过。建议改成真正的年月校验。这一条不是主要失败，列为建议。

### 2. 增量维护

- 打开时 `derive_from_files` 扫一遍，之后 `append` 成功后在同一把锁里更新 `Arc` 快照；`registered_evidence` / `last_not_pass` 不再重扫（`oplog/mod.rs:376-433`）。
- 打开时记录读不通 → `derived: None`，读的一方得到“未知”，不是空（`derive_from_files` 的 `?`）。
- **必须改**：`still_matches`（`oplog/mod.rs:401-433`）只比较文件个数与每个文件的**长度**。外部把某个日志文件改成**同样的长度**（改一行、换一段、删一行再补一行）不会被发现，随后 `registered_evidence` 与 `last_not_pass` 会拿旧快照回答；`summary` 也会拿旧快照。长度变化会被当成未知，但同样长度的修改不会。N12 要求“记录本身是唯一依据”，这里会让答案依赖一份已经过时的快照。
- 任务书说“外部改动日志文件之后的处理（报告说当作未知、不重扫）是否会导致错的回答”；**会**。要么在 `still_matches` 里再核对内容摘要/修改时间（并接受重扫或读文件的代价），要么退回到“外部改动一律未知”的更强检查（例如每次读之前核对每行链尾/摘要）。只比较长度不够。

### 3. 派生索引

- `index/evidence.jsonl` 的字段与 N12 对得上：`id`、`seal_seq`、`at`、`created_at`、`workspace`、`verdict`、`reason`、`check_sha256`、`inputs`、`images`、`job`、`matrix`、`bisect`、`problem`（`evidence/index.rs:19-44`）。
- 启动/筛选前 `sync`：逐行解析，`id` 与 `seal_seq` 的顺序与条数都与链上登记一致才用；否则从头重建，先写临时文件再改名（`index.rs:70-126`）。
- 删除、写坏一行、少一行、多一行、顺序变化都有测试，且重建结果与从头派生相同（`evidence/tests.rs` 的 `index_rebuilds_after_deletion_corruption_short_extra_and_order_changes`）。
- 登记成功后 `append`：索引未加载或写入失败时只标 `dirty`、下一次 `sync` 重建，不影响判定（`index.rs:143-158`）。
- **不是依据**：`evidence.verify`、`evidence.get`、`gc` 的引用、`evidence.list` 无筛选路径都走 `registrations`/`EvidenceStore::list`，不读索引（`evidence/mod.rs:75`、`366`、`448`、`608`；`gc` 走 `evidence_links`）。`evidence.list` 只有在带条件时才走 `list_filtered` → 索引，符合设计。
- `images` 只收清单里 `role` 为 `image` 或 `disk` 的输入；`inputs` 收全部输入的摘要；私钥与 `copy` 的 `src` 不会进 `images`（`index.rs:250-270`）。**对。**
- `IndexEntry` 新加的 `reason`/`created_at` 没有 serde 默认值，旧格式索引解析失败即重建；补做要求如此。**对。**
- `matrix`/`bisect` 只留 `job`/`cell`/`commit`；与 N12 一致。

### 4. 筛选

- 各条件同时成立：`workspace`、`verdict`、`job` 精确；`image`/`check` 至少 12 位十六进制前缀；`since`/`until` 含边界；`limit` 取满足条件的最后 N 条后按原顺序输出（`index.rs:161-219`）。
- 前缀短于 12 位或非十六进制 → `INVALID_ARGUMENT`；有测试。
- 有筛选与不筛的每一条逐字段相等：补做的测试覆盖 `reason` 不为空、清单读不了（`problem`）的条目；全过。
- 无筛选时走 M2 的 `EvidenceStore::list`，不经过索引；现有兼容测试全过。
- **必须改**：清单读不了的条目在 `IndexEntry` 里带着从链上读到的 `verdict`（`index.rs:309-325`），`list` 的 `verdict` 条件不看 `problem`（`index.rs:185-193`），所以 `evidence.list --verdict pass` 能选中一个清单读不了、只有链上 `verdict=pass` 的条目。N12 明确说这种条目只能被 `workspace`、`job`、`since`、`until` 选中；`verdict` 不在内。必须在 `problem.is_some()` 时把 `verdict`（以及 `image`/`check`）排除，或让 `verdict` 条件只作用于清单可读的条目。
- **小问题**：`dispatch.rs:333-340` 把“没有条件且 `limit == 100`”当作无筛选；用户显式写 `--limit 100` 与默认相同，无法区分。如果证据超过 100 条，显式 `--limit 100` 会返回全部而不是 100。建议把“是否给了 `limit`”与默认值分开（参数类型里加一个“显式”标记），或让无筛选也尊重 100 的默认上限，并在契约里说明与 M2“全部”的关系。现在 N12 同时写了“默认 100”与“不给条件时与 M2 相同（全部）”，这两句在 100 条以上有冲突；实现选了后者。
- `image`/`check` 前缀过滤对 `problem` 条目自然为空，符合 N12。

### 5. 性能

在本机、自己的构建目录重跑：

- `M3_7_RECORDS=1000000`（默认 1 万证据）：`query=172.3ms`、`summary=3.1ms`、`list=3.0ms`、`rebuild=1080.3ms`、`last_not_pass=1.1ms`、`index_sync=1071.5ms`、`open=5694.3ms`。
- `M3_7_RECORDS=100000`：`query=16.9ms`、`summary=0.1ms`、`list=2.4ms`、`rebuild=1045.8ms`、`last_not_pass=0.2ms`。

对照 N12：

| 目标 | 实测 | 结论 |
|---|---|---|
| 100 万条查最近 15 天 ≤0.2 s | 172.3 ms | **达到** |
| `summary` ≤0.1 s | 3.1 ms | **达到** |
| 读证据 10 万 vs 100 万差 <10 ms | 2.4 vs 3.0 ms，差 0.6 ms | **达到** |
| 1 万证据带条件列表 ≤0.2 s | 3.0 ms | **达到** |
| 索引重建 1 万证据 ≤30 s | 1080.3 ms | **达到** |

`open=5.7 s` 与 `index_sync=1.07 s` 不是 N12 的目标，但会在每次启动/筛选时出现；没有超出任务书的目标，记录在案。

### 6. 接口

- `spec/api/v1.json` 与导出结果逐字节相同：导出结果与提交的接口文件逐字节比较退出 0。
- `history.query` 的新参数：`--until T`（含这一刻）、`--result ok|error`；`evidence.list` 的 `--workspace`、`--verdict`、`--image`、`--check`、`--job`、`--since`、`--until`、`--limit`。命令行帮助里的文字与契约一致；`evidence list` 的帮助写明默认 100、上限 1000，`history` 写明 1–1000、默认 100。
- `EvidenceSummary` 的字段没有变；有筛选时补齐 `reason`/`created_at` 后与不筛逐字段相等。

### 7. 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0（另一个会话的工位代码也在工作区里，但这次没有因它失败） |
| 接口包 + 运行时包测试 | **通过**，915 passed / 0 failed / 4 ignored |
| 全工作区测试 | **通过**，1288 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

## 必须改

1. **外部同样长度的日志改动不会被发现，增量快照会给出旧答案**（`oplog/mod.rs:401`）。
2. **清单读不了的证据仍能被 `verdict` 选中**（`evidence/index.rs:185`、`309`），违反 N12 的“只能被 workspace/job/since/until 选中”。

## 建议

- `is_month_file` 校验月份 01–12，避免 `2026-99.jsonl` 被当成月份文件跳过。
- 区分“显式 `--limit 100`”与默认；说明无筛选时是“全部”还是“最多 100”。
- `index` 的“追加一行”实际是整份重写；1 万条约 1.07 秒，可接受，但每次登记都重写整个索引；建议在记录里写明这是有意的简单实现，或改成真正追加并在启动时核对。
- `open=5.7 s` 在 100 万条时是启动成本；如果以后要更快，可把“只读到最后一行”与“全量派生”分开，但这不是 N12 的目标。

## 确认没问题

- 按月跳过、`until` 含边界、非月份文件照读、`history.verify` 全量重算。
- 索引的字段、启动核对、删除/损坏/少行/多行/顺序变化重建、追加失败标记、无筛选与 M2 相同。
- 索引不是依据：验证、取证据、gc 引用、无筛选列表都走登记快照或清单。
- 有筛选与不筛逐字段相等（补做的测试覆盖 `reason`/`problem`）。
- 性能五项全部达到 N12 目标。
- 接口导出、命令行帮助、错误码（前缀太短/非十六进制）与契约一致。

## 第二轮

- 起点指纹：`ef1908bc4fa1630050ad1f17221db1ac311e3ac5ee4314c45ac4c25a38776390`（13 个文件）。
- 终点指纹：同值；被验文件没有被测试改动。
- 构建目录 `/tmp/a37b-target`；只写了本记录。

### 结论

**不可推送。** 两条必须改与两条建议的**行为**都改到位，第一轮成立的部分也没有被改坏；但 `evidence list --help` 仍写“默认 100”，而不给条件时实际列全部（101 条就是 101 条），与这次的决定和实际行为不符。这是用户可见的接口说明错误，必须改。

### 两条必须改

1. **同长度外部改动：到位。** `oplog/mod.rs:412-431` 的 `still_matches` 现在逐文件比较长度、修改时间（纳秒）、设备号与 inode；`append` 成功后也更新这份戳（`oplog/mod.rs:352-360`）。测试 `same_length_external_changes_are_not_answered_from_the_old_snapshot`（`oplog/tests.rs:629-688`）做了两件：
   - 同一文件同长度改一个字节并改 mtime → `registered_evidence()` 返回 `None`；
   - 同长度换一个文件（inode 变）→ 也返回 `None`。
   不再拿旧快照回答。
   - 仍可改的空间：如果外部改动同时把 mtime 恢复原值、且 inode 不变，戳不会变。这不是这次要求的两个反例；建议在文档里写明“mtime 与 inode 不变的同长度改动不在检测范围”，或再加内容摘要。**列为建议。**
2. **清单读不了的证据与 `verdict`：到位。** `evidence/index.rs:185-195` 先判断 `problem.is_some()` 且给了 `verdict`/`image`/`check` 中任一条件，直接不匹配；`workspace`、`job`、`since`、`until` 仍可选中。测试 `index_is_derived_filterable_and_problem_rows_only_match_chain_fields` 增加了 `--verdict pass` 不选 `problem` 行、`--workspace` 选中的断言（`evidence/tests.rs:692-700`）。**对。**

### 两条建议的改法

- **101 条证据**：`EvidenceListParams.limit` 改成 `Option<u32>`（`evidence.rs:297`）；`dispatch.rs:333-340` 用 `params.limit.is_some()` 判断是否有筛选；`list_filtered` 对 `None` 取 100（`index.rs:217`）。测试 `explicit_limit_is_not_treated_as_no_filter`（`evidence/tests.rs:824-853`）在 101 条下断言：无筛选 101 条，显式 `limit=100` 100 条。**行为对。**
- **月份文件名**：`is_month_file`（`oplog/mod.rs:520-531`）现在把 `5..7` 解析成 1–12；`2026-00`、`2026-13`、`2026-99` 都不是月份文件。测试 `month_file_names_must_name_a_real_month`。**对。**
- **但接口说明没跟上**：`registry.rs:233-245` 的 `--limit` 帮助仍是“最多返回多少条（默认 100，上限 1000）”。实际不给 `--limit` 时是“列全部”，只有显式给（含 100）才是“最近 N 条”。这与这次用户决定、以及测试的 101/100 行为相反。**必须改**：帮助写成“不给时列全部；给了才取最近 N 条（100 是上限内的一个取值）”，或在契约里把 `limit` 改成“缺省不截取”。

### 第一轮成立的部分

- **筛选与不筛逐字段相等**：补做的 `reason`/`created_at` 测试仍过；`problem` 行在 `workspace` 下与不筛相等。
- **索引重建**：删除、坏行、少行、多行、顺序变化仍能重建；`old_index_format_is_rebuilt` 也过。
- **`history.verify`**：仍逐行重算，不读索引；相关测试与全量测试通过。
- **索引不是依据**：`evidence.get`/`evidence.verify`/`gc` 引用/无筛选列表仍走登记或清单，不读索引。
- **按月跳过、`until` 含边界、`result`**：全量测试通过。

### 性能（查询路径被 `is_month_file` 与快照戳碰到，重跑）

自建目录 `/tmp/a37b-target`：

- 100 万条记录、1 万证据：`query=170.1ms`、`summary=1.7ms`、`list=3.1ms`、`rebuild=1067.6ms`、`last_not_pass=1.6ms`、`index_sync=1089.0ms`、`open=5613.0ms`。
- 10 万条记录：`query=16.8ms`、`summary=0.1ms`、`list=2.2ms`、`rebuild=1071.9ms`。
- 读证据 10 万与 100 万差 **0.9 ms**（3.1−2.2），<10 ms。
- 15 天查询 170.1 ms ≤0.2 s；`summary` 1.7 ms ≤0.1 s；带条件列表 3.1 ms ≤0.2 s；重建 1.07 s ≤30 s。**N12 五项仍达到。**

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 接口包 + 运行时包测试 | **通过**，919 passed / 0 failed / 4 ignored |
| 全工作区测试 | **通过**，1292 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

1. **`evidence list --help` 的 `--limit` 说明仍写“默认 100”，与“不给条件列全部、显式才截取”的实际行为和这次决定不符**（接口的 `registry.rs:233-245`）。改说明，或把契约的 `limit` 改成“缺省不截取”，二者取一致。

### 建议

- 在文档里写明“同长度且 mtime、inode 都不变的改动不在检测范围”，或把内容摘要加入戳。
- `summary` 的 1.7 ms 与第一轮的 0.1 ms 有差异，但都远低于 0.1 s；确认是测量波动即可，不是退化。
- `limit` 的 API 类型从 `u32` 改成 `Option<u32>` 是对外形状变化，建议在推送说明里写清“不给=全部，给=最近 N 条”。

## 第三轮

- 起点指纹：`e3e71e14dccc89d154c698c4e8a4637fdddfa3cbcc1d7da5dddc58c532b9da00`（13 个文件）。
- 终点指纹：同值；被验文件没有被测试改动。
- 构建目录 `/tmp/a37c-target`；临时数据 `/tmp`；只写了本记录。

### 结论

**可以推送。** 帮助文字已经与实际行为一致；接口导出一致；`oplog` 只多了注释；第二轮成立的测试仍全过。

### 1. `evidence list --help`

用自建目录里的二进制（绝对路径）跑，数据目录环境变量与 `HOME` 都指到 `/tmp` 下；原文：

```text
usage: <工具> evidence list [--workspace <W>] [--verdict <V>] [--image <H>] [--check <H>] [--job <J>] [--since <T>] [--until <T>] [--limit <K>]

  --limit <K>         最多返回多少条（1–1000）；给了别的筛选条件而不给它时取最近 100 条；什么条件都不给时列出全部
```

- “什么条件都不给时列出全部”对应 `limit` 缺省时 `dispatch` 走无筛选路径；
- “给了别的筛选条件而不给它时取最近 100 条”对应 `limit` 缺省但其他条件存在时走索引、`unwrap_or(100)`；
- “1–1000”对应 API 的 `range`；
- 没有“默认 100”与“全部”并存的矛盾。
- 另外检查了 `CLI_EVIDENCE_LIST` 的 `default` 字段：它只用于帮助样例，命令行客户端不会把用户没给的默认值发出去（`registry_cli.rs` 的约定与 `help.rs` 的输出都如此）；实际请求里 `limit` 仍是缺省。

### 2. 接口导出

`spec/api/v1.json` 里有这一句原文：“给了别的筛选条件而不给它时取最近 100 条；什么条件都不给时列出全部”。接口导出比对退出 **0**，说明登记表与导出文件逐字节一致。

### 3. 变更范围

本轮工作区里，13 个被验文件的修改时间分成三组：

- `registry.rs`、`oplog/mod.rs`、`spec/api/v1.json`：14:38（本轮三处）；
- 其余 10 个：12:52–14:16（上一轮及更早）。

版本控制差异对这 13 个文件都有内容（它们相对 HEAD 都是这一包的改动），但本轮没有写其中任何一个；`oplog/mod.rs` 只增加了这段注释：

```text
/// The snapshot stamp is length, modification time (nanoseconds), device
/// number and inode. An external change that restores the length, the
/// modification time and the inode cannot be seen here; `history.verify`
/// re-reading the chain is the backstop for that case.
```

没有代码、测试断言或接口形状的改动。

### 4. 第二轮成立项

- 格式化、全工作区静态检查、全工作区测试、接口导出都比对通过。
- 全工作区测试 **1292 passed / 0 failed / 4 ignored**，与第二轮相同。
- 同长度外部改动、`problem` 行只被链上条件选中、101/100 的 `limit`、月份文件名 01–12、索引重建、筛选与不筛逐字段相等、`history.verify` 全量，相关测试都在这次全量里通过。
- 没有重跑性能：本轮只改帮助文字、导出文件和注释，没有碰到查询、索引或快照戳的计算路径；第二轮的 100 万/10 万数字仍然有效。

### 检查

| 检查 | 结果 |
|---|---|
| 格式化 | **通过**，退出 0 |
| 全工作区静态检查（警告即错误） | **通过**，退出 0 |
| 全工作区测试 | **通过**，1292 passed / 0 failed / 4 ignored |
| 接口导出比对 | **通过**，退出 0 |

### 必须改

**没有。**

### 建议

- 无需再改。若以后要检测“同长度、mtime 与 inode 都被还原”的改动，只能在快照戳里加内容摘要；现在已由 `history.verify` 逐行重算兜底，并在注释里写明。
