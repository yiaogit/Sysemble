# 验证项 S13：一份接口定义能不能顺手地生成命令行、校验和使用指南

- 日期：2026-12-01
- 状态：**已完成**
- 关联：`docs/design/0005-architecture-design.md` §4.2、§4.3、§13；`docs/plan/M-task-plan.md` 的 S13
- 结论：**做法乙（Rust 类型为源）更适合 Sysemble**；把导出的 JSON 提交进仓库，用 CI 保证它和代码一致。理由、反例和坑见 §9。

## 0. 一句话

三种方法、五项能力（帮助、请求生成、校验、指南、契约）在两种做法下都真的跑通了。做法甲把“一份 JSON”这件事做得最彻底：加第四个方法只改一个 JSON 对象，命令行/校验/指南/契约自动跟上；代价是处理函数拿到 `serde_json::Value`，且 JSON 里的拼写错误没有编译期检查。做法乙写起来更像 Rust：`clap` derive、`schemars`、有类型的处理函数都很顺；代价是方法元数据、命令行分支、注册表和导出文件是四个地方，漏一个可能**悄悄不一致**。对本项目——单个 Rust 程序、接口方法多、处理函数复杂——乙的额外类型代码会在处理函数里赚回来，所以建议乙。

## 1. 实验设置

独立 cargo 项目在 [`engine/vm/spikes/s13-api-def/`](../../engine/vm/spikes/s13-api-def/README.md)：
自己的 `Cargo.toml` 带空的 `[workspace]`，`target/`、`.cargo-home/` 都在本目录；仓库根没有跑过 `cargo`。
为了不碰仓库的 `spec/`，本实验把定义放在 spike 的 `api/v1.json`；正式位置按 0005 §4.3 应是
`spec/api/v1.json`。

| 文件 | 作用 |
|---|---|
| [`api/v1.json`](../../engine/vm/spikes/s13-api-def/api/v1.json) | 做法甲的接口定义：3 个方法、参数/结果 JSON Schema、错误码、流式/耗时标记、CLI 提示、契约例子 |
| [`src/bin/a.rs`](../../engine/vm/spikes/s13-api-def/src/bin/a.rs) | 做法甲：运行时动态建 clap 命令、校验、指南、契约、`simulate` |
| [`src/bin/b.rs`](../../engine/vm/spikes/s13-api-def/src/bin/b.rs) | 做法乙：serde 类型 + clap derive + schemars，导出 JSON，生成同样的四样 |
| [`samples/`](../../engine/vm/spikes/s13-api-def/samples) | 一条合法请求、六条非法请求 |
| [`out/`](../../engine/vm/spikes/s13-api-def/out) | 下面所有实际输出；除 `b-with-env-down.*`（手工加方法的快照）外由 [`run.sh`](../../engine/vm/spikes/s13-api-def/run.sh) 重新生成 |

甲用 `include_str!("../../api/v1.json")` 把定义嵌进二进制；为了做互操作实验，另有一个
`S13_API=<file>` 环境变量可以指向外部 JSON，正常路径不依赖它。

复现：

```bash
cd engine/vm/spikes/s13-api-def
cargo build --bins
./run.sh
```

本机的 Rust 在仓库外的 `.tools` 下，所以构建时把 `CARGO_HOME` 指到项目内的
`.cargo-home`、把 `.tools/cargo/bin` 放进 `PATH`；项目本身不依赖这个路径。冷构建
（92 个唯一依赖包，dev profile）实测 **9.8 秒**，两个 debug 可执行文件 24 MiB / 25 MiB。

## 2. a–e 五项都跑通了

### a. `--help`

做法甲 `s13-a env up --help`（[完整输出](../../engine/vm/spikes/s13-api-def/out/a-help-env-up.txt)）：

```text
Usage: s13-a env up [OPTIONS] <NAME>

Arguments:
  <NAME>
          工位名：小写字母开头，只含小写字母、数字和连字符，最长 32 个字符（匹配 `^[a-z][a-z0-9-]{0,31}$`）

Options:
      --cpus <N>
          vCPU 数（1–8；默认 4）

          [default: 4]
```

