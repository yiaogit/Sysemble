> 历史记录：其中的直连命令与环境变量已被 M1 的运行时取代。

# P2-a 独立验收报告（`sysemble env up/status/down` 及其镜像）

- 验收角色：**验收会话 C**（独立验收；只读源码/脚本/产物，只写本文件；未做任何 git 写操作）
- 日期：**2026-12-01**（Europe/Madrid；文中的 `02:49Z` 等日志时间为 UTC）
- 仓库：`sysemble/`，HEAD **`70212b0`**（`70212b0d0d45db374a45b71298c589ed159dc1f5`），基线 `70212b0` 加工作区未提交改动（验收开始时 `git status --porcelain` 48 条）
- 判定依据：`docs/plan/M0-contract.md` C1–C8；`docs/plan/M-task-plan.md` §3；评审报告 §4.2/§9.4
- 判定原则：不采信实现方说法。每一项都亲手跑；测试脚本只当一条证据，关键行为另用自写命令复核。拿不准的写“没能验证”。

**总体结论：通过。阻塞项 0；非阻塞问题 10 条。**
H1–H17 全部亲手复现通过；H18（两台并存）按任务要求只记录现象，不计入通过与否——现象是**两台拿到同一个 guest IP，第二台 `up` 失败并把第一台拖到不可达**，与“本次交付不承诺多环境并存”一致，但必须在 M1 之前解决。
本报告最重要的过程事实：**验收进行中，`engine/vm/image/build/` 被另一会话重建了**（旧 `disk.sha256` `e920c1a2…`，新 `805100f1…`，清单文件 mtime 从 03:37 变为 03:49，`created=2026-12-01T02:49:50Z`）。发现后把新镜像冻结到 `/tmp` 快照，H1–H18 全部在新镜像上重做；第一部分第 6 项也在新镜像上重跑。详见 §8.2 与 §9。

---

## 1. 总体结论

| 项 | 结论 |
|---|---|
| M0 契约 C1–C8 | **C2–C8 逐条实测通过**（见 §5、§6）；C1 是目录归属，只按 git status 的路径范围核对 |
| L1（孤儿 VM）、L2（pid 复用误杀）、L3（镜像脱钩）、L4（固定 MAC）、L7（变量名注入）、L8（超时/断连杀远端） | **通过**（H10–H15 真机复现） |
| 项目自己的 10 项检查 | **通过**（桌面测试在并发负载下失败过一次，单独重跑通过，见 §4.3） |
| 两台环境并存（H18） | **不在承诺范围，记录为失败现象**；不计入通过与否 |

没有发现需要阻塞合并的代码缺陷。发现的问题集中在：验收期间镜像被并发重建、多环境 IP 冲突、guest→宿主 gid 不映射、以及测试脚本中有几处“可能假通过”的断言。

## 2. 阻塞项

**无。**

说明：镜像在验收中途被重建是一个**流程/协调问题**，不是产品缺陷。最终镜像 `805100f1…` 已重新做完整验证（`--verify`、`image_test --docker --smoke`、官方 `env_real.sh` 16/16、H1–H17），因此不构成合并阻塞；但合并记录必须写明合并的是哪个 `disk.sha256`。

## 3. 非阻塞问题（10 条）

