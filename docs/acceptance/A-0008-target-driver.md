# 设计 0008 独立复核

对象：`docs/design/0008-target-driver.md`（草案，260 行）。只读复核；没有运行任何构建、测试或模拟器，没有改动 0008 本身。

## 结论

**必须先改：§4.2 的启动失败语义、§5.3 的“停着时带 --file 再启动”、宿主对驱动输出的信任边界、镜像外部引用、ISO 主盘的判定、文本缓冲区读取、状态目录与宿主记录的清理、aarch64 的画面范围，以及若干结果字段的归属。**

在这些点补齐之前，两方各自照 0008 写会对不上：一边会按 L5 写状态机，另一边会按 0008 写驱动，停着时带 `--file` 的 `target.up`、启动失败的错误码、`TargetStatusResult` 的字段和关闭时的残留都会出现分歧。

---

## 1. 与契约的一致性

### 1.1 L2–L7、L11 的分工

0008 §1（`:7-17`）与 L2（`docs/plan/M2-contract.md:30-41`）一致：模拟器在工位或封闭检验机里，宿主只投送命令、取回数据；驱动只调用基础镜像已有的程序（L3 `:55-61`）。§2 的固定状态目录与“同一台虚拟机一次一台”（`:19-34`）也不与 L2、L4 冲突。

### 1.2 §5.3 状态机逐行对照 L5

| L5 的情况（`M2-contract.md:145-146`） | 0008 §5.3 的写法（`:237-246`） | 结论 |
|---|---|---|
| 没有目标：`status`/`wait`/`ui`/`frame`/`serial`/`input`/`exec`/`copy`/`checkpoint`/`restore`/`diff` 和不带 `--file` 的 `up` → `NOT_FOUND` | 只有“不存在 + 不带 `--file` 的 up”写了 `NOT_FOUND` | **不完整**：`status` 在不存在时没有写 `NOT_FOUND`；驱动的 `state: absent` 到 `TargetStatusResult` 的转换没有规则。 |
| 已经有一台：带 `--file` 的 `up` → `BUSY` | “stopped + `target.up --file`：先按不带 `--keep` 的 down 清掉，再当作新的一台”（`:243`） | **冲突**。L5 的“已经有一台”包括停着的；“带 `--file` 的 up”应 `BUSY`，不是清掉重建。 |
| 不带 `--file` 而正在运行 → `BUSY` | “running + up（带不带都一样）→ `BUSY`”（`:241`） | 一致。 |
| 定义不合法/镜像不存在 → `INVALID_ARGUMENT`/`NOT_FOUND` | 驱动 `invalid`/`not_found`（`:77-80`）；宿主映射 `INVALID_ARGUMENT`/`NOT_FOUND`（`:78-79`） | 基本一致；但“定义不合法”由宿主校验，驱动只校验启动说明，这一点要写明。 |
| 模拟器起不来，或 20 秒内管理接口不应答 → `TARGET_EXITED`，附最后 20 行，不留下覆盖层与半截状态 | `up` 等 10 秒；失败 `internal`；状态目录留作现场（`:98`） | **冲突**：时限、错误码、是否留现场三处都不一致。 |
| 停止：`wait`/`ui`/`frame`/`input`/`exec`/`copy` → `TARGET_EXITED` | 驱动 `not_running`（`:80`）；§6 说由宿主按上次状态映射（`:248-249`） | 方向对，但要把“停止”逐方法映射写死；`status`/`serial` 例外要写。 |
| 目标运行中：`checkpoint`/`restore`/`diff` → `BUSY` | 驱动 `running` 映射为 `INVALID_ARGUMENT`（`:81`） | **不一致**：运行中做保存点应是 `BUSY`；通用 `running` 映射不能一概论为参数错误。 |
| 保存点不存在 → `NOT_FOUND` | 0008 未实现保存点（`:209` 只留名字） | 属 M2-8，但错误表要先留出 `not_found`，不要与“目标不存在”混。 |
| `display: false`：`ui`/`frame`/键盘 `input`/`wait --text` → `INVALID_ARGUMENT` | `frame`（`:179`）与 `keys`（`:205`）写了 `invalid`；`ui`/`wait --text` 没写 | **不完整**；`ui`/`wait` 是 M2-2，但 0008 的接口边界要把这个错误交给宿主。 |
| 没有第一帧：`ui`/`frame` → `NOT_READY` | `frame`（`:179`）写了 `not_ready` | 一致；`ui` 同样没有写。 |
| `serial --since` 超过末尾 → 成功空 | `:163` 写了 | 一致。 |
| 超过时限：`wait`/`exec`/`copy` → `TIMEOUT` | 驱动有 `timeout`；`wait` 在宿主循环（`:254`） | 方向对；`wait` 的 `TargetWaitResult` 需要 `waited_ms`，0008 没提。 |
| 做到一半目标退出 → `TARGET_EXITED` | §6（`:249`）只在“上次 running、驱动返回 not_running”时这么映射 | 方向对；要逐方法列清楚，`status`/`serial` 不走这条。 |

**结论：** L5 失败表的每一行并非都能从 0008 找到唯一落点；最明显的三处是停着带 `--file`、启动失败、运行中保存点。

### 1.3 L4、L6、L7、L11

- **L4 `:85-90`**：主盘覆盖、ISO 从光驱、额外盘只读、内存上限、路径规则。0008 §3（`:59-63`）覆盖了覆盖层、ISO、只读盘和绝对路径；但 **没有写“怎么判定 image 是 ISO”**。`TargetDefinition` 只有 `image` 字符串，没有 media 字段（`target.rs:177-210`）；0008 只能说“定义里的 image 是 iso 时”，实现者要猜扩展名、魔数还是内容。见“必须改”。
- **L6 `:183`、`:185-189`、`:199`、`:205`、`:207`**：模式判断、`ui` 的 25 行、帧去重、输入、串口去控制序列。0008 把解码/识别/裁剪留给宿主（§4.6 `:180`、§4.7 `:192-193`），与 L6 的分工一致；但 **`TargetUiResult` 需要 `frame` 摘要/尺寸/时间**（`target.rs:813-825`），而 `textbuf` 的输出只有字节、没有帧信息（`:189`）；宿主必须同时取帧，0008 没写。
- **L7 `:215-221`**：阶段序列与超时。0008 把阶段判定留给宿主（§5.2 `:226`、§5.4 `:254`），不冲突；但 `TargetStatusResult.stages` 的来源、空阶段处理、超时回执都没有在 0008 明确，只留了“target.json 已到阶段及依据”（`:226`）。
- **L11 `:385-388`**：立即杀掉、不写 `cache=`。0008 §4.2 `:113`、§4.4 `:145` 与 S15 一致。**实验命令里还带了“重启就退出”的选项**（S15 `:25`、`:31`；S18 `:30`），0008 §4.2 `:118` 明确不加；这不是实现冲突，但 0008 应说明实验命令是该实验的子集，不能照抄到需要安装器重启的正式驱动。
- **L3 `:55-61`**：只调用镜像已有程序；0008 §1 `:15` 写了模拟器与镜像工具，其余用自身代码，一致。**文本缓冲区的读取只靠模拟器管理接口，不靠外部程序**，但 0008 没写具体做法。

### 1.4 与修订 1–3

- 修订 1 的“串口上不执行命令”没有被 0008 破坏；`target.exec` 留给 M2-7（`:209`）。
- 修订 2 的“基础镜像不变、驱动只用已有程序”与 §1/§4 一致。
- 修订 3 是节点与归档，不影响驱动；0008 没有与之冲突的语句。
- 0008 的状态机没有处理“工位已归档”与“工位停止”的 `target.*` 前置条件；L12 与 L5 说工位不在运行时全部 `target.*` 返回 `NOT_READY`（L5 `:141`、L12 `:426`）。0008 §5.3 `:250` 写了停止，但**没有写归档**；宿主必须同样返回 `NOT_READY`，不能先查目标。

---

## 2. 与已入库接口类型

### 2.1 `launch.json` 的字段来源

| `launch.json` | `TargetDefinition` 的来源 | 结论 |
|---|---|---|
| `version:1` | 无字段，由宿主编译 | 可 |
| `arch` | `arch`（`target.rs:185`） | 可 |
| `firmware` | `firmware()` 默认 UEFI（`:186-188`、`:227-229`） | 可 |
| `cpus` | `cpus()` 默认 2（`:190-192`、`:231-233`） | 可 |
| `memory_mb` | `memory_mb()` 默认 2048（`:193-196`、`:235-237`） | 可 |
| `display` | `display()` 默认 true（`:197-199`、`:239-241`） | 可 |
| `main.path` | `image` 加上 `/work` 的宿主根 | 可，但 ISO 的 media 无来源 |
| `main.media` | 无字段 | **不可无歧义翻译**；必须定“扩展名 `.iso`”或魔数规则，否则只能猜 |
| `disks[].blank_gb` | `TargetDisk.size_gb`（`:78-82`） | 可 |
| `disks[].path` | `TargetDisk.image`（`:83-85`） | 可 |
| `disks[].readonly` | `TargetDisk.readonly` 必须 true（`:86-89`、`:307-311`） | 可 |
| `登录转发端口字段` | `登录通道端口` 默认 22（`:94-107`） | 可；没有 登录通道 时为 null |
| 无 `boot_timeout_s` | `boot_timeout_s` | 驱动不需要；宿主保留。可 |
| 无 `access` | `access` | 驱动只要端口；口令/私钥不进启动说明，符合 L4。可 |
| 无 `image` 格式 | 无 | 驱动探测；可，但必须限制结果 |

**定义里有、启动说明没有去处的：** `boot_timeout_s`（宿主用）、`access`（口令/私钥只用宿主侧）、`disks[].image` 的原路径（变成绝对 path）。这些都不需要驱动知道。

**启动说明有、定义没有的：** `version`（宿主生成）、`main.media`（需规则）、`main.path`/`disks[].path`（宿主把 `/work` 解析成绝对路径）。三条都要写清，否则两边各写各的。

### 2.2 各子命令输出能否填满 `Target*Result`

| 方法 | 0008 驱动输出（节） | 缺的字段与应由谁补 |
|---|---|---|
| `target.up` | `state`、`boot`、`pid`、`started_at`、`emulator`、`登录端口`（`:99-107`） | `TargetUpResult` 还要 `created`、`arch`、`memory_mb`、`display`、`access`（`target.rs:653-664`）。`created` 应由宿主按“是否 `--resume`”补；其余从定义补。0008 没有写。 |
| `target.down` | `state`、`was_running`、`exit`（`:147`） | `TargetDownResult` 要 `was`、`kept`（`target.rs:683-690`）。`was` 由 `was_running` 补，`kept` 由 `--keep` 补；0008 没有写。 |
| `target.status` | `state`（含 absent）、`boot`、`pid`、`started_at`、`stopped_at`、`exit`、`serial_bytes`、`登录端口`、`display`（`:129-137`） | `TargetStatusResult` 要 `state`、`exit_code`、`stopped_at`、`started_at`、`stages`、`display_mode`、`last_frame_at`、`access`、`checkpoints`（`target.rs:719-738`）。`exit_code` 从 `exit.code`；`stages`、`display_mode`、`last_frame_at`、`access`、`checkpoints` 由宿主补；**谁负责、空值怎么填没写**。`absent` 要映射为 `NOT_FOUND`，不是结果对象。 |
| `target.wait` | 无驱动子命令；宿主循环 `:254` | `TargetWaitResult`（`target.rs:783-796`）的 `source`、`line`、`frame_digest`、`stage`、`waited_ms` 全由宿主补；没有接口细节。 |
| `target.ui` | 0008 没有 `ui`；宿主用 `textbuf`/帧（§4.7） | `TargetUiResult`（`target.rs:813-825`）要 `mode`、`source`、`lines`、`omitted_lines`、`frame`、`note`；`frame` 是 `FrameInfo`，但 `textbuf` 输出没有帧摘要/尺寸/时间。宿主必须另取帧，0008 没写。 |
| `target.frame` | `width`、`height`、`bytes`、`sha256`、`taken_at`（`:175-177`） | `TargetFrameResult` 要 `png_base64`、`frame`（`FrameInfo`）、`region`、`scale`、`width`、`height`（`target.rs:851-864`）。宿主把文件读成 base64、构造 `FrameInfo`、处理 region/scale；0008 没有写“宿主读哪个文件、怎么校验”。 |
| `target.serial` | `boot`、`since`、`next`、`size`、`bytes`（`:159-161`） | `TargetSerialResult` 要 `text`、`offset`（`target.rs:887-895`）。宿主把原始字节去控制序列成 `text`，`offset` 取 `next`；`--tail` 的行数由宿主处理。0008 的驱动没有 `--tail`，没有把 `serial` 的原始字节和 `TargetSerialResult.text` 的关系写清。 |
| `target.input` | `keys` 输出 `sent`（`:202`）；`serial-write` 输出 `bytes`（`:204`） | `TargetInputResult` 要 `sent`、`to`（`target.rs:948-955`）。`to` 由宿主；`sent` 对键盘是键的次数、对串口是字节数；宿主知道 `kept`。0008 只给两个底层命令，宿主怎么把 `TargetInputParams.keys`（`Vec<String>`）变成“数组的数组”的键码没有接口。 |
| `target.exec`/`copy` | 0008 §4.9 只留名字（`:209`） | M2-7 自己规定；0008 没有把它们放进 `Target*Result` 的映射，属正常分工。 |
| `target.checkpoint`/`restore`/`diff` | §4.9 只留名字（`:209`） | M2-8；正常。 |

**结论：** 0008 只定义了驱动输出，没有定义“谁把驱动输出拼成 `Target*Result`”。其中 `target.up`、`down`、`status`、`serial`、`frame`、`input` 六处会直接迫使宿主实现者猜；`status` 的 `stages`/`display_mode`/`last_frame_at`/`access`/`checkpoints` 最严重。

---

## 3. 会迫使实现者猜的地方