做法乙 `s13-b env up --help`（[完整输出](../../engine/vm/spikes/s13-api-def/out/b-help-env-up.txt)）：

```text
Usage: s13-b env up [OPTIONS] <NAME>

Options:
  -h, --help  Print help

参数:
      --cpus <N>        vCPU 数 [default: 4]
      --memory-mb <MB>  内存，单位 MiB [default: 4096]
      --repo <PATH>     可选：挂载进工位的仓库路径（宿主路径）
  <NAME>                工位名：小写字母开头，只含小写字母、数字和连字符，最长 32 个字符
```

两边的 `env exec --help`、`job wait --help` 也都生成了；`--` 之后的 `argv`
在两边都显示为 `<ARG>...`（见 [`out/a-help-env-exec.txt`](../../engine/vm/spikes/s13-api-def/out/a-help-env-exec.txt)、
[`out/b-help-env-exec.txt`](../../engine/vm/spikes/s13-api-def/out/b-help-env-exec.txt)）。

### b. 命令行参数 → 请求 JSON

`./target/debug/s13-a env exec --env dev --env-vars FOO=bar -- make test`
（[完整输出](../../engine/vm/spikes/s13-api-def/out/a-request-env-exec.json)）：

```json
{
  "v": 1,
  "id": "c1",
  "method": "env.exec",
  "params": {
    "argv": ["make", "test"],
    "env": "dev",
    "env_vars": { "FOO": "bar" }
  },
  "client": {
    "cli": "0.1.0",
    "session": "default",
    "agent": "s13-spike",
    "cwd": "/Users/yiao/Documents/linux软件设计框架/sysemble/engine/vm/spikes/s13-api-def"
  }
}
```

（实际输出是 pretty JSON；这里为了篇幅把 `params` 压成两行。）做法乙输出同样的
信封，见 [`out/b-request-env-exec.json`](../../engine/vm/spikes/s13-api-def/out/b-request-env-exec.json)。
cpus/memory_mb 的默认值在生成请求时显式填入；`env.exec` 的 `timeout_s` 没有默认值，省略。

### c. 校验请求

两边对同七个样本给出**逐字相同**的错误（因为做法乙也是用 `schemars` 导出的 schema 交给
`jsonschema` 校验；做法甲直接用手写 schema）。实测：

| 样本 | 结果 |
|---|---|
| `valid-env-up.json` | `OK method=env.up` |
| 缺 `name` | `/params: "name" is a required property` |
| `cpus: "four"` | `/params/cpus: "four" is not of type "integer"` |
| `cpus: 99` | `/params/cpus: 99 is greater than the maximum of 8` |
| `name: "Dev"` | `/params/name: "Dev" does not match "^[a-z][a-z0-9-]{0,31}$"` |
| 多出 `colour` | `/params: Additional properties are not allowed ('colour' was unexpected)` |
| `env_vars: {"1BAD":"x"}` | `/params/env_vars: "1BAD" does not match "^[A-Za-z_][A-Za-z0-9_]*$"` |

完整输出在 [`out/a-validate-*.txt`](../../engine/vm/spikes/s13-api-def/out) 和
[`out/b-validate-*.txt`](../../engine/vm/spikes/s13-api-def/out)。缺必填项的错误路径是
`/params` 而不是 `/params/name`，但消息里点了字段名；如果要更精确，可以在
`instance_path` 为空且错误类型是 `required` 时把缺失字段拼进路径。

结果校验也做了：`check-result env.up` 接受合法结果，拒绝缺 `state/ip/ssh_command`
的结果，见 [`out/a-check-result.txt`](../../engine/vm/spikes/s13-api-def/out/a-check-result.txt)。

### d. Markdown 使用指南

两边的首行都是 `# Sysemble 本机接口使用指南 v1`，末行都是固定标记
`<!-- END OF SYSEMBLE GUIDE -->`；每个方法一节，含用法、参数表、结果表、错误码。
完整文件：[`out/guide-a.md`](../../engine/vm/spikes/s13-api-def/out/guide-a.md)、
[`out/guide-b.md`](../../engine/vm/spikes/s13-api-def/out/guide-b.md)。

