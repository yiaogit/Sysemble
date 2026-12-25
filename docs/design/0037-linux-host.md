# 0037 Linux 宿主：在 x86_64 Linux 上用 QEMU 与 KVM 跑 Sysemble

- 状态：**第一稿**（2026-12-25）。能从代码与文档定下来的已经定了；标“待试”的要在真机上做小试验（§8），试验做完再定稿。L0 审过之前不写辅助进程的代码。
- 依据：`engine/vm/macos/README.md` 的 serve 两节，`Control.swift`、`Serve.swift`、`Target.swift`，`engine/vm/guest/sysemble-bootstrap`，0005 §3、§6、§14，0025。代码版本 `e3ca933`。
- 试验用的机器：CachyOS，内核 7.4，x86_64，14 线程，15 GiB 内存，Btrfs，`/dev/kvm` 可读写。仓库里现成的版本是 QEMU 11.2.0、virtiofsd 1.15.0、passt 2026_12_04。

标记的含义：【已核对】对过代码或在机器上看过；【文档】来自上游文档，没有实测；【待试】见 §8。

## 1. 要解决的问题

让 Sysemble 的运行时在 Linux 宿主上起工位、做检查点、做封闭判定，命令行与证据的格式都和 macOS 上一样。

第一版（L1 到 L4）包括：工位、封闭检验机、检查点、恢复、比较、判定、导出证据。画面、原生窗口和桌面 App 的包放在 L5。平级被测机与画面的做法本文只定方向。

不做的：arm64 Linux 宿主（代码不写死架构，但不测）；没有 KVM 时退回纯软件模拟；在 Linux 上跑 macOS 那边的构建模式（`run`、`--rosetta`、`--engine-image`）。

## 2. 总的做法

**辅助进程照旧是运行时与虚拟机之间唯一的边界。** Linux 上另写一个 `sysemble-vm`，参数、标准输入输出上的 JSON 行、`state.json`、退出码都与 macOS 的相同，运行时不分两套。【已核对】运行时现在只通过这几样东西使用辅助进程，在 x86_64 Linux 上编译通过，测试只有三条因为环境差异失败。

```
 运行时 ──标准输入输出──> sysemble-vm（Rust，一台虚拟机一个进程）
                            ├─ qemu-system-x86_64      虚拟机，QMP 走套接字
                            ├─ virtiofsd × 1 或 2      /work 与控制目录
                            └─ passt                   只在允许出网时
```

- 与 macOS 不同的一点：虚拟机不在辅助进程自己里面，而在它的子进程里。所以“辅助进程没了，虚拟机也必须没”要专门保证（§3.4）。
- 辅助进程自己启动这三个程序，不让 QEMU 代为启动。这样 QEMU 可以打开禁止派生子进程的沙箱选项。
- 程序放在 `engine/vm/linux/`，是一个单独的 Rust 包。标准库以外要不要用别的包，见 §9 第 4 条。

## 3. 逐项对照

### 3.1 命令

| macOS 的能力 | Linux 的做法 | 状态 |
|---|---|---|
| `probe --json` | 字段不变。`supported` 看 `/dev/kvm` 能否打开、KVM 接口版本是否为 12；`entitled` 恒为真；`rosetta` 恒为 `notSupported`；`macos` 填空串，另加 `os`、`kernel`；缺哪个程序写进 `reason` | 已定 |
| `serve`（工位、检验机） | §3.2 到 §4 | 已定，网络与共享待试 |
| `serve --mode target`（平级被测机） | §6 | 方向已定，L4 之后做 |
| `recognize` | **没有。** Linux 没有系统自带的文字识别。照约定以 3 退出并说明原因；它是五级来源里的最后一级，缺了它前四级照常 | 已定 |
| `run`（构建模式） | **没有。** 以 2 退出并说明 Linux 上不提供 | 已定 |

### 3.2 设备

客户机看到的设备名和 macOS 上一致，引导脚本和内核命令行才不用分两套。

