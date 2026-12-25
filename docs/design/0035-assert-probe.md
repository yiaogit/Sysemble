# 0035 从外面看一台机器：`assert probe`

- 状态：已实现；检验机镜像 1.1.0 已造，真机段 R820–R829 在一台 Mac 上通过（2026-12-24，`docs/acceptance/MC-real-machine.md`）。
- 依据：MP2b 契约第 21、22 条与修订一；设计 0013（执行器）、0025（平级被测机）、0033（安全基线检验）。

## 1. 解决什么

`assert exec` 的命令在被测机里面执行，得到的是被测机自己的说法。防火墙挡没挡、SSH 服务说的与做的是否一致，要从另一台机器看。`assert probe` 让封闭判定的检验机自己看，只有两件写死的事：

```yaml
- assert: {probe: {tcp: 443, expect: open}}
- assert: {probe: {tcp: 23, expect: closed}}
- assert: {probe: {tcp: 80, expect: closed, or_silent: true}}
- assert: {probe: {ssh_password: refused}}
```

`tcp` 必须写 `expect`，没有默认值：一条安全检验里“默认是开着”容易写反。没有 `timeout`：等端口的时限固定 10 秒。

## 2. 线上改了什么

三段，从检验机到被测机：

1. **控制台上的请求**（检验机协议 1 → 2）多两种 `op`：`{"op":"probe_tcp","port":443}` 与 `{"op":"probe_ssh"}`。回答照旧是一个头，没有附带的流。
2. **链路上的请求。** 检验机在一条空闲连接上先写一个字节说用途：
   - `1`：照旧，接到被测机的 SSH 端口，之后对拷。这一种没有端口号，也就没有可以改的端口。
   - `2` 加两个字节的端口号（高位在前）：问这个端口。运行时回一行 JSON，连接结束，什么都不对拷。例：`{"seen":"closed","by":"reset","elapsed_ms":3}`。
   - 其余的第一个字节：直接断开。
3. **转发程序。** 套接字文件的行为不变，仍只通到 SSH 端口。运行时在进程内另给它一个问端口的入口（`net/ports.rs`）：发 SYN，等回答，不建立任何可以传数据的连接。平级被测机平时用的转发程序也有这个入口，但只有检验机的链路会去用。

检验机连不了任何东西（MP2b 第 8 条），所以“从检验机连”实际是：检验机提出要连，由宿主上被测机那一侧的转发程序以网关的身份连。被测机看到的来源是 `192.168.127.1`，与每一次 SSH 登录相同。

### 端口的三种结果怎样分

| 看到什么 | `seen` | `by` |
| --- | --- | --- |
| SYN-ACK（确认号对得上） | `open` | `syn_ack` |
| RST（确认号对得上） | `closed` | `reset` |
| 被测机回的 ICMP“不可达”，代码 3、9、10、13，里面引用的正是发出去的那个段 | `closed` | `icmp_3_<代码>` |
| 10 秒内试了 10 次，没有以上任何一种，而机器在 | `no_answer` | 无 |
| 被测机的地址上什么都没有回应 | 不是结论，见下 | 无 |

- 收到 SYN-ACK 后回 ACK 再复位：服务看到的是一条完整的、没有内容的连接。
- **ICMP 算拒绝**：`nftables`、`iptables` 的 `reject` 默认回 ICMP 而不是 RST。这是被测机明确的拒绝，与丢掉不同；记成“没有回应”就不是实情了。证据写明是哪一种。
- **机器在不在。** 机器还没有网络时，每个端口都是沉默的；`or_silent: true` 若把这也当成关着，就会白白通过。所以看端口的同时一直在问地址（ARP，IP 层的包过滤挡不到它），这期间被测机至少要有一个帧回来，并且至少试过 3 次，才算 `no_answer`。否则步骤是 `inconclusive`/`no_access`，不论有没有写 `or_silent`。步骤做完后还会再看一次被测机是否在运行：已经停了的是 `target_exited`。

### SSH 那一问

检验机用镜像里现有的 `ssh`，以定义里 `access.ssh.user` 的名字连，只试 `none`：不给钥匙、口令、代理，批处理模式，不执行命令，不开会话。主机密钥照旧每次启动钉住。

**解析的是什么**：客户端的调试日志用 `-E` 写到单独的文件，服务端的横幅走标准错误（丢掉），所以横幅里写什么都进不了这个文件。只认整行：

- `debug1: Authentications that can continue: <逗号分开的名字>`：名字要是 1 到 64 个可见 ASCII 字符，最多 32 个；出现多次必须相同；
- `debug1: Authentication succeeded (none).` 或 `Authenticated to … using "none".`：不要凭据就放进去了。

其余一切都是没有可用的回答。运行时一侧对名字的形状再查一遍。

## 3. 结果表

| 步骤 | 看到 | 结果 |
| --- | --- | --- |
| `expect: open` | `open` | `pass` |
| | `closed` | `fail` |
| | `no_answer` | `inconclusive`/`no_access` |
| `expect: closed` | `closed` | `pass` |
| | `open` | `fail` |
| | `no_answer` | `inconclusive`/`no_access` |
| `expect: closed, or_silent: true` | `closed`、`no_answer` | `pass`（证据写明是哪一种） |
| | `open` | `fail` |
| `ssh_password: refused` | 报出的方式里没有 `password`、`keyboard-interactive` | `pass` |
| | 有其中之一 | `fail` |
| | 不要凭据就放进去了（`let_in`） | `fail` |
| | 连不上、主机密钥中途换了、没有可用的回答 | `inconclusive`/`no_access` |
| 任一种 | 被测机没有网络 | `inconclusive`/`no_access` |
| | 被测机没在运行 | `inconclusive`/`target_exited` |
| | 检验机自己的失败 | `inconclusive`/`tool_error`（MP2b 第 13 条） |

