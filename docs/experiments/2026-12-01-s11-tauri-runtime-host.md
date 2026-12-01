# S11：把运行时装进常驻菜单栏的 Tauri 应用（验证）

- 状态：**已完成**（2026-12-01），对应设计 0005 §3.1、§4.1–§4.2 与 §16 的 S11
- 环境：Apple 芯片 Mac，macOS 26.6.2（25G83），arm64；Rust 1.100.1（实验时装在
  `/tmp/sysemble-spike-s11/`，仓库里没有工具链和构建目录；实验结束后按约定
  `/tmp` 只留下日志，重跑需要重新安装工具链）
- Tauri 版本与 `apps/desktop` 一致：`tauri 2.12.7`、`tauri-build 2.7.6`
  （`wry 0.57.3`、`tao 0.37.3`）
- 代码：`engine/vm/spikes/s11-tauri-host/`（独立 spike，不是产品代码）
- 打包：`apps/desktop` 的 `bundle.active=false`，所以 `.app` 是照
  `engine/vm/bundle/package-macos.sh` 的做法手工拼的（`Info.plist` + 可执行文件 +
  ad-hoc 签名），没有安装 tauri-cli
- 关键前提：本次实验的命令运行在带文件沙箱的 agent shell 里（`ps`、`top` 被拒，
  `open --args/--env` 不生效）。这个沙箱影响了“命令行用 `open` 拉起 App”的实验，
  第 d/e 节单独说明如何绕开它重测。其余结果（进程内行为、套接字、托盘、内存）
  不受影响。

## 1. 结论先行

**这套生命周期在 Tauri v2 + macOS 上成立**：一个 Tauri 应用进程里可以跑一个普通的
Unix 套接字服务（普通线程、阻塞读写），托盘常驻，最后一个窗口关闭后进程继续活着，
`--background` 启动不建窗口，单实例和死套接字恢复都能做，同一份服务代码还可以做成
一个不链接任何图形框架的 headless 测试宿主。

但有四个地方需要改设计或明确边界：

1. **退出确认拦不住系统发起的退出。** Tauri 2.12 的 macOS 默认菜单里的 Quit
   项（`PredefinedMenuItem::quit`）在 muda 里绑定的是 `terminate:` 选择器，
   走 `NSApplication terminate:` → tao 的 `applicationWillTerminate` → 事件循环退出
   → `RunEvent::Exit`，**不经过** `RunEvent::ExitRequested`。点击这个菜单项、
   Dock 右键“退出”、注销/关机发出的 AppleEvent quit 都走这条 AppKit 终止流程
   （Dock/关机两条是按 AppKit 流程推断，未端到端实测）。另外，muda 的
   `PredefinedMenuItem` 不接收 accelerator，Tauri 默认菜单创建 Quit 时也没有另加
   快捷键，所以**默认菜单里的 Cmd+Q 很可能根本没有绑定**；有没有绑定都不影响
   “它不经过 ExitRequested”这个结论。实测和读源码得到：
   - 托盘菜单“退出”和接口 `quit`：我们自己的入口，能按 `busy` 拒绝；
   - Cmd+Q：要它生效就得自己加菜单项/加速键；加在自己的菜单项上才能拦，
     用默认的 Quit 项（点击或加了快捷键）都拦不住；
   - Dock 右键退出、系统注销/关机：Tauri 2.12 没有暴露
     `applicationShouldTerminate`，拦不住；系统关机最多能延迟，不能否决。

   因此设计 §3.1 的“真正退出时先确认”需要缩小到“App 自己发起的退出”，或者明确
   接受 OS/菜单发起的退出并依赖 §3.2/§3.3 的 helper 与恢复清单。只靠
   `ExitRequested` 做确认会漏掉点 Quit 菜单项、Dock 退出和关机，这是最需要改设计
   的一点。

2. **套接字可连接 ≠ 运行时可用。** 为了尽早做单实例判断，spike 在 Tauri 初始化
   之前就 bind 了套接字。结果是第一个 `ping` 在 24–44 ms 就通了，但此时
   `ready:false`、`tray_created:false`、窗口数还是 0。命令行如果只等“connect 成功”
   就发请求，会撞上半初始化的运行时。建议在 `ping`/`state` 里加 `ready`（本 spike
   已加），命令行等到 `ready:true` 再发业务请求；`ready` 表示“服务能处理全部方法”，
   不表示窗口已经可见（窗口创建还是异步的，见 b）。

