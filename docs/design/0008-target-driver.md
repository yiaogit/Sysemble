# 设计 0008：被测机的驱动——`sysemble-guest target` 与宿主一侧的接口

- 状态：**定稿**（2026-12-04）。经四轮独立复核（`docs/acceptance/A-0008-target-driver.md`：第一轮 15 处、第二轮 7 处、第三轮 2 处必须改，第四轮结论“可以作为 M2-1 的输入”）。它是 M2-1 的输入：命令行与输出由本文规定，会话照此实现 `sysemble-guest target`；宿主一侧的接口与状态机由主脑实现。
- 依据：`docs/plan/M2-contract.md`（L2、L3、L4、L5、L6、L7、L11，含修订 1–4）、`0005-architecture-design.md` §5、§7、几项验证的记录（S7、S8b、S15、S18）。**与契约冲突时以契约为准，并应修改本文。** 本文有三处是契约原先没有写明的，已随修订 4 写进契约，列在 §7。
- 范围：只管“把一台被测机起起来、看它、碰它、停掉它”这一层。阶段判定（L7）、读屏的解码与识别（L6 的上层）、经 SSH 进出被测机（M2-7）、被测机的保存点与差异（M2-8）、检验执行器（L9）各有自己的包，本文只给它们留接口。

## 1. 分工：谁在哪里做什么

模拟器跑在一台虚拟机里——自测时是工位，判定时是封闭检验机（契约 L2）。与模拟器打交道的事全部由投送进那台虚拟机的 `sysemble-guest target …` 完成；宿主上的运行时只做三件事：把被测机的定义翻译成一份**启动说明**交给它，按需调用它的各个子命令，把它交回的东西（串口字节、帧、文本缓冲区）解码、保存、判断。

这样分的理由：

- 封闭检验机里没有 agent 能碰的入口，驱动必须能在没有宿主配合的情况下独立完成一次调用；每个子命令都是“读状态目录、做一件事、打出一个 JSON、退出”，不留常驻的服务进程去等宿主的连接。
- 同一份驱动代码要在 CI 里直接跑（x86_64 Linux，不经虚拟机），所以它不依赖工位的任何特性：路径都是参数，交回大块数据的办法是写文件。
- 驱动只调用基础镜像里已有的程序（契约 L3）：模拟器本身、`qemu-img`。别的都用自己的代码做——管理接口是一个本地套接字上的 JSON 行协议，不需要外部程序。

**驱动里唯一常驻的东西**是一个“看护进程”：`target up` 时派生出来、脱离会话，由它启动模拟器并等它退出，把退出码与时间写进状态目录。没有它，模拟器自己退出时（被测系统关机、崩溃）退出码就没处记，而 `target.status` 要报告它（L5）。

**谁说了算。** 两边各记一份，分工是固定的：

- **有没有这台被测机、它是哪一台：宿主的记录说了算**（§5.3）。宿主每新建一台就生成一个编号（`instance`，32 位小写十六进制），写进启动说明；此后每次调用驱动都带上它。驱动发现状态目录里记的编号与带来的不一样，就当作这台不存在。这样，工位被恢复到旧的检查点、盘里带回一个旧的状态目录时，那个旧目录不会被当成现在这一台。
- **它在运行还是停着、怎么停的：驱动说了算**（§4.3）。宿主不相信自己上次记的状态。

## 2. 状态目录

每台虚拟机里同一时间只有一台被测机（D-M2-10），所以状态目录是固定的一处，由 `--state-dir` 给出，宿主一侧恒用 `/var/tmp/sysemble-target`。内容：

```
launch.json              这次用的启动说明（§3），原样
state.json               见下表
overlay.qcow2            主盘之上的那一层覆盖（主盘是磁盘时）
disk-1.qcow2 …           定义里的空盘，按它们在 disks 里的先后编号
vars.fd                  UEFI 变量区的副本（firmware 是 uefi 时）
serial/boot-<k>.log      第 k 次启动的串口原始字节，只追加，由模拟器写
emulator-<k>.stderr      第 k 次启动时模拟器的标准错误
state.before.json        再启动期间才有：调用之前那一份 `state.json` 的副本（§4.2）
stop-reason              `down` 在结束模拟器之前写下的一个词（§4.4）
qmp.sock                 模拟器的管理接口
serial.in                串口输入用的命名管道（看护进程一直开着它）
qmp.lock  serial.lock    管理接口与串口输入各自的互斥锁（§2.2）
saves/t<n>/              被测机的保存点（设计 0012；那里还列了另外几样临时的东西）
```

状态目录**旁边**另有一个锁文件 `<状态目录>.lock`（§2.2）；它不在目录里面，因为目录会被整个删掉。

### 2.1 `state.json`

| 字段 | 类型 | 谁写 | 含义 |
|---|---|---|---|
| `version` | 整数，恒为 1 | `up` | |
| `instance` | 字符串 | `up`（新建时） | 启动说明里带来的编号 |
| `boot` | 整数，从 1 起 | `up` | 现在是第几次启动 |
| `watcher_pid` | 整数 | `up` | 看护进程 |
| `pid` | 整数或 `null` | 看护进程 | 模拟器的进程号；还没起来时 `null` |
| `pid_start` | 整数或 `null` | 看护进程 | `/proc/<pid>/stat` 第 22 项（进程的启动时刻），用来确认这个进程号还是原来那个进程 |
| `vm_boot_id` | 字符串 | `up` | `/proc/sys/kernel/random/boot_id`，用来发现虚拟机自己被重启过 |
| `started_at` | 时间 | `up` | 这次启动的时间 |
| `stopped_at` | 时间或 `null` | 看护进程（或 `down`，见 §4.4） | |
| `exit` | 对象或 `null` | 同上 | `{"code":0,"signal":null,"by":"self"}`，见 §4.3 |
| `ssh_port` | 整数或 `null` | `up` | 开了转发时恒为 2222 |
| `emulator` | 对象 | `up` | `binary`、`version`、`machine`、`accel`、`argv`（§4.2） |

写法：先写同目录下的临时文件，再改名覆盖，所以任何时候读到的都是完整的一份。只有上表“谁写”一栏列出的才写它；**`status` 与其余只读的子命令从不写任何东西**。

### 2.2 互斥

- `up`、`down`、保存点类的子命令互斥：对 `<状态目录>.lock` 加独占的 `flock`，等不到（2 秒）→ `busy`。用 `flock` 是因为持有它的进程死掉时锁自己就没了，不会留下陈旧的锁。
- 只读的子命令（`status`、`serial`）不拿这把锁，因此必须容忍“状态目录正在被建或被删”：`state.json` 读不到或状态目录不在，一律按“不存在”回答。
- 管理接口同一时间只服务一个连接。要用它的子命令（`frame`、`textbuf`、`keys`）先对 `qmp.lock` 加独占的 `flock`，等不到（5 秒）→ `busy`；连上之后做完自己的事就断开。`serial-write` 对 `serial.lock` 同样处理。所以 `keys` 一次发得太多会让同时来的 `frame` 等到超时——宿主一次最多交给 `keys` 32 个按键（§4.8），长的文字分几次调用。
- 串口日志由模拟器不停地追加。`serial` 读它时，以打开那一刻的文件长度为准，读到那里为止。

## 3. 启动说明（`launch.json`）

宿主把被测机定义（`target/v1`，类型 `TargetDefinition`）翻译成启动说明。两者的差别在于：定义说的是“要什么”，启动说明说的是“在这台虚拟机里东西在哪”。同一份定义，在工位里主盘是 `/work` 下的一个文件，在检验机里是一块只读接入的盘设备；驱动不需要知道这个区别，只看启动说明。口令与私钥不进启动说明——启动用不到。

```json
{
  "version": 1,
  "instance": "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f",
  "arch": "x86_64",
  "firmware": "uefi",
  "cpus": 2,
  "memory_mb": 2048,
  "display": true,
  "main": {"path": "/work/out/disk.img", "media": "disk"},
  "disks": [
    {"blank_gb": 8},
    {"path": "/work/out/seed.img"}
  ],
  "ssh_guest_port": 22
}
```

每个字段从定义的哪里来：

| 启动说明 | 来自定义 | 说明 |
|---|---|---|
| `version` | — | 恒为 1 |
| `instance` | — | 宿主生成（§1） |
| `arch` | `arch` | |
| `firmware` | `firmware`，不写时 `uefi` | |
| `cpus` | `cpus`，不写时 2 | |
| `memory_mb` | `memory_mb`，不写时 2048 | |
| `display` | `display`，不写时 `true` | |
| `main.path` | `image` | 工位里是 `/work/` 接上 `image`；检验机里是宿主接进去的那个设备或文件的路径 |
| `main.media` | `image` 的**文件名** | 以 `.iso` 结尾（不分大小写）是 `cdrom`，否则是 `disk`。只看名字，不看内容（§7 第 1 条） |
| `disks[i]` | `disks[i]` | `{size_gb: N}` 变成 `{"blank_gb": N}`；`{image: P, readonly: true}` 变成 `{"path": …}`。带 `path` 的一律只读接成一块磁盘，名字以 `.iso` 结尾也一样 |
| `ssh_guest_port` | `access.ssh.port`，不写时 22；没有 `access.ssh` 时不给这一项 | 有它才开端口转发 |

定义里没有进启动说明的字段：`apiVersion`（宿主校验）、`boot_timeout_s`（宿主等待时用）、`access` 里的用户名、口令、私钥（M2-7 用）。定义合不合法（L4）由宿主在翻译之前校验完；驱动只校验启动说明本身。

定义读不出来时（YAML 写错、字段的类型不对），错误消息里**不照抄读到的东西**——值、不认识的字段名、不认识的取值都不抄，只说是哪一类、本该是什么、在第几行第几列：解析器的原话会把读到的东西引出来，而写错位置或写错形状的口令正好就在那里（例如 `{user: dev, password 口令}` 少了一个冒号，整个 `password 口令` 就成了字段名）。校验时 `apiVersion` 与 `access.ssh.key` 不合规定也不抄原文（后者常被误填成私钥本身）。**路径不在此列**：`image` 与 `disks` 里的路径会出现在错误消息、模拟器的命令行与它的报错里，这是有意的——不说是哪个文件，就没法改；口令与私钥内容不进启动说明（上一段），所以驱动回来的任何消息里都不会有它们（契约 L4“口令”；定稿后补充）。

