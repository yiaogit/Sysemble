# Sysemble 本机接口使用指南 v1

生成器 0.1.0 · 来源：api/v1.json（做法甲）

Sysemble 本机接口（S13 验证子集）

0005 §4.2 报文里的方法子集。只有 env.up、env.exec、job.wait 三个方法，用来验证“一份接口定义生成多处”。

## 通用约定

每个请求是一条 JSON，形状如下：

```json
{"v":1,"id":"c1","method":"env.up","params":{},"client":{"cli":"0.1.0","session":"default","agent":"claude-code","cwd":"/Users/x/proj"}}
```

- `id` 由调用方生成，流式事件和最终结果都带同一个 `id`。
- 成功只有一条 `result`；失败只有一条 `error`；流式方法在两者之间另有零到多条事件。
- 错误码是稳定契约，文字可以改。

## `env.exec`

在工位里执行命令，流式返回 stdout/stderr。

命令行上 -- 之后的所有参数原样进入 argv。stdout/stderr 是零到多条流式事件，最后恰好一条结果。

- 流式：是；耗时：是

### 用法

```text
env exec --env <ENV> [--env-vars <KEY=VALUE>]... [--timeout-s <SECONDS>] -- <ARG>...
```

### 参数

| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `argv` | 是 | `array` | 至少 1 项 | 要执行的命令和参数；命令行上写在 -- 之后 |
| `env` | 是 | `string` | — | 工位名 |
| `env_vars` | 否 | `object` | 键匹配 `^[A-Za-z_][A-Za-z0-9_]*$`；值为字符串 | 可选：额外环境变量；键必须是合法 shell 标识符 |
| `timeout_s` | 否 | `integer` | ≥ 1 | 可选：超时秒数 |

### 结果

| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `duration_ms` | 是 | `integer` | ≥ 0 | 执行耗时，毫秒 |
| `exit_code` | 是 | `integer` | 0–255 | 远端命令退出码 |

流式事件（零到多条，发生在结果之前）：

| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `data` | 是 | `string` | — | 这一段的文本 |
| `event` | 是 | `string` | 取值为 "stdout"、"stderr" | 事件类型 |

### 错误码

| 错误码 | 说明 |
|---|---|
| `SYSEMBLE_INVALID_ARGUMENT` | 参数不对（退出码 64） |
| `SYSEMBLE_NOT_FOUND` | 工位、被测机、任务或检查点不存在（退出码 68） |
| `SYSEMBLE_GUEST_UNREACHABLE` | 虚拟机没响应（可重试，退出码 72） |
| `SYSEMBLE_TIMEOUT` | 等待超时（可重试，退出码 70） |

## `env.up`

创建并启动一个工位。

幂等：同名工位已存在时直接返回它当前的状态，不重复创建。repo 给出时挂载到工位的 /workspace。

- 流式：否；耗时：否

### 用法

```text
env up <NAME> [--cpus <N>] [--memory-mb <MB>] [--repo <PATH>]
```

### 参数

| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `cpus` | 否 | `integer` | 1–8；默认 4 | vCPU 数 |
| `memory_mb` | 否 | `integer` | 2048–16384；默认 4096 | 内存，单位 MiB |
| `name` | 是 | `string` | 匹配 `^[a-z][a-z0-9-]{0,31}$` | 工位名：小写字母开头，只含小写字母、数字和连字符，最长 32 个字符 |
| `repo` | 否 | `string` | — | 可选：挂载进工位的仓库路径（宿主路径） |

### 结果

| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `ip` | 是 | `string` | — | 虚拟机地址 |
| `name` | 是 | `string` | — | 工位名 |
| `ssh_command` | 是 | `string` | — | 可直接执行的 ssh 命令 |
| `state` | 是 | `string` | 取值为 "running"、"stopped" | 工位状态 |

### 错误码

| 错误码 | 说明 |
|---|---|
| `SYSEMBLE_INVALID_ARGUMENT` | 参数不对（退出码 64） |
| `SYSEMBLE_BUDGET_EXCEEDED` | 超过数量或内存预算（退出码 69） |

## `job.wait`

等待一个后台任务结束，最多等 timeout_s 秒。

任务已结束时立即返回；仍在运行时最多等到超时，超时返回 SYSEMBLE_TIMEOUT（可重试）。

- 流式：否；耗时：是

### 用法

```text
job wait <JOB> [--timeout-s <SECONDS>]
```

### 参数

| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `job` | 是 | `string` | — | 任务号 |
| `timeout_s` | 否 | `integer` | ≥ 1；默认 60 | 可选：最多等多少秒 |

### 结果

| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `exit_code` | 否 | `integer` | ≥ 0 | 任务结束时才有 |
| `job` | 是 | `string` | — | 任务号 |
| `state` | 是 | `string` | 取值为 "running"、"exited"、"failed" | 任务状态 |

### 错误码

| 错误码 | 说明 |
|---|---|
| `SYSEMBLE_NOT_FOUND` | 工位、被测机、任务或检查点不存在（退出码 68） |
| `SYSEMBLE_TIMEOUT` | 等待超时（可重试，退出码 70） |

<!-- END OF SYSEMBLE GUIDE -->