`let_in` 契约没有写，这里定为 `fail`：不要凭据就能进，不可能算“口令登录被拒绝”。没有新增 `inconclusive` 的原因：那个集合是封闭的，“没有回应”用 `no_access`，与“连不上”同一格，区别在步骤的 `probe` 与说明里。

## 4. 在哪里拒绝

方法阶段，没有任务、没有证据，都是 `SYSEMBLE_INVALID_ARGUMENT`，`details` 有 `backend`、`method`、`step`：

- `check.run`，平级被测机：自测没有检验机。让人改用 `sysemble verify`，或在自测里用 `assert exec` 问被测机自己。
- 封闭判定，`backend: workspace`（判工位自己的状态）：没有检验机，与它做不了的其他步骤同一个回答。
- 任何方法，模拟的被测机：没有另一台机器从外面看它。让人改成 `backend: peer`，或用 `check/v2` 的 `assert: {port: …}`。
- `verify.run`，平级被测机但 `network: none` 或没有 `access.ssh`：与其余进机器的步骤同一个回答（MP2b 第 2 条）。
- `check/v2` 里写了它、`tcp` 没写 `expect`、`or_silent` 不与 `expect: closed` 同用、两种一起写：定义不合法，按字段指出。

## 5. 证据

- 步骤的 `probe`：`{from: "checker", seen, tcp, by, offered, elapsed_ms}`。`check/v2` 端口断言原有的 `probe` 形状不变，两种以字段区分。
- `steps/<n>/checker.json`：看的步骤多一个 `from: "checker"`，别的步骤没有这一项；里面是请求与检验机的原话。
- `checker/checker.json`：检验点名了端口时，`link.ports` 有点名的端口、看了几次、要过几次没点名的端口。没点名端口的判定，这个文件的字段与以前相同（协议号与镜像版本除外）。
- 只有 `probe` 而没有别的进机器步骤的判定，不把登录用的口令或钥匙交给检验机，钥匙也不作为输入取进来：检验机只拿到用户名。

### 与种下缺陷的判定（`verify.probe`）

只看的检验也能种缺陷：带缺陷的那一次多一步 `assert exec`，要登录进去，所以要取钥匙；两次判的东西要能对得上，所以两次都把钥匙取作输入，但不带缺陷的那一次不把它交给检验机。`meta.json` 里 `outside_check` 写的那份与 `check` 写的那份用同一个缺陷脚本。

## 6. 威胁

- **写检验的人不能让检验机碰别的东西。** 步骤里没有地址、范围、协议、内容的位置，只有一个端口号；地址写死在转发程序里，是这次判定自己起的那台被测机，两者之间没有别的网络。
- **检验机被攻破时**也只能问检验点名的端口：名单在运行时手里，从检验定义算出，不来自检验机。问别的得到 `not_named`，计数，什么都不发给被测机。它能谎报看到的结果，与它能伪造其余三种步骤的结果一样（MP2b 第 19 条）。
- **被测机**能对任何端口给出它想给的回答，这正是要看的。它的帧照旧按不可信读：确认号、引用的端口与序号对不上的都不算。它多出来的影响只有一条：能让一次看端口最多用满 10 秒。
- **不是扫描。** 没点名的端口没有结论。“只有声明的端口有应答”这句话要与 `declared-tcp-ports` 从里面看的那份一起才站得住。

## 7. 做了什么、没做什么

在 Linux 上跑过的：转发程序对手写的客户机（三种结果、两种 ICMP、张冠李戴的回答、机器不在、网络来得太晚、中途停）；链路只放行点名的端口；真的 `sysemble-guest`、`ssh`、`sshd` 经回环配对（五种 `sshd` 配置，含冒充日志的横幅）；要 root 的一份：两个网络名字空间、真的内核网络栈与两个真的转发程序，`iptables` 的 `DROP` 与 `REJECT`；结果表每一行经 `verify.run` 与替身检验机走到证据。

在 Mac 上跑过的（2026-12-24）：arm64 的检验机镜像 1.1.0、真机段 R820–R829 与 R797、R798。镜像里的 OpenSSH 是 10.0p2，日志行按同样的读法认得出（R823）；认不出时结果是 `inconclusive`，不会错判。

不做：UDP；端口范围；读横幅；在检验机上执行别的东西；给 `probe` 写时限；自动重试（服务还没起来时 `closed` 就是 `closed`，前面自己写 `wait`）。

已知的限制：

- `ssh_password` 只问 `access.ssh.user` 这一个用户、从 `192.168.127.1` 来；`Match` 对别的用户或地址另有规定时看不出来。
- OpenSSH 9.8 起对没登录成功的来源有惩罚（`PerSourcePenalties`）。这一条没有试过：在同一次启动里连问很多次，后面的连接可能被拒，那一步是 `inconclusive`，不会是错的结论。