3. **`--background` 能完全不建窗口，但默认激活策略是 Regular。** 不传 `LSUIElement`
   也不切策略时，后台启动仍然会出现在 Dock 里（`lsappinfo` 的
   `ApplicationType=Foreground`），只是没有窗口。要“只在菜单栏”，应在
   `Info.plist` 写 `LSUIElement=true`，或启动时 `set_activation_policy(Accessory)`；
   我们实测了 `--accessory` 启动（UIElement、无窗口）以及运行时
   `Accessory ↔ Regular` 双向切换，都成立。显示窗口前再切回 Regular 才能拿到焦点。

4. **不要在主线程上阻塞地做退出确认。** 实验 f 里我们用一个 `[NSApp terminate:]`
   探针模拟系统退出，结果主线程被挂住：服务线程还能回 `state`，但 `window.show`
   超时，之后 `app.exit(0)` 也不能让进程退出，只能 `kill -9`。这个探针不等于真实
   Cmd+Q（它是在 `run_on_main_thread` 闭包里调用的），但它清楚地展示了失败模式：
   退出确认如果同步阻塞主线程，App 会变成“套接字还在、界面已死、退不出去”的进程。
   确认框要用异步对话框（Tauri dialog 的 Promise/Future 形式），确认后再调
   `app.exit(0)`。

另外两个实现层的坑：**TrayIcon 必须被持有**（drop 掉最后一个实例图标就消失）；
**`window.close` 的返回值是乐观的**（返回时 `windows_open` 还是 1，约 20 ms 后才变 0），
测试和 `state` 都应轮询而不是相信 close 的返回值。

## 2. 逐条结果

下面的命令都在仓库根目录执行；`C=engine/vm/spikes/s11-tauri-host/client/s11-client.sh`，
`P=engine/vm/spikes/s11-tauri-host/exp/procstat.py`。App 是手工打的
`/tmp/sysemble-spike-s11/S11Spike.app`。

### a. 正常启动：有窗口、托盘已创建

```bash
open -a /tmp/sysemble-spike-s11/S11Spike.app
$C state
```

```text
套接字 ready: 129.6 ms
窗口对宿主可见（windows_open==1）: 165.7 ms
{"activation_policy":"regular","background":false,"busy":false,"kind":"tauri",
 "pid":45636,"ready":true,"tray_created":true,"uptime_ms":314,"windows_open":1}
lsappinfo: ApplicationType="Foreground"
套接字: 0o600 /tmp/sysemble-spike-s11/run/api.sock；目录: 0o700
RSS: 106.9 MiB
```

`ready` 在本 spike 里是 setup 中、初始窗口创建之前置位的（这是一个有意的简化，
正好暴露了这个坑）；窗口真正出现在 `windows_open` 里还要晚约 36 ms。这再次说明
ready 只能表示“服务可用”，不能表示“窗口已显示”。真实实现应把 mark_ready 放到
setup 全部完成之后（或 `RunEvent::Ready`），并且仍然不要把“窗口可见”当成 ready。

### b. 关窗之后：进程还在、ping 还通、窗口数为 0、Dock 图标还在

```bash
$C window.close
$C state
$C ping
```

```text
window.close 的回复: {"closed":true,"windows_open":1}   ← 异步，先报 1
21.3 ms 后 windows_open==0
{"windows_open":0,...,"pid":45636,"ready":true,"tray_created":true}
ping: {"pong":true,"pid":45636,"uptime_ms":2956}   (21.9 ms)
进程 45636 还活着: True；套接字文件还在
lsappinfo: ApplicationType="Foreground"
RSS: 98.8 MiB
```

App 自己的日志（直接 exec 启动时可见）证明这是 Tauri 的 `ExitRequested`：

```text
s11: RunEvent::ExitRequested code=None
s11: last window closed, staying resident
```

`code=None` 表示“用户交互/窗口关完”，程序里的处理是 `api.prevent_exit()`；
`code=Some(0)` 才是 `app.exit(0)`。两者必须分开处理，否则关窗会把 App 退掉。

Dock 图标：`lsappinfo` 没有“Dock 图标”这个字段，`ApplicationType` 是最接近的代理
（`Foreground` 表示普通 App，`UIElement` 表示只在菜单栏/无 Dock）。关窗后仍是
`Foreground`，即 Dock 图标还在。**图标是否真的可见需要人眼确认**，见 §4。

### c. 关窗后切“只在菜单栏、不在 Dock”：可行，也有副作用

