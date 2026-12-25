# MP2 契约：平级被测机的判定（第二包）

- 状态：**已冻结**（2026-12-15）。用户 2026-12-15 同意开始第二包；第 3 节的五件事按推荐定。第二稿、第三稿、第四稿各经一轮独立审阅，意见逐条落在本稿（第 8 节对照）。S35 已在这台 Mac 上做完（`docs/experiments/2026-12-15-s35-peer-power-cut.md`）：断电成立，判定各段的开销远在门槛之内；结果写在第 4 节。之后的改动照修订记录的办法写在文末。
- 依据：设计 0025 §4.2、§4.5（甲：判定也用平级虚拟机）、§7 第 5 条（没有文本缓冲区）、§8 第 1 条（用户 2026-12-14 定“判定走甲，分两步”）；MP 契约（第一包，已推送）第 1、5、6、8、9、11 条及文末的实现说明（S34：peer 的盘按 cached + fsync 挂）；M2 契约 L8（封闭判定）、L9（三值判定）、L10（证据）、L11（断电）、L13（固定开销不超过 30 秒）；设计 0013（执行器与台子）、0014（取输入、三段、证据就位、取消）。
- 本文与上面任何一份不一致处，见第 7 节“要改的文档”；定稿前以已冻结的契约为准。

## 0. 要解决什么

第一包让 agent 在工位里用上接近原生速度的 arm64 被测机，但判定入口对它一律拒绝：要判定，还得写一份 `emulated` 的定义，在封闭检验机里用纯软件模拟再跑一遍——慢，而且判定时的虚拟硬件与干活时不同。

第二包第一步（P2a）让只有一台 `backend: peer` 被测机的 `check/v1` 检验能判定：

- **自测**（`check.run`）：对着工位名下的平级被测机跑检验定义，与 `emulated` 的自测同一个执行器。
- **封闭判定**（`verify.run`）：运行时自己（不经任何工位）从产物库里那一份镜像克隆出一块盘，起一台**没有网卡、没有共享目录、不在任何工位名下**的平级虚拟机，按检验定义去看、去按、去等，收证据、进链。这就是 0025 §4.5 的甲。

三条共同的规矩：

- **执行器与三值判定的规则不改。** `RigExecutor` 的步骤循环、`Steps`、三值表一行不动。周边要动的写在第 2 节：两个入口的闸门、自测时挑哪个驱动、文件预检、内存与台数的账、封闭判定的一条新分支（新的台子、新的“台子就绪”分界、证据的新字段）。
- **已有的证据、结论、输入摘要都不变。** `emulated` 的判定写出来的清单逐字节与今天相同（第 2 节第 9 条、第 5 节第 4 条）。
- **协议版本 8 → 9。** 证据清单的结构变了（新字段、枚举新值、三个字段改为可选）。

## 1. 范围

| 做（P2a） | 不做（以及去向） |
| --- | --- |
| `check.run` 与 `verify.run` 接受被测机是 `backend: peer` 的 `check/v1` 检验定义；`verify.run` 还要求没有 `baseline` 参数 | `check/v2`（只要有一台 peer，矩阵也因此不做，矩阵只在 `check/v2` 里）；`verify.run` 带 `baseline` 的；`bisect.run`——都在检查参数的阶段拒绝，去向另定（D3） |
| 两处都能用的步骤：`boot`、`wait serial`、`wait stage`、`wait text`、`input`、`assert serial`、`assert stage`、`fault: {power_cut}`（待 S35-1） | `assert text`（两处都拒绝，`never`，D2）。断电以外的故障、`assert port` 在 `check/v1` 里本来就不合规定（现有的定义检查拒绝），不用另拒 |
| 只在自测里：`copy`、`assert exec`、`assert file_sha256`（经第一包的 SSH 那条路，D4） | 封闭判定里的这三样：P2b（D1） |
| 封闭判定用的平级虚拟机；证据里的 `environment: virtualized` 与 `machine`；威胁模型 | 文本缓冲区（平级虚拟机没有）；第 3 级来源（按字符格比对字形） |

与第二稿相比，P2a 不再收“只有一台被测机、不带网络的 `check/v2`”：`check/v2` 的证据每台被测机有一条 `TargetRecord`（模拟器、命令行、网卡都是必填），单台 peer 也要另定它的写法，放到以后与多台一起做。

P2b（另行开工，不在本稿验收里）：封闭判定里经 SSH 的三种步骤，判定时另起一台最小的封闭检验机拿着 SSH 客户端，平级虚拟机经只放 SSH 进来的网卡连它；宿主自己从不对被测系统说 SSH（第一包修订 2 同一条理由）。P2b 的契约另写。

## 2. 各条

### 闸门

1. **两个入口各自的闸门，按入口区分。** 现在 `check.run` 的拒绝在 `supervisor/checks.rs` 的 `check_run`（`check/v1`）与 `check_run_v2`；`verify.run` 的拒绝在 `supervisor/verdicts.rs` 的 `read_definitions`，而它也被 `bisect.run` 调用。改法：
   - `read_definitions` 加一个参数，说明是哪个入口（`verify.run`、带 `baseline` 的 `verify.run`、`bisect.run`）。对 `bisect.run` 与带 `baseline` 的 `verify.run`，peer 的拒绝照第一包第 9 条原样（`verdict_refusal()`，错误与 `details` 一字不改）。
   - 对不带 `baseline` 的 `verify.run` 与 `check.run`，原来那一句一律拒绝换成第 2 条的表。
   - `check_run_v2` 里遇到 peer 照第 2 条表的第一行拒绝。