1. **`state.json` 的字段与写者**：§2 说“看护进程与各子命令共同维护：见 §4.2”（`:25`），但 §4.2 没有字段表、没有原子写规则、没有谁写 `exit`/`pid`/`boot`/`serial_bytes`。**建议**：列出字段、类型、谁写、写时是否加锁、如何原子替换。
2. **锁的实现与陈旧锁**：§2 只有 `lock`；§4.4 说“拿不到等 2 秒”（`:149`），但没说是文件存在、文件锁还是目录；虚拟机重启/看护进程被杀后锁是否自动释放、陈旧锁怎么清。**建议**：用内核文件锁，进程死即释放；写明。
3. **看护进程死了、模拟器还活着**：§1 `:17` 只说看护进程记退出码；没有写看护进程自身死亡时 `status` 怎么判断、`down` 能不能杀模拟器、`exit` 记什么。**建议**：看护进程与模拟器同进程组/父子关系，`status` 以模拟器进程的启动时间为准；看护进程死而模拟器在，按 `unknown` 仍可 `down`。
4. **虚拟机重启后的状态目录**：§4.3 `:134` 只写“进程号可能已是别的进程，比对启动时间”；没有写 管理接口套接字/串口套接字/`lock`/管理接口 客户端残留怎么清、`status` 是否要删除旧套接字。**建议**：启动时删除本目录下的旧套接字；`status` 不清理，只把不可信的 `running` 改 `stopped`。
5. **`--resume` 时哪些文件要重建**：§4.2 `:97` 只说在覆盖层上再启动；`vars.fd`、`disk-1.qcow2`、`serial/boot-<k>.log`、管理接口套接字/串口套接字、`launch.json` 缺失或损坏时，是创建、重建还是 `invalid`/`not_found` 没写。**建议**：resume 只允许覆盖层、磁盘、固件变量和 launch 都在；缺一即 `not_found`；套接字/日志新建。
6. **`--resume` 的“一模一样”**：`:97` 说“给了就必须与存的一模一样”；是逐字节相同，还是 JSON 语义相同（键序/空白/数字格式）？**建议**：逐字节比较，或对规范化 JSON 比较；两者选一。
7. **`up` 带 `--launch` 但不带 `--resume`、状态目录已存在且停着**：`:96` 说“先清空再建”。清空是在驱动里做还是宿主先 `down`？如果清空到一半失败，算 `internal` 还是保留旧状态？**建议**：宿主先 `down --keep` 再 `up`；驱动的无 resume 路径只允许空目录或已确认 `stopped` 的目录，且清空失败不删旧目录。
8. **`up` 成功后多久算“管理接口能回答”**：`:98` 写 10 秒，L5 写 20 秒；两者取哪个？10 秒是否包含模拟器启动、固件、管理接口监听？**建议**：取 L5 的 20 秒；从模拟器进程启动算起。
9. **`not_running` 的两种宿主映射**：`:80` 写“`TARGET_EXITED` 或 `NOT_FOUND`，见 §6”；§6 只写“上次 running → `TARGET_EXITED`，否则 L5 行”。L5 的 `status`/`serial` 在停止时照常回答，`wait`/`ui`/`frame`/`input`/`exec`/`copy` 返回 `TARGET_EXITED`；`status` 不存在返回 `NOT_FOUND`。**建议**：把方法×状态的小表直接写进 §6。
10. **`running` → `INVALID_ARGUMENT`**：`:81` 是通用映射；L5 对 `target.up` 和保存点类要求 `BUSY`。**建议**：按方法映射；不能只按驱动错误码。
11. **`target.status` 的“显示分辨率”**：`:136` 说“问管理接口”。S8b `:266-269` 明确说管理接口没有显示模式查询；尺寸只能从截屏得到，或由模式判断。**建议**：`status` 的 `display` 取最近一帧的尺寸；没有帧时为 null；不要声称有直接查询。
12. **`target.status` 是只读却会写记录**：`:127`、`:134` 说它只改“进程号不对”的 `running`。但 §4.4 `:149` 说只读子命令不拿锁；`status` 写 `state.json` 与 `up`/`down` 并发时会互相覆盖。**建议**：`status` 也拿共享锁，或在锁内做一次比较后写。
13. **`serial` 的偏移与启动次数**：`:165` 说宿主记上次第几次启动，变了从 0 取；但 `TargetSerialResult` 没有 `boot` 字段，`target.json` 的“第几次启动”谁写、`--since` 由宿主还是驱动解释没有写。**建议**：`target.json` 记 boot，宿主在调用前比较；驱动只按字节偏移。
14. **`serial` 读取正在写的日志**：`:157` 只写“从偏移起”，没写读到一半遇到 模拟器 还没 flush 的字节怎么办。**建议**：按当前文件大小读；不等待 flush；下一轮从 `next` 继续。
15. **`serial` 的 `--tail` 与 `--since`**：L5 `:120` 有 `--tail`，`TargetSerialParams` 两者都可选（`target.rs:866-879`）；0008 驱动只有 `--max-bytes`。**建议**：宿主先按 `since` 取原始字节，再去控制序列、取最后 N 行；`tail` 与 `since` 同给时以 `since` 为起点再取尾部。
16. **`frame` 的输出格式**：`:173-181` 说管理接口给 PNG；给不出就驱动自己编码。S7 的记录是用管理接口截屏再转 PNG（S7 `:20-21`）；S8b 只量了截屏尺寸。**建议**：明确“管理接口截屏默认给什么格式、什么情况下由驱动编码”，并把这一条继续标为 M2-B 未验证。
17. **`textbuf` 的地址与读法**：`:189` 只写 4000 字节，没有写地址和读取方式。S8b `:245` 写明是 `0xb8000` 起 4000 字节，经管理接口的内存转储；不写地址，实现者只能猜。**建议**：把地址、字节数、每格字符/属性、读取命令写进 0008。
18. **`textbuf` 与 `ui` 的帧信息**：L6 `:189` 要求两种模式都带帧摘要、尺寸、时间；`TargetUiResult.frame` 是必需的（`target.rs:813-825`）。0008 的 `textbuf` 输出没有这些。**建议**：`ui` 宿主先取帧再取文本缓冲区；帧信息用那张帧。
19. **`keys` 的输入格式**：`:202` 要“模拟器的键码名的数组的数组”；`TargetInputParams` 是 `keys: Vec<String>`（`target.rs:901-915`），每个元素是契约键名。宿主怎么把 `ctrl-alt-del` 拆成 `[ctrl, alt, delete]`、`enter` 映射成什么、一个元素里有多个键是否按同时按下处理，0008 没写；它只说“宿主翻译”。**建议**：给一张固定的键名→键码表，明确一个键名字符串产生一个同时按下的数组。
20. **`keys` 部分失败**：`:202` 说前面已发出的不回滚，`sent` 写在错误 `message` 里；宿主/agent 看到的是错误，不是 `TargetInputResult`。**建议**：错误对象加一个结构化 `sent` 字段，或明确 message 的格式；不要让调用方从自然语言里取数。
21. **`serial-write` 的字节**：`:204` 说原样写进 串口套接字；是否补换行、是否等待对端、写入部分成功怎么办、`bytes` 是尝试还是实际，没写。**建议**：写多少字节就返回多少；部分写按 `internal` 并带已写字节。
22. **`down` 的退出码与 `exit.by`**：`:135` 列出 `self`/`down`/`cut`/`unknown`；`down --keep` 后 `status.exit` 的 `code` 是模拟器退出码，还是 `down` 的信号？`down` 用强制结束，`code` 常为 null；`TargetStatusResult.exit_code` 允许 null（`target.rs:724-725`）。**建议**：写清“被信号结束时 `code` 为 null、`signal` 为信号编号”。
23. **`down` 超时**：`:145` 说 10 秒没结束 → `internal`；这时模拟器可能还活着，`down` 的 `--keep`/删除决定怎么办？**建议**：超时返回 `internal`，不删状态目录，保留进程号供下一次 `down`。
24. **`down` 不存在**：`:148` 说成功、`was_running=false`；宿主 `TargetDownResult.was` 该是 null 还是 `stopped`？0008 没写。**建议**：不存在 → `was=null`，`kept=false`。
25. **`up` 输出 `登录端口`**：`:104` 成功输出有 `登录端口`；`TargetUpResult` 没有这个字段。宿主是否记录、M2-7 怎么知道固定 2222？**建议**：写死 2222 并写进宿主记录，或把端口放进一个后续接口；不要只靠驱动输出。
26. **`up` 的 `emulator.argv` 进证据**：`:107` 说进证据；argv 里可能包含 `/work` 路径中的换行/控制字符，也可能包含用户文件名。**建议**：按 JSON 转义后进证据，并限制字符串长度；不要在错误消息里直接拼。
27. **`status` 的 `serial_bytes` 与 `TargetStatusResult`**：`:137` 输出 `serial_bytes`，结果类型没有；宿主是否另存、是否用于等待，没写。**建议**：宿主 `target.json` 记录，不放进 `TargetStatusResult`，除非契约类型增加。
28. **`target.json` 的字段**：§5.2 `:226` 只说“定义摘要、第几次启动、最近状态、已到阶段及依据”。类型、谁写、阶段是否包含 `source`/`at`、并发时谁赢，都没写。**建议**：给出字段表，阶段用 `StageReached`（`target.rs:708-716`）。
29. **`frames/` 的 50 张与 `target.down`**：L6 `:199` 说保留最近 50 张；§5.3 `:244` 只说驱动 down；0008 没有写宿主 `targets/<工位名>/frames` 在 `down` 不带 `--keep` 时删不删。L5 `:116` 明确要清掉帧与日志。**建议**：`down` 成功且 `kept=false` 时宿主删整个 `targets/<工位名>/`；`kept=true` 时保留。
30. **`target.up --file` 新目标时旧的 hosts 帧/日志**：`:239` 只说驱动 up；如果宿主 `targets` 里有旧帧，新目标应从空白目录开始。**建议**：`target.up --file` 新建时先清宿主 `targets/<工位名>/` 的帧/串口/记录，再写新记录。
31. **工位停机/恢复/重置/删除/归档**：`:246` 说宿主删 `targets`；但没有写**怎么停掉还在运行的被测机**、**工位里的 `/var/tmp/sysemble-target` 怎么清**。如果工位恢复旧检查点，旧状态目录可能又出现。**建议**：宿主在工位停机前先 `target.down`；工位恢复/重置后，对旧状态目录做一次“存在即当不存在”的清理或让下一次 `up --file` 清空；明确以宿主 `targets` 存在且与工位状态一致为准。
32. **宿主记录与驱动状态谁为准**：`:248` 说“不相信自己记的状态，先问驱动”；但 `:240` 的“不存在 + 不带 --file 的 up”直接返回 `NOT_FOUND`，`:245` 的“不存在 + down”直接成功，都没有问驱动。若宿主 `targets` 被删而工位状态目录还在，会出现“宿主说没有、驱动说有一台”的分裂。**建议**：定义一条同步规则：`target.status` 以驱动为准；宿主 `targets` 只是缓存；启动/停止前若两边不一致，先以驱动为准修正或清理。
33. **空盘与覆盖层上限**：§2 `:27-28` 不设上限；L4 `size_gb` 最大 1024（`:89`），`disks` 个数无上限。一个定义可以要求多块 1 TiB 空盘，覆盖层还可以长到基盘大小。**建议**：写总磁盘/覆盖层/状态目录上限，或至少写“由宿主预算与磁盘空间检查，失败返回 `SYSEMBLE_INTERNAL`/`BUDGET_EXCEEDED`”。
34. **串口日志无限增长**：§2 `:29` 只追加，无上限；长时间被测会写满状态目录。**建议**：每个 boot 日志设上限（例如 64 MiB），到达后停止追加并在 `status` 里报 `truncated`，或按段轮转。
35. **端口 2222 被占用**：§3 `:62`、§4.2 `:115` 固定转发到 2222，没有写被占用时怎么办、是否改端口、错误码。**建议**：`up` 前探测；占用返回 `internal`（或明确的 `busy`），消息给出端口；不要静默换端口。
36. **`frame` 与 `--out` 的大小/宽高**：§4.1 `:71` 只说写文件、给字节数与摘要；没有上限。宿主读回时若文件被换成符号链接、管道、超大文件、边读边改，没有规则；PNG 宽高也没上限。**建议**：宿主用不跟随符号链接、只读普通文件、非阻塞、大小上限、读完校验字节数与摘要；PNG 解码前限制宽高与总字节。
37. **标准输出 JSON 的解析**：§4.1 `:70` 只说“恰好一行 JSON 对象”；没有最大长度、字段 schema、数值范围、未知字段处理。宿主 `capture` 会读全部 stdout（`exec/mod.rs:161-176`、`process.rs` 的读取路径），工位可交回巨大输出。**建议**：上限（例如 1 MiB）、严格 schema、未知字段拒绝、数值范围检查；错误消息单独限长。
38. **驱动错误 `message` 进宿主错误/证据**：§4.1 `:88` 允许带模拟器标准错误最后几行；这些是工位里的文本，可能含控制字符、超长、提示注入。**建议**：宿主按纯文本、限长、去控制字符；不要把它当指令。
39. **路径拼接**：§4.1 `:71` 的 `--out`、§4.2 `:93` 的 `--launch`、§4.8 `:198-199` 的 `--from` 都是工位路径。0008 没有写宿主如何确保 `--out` 在交换目录内、如何处理 `..`/符号链接；L4 的 `/work` 规则只覆盖被测机定义路径。**建议**：宿主把交换目录作为根，拒绝 `..`、绝对路径和符号链接；`--from` 只允许宿主自己写的临时文件。
40. **镜像外部引用**：§3 `:60` 说用镜像工具认 `raw`/`qcow2`；§4.2 `:113` 把主盘当覆盖层的后端。恶意的 `qcow2` 可以带后端文件、外部数据文件或加密；模拟器打开覆盖层时会跟着这些引用读取工位或检验机里的其他文件，被测系统就可能经磁盘读到它们。**建议**：探测时拒绝 `backing-filename`、外部 `data-file`、加密；额外只读盘同样处理；封闭检验机里也一样。
41. **`镜像工具的信息查询` 本身**：§3 `:60` 说用它探测；如果它跟随外部引用，探测阶段就可能读到别的文件。**建议**：探测和运行都限制在同一目录/只读输入，并拒绝外部引用；不要只依赖 `镜像工具的信息查询` 的 `format` 字段。
42. **`--out` 的符号链接/硬链接**：见 36。工位里的 root 可以在共享交换目录把目标文件换成指向别处的链接；宿主若直接打开就会读错文件。**建议**：宿主 `O_NOFOLLOW`、检查 `nlink==1`、普通文件、大小上限、非阻塞，并在读取前后核对摘要。
43. **PNG 宽高与字节数**：§4.6 `:175-176` 的 `width`/`height`/`bytes` 是驱动说的；宿主不能直接信。**建议**：宿主读 PNG 头验证宽高与总字节，限制最大宽高/总字节；裁剪/放大前检查 region 是否在帧内（L5 `:155`）。
44. **`textbuf`/`frame`/`serial` 的大块输出**：§4.1 `:71` 的 `--out` 没有大小上限；`serial` 有 16 MiB 上限（`:157`），但 `frame`/`textbuf` 没有。**建议**：各自上限，超限 `invalid` 或宿主拒绝。
45. **`--resume` 与旧状态目录**：见 5/6。`vars.fd` 是 UEFI 变量区，恢复旧变量可能影响启动；0008 没写是否保留/重建。**建议**：resume 保留 `vars.fd`；缺失则 `not_found`；不静默重建。
46. **`down --keep` 与保存点**：§2 `:33` 的 `saves` 只占名；§4.4 `:147` 说 `--keep` 保留；`target.down` 不带 keep 删除。M2-8 的保存点与 `target.restore` 之间谁清理 overlay/状态，0008 没写；属 M2-8，但应在接口里留出。

---

## 4. 安全

**4.1 宿主读回的东西全部不可信。** 0008 没有给出与 L12“宿主读 `.git` 文件”同等级的限制（`M2-contract.md:402`）：只读普通文件、不跟随链接、不阻塞、大小上限、时间上限、逐级路径限制。驱动输出有四类入口：

- **标准输出的一行 JSON**：没有最大长度、字段 schema、数值范围；`capture` 会读全部 stdout（`exec/mod.rs:161-176`）。恶意工位可以让宿主内存爆掉或解析出越界字段。
- **`--out` 文件**：没有不跟随符号链接、普通文件、硬链接、大小上限、非阻塞、读取中变更校验。工位 root 可以把宿主准备读的路径换成符号链接或管道。
- **错误 `message`**：没有限长/去控制字符；宿主可能把它放进错误或证据。
- **PNG/文本**：没有宽高/字节数上限；`TargetFrameResult` 还要把图 base64 放进结果。

**4.2 镜像外部引用。** 这是比输出解析更严重的一条：`qcow2` 可以带后端文件、外部数据文件或加密；模拟器在工位里打开覆盖层时会跟随这些引用，读到工位/检验机里的其他文件，被测系统可能经虚拟磁盘读到并写到串口。0008 只写了“只接受 raw/qcow2”（`:60`），没有拒绝外部引用。封闭检验机里同样成立；检验机里的 `/run/sysemble` 与输出交换目录对模拟器进程是可读的，未经限制的外部引用会把这些内容带进被测系统。

**4.3 路径拼接。** 0008 的 `--out`、`--launch`、`--from` 都是工位路径；它没有写宿主如何限定在交换目录、如何拒绝 `..`/符号链接。L4 的 `/work` 规则只覆盖定义里的路径，不覆盖这些运行时路径。