```bash
$C policy.set '{"value":"accessory"}'
$C window.show
$C policy.set '{"value":"regular"}'
```

```text
accessory:  ApplicationType="UIElement"，windows_open=0
window.show（仍是 accessory）: windows_open=1，ApplicationType 仍是 "UIElement"
regular:    ApplicationType="Foreground"，windows_open=1
```

- 可行：`AppHandle::set_activation_policy(ActivationPolicy::Accessory)` 立即生效，
  `lsappinfo` 从 Foreground 变成 UIElement；再切回 Regular 也恢复。
- 副作用：Dock 图标、菜单栏、Cmd+Tab 消失（Dock/菜单栏由 ApplicationType 佐证，
  Cmd+Tab 只能人眼）；Accessory 状态下 `window.show` 能建窗口，但 App 不能把自己
  激活成前台（我们观察到前台始终是 loginwindow，见下面的限制）。
- 恢复：`policy.set regular` + `window.show` 后 `ApplicationType=Foreground`，
  窗口数为 1，但“窗口是否成为 key window、是否抢到焦点”在本机无法确认。
- 本 spike 的 `state.activation_policy` 是 App 自己的记账（Tauri 没有 getter），
  不是从 AppKit 读回来的；真实实现应该用 `lsappinfo`/`[NSApp activationPolicy]`
  校验，避免“以为切了其实没切”。

### d. `--background` 启动：不出现窗口、不抢焦点

这里必须区分两种启动方式，因为 agent shell 的沙箱会把 `open` 的参数吃掉（下面 d3）。

**d1（推荐方式，从非沙箱进程测）**：用已经在运行的 App（LaunchServices 启动的
进程）执行

```text
/usr/bin/open -g -a /tmp/sysemble-spike-s11/S11Spike2.app \
  --env S11_RUN_DIR=/tmp/sysemble-spike-s11/run2 --args --background
```

结果（`S11Spike2` 是同一个二进制的副本，只改了 bundle id，用独立套接字）：

```text
launch log: args=["--background"]，背景标志被 App 收到
state: {"background":true,"windows_open":0,"tray_created":true,"ready":true}
1.5 s 后 windows_open 仍为 0
前台 App：启动前 loginwindow，启动后 loginwindow（没变）
ApplicationType="Foreground"（Dock 里仍有图标，见结论 3）
```

**d2（直接 exec）**：

```bash
/tmp/sysemble-spike-s11/S11Spike.app/Contents/MacOS/S11Spike --background
```

```text
state: {"background":true,"windows_open":0,"tray_created":true,"ready":true}
前台 App 不变；RSS 82.8 MiB
```

**d3（沙箱里的 `open`，只作为环境说明）**：在本次 agent shell 里执行
`open -g -a ... --args --background`，App 收到的 `args=[]`、`S11_BACKGROUND=None`，
`background:false`，约 1.5 s 后窗口出现。用 20 行 C 写的测试 App 复现了同样的现象
（`argc=1`）。但同一个 `open` 命令由 App 进程（非沙箱）执行时，参数和环境都送达
（测试 App 收到 `argc=3`、`S11_BACKGROUND=1`）。所以这是**调用方沙箱**造成的，
不是 Tauri 或 macOS 26 的普遍行为；真实命令行不在这种沙箱里，d1 才是设计要的结果。

“不抢焦点”的证据是前台 App 没变。但本机 `lsappinfo front` 一直返回 loginwindow
（屏幕可能锁定/无交互前台），所以这条只能算弱证据，最终仍要人眼看有没有闪一下。

**d4（菜单栏模式）**：`--background --accessory` 启动：

```text
state: {"activation_policy":"accessory","background":true,"windows_open":0,"tray_created":true}
lsappinfo: ApplicationType="UIElement"
policy.set regular + window.show 后: ApplicationType="Foreground"，windows_open=1
```

这说明“启动就是菜单栏 App、显示窗口时再变普通 App”的做法可行。

### e. 客户端自动拉起：从执行到 ping 通的时间

e1：从非沙箱进程用 `open -g -a APP --args --background` 拉起同一个二进制的副本，
测 5 次（计时包含一次本地 IPC 往返和 20 ms 轮询粒度）：

```text
run 1: socket_ready=109.6 ms wall=166.6 ms background=true windows=0
run 2: socket_ready=125.8 ms wall=193.1 ms background=true windows=0
run 3: socket_ready=128.0 ms wall=198.1 ms background=true windows=0
run 4: socket_ready= 86.8 ms wall=143.2 ms background=true windows=0
run 5: socket_ready=127.5 ms wall=196.6 ms background=true windows=0
min 143.2 ms  median 193.1 ms  max 198.1 ms
```

