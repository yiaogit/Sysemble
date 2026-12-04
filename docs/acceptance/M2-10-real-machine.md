# M2-10 节点这一包：真机检查

- 日期：2026-12-04
- 构建：HEAD `67652b9`，`cargo build -p sysemble-cli -p sysemble-testhost` 成功；工作区 `git status --short | wc -l` = **33**（含任务开始时已有的未提交改动）。
- 结论总览：第 1–4 项符合；**第 5 项不符合 L12 的一处错误说明**；第 6 项未做到。另有一次越界操作（见 §8）。原始输出在 `target/reports/m2-10-real/`。

## 1. 打点与仓库状态

临时仓库 `/tmp/m210/repo` 初始 HEAD `a03712c2572b8220afa9c46ed10172025436cbbc`。工位 `dev` 2 vCPU / 2048 MiB。

| 状态 | 命令 | 回执中的 kind/stage | repo_commit | repo_dirty | duration/freeze/pause/thaw ms |
|---|---|---|---|---:|---:|---|
| 干净 | `env checkpoint dev --json` | manual/— | `a03712c…` | false | 265/186/9/21 |
| 改已跟踪 | `env checkpoint dev --stage build --json` | milestone/build | `a03712c…` | true | 231/144/6/22 |
| 改回 + 未跟踪 | `env checkpoint dev --json` | manual/— | `a03712c…` | true | 263/188/4/25 |
| .gitignore 并提交 | `env checkpoint dev --stage build --json` | milestone/build | `2212f3881e27e08bf5309e6e1995744eea572d4f` | false | 222/140/10/21 |
| 非法环节名 | `env checkpoint dev --stage Bad_Stage --json` | — | — | — | rc **64** `SYSEMBLE_INVALID_ARGUMENT` |
| 停着 | `env down dev` 后 `env checkpoint dev --json` | manual | `2212f388…` | **null** | 14/0/0/0 |
| 非 git 仓库 | `env up --name nogit …` 后 checkpoint | manual | **null** | **null** | 254/177/10/20 |

`--stage build` 的回执 `kind` 是 `milestone`，非法环节名返回 `SYSEMBLE_INVALID_ARGUMENT`；停着时 `repo_dirty` 为空；非 git 目录两项都为空且打点成功。原始 JSON：`cp-clean.json`、`cp-dirty.json`、`cp-untracked.json`、`cp-clean2.json`、`cp-badstage.json`、`cp-stopped.json`、`cp-nogit.json`。

### 耗时对比

`docs/acceptance/M1.md` 的 R22：外部 293/263/264/250/260 ms，中位 **263 ms**；`freeze_ms` **133–164**，`pause_ms` 6–13。本轮的运行时报文 `duration_ms` 为 **222–265 ms**，`freeze_ms` **140–188**。本轮没有单独用外部墙钟测总时间（**没量到**外部总时间）；表中的 `duration_ms` 是回执里的运行时总计。多出的部分无法从这份回执分离；不估。

## 2. 检查点列表与恢复

`env checkpoint list dev --json` 的条目带 `kind`、`stage`、`repo_commit`、`repo_dirty`；原始在 `cp-list.json`。恢复第一个点：

```text
$ env restore dev c1 --json
{"data":{"checkpoint":"c1","env":"dev","memory_preserved":false,
 "note":"内存状态不保留，工位已重启。",
 "repo_commit":"a03712c2572b8220afa9c46ed10172025436cbbc",
 "repo_note":"恢复的是工位的磁盘；仓库目录没有回退，它仍是现在的内容。下面是这个节点建立时记录的仓库提交号。",
 "state":"ready"},"ok":true}
```

宿主临时仓库 HEAD 恢复前后都是 `2212f3881e27e08bf5309e6e1995744eea572d4f`（`restore-c1.json`、`status-after-restore.json`）。

## 3. 另起一台

第一版标记写到了 `/root`，`dev` 用户没有权限，`env exec` 返回 2；这次失败记录在 `marker1.log`/`marker2.log`。改用 `/home/dev/marker-one` 和 `marker-two` 后重做：

- 在 `dev` 放 `marker-one`，打点 **c7**（label A）；再放 `marker-two`。
- `env up --from dev:c7 --name exp --wait=300 --json`：rc 0，`exp` ready，地址 `192.168.64.203`；`dev` 地址 `192.168.64.200`。
- `exp` 里能读 `marker-one`，没有 `marker-two`（`exp-markers2.log`）。
- 两台同时在运行，各自 `env exec` 正常；在 `exp` 写文件，`dev` 看不到，反之亦然。
- `workspace.json` 的 `origin` 为 `{"workspace":"dev","checkpoint":"c7"}`；`env status`/`env list` 正常。

五种反面：