1. **验收期间镜像被并发重建。** 03:37 的 `engine/vm/image/build/`（`e920c1a2…`）在 03:49:50 被替换为 `805100f1…`，正好发生在 H1 启动之后。`docs/plan/PROGRESS.md` 显示 M0-1b（A）当时仍在“进行中”。应约定：验收开始后冻结镜像目录，或在任务书里给出唯一 `disk.sha256`。旧镜像上的 H1–H9 因此作废并全部重做。
2. **两台 VM 并存会 IP 冲突（H18）。** 两个不同 MAC 的 guest 都报告 `192.168.64.9`；第二台 `up` 因 known_hosts 主机键变化失败（36 s），随后第一台也 TCP 不可达。M1 契约已把“运行时自己管地址”列为待办；本次不承诺，但必须在 M1 前处理。
3. **guest 建的文件回到宿主时 gid 不映射。** guest 内 `dev` 的 gid 是 20（dialout），在 `/work` 建的文件在宿主上是 `501:0`（`yiao:wheel`），而宿主→guest 方向 `501:20` 是对的。uid/属主正确，gid 丢失；C5/C6 没有明说 gid，但评审 §9.4 第 3 条说“属主两边都正确”，建议补一条测试或文档。
4. **`env_real.sh` E03 声称覆盖 C4 四行表，实际只测三行。** `tools/e2e/env_real.sh:367-378` 没有“不带命令的交互式登录后 `pwd`”这一行；这一行只有我手动用 `ssh -tt` 补测（结果 `/work`）。
5. **E10/E11 没有“远端命令确实启动”的正向断言。** `tools/e2e/env_real.sh:470-496`、`:499-539` 只检查“超时返回 4 / 没有残留 sleep 300”。如果 SSH 连接层就超时（远端命令从未启动），E10 同样得到 rc=4 且无残留，会假通过。E11 若 1 秒内命令还没起来也会假通过。我在 H14b 先确认了 guest 里已有 `sleep 300`（pid 545）再杀本地 ssh。
6. **E14 无法区分 SIGINT 是否生效。** `tools/e2e/env_real.sh:685` 在 SIGINT 之后**无条件**再发 `kill -TERM`；一个忽略 SIGINT、只响应 SIGTERM 的 `up` 也会通过。并且 `:700-703` 对打断后的 `state` 只要求“非空”，`failed`/`stopped` 也算“可见”。我在 H11 实测 `up` 以 130 退出、状态是 `starting`，行为本身是对的。
7. **E15 只测了“改记录”，没测“复制一份镜像目录改清单”。** `tools/e2e/env_real.sh:736-775` 只改 `env.json` 的 `base.disk_sha256`，然后用 grep 匹配 `delete this environment`/`rm -rf`。任务允许两种做法之一，因此不算漏测；但错误匹配偏字符串化，建议同时断言退出码与“没有新 helper”。
8. **桌面 `probe_rejects_unsigned_unsupported_and_foreign_helpers` 在并发负载下会超时。** 第一次与 `cargo test --workspace`、`swift build` 并行跑时，`src/engine.rs:2172` 的 4 秒探针超时导致 `89 passed, 1 failed`（rc=101）；单独重跑 `93 passed, 0 failed, 2 ignored`（rc=0）。是测试时限太紧，不是产品失败，但 CI/本机高负载时可能复现。
9. **E08 只查 `cc`，不查 `gcc`。** `tools/e2e/env_real.sh:445` 的列表是 `rustc cargo cc`；C2 说删掉 `build-essential`，用 `cc` 作代理可以理解，但我按 H5 额外查了 `gcc`，确认也没有。
10. **README“现状”第 5 行的证据链不够硬。** 该行把 `vm-image` 的 `--smoke` 列为证据，但那个 smoke 是容器里的 bootstrap 冒烟，不是真实 VM 的 `env up`；仓库里真正做真机验证的 `tools/e2e/env_real.sh` 反而不在证据列表里（见 §7）。

另有两处建议性记录：H7 的 `PerSourcePenalties no` 是设计决定（guest 只从宿主 NAT 访问），因此“30 次未认证连接后 10 次 SSH 成功”这个断言在关闭惩罚后是**空转**的；l1/l2/l3/l4/l11 的单元测试大量使用替身（`RecordingLauncher`/`FakeProcessTable`），真实信号/进程行为只由 E14 和本报告的 H11/H12 覆盖，见 §6。

---

## 4. 第一部分：项目自己的检查

全部命令在仓库根执行；工具链 `CARGO_HOME=<repo>/../.tools/cargo`、`RUSTUP_HOME=<repo>/../.tools/rustup`。日志在 `/tmp/sysemble-accept-58835/logs/`，报告抄录关键行。

### 4.1 结果表