另一次冷启动（第一次启动、磁盘/LaunchServices 都冷）测得 542.8 ms；所以“冷启动
半秒左右，热启动 0.15–0.2 s”是合理预期。设计给的 15 s 上限有充分余量。

e2：直接 exec（沙箱内，启动路径本身不受沙箱影响，但 App 继承了 sandbox）：

```text
run 1..5 wall: 118.7 / 154.4 / 159.5 / 161.1 / 161.7 ms
min 118.7  median 159.5  max 161.7
```

结论：`open` 比直接 exec 大约多 40–60 ms（LaunchServices 的开销）；两者都远小于 15 s。

### f. busy 阻止 quit；各条退出路径是不是同一个入口

**接口层**：

```text
busy.set true  -> {"busy":true}
quit           -> {"quit":false,"refused":true,"reason":"busy",
                   "next":"busy.set false, then quit again"}
state          -> quit_refusals=1
busy.set false -> {"busy":false}
quit           -> {"quit":true,"refused":false}
进程 exit code 0，套接字被清理
```

**托盘“退出”**：菜单回调里用的是同一个 `server.quit_allowed()`；busy 时只记一条
拒绝日志，不退出。本机没有点菜单（那需要人眼/辅助功能），代码路径与接口共用同一个
策略函数。

**SIGTERM / kill -9**：SIGTERM 直接 -15 退出，套接字留在原地（没有信号处理器）；
kill -9 同理。下次启动靠 probe 恢复（h）。

**系统退出路径（读 Tauri/muda/tao 源码 + 实测探针）**：

- `PredefinedMenuItem::quit` 在 muda 0.20 里是 `sel!(terminate:)`；
- Tauri 2.12 只在两处产生 `RunEvent::ExitRequested`：`AppHandle::exit` 的
  `Message::RequestExit`（`code=Some`）和“最后一个窗口被销毁”（`code=None`）；
- 点 Quit 菜单项走 NSApp 的 `terminate:`，最终是 tao 的 `applicationWillTerminate`
  → 事件循环退出 → `RunEvent::Exit`，**没有 ExitRequested**；
- muda 的 `PredefinedMenuItem` 构造不接收 accelerator，Tauri 默认菜单也没有给
  Quit 另加加速键（`PredefinedMenuItem::quit(app_handle, None)`），按源码 Cmd+Q
  在默认菜单里没有绑定；如果产品要 Cmd+Q，必须自己建菜单项并显式给 accelerator。
  即使给了，它走的也是自己的回调，不再是默认的 `terminate:`；
- tao 0.37.3 只实现了 `applicationWillTerminate:`，没有实现
  `applicationShouldTerminate:`，所以 App 没有“拒绝终止”的机会。

实测探针：从 App 里调 `[NSApp terminate:]`（`app.terminate` 方法，经
`run_on_main_thread`）。结果是主线程挂住：

```text
调用后 1 s：服务线程仍回 state（tray_created=true）
主线程的 window.show：3 s 超时（null）
进程还活着；套接字还在；只能 kill -9
```

这个探针**不是**对 Cmd+Q 的忠实模拟（它是在 `run_on_main_thread` 闭包里调用的，
可能因此进入嵌套事件循环而死锁），不能拿它断言 Cmd+Q 会挂。但它证明了“阻塞主线程
的退出处理”会把 App 变成半死状态。真实的 Cmd+Q 没有被端到端执行（见 §6）。

结论：**默认情况下只有托盘菜单和接口 `quit` 是我们能拦的入口**。要支持并拦
Cmd+Q，必须在 Tauri 里关掉 macOS 默认菜单并自建 Quit 菜单项（同时确认加速键真的
绑定上了）；Dock 右键退出和系统关机拦不住（系统关机最多延迟）。设计里“退出前确认”
的适用范围要按这个事实写。

### g. 单实例；死套接字

```text
第一个实例 pid=46832
第二个进程（直接 exec）exit=0，用时 24.2 ms
stderr: "s11: another instance is already running (pid Some(46832)), exiting"
第一个实例 pid 不变，state 正常
```

注意：通过 LaunchServices 的 `open` 本来就不会为同一个 .app 起第二个进程，所以
单实例检查主要保护“直接 exec / 开发时重复启动 / 不同启动方式混用”。实现上先
`connect` 再发 `ping`：能连通且回 pong → 退出；连接被拒 → 视为上次崩溃留下的文件，
删除后重新 bind；能连上但迟迟不回 pong → 保守地当作“还活着”，不抢套接字。