**4.4 `Target*Result` 中的不可信文字。** `argv`、`emulator.version`、错误消息、串口/PNG/文本都可能带着工位里的控制字符或超长内容；L4 只规定口令不进证据，没有规定这些字段的转义/限长。宿主应在进证据前统一转义和限长。

**4.5 结论。** 0008 的宿主侧安全边界**没有写够**，与 L12 对 `.git` 的严格程度不在一个量级；至少要把“输出文件的安全打开、JSON 上限与 schema、PNG/文本上限、错误消息转义、路径限定、镜像外部引用拒绝”写成硬规定。

---

## 5. 做不做得到

**5.1 只用镜像清单里的程序与自身代码。**

- 模拟器、镜像工具、两套固件都在清单（`engine/vm/image/build/sysemble-vm.json` 的 `tools`）；0008 §1 `:15` 的“模拟器 + 镜像工具 + 自身代码”成立。
- **文本缓冲区**：S8b `:245` 用管理接口的内存转储从 `0xb8000` 读 4000 字节；这是模拟器能力，不靠外部程序。0008 没写地址/命令，但**做得到**，只是必须补。
- **截屏**：S7 `:20-21` 用管理接口截屏再转 PNG；S8b 只用截屏尺寸。0008 说“管理接口给 PNG，给不出自己编码”（`:173-181`），没写默认给什么格式；**需要 M2-B 实测**。
- **输入**：S8b 用管理接口发按键；0008 `keys` 可用。S2 的画面/按键不是本后端；0008 没混。
- **串口**：S15 `:36`、S18 `:34-35` 用串口套接字和日志；0008 §4.2 `:116` 一致。
- **端口转发**：S15 `:34` 有 2222 转发；0008 `:115` 一致。
- **无窗口显示**：S7/S15 `:35` 用无窗口显示加标准显示设备；0008 `:114` 一致。
- **纯软件模拟、多线程**：S7/S15 `:31` 一致。
- **不写 `cache=`**：S15 `:45-51` 一致。
- **UEFI/BIOS 机型**：BIOS 在 S15/S18 用过；x86 UEFI 的 `x86 UEFI 机型` + 固件组合在 0008 `:112` 写了，但实验记录里没有逐字命令；**没有验证过，需实测**。
- **aarch64**：清单有程序与固件，但实验记录没有 aarch64 的启动/画面/输入；**没有验证过**。
- **`target.save/load/saves`、`exec/put/get/sha256`** 是后续包；0008 只留名字，做不做得到不在本轮判。

**5.2 §4.2 命令行与实验记录逐条对照。**

| 0008 §4.2 | 实验记录 | 结论 |
|---|---|---|
| 纯软件、多线程（`:111`） | S15 `:31`、S18 `:30` | 一致 |
| x86 BIOS `pc`（`:112`） | S15 `:31`、S18 `:30` | 一致 |
| x86 UEFI x86 UEFI 机型 + 固件（`:112`） | 没有 x86 UEFI 的完整命令记录 | **未验证** |
| 主盘/额外盘接法、不写 cache（`:113`） | S15 `:25-36` | 一致 |
| 光盘只读（`:113`） | S15 `:33` 的 seed 只读 | 一致（但 seed 是当作磁盘还是光驱，见下） |
| 无窗口、标准显示设备、x86 键盘（`:114`） | S7 `:20-21`、S15 `:35` | 显示一致；键盘设备没有逐字记录 |
| 用户态网络、登录端口转发（`:115`） | S15 `:34` | 一致 |
| 一个串口，套接字 + 日志（`:116`） | S15 `:36`、S18 `:34-35` | 一致 |
| 管理接口（`:117`） | S15 `:37` 是 管理命令接口 套接字，S18 `:35` 是 none | 0008 说 管理接口；实验用的是 管理命令接口 或无监视器。驱动可以实现 管理接口，但“与实验命令行一致”不成立；**需补说明**。 |
| 不加“重启就退出”（`:118`） | S15 `:25`、`:31`、S18 `:30` 都带了这个选项 | **不一致**；需要说明实验是专为断电/串口，正式驱动不能照抄。 |
| 不加由镜像内容决定的选项（`:119`） | S15/S18 未加 | 一致 |

**5.3 §4.2 内部矛盾。**

- `:111-119` 是规定；`:97` 又说 `--resume` 不加 `--launch` 用存的那份；存的那份是否包含 `argv`、是否每次重启都重算 `argv`、`argv` 里的串口日志文件名变化，没有写。
- `:118` 不加“重启就退出”，但实验命令有；需明确实验不是产品命令行。
- `:112` 说 x86 UEFI `x86 UEFI 机型`，但 `target.frame` 的显示设备/键盘与 UEFI 是否兼容没有说明；aarch64 的显示设备也没有。
- `:114` x86 带键盘，但没有写键盘设备的具体接法；管理接口的按键注入是否需要该设备，0008 没给。
- `:115` 固定 2222，但没有冲突处理。

**5.4 标为“没有验证过”的清单不全。**

0008 §6 `:260` 只列了“截屏直接给 PNG”和“aarch64 的显示设备/键盘”；至少还应列：

- x86 UEFI 的完整启动/画面/输入；
- 管理接口的 管理接口 与实验里的 管理命令接口 的差异；
- 文本缓冲区在 x86 UEFI 下是否仍为 `0xb8000`/4000 字节；
- 端口 2222 冲突；
- `target.down` 的强制结束在被测系统侧的实际表现（S15 已有一类，但不是所有镜像）；
- 看护进程被杀/虚拟机重启后的恢复；
- 镜像外部引用拒绝；
- PNG 编码路径（S7 是转 PNG，不是驱动直接给 PNG）。

---

## 6. 该写而没写的

- **状态目录容量**：串口日志只追加、无上限（`:29`）；覆盖层/空盘无总量；`disks` 个数无上限（L4 `:89` 只限单盘大小）。会写满工位/检验机磁盘。
- **串口日志上限/轮转**：见上。
- **端口 2222 冲突**：见上。
- **工位恢复/重置/删除/归档后的状态目录**：见 3.31；`/var/tmp/sysemble-target` 在工位磁盘里，恢复旧检查点会带回旧状态；宿主 `targets` 删了，驱动状态还在。
- **宿主 `targets/<工位名>/` 与驱动 `/var/tmp/sysemble-target` 谁为准**：见 3.32；0008 自相矛盾（说以驱动为准，但“不存在 + 不带 --file 的 up”和“不存在 + down”不问驱动）。
- **`down` 不带 `--keep` 时宿主 `frames/`、`serial/`、`target.json` 是否删除**：L5 `:116` 要求清掉；0008 只说驱动删状态目录。
- **`up` 新建时旧宿主帧/串口是否清空**：见 3.30。
- **`target.status` 不在时 `NOT_FOUND`**：见 1.2。
- **`target.up` 启动失败后的状态目录与宿主记录清理**：L5 `:148` 要求不留；0008 留现场。
- **资源上限与预算**：内存 L4 有，磁盘/日志/帧没有。
- **`target.serial` 的 `--tail`、`--since` 默认值、行数上限**：L5 `:120` 与 `TargetSerialParams`（`target.rs:866-879`）没有在 0008 落地。
- **`target.status` 的 `stages`/`display_mode`/`last_frame_at`/`access`/`checkpoints`**：类型要求（`target.rs:719-738`），0008 没有写谁填。
- **`TargetUpResult`/`DownResult`/`FrameResult`/`InputResult` 的字段映射**：见 §2.2。
- **`target.ui`/`wait` 的接口**：0008 只给了底层 `textbuf`/`frame`/`serial`，没给 `ui`/`wait` 的宿主算法；M2-1 的状态机/接口需要它们。
- **`target.frame` 的 `png_base64` 与 `--out` 文件的关系**：L5 `:119` 说方法返回图片本身，命令行写 `--out`；0008 只写驱动文件，没写宿主如何填 base64。
- **`target.input` 的 `keys` 翻译表**：见 3.19。
- **`target.down` 的 `was`/`kept`**：见 3.24。
- **`target.status` 停止但 `exit` 未知**：`by: unknown` 怎么映射到 `exit_code`/`stopped_at`；没有写。
- **`--resume` 缺少覆盖层/固件变量/磁盘时的行为**：见 3.5。
- **`--resume` 的 `launch` 比较方式**：见 3.6。
- **`up` 清空状态目录失败**：见 3.7。
- **看护进程死亡/虚拟机重启**：见 3.3/3.4。
- **`status` 写记录与只读锁**：见 3.12。
- **`down` 超时后状态**：见 3.23。
- **PNG 宽高/字节数、JSON 上限、`--out` 安全打开、错误文本转义、镜像外部引用**：见 §4。
- **`main.media` 的 ISO 判定**：见 2.1。
- **`disks` 里的 ISO 是当磁盘还是光驱**：L4 `:77` 只写现成镜像只读；0008 `:61` 一律当磁盘。若镜像像 `seed.iso` 这样是 ISO，需说明是否仍走磁盘；否则被测系统可能找不到配置盘。
- **`access` 的通道与端口转发**：0008 只说 `登录转发端口字段`；`TargetUpResult.access`（`target.rs:662`）由宿主；M2-7 怎么知道固定 2222 没写。
- **`target.down --keep` 之后 `target.up --resume` 的失败路径**：见 3.5。
- **`target.up` 的 `emulator.argv` 进证据的转义/限长**：见 3.26。

---

## 必须改的（逐条）

1. **§5.3 `:243` 与 L5 `:146` 冲突：停着时带 `--file` 的 `target.up`。** 0008 说“先 down 清掉再新建”；L5 说“已经有一台被测机，带 `--file` 的 up → `BUSY`”。停着也是“有一台”。不改，宿主实现方会照 L5 返回 BUSY，驱动方会照 0008 清空并新建，同一个请求两种行为。
2. **§4.2 `:98` 与 L5 `:148` 冲突：启动失败。** 0008 等 10 秒、返回 `internal`、留状态目录；L5 是 20 秒、`TARGET_EXITED`、附最后 20 行、不留下覆盖层与半截状态。三处都要改：时限 20 秒，错误码 `TARGET_EXITED`，失败清理。
3. **§4.1 `:70-71`、§5.1 `:217` 没有宿主信任边界。** 宿主解析一行 JSON、读 `--out` 文件、收错误消息、收 PNG/文本时，必须有不跟随符号链接、只读普通文件、硬链接拒绝、非阻塞、大小上限、超时、schema/数值范围、文本转义。L12 `:402` 对 `.git` 的严格程度是参照；0008 现在等于把工位 root 交回的任何东西直接信任。
4. **§3 `:60`、§4.2 `:113` 没有拒绝镜像外部引用。** `qcow2` 的后端文件、外部数据文件、加密会让模拟器读到工位/检验机里的其他文件，被测系统可经磁盘读到并写到串口。必须在探测和运行时都拒绝；封闭检验机同样。只认 `raw/qcow2` 不够。
5. **§3 `:59` 的 `main.media` 没有 ISO 判定规则。** `TargetDefinition` 只有 `image`（`target.rs:177-210`），没有 media 字段；0008 说“定义里的 image 是 iso 时”，实现者只能猜扩展名/魔数/内容。必须写死一条（例如 `.iso` 后缀），否则同一份定义两边会一个当磁盘、一个当光驱。
6. **§4.7 `:189` 的 `textbuf` 没写地址和读法。** S8b `:245` 明确是从 `0xb8000` 起 4000 字节，经管理接口的内存转储；0008 只写“显存里那一块”。不写地址/命令，实现者写不出可对照的结果。
7. **§4.3 `:136` 的 `status.display` 说“问管理接口”，但 S8b `:266-269` 说没有显示模式查询。** 尺寸只能从截屏或最近一帧得到；0008 应改成“取最近一帧的尺寸，没有帧为 null”，否则实现者会去找不存在的接口。
8. **§5.1/§2.2 没有 `Target*Result` 的字段归属。** 至少 `target.up` 的 `created/arch/memory/display/access`、`down` 的 `was/kept`、`status` 的 `exit_code/stages/display_mode/last_frame_at/access/checkpoints`、`serial` 的 `text/offset`、`frame` 的 `png_base64/frame/region/scale/width/height`、`input` 的 `to` 必须说明由宿主补；`status` 的 `absent` 要映射 `NOT_FOUND`，不能填成 `TargetStatusResult`。不写，宿主和驱动各写一半。
9. **§5.3 `:246`、§5.2 `:222-229` 没有写宿主 `targets` 与驱动 `/var/tmp/sysemble-target` 的清理/一致关系。** 工位停机、恢复、重置、删除、归档后，工位里的状态目录可能还在；`target.down` 不带 `--keep` 时 L5 `:116` 要求清帧与日志，0008 只说驱动删状态目录。必须写清：宿主删 `targets`，驱动状态目录在下次 up 时清，或由宿主先 down；两者以谁为准。
10. **§2 `:25`、§4.4 `:149`、§4.3 `:134` 没有状态文件/锁/只读写规则。** `state.json` 字段、原子写、看护进程死亡、虚拟机重启后的旧套接字、`status` 只读却写记录、与 `up`/`down` 并发，都会让两个实现写出不同的状态。必须写字段表、锁的种类（进程死即释放）、`status` 的共享锁、旧套接字清理。
11. **§6 `:260` 的 aarch64 范围与 L4/L5/L6 冲突。** 0008 说 M2 里 aarch64 只保证串口、画面作为“没有量过”不承诺；L4 允许 aarch64，L5 的 `frame`/`ui`/`input` 和 L6 的模式判断没有给 aarch64 例外。要么在契约里明确 aarch64 只保证串口，要么 0008 不能单方面缩小。
12. **§2 `:27-29`、§3 `:62`、§4.2 `:115` 没有资源上限与端口冲突规则。** 空盘/覆盖层/串口日志没有总量上限；`disks` 个数无上限；固定 2222 被占用没有行为。磁盘写满、日志无限增长、端口占用都会在判定时变成 `internal`，而没有规定。
13. **§4.1 `:77-86` 的通用错误映射与 L5 的逐方法结果冲突。** `running` 统一映射 `INVALID_ARGUMENT`，但 L5 `:146`/`:150` 对 `target.up` 和保存点类是 `BUSY`；`not_running` 统一映射 `TARGET_EXITED` 或 `NOT_FOUND`，但 L5 `:149`/`:145` 的 `status`/`serial` 是例外。必须按方法改。
14. **§5.3 `:239`/`:244` 没有 `down` 后的宿主帧/日志清理与 `up --file` 新建时旧宿主数据清理。** L5 `:116` 要求 `down` 清帧/日志；0008 只写驱动状态目录。`target.up --file` 新建时旧 `targets/<工位名>/frames`/`serial` 若不清，会混入新目标。
15. **§4.2 `:99-107`/§4.3 `:129-137`/§4.4 `:147`/§4.5 `:159-161`/§4.6 `:175-177` 的字段与 `Target*Result` 类型没有对应表。** 见 2.2；至少 `target.up`/`down`/`status`/`serial`/`frame`/`input` 六处必须给“驱动输出 → 宿主结果”的映射。

## 建议改的（不拦）