| # | 命令 | 退出码 | 通过/失败/跳过 | 备注 |
|---|---|---|---|---|
| 1a | `cargo build -p sysemble-cli` | 0 | — | 增量构建 `Finished dev` 0.21s |
| 1b | `bash engine/vm/macos/build.sh` | 0 | — | Swift 6.4 release；有 3 条 `~/Library/.../org.swift.swiftpm` 缓存不可写 warning，非致命 |
| 2a | `cargo test --workspace` | 0 | **178 passed / 0 failed / 0 ignored** | 9 个测试二进制；最大一个 100 |
| 2b | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | — | `Finished`，无 warning |
| 2c | `cargo fmt --all -- --check` | 0 | — | 无输出 |
| 3 | `cargo test`（`apps/desktop/src-tauri`） | 0（重跑） | **93 passed / 0 failed / 2 ignored** | 首次并行跑 rc=101（89/1/1），见 §3 第 8 条 |
| 4 | `python3 tools/validate.py` | 0 | **10 个文件全 ok** | 3 schema + 7 example；`all specs valid` |
| 5 | `bash engine/vm/macos/tests/vm_test.sh` | 0 | **77 passed / 0 failed / 0 skipped** | 仅静态，不启动 VM |
| 6a | `bash engine/vm/image/tests/image_test.sh` | 0 | **294 passed / 0 failed / 2 skipped** | 静态；2 SKIP 是未加 `--docker`/`--smoke` |
| 6b | `bash engine/vm/image/tests/image_test.sh --docker --smoke` | 0 | **373 passed / 0 failed** | 在最终镜像 8051 上重跑；首轮 e920 也是 373/0 |
| 6c | `bash engine/vm/image/build-image.sh --verify engine/vm/image/build` | 0 | — | `verify: OK ... disk sha256=805100f1…`（最终镜像） |
| 7 | `bash tools/hooks/tests/pre_push_test.sh` | 0 | **91 passed / 0 failed** | — |
| 8 | `bash tests/acceptance/run.sh` | 0 | **17 passed / 0 failed / 0 blocked** | `RESULT: PASS`；A10 记录 `git status entries: 210` 前后不变 |
| 9 | `git diff 70212b0 -- crates/sysemble-core spec/buildspec.schema.json` | 0 | **0 字节** | 符合 C5 的“回到基线” |
| 10 | `bash tools/e2e/env_real.sh` | 0 | **16 passed / 0 failed** | 最终镜像上重跑，61.4s；首轮 e920 也是 16/16 |

### 4.2 关键输出

```text
# 2a 汇总
test result: ok. 15 passed … / 23 / 8 / 10 / 8 / 14 / 100 / 0 / 0
passed=178 failed=0 ignored=0

# 3 桌面重跑
test result: ok. 90 passed; 0 failed; 1 ignored; … (lib)
test result: ok. 1 passed; … (cancel_build / engine_gate / engine_probe)
test result: ok. 0 passed; 0 failed; 1 ignored; … (real_vm)
passed=93 failed=0 ignored=2

# 4
ok spec/buildspec.schema.json … ok examples/env-basic/env.yaml
all specs valid

# 6c
verify: OK  schema=1 name=sysemble-vm version=0.3.0 arch=arm64
verify: OK  disk=disk.img size_bytes=12884901888 sha256=805100f1581beae0bf945acb594fcd471214332c5e5f3e6cf7b67a66d47d2b0d
verify: OK  dev.modes=env … dev.sudo=true
verify: manifest valid: …/engine/vm/image/build/sysemble-vm.json

# 8
SUMMARY: 17 passed, 0 failed, 0 blocked
RESULT: PASS

# 10
PASS E01 env up reached SSH in 5s
…
PASS E15 changed base.disk_sha256 was rejected with recovery instructions and no helper
SUMMARY 16 passed, 0 failed
```

### 4.3 关于桌面测试第一次失败

第一次 `cargo test`（桌面 crate）与根 workspace 测试、Swift 构建并行执行：

```text
test engine::tests::probe_rejects_unsigned_unsupported_and_foreign_helpers ... FAILED
panicked at src/engine.rs:2172:9:
… unsigned probe --json failed: timed out after 4s
test result: FAILED. 89 passed; 1 failed; 1 ignored
```

随后单独重跑（无其它 cargo/swift 负载）rc=0，93 passed、0 failed、2 ignored。判断是 4 秒探针时限在并发构建下太紧，记非阻塞；不能据此说产品失败，也不能说这个测试永远稳定。

---

## 5. 第二部分：H1–H18 亲手验证

环境：临时状态根 `SYSEMBLE_ENVS_DIR=/tmp/sysemble-accept-58835/manual/state`，`examples/env-basic` 的副本（`memory_mb: 2048`），镜像快照 `/tmp/sysemble-accept-58835/manual/image-snapshot`（`disk.sha256` `805100f1…`）。