驱动对启动说明的校验（任何一条不过 → `invalid`，除非另写）：

- `version` 是 1；各字段的类型与取值在定义允许的范围内；路径是绝对路径，不含 NUL。驱动不做“相对于 `/work`”的解析。
- 每个 `path` 指向的东西存在（否则 `not_found`），并且是普通文件或块设备。
- **镜像的格式与外部引用。** 对 `media` 为 `disk` 的主盘与每个带 `path` 的盘，运行一次 `qemu-img info --output=json <路径>`（不带 `--backing-chain`；这一步只读文件头）。只接受结果里 `format` 为 `raw` 或 `qcow2`，并且**没有**下面任何一项的：`backing-filename`、`full-backing-filename`、`encrypted` 为真、`format-specific.data` 里的 `data-file`。有任何一项 → `invalid`，消息写明是哪个文件、哪一项。理由：这几样会让模拟器去打开镜像自己点名的另一个文件，被测系统就能经磁盘读到工位或检验机里的任何文件。认出的格式随后写死在命令行上（`format=`），覆盖层也用 `-F` 写死它的底层格式，不让模拟器再猜。
- `media` 为 `cdrom` 的主盘不探测，恒按 `raw`、只读接入。

## 4. 子命令

### 4.1 共同的约定

- 调用形式：`sysemble-guest target <子命令> --state-dir <目录> --instance <编号> [参数…]`。**每个子命令都要带 `--instance`**；状态目录不在，或里面记的编号与带来的不同，就是“不存在”——各子命令对“不存在”怎么回答，各自写明。
- **成功**：退出码 0，标准输出恰好一行 JSON 对象。**失败**：退出码非 0，标准输出恰好一行 `{"error":{"code":"…","message":"…"}}`（个别错误多带几个字段，各自写明）。标准输出不超过 64 KiB。标准错误只给人看，宿主不解析它。
- 输出里的字段，除写明“或 `null`”的以外都必有；整数都是非负的十进制整数，不带小数。
- 大块数据不走标准输出：需要交回字节的子命令带 `--out <文件>`，把字节写进去（先写同目录下的临时名，再改名），标准输出里给字节数与 SHA-256。
- 时间一律是 UTC、毫秒精度的 RFC 3339 文本，取自虚拟机的时钟。
- 失败的种类与退出码。这张表只说**驱动一侧的含义**；每个方法把它换成哪个接口错误码，在 §5.5 逐方法写。

| `code` | 退出码 | 含义 |
|---|---|---|
| `usage` | 2 | 参数不对（少了、多了、取值不合规）。宿主不该发出这样的调用 |
| `invalid` | 20 | 启动说明或请求的内容不合规 |
| `not_found` | 21 | 这台被测机不存在（§4.1 第一条），或启动说明引用的文件不存在 |
| `not_running` | 22 | 这件事要被测机在运行，而它停着 |
| `running` | 23 | 这件事要被测机停着或不存在，而它在运行 |
| `not_ready` | 24 | 在运行，但模拟器现在给不出要的东西 |
| `unsupported` | 25 | 这种机型做不了这件事 |
| `busy` | 26 | 拿不到锁（§2.2） |
| `timeout` | 27 | 子命令自己的时限到了 |
| `start_failed` | 28 | 模拟器起不来，或时限内管理接口没有应答（只有 `up`） |
| `internal` | 1 | 其余（管理接口答非所问、磁盘写不了、状态目录缺了该有的文件） |

  `message` 是给人看的一句话，不超过 2000 个字符。里面不出现口令（驱动本来就拿不到口令）。

### 4.2 `up`：启动

```
target up --state-dir D --instance I --launch <launch.json>      新建
target up --state-dir D --instance I --resume                    把停着的这一台再启动一次
```

**新建。** `--launch` 里的 `instance` 必须等于 `--instance`（否则 `usage`）。先拿锁，然后：

1. 状态目录已经在：里面记的是同一个编号并且它在运行 → `running`；其余情况（别的编号，或同一个编号而停着）→ 有模拟器还活着就先结束它，再把目录整个清掉。宿主一侧只有在自己没有记录时才会发出“新建”（§5.4），所以这里清掉的只会是没人认领的旧目录。
2. 校验启动说明（§3）。
3. 建目录；主盘是磁盘时建覆盖层（`qemu-img create -f qcow2 -b <主盘> -F <认出的格式> overlay.qcow2`）；按顺序建空盘（`qemu-img create -f qcow2 disk-<n>.qcow2 <N>G`，不预分配）；`uefi` 时把固件的变量区模板复制成 `vars.fd`；写 `launch.json` 与 `state.json`（`boot` 为 1）。
4. 启动（见下）。

**再启动。** 不带 `--launch`，用目录里存的那一份。先拿锁，然后：

1. 这台不存在 → `not_found`；在运行 → `running`。
2. 核对该有的文件都在：`launch.json`；主盘是磁盘时的覆盖层；每块空盘；`uefi` 时的 `vars.fd`（主盘是光盘时没有覆盖层，`bios` 时没有 `vars.fd`，不算缺）。缺了 → `invalid`（状态目录坏了；宿主只能 `target.down` 之后新建）。
3. **把 §3 的检查重做一遍**：主盘与每个带 `path` 的盘照 §3 的规则再查一次（它们在工位里，停着的这段时间可能被换过）；覆盖层与每块空盘也查——覆盖层必须是 `qcow2`、不加密、没有外部数据文件，它记着的底层文件必须**恰好**是启动说明里的主盘路径、底层格式恰好是这一次认出的格式；空盘必须是 `qcow2`、不加密、没有底层文件也没有外部数据文件。任何一条不过 → `invalid`。不这样做，停着的时候把覆盖层的底层改指别处，再启动就能让被测系统读到那个文件。
4. 这些文件**都不重建**——再启动的意义就是接着原来的盘。
5. 把 `state.json` 复制成 `state.before.json`（先写临时名再改名）；删掉两个旧的套接字文件与 `stop-reason`；`boot` 加 1，开一个新的串口日志文件。

**启动（两种共用）。** 派生看护进程（脱离会话与控制终端；看护进程一旦没了，内核随即结束模拟器——没有人记它的退出，就不让它单独活着。定稿后补充，实现如此，真模拟器上确认过）；看护进程启动模拟器，把它的进程号与启动时刻写进 `state.json`，标准错误接到 `emulator-<k>.stderr`。看护进程与模拟器都**不持有 `up` 自己的标准输入、输出与错误**（各自接到 `/dev/null` 或状态目录里的文件）：调用方是经一条远程连接等着 `up` 的输出结束的，谁还拿着这几个描述符，调用方就等不到头（定稿后补充）。模拟器是**停着处理器**起来的（命令行带 `-S`）：`up` 等到管理接口能连上、完成它的握手、答了一次状态查询，这时才发 `cont` 让被测系统开始运行；`cont` 得到肯定的回答，`up` 才返回成功。从派生看护进程到这里，时限 **20 秒**（L5）。这样安排是为了下面的失败处理说得准：在 `cont` 之前，被测系统一条指令也没有执行过，覆盖层与各块盘没有被写过。

- 时限内模拟器先退出了，或到时限还没有走到“`cont` 得到肯定的回答”（包括 `cont` 被拒绝）→ `start_failed`。`up` 在返回之前结束它起的模拟器与看护进程，并且**不留下这次调用造出来的任何东西**：新建的，把状态目录整个删掉（L5：“不留下覆盖层与半截状态”）；再启动的，删掉这次启动的串口日志与标准错误文件，把 `state.before.json` 改名盖回 `state.json`（于是 `boot`、进程号、上一次的退出记录都回到调用之前），覆盖层、空盘、保存点原样不动——它们是用户之前的成果，而且因为处理器一直停着，它们的内容确实没有变（§7 第 3 条）。盖不回去（文件不在或改名失败）→ 改报 `internal`，目录保持原状。再启动**成功**之后删掉 `state.before.json`。
- `start_failed` 的输出多带一个字段：`{"error":{"code":"start_failed","message":"…","stderr_tail":["…","…"]}}`，`stderr_tail` 是模拟器标准错误的最后 20 行（不足 20 行就是全部；只读那个文件末尾的 64 KiB，它多大都一样；每行截到 400 字节，不是合法 UTF-8 的字节换成替换字符）。删目录之前先读出来。
- 端口转发要绑的 2222 已被占用、固件文件找不到、内存不够，都会表现为模拟器起不来，走的就是这一条，原因在 `stderr_tail` 里。

成功的输出：

```json
{"state":"running","boot":1,"pid":4242,"started_at":"2026-12-04T06:00:00.000Z",
 "emulator":{"binary":"/usr/bin/qemu-system-x86_64","version":"10.0.13","machine":"q35","accel":"tcg","argv":["…"]},
 "ssh_port":2222}
```

`emulator.version` 取这个程序自己报告的（契约 L3）；`argv` 是完整的命令行，进证据。`ssh_port` 没开转发时为 `null`。

**命令行。** 下面是规定，不是建议：它决定了被测系统看到的机器，要进证据，同一份启动说明必须得到逐字相同的命令行（状态目录的路径除外）。分两类写：实验里**跑过的**写法照抄；**没跑过的**实现时先验证，验证不过不要自己换一种，回到主脑。

实验里跑过的部分（S7、S15、S18 的记录里有完整命令行；那里的磁盘用的是 `if=virtio` 的简写，本文换了写法，见下一组）：

```
qemu-system-x86_64 -machine pc -accel tcg,thread=multi -m <memory_mb> -smp <cpus>
  -netdev user,id=net0[,hostfwd=tcp:127.0.0.1:2222-:<ssh_guest_port>] -device virtio-net-pci,netdev=net0
  -display none -vga std
  -chardev file,id=ser,path=<D>/serial/boot-<k>.log,input-path=<D>/serial.in
  -serial chardev:ser
```