2. **拒绝表。** 全是 `SYSEMBLE_INVALID_ARGUMENT`，都在现有的定义检查（`problems`）通过之后、还没建任务、没占预算、没起任何机器、不留证据时返回。顺序：定义一级的行在前（只有第一行是定义一级）；然后按步骤序号从小到大，每一步按表从上到下取第一行命中的；**只报第一处**。`details` 是新形状：`{"backend": "peer", "method": "check.run" | "verify.run", "available": "never" | "later", "package": "P2b" | null}`，步骤一级的另加 `"step": <n>`，`n` 等于证据里 `StepRecord.index`（从 1 起）。消息是中文原文，英文进 `crates/sysemble-api/i18n/en/runtime.json`。

   | 条件 | 入口 | `available` | `package` | `step` | 消息（中文原文） | `next` |
   | --- | --- | --- | --- | --- | --- | --- |
   | `check/v2` 里有 peer（定义一级） | 两处 | later | null | 无 | 平级被测机还不能用在 `check/v2` 里 | 改用 `check/v1`，只写一台被测机 |
   | `assert text` | 两处 | never | null | 有 | 平级被测机没有文本缓冲区，画面上的字只能识别，这一步得不到“通过” | 改用 `assert serial`，或用 `emulated` 判定画面上的字 |
   | `copy`、`assert exec`、`assert file_sha256` | `verify.run` | later | P2b | 有 | 平级被测机的封闭判定还不能进被测系统（P2b） | 先在自测里做这一步，或改用 `emulated` 判定 |
   | `copy`、`assert exec`、`assert file_sha256`，而定义是 `network: none` 或没有 `access.ssh` | `check.run` | never | null | 有 | 这台被测机没有进出的通道 | 与第一包 `no_way_in` 相同的 `next` |

   一步只会命中表里的一行（各行的步骤种类不重叠，同种步骤的两行入口不同）。`power_cut` 不在表里：S35-1 成立，两处都照第 6 条做。矩阵、断电以外的故障、`assert port` 不在表里：前者只在 `check/v2` 里（第一行已拒），后两者 `check/v1` 的定义检查本来就不收。

### 自测（`check.run`）

3. **挑驱动。** 现在 `target_driver` 只按记录挑：没有记录就给工位里的 `emulated` 驱动，于是第一次自测会把 peer 的定义交给错的驱动；已有 peer 记录时给的 `PeerDriver` 只带 `with_reach`，没有 `with_network`，起来的机器没有网卡（`start_again_for_check` 走的也是这条路，断电后再起同样没有网卡）。改法：
   - 清旧照旧：`begin_run` 清掉自测上一次留下的那台（0013 §1.3）时，经 `with_target` 拿到的仍是**按旧记录**挑的驱动——旧记录是 `emulated` 的，就用工位里的驱动停它，绝不用这次定义的 peer 驱动去停。全局的 `target_driver` 不改成按新定义挑。
   - 按定义挑只在起机那一处：清完之后记录不在，`boot` 走 `Site::start` → `start_for_check`，定义原文经 `Site::start` 现有的 `text` 参数传入（不给 `WorkspaceSite` 新增字段）。`start_for_check` 在定义是 peer 时，用下一项的那个构造函数造 `PeerDriver`，以它起机并写下 peer 的记录；不是 peer 照旧用传入的 `target`。此后同一次执行里的 `with_target`（断电后的 `start_again_for_check`、各个步骤）按记录挑到的就是 peer 驱动。
   - 所有给 peer 的驱动（`target.up` 的、`target_driver` 按记录给的、自测的）都经同一个函数构造，按定义里有效的 `network()` 设 `with_network`（`ssh` 时给，`none` 时不给），并设 `with_reach`。`target_up` 里现有的那段构造改为调用它。
   - agent 自己 `target up` 起的那台（`made_by: agent`）照旧让自测返回 `SYSEMBLE_BUSY`（现有的检查与消息不变；`made_by` 只出现在 `target.list` 里，错误里不新增）。
4. **文件预检不经被测机驱动。** `probe_check_files` 现在经 `target.driver.probe`，`PeerDriver` 没有它，会以 `SYSEMBLE_INTERNAL` 失败。被测机是 peer 时，预检改为直接问工位（与 `emulated` 时同一个工位工具调用，看的是工位里 `/work` 下的文件），检查的内容与失败的错误照旧。
5. **自测的内存与台数。** 现在 `check.run` 对 peer 既不进 60% 的内存账，也不查“每个工位最多 2 台”。改法：在 `check.run` 的方法阶段，放在拒绝表与 `made_by` 的 `BUSY` 检查**之后**、`checks.take` 之前（这样 agent 自己起的那台先得 `BUSY` 而不是 `BUDGET_EXCEEDED`），对 peer 调 `peer_room(name, "main", memory_mb, new, roster)`，`new` 在记录里没有 `main` 或 `main` 是上一次自测留下的时为真；`peer_room` 原样（同名的 `main` 不算“别的”，因为它会被 `begin_run` 清掉）。错误与消息就是 `peer_room` 现有的（`SYSEMBLE_BUDGET_EXCEEDED`、`occupied by` 列表、“别的程序的虚拟机也占内存”那一句、`already has 2 peer targets` 那一句）。
6. **自测里的步骤。** `boot` 照 0013 §2.3；`input` 照旧（键盘照 S33-K 的送法）；`wait text` 只有识别，等到算 `pass`，`limitations` 记一条（与图形模式的 `emulated` 相同）；`assert stage` 依据里有 `serial` 才 `pass`，全是 `ocr` 是 `inconclusive`/`approximate_only`；`copy`、`assert exec`、`assert file_sha256` 走第一包的 SSH（工位里的工具经套接字），没有通道的照第 2 条表拒绝。`fault: {power_cut}`：`SiteBench::cut_power` 照旧调 `target.down(keep)`；对 peer 这就是 `PeerDriver::down(keep=true)`：运行时发停止并等 2 秒回话，辅助进程收到后调虚拟化框架的**强制停止**（不通知客户机）；之后最多再等 10 秒让它退出，仍没退出才杀辅助进程。这与模拟器的 `SIGKILL` 不是同一个动作；S35-1 在平级被测机上连续 20 轮验证成立（第 4 节）。之后的 `boot` 用同一块克隆再起（第 3 条已保证有网卡）。