| # | 行为 | 结果 | 关键实际输出 |
|---|---|---|---|
| H1 | `env up` 成功、打印命令可登录、耗时 | **PASS** | `rc=0 elapsed=5.12s`；`ip=192.168.64.9 mac=02:24:15:43:d1:58`；照抄 `ssh.command` 登录成功并打印 `/home/dev` |
| H2 | C4 四行表 | **PASS** | `pwd`→`/home/dev`；`bash -lc pwd`→`/home/dev`；`bash -lic pwd`→`/work`；`-tt` 交互登录后 `pwd`→`/work` |
| H3 | `whoami`/`id`/双向属主 | **PASS（owner 正确；gid 见非阻塞 3）** | `dev`，`uid=501(dev) gid=20(dialout)`；宿主文件 guest 见 `501:20 dev:dialout`；guest 建的文件宿主见 `501:0 yiao:wheel` |
| H4 | 免密 sudo 与 sudoers | **PASS** | `sudo -n id -u`→`0`；`440 root:root`；内容 `dev ALL=(ALL) NOPASSWD:ALL` |
| H5 | 无工具链、有 git、包数 | **PASS** | `rustc/cargo/cc/gcc` 全 MISSING；`git version 2.47.3`；`dpkg -l \| wc -l` = **228**（清单 `packages: 223`） |
| H6 | 无常驻 sysemble 进程 | **PASS** | `pgrep -a sysemble` 空、rc=1；`systemctl is-active sysemble-bootstrap` = `active`（`active (exited)`，oneshot 已退出） |
| H7 | PerSourcePenalties 与连接风暴 | **PASS（但断言空转，见 §3 末）** | `persourcepenalties no`；`/etc/ssh/sshd_config.d/sysemble.conf:9:PerSourcePenalties no`；30 次裸 TCP 全成功；随后 10 次 SSH 全成功 |
| H8 | `status --json` 字段 | **PASS** | `has(mac)=true has(base)=true has(boot_id)=true has(ports)=false has(profile)=false`；`mac=02:24:15:43:d1:58` 匹配 `^02:([0-9a-f]{2}:){4}[0-9a-f]{2}$`；`base.disk_sha256=805100f1…` |
| H9 | `down`：helper 消失、盘保留、幂等 | **PASS** | 首次 `rc=0 state=stopped`；`pgrep -f 'state-dir …/dev'` 空；`vm-disk.img` 仍为 12,884,901,888 B；第二次 `rc=0 state=stopped` |
| H10 | 再 `up`：IP/MAC 不变、家目录文件还在 | **PASS** | 第二次 `rc=0 4.94s`；`first=192.168.64.9/02:24:15:43:d1:58 second=192.168.64.9/02:24:15:43:d1:58`；`/home/dev/h10b-file` 内容 `home-persist` |
| H11 | `up` 就绪前 SIGINT | **PASS** | 0.1s 内看到 `pid=65168 state=starting`；SIGINT 后 `up exit rc=130`；`status rc=3 state=starting`；helper 仍在；`down rc=0` 后 helper 空；再 `up` 恰好 1 个 helper |
| H12 | 进程号复用不误杀 | **PASS** | 把 `helper_pid` 改成活着的 `sleep 600`（pid 65250）；`status rc=3 state=stale`；`down rc=0 state=stale`；`sleep 65250 STILL ALIVE` |
| H13 | 镜像摘要不一致 | **PASS** | 把 `base.disk_sha256` 改成 64 个 0 后 `up rc=1`；错误含 `delete this environment's state directory … (for example rm -rf …)`；helper 进程空 |
| H14 | 超时与断连杀远端 | **PASS** | 2s 超时 `rc=4 elapsed=2.06s`，5s 后 guest 无 `sleep 300`/`timeout`；长超时中途杀本地 ssh：杀前 guest 有 `545 sleep 300`，杀后 6s 两者皆无 |
| H15 | 环境变量名注入 | **PASS** | 合法名 `A_B` 正向执行（远端 marker `remote-ran`）；`A;touch /tmp/pwned`、`A B`、`1A` 均被拒（程序打印 `REJECTED rc=2`，即 EnvError 退出码），错误含变量名；guest 无 `/tmp/pwned`、无 marker |
| H16 | `env.yaml` 校验 | **PASS** | `ports`/`profile`/`evidence`/`whatever_field` 均 `unknown field` + 字段名；`Bad_Name`→`env.name.invalid /name`；`memory_mb:100`→`env.resources.memory_mb`；`cpus:99`→`env.resources.cpus`；全部 rc=1 |
| H17 | 构建模式回归与 sshd 未启动 | **PASS** | `vm_test.sh --boot --plan` rc=0，**80 passed / 0 failed**；串口日志显示到 `multi-user.target` 和 `login:`，无 `ssh.service`、无 `OpenBSD Secure Shell`、串口中没有 22 端口监听记录；有 `sysemble-vm-agent` 和 job 执行 |
| H18 | 两台同时（不在承诺内） | **记录（失败）** | alpha `rc=0 6s`、IP `192.168.64.9`；beta `rc=1 36s`，报 `REMOTE HOST IDENTIFICATION HAS CHANGED`，两台 `up` 报告的 guest IP 都是 `192.168.64.9`（beta 的 `state.json` 也记录 `.9`）；beta 失败后 alpha 也 `Operation timed out`；分别 `down` 均 rc=0；无残留 |