- 加速方式恒为纯软件模拟、多线程。不探测、不使用硬件加速——同一份检验在哪台宿主上跑都得是同一种机器。不写 `-cpu`（用模拟器的默认型号，与实验一致）。
- 磁盘都是 virtio 磁盘，**不写 `cache=`**（S15 的结论），也不写别的出错处理选项。带 `path` 的盘加 `readonly=on`。
- 网络：一块 virtio 网卡接模拟器自带的用户态网络；有 `ssh_guest_port` 时加那一条转发，只绑回环地址。
- 串口：一个。**输出直接写进这次启动的日志文件，输入来自命名管道 `serial.in`**（定稿后改的；原先是一个双向套接字、旁边挂一份日志）。改的原因是真模拟器上看到的三件事：（一）往套接字写完就断开，没被取走的输入全丢；（二）被测机打出来的东西——首先是输入的回显——会从同一条连接上返回来，没人读，几百个字节就堵住，模拟器发不出去，被测机的串口停住，输入也不再被取，两头互相等；（三）连着的那一头读得稍慢，模拟器写日志时会把个别字节**写两遍**（套接字上的字节流没有错，错的是日志）。串口日志是判定的依据，第三件不能留。改成文件加管道之后三件都不存在：日志由模拟器直接、同步地写；写进管道的输入在被取走之前一直留在管道里，写的人走了也在。
  - 管道由看护进程在启动模拟器之前新建（已有的先删掉，所以上一次启动没被取走的输入不会带过来），并且**以读写方式一直开着**：这样模拟器只读地打开它时不必等一个写的人，两次写入之间也不会把它看成“已经关闭”。
  - 模拟器只在被测机的串口有空位时才从管道里取。
- **不加**实验命令里的 `-no-reboot`：那是实验为了“被测系统一重启就结束这一轮”加的。安装器做完会重启，那不是被测机退出；被测系统自己关机时模拟器退出，才算“已停止”。
- 不加任何由被测镜像内容决定的选项。写进选项串里的每一个路径，逗号都写成两个：模拟器把逗号当作选项之间的分隔，不这样做，一个名字里带逗号的文件就能给自己那一项多加一个选项（定稿后补充）。
- 程序在哪里（定稿后补充）：`qemu-system-x86_64`、`qemu-system-aarch64`、`qemu-img` 按名字在 `PATH` 里找。为了能不装模拟器就测驱动，认五个环境变量：`SYSEMBLE_TARGET_QEMU_X86_64`、`SYSEMBLE_TARGET_QEMU_AARCH64`、`SYSEMBLE_TARGET_QEMU_IMG` 给了就用它指的程序，`SYSEMBLE_TARGET_FIRMWARE_ROOT` 给了就把它接在上面四个固件路径的前面，`SYSEMBLE_TARGET_UP_TIMEOUT_MS` 给了就用它代替启动的 20 秒时限（测试“起来了但不应答”时不必真等 20 秒）。宿主调用驱动时从不设置它们；实际用了哪个程序，照样如实写进 `emulator.binary` 与 `argv`。

与实验不同、因而**没跑过**的（M2-1 实现时逐条先验证）：

- 磁盘不用 `if=virtio` 的简写，改成等价的两段写法，为的是能给主盘指定启动顺序：`-drive file=<D>/overlay.qcow2,if=none,id=main,format=qcow2 -device virtio-blk-pci,drive=main,bootindex=0`；其余的盘依次 `id=disk1`、`disk2`…，不带 `bootindex`。
- 主盘是光盘时：`-drive file=<路径>,if=none,id=main,media=cdrom,readonly=on,format=raw -device ide-cd,drive=main,bootindex=0`。
- 处理器停着启动：`-S`，握手之后经管理接口发 `cont`（上文）。要验证的是：带 `-S` 起来而没有 `cont` 就被结束时，覆盖层的文件内容与启动之前逐字节相同。
- 管理接口：`-qmp unix:<D>/qmp.sock,server=on,wait=off`（实验用的是给人用的那种命令接口；`pmemsave`、`screendump`、按键三样在两种接口里是同一批命令，但没有经这一种跑过）。另加 `-monitor none`。
- `uefi`（x86_64）：机型换成 `q35`，加 `-drive if=pflash,format=raw,unit=0,readonly=on,file=<固件代码区> -drive if=pflash,format=raw,unit=1,file=<D>/vars.fd`。`bios` 用上面的 `pc`。固件文件的路径写死为基础镜像里的那四个（M2-B 核对过都在）：`/usr/share/OVMF/OVMF_CODE_4M.fd`、`/usr/share/OVMF/OVMF_VARS_4M.fd`、`/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd`、`/usr/share/AAVMF/AAVMF_VARS.fd`。
- `display` 为假：`-display none -vga none`。
- aarch64：`qemu-system-aarch64 -machine virt -cpu cortex-a72`，固件同样两段 pflash；`display` 为真时 `-device ramfb -device qemu-xhci -device usb-kbd -device virtio-keyboard-pci`（这种机型没有默认的显示设备与键盘）。键盘给两个（定稿后改的）：固件用 USB 的那个；内核可能只带其中一种的驱动——真实工位里那份云镜像的内核完全不带 USB，只有 USB 键盘时按键送进去没有任何反应。模拟器把按键送给驱动最后起来的那个键盘，所以两个都给不应当送重——这一句实测过的只有“内核只带其中一种驱动”的情况（那份云镜像：键盘登录成功，敲进去的一行不重不丢）；两种驱动都带的内核还没有试，留给做验收材料时确认。显示设备原先定的是 `virtio-gpu-pci`，定稿后改成 `ramfb`：真实工位里用一份真的云镜像试过，`virtio-gpu-pci` 只在固件阶段有画面，内核一启动截屏就只剩模拟器自己的一句“显示输出未激活”——固件里的画面是固件的驱动画出来的，没有一块内核能接着写的帧缓冲，而那份内核不带这块设备的驱动。`ramfb` 是固件交给内核的一块普通帧缓冲，内核只要认 UEFI 的帧缓冲就有画面。

### 4.3 `status`

```
target status --state-dir D --instance I
```

不写任何东西。输出：

```json
{"state":"running","boot":2,"pid":4242,"started_at":"…","stopped_at":null,"exit":null,
 "serial_bytes":18234,"ssh_port":2222,"saves":[]}
```

- `state`：`absent`（这台不存在，见 §4.1；这时别的字段都不给）、`running`、`stopped`。
- 怎样算 `running`：`state.json` 里 `exit` 为 `null`、`pid` 不为 `null`，`/proc/<pid>/stat` 在、状态不是“已结束而没人收”（`Z`）、并且第 22 项等于记下的 `pid_start`（定稿后补充，真模拟器上发现的：看护进程没了之后模拟器的父进程变成那台机器的 1 号进程，在它来收之前这一项一直在、启动时刻也没变），而且虚拟机的 `boot_id` 等于记下的 `vm_boot_id`。四条有一条不成立就是 `stopped`。这是**每次现算**的，不改记录。模拟器刚结束、看护进程还没来得及记下的那一小段时间里问到，`status`（与 `down`）先等看护进程记完再回答，最多等 2 秒，只读不写；“看护进程还在”按进程号加命令行里的状态目录认，免得进程号被别的进程占了之后每次都白等——否则会把一次正常的自己退出答成“没人知道怎么停的”（定稿后补充，并发压测时出现过）。
- `exit`：`running` 时 `null`；`stopped` 时 `{"code":0,"signal":null,"by":"self"}`。`code` 与 `signal` 恰有一个不为 `null`（正常退出给 `code`，被信号结束给 `signal`）。`by` 是 `self`（被测系统自己关机或模拟器自己退出）、`down`、`cut`（§4.4）、`unknown`。记录里 `exit` 是 `null` 而现算出来是 `stopped`（看护进程没来得及记，例如虚拟机被重启）时，输出 `{"code":null,"signal":null,"by":"unknown"}`，`stopped_at` 为 `null`——这是唯一两项都为 `null` 的情况。
- `serial_bytes`：这次启动的串口日志现在的字节数。
- `saves`：现有保存点的编号，按数字大小排（设计 0012 §2.3）。
- 再启动的 `up` 还没有返回时（处理器停着、等着放行），按上面的判据 `status` 答的已经是 `running`；这是可以接受的，这段时间很短，而这时来的 `down` 会因为拿不到锁得到 `busy`。新建的 `up` 返回之前宿主还没有记录，对外是“不存在”。
- 输出里没有画面的尺寸与显示模式：模拟器的管理接口没有查询它们的命令（S8b），它们由宿主从最近取到的一帧得出（§5.6）。

### 4.4 `down`：停掉

```
target down --state-dir D --instance I [--keep] [--reason down|cut]
```

- 立即结束模拟器（`KILL`），不通知被测系统——断电与停机是同一个动作（契约 L5、L11）。先把 `--reason`（默认 `down`）写进 `stop-reason`，再发信号；看护进程记退出时读它，填进 `exit.by`。等到进程确实没了、并且 `state.json` 里有了 `exit` 再返回（上限 10 秒，到时 → `internal`）。看护进程已经不在时，由 `down` 自己记这一笔。
- 输出：`{"state":"absent"|"stopped","was":"running"|"stopped"|"absent","exit":{…}|null}`。`was` 是调用之前的状态；`exit` 是停下之后的那一份，目录被删或本来就不存在时为 `null`。带 `--keep`、本来就停着而记录里没有记下它是怎么停的（§4.3 里 `by` 为 `unknown` 的那种情况）时也是 `null`；宿主照收，只有“这一次调用亲手停掉的”才必须带 `exit`（定稿后补充，验收发现两边在这一处对不上）。
- 不带 `--keep`：做完之后删掉整个状态目录，`state` 为 `absent`。**状态目录里记的是别的编号时也照删**（有模拟器活着先结束它）——“停掉并清掉”的结果就该是这里什么都不剩；这时 `was` 为 `absent`。
- 带 `--keep`：只结束模拟器，其余保留，`state` 为 `stopped`。这台不存在（含编号不同）时什么也不动，`state` 与 `was` 都是 `absent`。
- 本来就停着或不存在：成功（停一台已经停着的不算错）。
- 拿不到锁 → `busy`。

### 4.5 `serial`：取串口字节

```
target serial --state-dir D --instance I --since <偏移> [--max-bytes <N>] --out <文件>
```

把**这次启动**的串口日志从 `<偏移>` 起的字节写进 `--out`（`--max-bytes` 默认 1048576，上限 16777216）。被测机停着也能取（取的是最近一次启动的）。这台不存在 → `not_found`。输出：

```json
{"boot":2,"since":18000,"next":18234,"size":18234,"bytes":234,"sha256":"…"}
```