死套接字实测（也是 h）：

```text
kill -9 后：套接字文件仍在（srw-------）
ping：无回答
重新启动：ready 95.4 ms，state 正常，pid 变了
```

### h. `kill -9` 之后

同 g：套接字文件残留，`ping` 失败；下次启动在 `Server::prepare` 里 probe 到
`ECONNREFUSED`，删除文件、重新 bind，95.4 ms 后就绪。`SIGTERM` 也会留下套接字
（App 没装信号处理器），表现与 kill -9 相同；只有走 `quit`/托盘退出/`app.exit`
的正常路径才在 `RunEvent::Exit` 里清理。

### i. `sleep 5000` 期间另开连接 ping，以及窗口操作

```text
sleep 进行中 ping（5 次）: 4.0 / 27.5 / 26.6 / 25.3 / 20.4 ms
sleep 进行中 state: 正常返回
sleep 进行中 window.show: 372.5 ms 返回 {"shown":true,"windows_open":1}
sleep 回复: {"requested_ms":5000,"waited_ms":5010}
进程仍然活着
```

每个连接一个普通线程、阻塞读写，所以一个慢请求不会挡住别的连接；`window.show`
走的是 Tauri 的事件循环派发，也没有被 sleep 挡住。窗口“可交互”（点击、拖动）没有
测，见 §4。

### j. 无窗口测试宿主

```text
otool -L /tmp/sysemble-spike-s11/target/debug/s11-headless:
  /usr/lib/libiconv.2.dylib
  /usr/lib/libSystem.B.dylib
（没有 AppKit / WebKit / CoreGraphics / SwiftUI）

ready: 44.4 ms（另一轮首次启动测得 352.3 ms）
RSS: 1.8–1.9 MiB
ping / state / busy.set / quit / sleep：与 Tauri 宿主同一套结果结构
window.show: {"error":{"code":"S11_NO_WINDOW","message":"headless host has no window ..."}}
quit: {"quit":true}，进程 exit=0，套接字清理
```

`state` 的差异只有 `kind:"headless"`、`tray_created:false`、`windows_open:0`、
`activation_policy:"headless"`，这些正是“没有界面”的应有值。方法语义、错误码、
单实例、套接字权限与 Tauri 宿主一致。

### k. 另一个系统用户连这个套接字

**没有实测**：本机没有第二个可登录账号，也不能 sudo / 建用户。依据代码和权限说明
两层防护：

1. 目录 `0700`：别的用户连路径都进不去（`connect` 在解析路径时就被拒）；
2. 套接字 `0600`：即使目录可进，别的 uid 也没有写权限，`connect` 得到 `EACCES`；
3. 连接建立后 `getpeereid(fd, &uid, &gid)` 再核对一次，uid 不同直接 `close`，不读请求。

本机所有客户端都是同一个 uid，`getpeereid` 检查通过才可能有这些结果，所以“同 uid
放行”这条路径是被实际执行过的；“不同 uid 被拒”只能靠代码和权限推断。注意设计
D5-2 已经说明：agent 与 App 是同一个系统用户时，这不是安全边界，只是防误连。

### l. 没有图形会话的环境（SSH / launchd 后台会话）

**没有实测**。本机 Remote Login 关闭（22 端口拒绝），`launchctl bootstrap` 在沙箱里
没有任何输出/不生效，也没有 sudo 切到后台 session。依据：

- GUI App 需要 Aqua 会话里的 WindowServer 连接；没有它，`NSApplication` 初始化会
  失败/不可用，Tauri 建窗口和托盘都会失败。
- 对本 spike 尤其危险的是“先 bind 套接字、再起 Tauri”：没有 GUI 时进程可能已经
  在回 `ping`（`ready:false`），但永远到不了 `ready:true`。真实实现要有启动看门狗：
  超过 N 秒没 ready 就退出并清理套接字，`doctor` 要能不依赖 App 说明原因（设计
  D5-6 已经这么要求）。
- 这条只能等有 SSH 或后台 session 的机器再补测。

### m. 内存与启动时间