### 5.1 H1/H2 细节

- H1 的 5.12s 是“命令开始 → `up` 返回且 SSH 健康检查通过”的墙钟；官方 `env_real.sh` E01 在同一镜像上是 5s。
- `ssh.command` 原样执行（stdin 为管道）登录成功并打印 `/home/dev`；从真实终端粘贴时 ssh 会自动分配 pty。
- C4 第 4 行用 `ssh -tt` 模拟真实终端：`dev@sysemble-vm:/work$ pwd` → `/work`。若强行用管道而不给 `-tt`，ssh 不分配 pty，得到 `/home/dev`；这是 ssh 的行为，不是契约缺陷。

### 5.2 关于“打断”与“pid 复用”的补充

H11 记录的时间线：

```text
observed starting record after 2 polls: pid=65168 state=starting
helpers before SIGINT: 65168
up exit rc=130
status rc=3 / state=starting
down rc=0 / helpers after down: [end]
re-up rc=0 / helper count after re-up: 1 / running 192.168.64.9
```

H12 的环境里 `env.json` 的 `helper_pid` 被改成无关 `sleep` 的 pid；`status` 把状态判为 `stale`，`down` 没有发信号，`sleep` 仍存活。这与 L2 的修复目标一致。

### 5.3 H13 的额外真实案例

除故意改记录外，验收中真实发生过一次“镜像变了、克隆盘还在”：H1 用的旧镜像 `e920c1a2…`，镜像目录被重建为 `805100f1…` 后再 `up`，被同样的话术拒绝（`rc=1`，`run env down … rm -rf …`），没有启动 helper。这比 E15 的人为改记录更接近真实场景。

### 5.4 H14 的实际输出

```text
rc=4 elapsed=2.06s
ssh_exec: timed out after 2s: … did not finish
guest sleep leftovers: []
guest timeout leftovers: []

# 长超时 + 杀本地 ssh
guest before kill: [545 sleep 300]
local ssh pid=65335
ssh_exec exited rc=1
guest sleep leftovers: []
guest timeout leftovers: []
```

### 5.5 H17 的串口依据

`vm_test.sh --boot` 自己只断言 `rc=0/ready/done` 与两个导出文件，不检查 sshd。我把运行中的 `vm-serial.log` 复制出来（286 行，原临时目录随后被脚本删除）。依据：

- 日志有 `Reached target multi-user.target`、`sysemble-vm login:`，即所有常规启动单元已处理完；
- `grep -i ssh` 只有 `systemd-ssh-generator` 的 `AF_VSOCK` 失败与 `sshd-unix-local.socket`（systemd 的本地 generator），**没有** `ssh.service`/`OpenBSD Secure Shell` 的启动行，也没有 22 端口监听；
- 有 `sysemble-vm-agent` 的 `/work`、`/export` 挂载和 `job found; executing … job.sh`；
- guest 的 sshd 单元带 `ConditionKernelCommandLine=sysemble.mode=env`（`engine/vm/guest/ssh-service-sysemble.conf`），`run` 路径不带该 cmdline；引导单元同理未运行。

---

## 6. 第三部分：审查对方的测试是否真的在验

逐条读 `tools/e2e/env_real.sh` 的 E10/E11/E13/E14/E15，以及 `crates/sysemble-env/src/` 里 `l1_`/`l2_`/`l3_`/`l4_`/`l7_`/`l8_`/`l11_` 测试。

### 6.1 端到端脚本