| 项目 | macOS | Linux 上的 QEMU 选项 | 客户机里 |
|---|---|---|---|
| 机型与处理器 | VZ | `-machine q35,accel=kvm -cpu host` | |
| 引导 | 内核、initrd、命令行 | `-kernel -initrd -append`，命令行一字不改 | |
| 主盘 | virtio 块设备，裸盘 | `virtio-blk-pci`，`format=raw` | `/dev/vda` |
| 额外的盘 | 按顺序，可只读 | 同上，按顺序；只读用 `read-only=on` | `/dev/vdb` 起 |
| 控制台 | virtio 控制台，写进 `serial.log` | `virtio-serial-pci` 加 `virtconsole`，字符设备写文件 | `hvc0` |
| 随机数 | virtio | `virtio-rng-pci` | |
| 网卡 | virtio，MAC 由参数给 | `virtio-net-pci`，MAC 相同 | `en*` |
| 目录共享 | virtiofs | virtiofsd，标签不变；内存用 `memory-backend-memfd,share=on` | `sysemble-repo`、`sysemble-control` |
| 其他 | | `-nodefaults -no-user-config -display none`，沙箱选项全开 | |

盘的缓存方式先用 QEMU 的默认（宿主页缓存，客户机的刷盘照实落盘）。克隆前客户机已经冻结、虚拟机已经暂停，这时用 reflink 克隆得到的盘是否干净，待试（LX6）。

### 3.3 生命周期

| 动作 | 做法 | 状态 |
|---|---|---|
| 就绪 | 与 macOS 相同：等控制目录里的 `ready`、`ip.txt`、`host_ed25519.pub`，`failed` 优先 | 已定 |
| 暂停、恢复 | QMP 的 `stop`、`cont`，以 QMP 事件为准，不以命令返回为准 | 待试：要在 100 毫秒内（LX5） |
| 正常关机 | 先恢复，再发 `system_powerdown`，等 `--shutdown-timeout` | 待试（LX5） |
| 强制停止 | QMP 的 `quit`；一秒没退就发 SIGKILL | 已定 |
| 标准输入关闭、`stop`、SIGTERM、SIGINT | 走同一条收尾路径，`state.json` 与事件的字段不变 | 已定 |

### 3.4 辅助进程自己被强杀

macOS 上虚拟机随辅助进程一起消失。Linux 上靠两层：

1. QEMU 用 `-run-with exit-with-parent=on` 启动，父进程一没它就退出。【文档】
2. virtiofsd 与 passt 在 QEMU 断开后自己退出；另外启动时也给它们设上“父进程死了就收到信号”。

验收与 macOS 相同：强杀辅助进程后 2 秒内，三个子进程都不在。待试（LX7）。

## 4. 网络与 SSH：不用 root

### 4.1 难点

macOS 上宿主能直接连 `192.168.64.x`。Linux 上要做到同样的事，得在宿主上建网桥或 TAP，这要管理员权限。项目的规矩是会话不提权，也不该要求每个用户先改系统网络。

### 4.2 做法

**每台虚拟机有自己的一张用户态网络，宿主经一个套接字文件连它的 22 端口。**

| 用途 | 网络 | 客户机能到哪里 |
|---|---|---|
| 封闭检验机、`--egress off` | QEMU 自带的 `user` 网络，`restrict=on` | 哪里都到不了，包括宿主 |
| 允许出网的工位 | passt，关掉“网关地址通到宿主本机” | 外网；到不了宿主只在本机监听的服务 |

- 客户机里的配置一个字不改：网段仍是 `192.168.64.0/24`，网关 `.1`，地址由运行时的租约给，`net` 文件照写。
- **SSH 走套接字文件，不在宿主上开端口。** 第一种网络用 `hostfwd=unix:<路径>-<客户机地址>:22`，QEMU 11.2 支持。【文档】 passt 只能转发到本机端口，由辅助进程接到同样的套接字文件上。
- 运行时的 `ssh` 加一条 `ProxyCommand`，由 `sysemble-vm connect <套接字>` 把标准输入输出接过去。目标仍写 `dev@192.168.64.200`，所以主机公钥的核对、连接复用都不变。这和平级被测机现在经 `target connect` 进去是同一个办法。