### 封闭判定（`verify.run`）

7. **一条新的分支。** `judge_one` 现在无条件 `Runner::start`，`VerifierSite` 持有 `&Runner`，内存不足的判断（`shortage()`）在检验机里读内核日志。被测机是 peer 时走一条新分支：
   - 新的台子 `PeerVerdictSite`（实现执行器要的 `Bench`/`Rig`，与自测的台子共用 `PeerDriver` 代码），不起 `Runner`；
   - `shortage()` 对它返回“不适用”（没有检验机可读）；
   - 证据由同一个写证据的入口写，只是 `environment`、`machine` 与三个可选字段不同（第 9 条）。
   `emulated` 那条分支一行不改。
8. **判定用的平级虚拟机。**
   - **在哪**：`runners/<id>/peer/`，`<id>` 照 `new_runner_id()` 的口径（`r<毫秒>-<序号>`），一次判定一个；目录 0700，盘 `disk.img` 0600。
   - **让 `gc` 认得出它**：`gc` 认一个 `runners/<id>/` 是活着的，要 `state.json` 里三条同时成立：`pid` 大于 0、这个进程活着、`state` 是 `starting` 或 `running`；读不到或不成立就当死的，超过 60 秒即删（`doctor` 用同一个判据）。所以这条分支一建 `runners/<id>/` 就写 `state.json`，格式与 `Runner` 写的相同（`HelperStateRecord`），**整个任务期间 `state` 写 `running`、`pid` 写运行时自己的进程号**，直到删目录。不写辅助进程的进程号：断电之后到下一次 `boot` 之间辅助进程合法地不在，用它会让 `gc` 在这段时间把目录当死的删掉。运行时自己没了，`recover()` 在下次启动时清掉 `runners/`。
   - **盘从哪来**：第 11 条取进产物库的那一份镜像（`artifacts/sha256/<摘要>`，只读）。先用文件系统的克隆；克隆不了时按稀疏文件拷贝，要求所在卷剩余空间不少于镜像的实际占用（`on_disk`）加 1 GiB，与取输入的门槛同一个口径；不够就失败，消息写要多少、有多少。拷贝每 64 MiB 查一次取消。
   - **每次执行**（`repeat`）：上一次的那台照 `down(keep=false)` 停下并删掉克隆，再从产物库重新克隆到同一个目录。
   - **机器**：辅助进程 `--mode target`，与第一包相同的显示、USB 键盘、USB 指点、串口日志、EFI（变量存储每次执行新建）；盘照 S34 按 cached + fsync 挂；**没有网卡**（不论定义里有效的 `network()` 是什么；第 9 条记一条）；不挂任何宿主目录；窗口从不上屏（只说判定用的这一台，不是所有平级虚拟机：2026-12-24 的修订，见文末）。
   - **够不着它**：它不在任何工位的名册里，`target.*` 的所有方法、`target.list`、`env.list` 都看不到它。
   - **内存账**：按被测机定义的 `memory_mb` 进现有的账（宿主内存 60% 的上限），**不加**检验机的 1024 MiB 余量，**不算**台数（与平级被测机一样，`check_with` 的 `adds_one` 为假）。在方法阶段查，放不进照第一包第 6 条的格式返回 `SYSEMBLE_BUDGET_EXCEEDED`（含 `occupied by` 与“别的程序的虚拟机也占内存”那一句）。机器起着的时候以 `verdict:<任务号>` 登记在 `PeerMachines` 里（冒号不会出现在工位名与被测机名里，`peer_room` 按 `<工位>/<被测机>` 过滤自己时不会撞上它），所以别的 `target.up`、`check.run`、`verify.run` 的预算看得见它；它不在任何工位名下，不占“每个工位 2 台”的名额。
   - **名额**：照旧占 `self.verdict`（一次一个判定）；另外占住检验机的并发槽（把 `runner` 里取并发槽的那个函数开放给这条分支用）。时点：先取 `self.verdict`，再照现有的 `active_count(...) > 0` 检查（有 `env.diff` 在跑就 `BUSY`），过了才取并发槽（取槽会自己加计数，先取就会把自己判成 `BUSY`）；取到的槽交给任务，任务结束才放。这样 `env.diff` 在它跑的时候照现有的检查返回 `SYSEMBLE_BUSY`，它在 `env.diff` 跑的时候也一样。
   - **清理**：任务结束（任何结局）停机、删 `runners/<id>/`，删除照 `Runner::cleanup` 的做法（重试 2 秒）；删不掉的留给下次启动的 `recover()`，`state.json` 里的进程号已死，`gc` 也会删。运行时退出时，辅助进程与工位里平级被测机的辅助进程走同一套退出处理（第一包第 8 条）；下次启动时 `recover()` 照现有行为删掉 `runners/` 下的所有目录。
   - **台子就绪**：第一次执行要用的克隆已做好、帧与串口的收集目录已建好时，进度写一行 `verdict machine ready`（与 `verifier ready` 对应）。**第三段从这里开始，包括第一步 `boot` 之前**：在这之前的失败与取消照 0014 §1.4 第二段（没有证据、任务失败或取消）；之后照第三段（一定有证据）。辅助进程起不来、第一步 `boot` 失败，都是第三段里的步骤失败，照现有规则记 `tool_error` 或 `target_exited`，有证据。这条分界只在第一次执行出现；`repeat` 的后几次重新克隆失败，是那一次执行的失败（`inconclusive`，有证据）。