| 项 | 位置 | 判断 |
|---|---|---|
| **E10 超时** | `tools/e2e/env_real.sh:470-496` | 真实 VM、真实 `ssh_exec`，但不是“永远通过”。**弱点**：没有正向断言“远端 sleep 300 已经起来”；若 SSH 连接层在 2 秒内没连上，同样 rc=4、同样无残留，会假通过。`pgrep -a -x sleep` 只查同名进程，不查 `timeout` 残留。 |
| **E11 断连** | `:499-539` | 真实杀本地 ssh，检查 `sleep`/`timeout` 残留。**弱点**：同样没有“杀之前远端命令已在跑”的正向断言；1 秒内没起来就假通过。找不到本地 ssh 进程会 fail，这一点不空。 |
| **E13 第二次 up** | `:576-597` | 强：同时比较 IP、MAC、`/home/dev` 文件内容、`vm-disk.img` inode。潜在空转是“第二次 up 其实是幂等 no-op”——但 E12 先验证了 down 后 helper 消失，序列上堵住了。 |
| **E14 打断** | `:638-733` | 真实 SIGINT、真实 helper、检查 status/down/re-up 恰好一个 helper，整体是有效的。**弱点**：`:685` 在 SIGINT 后无条件 `kill -TERM`，无法证明 SIGINT 本身生效；`:700-703` 只要求 state 非空，`failed`/`stopped` 也会通过；down 前没有断言 helper 仍活着，所以“down 停掉孤儿”可能是空转。H11 实测 rc=130、state=starting，行为本身正确。 |
| **E15 换镜像** | `:736-775` | 真实改 `env.json`、真实 `up`、检查错误话术与没有 helper，基本有效。**弱点**：只测“改记录”不测“换镜像目录改清单”；用 grep 匹配 `rm -rf`/`delete this environment`，错误可读性靠字符串；没有断言退出码类别。 |

### 6.2 单元测试

| 测试 | 位置 | 判断 |
|---|---|---|
| `l1_interrupted_up_is_visible_and_adoptable` | `manager.rs:1687-1734` | **替身**：`RecordingLauncher` + 假进程表；所谓“Ctrl-C”是 `BackendFactory` 里的 `panic!`，不是信号。它验证的是 manager 提前写 `env.json` 与 adopt 逻辑，不能证明真实 SIGINT 路径；真实路径由 E14/H11 覆盖。 |
| `l1_failed_up_keeps_a_visible_record` | `manager.rs:1736-1751` | 假 launcher 失败；验证 failed 可见、down 幂等，合理。 |
| `l2_pid_reuse_is_not_signalled` | `manager.rs:1753-1787` | **替身**：把假进程表里 4242 的命令改成 `python3`，断言不 terminate/不 force；逻辑对，但依赖假进程表。真实由 H12 覆盖。 |
| `l2_mismatched_boot_id_is_not_signalled` | `manager.rs:1789-1806` | 改 `state.json` 的 boot_id；合理；真实场景未单独复现。 |
| `l3_image_change_is_rejected_before_launch` | `manager.rs:1808-1833` | 改假镜像清单的 sha，断言错误话术与 launcher 调用次数不变；合理。真实由 H13 与 H1/H10 之间的意外重建覆盖。 |
| `l4_mac_is_stable_and_valid_across_ups` | `manager.rs:1835-1855` | 假 launcher 的 `--mac` 参数两次相同且 `02:` 开头；真实由 H10 覆盖。 |
| `l7_rejects_invalid_env_names` / `l7_invalid_env_names_do_not_spawn_ssh` | `exec.rs:654-698` | 好：非法名单真实调用 `remote_command`；用假 ssh 脚本的 marker 证明没有 spawn；另有合法名正例。真实由 H15 覆盖。 |
| `l8_remote_commands_are_wrapped_in_timeout` / `l8_ssh_argv_requests_a_pty` | `exec.rs:605-651` | **只验字符串/argv**（`timeout --kill-after`、`-tt`），不验证远端进程真的死。真实行为由 E10/E11/H14 覆盖；E10/E11 的正向断言弱点见上。 |
| `l11_out_of_subnet_guest_ip_is_rejected` | `manager.rs:1857-1880` | 假 launcher 写 `control/ip.txt`，manager 真实读取并调用 `network::validate_guest_ip`；`network.rs:244-253` 覆盖非法/越界/掩码。逻辑不是替身。真实 VM 上只有 E16 的正向“ip.txt 在网段内”，没有真实的越界 ip.txt 注入。 |