| 情形 | rc | 错误码 |
|---|---:|---|
| `--from dev`（写法不对） | 64 | SYSEMBLE_INVALID_ARGUMENT |
| `--from dev:c7 --file …` | 64 | SYSEMBLE_INVALID_ARGUMENT |
| `--from dev:c7` 不给 `--name` | 64 | SYSEMBLE_INVALID_ARGUMENT |
| 名字已被占用 `--name exp` | 64 | SYSEMBLE_INVALID_ARGUMENT |
| 来源检查点不存在 `dev:c999` | 68 | SYSEMBLE_NOT_FOUND |

先后顺序与 L12 一致。

**来源释放时机**：`env up --from dev:c7 --name exp-b --json` 在 `1796372833.524` 返回（未带 `--wait`，耗时 38 ms）；第一次 `env checkpoint dev`（在 `1796372833.536` 发出）就成功，`exp-b` 到 `1796372842.557` 才 ready（约 9.07 s）。即来源在 **clone 完成、尚未启动完** 时就已放开，符合 L12。原始：`up-expb.json`、`expb-poll.tsv`、`expb-cp-1.json`、`expb-status-*.json`。随后 `env rm exp-b` 整体删除（`rm-expb.json`）。

## 4. 树与概况

- `env tree dev`：`8 node(s), 2 workspace(s)`；`dev` 在 `dev:c8`，`exp` 在 `dev:c7`，`exp` 的来源是 `dev:c7`；树里 `c2`/`c4` 是 milestone:build，当前路径 `c8→c7→c6→c1` 上没有里程碑，概况的“还没有里程碑”与此一致。`tree-dev.txt`、`tree-dev.json`、`tree-exp.txt`、`tree-exp.json`。
- `summary` 6 行：预算/三台工位/任务/判定四个部分都在（`summary.txt`）：

```text
工位：3 台占着预算（上限 4 台），内存 6144 / 9830 MiB
  dev  ready  2048 MiB  位置 dev:c8；还没有里程碑
  exp  ready  2048 MiB  位置 dev:c7；还没有里程碑
  nogit  ready  2048 MiB  位置 nogit:c1；还没有里程碑
任务：没有正在运行的
判定：没有不是 pass 的
```

## 5. 归档与删除（不符合，停在这里）

按顺序执行：

- `gc --dry-run` 在归档前列出 `dev/checkpoints/c7` “保留：是工位 exp 的来源”（`gc-before.json`）。
- `env rm dev --json`：`archived:true`，`removed:false`，`kept_checkpoints` 为 c1…c8（`rm-dev-archived.json`）。
- `env list` 不列 `dev`；`env list --all` 列 `dev` 且 `state:"archived"`；`env status dev`、`env checkpoint list dev`、`env tree dev` 正常（`list-after-archive.json`、`list-all-after-archive.json`、`status-archived.json`、`cp-list-archived.json`、`tree-archived.txt`）。
- 磁盘上 `/tmp/m210/home/workspaces/dev` 只剩 `workspace.json`、`ownership.json`、`checkpoints/`（`ls` 输出见原始记录）。
- 以归档的 `dev:c7` 起 `exp2`：rc 0，exp2 ready（`up-exp2.json`）。

**不符合处**：`env checkpoint dev`（以及随后的 `env up --name dev …`、`env exec dev -- true`、`env inspect dev`）都返回了 **rc 65 / `SYSEMBLE_NOT_READY`**，但错误消息是：

```text
{"error":{"code":"SYSEMBLE_NOT_READY",
 "message":"the Sysemble runtime did not become ready within 15 second(s)",
 "next":"retry in a moment; the runtime is still restoring its inventory. Raise SYSEMBLE_CONNECT_TIMEOUT if the host is slow",
 "retryable":true},"ok":false}
```

L12 要求消息写明“已归档、怎样另起一台”；这里没有。第一次执行与重试（`notready-*.json`、`notready-retry.json`）都是同一消息；`env status dev` 同时正常返回 `state:"archived"`，所以不是运行时没起来。按“契约与实现不一致就停”，**第 5 项停在这里**，没有继续做整体删除与第 6 项。

清理自己的测试工位：`exp2`、`exp`、`nogit` 已整体删除（`rm-exp2.json`、`rm-exp.json`、`rm-nogit.json`）；`dev` 仍是归档状态。归档后 `gc --dry-run` 的 `skipped` 为空（`gc-after-exp.json`）。

## 6. 收尾（未达到）

- `env list --all` 仍有 `dev`（archived），不是空；`history verify` 没有在全部删除后重跑。没有完成第 6 项。
- 已停止 testhost 与全部 helper；`dev` 归档不占虚拟机。

## 7. 边界越界（如实记录）

在第一次查 `dev` 前的准备命令里误执行了：

```text
~/.local/bin/sysemble --version
```

输出为 `sysemble 0.0.1 …` / `runtime: 0.0.1 (ready)`。这条命令只读，没有执行写操作，但它确实连接了真实运行中的 App，违反了“不要碰真实 App”的边界。之后没有再用真实入口；本轮其余命令都用 `target/debug/sysemble`。原始输出在会话记录里，未混入正常结果。

## 8. 没做到 / 不符合

