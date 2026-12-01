# M0 契约：镜像（A）与运行时（B）共用的约定

- 状态：冻结（2026-12-01）。A、B 的任务书都引用本文件；两边对接的东西只在这里定义
- 依据：`docs/plan/M-task-plan.md` §3，`docs/reviews/2026-11-30-opus-architecture-review.md` §9，`docs/design/0004-architecture-baseline.md` §14
- 基线：提交 `70212b0` 加上工作区里尚未提交的 P2-a 改动
- 本文与 `engine/vm/guest/README.md`、`docs/plan/P2-env-workplan.md` 冲突时，以本文为准

发现本文有矛盾或漏洞时：停下来，在报告里指出，不要自行选一种解释。

## C1 目录归属

| 会话 | 可以写 |
|---|---|
| A | `engine/vm/image/**`、`engine/vm/guest/**` |
| B | `crates/**`、`spec/**`、`examples/**`、`tools/validate.py`、`engine/vm/macos/**`、根目录的 `Cargo.toml` 和 `Cargo.lock` |
| 都不能写 | `docs/**`、`.github/**`、`tests/acceptance/**`、`apps/**`、`builders/**`、`README.md` |

git 只许用只读命令：`git status`、`git diff`、`git log`、`git show`。把文件恢复到某个提交的内容时用 `git show <提交>:<路径> > <路径>`。禁止 `add`、`commit`、`checkout`、`restore`、`reset`、`stash`、`push` 以及任何改动索引或提交历史的命令。

## C2 镜像版本与清单

- 版本仍是 `0.3.0`，引用仍是 `sysemble-vm:0.3.0`。这个版本从未发布，直接重做。
- 清单 `sysemble-vm.json` 的 `dev` 段：
  - 删除 `dev.toolchain` 整段。
  - 新增 `"sudo": true`。
  - 其余字段（`modes`、`cmdline`、`bootstrap_unit`、`repo_tag`、`control_tag`、`ssh.port`、`ssh.user`）不变。
- 镜像里不再有 `build-essential`、`rustc`、`cargo`。保留 `openssh-server`、`git`。新增 `sudo`。
- B 不得依赖镜像里有任何语言工具链。

## C3 一次性引导协议

`engine/vm/guest/README.md` 里“Env-mode bootstrap protocol (v3)”一节保持不变，只改下面三处：

1. **sudo**：引导在建好用户之后写 `/etc/sudoers.d/90-sysemble`，内容为 `<用户> ALL=(ALL) NOPASSWD:ALL`，权限 0440，并用 `visudo -cf` 校验；校验不过按引导失败处理（写 `failed`）。原协议里“the user never gets sudo”作废。
2. **sshd 配置**：删除 `SetEnv CARGO_TARGET_DIR=…` 这一项。其余各项不变。
3. **用户编号冲突的提示**：用户已存在但 uid 或 gid 与 `uid_gid` 里的不同时，`failed` 的那一行必须包含这句英文原文：`delete this environment's cloned disk and run env up again`。

控制目录里的文件名、格式、原子写入的方式、各等待时限都不变。

## C4 登录后的当前目录

镜像里新增 `/etc/profile.d/sysemble-workdir.sh`：当 shell 是交互式的、并且 `/work` 是一个挂载点时，执行 `cd /work`；其他情况什么都不做。

由此得到的可观察行为，两边的测试都按它写：

| 命令 | 输出 |
|---|---|
| `ssh … dev@<ip> pwd` | `/home/dev` |
| `ssh … dev@<ip> 'bash -lc pwd'` | `/home/dev` |
| `ssh … dev@<ip> 'bash -lic pwd'` | `/work` |
| 不带命令的交互式登录后执行 `pwd` | `/work` |

`sysemble env up` 打印的 SSH 命令不变。此前任何文档里“登录后 `pwd` 是 `/work`”的说法，都按上表理解。

## C5 `env.yaml`（`sysemble/env/v1`，最小集）

```yaml
apiVersion: sysemble/env/v1    # 必填
name: dev                      # 必填，^[a-z][a-z0-9-]{0,31}$
runtime: vm                    # 可省略，只接受 vm
image: sysemble-vm:0.3.0       # 可省略；名字:版本 的引用，或一个目录路径
spec: buildspec.yaml           # 可省略；只记录路径和 sha256，不解析其内容
repo:
  path: .                      # 必填；相对 env.yaml 所在目录；以读写方式挂到 /work
resources:
  cpus: 4                      # 可省略，1–8，默认 4
  memory_mb: 4096              # 可省略，2048–16384，默认 4096
ssh:
  key: null                    # 可省略；给出时是私钥路径，旁边必须有同名 .pub；省略则按环境生成
```

- 删除的字段：`ports`、`idle_timeout_minutes`、`evidence`、`resources.disk_gb`、`repo.mount`、`repo.access`、`ssh.user`。
- 任何未列出的字段（包括上面删掉的）都是校验错误，错误信息里要有字段名。
- 用户名固定取镜像清单的 `dev.ssh.user`。
- 镜像的解析顺序：命令行的 `--image-dir` 优先，其次 `env.yaml` 的 `image`，最后是内置默认 `sysemble-vm:0.3.0`。
- **`sysemble-core` 和 `spec/buildspec.schema.json` 回到提交 `70212b0` 的内容**：buildspec 里不再有 `dev.env`。`env.yaml` 不依赖 buildspec。

## C6 状态目录与 helper

在现有状态目录的基础上：

| 项 | 约定 |
|---|---|
| `env.json` 新增 `mac` | 每个环境在第一次 `up` 时生成一次并保存，之后不变。格式 `02:xx:xx:xx:xx:xx`（本地管理的单播地址），小写十六进制 |
| `env.json` 新增 `base` | `{"ref": "sysemble-vm:0.3.0", "disk_sha256": "<清单里 disk.sha256 的值>"}`，在克隆磁盘时写入 |
| `env.json` 的写入时机 | helper 进程一启动成功就写，`state` 为 `starting`，带 helper 的进程号；不等到引导就绪 |
| helper `serve` 新增参数 | `--mac <地址>`：虚拟网卡用这个地址。不给时行为与现在相同（随机） |
| `state.json` | 已有的 `pid` 和 `boot_id` 保留；helper 一启动就写一次（`state` 为 `starting`），不等到引导就绪；判断 helper 是否还活着时，进程号、`boot_id`、进程命令行三样都要核对 |
| `env.json` 新增 `boot_id` | 记录启动 helper 时得到的 `boot_id`，判活时与 `state.json` 里的比对（2026-12-01 补充：B 在实现中指出原契约没有规定它放在哪） |

`--json` 输出：删除 `ports` 和 `profile`；新增 `mac`、`base` 和 `boot_id`；`spec` 和 `spec_sha256` 在没给 `spec` 时为 `null`。

## C7 例子

`examples/dev-rust/` 删除，换成 `examples/env-basic/`，里面只有三个文件：`env.yaml`（只写必填项和注释）、`hello.sh`（打印主机名、当前用户、`/work` 是否可写）、`README.md`（照着做能起一台环境并登录的步骤）。不带 buildspec。

## C8 两边的先后

- `spec` 给了但文件不存在：按校验错误处理（2026-12-01 补充）。
- A 和 B 的单元级工作互不依赖，同时进行。
- 需要真实虚拟机的验证（任务计划的 M0-4）要等 A 的新镜像做出来。B 在第一轮里只做不需要新镜像的部分；真机验证由主脑在 A 完成后另行下发。
- B 的真机验证使用 `engine/vm/image/build/` 里 A 新做出的镜像，通过 `--image-dir` 指定。