- `size` 是打开那一刻日志的长度；`next` 是下一次该用的偏移（`since + bytes`）；`next < size` 表示这一次没取完。
- `<偏移>` 大于 `size`：成功，`bytes` 为 0，`next` 等于 `size`，`--out` 是空文件。
- 交回的是**原始字节**。去掉终端控制序列、按行切、取最后几行、匹配文字，都是宿主的事。
- `boot` 让宿主发现“中间重新启动过”：它记着上次取的是第几次启动，变了就从 0 重新取。

### 4.6 `frame`：截屏

```
target frame --state-dir D --instance I --out <文件.png>
```

对管理接口执行 `screendump`（`format` 为 `png`，文件名是状态目录里的一个临时文件），再把它搬到 `--out`。输出：

```json
{"width":720,"height":400,"bytes":9123,"sha256":"…","taken_at":"…"}
```

- 这台不存在 → `not_found`；停着 → `not_running`；启动说明里 `display` 是 false → `invalid`；管理接口对 `screendump` 答的是错误 → `not_ready`，`message` 带它的原话。
- `width`、`height` 是驱动从 PNG 文件头里读出来的；`sha256` 是整个 PNG 文件的。
- 驱动不裁剪、不放大、不比较前后两帧：`--region`、`--scale`（L6）与“摘要相同就不保存”都在宿主做，这样检验机里与工位里的行为由同一段宿主代码决定。
- 模拟器给不出 PNG、只给得出别的格式时：驱动自己编码成 PNG（不压缩的 PNG 只需要校验和，不需要压缩库），不靠外部程序（契约 L3）。这一条等 M2-B 的实测结果，用不上就不写。

### 4.7 `textbuf`：读文本缓冲区

```
target textbuf --state-dir D --instance I --out <文件>
```

对管理接口执行 `pmemsave`，地址 `0xb8000`（753664）、长度 4000 字节（S8b 用的就是这一条），存成状态目录里的临时文件，再搬到 `--out`：80 列 × 25 行，每格两个字节，先字符后属性。输出 `{"cols":80,"rows":25,"bytes":4000,"sha256":"…","taken_at":"…"}`。

- 只有 x86_64 有；aarch64 → `unsupported`。不存在、停着、`display` 为 false 的回答与 `frame` 相同。
- 驱动不判断“现在是不是文本模式”——图形模式下这块内存里是与画面无关的内容（S8b：全空白），照样交回。模式由宿主按 L6 的规则判断。
- 字符按哪张码表解成文字，是宿主的事。

### 4.8 `keys` 与 `serial-write`：输入

```
target keys --state-dir D --instance I --from <文件> [--gap-ms 50] [--hold-ms 50]
target serial-write --state-dir D --instance I --from <文件>
```

- `keys`：`--from` 是一个 JSON 数组，每一项是一次按键，写成模拟器的键码名的数组（同时按下的键），例如 `[["shift","a"],["ret"],["ctrl","alt","delete"]]`。**一次最多 32 项**（多了 → `usage`）。驱动按顺序逐个交给管理接口（`send-key`，按住的时长是 `--hold-ms`）；它不等按键放开就返回，所以驱动在发下一个之前要等满“按住的时长 + 间隔”，否则前后两次按键会叠在一起。间隔默认 50 毫秒（L6）。输出 `{"sent":3}`。
- 有一项被管理接口拒绝（键码名不认识）→ `invalid`，错误对象里多带 `"sent": <这一项之前已经发出去的个数>`，`message` 指出是第几项。宿主在翻译时就该把不认识的键名拦下来，所以这只是兜底。
- 契约里的键名（`enter`、`esc`、`ctrl-alt-del`…）与要输入的文字怎样变成键码，是宿主的事：一张固定的美式键盘表，表里没有的字符在宿主就拒绝。
- `serial-write`：把 `--from` 的字节（一次最多 65536）原样写进 `serial.in`，**并且等到管道被取空才返回**——回执表示被测机的串口已经把它们全部取走，输出 `{"bytes":12}`。10 秒内没有取完 → `timeout`，错误对象里带 `sent`（已被取走的字节数），消息写明还有多少在排队、多少没交出去。**在排队的不会丢**：被测机之后再读串口时照样收到，所以超时之后不要原样重发。`sent` 只算这一次交出的字节：管道先进先出，上一次留下的排在前面。写的过程中被测机停了（管道那一头没人读了）→ `not_running`，不白等到时限。（定稿后改的，见 §4.2“串口”。）
- 两个都要求在运行（停着 → `not_running`，不存在 → `not_found`）；`keys` 还要求 `display` 为真（否则 `invalid`）。回执只表示已交给模拟器。

### 4.9 留给后续包的名字

`target save` / `target load` / `target diff`（被测机的保存点与差异，设计 0012；只在停着时可用，在运行 → `running`，保存点不存在 → `not_found`；`target saves` 这个名字没有用上，现有哪几个保存点由 `status` 的 `saves` 给出）、`target exec` / `target put` / `target get` / `target sha256`（经 SSH 进出被测机，M2-7；口令经一个只有属主可读的文件交给驱动，不上命令行）。它们的规定各自另写，遵守 §4.1 的约定。

## 5. 宿主一侧

### 5.1 驱动接口

`crates/sysemble-runtime/src/target/` 里的一个 trait，方法与 §4 的子命令一一对应，参数与结果是普通的结构体。两个实现：

- 真的那个：把一次调用变成“写好输入文件 → 经执行器在那台虚拟机里跑一条 `sysemble-guest target …` → 解析标准输出的那一行 JSON → 读回 `--out` 的文件”。工具以那台虚拟机的 root 运行（经 `sudo -n`，与工具的其它用途相同）：工具本来就只装给 root 用；状态目录归 root，工位里的普通用户不会无意中碰到它（定稿后补充，真实工位里第一次跑时发现的：以工位的普通用户去运行，工具根本起不来）。工具什么都没打出来时，错误消息带上它的退出码。工具送进那台虚拟机的办法与 M1 相同，但有两点是这里才碰到的（同样是真实工位里发现的）：被测机在运行期间，工具一直在被执行（看护进程），所以**更新工具只能用“放在旁边再改名替换”，不能往原文件上写**；每台工位启动之后只核对一次工具在不在、对不对，之后的调用不再核对（这个“核对过了”记在运行时的内存里，工位停机、恢复、重置、删除时清掉；所以运行时还在运行的时候换了宿主上的工具，要重启那台工位或者运行时才会送进去）。核对时工具相同但运行不起来（比如权限被改了），照“不同”处理，替换一次。哪一次工具什么都没打出来并且失败了，先问那台虚拟机一句“工具在不在”：**只有明确回答不在，才把它重新送一遍、把同一条命令再执行一次**——工具不在就什么都没做过，再执行一次不会重复任何事。回答在、回答不清楚、或者问不成，都不再执行，照第一次的结果如实报错：工具可能是起来了、做了一部分、然后被结束的（被信号结束、内存不够），`up`、`keys`、`serial-write` 再做一遍就是多起一次、多按一遍、多送一遍。退出码分不出这两种情况（提权的那个命令对“程序不存在”也只报一个普通的失败），所以不看退出码（定稿后改的：独立验收指出原先“没打出来就重送重问”的条件太宽）。它不关心那台虚拟机是工位还是检验机，只要一个执行器与一个两边都看得见的交换目录（工位用现有的控制目录，在虚拟机里是 `/run/sysemble/target/`）。每次调用，输入与 `--out` 的文件名由宿主取（带一段随机的后缀），用完就删。宿主写进去的输入文件（启动说明、按键列表）同样可能被工位里的 root 改掉；那只影响它自己这台自测的被测机，判定时没有这个问题（检验机里没有 agent）。
- 替身：测试用，在内存里模拟一台被测机（可以设定它“启动后第几秒在串口上打出什么”“画面是什么”“什么时候自己退出”），让状态机、等待、阶段判定、检验执行器都能不起模拟器就测到。

### 5.2 宿主不相信驱动交回的任何东西

工位里的 agent 是 root：它可以换掉交换目录里的文件，可以让那条命令打出任何东西。所以对真的那个实现，下面每一条都是规定，严格程度与契约 L12 里“宿主读 `.git` 文件”那一段相同。封闭检验机里没有 agent，但走的是同一段代码。

- **标准输出。** 最多收 64 KiB，多了就是失败。必须是合法的 UTF-8、恰好一行、能解析成这个子命令规定的那个结构：字段的类型不对、必有的字段缺了、数值超出各自的范围（下一条），都算失败。失败一律是 `SYSEMBLE_INTERNAL`，消息说“驱动的回答不合规”，**不把收到的原文放进消息**。
- **数值的范围。** `width`、`height` 在 1 到 4096 之间；`bytes` 不超过这种文件的上限（下一条）；`boot` 不小于 1；`serial` 的回答里 `since` 等于请求的偏移，`next ≤ size`，并且 `next` 等于“`since` 与 `size` 中较小的那个”加上 `bytes`（请求的偏移超过末尾时，`bytes` 为 0、`next` 等于 `size`，这是合法的回答）；`sent` 不超过交出去的个数。时间必须是规定的那种格式，否则当作没有。
- **`--out` 的文件。** 交换目录在宿主上的路径是“工位目录／控制目录／`target`”。宿主从工位目录（它不与工位共享）的句柄出发，**逐级**打开：每一级都不跟随符号链接、都必须是目录，最后一级才是文件——控制目录或 `target` 这一级被工位换成符号链接时，打开就失败，而不是跟出去。文件本身同样不跟随符号链接，非阻塞打开；必须是普通文件，硬链接数为 1；大小不超过上限（串口 16 MiB、帧 32 MiB、文本缓冲区恰好 4000 字节）；最多读“上限 + 1”个字节；整个读取限时 5 秒。读到的字节数与 SHA-256 必须等于标准输出里报的，不等就是失败（文件在读的过程中被换过或改过）。任何一条不过都是 `SYSEMBLE_INTERNAL`。
- **图片。** 宿主用自己的代码解 PNG，先看文件头里的宽高是否等于报上来的、是否在范围内，再解；解出来的像素量有上限（4096 × 4096）。解不了就是失败。宿主不把图片交给任何外部程序去“看一下格式”。
- **文字。** 驱动给的 `message`、`stderr_tail`、`argv`、`binary`、`version` 都只当数据：截到规定的长度（`message` 2000 字符；`stderr_tail` 20 行、每行 400 字节；`argv` 256 项、每项 4096 字节；其余 256 字节），把控制字符换掉，再放进错误消息或证据。它们不参与任何判断，也不拼进任何路径或命令。
- **路径。** 宿主用到的每一个路径都是自己拼的；驱动交回的内容里即使有路径，也不拿来打开文件。
- 串口字节、帧、文本缓冲区的**内容**是被测系统产生的，本来就按“不可信的数据”处理：只做解码、匹配、保存。