9. **证据。** 目录、就位、摘要、进链的规矩（M2 L10、0014 §1.5）不改。清单的结构这样改，`emulated` 的判定写出来的字节不变：
   - `EvidenceInputs` 的 `base_image`、`base_image_sha256`、`emulator` 改为 `Option`，**位置不动**，加 `#[serde(default, skip_serializing_if = "Option::is_none")]`。`emulated` 的判定三项都是 `Some`，序列化逐字节同今天；`virtualized` 的判定三项都没有。
   - `EvidenceEnvironment` 加一个值 `virtualized`。
   - `EvidenceManifest` 末尾加 `machine: Option<MachineRecord>`，`#[serde(default, skip_serializing_if = "Option::is_none")]`，只有 `virtualized` 才有。所有新字段都带 `default`，旧清单照样读得出（清单是 `deny_unknown_fields`）。
   - `MachineRecord`，**全部由运行时自己填**，来源是它交给辅助进程的配置与宿主的系统调用，不改辅助进程的协议：

     | 字段 | 类型 | 取值与来源 |
     | --- | --- | --- |
     | `helper.version` | 字符串 | 用的是 App 包里随运行时一起发布的那个辅助进程时，写运行时的版本；用了别的路径（例如测试里设的覆盖路径）时写 `unknown` |
     | `helper.sha256` | 字符串 | 运行时在第一次起机前对辅助进程可执行文件算的 SHA-256 |
     | `host.os` | 字符串 | `macOS`；Linux 宿主上是 `Linux` |
     | `host.version`、`host.build` | 字符串 | `sysctlbyname("kern.osproductversion")`、`sysctlbyname("kern.osversion")`（经已有的 `libc` 依赖；只在 `#[cfg(target_os = "macos")]` 下调用，别处与失败时写 `unknown`，不 `unwrap`） |
     | `arch` | `Arch` | 宿主的处理器：Mac 上是 `aarch64`，Linux 宿主上是 `x86_64` |
     | `cpus`、`memory_mb` | 整数 | 交给辅助进程的值 |
     | `display` | `{width, height}` | 交给辅助进程的值（平级被测机一定有显示） |
     | `devices` | 对象 | `disk: "virtio-blk cached+fsync"`、`keyboard: "usb"`、`pointer: "usb"`（平级被测机一定有指点设备）、`serial: "virtio-console"`、`network: null`。Linux 宿主上两项不同：`disk: "virtio-blk cached+fdatasync"`（经宿主的缓存，客户机的刷新变成 `fdatasync`）、`keyboard: "ps/2"` |
     | `boot` | 字符串 | `efi, new variable store`。Linux 宿主上固件是发行版的 OVMF，写明两个文件的名字与 SHA-256：`efi, <固件> sha256 <摘要>, new variable store from <变量区模板> sha256 <摘要>`；一台都没起来时是 `efi, firmware unknown, new variable store`。从本机镜像起的（设计 0031 §6.2），后半句换成 `variable store of the local image, sha256 <摘要>`。路径不写。来源是辅助进程放在被测机目录里的 `firmware.json`，摘要由运行时在第一次起机之后算 |
     | `recognizer` | 字符串 | `host text recognition, macOS <version> (<build>)`；没有识别的宿主（Linux）上是 `none` |

     一次都没起来时 `machine` 照样写（它记的是配置，不是观察）；`emulated` 那条“模拟器未知”的写法不用于 `virtualized`。
   - `limitations` 对 `virtualized` 另记：“这次判定没有检验机，被测机是平级虚拟机”；有效的 `network()` 是 `ssh` 时记“判定时被测机没有网卡（定义的网络是 ssh）”（解析时 `network: ssh` 会归一成“没写”，所以按有效值判断，不按原文）；用到的近似来源（`ocr`）照旧记。
10. **复现。** 一份 `virtualized` 的证据只在平级虚拟机上复现；`emulated` 的同理。`evidence.verify` 不变（它只核对目录与链）。能不能复现看清单里的 `environment` 与 `machine`；不同宿主系统版本上识别的结果可能不同，`wait text` 可能这边等到、那边等不到——写进 README 的已知限制。

### 取输入与开始之前