做法甲 `env.up` 的参数表：

```markdown
| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `cpus` | 否 | `integer` | 1–8；默认 4 | vCPU 数 |
| `memory_mb` | 否 | `integer` | 2048–16384；默认 4096 | 内存，单位 MiB |
| `name` | 是 | `string` | 匹配 `^[a-z][a-z0-9-]{0,31}$` | 工位名：小写字母开头，只含小写字母、数字和连字符，最长 32 个字符 |
| `repo` | 否 | `string` | — | 可选：挂载进工位的仓库路径（宿主路径） |
```

做法乙 `env.exec` 的参数表：

```markdown
| 字段 | 必填 | 类型 | 约束 | 说明 |
|---|---|---|---|---|
| `argv` | 是 | `array` | 至少 1 项 | 要执行的命令和参数；命令行上写在 -- 之后 |
| `env` | 是 | `string` | 至少 1 字符 | 工位名 |
| `env_vars` | 否 | `object` | 键匹配 `^[A-Za-z_][A-Za-z0-9_]*$`；值为字符串 | 可选：额外环境变量；键必须是合法 shell 标识符 |
| `timeout_s` | 否 | `integer` | ≥ 1 | 可选：超时秒数 |
```

### e. 契约测试清单

`contract` 输出 JSON manifest，并对每条用例自检：最小合法请求必须通过，非法请求必须被
拒绝，否则命令本身退出 1。三个方法、六条用例（每方法一成功一失败），
`"checked": true`。片段：

```json
{
  "cases": [
    {
      "method": "env.exec",
      "success": { "v": 1, "id": "c1", "method": "env.exec",
                   "params": { "env": "dev", "argv": ["make", "test"] } },
      "failure": { "v": 1, "id": "c1", "method": "env.exec",
                   "params": { "env": "dev", "argv": ["true"], "env_vars": { "1BAD": "x" } } },
      "expected_failure": "env_vars 的键以数字开头",
      "observed_errors": ["/params/env_vars: \"1BAD\" does not match \"^[A-Za-z_][A-Za-z0-9_]*$\""]
    }
  ],
  "checked": true
}
```

完整清单：[`out/contract-a.json`](../../engine/vm/spikes/s13-api-def/out/contract-a.json)、
[`out/contract-b.json`](../../engine/vm/spikes/s13-api-def/out/contract-b.json)。注意这是
**清单**，不是生成出来的 Rust `#[test]` 函数；要变成真正的测试骨架还需要一层 codegen 或
一个读 JSON 的通用测试。

## 3. 代码量

按 `wc -l`，三个方法：

| | 做法甲 | 做法乙 |
|---|---:|---:|
| Rust | 815 | 869 |
| JSON（手写定义） | 181 | 0（导出物不算手写） |
| 合计 | **996** | **869** |
| 一次性框架 | **840**（815 Rust + 25 行顶层 JSON） | **约 606** Rust |
| 每加一个方法 | **57 / 59 / 40 行 JSON**（平均 52） | **77 / 123 / 63 行 Rust**（平均 88） |

计数口径：

- 甲的方法行数是 `api/v1.json` 里连续的行区间：`env.up` 24–80、`env.exec` 81–139、
  `job.wait` 140–179。每个方法块包含摘要、描述、错误码、参数/结果 schema、`x-cli`、
  `x-contract`。
- 乙的方法行数包含：参数/结果类型、`MethodSpec` 注册表条目、`EnvCmd`/`JobCmd` 变体、
  `main` 里的 `emit()` 调用、演示处理函数。它**不含**真正的业务处理逻辑（两边都不含）。
- 甲的方法行数也**不含**处理函数；甲的 `simulate` 是 `Value` 索引，约 10 行/方法；
  如果给甲补手写类型化处理函数，每方法还要加约 40 行。

所以“甲一定更省代码”不成立，至少在 3 个方法时乙更短；甲省的是**一次性框架**之外
的边际成本。按当前斜率粗算：