### 5.3 宿主记什么

`targets/<工位名>/`（0005 §5；自测的被测机一台工位一台，所以用工位名作编号）：

```
target.yaml          用户给的定义原文（进证据时口令按 L4 换掉）
target.json          宿主的记录，见下
serial/boot-<k>.raw  取回来的串口原始字节（增量追加；每次启动最多留 64 MiB，超出的不再追加并记一笔）
frames/              最近 50 张不重复的帧（L6）
```

`target.json`：`instance`、定义的 SHA-256、`arch`、`memory_mb`、`display`、通道（`ssh`、`serial` 或没有）、`boot`（宿主所知的第几次启动）、`started_at`、最近一次从驱动得到的 `state` 与 `exit`、这次启动已到的阶段及各自的依据与时间、每次启动的串口已取到的偏移、最后一帧的摘要、尺寸、时间与当时判出的显示模式。写法同样是先写临时文件再改名。

判定时没有这个目录：检验机里的被测机没有名字，取回的东西直接进证据目录（L8、L10）。两种情况用的是同一段“取回、去重、保存”的代码，只是落盘的位置不同。

### 5.4 状态机与清理

对外的状态只有 L5 说的三种：不存在、`running`、`stopped`。**“存在”指宿主有 `targets/<工位名>/target.json`。**

| 宿主的记录 | 请求 | 结果 |
|---|---|---|
| 没有 | `target.up --file` | 校验定义（L4）→ 把 `targets/<工位名>/` 里可能残留的东西清掉 → 生成编号、翻译成启动说明 → 驱动 `up`（新建）→ 成功后才写 `target.json` |
| 没有 | `target.up`（不带 `--file`） | `SYSEMBLE_NOT_FOUND` |
| 没有 | `target.down`（带不带 `--keep`） | 成功，`was` 为 `null`、`kept` 为 `false`（L5：“没有被测机时照样成功”）。照样调用一次驱动的 `down`（不带 `--keep`；宿主没有编号可带，就带一个当场新生成的），把工位里可能残留的旧状态目录清掉。**带不带 `--keep` 都调用**（定稿后补充，验收发现：原先写的是“带 `--keep` 时不调用”，那样的话，宿主丢了记录而工位里还有一台在跑时，`--keep` 答了成功却什么也没停；宿主没有记录，也就没有什么可“留”的，更没有办法再把它启动）。驱动这一次答不上来（忙、够不到、超时）时照实返回那个错误，不回答成功：L5 说的“没有被测机时照样成功”是“没有”不算错，不是“没能去看也算成功”（L5 给 `target.down` 列的失败里本来就有这三种） |
| 没有 | 其余 `target.*` | `SYSEMBLE_NOT_FOUND`，不问驱动 |
| 有，在运行 | `target.up`（带不带 `--file` 都一样） | `SYSEMBLE_BUSY`，`next` 指向 `target down` |
| 有，停着 | `target.up --file` | `SYSEMBLE_BUSY`，`next` 指向 `target down`（L5：“已经有一台被测机”包括停着的；要换一台先停掉并清掉） |
| 有，停着 | `target.up`（不带 `--file`） | 驱动 `up --resume` → `running`，`boot` 加 1；这次启动的阶段记录从空开始 |
| 有 | `target.down` | 驱动 `down`，然后**宿主删掉整个 `targets/<工位名>/`**（帧、串口、记录一起；L5：“清掉覆盖层、保存点、帧与日志”）→ 不存在 |
| 有 | `target.down --keep` | 驱动 `down --keep`；宿主什么都不删，记录里的状态改成 `stopped` |

- “有，在运行／停着”不看宿主上次记的，而是当场问驱动一次 `status`。
- **宿主有记录，而驱动说这台不存在**（`status` 答 `absent`，或别的子命令答 `not_found`）：工位里的那一台已经没了（盘被换过、状态目录被删）。宿主先删掉 `targets/<工位名>/`，然后**按“没有”那几行重新处理这次请求**：`target.up --file` 照常新建；`target.down` 成功（`was` 为 `null`）；不带 `--file` 的 `target.up` 与其余方法是 `SYSEMBLE_NOT_FOUND`。
- **工位停机、恢复、重置、删除、归档**时，宿主删掉 `targets/<工位名>/`；被测机随之不存在。工位里的状态目录可能还留在盘上（恢复甚至会带回一个更旧的），宿主不去清它：它的编号已经没有人认，下一次新建或 `target.down` 时驱动会清掉（§4.2、§4.4）。（M2 的做法。M3 起工位**停机**时被测机留着，见 §8.6 与 M3 契约 N5 修订 3。）
- 工位不存在是 `SYSEMBLE_NOT_FOUND`；工位不在 `ready` 状态时，所有 `target.*` 的回答与 M1 里对这样一台工位执行命令的回答相同（`SYSEMBLE_BUSY`，`next` 指向启动或恢复工位）；工位已归档是 `SYSEMBLE_PROTECTED`（L5、L12，修订 4）。这些都在问驱动之前判断。
- `target.up` 新建失败时宿主不写记录，所以什么也不用清；驱动那边按 §4.2 自己清干净。
- **驱动已经把它起来了，宿主的记录却写不下去**（定稿后补充）：宿主马上让驱动把它停掉并清掉，回答 `SYSEMBLE_INTERNAL`，写明“已经停掉”。连停也失败时不许说“已经停掉”：消息写明它可能还在工位里运行，`next` 指向 `target down`——按上表“没有”那一行，它会把工位里没人认的那一台清掉。

### 5.5 每个方法把驱动的回答换成什么

先判断工位（上一节最后一条）与宿主的记录（上一节的表），再调用驱动。驱动答的若是成功，按 §5.6 填结果；若是失败，按下表换。表里没有列出的组合（例如 `status` 得到 `running`）说明两边有一边写错了，一律 `SYSEMBLE_INTERNAL`。`usage`、`internal` 对所有方法都是 `SYSEMBLE_INTERNAL`；`busy` 都是 `SYSEMBLE_BUSY`；`timeout` 都是 `SYSEMBLE_TIMEOUT`。

| 方法 | 驱动的回答 | 对外 |
|---|---|---|
| `target.up` | `invalid` | `SYSEMBLE_INVALID_ARGUMENT` |
| | `not_found`（新建：引用的文件不存在） | `SYSEMBLE_NOT_FOUND` |
| | `not_found`（再启动：这台没了） | 删记录，`SYSEMBLE_NOT_FOUND`（§5.4：不带 `--file` 的 `up` 遇到“没有”） |
| | `running` | `SYSEMBLE_BUSY`，`next` 指向 `target down` |
| | `start_failed` | `SYSEMBLE_TARGET_EXITED`，附 `stderr_tail`（L5） |
| `target.status` | `state: absent` | 删记录，`SYSEMBLE_NOT_FOUND` |
| `target.down` | 成功而 `was` 为 `absent` | 删记录，成功，`was` 为 `null`、`kept` 为 `false` |
| `target.serial` | `not_found` | 删记录，`SYSEMBLE_NOT_FOUND`。停着照常回答（L5） |
| `target.frame`、`target.ui` | `not_found` | 删记录，`SYSEMBLE_NOT_FOUND` |
| | `not_running` | `SYSEMBLE_TARGET_EXITED`，附退出码与最后 20 行串口 |
| | `not_ready` | `SYSEMBLE_NOT_READY` |
| | `unsupported`（只有 `textbuf`） | 不外传：这一次按图形模式处理 |
| `target.input` | `not_found` | 删记录，`SYSEMBLE_NOT_FOUND` |
| | `not_running` | `SYSEMBLE_TARGET_EXITED` |
| | `invalid` | `SYSEMBLE_INVALID_ARGUMENT`，指出是哪个键 |
| `target.wait` | 循环里任何一次得到 `not_found` | 删记录，`SYSEMBLE_NOT_FOUND` |
| | 循环里任何一次得到 `not_running`，或 `status` 变成 `stopped` | `SYSEMBLE_TARGET_EXITED` |
| `target.checkpoint`、`target.restore`、`target.diff`（M2-8） | `running` | `SYSEMBLE_BUSY`，`next` 指向 `target down --keep` |
| | `not_found`（保存点不存在） | `SYSEMBLE_NOT_FOUND` |

有几种失败根本不问驱动，由宿主按定义直接回答：`display: false` 时的 `target.ui`、`target.frame`、送到键盘的 `target.input`、`target.wait --text` → `SYSEMBLE_INVALID_ARGUMENT`；键名不认识、`--region` 超出画面、`--scale` 不合规 → `SYSEMBLE_INVALID_ARGUMENT`；没有 `access` 或通道做不了 → `SYSEMBLE_INVALID_ARGUMENT`（M2-7）。

`SYSEMBLE_TARGET_EXITED` 要附的“退出码与最后 20 行串口”：宿主再问一次 `status` 取退出码与时间，串口取自己已经存下的那一份的末尾。

### 5.6 结果里的每个字段由谁给