11. **取输入**照 0014 §1.1（宿主从共享目录用加固的读法取、进产物库、对副本算摘要、600 秒时限、64 GiB 上限），两处不同：
    - 封闭判定用不到定义里的 `access.ssh.key`（P2a 不进被测系统），所以对 peer 的判定**不取它**，它不进 `inputs.files`，文件不存在也不报错；
    - 镜像的内容检查前移，并在产物库那一份上再查一次：
      - 从 `clone::open_image` 里抽出一个对**已打开的文件**做内容检查的函数（非空、大小是 512 的倍数、是裸盘的标识），`open_image` 改为调用它。普通文件、不是符号链接、硬链接数为 1 这几项，`artifacts::look` 走的 `open_plain` 已经查了，不重复。
      - 方法阶段：对共享目录里的镜像，用 `open_plain` 打开后调这个函数；不合格是 `SYSEMBLE_INVALID_ARGUMENT`，没有任务。
      - 取进产物库之后：对产物库那一份再调一次（两次打开之间共享目录里的文件可能被换过）；不合格是第二段的失败，没有证据。
      - 克隆从产物库那一份已打开、已检查的描述符做（0014 §1.1“从核对过的描述符克隆”）。
    - 被测机定义带 `backend: peer`，序列化时这一项在（第一包第 1 条），所以它进输入摘要；`emulated` 的定义不带，已有判定的摘要不变。镜像的摘要是产物库那一份的摘要（就是 `inputs.files` 里那一条），判定用的 `disk.img` 从它克隆，不另算摘要。
12. **取消、超时、运行时退出**照 0014 §1.6，具体到这条分支：第二段（克隆中、台子就绪之前）取消，停下拷贝、删目录，任务 `cancelled`，没有证据；第三段（台子就绪之后，包括第一步 `boot` 之前）取消，照执行器现有的处理停机，证据照写，整体 `inconclusive`，原因 `cancelled`，任务状态 `cancelled`，`evidence.verify` 通过；运行时被杀，下次启动 `recover()` 删掉留下的克隆，任务照现有规则记为中断。

### 威胁模型（定稿时并入设计 0025 §4.5，替换原来那两段“代价”）

13. - **层次**：被测系统隔着虚拟化框架这一层直接面对宿主，与工位同级；判定时没有检验机那一层。
    - **它够得着的**：自己那块克隆（运行时私有的目录里，判定后删）；显示输出（运行时经辅助进程取帧、识别）；串口输出（运行时读，每次启动最多 64 MiB）；USB 键盘与指点（只进不出）。
    - **它够不着的**：网络（没有网卡）、宿主目录（没有共享）、别的虚拟机、剪贴板、宿主上的任何服务、产物库里的原件（克隆是写时复制或拷贝，原件只读）。
    - **判定时没有 agent 在场**；运行时、辅助进程、取帧与文字识别成为判定的可信基（以前这部分在检验机里，是模拟器加工位工具）。
    - **宿主上同一用户的其他进程**：与工位、检验机的情形相同——它们能读写运行时目录（包括克隆与收集中的帧），Sysemble 不防同一用户的本机进程，这一点照 0005 的信任边界。
    - **资源**：内存与处理器按定义固定；盘的增长以镜像的逻辑大小为上限（64 GiB）；串口有上限；帧数与总字节照 L10 的上限。
    - **不防**：虚拟化框架本身被突破（与工位、检验机相同）。

## 3. 定下来的事（用户 2026-12-15 同意开始第二包，五件事按推荐）

- **D1 选 b**：先交 P2a；封闭判定里的 `copy`、`assert exec`、`assert file_sha256` 在 P2a 里拒绝（`later`，`P2b`），P2b 另写契约另开工。不选“宿主自己当 SSH 客户端”（宿主会直接面对不可信的 sshd）。
- **D2 选 b**：带 `assert text` 的检验在两个入口都于检查参数的阶段拒绝（`never`）。理由：平级被测机只有识别，按 L9 这一步永远到不了 `pass`，与其跑完才知道，不如开始之前就说。
- **D3 选 b**：矩阵、二分、基线对 peer 继续拒绝（`later`）；先把单次判定做稳。
- **D4 做**：自测里的 `copy`、`assert exec`、`assert file_sha256`。
- **D5 照第 8 条**：判定一律不给网卡；有效网络是 `ssh` 的只在证据里记一条，不拒绝。同一份定义自测时有网卡、判定时没有，写进 README。

## 4. 先验证的事（S35，在这台 Mac 上做，第一包的真机套件就在这里跑过）

