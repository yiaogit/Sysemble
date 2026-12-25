# 0019 基线的做法

- 状态：主脑的设计，M4a 的第三个工作包。依据：`docs/plan/M4-contract.md` Q8、Q4（`waiver` 闸门）、Q13 的方法表与失败表、Q15 第 9 条（已冻结）。本文只定契约没有写到的内部做法；与契约冲突时以契约为准，并回到主脑。M4a 的基线不受保护（Q8 第 7 条），对签名的核对是 M4b 的事。

## 1. 文件

源文件在 `apps/desktop/baselines/<名字>/`，随 App 打进 `Contents/Resources/baselines/<名字>/`：

- `baseline.yaml`：`apiVersion: sysemble.dev/baseline/v1`、`name`（同目录名，照工位名的规则）、`description`（一句话）、`checks`（检验名的列表，顺序即判定的顺序；检验名照工位名的规则，在这份基线里唯一）。
- `checks/<检验名>.yaml`：一份 `check/v2` 检验定义，只有一处不同：`targets` 是被测机**名字**的列表，不是名字到定义路径的表（Q8 第 2 条）。其余（`steps`、`repeat`、`networks`）照 `check/v2`；不许写 `matrix`（基线检验是一次判定）。

运行时找基线的目录：监督者配置里的 `baselines`。App 里是资源目录下的 `baselines/`（`engine/vm/bundle/package-macos.sh` 把 `apps/desktop/baselines` 整个拷进去，缺了就不打包）；开发与测试由配置直接给。读的时候逐份检查：`apiVersion`、名字与目录一致、检验名合规则且不重复、每份是 `check/v2`、`targets` 是名字的列表、没有 `matrix`、步骤里点名的被测机都在 `targets` 里、换上路径之后能解析成检验定义；任何一处不对，这份基线就是坏的（`SYSEMBLE_INTERNAL`），`baseline.list` 不列它。agent 只能给名字，名字照工位名的规则校验，任何方法都不收路径（Q8 第 1 条）。

`baseline.show` 的 `checks[].text` 是 `checks/<检验名>.yaml` 的原文，`sha256` 是它的摘要。

## 2. 实例化

判定一份基线检验之前，把它的 `targets` 列表换成表：每个名字对应 agent 那份检验里同名被测机的定义路径（`check/v1` 的那一台叫 `main`）。换好的定义序列化成文字，就是这一份判定的检验定义：证据里的 `check.yaml` 是它，`check_sha256` 是它的摘要，`check_file` 不写（那是 agent 调用时给的文件名，Q6 修订 2）。被测机定义的文字与读到的内容直接用 agent 那次判定读到的（同一份 `Plan` 里的），不再读一遍。

被测机定义里写着它接在哪些网络上（`target/v2` 的 `networks`），网络的子网却由检验声明；基线不知道 agent 给网络起的名字，所以借来的被测机接在哪些网络上，这些网络在 agent 那份检验里的声明就跟着一起放进实例化后的 `networks`。基线检验自己也声明了同名网络的，两份必须一样：借来的被测机是照 agent 的子网配的，换一个子网它就连不上，所以子网不同时整次判定在开始前被拒（`INVALID_ARGUMENT`，与被测机对不上检验时同一种报法），不替谁选。只放借来的被测机用到的网络，agent 检验里别的网络不带。

agent 的检验里没有某个名字：这一份不起检验机，判定记为 `inconclusive`、原因 `baseline_target_missing`，没有证据（没有起来过的检验机就没有可以封存的东西，同 L8 对“检验机没起来”的规定）。整份没有判的基线检验怎么算偏离见 §3 与契约修订 3。

## 3. 怎么跑

`verify.run` 加参数 `baseline`（名字）。开始之前就读出基线、逐份实例化；名字不存在 `NOT_FOUND`，文件坏了 `INTERNAL`（基线是随 App 发的，坏了是工具的问题）。

任务里：先照常判定 agent 的检验（`verdict_of`，原样）。不论结果，再逐份判定基线检验；每份一次完整的判定（取输入、检验机、执行、证据），与矩阵的一格一样。基线检验不另打存档点：来源是 agent 那次判定的存档点（`EvidenceOrigin` 相同）。每份基线检验的证据清单带 `baseline: {job, name, check}`（M4 起的可选项），任务结果加 `baseline`：