| 方法数 | 甲（840 + 52n） | 乙（606 + 88n） |
|---:|---:|---:|
| 3 | 996 | 869 |
| 7 | 1,204 | 1,222 |
| 20 | 1,880 | 2,366 |

交叉点约 6.5 个方法。方法数上去以后甲的纯行数更少；但甲的每个方法块是没有类型检查的
JSON，且处理函数仍然是 `Value`。如果要求类型化处理函数，甲每方法要补约 40 行类型，
斜率变成约 92，乙反而在所有方法数上都更短。**行数不是选甲的理由；选甲的理由是“一份
数据驱动所有消费者”和运行时扩展。**

## 4. 加第四个方法

### 做法甲：只加一个 JSON 对象

在 `api/v1.json` 的 `methods` 下加 `env.down`（约 58 行），不改 Rust。用
`S13_API=out/v1-plus.json` 指向加过方法的定义，实测：

```text
$ S13_API=out/v1-plus.json ./target/debug/s13-a env down --help
停止并删除一个工位。
Usage: s13-a env down <NAME>
...
$ S13_API=out/v1-plus.json ./target/debug/s13-a guide | grep -c '^## `'
4
$ S13_API=out/v1-plus.json ./target/debug/s13-a contract
... cases: env.down, env.exec, env.up, job.wait ...
```

证据：[`out/a-plus-help-env-down.txt`](../../engine/vm/spikes/s13-api-def/out/a-plus-help-env-down.txt)、
[`out/a-plus-contract.json`](../../engine/vm/spikes/s13-api-def/out/a-plus-contract.json)、
[`out/v1-plus.json`](../../engine/vm/spikes/s13-api-def/out/v1-plus.json)。

漏改/写错时：

- 忘 `x-contract`：启动就 panic，错误信息是 `missing field 'x-contract'`（[实际输出](../../engine/vm/spikes/s13-api-def/out/a-missing-contract.txt)）。
- JSON Schema 关键字拼错：**静默通过**。把 `minimum` 写成 `minimun`，`cpus: 0` 仍然
  `OK`（[实际输出](../../engine/vm/spikes/s13-api-def/out/a-typo-keyword-validate.txt)）。
  `jsonschema` 不会把未知关键字当错误；需要额外的元 schema/白名单检查。
- 忘 `x-cli`：不会报错，但位置参数会变成 `--name`，帮助和用法悄悄变样。
- 没有编译期检查；所有错误都在运行时暴露。

### 做法乙：改四类地方

加 `env.down` 需要改：

1. 参数/结果类型（`EnvDownParams`、`EnvDownResult`、`EnvDownState`）；
2. `EnvCmd` 加 `Down(EnvDownParams)`（如果新开一组，如 `target.*`，还要加 `Cmd` 变体），
   并在 `Cmd::Env` 的 match 里加 `emit` 调用；
3. `METHODS` 注册表加一条 `MethodSpec`；
4. 处理函数 `handle_env_down`，以及 `Simulate` 的分发 arm。

实测新增 **64 行**（含注释和空行；这是抽 `emit()` 之前的快照，diff 见
[`out/b-with-env-down.diff`](../../engine/vm/spikes/s13-api-def/out/b-with-env-down.diff)），
编译通过，`env down --help`、`export`、`guide`、`contract` 都有第四个方法。

漏改时：

- **忘注册表**：编译通过。`env down` 命令行还能生成请求，但 `export` 没有它、
  `guide` 没有它、`validate` 说未知方法。实测：

  ```text
  --- export has down?
  False
  --- guide has down?
  0
  --- CLI still accepts down?
  { "method": "env.down", ... }
  --- validate down request:
  INVALID 1 处：
    /method: 未知方法 "env.down"；已定义：env.up, env.exec, job.wait
  ```

  这是最坏的情况：**悄悄不一致**，不是编译错误，也不是测试失败。
- **忘 dispatch arm**：编译错误 `E0004: non-exhaustive patterns: EnvCmd::Down(_) not covered`。
  这个是好的失败。
- **忘 clap 变体**：也能编译；注册表/导出里有方法，但命令行没有入口，属于另一种悄悄不一致。
- **忘处理函数**：如果 `Simulate` 的 match 引用了它，编译错误；否则运行时才暴露。

### 两边互相喂

做法乙 `export` 出的 JSON 可以直接喂给做法甲的校验器：

```bash
$ S13_API=out/b-api.json ./target/debug/s13-a validate samples/bad-range.json
INVALID 1 处：
  /params/cpus: 99 is greater than the maximum of 8