### 4.3 为什么不是别的办法

| 办法 | 不选的原因 |
|---|---|
| 宿主上的网桥或 TAP | 要管理员权限；会改用户的网络 |
| 允许出网时也用 QEMU 自带的 `user` 网络 | 客户机连网关地址就等于连宿主的 `127.0.0.1`，会碰到用户只在本机监听的服务，比 macOS 上放得更开。待试确认（LX2） |
| 转发到 `127.0.0.1` 的一个端口 | 能用，但本机所有用户都看得到；端口要分配，还要处理冲突 |
| vsock | 项目早先定了不做；镜像也要改 |
| 用平级被测机的转发器代替第一种网络 | 可行，而且不靠 QEMU 的网络代码。先用现成的；LX1 不成立时改用它 |

### 4.4 与 macOS 不同、需要主脑定的

- `--egress off` 的工位在 macOS 上仍能连宿主的非 DNS 服务，这在验收里记为已知限制。Linux 上用 `restrict=on` 会连宿主也到不了，更严。建议就按更严的来，在文档里写明。
- 允许出网的工位在 macOS 上同在一个网段，彼此能连；在 Linux 上天然不通。
- 防火墙规则照样在客户机里装，两层都在。

### 4.5 路径

套接字路径不能超过 107 字节，`ProxyCommand` 还要经过一层 shell。所以：

- 套接字放在 `$XDG_RUNTIME_DIR/sysemble/` 下，没有这个变量就用现有的 `/tmp/sysemble-<uid>/`；文件名是摘要，只有英文和数字。目录权限 0700。
- 运行时启动 `ssh` 时把 `SHELL` 固定为 `/bin/sh`，辅助进程的路径加单引号，`%` 写成 `%%`。用户的登录 shell 是 fish、仓库路径里有中文时都要能用——这台机器正好两样都占，已有一条测试因为路径里的中文失败。

## 5. `/work` 与文件归谁

virtiofsd 以当前用户的身份运行，不用 root。

| 情况 | 要达到的结果 | 做法 |
|---|---|---|
| `dev` 用户新建文件 | 宿主上属主是当前用户 | `dev` 的编号本来就与宿主用户相同 |
| 客户机里的 root 新建文件 | 宿主上属主也是当前用户，不报错 | `--translate-uid` 与 `--translate-gid` 的 `squash-guest` |
| 宿主上当前用户的文件 | 客户机里看到属主是 `dev` | 不翻译，编号相同 |
| `--repo-ro`、检验机的只读共享 | 客户机用 root 也写不进 | `--readonly`，由宿主一侧拒绝 |

- 新文件的属组：macOS 上继承所在目录的属组，Linux 上是进程的组。M1 的约定是“属组等于仓库目录的属组”，通常两者相同；目录属组不同的仓库会不一样，写进已知差别。
- 客户机里的 root 执行 `chown` 会怎样、软件包解包时会不会因此失败，待试（LX4）。
- 控制目录同样由一个 virtiofsd 提供，权限规则相同。

## 6. 平级被测机与画面（方向）

- **平级被测机**：UEFI 用 OVMF，变量区每台一份，放在 `efi-vars.fd`；网卡用 `-netdev dgram`，直接接运行时交来的那个数据报套接字，现有的转发器不用改。【文档】 客户机是 x86_64，正好补上 macOS 上只有 arm64 的缺口。停机等于断电：直接强杀 QEMU。
- **取画面**：`-display none` 加 QMP 的 `screendump`，写成 PNG；`seed` 用画面内容的摘要。“还没有画面”怎么分辨，待试（LX8）。
- **键盘与指点**：QMP 的 `input-send-event`。运行时现在发的是 macOS 的键码，Linux 要另有一张表，这一处会动共用代码，到时再提。
- **原生窗口**：L5 再定。

## 7. 运行时里要改的地方

都在 `crates/`，每处单独提交，macOS 的行为不变。