**结论：** 没有发现“条件在任何情况下都成立”的纯空断言，但确实存在**可能假通过的路径**（E10/E11 缺正向控制、E14 的 TERM 兜底与宽松 state 检查、E03 漏第四行、E08 用 cc 代替 gcc）。声称覆盖 L1/L2/L3 的单元测试大多是替身测试；真正能证明产品行为的只有 E10–E15 和本报告的 H10–H15。

---

## 7. 第四部分：对外说法抽查

### 7.1 `README.md` “现状”表

| 行 | 说法 | 判断 |
|---|---|---|
| 1 | `validate`/`plan` 校验 buildspec、生成确定性 plan、只支持 Debian/Ubuntu 族 | **属实**。`tests/acceptance` 17/17、`validate.py` 10 个文件全过；CI 有 `schema`/`rust` job。 |
| 2 | 从 spec 构建 x86_64 Debian 盘（GPT/ESP/GRUB/UEFI，qcow2/raw），QEMU 启动断言 | **本次未重跑**；CI 有 `boot-smoke`/`desktop-smoke`，P0-b/c/d1 验收记录存在。按既有证据判断属实，但属 P0 范围，不在本次亲手复验。 |
| 3 | 构建 live ISO 并从光盘启动断言 | **本次未重跑**；CI 有 `live-smoke`，P0-d2 记录存在。 |
| 4 | 无头安装器与 TUI 冒烟（已知超时抖动） | **本次未重跑**；CI 有 `install-smoke`/`tui-install-smoke`，P0-d3 记录存在。 |
| 5 | `env up/status/down` 创建/查询/停止可 SSH 工位；依赖开发机 helper 与镜像；未打进 App | **属实**。H1–H17 亲手验证；桌面 crate 不依赖 `sysemble-env`（`grep` 无命中）。**证据链偏弱**：列出的 `vm-image --smoke` 是容器 bootstrap，不是真实 VM；真机证据 `tools/e2e/env_real.sh` 未列入。 |
| 6 | 桌面 App 构建向导，`.app` 依赖本机源码树 | **本次未重跑 GUI**；P1-a/e4/e5 验收记录存在，P1-e5 明确写了“依赖源码树、未公证”。判断属实。 |

### 7.2 “已知限制”

| 条 | 判断 |
|---|---|
| buildspec 与构建器有落差（列了不落实的字段） | **属实**（P0 验收与评审 §3.3 均如此）；不在本次复验。 |
| `.app` 不自包含 | **属实**（P1-e5 明确记录；本机未重打包）。 |
| 没有正式签名，ad-hoc、未公证 | **属实**（P1-e5）。 |
| 只在虚拟环境验证过，无实机/直通/HIL | **属实**；本次也只用了 Virtualization.framework。 |
| 工位是独立 VM，但不构成对恶意代码的隔离保证；仓库默认读写挂载 | **属实**。ADR 0004 §9 原文即“防误操作，不对抗蓄意逃逸”；H3/E05 实测 `/work` 可写。 |

链接检查：README 中 32 个相对链接全部存在（逐个 `os.path.exists`），包括 `docs/design/0004-architecture-baseline.md` §9、`docs/reviews/…`、`docs/acceptance/P0*.md`、`P1-*.md`。未发现死链或“已公证/已跨机分发”等夸大声明。

### 7.3 `examples/env-basic/README.md` 照做

步骤 1（build helper、`IMAGE_DIR`、可选状态根）→ 步骤 2（`cd examples/env-basic; ../../target/debug/sysemble env up --image-dir "$IMAGE_DIR" --json`）→ 步骤 3（`status --name dev --json` 取 `ssh.command`，登录后 `cd /work; bash hello.sh`）→ 步骤 4（`down`）**全部走得通**。实测 `hello.sh`：

```text
hostname: sysemble-vm
user:     dev
/work:    writable
```

`up` 返回的 `ssh.command` 可直接登录；`status` 在 stopped 时 rc=3，符合 CLI 帮助。唯一偏差：验收的 2048 MiB 上限要求，我在副本里加了 `resources.memory_mb: 2048`，没有按 README 默认的 4096 跑；README 的默认值本身与 C5 一致。README 说镜像可放在 `~/Library/Application Support/Sysemble/engine-vm/0.3.0`，代码的默认根确实是该目录（`image.rs:340-350`），但本机没有安装到那里的镜像，这条只做了代码核对。