```
baseline: {
  name,
  checks: [{name, verdict, reason, evidence}],
  deviations: [{id: "<检验名>:<步骤序号>", check, step, verdict, reason}]
}
```

偏离：基线检验每一次执行里，每一步不是 `pass`、也不是因为没轮到而 `not_run` 的，是一条偏离；`repeat` 大于 1 时同一步只算一条（取最差的：`fail` 先于 `inconclusive`）。

整份没有判的基线检验（缺被测机 `baseline_target_missing`；检验机没起来，原因照 L8；agent 的检验之后被取消，余下的各份原因 `cancelled`）没有步骤，照原文的定义一条偏离也没有，agent 的检验又 `pass` 时总的结果会是 `pass`——一份基线检验根本没判却算通过。修订 3 补上：这样的一份记一条偏离，编号 `<检验名>:0`，结论 `inconclusive`、原因同上；它可以照常豁免。

## 4. 合算与豁免

`baseline.result {job}` 每次读都重新合算：任务结果里的 `baseline` 一项 + 这个任务的豁免。豁免存在 `<home>/baselines/waivers/<任务号>.json`（每条偏离一项：agent 的理由、人写的说明、批准时刻、那个等批准的任务号），写文件用临时文件再改名。总的结果照 Q8 第 4 条。

`baseline.waive {job, deviation, reason}`：先查（任务在、是带 `baseline` 的判定、偏离在、没豁免过、没有一个等批准的豁免），再走 `waiver` 闸门——不能关，所以总是 `APPROVAL_REQUIRED`。等批准的就是这次请求自己的任务（0017）。批准要设备主人（`auth: device_owner`，与发布一样，0017 已有的检查）。批准之后：写豁免，任务结果 `{job, deviation, waived: true}`。拒绝、过期、撤回照 0017。判定所在的工位正被用户接管时，`baseline.waive` 在入口就 `USER_IN_CONTROL`（Q13 失败表），批准时再查一次（同 `env.up`）。

## 5. 随附的 `minimal`

三份检验，都只用一台被测机 `main`：

1. `login`：起机，等到登录提示，时限 300 秒；再断言阶段已到登录提示（没有断言的检验没有结论，`no_assert`）。
2. `listeners`：起机、等到登录提示后，在被测机里列出正在监听的 TCP 端口，去掉检验里写明允许的（22）与只开在回环地址（`127.0.0.0/8`、`::1`）上的，剩下的应当为空；不为空时输出就是每个剩下的地址与端口（契约修订 5）。
3. `world-writable`：起机、等到登录提示后，在根文件系统上找全局可写又没有粘滞位的目录，应当没有。只有 root 看得到每个目录：登录用户不是 root 时经 `sudo -n`，不允许时那一步失败，输出里是 `sudo` 的话。整条命令写在 `sh -c '…'` 里（2026-12-24 改）：登录 shell 是 zsh 时不拆分没有引号的变量，原来的写法以 127 退出；找什么、期望什么都没有变。

第 2、3 份要被测机能登录执行命令（定义里有 `access`），第 3 份还要登录用户是 root 或能免口令 `sudo`。每一条先在测试用的云镜像上跑过，结果写进验收记录（Q8 第 6 条）；跑不通的改了再跑，不在没跑过的情况下随 App 发出。

## 6. 测试

- 单元：基线文件的读取（缺文件、坏文件、名字不合规则、`matrix` 不许）；实例化（换路径、缺名字）；偏离的计算（`not_run` 不算、`repeat` 里同一步只算一条、缺被测机算 `:0`）；合算（Q8 第 4 条的每一种）。
- 随附的 `minimal` 能读、三份检验都只用 `main`（单元测试读仓库里的文件）。
- 套接字（`m4_baseline_acceptance.rs`）：`baseline.list/show`；不存在的名字与带路径的名字；`verify.run --baseline` 在替身上跑，agent 的检验 `pass`、一份基线检验有一步 `fail` → `baseline.result` 不是 `pass`、偏离编号对；`baseline.waive` 返回等批准，批准（带设备主人）之后 `baseline.result` 是 `pass`、豁免带两段话；豁免过的再豁免、偏离不存在、任务不是带基线的判定；缺被测机的那一份没有结论。