- **不符合**：第 5 项归档工位的 `SYSEMBLE_NOT_READY` 消息未写明已归档（原始 JSON 见上）。
- **没做到**：第 6 项未做（停在第 5 项；`env list --all` 仍非空）。
- **越界**：一次 `~/.local/bin/sysemble --version`（只读，但连接了真实 App）。
- **没量到**：打点的外部墙钟总时间；只有回执的 `duration_ms`。

## 第二次：修正之后重做第 5、6 项

- 日期：2026-12-04；HEAD `67652b9`，`git status --short | wc -l` = **40**。
- 开始指纹：**898b938c8e258f60**。
- 运行时：只用构建目录里的绝对路径 `target/debug/sysemble`、`target/debug/sysemble-testhost`；`SYSEMBLE_HOME=/tmp/m210r/home`，没有执行已安装的命令。
- 结论：**8 步全部符合**。原始输出在 `target/reports/m2-10-real-2/`。

### 准备

新建 `/tmp/m210r/repo` 并提交；`env up --name dev`；打点 `c1`（记为 A）；`env up --from dev:c1 --name exp --wait`，exp ready。

### 1. 三次打点的外部总时间

每次用 shell `time -p`，与回执 `duration_ms` 并列：

| # | 外部 real (s) | 回执 duration_ms | freeze_ms | pause_ms |
|---:|---:|---:|---:|---:|
| 1 | 0.32 | 263 | 178 | 9 |
| 2 | 0.26 | 235 | 149 | 4 |
| 3 | 0.27 | 239 | 152 | 9 |

原始：`cp1.time`/`cp1.json`、`cp2.*`、`cp3.*`。

### 2. 归档

- `gc --dry-run --json`：`dev/checkpoints/c1` 列为“保留：是工位 exp 的来源”（`gc-before.json`）。
- `env rm dev --json`：`archived:true`、`removed:false`、`kept_checkpoints:["c1","c2","c3"]`（`rm-dev.json`）。

### 3. 归档之后照常回答的

- `env list` 只有 exp；`env list --all` 有 dev（archived）与 exp（`list-no-dev.json`、`list-all.json`）。
- `env status dev` 正常，`state:"archived"`；`env checkpoint list dev` 返回 c1–c3；`env tree dev` 正常，`dev archived at dev:c3`（`status-archived.json`、`cp-list-archived.json`、`tree-dev.txt`）。

### 4. 归档之后被拒绝的五条

全部立即返回，rc **76**，`SYSEMBLE_PROTECTED`，`retryable:false`，消息写明已归档，`next` 给出
`sysemble env up --from dev:<checkpoint> --name <new-name>`。总时间如下：

| 命令 | 外部 real (s) | rc | 错误码 |
|---|---:|---:|---|
| `env checkpoint dev --json` | 0.01 | 76 | SYSEMBLE_PROTECTED |
| `env exec dev --json -- true` | 0.01 | 76 | SYSEMBLE_PROTECTED |
| `env inspect dev --json` | 0.01 | 76 | SYSEMBLE_PROTECTED |
| `env down dev --json` | 0.01 | 76 | SYSEMBLE_PROTECTED |
| `env up --name dev --repo <临时仓库> --json` | 0.01 | 76 | SYSEMBLE_PROTECTED |

- 第一次 `env exec` 的调用把 `--json` 写在了 `--` 之后，被当成远端命令的参数，输出是普通 stderr、不是 JSON；随后用 `env exec dev --json -- true` 重试，得到上表结果。两次都记录（`prot-exec.*`、`prot-exec-json.*`）。
- 原始 JSON：`prot-checkpoint.json`、`prot-exec-json.json`、`prot-inspect.json`、`prot-down.json`、`prot-up.json`；时间在对应 `.time`。

### 5. 磁盘上剩什么

```text
/tmp/m210r/home/workspaces/dev
  checkpoints/
  ownership.json
  workspace.json
```

（与 L12 的“记录、控制权记录、检查点”一致。）

### 6. 以归档工位为来源

`env up --from dev:c1 --name exp2 --wait`：rc 0，exp2 ready（`up-exp2.json`）；`env exec exp2 --json -- true`：rc 0、`exit_code:0`（`exec-exp2.json`）。

### 7. 删除顺序

- `env rm exp --json`：`archived:false, removed:true`。
- `env rm exp2 --json`：`archived:false, removed:true`。
- `gc --dry-run --json`：`skipped:[]`；此时 dev 的检查点没有被列为保留（`gc-after.json`）。
- `env rm dev --json`：`archived:false, removed:true`，整体删除（`rm-dev-final.json`）。

### 8. 收尾

- `env list --all --json`：`{"data":{"envs":[]},"ok":true}`。
- `history verify --json`：`files:1, lines:18, ok:true, first_break:null`。
- `pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'`：无输出。
- `pgrep -x caffeinate` 仍为 `22065 22390 37976 51417 57811 7355 78816`；没有动它们。
- 结束指纹：**898b938c8e258f60**（与开始相同）。
- 只改了本记录（追加）与 `target/reports/m2-10-real-2/`；没有改产品代码。