---

## 8. 环境

### 8.1 本机

| 项 | 实际值 |
|---|---|
| 机器/架构 | Apple Silicon Mac，**arm64**，10 CPU，16 GiB（`hw.memsize=17179869184`） |
| 系统 | macOS **26.6.2**（Build **25G83**） |
| Rust | `cargo 1.100.0 (3acc79c0c 2026-11-05)`，`rustc 1.100.0 (0ef1bc386 2026-11-09)`；`CARGO_HOME=<repo>/../.tools/cargo` |
| Swift | Apple Swift **6.4**（swiftlang-6.4.0.34.1 clang-2100.3.34.1） |
| Python | 3.14.3；`jsonschema 4.26.0`、`PyYAML 6.0.4`（`pip --target /tmp/sysemble-accept-58835/pylibs`） |
| 其他 | `jq-1.7.1-apple`；Docker daemon **29.1.2** |
| 日期 | 2026-12-01（Europe/Madrid） |

### 8.2 镜像

| 项 | 值 |
|---|---|
| 最终 `engine/vm/image/build/` | `sysemble-vm:0.3.0`，arm64，12,884,901,888 B 逻辑，`packages=223`，清单 `created=2026-12-01T02:49:50Z` |
| 最终 `disk.sha256` | **`805100f1581beae0bf945acb594fcd471214332c5e5f3e6cf7b67a66d47d2b0d`** |
| 验收开始时 | `disk.sha256=e920c1a2932eca94831fdb9df658dc7c5a91a3f33d0e83ccc392c17b70470b3d`（03:37），03:49:50 被重建 |
| 快照 | `/tmp/sysemble-accept-58835/manual/image-snapshot`（APFS clone，sha 与最终值一致） |
| 清单契约 | `dev.sudo=true`，无 `dev.toolchain`，无 `dev.env`；`engine.image=sysemble-engine:0.1.0` |

`git diff 70212b0 -- crates/sysemble-core spec/buildspec.schema.json` 为 0 字节（C5 的回退项）。

---

## 9. 没能验证的项与原因

1. **README 现状第 2–4 行（Debian 盘/live ISO/安装器）没有亲手重跑。** 它们在 Linux CI 上需要 root、mmdebstrap、QEMU/OVMF；本机是 macOS，且属 P0 范围，不在 P2-a 验收清单内。只核对了 CI job 与既有验收记录。
2. **桌面 App 的 GUI 与打包未重跑。** P2-a 不涉及 GUI；P1-e5 已记录过 GUI 首启安装的 BLOCKED。
3. **H18 的“两台”只记录现象，不能算通过。** 两台拿到同 IP，第二台失败并影响第一台；任务明确说不在承诺范围。
4. **C4 第 4 行的“真实终端”是 `ssh -tt` 模拟。** 没有人工在 GUI 终端里粘贴；但 pty 已分配、`pwd` 结果与契约一致。
5. **guest→宿主 gid 映射未按契约判定。** 契约没有写明 gid；实测 uid 正确、gid 变成 0，记非阻塞。
6. **镜像内容没有离线挂载检查。** 只通过清单、sha256/size、guest 内行为（无工具链、有 git、sudo、sshd 配置）验证；没有把 `disk.img` 挂到 Linux 里逐包核对。
7. **没有审阅全部 48 条未提交改动的逐行 diff。** 范围是 P2-a 的运行行为；`sysemble-core`/buildspec 的回退用空 diff 证明，其它目录只看被行为覆盖的部分。
8. **E10/E11 的“远端命令已启动”正向控制没有在脚本里补。** 我用 H14b 的 `pgrep` 在杀 ssh 前确认了 `sleep 300`；E10 本身没有同等证据，报告按“行为通过、测试断言有弱点”记录。

---

## 10. 证据与清理

- 所有临时日志在 `/tmp/sysemble-accept-58835/logs/`（构建、workspace/clippy/fmt、桌面、validate、vm_test、image_test、hooks、acceptance、两轮 env_real、H11/H14 脚本、串口日志），结束时随整个目录删除；本报告已抄录关键输出。
- 结束时 `pgrep -fl sysemble-vm` 为空；两轮官方 E2E 的临时树均自行删除；H18 的两台用不同状态目录，分别 `down` 后无 helper。
- 未做任何 git 写操作；唯一写入仓库的文件是本报告。