exit=1
$ S13_API=out/b-api.json ./target/debug/s13-a validate samples/valid-env-up.json
OK method=env.up
exit=0
```

这证明“类型为源、导出 JSON、另一个消费者读 JSON”的折中是可行的。但乙的导出**不含**
clap 的 `x-cli` 提示，所以拿它去生成甲的 CLI 时，`name` 从位置参数变成了 `--name`：

```text
$ S13_API=out/b-api.json ./target/debug/s13-a env up --help
Usage: s13-a env up [OPTIONS] --name <NAME>
```

（[输出](../../engine/vm/spikes/s13-api-def/out/a-help-from-b-export.txt)。）如果 JSON 还要
驱动命令行，CLI 提示必须显式导出，不能只存在 Rust 属性里。

## 5. `--` 可变参数、嵌套对象、流式结果

### `--` 之后的可变参数

两边都顺手：

```rust
// 甲：builder，从 JSON 的 x-cli.trailing 得知 argv 是 trailing
Arg::new("argv").last(true).num_args(1..).required(true).allow_hyphen_values(true)

// 乙：derive
#[arg(last = true, required = true, num_args = 1.., allow_hyphen_values = true)]
argv: Vec<String>,
```

实测 `env exec --env dev -- sh -c 'echo hi'` 生成 `argv: ["sh", "-c", "echo hi"]`，
`--` 后面的 `-c` 不会被 clap 当成自己的选项。注意 `--` 本身是 clap 的语法，不是 JSON
Schema 能表达的；甲的 `x-cli.trailing` 是必要的扩展，乙靠属性表达。两边都要求 `argv`
至少一项，空 argv 无法表达——对本接口是对的。

### 嵌套对象

样本里只有 `env_vars` 这个“键值都是字符串的 map”，不是深层嵌套对象，但已经能看出差别：

- 甲：JSON Schema 原生支持 `type: object`、`propertyNames.pattern`、
  `additionalProperties: {type: string}`；动态 clap 生成器把 `--env-vars KEY=VALUE`
  收集成对象，约 20 行通用代码。换成深层固定字段对象，生成器不会自动知道怎么映射成
  命令行参数，需要加 `x-cli` 规则或让用户传 JSON。
- 乙：这是最别扭的一处。clap 没有“重复 `KEY=VALUE` 直接收成 `BTreeMap`”的 derive；
  实际用了 `Vec<(String, String)>` + 自定义 `serialize_with` / `deserialize_with` +
  自定义 `schemars(schema_with)`，约 40 行胶水，而且处理函数看到的是
  `Vec<(String, String)>` 而不是 map。深层嵌套对象只会更麻烦：要么给 clap 写单独的
  CLI 结构体再转换，要么让命令行收一个 JSON 字符串。

结论：**浅层 map 两边都能做，乙要多写胶水；深层嵌套对象两边都需要额外的 CLI 映射，
没有哪边是“自动”的。** 本实验没有测深层嵌套。

### 流式结果

流式本身不麻烦，因为 clap 不参与：甲在 JSON 里加 `streaming: true` 和一个 `stream`
schema；乙加 `StreamEvent` 类型和 `MethodSpec.stream`。两边的指南都会多出一张“流式事件”
表：

```markdown
| `event` | 是 | `string` | 取值为 "stdout"、"stderr" | 事件类型 |
```

真正的限制是：**JSON Schema 只描述单条事件，不描述“零到多条事件、最后一条结果”的序列。**
两边的契约清单也只校验请求和结果，没有校验事件顺序。要做到这一点，需要在协议层写状态机
测试，不能只靠接口定义。

## 6. 帮助和指南的可读性

- **甲更详细**：帮助里的 `--cpus` 带 `1–8`、`--env-vars` 带键的正则，都是从 schema
  自动拼出来的。乙的帮助更短，`--cpus` 只有 `[default: 4]`，没有范围；`--env-vars`
  没有键的正则。这是 derive 的天然缺口：clap 的属性不描述 JSON Schema 约束，除非你
  再手写一遍 help 文本，而那会和 schema 漂移。
- **乙更紧凑**：乙的 `-h` 一屏能看完，甲的 `--help` 因为把长描述放在 `long_about` 里，
  比较长。两者都可读；给 agent 读时，甲的约束信息更有用。
- **中英混排**：两边都保留了 clap 内置的 `Usage:`、`Options:`、`Print help`，中文只出现在
  我们自己写的 about/help 里。要全中文，需要 clap 的 help template 或本地化层，本实验
  没做。
- **指南**：两边都生成了同样的结构，第一行版本、最后一行固定标记；甲的来源是
  `api/v1.json`，乙的来源是 Rust 类型。乙的 enum 最初在指南里显示成 `any`，因为
  `schemars` 把 enum 放进了 `$defs`，而指南表格只读了一层 `properties`；改成
  `SchemaSettings::inline_subschemas = true` 后才变成 `string` + 取值。这个坑很具体：
  **从 schema 生成文档时，要么内联，要么解析 `$ref`。**
- **顺序**：甲用 `BTreeMap` 存方法，指南按字母序（`env.exec` 在 `env.up` 前）；乙按
  `METHODS` 数组顺序。如果指南的阅读顺序重要，甲需要 `preserve_order` 或改成数组。

## 7. 运行时处理函数拿到什么

做法甲（[`simulate`](../../engine/vm/spikes/s13-api-def/src/bin/a.rs)）：

```rust
fn simulate(req: &Value) -> Value {
    let p = &req["params"];
    match req["method"].as_str().unwrap_or("") {
        "env.up" => json!({
            "name": p["name"].as_str().unwrap_or("?"),
            "state": "running",
            ...
        }),
        ...
    }
}
```

做法乙（[`handle_*`](../../engine/vm/spikes/s13-api-def/src/bin/b.rs)）：

```rust
fn handle_env_up(p: EnvUpParams) -> EnvUpResult {
    EnvUpResult {
        name: p.name,
        state: EnvState::Running,
        ip: "192.0.2.10".into(),
        ssh_command: "ssh dev@192.0.2.10".into(),
    }
}
// 分发时：
let p: EnvUpParams = serde_json::from_value(params).expect("已通过 schema 校验");
```

对写处理函数的人：

- 甲：校验通过只保证“形状对”，字段访问仍是 `Value`，`p["cpus"].as_u64()` 这类代码没有
  IDE 补全，改名/加字段不会编译报错。要类型化，必须额外写一套 Rust struct 或上 codegen；
  这套 struct 和 JSON 是两份定义，又回到一致性问题。
- 乙：处理函数直接拿到 `EnvUpParams`，字段、默认值、枚举都是类型；编译器能抓改名和漏字段。
  代价是分发处仍有 `serde_json::from_value`，以及 `env_vars` 这种 CLI 形状泄漏成
  `Vec<(String, String)>` 的瑕疵。后者应该用 newtype 或单独的 CLI 结构体隔离，不要让
  运行时处理函数看到命令行收集器的形状。

## 8. 依赖

直接依赖（两边合计；甲不需要 `schemars`）：

| crate | 版本 | 作用 | .crate 大小 | crates.io 总下载 | 最近更新 | 维护状态 |
|---|---:|---|---:|---:|---|---|
| `clap` | 4.6.10 | 命令行（乙 derive，甲 builder） | 63K + 167K builder | 1.40B | 2026-11-24 | 活跃，事实标准 |
| `serde` | 1.0.229 | 类型序列化 | 82K | 1.82B | 2026-07-18 | 活跃，事实标准 |
| `serde_json` | 1.0.154 | JSON 值/解析 | 154K | 1.72B | 2026-10-11 | 活跃，事实标准 |
| `schemars` | 1.2.3 | 从类型生成 JSON Schema（仅乙） | 92K | 712M | 2026-10-12 | 活跃；1.x 比 0.8 新，属性语法有变化 |
| `jsonschema` | 0.64.0 | 按 JSON Schema 校验（两边） | 918K | 135M | 2026-12-01 | 活跃但是 0.x，API 可能变 |

- `cargo tree` 有 148 行（含重复），**92 个唯一包**（含本包）；冷构建 9.8 秒。
- `jsonschema 0.64` 的 **默认 features 会拉 `reqwest` + `rustls` + `aws-lc-rs`**，
  `cargo tree` 的输出会从 148 行涨到 379 行，还会编译 C 库。本实验用
  `default-features = false`；这一步是必须的，否则一个本地校验器会带进整套 HTTP/TLS。
- 两边共享 `clap/serde/serde_json/jsonschema`；乙多一个 `schemars`。`schemars` 本身不大，
  但它依赖 `syn`/`serde_derive_internals`，和 clap derive 共享一部分，边际成本可接受。
- 维护风险主要在 `jsonschema`：0.x、更新频繁（0.64 是实验当天发布的），且默认功能过重。
  建议锁精确版本、提交 `Cargo.lock`，并在升级时跑契约清单和样本。`clap`/`serde` 很稳；
  `schemars` 1.x 还比较新，注意属性语法和 `$ref` 行为。

## 9. 建议

**选做法乙（Rust 类型为源），但把导出的 JSON 作为受检的契约文件提交进仓库，并在 CI 里
检查两者一致。** 具体：

1. 每个方法写一个 Rust 模块：参数/结果类型（`serde` + `clap` derive + `schemars`），
   加一个 `MethodSpec`（摘要、错误码、是否流式/耗时、契约例子）。处理函数直接收这些类型。
2. `cargo run --bin s13-b -- export > spec/api/v1.json` 作为构建/发布步骤；把
   `spec/api/v1.json` 提交进仓库。CI 重新生成后 `git diff --exit-code`，不一致就失败。
3. 运行时校验、`skill` 指南、契约清单都读这份 JSON，而不是各自从 Rust 注册表再拼一遍；
   这样“提交的契约”就是实际被测试和执行的契约。
4. CLI 用 clap derive 从同一组类型生成；如果 JSON 还要驱动别的语言的 CLI，把
   `x-cli`（位置参数、trailing、KEY=VALUE、value name）也导出。否则会出现本实验里
   `name` 从位置参数变成 `--name` 的漂移。
5. 加三类 CI 检查：
   - `export` 的 JSON 与仓库里的 `spec/api/v1.json` 逐字节一致；
   - 遍历 clap 的命令树，每个叶子方法都能在 `METHODS` 里找到，反之亦然
     （这一条能抓住“忘注册表”的悄悄不一致）；
   - 每个方法至少一条 success、一条 failure，`contract` 自检必须过；指南首行版本、
     末行结束标记必须匹配。
6. 如果以后需要**运行时扩展方法**（插件、外部贡献者只改 JSON、不重新编译），再切到
   做法甲 + 代码生成：JSON 仍是唯一来源，用 `typify` 之类的工具生成 Rust 请求/结果
   类型给处理函数。**不要**用纯甲 + `Value` 处理函数作为长期方案——本实验里它很顺手，
   但字段访问没有编译期保护。
7. 四个编辑点是乙的主要摩擦。一个可行的方向是写一个 `api_method!` 声明宏，把类型、
   `MethodSpec`、clap 变体、分发一起展开；本实验没做。宏会让编译错误变难读，所以先用
   “四个点 + CI 互查”是更稳的起点。

为什么不是纯甲：

- 甲的行数优势要在方法数上去以后才出现（约 6.5 个方法交叉），而且前提是处理函数继续
  用 `Value`；一旦补类型化处理函数，斜率就反超乙。
- 甲的动态 clap 是一套自己发明的 JSON→CLI 小语言（`x-cli`），本实验只覆盖了位置参数、
  `--`、KEY=VALUE、默认值；更深的对象/枚举/布尔组合都要扩框架。
- 甲的 JSON 拼写错误是静默的（`minimun` 实测通过），没有编译期检查；乙的类型和属性至少
  能被编译器检查一部分。
- 乙的缺口（注册表/导出不一致）是机械的，CI 能抓；甲的缺口（schema 关键字写错）更隐蔽，
  需要元 schema 和更细的测试才能抓。

为什么不是纯乙：

- 本实验的乙有四个编辑点，漏注册表会悄悄不一致；如果团队不想维护 CI 检查，纯甲更省心。
- `env_vars` 这种 CLI 形状和 wire 形状不一致的地方，乙需要额外胶水；深层嵌套对象会更痛。

## 10. 做不到或没验证的地方

- **没有套接字、没有 App、没有虚拟机**。`simulate` 只打印假结果；没有验证 0005 §4.2 的
  流式帧、`client` 认证、控制权/审批/硬停、`--json` 输出信封和退出码。
- **契约清单不是 Rust 测试代码**。它是 JSON manifest + 自检；要生成 `#[test]` 还需要
  codegen 或一个通用测试读取器。