1. **断电是否逼真（门槛）。** 不需要 P2a 的代码，走第一包已有的、真正的代码路：用真机套件的办法（临时的 `SYSEMBLE_HOME`、从源码构建的运行时与命令行、MP 段的工位与那份 Debian arm64 云镜像），经命令行 `target up --file`、`target exec`、`target down --keep`、不带 `file` 的 `target up` 操作一台 `network: ssh` 加 `access.ssh` 的平级被测机。`target down --keep` 就是第 6 条的那个停法（`PeerDriver::down(keep=true)`），盘按 cached + fsync 挂。
   - 准备：起机后经 `target exec` 在被测系统里装一个开机就运行的服务：开机先把上一次计数文件的最后一行以 `SEQ-LAST <n>` 打到串口，再运行 `tools/e2e/fixtures/seq-writer.sh <计数文件> /dev/hvc0`（第二个位置参数是串口；每 0.1 秒追加序号，每 10 个 `sync` 一次并以 `SEQ-SYNCED <r>` 报到串口，开始时打 `SEQ-START`）；`sync` 后正常关机（经 `target exec` 执行 `poweroff`），再 `target down --keep`。
   - 每轮：`target up`（不带 `file`）起机，等串口出现 `SEQ-START` 后计时，随机 5 到 20 秒后 `target down --keep`；**再起机之前先把这一轮的串口日志另存**（每次起机会删掉旧的 `serial.log`）；再起机，读串口里的 `SEQ-LAST <n>`，与上一轮串口里最后一个 `SEQ-SYNCED <r>` 比。成立的条件同 L11：`r ≤ n ≤ r + 10`，**连续 20 轮没有例外**。每轮另从辅助进程的日志（`teardown:` 那几行）记下停下用的是强制停止还是杀了辅助进程。
   - **结果（2026-12-15）：成立。** 20 轮全部满足，而且每一轮都是 `n = r`（最后一次报告已落盘的序号正好留下，之后没落盘的都没留下）；等待 5 到 20 秒随机；20 轮都是辅助进程收到停止命令后强制停止（日志 `teardown: stop-command`），没有一轮走到杀辅助进程；停机用时 81 到 148 毫秒，中位 113.5 毫秒。脚本 `tools/e2e/s35_peer_power_cut.sh`，数据 `docs/experiments/2026-12-15-s35/`。
2. **判定的各段开销。** 同样不需要 P2a 的代码，在同一套环境里量：从产物库克隆（文件系统克隆；另量一次按稀疏文件拷贝 2 GiB 与 6 GiB 的镜像）、起辅助进程到 `ready`、停机到辅助进程退出。M2 L13 的“固定开销不超过 30 秒”不含被测机自己的启动与检验步骤；取输入与按拷贝克隆与镜像大小成正比，单独报，不算进固定开销。实现后在验收里用任务、步骤与清单的时间戳量端到端（第 5 节第 9 条）。
   - **结果（2026-12-15，各 3 次的中位数）**：`target up --file` 从发出到 `running` 196 毫秒（其中盘出现约 20 毫秒，按文件出现时刻旁证，运行时日志分不出两段）；`target down` 到辅助进程退出 116 毫秒；不走克隆、跳过全零块的拷贝，2 GiB 稀疏镜像（实际占用 32 MiB）161 毫秒，6 GiB（实际占用 96 MiB）802 毫秒。固定开销的门槛（30 秒）留有两个数量级的余量；按拷贝克隆的代价随实际占用走，不随逻辑大小走。
   - **实现之后的真机数（R522，2026-12-16）**：一次封闭判定的固定开销（任务开始到第一步开始，去掉取输入与克隆；最后一步结束到证据登记）三次分别为 0.5、0.3、0.2 秒；克隆 0.0 秒；取一份 3 GiB 的镜像进产物库，调试构建下原为 114.5 秒（SHA-256 没有优化），给 SHA-256 那几个依赖开优化后为 6.0 秒。
3. **三台同时。** 物理上三台平级虚拟机同时运行已由 S34f 验过（cached + fsync 之后三台同时 24 次启动没有损坏）；本包的账（工位 2 台加判定 1 台）在验收里用单元测试测全，真机测其中两项（第 5 节第 7 条、第 10 条）。
4. P2b 的最小检验机的起机时间与内存，留给 P2b 的契约，不在本包。

## 5. 验收

1. **拒绝表逐格**：第 2 条表的每一行在对应入口各测一次，核对错误码、`details` 的每个键（含 `method`、`step` 的值）与消息；一份检验里第 2 步是 `assert text`、第 4 步是封闭判定里的 `assert exec` 时，报的是第 2 步；拒绝时没有任务、没有证据目录、预算没动、没有起任何机器（照第一包第 9 条的测法）。`bisect.run`、带 `baseline` 的 `verify.run` 仍得第一包第 9 条那个错误，一字不差。
   - **坏镜像**：qcow2、空文件、大小不是 512 的倍数的镜像，在两个入口的方法阶段得 `SYSEMBLE_INVALID_ARGUMENT`，没有任务；方法阶段之后、取进产物库之前被换成坏镜像的（测试钩子），第二段失败、没有证据。
2. **自测**：
   - 第一次自测（工位里没有任何被测机记录）就用 `PeerDriver` 起机；一份只用串口与阶段的检验通过；把期望的串口文字改掉之后不通过；
   - 上一次自测留下的那台被下一次换掉（包括上一次留下的是 `emulated` 的 `main`）；agent 自己起的那台得 `BUSY`；
   - 带 `copy`、`assert exec`、`assert file_sha256` 的检验在 `network: ssh` 加 `access.ssh` 的定义上通过；`network: none` 的照表拒绝；
   - 断电之后的 `boot` 起来的机器有网卡（`assert exec` 能用）。