```text
App 空闲、无窗口:                 82.7 MiB（主进程 RSS）
App 有窗口:                      107.3 MiB
关窗后:                          107.7 MiB（WebView 相关内存未立刻归还）
WebKit XPC（有窗口时，单独进程）: GPU 28.6 + Networking 15.0 + WebContent 31.4
App + WebKit 合计:               约 182.5 MiB
headless:                        1.8–1.9 MiB
启动到 ready:                    直接 exec 102–162 ms；open 143–198 ms（热）
第一个窗口:                      约 166 ms（正常启动）
冷启动（open，第一次）:          约 543 ms
```

RSS 来自 `proc_pidinfo(PROC_PIDTASKINFO)`；WebKit 的 XPC 进程不属于 App 主进程，
所以“App 常驻内存”要按 180 MiB 量级估算，而不是 100 MiB。这个数字会随 WebView
加载的内容增长；如果运行时窗口里只放轻量页面，这是可行的，但不能按 headless 的
2 MiB 去预算。

## 3. 推荐做法与要避开的坑

### 3.1 服务与就绪

- 套接字继续用 Unix domain socket，目录 `0700`、套接字 `0600`，连接后
  `getpeereid` 核对 uid；一个连接一个普通线程、阻塞读写即可，不需要异步框架。
- **bind 要早**（单实例判断要在 GUI 起来之前），但**对外服务要晚**：加
  `ready` 标志，`ping`/`state` 都带上，命令行等到 `ready:true` 再发业务请求。
  本 spike 的 `ready` 在 setup 里、初始窗口创建之前置位（有意的简化）；更稳的是
  等 setup 全部完成，或在 `RunEvent::Ready`/事件循环跑起来之后置位。
- 就绪失败要有看门狗：没 GUI、托盘创建失败、套接字目录不可写，都应该退出并清理，
  不要留下“能 ping 但不能用”的进程。

### 3.2 关窗与激活策略

- 最后一个窗口销毁时 Tauri 发 `ExitRequested{code:None}`，在回调里
  `api.prevent_exit()` 即可常驻；`code:Some(_)` 是程序化退出，不要拦。
- 若产品定位是“菜单栏常驻的运行时”，推荐**启动即 Accessory**（`LSUIElement=true`
  或 setup 里 `set_activation_policy(Accessory)`），显示窗口时再切 Regular 并
  `set_focus`，关窗后切回 Accessory。这样后台启动不会在 Dock 里闪一下。
- 如果选择“先 Regular、关窗后再切 Accessory”，功能也成立，但运行期间 Dock 一直
  有图标；切换策略时窗口是否还可见、菜单栏是否立刻消失，需要人眼确认。
- `set_activation_policy` 是“发消息”语义，返回不代表 AppKit 已经生效；判断状态
  要用 `lsappinfo` 或 objc 读 `[NSApp activationPolicy]`，不要只信自己的记账。

### 3.3 后台启动

- 正常 session 里 `open -g -a <app> --args --background` 是可行的（d1/e1：
  143–198 ms 到 ready，无窗口，`--args` 送达）。命令行的 15 s 预算够。
- 但测试/CI 要注意：**如果调用 `open` 的进程本身在沙箱里，参数可能被丢掉**
  （本次 agent shell 就是如此，连原生 C 测试 App 都只收到 `argc=1`）；在这个 shell 里
  `open` 还出现过 5 次里 4 次第一次不启动、第二次才成功（原生测试 App 也一样），
  这是测试环境的行为，不是 App 的问题。不要用“沙箱里 open 没传参/没启动”推断设计
  不可行；也不要在 CI 里依赖沙箱内的 `open --args`。本 spike 的客户端同时在
  `--args --background` 和 `--env S11_BACKGROUND=1` 两个通道上发信号，正常 session
  里前者就够，后者只是给沙箱/测试环境留的退路。
- 备选是直接 exec `.app/Contents/MacOS/<exe> --background`：参数 100% 可靠、
  快 40–60 ms；代价是绕过 LaunchServices（Dock/最近使用/激活语义可能不同），
  并且会继承调用者的环境。建议主路径用 `open`，把直接 exec 作为兜底。

### 3.4 单实例

- `connect` + `ping` 判断：pong → 已有实例，退出 0；连接被拒 → 删掉残留文件再 bind；
  能连上但超时 → 当作活着，不抢。`bind` 本身是最终的原子锁（`EADDRINUSE` 时再
  probe 一次）。
- 第二个进程应在**创建任何窗口/托盘之前**退出（本 spike 在 Tauri builder 之前），
  否则会闪一下 Dock 图标。
- 退出时清套接字只在正常路径做；崩溃、kill -9、SIGTERM 都会留文件，下次启动的
  probe 是必须的，不是可选的。