- §4.2 `:97` 的“`--launch` 必须与存的一模一样”改成“逐字节相同”或“规范化 JSON 相同”；并写明 `--resume` 缺覆盖层/固件变量/磁盘时是 `not_found` 还是 `invalid`。
- §4.2 `:96` 的“状态目录存在而停着先清空”改成“宿主先 `down --keep`，驱动不负责清旧目录”；避免驱动在清半截时把状态弄坏。
- §4.2 `:98` 的 10 秒和 L5 的 20 秒统一；建议取 20 秒，并把“管理接口能回答”定义为 `status`/`query` 成功一次。
- §4.4 `:147` 的 `down` 成功后，宿主 `TargetDownResult.was` 用 null/`stopped` 明确；`kept=false` 时宿主删 `targets`。
- §4.5 `:157-161` 的 `--max-bytes` 与 L5 `:120` 的 `--tail` 分开；写清 `since`/`tail` 默认、行数、去控制序列由谁做。
- §4.6 `:173-181` 的帧格式：管理接口默认给什么、何时驱动编码、编码上限；继续标 M2-B。
- §4.8 `:202` 的键名映射表、`serial-write` 部分写/换行、`sent` 的结构化返回。
- §5.2 `:226` 的 `target.json` 字段表；`target.yaml` 摘要算法（L4 没规定）也写一句。
- §5.3 `:246` 的“工位恢复/重置”建议明确先 `target.down`，再删 `targets`；工位里的旧状态目录由下一次 `up --file` 清。
- §5.4 `:254` 的等待循环：串口/画面轮询频率、超时后回执字段、`wait --text` 在 `display:false` 时由宿主拒绝。
- §6 `:260` 的“没有验证过”补全：x86 UEFI 完整启动/画面/输入、管理接口 管理接口 与实验 管理命令接口 的差异、文本缓冲区在 UEFI 下的地址、端口 2222、看护进程死亡/虚拟机重启、镜像外部引用、PNG 编码。
- §4.2 `:118` 的“重启就退出”选项：明确 S15/S18 的命令行带它是实验专用，正式驱动不能照抄。
- §3 `:61` 的 `disks` 里的 ISO 是否当磁盘还是光驱；若仍当磁盘，写明 `seed.iso` 的用法。
- §4.2 `:115` 的 2222 冲突处理：`up` 前探测，占用返回 `internal`/`busy`，不要静默换端口。
- §4.1 `:88` 的错误 `message` 限长、去控制字符；`argv`/`version` 进证据也转义。
- §4.6/§4.7 的 `--out` 临时文件命名、同目录 rename、宿主读取前后摘要比对。
- §4.3 `:134` 的 `status` 写记录与 `up`/`down` 并发：用共享锁。
- §4.4 `:149` 的锁种类、陈旧锁、进程死自动释放。
- §2 `:27-29` 的每 boot 串口日志上限（例如 64 MiB）与超限行为。
- §2 `:27-28` 的空盘/覆盖层总上限，或明确交给宿主预算与磁盘检查。

---

## 未能核对（需要运行才能确认）

- **x86 UEFI（x86 UEFI 机型 + 固件）的完整启动、画面、键盘**：实验记录没有逐字命令；需要在一台工位/检验机里按 §4.2 起一台 UEFI 目标，确认固件变量副本、显示设备和输入。
- **aarch64 的启动、画面、输入**：实验记录没有 aarch64；需要按 §4.2 起一台，确认是否只能串口，以及 `frame`/`ui`/`input` 的实际能力。
- **截屏是否直接给 PNG**：S7 是截屏后转 PNG；需要确认管理接口的截屏格式与驱动编码路径。
- **文本缓冲区在 UEFI 下是否仍是 `0xb8000`/4000 字节**：S8b 只测了它的三张画面；需要在 UEFI 目标上复测。
- **`qcow2` 外部引用**：需要构造带后端/外部数据文件/加密的镜像，确认探测和运行时都会拒绝；本轮只读代码，不能构造运行。
- **端口 2222 被占用**：需要在工位里占用 2222 后 `target.up`，确认错误码与消息。
- **`--out` 符号链接/硬链接/管道/超大文件/边读边改**：需要宿主侧实现后，用构造的交换目录测试；本轮只能判设计缺口。
- **看护进程被杀、虚拟机重启**：需要实际运行后杀看护进程/重启工位，确认 `status` 的 `stopped`/`unknown` 与 `down` 的恢复。
- **串口日志写到一半读取**：需要让被测机持续写串口，在写的同时 `serial`，确认偏移/下一轮。
- **`target.down` 的强制结束在所有镜像上的表现**：S15 是一种镜像；本轮不能起模拟器。
- **PNG 宽高/大小上限、JSON 解析上限**：需要宿主实现后做对抗输入；本轮只能给设计规则。
- **`target.status` 的 `stages`/`display_mode`/`last_frame_at` 计算**：需要 M2-2/M2-3 的宿主逻辑；本轮没有实现。
- **`target.serial` 的 `--tail`**：需要宿主实现后对照 L5；本轮只看到驱动没有 tail。

---

## 建议的最小修改顺序

1. 先改 §5.3 停着 + `--file`，与 L5 `:146` 对齐（BUSY；要新建先 `target.down`）。
2. 改 §4.2 启动失败：20 秒、`TARGET_EXITED`、失败清理；与 L5 `:148` 对齐。
3. 补 §5.1/§2.2 的 `Target*Result` 映射，尤其 `status` 的 `absent`/`stages`/`display_mode` 和 `up/down` 的字段。
4. 补 `launch.json` 的 ISO 规则、`textbuf` 地址、`status.display` 来源。
5. 补宿主信任边界、镜像外部引用拒绝、资源/端口/日志上限。
6. 补状态目录与宿主 `targets` 的清理/一致规则、锁/状态字段、aarch64 范围。
7. 其余建议。

---

## 附：本轮没有做的事

- 没有运行构建、测试、模拟器或 `tools/` 脚本。
- 没有改动 0008、契约、代码或测试。
- 没有查看/结束任何人的进程，没有碰 `/tmp/m210`、`/tmp/m2b`、`target/`。
- 只新建了本文件。

## 第二轮

对象：`docs/design/0008-target-driver.md` 第二稿（437 行）。只读复核；没有运行构建、测试或模拟器，没有改动 0008 或代码。第一轮的 15 条逐条核对如下，随后是第二轮的新问题。

## 1. 第一轮 15 条逐条

| # | 状态 | 证据与说明 |
|---|---|---|
| 1 停着时带 `--file` 的 `target.up` | **已改** | §5.4 `:348` 改为 `SYSEMBLE_BUSY`，与 L5 `:146` 一致。 |
| 2 启动失败 | **已改，但带契约变更** | §4.2 `:161-165`：20 秒、`start_failed`、`stderr_tail`、宿主换 `TARGET_EXITED`；新建失败删目录；再启动失败保留覆盖层，列在 §7 第 2 条。20 秒/错误码/新建清理已对齐 L5 `:148`；再启动保留覆盖层需要契约修订。 |
| 3 宿主信任边界 | **部分改** | §5.2 `:310-320` 新增了输出上限、严格结构、数值范围、`--out` 安全打开、PNG、文字、路径。仍有 `since > size` 的矛盾和交换目录/输入文件未覆盖；见新问题。 |
| 4 镜像外部引用 | **部分改** | §3 `:115` 拒绝后端文件、外部数据文件、加密；但 §4.2 `:159` 的再启动只复核覆盖层的底层路径/格式，不复核主盘/额外盘/覆盖层本身的外部引用；见新问题。 |
| 5 ISO 判定 | **已改，需契约** | §3 `:105` 以文件名后缀（不分大小写）判定，§7 第 1 条；判定规则本身确定，但这是 L4 的新规则，需修订 4。 |
| 6 文本缓冲区 | **已改** | §4.7 `:278` 写明 `0xb8000`、4000 字节、每格字符/属性。 |
| 7 `status` 的画面尺寸 | **已改** | §4.3 `:223` 不再报尺寸/模式；§5.6 `:400` 由宿主从帧得出。 |
| 8/15 结果字段归属 | **大体改** | §5.6 `:389-412` 覆盖了 `TargetUpResult`、`DownResult`、`StatusResult`、`SerialResult`、`FrameResult`、`UiResult`、`InputResult`、`WaitResult` 的字段；`TargetExec/Copy`（M2-7）和保存点（M2-8）仍留空，属正常范围。仍有个别边界：`display_mode` 取不到帧时按 `graphics`（`:400`）与 L6 的模式判断、`since > size`、`stages` 的空值等；见下。 |
| 9/14 宿主记录与状态目录清理 | **部分改** | `instance`（§1 `:19-22`）、§5.4 `:339-357`、`target.down` 删整个 `targets`（`:350`）、工位停机/恢复删 `targets`（`:355`）。但“宿主有记录、驱动说没有”的 `target.down` 和 `target.up --file` 被统一成 `NOT_FOUND`（`:354`），与 L5 `:116`/`:114` 的成功/新建不一致；见新问题。 |
| 10 `state.json`、锁、`status` 不写 | **已改** | §2.1 `:45-62` 有字段表、原子写、只读者；§2.2 `:64-69` 有 `文件锁`、只读容忍、管理接口/串口锁；`status` 从 `:211` 起明确不写。 |
| 11 aarch64 范围 | **已改** | §4.2 `:203` 给出显示设备/键盘，§6 `:428` 列为未验证，不再缩小契约范围。 |
| 12 资源上限与端口 | **部分改** | 端口被占走 `start_failed`（`:165`）；空盘/覆盖层/驱动串口日志不设上限，§6 `:422` 说明盘写满时模拟器暂停；宿主串口有 64 MiB 上限（§5.3 `:329`）。是否接受见“建议”。 |
| 13 逐方法错误映射 | **大体改** | §4.1 `:127` 只留驱动含义，§5.5 `:359-387` 逐方法映射。`target.down` 的 `not_found` 和“宿主有记录、驱动说没有”的 `up --file` 仍有冲突；见新问题。 |

**第一轮 15 条里没有一条是原样没动；** 1、5、6、7、10、11 已完整；2 带 §7 契约；3、4、8/15、9/14、12、13 仍有新的边界问题，下面分开列。

## 2. 第二轮整篇复核

### 2.1 与契约一致

- **停着带 `--file`**：§5.4 `:348` 与 L5 `:146` 一致。
- **启动失败**：§4.2 `:161-165` 的 20 秒/`start_failed`/`TARGET_EXITED`/新建清理与 L5 `:148` 一致；再启动保留覆盖层是 §7 第 2 条，需要 L5 修订。
- **不存在 + `target.down`**：L5 `:116` 说“没有被测机时照样成功”；§5.4 `:345` 的“没有记录 + down”成功，但 `:354` 又把“驱动说这台不存在”统一成 `NOT_FOUND`。这两条在“宿主有记录、驱动说没有”时冲突。**必须改。**
- **不存在 + `target.up --file`**：L5 `:114` 的方法表说 `--file` 新建；§5.4 `:354` 对“宿主有记录、驱动说没有”返回 `NOT_FOUND`，没有先删记录再按“没有”新建。**必须改。**
- **目标运行中 + 保存点类**：§5.5 `:382` 把 `running` 映射 `BUSY`，与 L5 `:150` 一致。
- **目标运行中 + `target.up`**：§5.5 `:368` `BUSY`，与 L5 `:146` 一致。
- **停止 + `wait`/`ui`/`frame`/`input`**：§5.5 `:374`/`:378`/`:381` 映射 `TARGET_EXITED`，与 L5 `:149` 一致。
- **没有第一帧**：§5.5 `:375` `NOT_READY`，与 L5 `:153` 一致；`ui` 是宿主，M2-2。
- **`serial --since` 超过末尾**：§4.5 `:251` 成功、`next=size`，与 L5 `:156` 一致；但 §5.2 `:315` 的数值检查 `since ≤ next ≤ size` 会拒绝这个合法结果。**必须改。**
- **`display: false`**：§5.5 `:385` 列了 `ui`/`frame`/键盘 `input`/`wait --text`，与 L5 `:152` 一致。
- **区域/缩放/键名**：§5.5 `:385` 由宿主判断，与 L5 `:154-155` 一致。
- **L2–L7、L11**：没有看到新的冲突；§4.2 `:177-203` 的命令行覆盖了 S15/S18 跑过的部分，未跑过的单列，方向对。L11 的强制结束/不写 `cache=` 在 §4.2 `:190`、§4.4 `:231` 中保留。
- **修订 3**：§5.4 `:356` 写了工位已归档同样 `NOT_READY`，与 L12 修订 3 一致。

### 2.2 与已入库类型

- **`TargetUpResult`**：§5.6 `:393-394` 覆盖 `created`、`arch`、`memory_mb`、`display`、`access`；类型字段见 `target.rs:653-664`。**完整。**
- **`TargetDownResult`**：`:395-396` 覆盖 `was`、`kept`；`target.rs:683-690`。**完整**，但 `was` 在“宿主有记录、驱动说 absent”时应为 `null`，`kept` 为 false；文档的 `:354` 先返回 `NOT_FOUND`，结果不会产生。
- **`TargetStatusResult`**：`:397-403` 覆盖 `state`、`exit_code`、`stopped_at`、`started_at`、`stages`、`display_mode`、`last_frame_at`、`access`、`checkpoints`；`target.rs:719-738`。**完整。** `display_mode` 在无帧时取 `graphics` 与 L6 的模式判断之间需要确认；`stages` 为空时怎么表示没写。
- **`TargetSerialResult`**：`:404-405` 覆盖 `text`、`offset`；`target.rs:887-895`。**完整**，但 `since > size` 的数值规则冲突。
- **`TargetFrameResult`**：`:406-407` 覆盖 `frame`、`png_base64`、`region`、`scale`、`width`、`height`；`target.rs:851-864`。**完整。** `frame.digest` 是驱动报的整帧摘要，`width/height/taken_at` 取驱动；`png_base64` 是裁剪放大后的图；类型里 `frame` 说的是整帧，`width/height` 说的是返回图；一致。
- **`TargetUiResult`**：`:408-409` 只写 `frame` 和“其余 M2-2”；`target.rs:813-825`。**完整**（M2-2）。
- **`TargetInputResult`**：`:410-411` `sent`、`to`；`target.rs:948-955`。**完整。**
- **`TargetWaitResult`**：`:412` 全由宿主；`target.rs:783-796`。**完整**（M2-2）。
- **`TargetExecResult`/`CopyResult`/`Checkpoint`/`Restore`/`Diff`**：§4.9 `:299` 留给 M2-7/M2-8；不在 0008 的字段表里，属正常。
- **`TargetDefinition` → `launch`**：§3 `:95-109` 有逐字段来源；`TargetDefinition` 的 `apiVersion`、`boot_timeout_s`、`access` 用户名/口令/私钥不进启动说明，已说明。`main.media` 用后缀规则（§7 第 1 条）；`disks` 的 `.iso` 一律磁盘（`:106`）。**没有发现字段漏项**，但 `launch` 的 `登录转发端口字段` 来自 `登录通道端口`，`TargetDefinition` 的 `登录类型` 默认 22（`target.rs:109-113`），一致。

### 2.3 会迫使实现者猜的地方