3. **封闭判定**：同一份检验 `pass`、`fail` 各一次，证据进链、`evidence.verify` 通过；清单里 `environment` 是 `virtualized`、`machine` 每个字段都在且取值合第 9 条；`inputs` 里没有 `base_image`、`base_image_sha256`、`emulator`；`inputs.files` 里没有钥匙；有效网络为 `ssh` 时 `limitations` 有那一条。
4. **`emulated` 的清单不变**：一个固定的 `EvidenceManifest`（`emulated`，覆盖所有现有字段）序列化的结果与提交在测试里的期望文本逐字节相同；旧清单（取一份现有的证据清单作为测试材料）照样能读。
5. **判定用的平级虚拟机**：
   - 被测系统里看不到网卡（镜像开机时把网卡列表打到串口，检验断言只有 `lo`）；
   - 判定进行中，所有工位的 `target.list`、`env.list` 都看不到它；把预算设得贴着上限时，另一个 `target.up` 的 `BUDGET_EXCEEDED` 里 `occupied by` 列着 `verdict:<任务号>`；
   - 判定进行中，`gc --dry-run` 不把它的目录列进要删的，普通 `gc` 也不删；一份带 `power_cut` 的检验断电之后、下一次 `boot` 之前停留 70 秒以上再跑 `gc`，也不删；
   - `repeat: 2`：两次执行的盘都从产物库重新克隆，第二次开始前第一次的克隆已删；
   - 判定结束后 `runners/` 下没有它的目录，`pgrep` 看不到它的辅助进程；
   - 判定进行中杀掉运行时，下次启动后克隆被删、辅助进程不在、任务记为中断。
6. **取消**：克隆中（第二段）取消，没有证据、任务 `cancelled`、目录删掉——在单元测试里用一个慢的拷贝（测试钩子）稳定地赶上；台子就绪之后（第三段，包括第一步 `boot` 之前）取消，证据照写、`inconclusive`/`cancelled`、`evidence.verify` 通过——单元测试与真机各测一次，真机上在进度出现 `verdict machine ready` 之后取消，并核对 `runners/` 下的目录与辅助进程都没了。
7. **账**：
   - 判定用的机器放不进内存时在方法阶段拒绝，列出占用者；
   - 工位名下已有 2 台平级被测机时判定照常；
   - 判定进行中，另一个工位 `target.up` 一台 peer 时预算里看得见判定那台；
   - `check.run` 起的 peer 也受“每个工位 2 台”与 60% 内存账约束（已有 2 台别的 peer 时自测得 `BUDGET_EXCEEDED`）；
   - 判定进行中 `env.diff` 得 `BUSY`，`env.diff` 进行中判定得 `BUSY`。
8. **断电**：一份带 `power_cut` 的检验在自测与封闭判定里各过一次（断电之后再 `boot`，用同一块克隆）。
9. **固定开销**：在真机上量一次封闭判定，从任务开始到第一步开始、从最后一步结束到证据登记，两段相加不超过 30 秒（取输入与克隆单独报）。
10. **真机套件**加一段，接在 R515 之后（R516 起，编号在实现时定），在 MP 段那份 Debian arm64 云镜像上做第 2 条（含 SSH 三步骤）、第 3 条、第 5 条（含 `gc` 与 `repeat: 2`）、第 7 条的两项（工位名下 2 台平级被测机在跑时判定照常；判定进行中 `env.diff` 得 `BUSY`）、第 8 条、第 9 条，以及第 5 条最后一项（判定中杀掉运行时）与第 6 条第三段的取消。实现时的编号：R516–R524（R523 杀运行时，R524 取消），R507 改为核对仍要拒绝的。
11. **协议**：`PROTOCOL_VERSION` 改为 9；`spec/api/v1.json` 重新生成并由 `spec_contract` 核对；协议 8 的客户端以 `SYSEMBLE_VERSION_MISMATCH` 被拒。

## 6. 不在范围

见第 1 节表的右栏。另外：判定用的平级虚拟机不接受 `iso`、额外的盘、直接引导内核（与第一包相同）；不做 x86_64；不做 Linux 宿主。

## 7. 要改的文档（实现时一并改，验收逐项核对）

- 设计 0025：§4.2 表里 `exec`、`copy`、取文件摘要那几行（现在写“还没做（P2）”）改为实际状态；§4.5 换成本稿的威胁模型并写明已定的甲；§5 分包表；§8 第 1 条后补“第二包第一步 P2a 已做”。
- M2 契约：L8、L10 各加一句“平级被测机的判定见 MP2 契约”（检验机内存 = 被测机内存 + 1024、`environment` 只有 `simulated`、三个必填字段，这几处在 `virtualized` 时的例外指向本稿）。
- 设计 0014 §1.3 的台子表加一行：平级被测机的判定台子。
- 三份 README 里“还不能对平级被测机下判定”那一处，改为能判定什么、不能判定什么（本稿第 1 节），加 D5 的已知限制与第 10 条的复现限制；`skills/sysemble/SKILL.md` 与 `sysemble skill` 指南同步。
- `docs/plan/PROGRESS.md` 照常记。

## 8. 审阅意见的落点

第一轮（审第二稿）：