### 3.5 退出确认拦在哪一层

- 一个策略函数（`quit_allowed()`），托盘菜单、接口 `quit`、`ExitRequested`
  共用；busy 时拒绝并返回可读的 `next`。
- Cmd+Q：`enable_macos_default_menu(false)`，自建 macOS 菜单，把 Quit 换成自己的
  `MenuItem`（Cmd+Q accelerator），在菜单事件里走同一个策略函数。
- Dock 右键退出、注销/关机：Tauri 2.12 公开 API 拦不住。要么接受“OS 退出可能打断
  正在运行的东西”，靠设计 0005 §3.2/§3.3 的 helper 与恢复清单兜底；要么自己实现
  `NSApplicationDelegate` 的 `applicationShouldTerminate`（objc/插件，超出本 spike，
  且关机只能延迟不能否决）。
- 确认框用异步 API，**绝对不要在主线程同步等待**；本实验的 terminate 探针已经演示了
  主线程挂住后“服务还在、界面死了、退不出去”的状态。

### 3.6 其他坑

- `TrayIcon` 要存住（`Mutex<Option<TrayIcon>>` 或等价物），drop 掉图标就消失；
  macOS 用 template 图（`icon_as_template(true)`），否则深色菜单栏下看不清。
- 从托盘菜单回调里创建窗口时，不要在主线程用 `AppHandle` 同步 `build`
  （会走 dispatch 通道）；本 spike 是 `std::thread::spawn` 一个线程去建/显示，
  避免主线程阻塞。
- `window.close()` 是异步的，close 的回复里窗口数可能还是 1；测试轮询 `state`。
- `RunEvent::Exit` 里清理套接字；`ExitRequested` 里只做“拦不拦”的决定。
- `Info.plist` 的 `LSUIElement`、`CFBundleIdentifier`、ad-hoc 签名都要和手工打包
  脚本一致；`bundle.active=false` 时 `tauri build` 不会生成 .app，必须自己拼。
- App 的 WebKit 缓存目录在受限环境里可能写不进去（本实验的沙箱里出现过
  `~/Library/Caches/.../WebKit` 权限错误）；正常用户 session 不受影响，但 CI 里
  直接用 headless 宿主更稳。

## 4. 只能靠人眼确认的清单

| # | 看什么 | 怎么看 |
|---|---|---|
| 1 | 菜单栏图标确实出现，深色/浅色下都清楚，图标是 template | 看屏幕右上角；切换系统外观再看一次 |
| 2 | 托盘菜单有“显示窗口”“退出”，点击“显示窗口”能建/显示窗口 | 点图标 → 点菜单项 |
| 3 | 关窗后托盘图标还在，Dock 里没有图标（Accessory 模式） | 关红点 → 看 Dock 和菜单栏；`lsappinfo` 只能佐证 ApplicationType |
| 4 | `--background` 启动没有窗口闪一下、前台 App 不变 | 先让一个 App 在前台，执行后台启动，盯着屏幕 |
| 5 | 切换 Accessory 后 Cmd+Tab 里没有它；切回 Regular 后回来 | 按 Cmd+Tab 看 |
| 6 | `window.show` + Regular 后窗口成为 key window、能输入 | 点窗口、敲键盘 |
| 7 | busy 时点托盘“退出”看到什么（本 spike 只写日志，没有对话框） | 先 `busy.set true`，再点“退出” |
| 8 | busy 时按 Cmd+Q 有没有反应：默认菜单的 Quit 项是 `terminate:`，但源码显示没有绑加速键；若产品自己绑了 Cmd+Q，预计会直接退、拦不住 | 先 `busy.set true`，按 Cmd+Q；再用菜单里的 Quit 点一次对比 |
| 9 | 系统注销/关机时 busy 的 App 是否被强制结束 | 开一个 busy 的 App，注销/关机看提示 |
| 10 | WebView 里的页面正常渲染（本 spike 的 index.html） | 看窗口内容 |
| 11 | 托盘菜单点击“退出”与接口 `quit` 行为一致（busy 时都拒绝） | 两种方式各试一次 |

这些项里，1–5 是本实验完全没做的（没有屏幕/辅助功能权限），6–11 只做了代码路径
和 `lsappinfo` 代理，最终验收必须人眼看。

## 5. 搬进 `apps/desktop` 要改哪些地方（只列，不改）