- **`instance` 的失败顺序**：宿主记录有、驱动 absent 时 `target.down`/`up --file` 该成功/新建，文档 `:354` 却统一 `NOT_FOUND`（见 2.4）；这是会直接写成两种行为的地方。
- **`target.down` 的 `not_found`**：§5.5 `:371` 只列共同错误，未列 `not_found`；§5.4 `:354` 又说统一 `NOT_FOUND`。实现者不知道 `target.down` 遇到 absent 是成功还是 NOT_FOUND。
- **`since > size`**：§4.5 `:251` 与 §5.2 `:315` 直接冲突；宿主实现者会照 §5.2 拒绝，照 §4.5 又该成功。
- **`display_mode` 无帧**：`:400` 说取不到帧就是 `graphics`；L6 `:183` 说模式由帧的尺寸和文本缓冲区判断，`ui` 无第一帧是 `NOT_READY`（L5 `:153`）。`status` 没有帧时是否 `graphics` 需要一句。
- **`stages` 空值**：`TargetStatusResult.stages` 是 `Vec<StageReached>`（`target.rs:731`），空就是空数组，但 0008 没写“没有阶段时是空数组”；不算大。
- **`target.down` 的 `was`**：`:395` 把 `absent` 映射 `null`；但 §5.4 `:354` 先返回 `NOT_FOUND` 的情况根本没有 `TargetDownResult`。
- **`start_failed` 的再启动回滚**：`:163` 说“把 boot 与 state.json 改回调用之前”，但没有说备份哪个文件、`watcher_pid`/`pid`/`pid_start`/`stopped_at`/`exit` 如何恢复；实现者要自己设计。**建议补一条“启动前把 state.json 复制成 state.before.json，失败后原子恢复；没有这个文件就 invalid”。**
- **`up` 新清旧目录**：`:154` 说“有模拟器还活着就先结束它，再清”；结束失败/清空失败返回什么，没说。
- **`up --resume` 的文件核对**：`:159` 写“覆盖层、各空盘、vars.fd”；主盘是光盘时没有覆盖层，`bios` 时没有 `vars.fd`；“该有的”能推断，但值得写清。
- **`down` 的退出码/信号**：`:231` 强制结束；`state.exit` 的 `code`/`signal` 恰有一个非 null（`:220`）；`down` 自己记 `exit.by`，`code` 是 null 还是 signal，没写。**建议**：被信号结束 `code=null`、`signal=15/9`。
- **`down` 超时**：`:231` 10 秒不到 `internal`；此时是否保留目录/进程号，没写。
- **`serial` 的 `--out` 空文件**：`:251` 说空文件；临时名/rename/摘要 `sha256` 对空文件也有值；`bytes=0` 的 `sha256` 是空串摘要，没写，但能推断。
- **`serial` 的 `--max-bytes` 与 `since`**：`:241` `--since` 必填；`TargetSerialParams.since` 可选（`target.rs:872-874`）；宿主 `target.serial` 命令 L5 `:120` 有 `--since`，可推断。
- **`serial` 读取时 `size` 与 `next`**：`:250` `next=since+bytes`；`since > size` 时 `bytes=0`、`next=size`，与 `next=since+bytes` 不等；`since > size` 是特例，已写。**但 `since+bytes` 若溢出**，整数非负；`u64` 不会，类型没写。建议加 `u64`。
- **`frame` 的 PNG**：`:261` 说对管理接口执行截屏，文件名是状态目录临时文件；`截屏` 是命令名；0008 第一轮已讨论。`format=png` 是否所有模拟器版本都支持，未验证。
- **`textbuf` 的 `内存转储`**：`:278` 用命令名和地址；`内存转储` 在管理接口里怎么走（直接命令还是人可读命令的封装）没写；实现者可能猜。
- **`keys` 的 `hold`**：`:291` “按住的时长 50ms”，但管理接口的按键命令是否有 `hold-time` 参数、是否由驱动自己 sleep 50ms、发送后是否要等 `hold+gap`，文本说“不等按键放开”，但“按住时长”的实现方式没写。
- **`keys` 最多 32**：`:291`；宿主 `TargetInputParams.keys` 无上限（`target.rs:910-912`）；`§2.2` 说宿主分几次调用，但宿主怎么把一次 `target.input`（可能 100 个键）分成多次、`sent` 怎么汇总，§5.6 `:410` 只写“各次之和”，可推断。
- **`serial-write` 最多 65536**：`:294`；宿主 `TargetInputParams.text` 可能超过；§2.2 只说 keys 分几次，没说 `serial-write` 怎么分；`§5.6` `sent` 用 bytes 之和，可推断。
- **`target.down` 清 `targets`**：`:350` 写“宿主删整个 `targets`”；`target.up --file` 新建时 `:343` 也写“清残留”；`target.down` 无记录时 `:345` 只调驱动，宿主本来无记录；清楚。
- **`target.up` 新建时 `targets` 清残留**：`:343` 写“可能残留的东西”；具体清哪些（target.yaml? frames? serial? target.json?）没写；建议“清 `targets/<工位名>/` 整个目录”。
- **`target.down` 无记录时的 `was`**：`:345` “成功，was null”；`:395`；清楚。
- **`target.status` 宿主有记录、驱动 absent**：`:354` 删记录/NOT_FOUND；清楚，但 `target.down` 同句不例外。
- **`target.status` `saves`**：驱动 `saves`；M2-8 之前恒空（`:222`）；`TargetStatusResult.checkpoints`；清楚。
- **`target.status` `display_mode`**：`:400`；无帧 `graphics`；参见上。
- **`target.status` `last_frame_at`**：宿主 target.json；没有帧 null；清楚。
- **`target.input` `sent`**：`TargetInputResult.sent` 对键盘是“发出了多少次按键”，文档 `:410` 说 `sent`/`bytes` 之和；对 `text` 逐字符多次调用时，`sent` 是字符数；对 `keys` 是项数；类型说明 `target.rs:952-953` “发出了多少次按键（或多少字节，送到串口时）”；一致。
- **`target.wait`**：`§5.7` 只写循环；`TargetWaitResult` 的 `source`/`line`/`frame_digest`/`stage`/`waited_ms` 全部宿主；M2-2；可以。
- **`target.exec/copy`**：M2-7；没有。
- **`target.checkpoint`**：M2-8；没有。
- **`target.down` 的删除状态目录**：`4.4` `:233` 删除整个状态目录；`targets` `:350`；`instance`；清楚。
- **看护进程死亡**：`§2.1` 有 `watcher_pid`；`§4.3` 只看模拟器 pid/boot_id；看护进程死、模拟器活时，`status` 仍 `running`；`down` 可以杀；但 `state.exit` 何时写、`watcher_pid` 失效、`down` 谁写，没写。**建议**。
- **虚拟机重启**：`status` 看 `vm_boot_id`；`pid_start`；`exit` unknown；清楚；但 `管理接口/serial/lock` 旧文件清理没有（§2.2 锁是文件，`文件锁` 自动释放；套接字 `up` 会删? **`:159` 说删两个旧套接字**；`status` 不删；`up` 删；清楚）。
- **`up` 失败后主机/驱动状态**：new 清理；resume 保留；host record；清楚。
- **`target.down` 无记录用新 instance**：`:345`；driver `down` `:233` 不同编号也删；清楚；但“driver 不存在、宿主有记录”的 down 没写。
- **`target.up --file` 无记录**：`:343`；driver new `:154` 旧目录不同编号杀掉清；清楚。
- **`target.up` 新时 `instance` 冲突**：`:152` launch instance 必须等于 `--instance`；宿主生成；清楚。

### 2.4 `instance` 机制的事件顺序

逐条看：

- **宿主写 target.json 之前崩溃，驱动 up 已成功**：宿主无记录；下次 `target.down` 无记录会用新 instance 调驱动；驱动见不同编号，`:233` 先结束/删；`target.up --file` 无记录也用新 instance，`:154` 先结束/清；`target.status` 无记录直接 `NOT_FOUND`，但旧模拟器仍可能在跑。**不会留下谁也停不掉的模拟器**：`target.down` 仍能清掉；只是 `target.status` 暂时说谎。可接受，建议在无记录时 `status` 也可选地向驱动问一次，或明说“无记录不等于已停”。
- **驱动成功、宿主没收到回答**：同上，无记录；`down`/`up --file` 可清。
- **宿主删了 target.json、驱动 down 还没做**：如果宿主先删记录再调驱动，`target.down` 无记录会带新 instance；驱动旧编号不同，`:233` 删。不会丢。**顺序应是先驱动 down 再删记录**；文档 `:350` 是“驱动 down，然后宿主删”，正确。
- **驱动 down 成功、宿主删 target.json 失败**：宿主有记录、驱动 absent；`target.down` 按 `:354` 会 `NOT_FOUND`，但 L5 应成功；**这是新问题**，且如果用户重试 `target.down` 仍 `NOT_FOUND`，看起来“停不掉”（实际已经停了）。必须改。
- **工位恢复**：宿主 `targets` 删，旧状态目录可能带回；驱动旧 instance；无记录；`down`/`up --file` 用新 instance 清；`up` 无 file 无记录 `NOT_FOUND`；不会留下停不掉。**可。**
- **运行时重启**：宿主从 `target.json` 读；驱动同 instance；status 现算；可。若 target.json 丢失，按无记录；down/up 清；可。
- **宿主有记录、驱动状态目录 absent**：`status` absent -> 删记录/NOT_FOUND；`target.down` 按 L5 应成功，文档 `:354` 做 `NOT_FOUND`；**必须改**。`target.up --file` 应作为“没有目标”新建，文档 `:354` 做 `NOT_FOUND`；**必须改**。`target.up` 无 file 应 `NOT_FOUND`，正确。
- **宿主有记录、驱动状态目录另一个 instance**：`status` absent -> 删记录/NOT_FOUND；`target.down` 应成功（L5），`target.up --file` 应新建（L5）；文档 `:354` 都 `NOT_FOUND`。**同上。**
- **宿主无记录、驱动状态目录另一个 instance 运行**：`target.down` 无记录新 instance，驱动 `:233` 不同编号删除；`target.up --file` 新 instance，`:154` 杀/清；可。
- **宿主无记录、驱动状态目录另一个 instance 停着**：`target.up --file` 清；`target.down` 删；可。
- **宿主无记录、驱动状态目录同 instance 运行/停着**：不可能由正常宿主产生；如果手工构造，`target.down` 用新 instance 不同 -> 删；`target.up --file` 新 -> 清；可。
- **宿主记录与驱动状态目录同 instance，但宿主认为停着、驱动认为运行**：`status` 现算 -> 运行；`target.up --file` 在 host table 先看 host record 有 -> BUSY；`target.up` 无 file -> resume，driver 说 running -> BUSY；`target.down` 成功；可。
- **宿主记录与驱动同 instance，但驱动停着、宿主认为运行**：`status` 现算 -> 停；`target.up` 无 file resume；`down`；可。
- **`target.down` 无记录、驱动状态目录同 instance?** 新 instance 不同，driver :233 deletes; 可。
- **结论：** `instance` 机制能在“宿主记录丢失/旧状态目录”下回到一致；**唯一的硬缺口是 `:354` 对“宿主有记录、驱动 absent”的 `down`/`up --file` 统一 `NOT_FOUND`**。另外 `status` 无记录直接 `NOT_FOUND` 会让旧模拟器暂时“看不见”，但 `down`/`up --file` 能清；建议在无记录时明说“以驱动为准，必要时先清”。没有“谁也停不掉”的路径，因为 `down` 总会带新编号把旧目录删掉。

### 2.5 §5.5 与 L5 失败表

- `target.up`：invalid/not_found/new、not_found/resume、running、start_failed；覆盖 L5 `:145-148`。**`start_failed` 只有 up**；好。
- `target.status` absent：`:370`；覆盖 L5 `:145`。
- `target.down`：`:371` 只有共同三种；L5 `:116` 的无目标成功没有落点。**必须改。**
- `target.serial` not_found：`:372`；stopped 照常；覆盖 L5 `:145`/`:149`。
- `target.frame`/`ui`：not_found/not_running/not_ready/unsupported；覆盖 L5 `:145`/`:149`/`:153`。`display:false` 由宿主 `:385`。
- `target.input`：not_found/not_running/invalid；覆盖 L5 `:145`/`:149`/`:154`；`display:false` 宿主。
- `target.wait`：not_found/not_running/stopped；覆盖 L5 `:145`/`:149`/`:160`。
- `target.checkpoint`/restore/diff：running/not_found；覆盖 L5 `:146`/`:150`/`:151`。
- **`target.down` 的 absent 和“有记录、驱动 absent”**：新问题。
- **`target.up --file` 有记录、驱动 absent**：新问题。
- **`target.ui` 的 `not_ready`**：`:375` 包括 ui；L5 `:153`；好。
- **`target.frame` 的 `not_ready`**：好。
- **`target.wait` 的 `not_running`**：`:381`；好。
- **`target.wait` 的 `not_found`**：`:380`；好。
- **`target.input` 的 `invalid`**：`:379`；好。
- **`target.serial` 的 `since>size`**：不是错误映射，是数值检查。
- **`target.up` 的 `start_failed`**：TARGET_EXITED；好。
- **`target.up` 的 `not_found` 新建 vs resume**：`:366-367`；好。
- **`target.up` 的 `running`**：BUSY；好。
- **`target.up` 的 `invalid`**：INVALID；好。
- **`target.down` 的 `not_found`**：坏。

### 2.6 §5.6 与 `Target*Result`

- `TargetUpResult`：created/arch/memory/display/access 完整（`:393-394`）。
- `TargetDownResult`：was/kept 完整（`:395-396`）；但 `was` 的 absent 分支在 `:354` 被 `NOT_FOUND` 截断。
- `TargetStatusResult`：9 个字段完整（`:397-403`）；`display_mode` 的 graphics fallback / `stages` 空值要写；`exit_code` 的 null 与类型一致。
- `TargetSerialResult`：text/offset 完整（`:404-405`）；`since>size` 数值检查冲突。
- `TargetFrameResult`：frame/png_base64/region/scale/width/height 完整（`:406-407`）；`frame` 的 `digest` 是整帧，`width/height` 是整帧，`png_base64`/`width/height` 是裁剪放大后的；类型没有说整帧还是返回图，但 `TargetFrameResult.frame` 注释是“整帧的摘要、尺寸与时间”（`target.rs:856-857`），一致。
- `TargetUiResult`：frame + 其余（`:408-409`）；M2-2。
- `TargetInputResult`：sent/to（`:410-411`）。
- `TargetWaitResult`：全部（`:412`）。
- `TargetExec/Copy`、`Checkpoint/Restore/Diff`：M2-7/M2-8；不在表，正常。
- **没有漏掉的字段**；`TargetStatusResult` 的 `display_mode` 和 `stages` 是唯一需要再解释的。
- **`TargetDownResult.kept`**：`:396` “请求带 --keep 并且 was 不是 null”；L5 `:116` `--keep` 保留；down 无目标 + keep 不存在；`kept=false`；好。
- **`TargetUpResult.created`**：`:393` `--file` true；再启动 false；但 **宿主有记录、驱动 absent 的 `up --file`** 如果按新目标创建，created true；文档 `:354` NOT_FOUND；见新问题。

### 2.7 安全

**§5.2 的改进是实质性的，但还不够：**

- **输出文件**：`:316` 从交换目录句柄出发、不跟随符号链接、普通文件、硬链接数 1、大小上限、读取限时、摘要核对；好。**漏了“交换目录本身/中间目录被换成符号链接”**：宿主若用 `control_dir/target/out` 的路径每次打开，`target` 或 `control_dir` 被工位换成符号链接时，`O_NOFOLLOW` 只挡最后一段；必须从已打开的目录句柄逐段 `openat` 且每段不跟随链接。**必须改。**
- **输入文件**：宿主写进交换目录的 `launch.json`、`keys`/`serial-write` 的 `--from` 被工位 root 改掉，驱动会按改后的内容执行；宿主没有校验。封闭检验机里没有 agent，工位自测里 agent 有 root，自测结果本来不可信，但至少应写明“输入文件由宿主写、驱动读；工位自测不保证定义未被改；判定机里没有 agent”。**建议**。
- **JSON**：64 KiB、严格结构、数值范围；好。**`since ≤ next ≤ size` 与 `since>size` 冲突**；**必须改**。
- **PNG**：`width/height` 1–4096、像素量 4096²、自己解；好。
- **文字**：message/stderr_tail/argv/binary/version 限长、控制字符；好。
- **路径**：`:319` 宿主不拿驱动内容打开路径；好。
- **内容**：串口/帧/文本只当数据；好。
- **镜像外部引用**：`:115` 的检查列了后端、外部数据、加密；但 **`:159` 再启动只检查覆盖层的底层路径/格式**，主盘/额外盘/覆盖层本身可被改造成带外部引用；**必须改**。**探测命令本身是否跟随外部引用**也未验证。
- **`镜像工具的信息查询`**：字段名字是否覆盖所有外部引用（例如 `backing-filename`、`full-backing-filename`、`format-specific.data.data-file`、`encrypted`）需要实测；**不确定**。
- **错误消息**：`:318` 限长/控制字符；好。
- **输出临时文件**：`:125` 临时名+改名；好。
- **交换目录句柄/输入**：见上。
- **L12 `.git` 的严格程度**：§5.2 已接近，但缺“中间目录”和“输入文件”。
- **镜像内容读工位/检验机文件**：§3 只拒绝列出的一些字段；`镜像工具的信息查询` 是否还列出别的字段（如 `backing-filename-format` 之外的 `data-file` 变体），未验证；**必须至少把“再启动复核”和“输入路径”补上**。
- **封闭检验机**：`§5.2` 对驱动输出同样适用；`§1` 说没有 agent；镜像外部引用仍可读检验机文件；§3/§4.2 必须覆盖。