- **流式序列没有建模**。只校验单条事件和最终结果，没有校验“零到多条事件，然后恰好一条
  结果”的顺序和重复。
- **深层嵌套对象没测**。只测了 `env_vars` 这个字符串 map；固定字段的嵌套对象在两边都
  需要额外的 CLI 映射。
- **甲的动态 clap 只覆盖样本里的形状**：位置参数、`--` 数组、整数、字符串、字符串 map、
  默认值。没测布尔、枚举作为 flag、多组位置参数、复杂 `oneOf`、`$ref`。
- **甲没有对接口定义做元 schema 校验**。JSON 语法对、字段齐就能启动；schema 关键字拼错
  会静默。`jsonschema::validator_for` 只在用到某个方法时编译那个方法的 schema。
- **乙的导出不包含 `x-cli`**。本实验只验证了“甲读乙的 schema 做校验”，没有验证
  “甲读乙的导出重新生成完全一样的 CLI”。
- **没有规模测试**。3 个方法、92 个依赖包、9.8 秒冷构建；没有测几十个方法时 clap 动态
  构建/指南生成的时间和内存，也没有测 `schemars` 大 schema 的编译时间。
- **没有测本地化**。clap 的内置标签仍是英文。
- **只测了 macOS / 本机 Rust 1.100**，没有 Windows、没有不同 `jsonschema`/`schemars` 版本。
- **`skill` 指南只生成了接口部分**。0004 §5.1 的手写使用约定没有并入；§13 要求的
  “首行版本、末行结束标记”在生成器里做了，但没有自动断言；本报告是人工核对的。
- **没有实际运行“运行时处理函数”**除了 `simulate` 的假结果；没有验证错误码到退出码的
  映射。

## 11. 复现清单

```bash
cd engine/vm/spikes/s13-api-def
cargo build --bins
bash run.sh
```

关键输出：

- 帮助：`out/a-help-*.txt`、`out/b-help-*.txt`
- 请求：`out/a-request-*.json`、`out/b-request-*.json`
- 校验：`out/a-validate-*.txt`、`out/b-validate-*.txt`
- 指南：`out/guide-a.md`、`out/guide-b.md`
- 契约：`out/contract-a.json`、`out/contract-b.json`
- 第四方法（甲）：`out/v1-plus.json`、`out/a-plus-help-env-down.txt`、`out/a-plus-contract.json`
- 第四方法（乙）：`out/b-with-env-down.rs`、`out/b-with-env-down.diff`
- 互操作：`out/a-with-b-api-*.txt`、`out/a-help-from-b-export.txt`
- 甲的失败模式：`out/a-typo-keyword-validate.txt`、`out/a-missing-contract.txt`