| 审阅意见 | 本稿 |
| --- | --- |
| 1-A 闸门共用、`baseline`、`matrix` 的漏口 | 第 1 条（按入口传参）、第 2 条表、第 1 节范围 |
| 1-B 自测挑错驱动、peer 驱动没有网卡 | 第 3 条 |
| 1-C 文件预检经 peer 驱动失败 | 第 4 条 |
| 1-D 自测不进内存账、不查 2 台 | 第 5 条 |
| 1-E 封闭判定不能只加一张台子 | 第 7 条（新分支、`shortage()` 不适用） |
| 1-F 判定的内存怎么算、算不算台数、登记 | 第 8 条“内存账” |
| 1-G 与 `env.diff` 共用名额 | 第 8 条“名额” |
| 1-H 证据必填项与枚举 | 第 9 条（三项改可选不挪位置、`machine` 的字段与来源）；`check/v2` 不在范围 |
| 1-I `network: ssh` 归一化 | 第 9 条按有效值 |
| 1-J 钥匙、坏镜像的时点、空间门槛 | 第 11 条、第 8 条“盘从哪来” |
| 1-K 断电的语义与缓存方式 | 第 6 条、S35-1（门槛，已成立，见第 4 节） |
| 1-L `details` 的形状与 `step` | 第 2 条 |
| 1-M `runners/` 的编号、名册、删除 | 第 8 条“在哪”“清理” |
| 漏掉的：台子就绪、repeat、取消、并发、清理、协议、文档、威胁模型 | 第 8 条、第 12 条、第 13 条、第 5 节第 11 条、第 7 节 |
| S35 与验收的意见 | 第 4 节、第 5 节 |
| 依据里悬空的“M3 契约 L4、L12” | 删去 |

第二轮（审第三稿）：

| 审阅意见 | 本稿 |
| --- | --- |
| M-1 `gc` 会删正在判定的目录 | 第 8 条“让 `gc` 认得出它”；第 5 节第 5 条 |
| M-2 拒绝表的重叠与三行不可达 | 第 2 条（顺序、删去三行并说明）；第 1 节范围 |
| M-3 定义从哪进起机、清旧用旧记录的驱动 | 第 3 条 |
| M-4 `open_image` 的拆法、产物库副本再查 | 第 11 条 |
| M-5 第三段从哪开始，两处说法不一 | 第 8 条“台子就绪”、第 12 条、第 5 节第 6 条 |
| M-6 真机清单漏了第 7 条 | 第 4 节第 3 项、第 5 节第 10 条 |
| 建议：显示与指点一定有、`sysctlbyname` 的条件编译、辅助进程版本、并发槽的时点、`peer_room` 的插点、登记名撞名、清理的说法、S35-1 的搭法与参数、`check/v2` 退出范围的说明、停机的先后 | 第 9 条表、第 8 条、第 5 条、第 4 节第 1 项、第 1 节、第 6 条 |

第三轮（确认性，审第四稿）：`gc` 认活要 `state` 为 `starting`/`running` 且进程活着，断电后辅助进程合法地不在——第 8 条改为整个任务期间写运行时自己的进程号、`state: running`；第 5 节第 5 条加断电后停留再 `gc` 的一项。

## 修订记录

- 2026-12-15 冻结：S35 的结果写入第 4 节；S35-1 成立，第 2 条表去掉“断电还没有验证”那一行，第 5 节第 1、8 条随之改。
- 2026-12-16 实现第 12 条时的一处修订：执行器里“第一次执行一步都没跑就被取消”的那次，原因由 `not_run` 改为 `cancelled`（两种后端都一样，后几次没开始的仍是 `not_run`）。这是执行器唯一的改动；三值表与步骤循环不变。`emulated` 的判定只在这个时间窗里取消时，清单里那一次的原因会不同，其余逐字节不变。
- 2026-12-16 验收时的一处修订：第 5 节第 6 条原写“真机上用强制按拷贝克隆一份 6 GiB 的镜像”去赶第二段的取消。S35-2 量到按拷贝克隆 6 GiB 的稀疏镜像只要 0.8 秒，从命令行发取消赶不准；要赶准只能在产品里加一条慢下来的路，不值得。改为：第二段的取消只在单元测试里用慢拷贝的钩子测；真机测第三段的取消（台子就绪之后），那里有真的辅助进程要停。
- 2026-12-16 第 4 节第 2 项补记实现之后真机 R522 量到的数。
- 2026-12-20 第 2 节“让 `gc` 认得出它”那一条的实现修订：原来的实现先建 `runners/<id>/` 与 `peer/`、后写 `state.json`，中间有一小段目录已在而 `state.json` 还不在，这时 `gc` 把它当死的（超过宽限即可删）、`doctor` 报没有活着的辅助进程，与本条“从建立起就受保护”不符（CI 上一条验收测试的偶发失败引出了这次核对）。改为先在 home 下的暂存名 `.runner-staging-<进程号>-<序号>/` 里把 `peer/` 与 `state.json` 备好，再改名到 `runners/<id>/`；`recover()` 清掉残留的暂存目录。契约的要求不变。
- 2026-12-24 第 8 条“窗口从不上屏”加一句说明，意思不变：它说的是判定用的平级虚拟机，这一条照旧成立；工位名下的平级被测机在用户控制期间可以开原生窗口（`docs/plan/MV-contract.md`）。
- 2026-12-24 P2b 另写契约 `docs/plan/MP2b-contract.md`：第 2 条表里 `later`/`P2b` 那一行取消，第 8 条“没有网卡”与第 9 条的两条 `limitations`、第 11 条“不取钥匙”在检验含 `copy`、`assert exec`、`assert file_sha256` 时按那一份；不含这三种步骤的判定，本文各条不变。
- 2026-12-25 第 9 条的机器记录加 Linux 宿主的取值（设计 0037 §6.1）：盘的缓存方式、键盘、固件的名字与摘要、处理器、没有识别时的 `none`。字段与类型不变，macOS 上写的一字不变。