### 2.8 做不做得到

- **模拟器/镜像工具/固件**在清单；§1/§4.2 只使用它们；好。
- **文本缓冲区**：S8b `:245` 已用内存转储；§4.7 写地址/长度；可。
- **截屏**：S7 `:20-21` 用截屏再转 PNG；§4.6 仍标 M2-B；可，**未验证**。
- **输入**：S8b 用管理接口发键；§4.8 用同一批命令；可。
- **串口**：S15/S18；可。
- **端口转发**：S15；可。
- **无窗口显示**：S7/S15；可。
- **纯软件模拟、不写缓存**：S15；可。
- **UEFI**：x86 UEFI 命令在 §4.2 “没跑过”单列；aarch64 也是；**未验证**。
- **aarch64 显示/键盘**：§4.2 `:203` 给了写法，§6.5 未验证；**可能做不到**；文档已要求回主脑，不自行换。
- **`内存转储`/`截屏`/`send-key` 在管理接口**：§4.2 `:200` 说“两种接口同一批命令，但没经这一种跑过”；**未验证**。
- **`keys` hold**：S8b 只测按键注入，没测 50ms 按住；**未验证**。
- **截图 PNG**：M2-B。
- **`镜像工具的信息查询` 字段**：未验证。
- **结论：** 做得到，但 **§4.2 “跑过的” 组不完整**：S15/S18 的完整命令包含磁盘 `-drive ... if=半虚拟化`、`-重启就退出选项`，0008 的“跑过”组没有磁盘行、也没有 `-重启就退出选项`；磁盘行被移到“没跑过”并改了写法。**这不是抄错，但“跑过”组的标题会让实现者以为整条机器命令已经跑过。** 应改成“跑过的部分”或把 S15/S18 的完整命令附上，再列出正式驱动的差异。**建议**。
- **§4.2 “没跑过”组**：`-管理接口`、`-monitor none`、`if=none`+`半虚拟化磁盘设备`、`bootindex`、`光盘设备`、`x86 UEFI 机型`+固件、`-vga none`、aarch64 设备；没有明显写错的选项（`-管理接口 unix:...,server=on,wait=off`、`-monitor none`、固件存储 unit 0/1、`-device 半虚拟化显示设备`/`通用控制器`/`键盘设备` 都是常规写法），但全部未跑过；文档已标 M2-1 验证，好。
- **`-重启就退出选项`** 的差异已解释（`:193`）；好。
- **`-drive if=none`/`半虚拟化磁盘设备`** 与 S15 `if=半虚拟化` 不等价之处：`if=半虚拟化` 用默认的 PCI 槽位/设备，`半虚拟化磁盘设备` 显式；参数不同但语义应等价，需实测；文档标未跑过。
- **`光盘设备`** 在 `x86 UEFI 机型` 上？ **x86 光盘主盘**可能用 `pc` 或 `x86 UEFI 机型`；`光盘设备` 是否有 IDE 控制器取决于机型；**可能写错**；文档未跑过，应作为验证项。**建议**。
- **`-device 半虚拟化显示设备` 与 `-device 通用控制器`/`键盘设备`** 在 aarch64 `virt` 上：常规，但未跑过；文档。
- **`-vga none`**：x86 `-display none -vga none` 与 `-vga std` 二选一；文档。**未跑过**。
- **`-m`/`-smp`**：好。
- **`-cpu`**：0008 `:189` 明确不写，实验也没写；好。
- **`-netdev`**：好。
- **`-chardev`/serial**：好。
- **`-管理接口`**：实验用 管理命令接口；0008 用 管理接口；未跑过。
- **`-monitor none`**：S18 有；S15 用 管理命令接口 监视器；0008 用 管理接口 + `-monitor none`；未跑过。
- **`-drive file=... if=none`**：S15 用 `if=半虚拟化`；未跑过。
- **`-device 光盘设备`**：未跑过；可能机型问题。
- **`-drive if=固件存储`**：未跑过。
- **`-device 半虚拟化-gpu`**：未跑过。
- **`-device 键盘设备`**：未跑过。
- **`-vga none`**：未跑过。

### 2.9 该写而没写的

- **`target.status` 无记录时是否问驱动**：§5.4 `:346` “其余 target.* NOT_FOUND，不问驱动”；旧模拟器可能还在跑；`target.down` 能清，但文档应明说“无记录不等于已停”。
- **`target.down` 无记录**成功，但宿主有记录、驱动 absent 时 `:354` `NOT_FOUND`；见新问题。
- **`target.up --file` 有记录、驱动 absent**：应新建；`:354` `NOT_FOUND`；见新问题。
- **`target.status` 无帧时 display_mode**：`:400` graphics；L6 无帧的语义没写。
- **`target.status` `stages` 空**：空数组；建议明确。
- **`start_failed` 再启动的回滚**：怎么备份/恢复 state 未写。
- **`start_failed` 的 `stderr_tail` 最多 20 行/400 字节**；好。
- **`down` 被信号结束的 `code`/`signal`**：写清。
- **`down` 超时**：保留目录/pid；未写。
- **`up` 清旧目录失败**：未写。
- **`up --resume` 的主盘是光盘时 overlay 不存在**：文件核对要按 media 分支；未写。
- **`up --resume` 的固件变量缺失**：`invalid`/重建；`:159` 说缺了 invalid；好。
- **`up --resume` 的主盘/额外盘外部引用**：未写；见新问题。
- **输入文件被工位改**：未写；建议。
- **交换目录本身/中间目录符号链接**：未写；必须。
- **`--out` 读 5 秒、大小、摘要**：好。
- **`serial` 的 `--max-bytes` 上限、宿主 `--tail`**：§5.6 写；好。
- **`serial` `since>size`**：矛盾；必须。
- **`serial` 的 `sha256` 空文件**：可推断。
- **`frame` PNG 的 `format=png`**：未验证；§6.2。
- **`textbuf` 的 `内存转储` 经管理接口的封装**：未写。
- **`keys` hold 实现**：未写。
- **`keys` 32/`serial-write` 65536**：§2.2 只提 keys 分批，`serial-write` 没提；`TargetInputParams.text` 长文本怎么分批没写。
- **`target.input` `text` 转键码表**：上一轮已提；这一稿仍只说“宿主一张固定美式键盘表”；没给表/边界（大写、标点、非 ASCII）。**建议**给表或规则。
- **`target.wait` 的轮询频率/超时回执**：§5.7 有；`TargetWaitResult` 字段由宿主；好。
- **`target.down` 清 `targets`**：有；`target.up` 新清残留：有；具体范围没写。
- **`target.up` 新建时旧 `targets` 清理**：有。
- **`target.down` 无记录不删宿主记录**：本来没有。
- **`target.status` host record driver absent**：删；好。
- **`target.serial` absent**：删；好。
- **`target.frame` absent**：删；好。
- **`target.input` absent**：删；好。
- **`target.wait` absent**：删；好。
- **`target.checkpoint` absent**：M2-8。
- **`target.down` absent**：坏。
- **`target.up --file` absent**：坏。
- **`target.up` no file absent**：NOT_FOUND；好。
- **`target.up --file` stopped**：BUSY；好。
- **`target.up` running**：BUSY；好。
- **`target.down` running**：success；好。
- **`target.down` stopped**：success；好.
- **`target.down` keep**：success；好.
- **`target.down` no keep**：deletes state and targets; good.
- **`target.down` no record** driver new; good.
- **`target.down` host record driver absent** bad.
- **`target.up --file` host record driver absent** bad.
- **`target.status` host record driver absent** NOT_FOUND; good.
- **`target.status` driver absent no record** host returns NOT_FOUND without driver; good.
- **`target.serial` host record driver absent** NOT_FOUND; good.
- **`target.frame` host record driver absent** NOT_FOUND; good.
- **`target.input` host record driver absent** NOT_FOUND; good.
- **`target.wait` host record driver absent** NOT_FOUND; good.
- **`target.checkpoint` host record driver absent** NOT_FOUND; M2-8.
- **`target.down` host record driver absent** bad.
- **`target.up --file` host record driver absent** bad.

## 3. §7 两条

1. **L4：image 怎样算 iso**：按文件名后缀（不分大小写）是确定的、可复现的，且不会让启动方式取决于镜像内容；**合理**。合同修订应写在 L4 `:69` “image 是 iso”那一句之后，明确“以 `.iso` 结尾（不分大小写）为光盘，否则为磁盘；`disks` 里的 `/iso` 仍按只读磁盘接入”。后半句建议也写，以免 `seed.iso` 的接法两边不一致。**这是第三处**：`disks` 的 `.iso` 是否光驱，L4 `:77` 现在只说“现成镜像只读接入”，0008 `:106` 定为磁盘。
2. **L5：再启动失败是否留覆盖层**：**合理**。删掉覆盖层会丢掉用户之前安装的系统；启动失败常因端口/内存/临时问题，与盘无关。但 L5 `:148` 的“不留下覆盖层与半截状态”是对 `up` 全体的字面；合同应明确“新建失败不留；再启动失败保留覆盖层与保存点，只回滚 boot/state/log”。**写进 L5 `:148` 那一行**。这也顺带说明“半截状态”指本次启动的临时文件，不是旧覆盖层。
3. **第三个需要契约先写的**：**宿主记录与驱动状态不一致时的对外结果**。0008 `instance` 机制规定“驱动说没有这台”，但 L5 `:116` 的 `target.down` 无目标成功、`:114` 的 `target.up --file` 新建与 0008 `:354` 的统一 `NOT_FOUND` 冲突；建议在 L5 `:145`/`:116` 或 L12 的状态机里加一句：“驱动说这台不存在时，`status`/`serial`/`frame` 等按不存在；`target.down` 按没有目标成功；`target.up --file` 按没有目标新建；`target.up` 不带 `--file` 按没有目标 `NOT_FOUND`。”这不算新增能力，只是把 `instance` 失配的对外行为写死。
4. **另一个候选（可不写进契约）**：`target.status.display_mode` 在没有帧时取 `graphics`。L6 `:183` 说模式由帧+文本缓冲区判断；没有帧时 `ui` 是 `NOT_READY`（L5 `:153`）。`status` 的 display_mode 是 M2-2 的实现细节，可以只在 0008/实现报告里写；如果契约要管，写在 L6 的模式判断一句。

## 4. 新的必须改

1. **§5.2 `:315` 与 §4.5 `:251` 冲突：`since > size`。**
   - §4.5：`since` 大于日志长度是成功，`bytes=0`，`next=size`。
   - §5.2：数值范围要求 `since ≤ next ≤ size`。
   - 当 `since > size` 时，`since ≤ next` 不成立，宿主会把合法的成功回答当成“不合规”`INTERNAL`。
   - 必须把范围改成 `next ≤ size` 且 `next = min(since, size)`（或明确 `since > size` 是特例）。

2. **§5.4 `:354` 与 L5 `:116` 冲突：`target.down` 的 absent。**
   - L5：没有被测机时 `target.down` 照样成功。
   - 0008：驱动说这台不存在时，宿主删记录，对外 `SYSEMBLE_NOT_FOUND`（`:354`），`§5.5` `target.down` 也没有 `not_found` 行（`:371`）。
   - 宿主有记录、驱动状态目录被删/换过时，用户重试 `target.down` 会得到 `NOT_FOUND`，看起来“停不掉”；实际已经停了。必须把 `target.down` 的 absent 改成成功（`was=null`、`kept=false`），删记录后返回。

3. **§5.4 `:354` 与 L5 `:114` 冲突：`target.up --file` 遇到宿主有记录、驱动 absent。**
   - L5：`target.up --file` 是新建；没有目标时应新建。
   - 0008：驱动说不存在时统一删记录、`NOT_FOUND`（`:354`），没有回到“没有记录”的 `:343` 新建分支。
   - 当驱动状态目录丢了但宿主记录还在（或工位恢复后状态目录被删）时，用户带 `--file` 本应能重新创建，却得到 `NOT_FOUND`。必须让 `target.up --file` 在确认驱动 absent 后删记录并按“没有”新建；`target.up` 不带 `--file` 才 `NOT_FOUND`。

4. **§4.2 `:159` 的再启动只复核覆盖层，没有复核外部引用。**
   - §3 `:115` 只在新建时检查主盘/额外盘的 `backing-filename`/`data-file`/`encrypted`；§4.2 `:159` 再启动只核对覆盖层的底层路径和格式。
   - 主盘、额外盘、覆盖层本身在两次启动之间都可被改（工位里可写）；再启动时模拟器仍会跟随新的外部引用，读工位/检验机里的文件。必须在再启动前对主盘、每个额外盘、覆盖层重新做 §3 的外部引用检查，并拒绝任何一项。

5. **§5.2 没有覆盖交换目录本身/中间目录被换成符号链接。**
   - `:316` 的 `--out` 安全打开只说“从交换目录的句柄出发、不跟随符号链接”，没有说 `control_dir/target` 这级中间目录被工位换成符号链接时怎么办。宿主要按 `control_dir` 的稳定句柄逐段打开、每段不跟随链接，否则工位可以把 `target` 指到宿主别的目录。
   - 这是一条宿主安全边界，与 L12 `:402` 同级；不写实现者只会对最后一段用 `O_NOFOLLOW`。

6. **§4.2 `:159` 的再启动失败回滚没有定义 state 的备份。**
   - `:163` 说“把 boot 与 state.json 改回调用之前的样子”，但没有 `state.before` 文件、哪些字段、失败后再失败怎么办；实现者会各自发明。
   - 这是“两边对不上”的风险：宿主记录与驱动 `state.json` 的 `boot`/`watcher_pid`/`pid`/`stopped_at`/`exit` 可能不一致。建议规定“启动前复制 state.json 为 state.before.json；失败后原子恢复；没有备份文件就 `invalid`”。

7. **§7 的 `disks` `.iso` 规则要一并写进 L4。**
   - §7 第 1 条只写主盘 `image` 的后缀；§3 `:106` 明确 `disks` 里 `.iso` 仍按磁盘接入。L4 `:77` 的 `seed.iso` 是额外盘；如果契约不写，另一边可能把它当光驱。**这是第三处契约**（不是新能力，是接口形状）。

## 5. 建议改的