| 结果 | 字段 | 来源 |
|---|---|---|
| `TargetUpResult` | `created` | 宿主：带 `--file` 是 `true`，再启动是 `false` |
| | `arch`、`memory_mb`、`display`、`access` | 宿主：定义（再启动时取自 `target.json`） |
| `TargetDownResult` | `was` | 驱动 `down` 的 `was`：`running`、`stopped` 原样，`absent` 变成 `null`。宿主本来就没有记录时恒为 `null` |
| | `kept` | 宿主：请求带 `--keep` 并且 `was` 不是 `null` |
| `TargetStatusResult` | `state`、`started_at`、`stopped_at` | 驱动 `status` |
| | `exit_code` | 驱动 `status` 的 `exit.code`（被信号结束、或原因不明时是 `null`，与类型的说明一致） |
| | `stages` | 宿主：`target.json` 里这次启动的阶段；一个都还没到时是空数组 |
| | `display_mode` | 宿主：定义里 `display` 为 false 时 `none`；否则是最后一帧当时判出的模式；这次启动还没有取过帧时，当场取一帧、照 L6 的规则判；取不到帧时填 `graphics`（L6 的规则是“不满足文本模式的两个条件就算图形”） |
| | `last_frame_at` | 宿主：`target.json` |
| | `access` | 宿主：定义 |
| | `checkpoints` | 驱动 `status` 的 `saves` |
| `TargetSerialResult` | `text` | 宿主：先把自己那一份串口追到驱动的末尾（反复调用 `serial` 直到 `next` 等于 `size`），再从请求的 `since`（不给就是 0）取到末尾，去掉控制序列；给了 `tail` 就只留最后那么多行 |
| | `offset` | 宿主：自己那一份现在的总字节数（等于驱动最后一次答的 `size`）。偏移一律是这次启动原始字节的偏移 |
| `TargetFrameResult` | `frame` | `digest` 是驱动报的 SHA-256（宿主核对过，§5.2）；`width`、`height`、`taken_at` 取自驱动 |
| | `png_base64`、`region`、`scale`、`width`、`height` | 宿主：裁剪、放大之后重新编码的图及其尺寸 |
| `TargetUiResult` | `frame` | 同上 |
| | 其余 | 宿主（M2-2） |
| `TargetInputResult` | `sent` | 各次调用驱动得到的 `sent`（或 `bytes`）之和 |
| | `to` | 宿主：请求 |
| `TargetWaitResult` | 全部 | 宿主（§5.7；`waited_ms` 是宿主量的） |

### 5.7 等待

`target.wait`（L5）在宿主上是一个循环：每 0.5 秒向驱动取一次新的串口字节，每 1 秒取一帧（要匹配画面文字或阶段规则要看画面时才取），直到条件成立、被测机退出、时限到。它不占用 §2.2 的那把大锁，也不阻塞别的 `target.*`——两个 agent 一个在等、一个在按键是正常的用法。某一次取帧得到 `busy`（别人正占着管理接口）不算失败，下一轮再取。

## 6. 这一层保证什么、不保证什么

- 保证：被测系统看到的机器只由定义决定（同一份启动说明，命令行逐字相同，除了状态目录里的路径）；原始镜像不被写入，也不能借它读到别的文件；停掉的做法就是断电；交回宿主的串口字节与帧没有经过驱动的任何加工；宿主不会因为驱动交回的东西去打开、执行、拼接任何它自己没有定下的路径。
- 不保证：纯软件模拟的速度（随镜像与宿主负载变化，S7、S15 量到的启动时间从 20 秒到 150 秒）；被测系统收到了按键（回执只说已交给模拟器）。
- 不设上限、照实失败的：空盘与覆盖层是按需增长的文件，串口日志只增不减，状态目录所在的盘写满时，模拟器按它默认的做法把被测机暂停——表现为等待超时，`status` 仍是 `running`。M2 不为此另做检测；宿主一侧自己存的串口有上限（§5.3）。
- **没有验证过、M2-1 实现时要先确认的**（确认不了就回到主脑，不要换一种做法）：
  1. §4.2“没跑过的”那一组的每一条：`-S` 与 `cont`（含“没有 `cont` 时覆盖层不被写”）、两段写法的磁盘与 `bootindex`、光盘主盘、`-qmp` 上的 `screendump`／`pmemsave`／`send-key`、`q35` 加固件的完整启动与画面、`-vga none`。
  2. 截屏能直接给出 PNG（M2-B 第 5 条，正在测）。
  3. UEFI 启动之后，文本模式的控制台是否仍在 `0xb8000`（S8b 只在 `pc` 上读过）。
  4. 按住 50 毫秒是否足以让固件菜单与引导器认到按键。
  5. aarch64：`virt` 机型上那一组显示设备与键盘能否让固件与内核都有画面、键盘能否输入。契约没有给 aarch64 开任何例外，本文也不缩小范围；确认下来做不到的，由主脑提契约修订，不由实现方决定。
  6. 2222 端口被占用、看护进程被结束、虚拟机被重启之后，各子命令的表现是否如本文所写。
  7. 带外部引用的 `qcow2`（底层文件、外部数据文件、加密）确实被 §3 的检查拦下——要各造一个来试，并确认 `qemu-img info` 的输出里这三样各自出现在哪个字段、探测这一步本身不会去打开被引用的文件。
  8. 状态目录所在的盘写满时的表现（上一条“不设上限”里写的是模拟器文档里的默认做法，没有试过）。
- **这八条的结果**（真实工位里验证，五次，记录在 `docs/acceptance/M2-1-real-machine.md`；另有 5 条用真模拟器的测试随 CI 运行）：
  1. 都成立。光盘主盘只确认到起得来、在运行，没有看到它启动之后的输出。
  2. 是，直接给出 PNG。
  3. 不在。用 UEFI 启动的系统停在登录提示时是 800×600 的图形控制台，文本缓冲那 4000 个字节全是 `0xff`；用传统固件启动时是 720×400 的文本模式，文本缓冲就是屏幕上的字。契约 L6 的模式判断对两种情况都给出对的结论，不用改；要精确读屏的定义写 `firmware: bios`。
  4. 固件的命令行认；只用固件键盘服务的引导扇区认；系统的登录提示在默认、10 毫秒、200 毫秒三种间隔下各 3 次都认。引导器的菜单本身没有试到（那份云镜像的引导器不停留），留给做验收材料时用一份菜单会停留的镜像确认。
  5. 原先的那一组不行，改过之后行：显示设备换成 `ramfb`、键盘给两个之后，固件与内核都有画面（内核下 800×600），键盘能登录，按键不重不丢（§4.2；在那一份云镜像的内核配置上）。不需要契约修订。文本缓冲在 aarch64 上没有，一律按图形处理。
  6. 都如本文所写。工位重启之后宿主的记录没了，盘上旧的状态目录在下一次 `up` 时清掉。
  7. 都被拦下；探测不打开被引用的文件。
  8. 真实工位里没有做。另一处的真模拟器上做过（`docs/experiments/2026-12-04-m2-1-real-emulator.md` 第 8 行）：起不来时 `up` 照实报错、不留状态目录；运行中写满时 `status`、`serial`、`serial-write` 照常，截屏时模拟器自己退出了（不是上一条写的“暂停”），之后是停着、退出原因不明，`down` 能清掉；没有哪一步卡住。

## 7. 随本文写进契约的三处

下面三处是契约原先没有写或写法不同的，已作为修订 4 的第 3、4 行写进契约（L4、L5），修订 4 已生效。

1. **L4：主盘 `image` 怎样算 iso。** 文件名以 `.iso` 结尾（不分大小写）。不按内容判断，因为同一个文件可以既是合法的光盘又是合法的磁盘，按内容会让“从哪里启动”取决于镜像里写了什么。
2. **L4：`disks` 里的现成镜像一律按只读磁盘接入，名字以 `.iso` 结尾也一样。** 契约的例子里就有一块叫 `seed.iso` 的额外盘（首次启动的配置盘）；不写明，两边可能一个当磁盘、一个当光驱。
3. **L5：“模拟器起不来……不留下覆盖层与半截状态”对再次启动怎么算。** 新建失败，什么都不留；再次启动失败，回到调用之前的样子（停着，覆盖层、空盘、保存点原样）。删掉覆盖层会丢掉用户之前装好的系统，而起不来的原因往往与它无关（端口被占、内存不够）。“原样”靠 §4.2 的做法保证：处理器停着启动，确认管理接口可用之后才放行。

修订 4 的另外两行（工位不在 `ready` 状态时的回答、已归档工位的错误码）不是本文引起的，§5.4 最后一条照它们写。

## 8. M3 的改动（2026-12-06）

M3 契约（`docs/plan/M3-contract.md`，已冻结）在这一层上要四样东西：一台虚拟机里多台被测机、具名网络与它上面的探针、运行中的故障（链路、写错误、气球、拨表）、命令行的四处改动（N7.1）。本节是它们的规定，与 §1–§7 冲突处以本节为准；本节没有说到的照 §1–§7。它是 M3-2（驱动）与 M3-3（宿主一侧）的输入，同样的规矩：**没跑过的写法实现时先验证，验证不过不要自己换一种，回到主脑**。

### 8.1 多台被测机

- **状态目录一台一个。** `--state-dir` 照旧由宿主给：名叫 `main` 的被测机仍是 `/var/tmp/sysemble-target`（与 M2 相同，升级之前停着的那一台接着能用），别的是 `/var/tmp/sysemble-target-<名字>`。锁文件照旧在各自目录的旁边。D-M2-10（“一台虚拟机里同时只有一台”）由 M3 契约 N4 取代。
- **编号与 SSH 的转发端口一台一个。** 宿主给每台新建的被测机一个编号 `<m>`：1 到 8 里最小的、这台工位里没有别的被测机占着的（宿主记在每台的记录里，停着的也算占着；M2 留下、搬到 `main/` 的那一台记录里没有编号，算 1）。启动说明多一项 `ssh_host_port`，是 2221 加编号（编号 1 是 2222，与 M2 相同）；上限 2229（8 台）。驱动照它写 `hostfwd`，`status` 的 `ssh_port` 报它。（修订：审阅通过的稿子写的是“`main` 恒为 1、别的从 2 起”——那样工位里八台都不叫 `main` 时第八台没有编号可取，而 `check/v2` 的被测机名字随意；M3-3 实现时改成上面的样子。驱动不受影响：它只核对端口在 2222–2229、名字合规。）
- 其余子命令不变：它们都只认 `--state-dir` 与 `--instance`，本来就不知道别的被测机。

### 8.2 启动说明 `version: 2`

宿主为 M3 起的每台被测机写 `version: 2` 的启动说明；`version: 1` 的照 §3、§4.2 原样处理（M2 时建的、停着的被测机再起来时，机器与 M2 时一模一样：不加气球、管理网络不加 `restrict=on`、盘照两段写法——再启动的意义就是接着原来那台）。`version: 2` 在 §3 的字段之外多出：