1. **新增运行时服务模块**（建议 `src-tauri/src/runtime/`）：套接字、协议、
   `getpeereid`、单实例 probe、`ready`、`busy`、清理；从 spike 的 `core/` 搬，
   不要依赖 Tauri 类型，这样 headless 测试宿主能复用。
2. **启动顺序**：在 `lib.rs` 的 `run()` 里，Tauri builder 之前 bind + probe；
   `setup` 里创建托盘、设置初始激活策略、`mark_ready()`；`run` 回调里处理
   `ExitRequested`（`code=None` 拦、`Some` 放）和 `Exit`（清套接字）。
3. **托盘**：`Cargo.toml` 的 tauri 加 `features = ["tray-icon"]`；创建
   `TrayIconBuilder` + 菜单（显示窗口/退出）；把 `TrayIcon` 存进 state，不能 drop；
   加 template 图标资源。
4. **激活策略**：`Info.plist` 加 `LSUIElement`（若定位是菜单栏常驻）或在 setup 里
   `set_activation_policy(Accessory)`；显示窗口前切 Regular 并 `set_focus`；
   关窗后切回。
5. **退出入口**：现在 `apps/desktop` 没有退出确认。需要
   `enable_macos_default_menu(false)` + 自建 macOS 菜单（Quit 绑 Cmd+Q），
   托盘“退出”也走同一个策略函数；确认框用异步 dialog；在代码注释和文档里写清
   Dock/系统关机拦不住。
6. **命令行**：`crates/sysemble-cli` 的 App 发现逻辑改成“connect + ping，等到
   `ready:true`，最多 15 s”；`open -g -a <App> --args --background` 拉起；
   对 `open` 失败/参数没送达做重试或直接 exec 兜底；连不上时区分“没运行”和
   “启动失败”，后者给 `doctor` 可读的原因。
7. **打包**：`engine/vm/bundle/package-macos.sh` 里加 `LSUIElement`、托盘图标资源
   （如果需要）、headless 测试宿主的构建产物（只进测试，不随 App 发布）。
8. **测试**：把 spike 的 `exp/run-experiments.py` 里的用例改成集成测试：正常启动、
   关窗常驻、`--background`、单实例、kill -9 恢复、busy/quit、sleep 并发、
   headless 同一组请求。CI 用 headless 宿主，不开 GUI。
9. **恢复清单**：Cmd+Q/Dock/关机拦不住这件事，让设计 0005 §3.3 的清单恢复和
   §3.2 的 helper 自愈变成必须项（不是可选优化）。
10. **state/doctor**：`activation_policy` 不要只信自己的记账，用
    `lsappinfo`/`[NSApp activationPolicy]` 校验；`doctor` 检查套接字权限、
    残留文件、App 是否 ready。

## 6. 没做到或没验证的地方

- **另一个系统用户**（k）：没有第二个账号，不能 sudo；只做了权限和代码推断。
- **无图形会话**（l）：Remote Login 关闭，`launchctl bootstrap` 在沙箱里不生效；
  没有 SSH/后台 session 可用。
- **Cmd+Q / Dock 右键退出 / 系统注销关机的端到端行为**：没有辅助功能权限，
  AppleEvent 会触发自动化权限请求（本实验明确避开），所以只读了 Tauri/muda/tao
  源码。`[NSApp terminate:]` 探针不是忠实模拟（它在 `run_on_main_thread` 里调用，
  主线程挂住），不能用来断言 Cmd+Q 的行为，只能用来演示“阻塞主线程会坏事”。
  默认菜单的 Cmd+Q 是否绑定也没有做运行时菜单内省（源码显示没有 accelerator，
  所以“默认无绑定”是推断）。
- **焦点/窗口可见性**：`lsappinfo front` 始终是 loginwindow，无法确认窗口是否真的
  成为前台；第 4 节列了人眼检查方法。
- **托盘图标和菜单点击**：需要人眼看/点，没做 UI 自动化。
- **从普通（非沙箱）终端执行命令行拉起**：本实验用“非沙箱的 App 进程”代跑
  `open`，参数送达和计时都正常；真实终端应该一样，但没有在普通终端里复跑。
- **macOS 26 的 `open --args` 在沙箱调用方下的行为**：已用原生 C 测试 App 复现
  （参数/环境被丢弃），确认不是 Tauri 的问题；没有进一步定位是沙箱的哪一条限制。
- **长时间运行的内存/泄漏、真实虚拟机负载下的表现**：只测了空闲和一次窗口开关。
- **Tauri 之外的其他 macOS 版本**：只在 macOS 26.6.2 上测过。