- **“跑过的”命令行组不完整**：S15/S18 的完整命令有磁盘 `-drive ... if=半虚拟化`，0008 的“跑过”组没有磁盘行；磁盘行被移到“没跑过”并改成 `if=none` + `半虚拟化磁盘设备` + `bootindex`。建议把标题改成“跑过的部分”，或附 S15/S18 的完整命令并列出正式驱动的差异；否则实现者会以为整条机器命令已经跑过。
- **`keys` 的按住时长**：写明是驱动自己等 50ms 再发下一个，还是管理接口有 `hold-time`；一次最多 32、宿主如何拆分 `target.input` 的 100 个键。
- **`serial-write` 的分批**：最多 65536；宿主如何把更长的 `text` 分批，`sent` 如何汇总。
- **`target.input` 的键名表**：给固定表/规则（大写、标点、非 ASCII），不要只说“宿主一张美式表”。
- **`target.status.display_mode` 无帧**：写清“没有帧时为 `graphics`”还是“`none`/空”；L6 `:183` 的模式判断没有无帧分支。
- **`stages` 空数组**：写一句。
- **`down` 被信号结束的 `code`/`signal`**：写清。
- **`down` 超时**：是否保留目录/进程号。
- **`up` 清旧目录失败/`start_failed` 清目录失败**：错误码和保留内容。
- **`up --resume` 主盘是光盘时没有覆盖层、`bios` 没有 `vars.fd`**：文件核对按 media/firmware 分支写。
- **`start_failed` 的再启动回滚**：加 `state.before.json`。
- **`status` 无记录时是否问驱动**：建议明说“无记录不等于已停；`target.down` 会带新编号清掉旧目录”。
- **输入文件**：宿主写进交换目录的 launch/keys 可被工位 root 改；建议写“自测结果不保证定义未被改，判定机没有 agent”，并让宿主对输入文件写摘要。
- **端口 2222 的 `start_failed`**：文档已写；建议在错误 `message` 里明确“端口被占用”，不要只靠 stderr_tail。
- **资源**：空盘/覆盖层/串口日志不设上限、盘写满时模拟器暂停，§6 `:422` 已说明；这符合 L4 没有限制，但建议把“状态目录所在盘写满”列为未验证项（§6.6 没有列）。`disks` 个数无上限也建议在实现报告里量。
- **`镜像工具的信息查询` 字段**：`format-specific.data.data-file` 的确切 JSON 路径、`backing-filename`/`full-backing-filename` 是否都出现，建议列为未验证；只凭文档不能确定。
- **aarch64 的 `-device 半虚拟化显示设备`/`通用控制器`/`键盘设备`**：未验证；文档已列。
- **`光盘设备` 在 UEFI 机型上的可用性**：未验证；文档已列。
- **`-vga none`**：未验证；文档已列。
- **`-display none -vga std` 与 `-device 半虚拟化-gpu` 的组合**：aarch64 没有 `-vga`；x86 有；文档没混，但建议明确“x86 用标准显示设备，aarch64 用半虚拟化显示设备”。
- **`target.down` 无记录时的 `was`**：已写 null；好。
- **`target.status` `saves`**：M2-8 之前空数组；好。
- **`target.up` 新建时 `targets` 清残留**：写清清整个目录；好。
- **`target.down` 宿主删整个 `targets`**：已写；好。
- **`target.down` no `--keep` 驱动删状态目录**：§4.4 `:233`；好。

## 6. 没能核对

- **x86 UEFI 的 x86 UEFI 机型 + 固件**：只凭文档，未跑；§4.2 “没跑过”已列，需实测。
- **aarch64 的 virt + 显示设备/键盘**：未跑；§6.5 已列。
- **管理接口的 `内存转储`/`截屏`/`send-key`**：实验用的是另一种管理命令接口；未跑；§4.2 `:200` 已列。
- **截屏直接给 PNG**：M2-B；未跑。
- **文本缓冲区在 UEFI 下是否仍为 `0xb8000`**：S8b 只在 BIOS 上读过；§6.3 已列。
- **外部引用检查字段是否完整**：`format-specific.data.data-file` 的 JSON 形状、`full-backing-filename` 是否总是出现、`镜像工具的信息查询` 是否跟随外部引用；未跑；§6.7 已列，但只列了“带外部引用的 qcow2 被拦”，没列字段名/探测是否读；本轮的“未验证”清单可以再具体。
- **端口 2222 被占用**：未跑；§6.6。
- **看护进程被结束、虚拟机重启**：未跑；§6.6。
- **`--out` 交换目录本身/中间目录符号链接**：未跑；§5.2 只写了文件级，建议加“交换目录句柄”。
- **`keys` 50ms 按住、32 项上限、`serial-write` 65536**：未跑；§6.4 只列按住 50ms，没列 32/65536。
- **`target.down` 被信号结束的 `code`/`signal`**：未跑。
- **`start_failed` 的 state 回滚**：未跑。
- **宿主 `Target*Result` 的实际序列化**：未跑；只按类型对表。
- **`instance` 的随机源/唯一性**：32 位十六进制，未跑；碰撞概率极低，但没有规定随机源。
- **`state.json` 的 `watcher_pid`/`pid_start` 在重启后**：未跑。
- **宿主 `target.json` 的 `instance` 丢失/写失败**：未跑；只按事件顺序推理。

## 7. 结论

**必须先改：§5.2 的 `since > size`、§5.4 的 `target.down` absent 和 `target.up --file` 遇到驱动 absent、§4.2 再启动的外部引用复核、§5.2 的交换目录/中间目录符号链接、§4.2 再启动失败 state 回滚，以及 §7 的 `disks` `.iso` 契约句。**

前五条会导致宿主把合法成功当 `INTERNAL`、用户停不掉/建不出一台实际不存在的目标、或模拟器在再启动时读到工位/检验机里的其他文件；最后两条是把已经写下的行为补进契约，避免两边各写一半。

**§7 第 1 条（ISO 后缀）和第 2 条（再启动保留覆盖层）本身合理，可以作为契约修订 4 的两处；第三处也要写：`disks` 里的 `.iso` 固定按只读磁盘接入，不按光驱。** 在这三处契约修订生效之前，不能开工；生效之后，再把上面六条代码/文档问题改完，才能作为 M2-1 的输入。

## 第三轮

对象：`docs/design/0008-target-driver.md` 第三稿（448 行）。只读复核；没有运行模拟器，没有起真实虚拟机。设计指纹 `907dc2a14ceb` 与开工时一致。契约已按修订 4 改了 `docs/plan/M2-contract.md`；本轮第三稿与修订 4 的对齐问题单列。

## 1. 第二轮 7 条逐条

| # | 状态 | 证据 |
|---|---|---|
| 1 §5.2 的 `since > size` | **已改** | §5.2 `:322` 改成 `next ≤ size`，且 `next = min(since, size) + bytes`；§4.5 `:258` 的 `since > size` 特例（`bytes=0`、`next=size`）现在满足这条公式。 |
| 2/3 `target.down` absent、`target.up --file` 遇驱动 absent | **已改** | §5.4 `:361` 改为“删记录后按‘没有’那几行重新处理”；`target.down` 成功（`:378`），`target.up --file` 新建；`target.up` 不带 `--file` 与其余方法 `NOT_FOUND`。§5.5 `:378` 有 `target.down` 的 absent 成功行。 |
| 4 再启动的外部引用复核 | **已改** | §4.2 `:164` 第 3 步重做 §3 检查：主盘、每个带 `path` 的盘、覆盖层、空盘；覆盖层底层路径/格式；空盘无底层/无外部数据；$3 `:116` 的字段清单。 |
| 5 `--out` 交换目录逐级打开 | **已改** | §5.2 `:323` 从工位目录（宿主、不与工位共享）的句柄起逐级打开，每级不跟随符号链接、都是目录；文件不跟随、普通、硬链接 1、非阻塞、大小上限、5 秒、摘要核对。 |
| 6 `state.before.json` 回滚 | **已改** | §2 `:36` 状态目录文件；§4.2 `:166` 再启动前复制；`:170` 失败改名盖回；成功删；盖不回 `internal`。 |
| 7 §7 三处 | **已改** | §7 `:440-446` 三处：主盘 `.iso` 后缀；`disks` 的 `.iso` 仍按只读磁盘；再启动失败保留覆盖层/空盘/保存点。 |
| 附加：命令行组标题、再启动文件核对、`display_mode`/`stages`、未验证项 | **大体已改** | §4.2 `:186` 改为“实验里跑过的部分”；`:163` 再启动文件核对按光盘/BIOS 分支；§5.6 `:406-407` 的 `stages`/`display_mode`；§6 `:430-438` 加了外部引用字段与盘写满两项。 |

**结论：第二轮 7 条都已按文字改到位。** 下面是新发现的问题，其中两条是“改出了新问题”。

## 2. 与修订 4 之后的契约对齐

- **L4 主盘 `.iso`、`disks` 的 `.iso`**：§3 `:106-107` 与 L4 `:86` 的修订 4 一致；§7 第 1、2 条也一致。
- **L5 再启动失败**：§4.2 `:170` 与 L5 `:148` 的修订 4 一致（新建不留；再启动回到调用前，覆盖层/空盘/保存点原样）。
- **L5 工位不在 ready / 已归档**：§5.4 `:363` 的行为与 L5 `:141`/`:167` 的修订 4 一致（`BUSY`/`PROTECTED`）；**但这句的末尾仍说“这两处契约现在的文字写的是 `SYSEMBLE_NOT_READY`”**，修订 4 已经把契约改成 `BUSY`/`PROTECTED`。**这是新问题：文档的现状描述已过期。**
- **L5 `PROTECTED` 描述**：修订 4 的 L5 `:139` 仍写“删除被引用的检查点”，没有把已归档工位写进去；0008 `:363` 用 `PROTECTED` 的行为本身对，但契约描述仍窄。**需要契约改，不是 0008 的代码问题。**
- **0008 顶部的依据**：`:4` 仍写“含修订 1–3”，修订 4 已经存在；**这是新问题**，第三稿应写“含修订 1–4”。
- **§7 末尾 `:448`** 仍写“修订 4 里另有两处……契约写的是 ‘沿用 M1 的 NOT_READY’ …已归档…NOT_READY”，修订 4 的正文已经改成 `BUSY`/`PROTECTED`。**这是新问题**：它把“修订 4 之前的状态”当成“现在”。
- **§7 开头 `:442`** 仍写“随本文一起送复核，通过后以修订 4 写进契约，在那之前 M2-1 不开工”；修订 4 已在契约里，第三稿的措辞应改成“修订 4 已写入/待生效”，否则读者不知道当前是哪一步。
- **其余**：§5.4 `:361` 的“没有”分支、`target.down`/`target.up --file` 的处理与修订 4 不冲突；`target.up` 不带 `--file` 在驱动 absent 时 `NOT_FOUND`，与 L5 一致。

## 3. 新问题

### 3.1 必须改：再启动失败时“覆盖层原样”目前保证不了

§4.2 `:170` 承诺再启动失败后“覆盖层、空盘、保存点原样不动”；`:166-170` 只备份/恢复 `state.json`，没有备份覆盖层。

- 正常启动（`:168`）是派生看护进程后直接启动模拟器；`up` 等管理接口握手。**模拟器在被杀掉之前可能已经启动固件/内核并写覆盖层**（端口被占、管理接口 20 秒不应答等失败并不要求模拟器完全没开始运行）。
- 一旦写了覆盖层，`state.before.json` 只能恢复 `state.json`，不能恢复覆盖层内容；L5 `:148` 说“覆盖层、空盘、保存点原样不动”就无法保证。
- 这是**行为与契约不一致**，不是文档措辞：新建失败删目录没问题；再启动失败的“原样”承诺必须靠启动方式保证（例如先让处理器停住、管理接口握手完成后再放行，失败时从未放行），或先复制/快照覆盖层并在失败时换回。0008 现在两者都没写。
- **必须改**：给再启动失败加一条可执行的保证；否则 L5 `:148` 的“原样”是做不到的承诺。

### 3.2 必须改：修订 4 之后的“现状”引用过期

- `:4` “含修订 1–3”应写“含修订 1–4”。
- `:363` “这两处契约现在的文字写的是 `SYSEMBLE_NOT_READY`”已不成立；修订 4 的 L5 `:141` 是 `BUSY`/`PROTECTED`。应改成“修订 4 之前写的是 `NOT_READY`；修订 4 已改为 `BUSY`/`PROTECTED`”。
- `:448` 同样把修订 4 之前的文字当成现在；应改成“修订 4 已把 ... 改为 ...”。
- `:442` “通过后以修订 4 写进契约”应说明修订 4 已在契约，第三稿是在修订 4 之后复核。
- 这些不是代码行为，但**M2-1 输入要与现行契约一致**；不改，两边会拿不同版本的契约对照。

### 3.3 仍不建议当“必须”的

- §4.2 `:186` 的“跑过的部分”仍没有磁盘行（磁盘在“没跑过”一组），但标题已改“部分”，并明确说磁盘换了写法；不再像第二轮那样声称整条机器命令跑过。建议补 S15/S18 的完整命令作为附录。
- §5.2 `:314` 承认宿主写进交换目录的输入文件（启动说明、按键列表）可能被工位 root 改掉，只在自测里影响自己；判定机没有 agent。这可以接受，但建议写“自测结果不保证定义未被改；判定机没有 agent”，现在的句子已接近。
- §5.6 `:407` 的 `display_mode` 在取不到帧时填 `graphics`；L6 `:183` 的模式判断没有无帧分支，`target.ui` 无第一帧是 `NOT_READY`（L5 `:153`）。`status` 的 `display_mode` 是 M2-2 的细节，可以在实现报告里写；若要进契约，写在 L6。
- §6 `:429` 的不设上限（空盘/覆盖层/驱动串口日志）与 L4 没有总量限制相符；盘写满时表现为暂停、`status` 仍 `running`，可接受为 M2 的已知限制；建议在 M2-1 报告里量一次。
- §6 `:437` 的外部引用字段：`format-specific.data.data-file` 的 JSON 路径、`full-backing-filename` 是否总出现、探测本身是否打开被引用文件；未验证。
- §5.2 `:322` 的 `since`/`next` 已经改对；但 `next`/`bytes` 的类型没有写“非负整数”，§4.1 `:125` 已写“整数都是非负十进制”，可推断。
- §4.2 `:208` 的 x86 UEFI `x86 UEFI 机型` 与 §4.2 `:210` 的 aarch64 设备：未验证，§6 `:431`/`:435` 已列。
- §4.2 `:207` 的 `内存转储`/`截屏`/`send-key` 在管理接口上的写法：未验证，§6 `:431` 已列。
- §5.4 `:363` 的 `SYSEMBLE_BUSY` 对不在 `ready` 的工位：与 `ready_access` 一致；`env.inspect` 也走这条；好。
- §5.5 `:382` 的 `target.ui/frame` 第一帧 `NOT_READY`：与 L5 `:153` 一致；命令行超时消息留 M2-2，和修订 4 的“没有改的”一致。

## 4. 与 `Target*Result` 字段

第三稿 §5.6 `:398-419` 的字段表比第二稿完整，逐项对 `target.rs`：

- `TargetUpResult`：`created`、`arch`、`memory_mb`、`display`、`access`（`:400-401`）；完整。
- `TargetDownResult`：`was`、`kept`（`:402-403`）；完整；`was` 的 absent→null 与 §5.4 `:361` 一致。
- `TargetStatusResult`：`state`、`started_at`、`stopped_at`、`exit_code`、`stages`、`display_mode`、`last_frame_at`、`access`、`checkpoints`（`:404-410`）；完整。
- `TargetSerialResult`：`text`、`offset`（`:411-412`）；完整；`offset` 是宿主自己那份总字节数，与类型“这次启动的偏移”一致。
- `TargetFrameResult`：`frame`、`png_base64`、`region`、`scale`、`width`、`height`（`:413-414`）；完整；`frame.digest` 是整帧，`png_base64` 是裁剪放大后的图，类型注释与表一致。
- `TargetUiResult`：`frame` + 其余（`:415-416`）；M2-2。
- `TargetInputResult`：`sent`、`to`（`:417-418`）；完整。
- `TargetWaitResult`：全部（`:419`）；M2-2。
- `TargetExec/Copy`、保存点：M2-7/M2-8；不在表，正常。
- **结论：没有漏字段或说错类型。** `display_mode` 的 graphics fallback 和 `stages` 空数组是语义说明，不是字段缺失。