| 字段 | 来自 | 说明 |
|---|---|---|
| `ssh_host_port` | 宿主分配（§8.1） | 有 `ssh_guest_port` 时才有 |
| `nics` | 定义的 `networks` | 数组，按定义的顺序；每项 `{"net": 网络名, "tap": tap 的名字, "bridge": 网桥的名字, "mac": MAC}`。tap 与网桥的名字由宿主起（§8.4），只含工具生成的字符 |
| `clock_offset_ms` | 定义的 `clock` 与拨表（N7.4） | 整数，可以是负的；没有 `clock` 时是 0 |

驱动对它们的校验（不过 → `invalid`）：`ssh_host_port` 在 2222–2229；`nics` 至多 4 项，`tap`、`bridge` 匹配 `^sx[a-z0-9-]{1,13}$`，`mac` 是单播的六组十六进制；`clock_offset_ms` 的绝对值不超过 100 年。

### 8.3 命令行（`version: 2`）

与 §4.2 相比改四处（N7.1），其余逐字照旧：

```
-blockdev driver=file,node-name=d0-file,filename=<D>/overlay.qcow2
-blockdev driver=qcow2,node-name=d0-fmt,file=d0-file
-blockdev driver=raw,node-name=d0,file=d0-fmt
-device virtio-blk-pci,drive=d0,bootindex=0
                                          （第 k 块空盘：d<k>-file 指 <D>/disk-<k>.qcow2，d<k>-fmt，d<k>，
                                            -device virtio-blk-pci,drive=d<k>，不带 bootindex）
-device virtio-balloon-pci,id=balloon0
-netdev user,id=net0,restrict=on[,hostfwd=tcp:127.0.0.1:<ssh_host_port>-:<ssh_guest_port>]
-device virtio-net-pci,netdev=net0
-netdev tap,id=nic<i>,ifname=<tap>,script=no,downscript=no      （nics 的第 i 项，i 从 1 起）
-device virtio-net-pci,netdev=nic<i>,mac=<mac>
-rtc base=<YYYY-MM-DDTHH:MM:SS>                                  （clock_offset_ms 不为 0 时）
```

- **只读的盘、光盘主盘照 §4.2 的两段写法**，不改。三段写法只给会被写的盘：写错误只加在它们上面（N7.2）。
- `-rtc base` 的值在**每次启动**（新建与再启动）时现算：那一刻虚拟机的 UTC 时间加 `clock_offset_ms`，截到秒，写成不带时区的 `YYYY-MM-DDTHH:MM:SS`（模拟器把它当作 UTC）。所以命令行里只有这一处不是逐字相同的；`state.json` 的 `emulator.argv` 记的是实际用的那一条。
- aarch64（`virt`）同样加气球与 tap 网卡（都是 PCI 设备）；`-rtc base` 对它的实时时钟同样生效。
- **要先验证的**（M3-2；M3-0 只在 `q35` 上试过）：
  1. 三段写法下被测系统看到的盘与 M2 的相同：设备、大小、`bootindex` 起作用；**写缓存**——被测系统里 `/sys/block/vda/queue/write_cache` 在 M2 的命令行下是什么、在新命令行下是什么，两者必须相同；不同就在 `-device` 上加 `write-cache=on` 再比，仍不同回到主脑。管理接口的 `query-block` 报 `writeback: true`（S22 第 0 步已见）。
  2. S15 的断电做法（M2 L11）在新命令行上连续 20 次成立（N14 第 14 条）。
  3. `pc` 机型（`bios`）上三段写法、气球、tap 都能起来，传统固件能从 `d0` 启动。
  4. `-S` 起来、没有 `cont` 就被结束时，三段写法的覆盖层同样一字节不变（§4.2 的保证）。
  5. aarch64 上气球与 tap 网卡能用（有那份镜像时；做不到就写明，不挡 x86_64）。

### 8.4 网桥、tap 与探针

工具在虚拟机里以 root 运行（§5.1），网桥、tap、`ifb`、网络命名空间都由驱动直接建，不需要另外提权；模拟器照旧由看护进程起，同样是 root（M2 起就是这样）。用到的程序只有 `ip` 与 `tc`（M3-0：在 `/usr/bin/ip`、`/usr/sbin/tc`；驱动按名字在 `PATH` 加 `/usr/sbin:/sbin` 里找，测试用 `SYSEMBLE_TARGET_IP`、`SYSEMBLE_TARGET_TC` 换成别的程序），内核模块用 `modprobe` 按名字加载（`bridge`、`tun`、`sch_netem`、`ifb`、`veth`）。

**名字。** 宿主起，只含工具生成的字符，长度合 Linux 接口名的 15 字节上限：网桥 `sxb-<n>`、探针那对虚拟网卡 `sxp-<n>`（网桥一侧）与 `sxq-<n>`（命名空间里）、探针命名空间 `sxns-<n>`，`<n>` 是这个网络在这台虚拟机里的编号（宿主分配，1 到 4）；tap `sxt-<m>-<i>`，`<m>` 是被测机的编号（1 到 8，宿主分配，§8.1），`<i>` 是网卡的序号；`ifb` `sxf-<m>-<i>`。定义里的网络名与被测机名不进任何接口名。

**新子命令 `sysemble-guest net`**（与 `target` 并列，同样的输出约定 §4.1；状态在 `/var/tmp/sysemble-net/<n>.json`，写法同 `state.json`）：

```
net up   --id <n> --subnet <CIDR> [--attach]
net down --id <n>
net probe --id <n> --address <IPv4> --port <端口> --timeout-ms <毫秒>
```

- `net up`：**让这台虚拟机里的实际设备与请求一致**，以实际设备为准，状态文件只用来记子网以便比对（工位重启之后状态文件还在、设备已经没了——`/var/tmp` 不随重启清空——所以不能只看文件）。逐样检查、缺什么建什么：网桥（不配 IPv4，`disable_ipv6=1`）、探针命名空间与那对虚拟网卡（网桥一侧 `disable_ipv6=1`、接到网桥；命名空间里的一端配子网次高的地址、`disable_ipv6=1`；命名空间里的 `lo` 起来）。**工位接入照请求来**：带 `--attach` 时网桥上要有子网最高的那个地址，没有就配上；不带时网桥上不能有它，有就去掉（N5 的工位接入；只在自测，宿主在检验机里从不带它；宿主每次都按登记带同样的选项，所以这一条平时什么也不改）。设备在而子网与请求不同 → `invalid`。`net.ipv4.ip_forward` 不碰（M3-0：工位与检验机里是 0），但**每次** `net up` 都读它（宿主在起每一台接着网络的被测机之前都调用 `net up`），不是 0 就 `invalid`，消息写明——网桥一侧要是能被转发出去，“不出网”就不成立。输出 `{"bridge":"sxb-1","probe":"10.80.0.253","workspace":"10.80.0.254"|null,"created":["bridge","probe"]}`，`created` 列出这一次建了的，取 `bridge`、`probe`、`workspace` 三样（`workspace` 指这一次配上了工位地址；去掉工位地址不列；全有就是空的）。
- `net down`：拆掉上面建的全部；不在也成功。网桥上还接着 tap（有被测机在用）→ `running`。输出 `{"id":n,"removed":true}`（实现时补上的形状）。
- `net probe`：在探针命名空间里发起一次 TCP 连接。做法：驱动以 `ip netns exec sxns-<n> <自己> net probe-connect --address <IPv4> --port <端口> --timeout-ms <毫秒>` 运行一个子进程，由它连、由它报（输出与 `net probe` 相同）；父进程核对它的输出合规之后原样转交。`probe-connect` 是内部用的，宿主从不直接调用它。输出 `{"outcome":"open"|"refused"|"timeout"|"unreachable","elapsed_ms":…}`。`open` 之后立即关掉连接，不收发任何数据。命名空间不在 → `not_found`。
- 工位重启之后这些都没了（S20）；宿主在起一台接着网络的被测机之前先 `net up`（N5“重建”）。

**tap 跟着被测机走。** `target up`（新建与再启动）在派生看护进程之前为 `nics` 的每一项建 tap（`ip tuntap add mode tap`，接到那个网桥，`disable_ipv6=1`，起来）；网桥不在 → `invalid`，消息说先 `net up`。看护进程在模拟器退出之后删掉这台的全部 tap 与 `ifb`；`down` 也删（看护进程已不在时）。所以链路条件、拔线的状态都随被测机停掉而消失（N6）。tap 的属主不设：模拟器与驱动都是 root。

### 8.5 运行中的故障：新子命令

除 `clock` 外都要求被测机在运行（停着 → `not_running`）；`clock` 反过来只在停着时可用（见下）。不存在都是 `not_found`。要用管理接口的拿 §2.2 的管理接口锁；`link` 动 `tc` 的部分另拿一把 `link.lock`（状态目录里）；`clock` 改启动说明，拿大锁。除 `clock` 外都不拿大锁，所以与 `frame`、`keys` 互相排队而不互斥整个被测机。

```
target link       --state-dir D --instance I --nic <i> (--set <json> | --clear | --unplug | --plug)
target disk-error --state-dir D --instance I --disk <k> (--on | --off)
target balloon    --state-dir D --instance I (--mb <N> | --query)
target clock      --state-dir D --instance I --offset-ms <N>
```