| 位置 | 改什么 | 属于哪一步 |
|---|---|---|
| `exec/ssh.rs` 三处拼目标地址，`supervisor/mod.rs` 拼给用户看的 `ssh` 命令 | 有套接字时加 `ProxyCommand` | L2，要先答 §9 第 1 条 |
| `supervisor/leases.rs` 的地址探测 | Linux 上不探测：每台虚拟机的网络互不相通，而探测会把包发到用户真实的局域网 | L3 |
| `supervisor/checkpoint.rs`、`diff/mod.rs`、`artifacts/mod.rs`、`target/peer/clone.rs` 四处克隆 | 用 `FICLONE`；文件系统不支持时整盘复制，并在结果里告诉用户 | L3 |
| `supervisor/mod.rs` 的 `guest_tool_path` | 按架构找 `target/guest/<架构>/` | L1 |
| `supervisor/awake.rs` | 有任务时用 `systemd-inhibit` 阻止睡眠；没有它就只记一条提示 | L3 |
| `sysemble-cli` 与运行时的 `doctor` | Linux x86_64 算支持；检查 KVM、QEMU、virtiofsd、passt、文件系统能否 reflink | L3 |
| `sysemble-env/src/network.rs` | Linux 上不读 `ifconfig`，用固定网段 | L3 |
| `verdicts.rs` 记录宿主信息的几个字段 | 填 Linux 的内核与处理器 | L4 |

## 8. 要做的小试验

等 QEMU、virtiofsd、passt 装好后做。每次只开一台 2 GiB 的虚拟机。先用现成的发行版内核加一个最小的 initramfs，不必等 L1 的镜像。

| 编号 | 试什么 | 成立的标准 | 不成立时 |
|---|---|---|---|
| LX1 | `restrict=on` 加套接字转发 | 宿主经套接字能连 22 端口；客户机看到来源是网关地址；客户机到不了宿主与外网 | 用平级被测机的转发器 |
| LX2 | 不加 `restrict` 时从客户机连网关地址 | 预期能连到宿主 `127.0.0.1` 的服务，从而确认不能用它 | 若连不到，可以省掉 passt |
| LX3 | passt | 能出网、能解析域名；连不到宿主本机的服务；22 端口转发可用 | 重新评估 |
| LX4 | virtiofsd 的四种归属情况，以及 `chown`、解包、git、编译 | §5 的表逐条成立 | 换 `--uid-map` 的办法 |
| LX5 | 暂停、恢复、关机的耗时 | 暂停与恢复各 100 毫秒内；正常关机 2 秒内 | 记录实际数字，与主脑商量 |
| LX6 | 冻结、暂停、reflink 克隆、恢复，五次 | 克隆的盘检查都干净，不用回放日志；每次 1 秒内 | 改用直写，或停机后克隆 |
| LX7 | 强杀辅助进程 | 2 秒内三个子进程都不在 | 另加看守进程 |
| LX8 | 取画面 | 点亮前后分得清；内容不变时摘要不变 | 留到 L5 |

## 9. 要先问的

1. **接口**：`ready` 事件与 `state.json` 要不要加一个可选字段 `ssh_socket`？macOS 不发，运行时没见到就照旧直连。另加一个子命令 `connect`。
2. `--egress off` 在 Linux 上连宿主也到不了（§4.4），是否接受。
3. 用户缺 passt 时，允许出网的工位是直接拒绝并说明，还是退回 QEMU 自带的网络并警告。建议直接拒绝。
4. 辅助进程只用工作区里已有的第三方包（`serde`、`serde_json`、`libc`），不新增。

## 10. 风险

| 风险 | 应对 |
|---|---|
| 各发行版的 QEMU 版本不一；套接字转发与“随父进程退出”都是较新的功能 | `probe` 检查版本，低于要求时说清楚；最低版本由试验定 |
| 15 GiB 内存 | 一次只开一台 2 GiB 的虚拟机；要两台同时在的检查项单独列出 |
| 子进程多了，残留的可能也多 | LX7 作为 L2 的验收项之一，`doctor` 与 `gc` 能认出残留 |
| 两边同时改 `crates/` | 每处单独提交，合并 `main` 后先跑全部测试再继续 |