## 5. `instance` 与状态清理

第三稿的 `instance` 机制与 §5.4 `:361` 解决了第二轮的核心事件顺序：

- 宿主记录没有、驱动状态目录还有旧编号：`target.down` 带新编号，驱动 `:240` 不同编号也删；`target.up --file` 带新编号，驱动 `:155` 先结束/清；不会留下谁也停不掉的模拟器。
- 宿主有记录、驱动说 absent：§5.4 `:361` 先删记录，`target.down` 成功、`target.up --file` 新建、`target.up` 无 file 与其余方法 `NOT_FOUND`；与 L5 一致。
- 宿主写记录前崩溃、驱动成功：宿主无记录；`target.down`/`target.up --file` 可清；`target.status` 无记录直接 `NOT_FOUND`，旧模拟器暂时看不见，但 `target.down` 能清。**建议**在无记录时明说“无记录不等于已停”，方便 agent 排障。
- 工位恢复/重启、运行时重启：§5.4 `:362` 宿主删 `targets`；驱动旧目录编号无人认领，下一次新建/`target.down` 时清；与 `instance` 一致。**没有看到“谁也停不掉”的路径。**
- 但 §4.2 `:170` 的覆盖层问题（3.1）会让“再启动失败回到调用前”不成立；这与 `instance` 无关，但是状态承诺的一部分。

## 6. 安全复核

- §5.2 `:321-327` 的输出上限、严格结构、数值范围、`--out` 逐级不跟随、硬链接 1、大小/时长/摘要、PNG 解码、文字限长/控制字符、路径不用于打开文件；比第二轮完整。
- **仍有两个边界：**
  - **输入文件**（启动说明、按键列表）宿主写进交换目录后，工位 root 可以改；`:314` 承认“只影响自测”，判定机没有 agent。**可以在自测里影响自测结果**；如果宿主把自测结果当证据，需要另加约束。当前 `target.up`/`target.input` 的输入文件没有摘要回读；建议至少写明“自测不保证输入未被改，判定机无此问题”。
  - **交换目录的每一级**：`:323` 已从工位目录句柄逐级不跟随，覆盖了第二轮；`--out` 文件本身、硬链接、大小、摘要都好。
- **外部引用**：`:116` 的字段清单、`:164` 的再启动复核都在；但：
  - `镜像工具的信息查询` 是否真的不打开被引用文件、`format-specific.data.data-file` 的 JSON 形状、`full-backing-filename` 是否总出现，没有验证（§6 `:437` 已列）。
  - **再启动失败后覆盖层可能已被写**（3.1），这不是“外部引用”但影响“原样”承诺。
- **PNG**：严格；没有外部程序。
- **错误文本**：`message`/`stderr_tail`/`argv`/`binary`/`version` 限长/换控制字符；好。
- **结论**：输出侧的安全边界基本够了；输入侧/外部引用探测仍有“未验证/自测”边界，建议写清，不拦提交。

## 7. 做不做得到

- **文本缓冲区**：地址/长度明确；可。
- **截屏**：仍是 M2-B 未验证；可。
- **输入**：按键/串口写；可。
- **串口**：可。
- **端口转发**：可。
- **UEFI/aarch64**：未验证；§6 `:431-435` 已列。
- **`-S`/暂停启动**：0008 没写，但 3.1 需要。
- **再启动失败回滚**：`state.before` 可恢复 state，覆盖层不行；3.1 必须补。
- **外部引用**：字段清单/再启动复核在；实测未做。
- **命令行组**：S15/S18 的“跑过”组仍只列了网络/显示/串口，磁盘在“没跑过”；标题已改“部分”，可以接受；建议附完整命令。
- **`-重启就退出选项`**：明确不加；与实验差异已解释；好。
- **aarch64 显示/键盘**：给了写法，未验证；好。

## 8. 该写而没写的

- **再启动失败时覆盖层如何保持不变**（3.1）。**必须。**
- **§5.4 的“契约现状”引用**（3.2）。**必须。**
- **顶部依据“修订 1–4”**（3.2）。**必须。**
- **§7 的“以修订 4 写进契约”时态**（3.2）。**必须。**
- **无记录时 `target.status` 是否问驱动**：建议明说“无记录不等于已停；`target.down` 会清”。
- **`target.status.display_mode` 无帧**：建议在 M2-2 报告写清，不在 0008 硬规定。
- **`serial-write` 长文本分批**：§2.2 只提 keys 32 分批，`serial-write` 65536 未写宿主怎么分；`TargetInputParams.text` 可能更长。
- **`target.input` 的键名/大写/标点/非 ASCII 表**：仍只说“宿主一张美式表”。
- **`message` 的 `sent`**：§4.8 `:299` 错误对象多 `sent`；§5.2 `:321` 严格结构是否允许这个额外字段？建议在 §5.2 明确“错误对象允许 `sent`/`stderr_tail` 等 §4 写明的额外字段”。
- **`stderr_tail` 在 `start_failed` 的 `message`/`stderr_tail`**：§5.2 严格结构；允许。
- **`state.before` 的失败**：§4.2 `:170` 盖不回 `internal`，目录保持；建议写“保留 state.before 供人工取”。
- **盘写满**：§6 `:429` 说不设上限、模拟器暂停；建议把“状态目录盘写满”列入 §6.8 的未验证（已列）。
- **`disks` 个数/总量**：不设上限；建议实现报告量。
- **`target.down` 的 `was`**：§5.4 `:361` absent→null；好。
- **`target.down --keep` 不存在**：`:352` 不调驱动；`:358`；好。
- **`up --resume` 主盘光盘/BIOS 分支**：`:163` 已写。
- **`up --resume` 文件缺**：`:163` invalid；好。
- **`up --resume` `state.before` 成功后删**：`:170`；好。
- **`up` 新建失败删除状态目录**：`:170`；好。

## 9. 结论

**必须先改：**

1. **§4.2 `:170` 的再启动失败“覆盖层/空盘/保存点原样”目前保证不了。** 模拟器可能在管理接口就绪前已经写覆盖层；`state.before.json` 只恢复 `state.json`。必须让模拟器在握手完成前不写盘（例如先停住处理器），或备份/恢复覆盖层；否则 L5 `:148` 的修订 4 承诺做不到。
2. **§5.4 `:363`、§7 `:448`、顶部 `:4` 与 §7 `:442` 的“修订 4 现状”已过期。** 契约已把 `NOT_READY` 改成 `BUSY`/`PROTECTED`，0008 仍写“现在契约是 `NOT_READY`”“含修订 1–3”“以修订 4 写进契约”。不改，M2-1 会拿旧状态对照现行契约。

**在这两条之后，可以按“先修订 4 生效、再 0008”的顺序作为 M2-1 的输入。** 7 条第二轮必须改已到位；`Target*Result` 字段完整；`instance` 机制没有看到“谁也停不掉”的路径；输出侧安全边界基本够；输入侧/外部引用探测的剩余项列入未验证或建议，不拦提交。

## 10. 没能核对

- **再启动失败时模拟器是否真的会在 20 秒内写覆盖层**：未起模拟器；3.1 是按启动流程推出的风险，需要实际运行确认，并以“先停住处理器/快照覆盖层”中的一种保证。
- **x86 UEFI 的完整启动/画面/键盘**；aarch64 的显示设备/键盘。
- **管理接口上的截屏/内存转储/按键**。
- **截屏直接给 PNG**。
- **UEFI 下文本缓冲区地址**。
- **外部引用字段/探测行为**。
- **端口 2222 被占用、看护进程被结束、虚拟机重启**。
- **`keys` 50ms 按住、32 项、`serial-write` 65536**。
- **`down` 被信号结束的 `code`/`signal`、`start_failed` 的 state 回滚**。
- **宿主 `Target*Result` 的实际序列化**。
- **盘写满**。

本轮只读文档与契约；没有运行任何模拟器或真实工位。

## 第四轮

只核对上一轮 0008 的两处必须改与相关新问题。只读；没有起模拟器。设计 0008 的指纹 `0d977ac402f6` 与开工时一致；39 文件指纹 `535cf4db6dd18f1e`。

### 1. 两处必须改

**1.1 再启动失败的“覆盖层/空盘/保存点原样”：已改。**

§4.2 `:168` 现在规定模拟器**停着处理器启动**（命令行的启动参数带停住处理器），`up` 等管理接口握手、答过一次状态查询后，才发“放行”（继续运行）；**放行得到肯定回答，`up` 才返回成功**。`:170` 的失败处理据此说：在放行之前，被测系统一条指令也没执行，覆盖层与各块盘没有被写过；失败时删本次日志/标准错误、把 `state.before.json` 改名盖回、覆盖层/空盘/保存点原样。§7 第 3 条 `:447` 也把“原样靠停着启动、确认管理接口后才放行”写进去了。

- 这与 L5 `:148` 修订 4 的“再启动失败回到调用前、覆盖层/空盘/保存点原样”一致。
- `-S`/放行/管理接口握手整组列在“没跑过”一组（`:207`）和 §6 未验证第 1 条（`:432`），并要求验证“没有放行就被结束时覆盖层逐字节相同”；方向对。
- **原样承诺仍要实测**，但设计层面已经给出了能做到它的机制；不再像上一轮那样只备份 `state.json`。

**1.2 对修订 4 的“现状”引用：已改。**

- 顶部 `:4` 改为“含修订 1–4”。
- §5.4 `:364` 改为“工位不在 `ready` 是 `BUSY`；已归档是 `PROTECTED`（L5、L12，修订 4）”，不再说“契约现在的文字是 `NOT_READY`”。
- §7 `:441-449` 改为“随本文写进契约的三处”“已作为修订 4 的第 3、4 行写进契约”；`:449` 说修订 4 另外两行不是本文引起，§5.4 照它们写。
- **没有发现还写“契约现在还是 `NOT_READY`”的句子。**

### 2. 新问题

#### 2.1 `up` 放行之前被并发调用 `status`

按 §4.3 `:226-227`，`status` 的 `running` 判据是：`state.json` 的 `exit` 为 null、`pid` 非 null、`/proc/<pid>/stat` 存在且启动时刻匹配、虚拟机 boot id 匹配。**这四条在“处理器停着、尚未放行”时都已经成立**，所以：

- **新建路径**：宿主 `targets/<工位名>/target.json` 要到 `up` 成功后才写；这期间宿主 `target.status` 看到“没有记录”，按 §5.4 `:354` 答 `SYSEMBLE_NOT_FOUND`。这是“目标还没建好”，不是错误。
- **再启动路径**：宿主记录还在（`stopped`）；这期间 `target.status` 会问驱动，驱动答 `running`（进程在、未放行）。宿主会按 `running` 回答。
- **这是否可以接受：可以，但应写明。** `running` 在这里表示“模拟器进程在”，不是“被测系统已经执行过指令”；放行前最多是固件/内核还没开始跑。`target.up` 是同步调用，另一条 `target.down` 会因全局锁在 2 秒内得到 `busy`，不会把正在启动的这一台删掉。建议在 §4.3 或 §5.4 加一句：“再启动的 `up` 返回之前，`status` 可能暂时答 `running`；此时处理器还停着，`target.up` 尚未成功；驱动持锁，`target.down` 会得到 `busy`。”**建议，不拦。**

#### 2.2 20 秒时限与“放行”

§4.2 `:168` 把“从派生看护进程到放行得到肯定回答”整段限制为 20 秒，L5 `:148` 的“20 秒内管理接口没有应答”是管理接口的时限；放行是管理接口的一次命令，包含在 20 秒里是合理的，也更严格。**没有矛盾。**

#### 2.3 状态机与 `target.down` 并发

`up`/`down` 共用 §2.2 的 `<状态目录>.lock`。`target.down` 在 `up` 未结束时拿不到锁，2 秒后 `busy`；不会把还没放行的模拟器停掉。**与 §5.4 `:361` 的“有记录、驱动不存在”无关。**

#### 2.4 其它

- **`-S`/放行** 不在“跑过的”一组，§6.1 已列；实现时先验证“不放行就结束，覆盖层逐字节不变”。**没有写错，但没有验证。**
- **L5 `:148` 的“20 秒内管理接口没有应答”** 与 0008 的“握手 + 状态查询 + 放行”不是同一件事，但 0008 把放行放在 20 秒内、放行被拒绝也算 `start_failed`，与 L5 的 `TARGET_EXITED` 方向一致。
- **`status` 的 `display_mode`** 仍取最后一帧；放行前没有帧，取不到时按 §5.6 `:407` 填 `graphics`；这是 M2-2 的语义，不影响启动。
- **`state.before.json`** 成功/失败路径都写了；没有新问题。

### 3. 与修订 4 后的契约

- **L4 `.iso` 主盘 / `disks`**：§3 `:106-107` 与修订 4 L4 `:86` 一致。
- **L5 再启动失败**：§4.2 `:168-170` 与修订 4 L5 `:148` 一致；原样靠停住处理器/放行，已在 §7 第 3 条说明。
- **L5 工位不在 ready / 已归档**：§5.4 `:364` 与修订 4 L5 `:141`/`:167` 一致。
- **L5 `PROTECTED` 描述**：契约已放宽；0008 使用 `PROTECTED` 与契约一致。
- **顶部依据**：已写“修订 1–4”。
- **§7**：三处已写“已作为修订 4 的第 3、4 行写进契约”；没有再说“当前契约是旧的”。
- **没有看到新的契约冲突。**

### 4. 结论

**可以作为 M2-1 的输入（修订 4 生效后）。**

两处必须改都已到位；`-S`/放行/握手的失败处理能支持 L5 的“原样”承诺；唯一需要补一句的是“再启动的 `up` 返回前，`status` 可能暂时答 `running`”，这是说明，不改变行为，不拦输入。

### 5. 建议

- 在 §4.3 或 §5.4 写明：再启动的 `up` 未返回前，`status` 可能答 `running`，但处理器还停着；`target.down` 会因锁得到 `busy`。
- §6.1 的“停住/放行”验证要包含“放行本身耗时是否挤占 20 秒”的记录；建议在 M2-1 报告里量。
- `display_mode` 在无帧时填 `graphics` 是 M2-2 的语义；建议 M2-2 报告里再确认一次，不在 0008 硬规定。
- “跑过的”一组仍没有磁盘行（磁盘在“没跑过”），标题已改成“部分”；可以接受，建议附 S15/S18 的完整命令作为附录。
- `state.before.json` 保留/删除时机已写；建议在失败后 `internal` 时保留它供人工取。

### 6. 没能核对

- 停住处理器启动、管理接口握手、放行三步的实际耗时与 20 秒余量。
- “不放行就结束，覆盖层逐字节不变”的实际结果；§6.1 已列，未跑。
- `status` 在放行前被并发调用时的实际回答；按 §4.3 判据推是 `running`，未跑。
- x86 UEFI、aarch64、管理接口上的截屏/内存转储/按键、截屏直接给 PNG、UEFI 文本缓冲区地址、外部引用字段/探测、端口 2222、看护进程被结束、虚拟机重启、按键按住、盘写满。
- 宿主 `Target*Result` 的实际序列化与 `instance` 的随机源。

### 7. 检查数字

本轮 0008 只读；第一件事的检查数字见 `docs/acceptance/A-m2-10-nodes.md` 第五轮：完整工作区 **725 通过 / 0 失败 / 2 忽略**；桌面 **152 通过 / 0 失败 / 2 忽略**；界面逻辑 **6 通过 / 0 失败**；格式、静态、接口比对均通过。

**指纹**

```
535cf4db6dd18f1e   39 文件
0d977ac402f6       设计 0008
```