- **`link`**：`--set` 是 `{"delay_ms":…,"jitter_ms":…,"loss_pct":…,"direction":"to"|"from"|"both"}`。先撤掉这块网卡上原有的全部条件（两个方向），再按 `direction` 加：`to` 在 tap 的根队列上加 `netem`；`from` 建 `sxf-<m>-<i>`、把 tap 的入口用 `matchall … mirred egress redirect` 引过去、在它上面加 `netem`；`both` 两处各加一份（M3-0 第一轮的命令，记录在 `engine/vm/spikes/m3-0-env/m30.sh`）。`netem` 的参数：`delay <d>ms [<j>ms]`、`loss <p>%`，没给的不写。`--clear` 只撤。`--unplug`／`--plug` 是管理接口的 `set_link`（`name` 为 `nic<i>`），不碰 `tc`。输出读回的样子：`{"nic":i,"unplugged":bool,"qdisc":["…","…"]}`，`qdisc` 是 `tc qdisc show dev <tap>` 与（有时）`dev <ifb>` 的原文各行（宿主核对并只当数据）。`unplugged` 由驱动记在状态目录的 `links.json` 里（管理接口没有查询链路状态的命令）。`links.json` 只描述正在运行的那个模拟器：看护进程在模拟器退出后连同 tap 一起删掉它，`up` 起来时每块网卡都是插着的、没有条件——与 tap 随被测机消失（§8.4）是同一件事。`down --keep` 也结束模拟器，所以 tap、`ifb` 与 `links.json` 一样随之消失，留下的只有盘与 `launch.json`；下一次 `up` 照新的一次来。
- **`disk-error`**：`<k>` 必须是三段写法的盘（启动说明里主盘是磁盘时的 0、或一块空盘）；别的 → `invalid`。`--on`：`blockdev-add` 一层 `blkdebug`（`node-name` 为 `d<k>-err`，`image` 为 `d<k>-fmt`，`inject-error` 只有一条：`{"event":"pwritev","iotype":"write","errno":5}`），再 `blockdev-reopen` 把 `d<k>` 的 `file` 换成它；`--off`：换回 `d<k>-fmt`，再 `blockdev-del` 掉 `d<k>-err`。已经开着再开、已经关着再关：成功、什么也不做。输出 `{"disk":k,"on":bool}`，`on` 由 `query-named-block-nodes` 里有没有 `d<k>-err` 读回。规则只对写（S21 补做二：不限定时一触发连刷盘也失败，换回被拒）。
- **`balloon`**：`--mb` 发 `balloon`（`value` 为字节）；`--query` 只读。都输出 `{"actual_mb":…}`（`query-balloon` 的 `actual` 换成 MiB，向下取整）。驱动不等它到位：等，是宿主按 N7.3 的时限轮询 `--query` 做的。`version: 1` 的被测机没有气球 → `unsupported`。
- **`clock`**：只在停着时（在运行 → `running`）；把状态目录里 `launch.json` 的 `clock_offset_ms` 改成 `<N>`（先写临时文件再改名），下次启动生效。输出 `{"clock_offset_ms":N}`。拨到哪里（`to` 换成偏移、`by` 加到现有偏移上）由宿主算。
- **`status` 多出**（`version: 2`，在运行时才问管理接口；停着时这几项是 `null` 或空）：`state` 可以是 `paused`——管理接口的 `query-status` 报 `io-error` 时（N7.2：存储满被模拟器停住），并多一项 `"paused_reason":"io_error"`；`balloon_mb`；`disk_errors`（开着写错误的盘号）；`links`（每块网卡的 `unplugged` 与有没有条件）。别的暂停状态（`debug`、`prelaunch` 等）不会在正常运行时出现，遇到照 `running` 报、并在 `message` 字段写明原话。

### 8.6 宿主一侧（M3-3）

- `targets/<工位名>/` 变成 `targets/<工位名>/<被测机名>/`；升级时原有的那一份搬到 `…/main/`（第一次用到这台工位的被测机或网络时做——每个 `target.*`、`net.*` 调用都先做这一步，已经搬过就什么也不动；先把各项挪进一个隐藏的目录、再把它改名为 `main`，中途停下的下一次接着做完。搬不成就照“记录读不了”处理：删掉，被测机对外不存在——与 §5.4“宿主有记录、驱动说没有”同一个下场）。每台的 `target.json` 多记：名字、编号 `<m>`、`ssh_host_port`、`made_by`（N9）、各网卡的网络与 tap、时钟的偏移、最后一次设定的链路条件与气球请求（连同启动次数，见下）。
- 网络的登记在 `targets/<工位名>/networks.json`：名字、子网、编号 `<n>`、是否接入工位、`made_by`。`net.create` 写它并调用 `net up`；`target.up` 起接着网络的被测机之前，对每个它要的网络调用一次 `net up`（工位重启后重建，§8.4）。
- §5.4 的表按“一台被测机”逐台适用。
- **工位停机时被测机留着**（M3 契约 N5 修订 3；这里原来照搬了 M2 的“停机时删掉”，与契约 N5、N14 第 15 条不符，M3 段第一次真机运行时发现）。工位停机（`env.down`、`env.finish`、运行时退出时停下各台工位）时，宿主保留 `targets/<工位名>/`（工位停机对各台被测机是断电：模拟器随虚拟机一起被结束，与 `target down --keep` 相同，没落盘的会丢）：各台的记录、定义、串口、帧与 `networks.json` 都在，记录里的状态改记为 `stopped`（工位停着时 `target.list` 照记录回答），驱动的可用性与读数的缓存清掉。各台的状态目录在工位自己的盘上（`/var/tmp` 不随重启清空，§8.4）；工位再起来之后，驱动的 `status` 看到 `state.json` 里记的虚拟机启动编号不是这一次的，答 `stopped`（`exit.by` 为 `unknown`）；不带定义文件的 `target.up` 走 `resume`，此前照登记 `net up` 把网桥、探针与工位接入的地址重建（§8.4）。
- **工位的盘被换掉或不在了**——恢复到检查点、重置（换盘成功之后）、删除、归档——宿主删掉整个 `targets/<工位名>/`，`networks.json` 一起删，与 M2 相同：被测机是在原来那块盘上建的，恢复甚至可能带回同一台被测机更旧的状态目录。**运行时恢复**（运行时退出后再起来）也删：恢复时无从知道退出那一刻工位的盘是不是正被换掉。
- **名字到序号**：宿主的方法按网络名（`target.link --net lan`）、驱动的子命令按网卡序号（`--nic <i>`，定义里 `networks` 的第 i 项，从 1 起）；宿主照这台被测机的定义换算，定义里没有这个网络 → `SYSEMBLE_INVALID_ARGUMENT`（N8），不问驱动。盘号两边相同（0 是主盘，k 是 `disks` 的第 k 块）。
- **驱动的回答到结果**（§5.6 的补充）：`target.status` 的 `paused_reason` 取驱动 `status` 的同名项；`interfaces` 由宿主拼——网络名与 MAC 取自定义（MAC 用 `mac_on` 算），`unplugged` 取驱动 `links` 的同名项，`conditions` 是宿主记下的最后一次设定（驱动只报“有没有条件”与 `tc` 的原文，宿主不从原文反推数值）；`disk_errors` 取驱动的同名项；`balloon` 的 `actual_mb` 取驱动的 `balloon_mb`、`target_mb` 是宿主记下的最后一次请求，没请求过时整项 `balloon` 是 `null`；`clock_offset_ms` 取宿主的记录。宿主记下的链路条件与气球请求写进这台的 `target.json`，连同它们属于的启动次数（宿主重启而被测机还在跑时照读回来，不会丢）；它们只属于那一次启动：宿主看到启动次数变了（`boot` 加 1）或被测机停了，就把它们清掉，与驱动那边 tap 与 `links.json` 的消失对齐。`ssh_host_port` 不对外报告：它只是宿主自己连进去用的（驱动 `status` 照 M2 在 `ssh_port` 里给出），`target.status` 不加这一项。
- **M3-3 实现时定下的几处**（契约没有逐字写到的，按已有的规矩补上）：
  - 第九台被测机、第五个网络：`SYSEMBLE_BUDGET_EXCEEDED`（同 M1 契约 K14 里“地址用尽报 `SYSEMBLE_BUDGET_EXCEEDED`”：数量用尽是资源问题），`next` 指向删掉一台或一个。
  - 起一台被测机之前查的东西按这个顺序报第一个：定义写得不对（`INVALID_ARGUMENT`）→ 单台内存超过工位（`INVALID_ARGUMENT`，M2 L4）→ 名字已被占用（`BUSY`）→ 加上正在运行的各台放不下（`BUDGET_EXCEEDED`）→ 第九台（`BUDGET_EXCEEDED`）→ 定义接的网络在工位里没有（`NOT_FOUND`）→ 同一网络上 MAC 重复（`INVALID_ARGUMENT`）→ `net up` 不成（`invalid` → `INVALID_ARGUMENT`）。“正在运行”逐台问驱动；问不到的那台按在运行算（宁可少起一台，不让内存超出）。
  - `target.down --name X` 而 X 没有记录：照 M2 L5 的做法先清掉驱动那边 X 的状态目录（起来时记录没写成会留下一台在跑的），再按 N8 回答 `NOT_FOUND`。不给 `--name`、工位里一台都没有：照 M2 L5 成功、`was` 为 `null`（清的是 `main` 的状态目录）。
  - 网络的“谁建的”改记为 `agent`（N5）在 agent 的 `target.up` 成功之后写；写不成不影响这次 `up` 的结果。所以 `check.run` 换掉记为 `check` 的网络之前，还要看有没有不是自测建的被测机接着它（有就当作动过，`SYSEMBLE_BUSY`），不只看这一项记录。
  - 屏幕读数的记忆（`target.ui`、`target.wait` 用的那一份）按“工位/被测机”分开记。
- §5.5 的换算表加：`link`、`disk-error`、`balloon` 的 `not_running` → `SYSEMBLE_TARGET_EXITED`；`clock` 的 `running` → `SYSEMBLE_BUSY`，`next` 指向 `target down --keep`；`net up` 的 `invalid` → `SYSEMBLE_INVALID_ARGUMENT`；`net down` 的 `running` → `SYSEMBLE_BUSY`，列出接着的被测机（契约 N8 的失败表）。
- 判定时（检验机里）宿主同样用这些子命令，只是网络不带 `--attach`、被测机的名字取自检验定义的 `targets`。

### 8.7 这一节保证什么、要先验证什么

- 保证：被测机之间只经各自的 tap 与网桥相连；网桥一侧没有任何地址（IPv4、IPv6），虚拟机自己的网络栈不在网段上（`--attach` 时只有那一个 IPv4 地址）；探针命名空间里没有任何监听；被测机停掉时它的 tap 与条件随之消失。
- 要先验证的（M3-2）：§8.3 的五条；`net up` 建出来的样子与 M3-0 第二轮关掉 IPv6 之后的样子相同（`ip -brief addr` 里网桥一侧没有地址），探针命名空间里那一端也没有 IPv6 地址；`net probe` 对开着、没人听、过了时限的端口各给出 `open`、`refused`、`timeout`；`link` 的 `both` 让往返多出约 200 毫秒（M3-0 第一轮：203.98 毫秒）；`disk-error` 在真被测机上开、关各一次（S22 第 0 步的做法）；`balloon` 在 S22 的做法下 12.5 秒左右到位；看护进程在模拟器被 `KILL` 之后删掉了 tap。
