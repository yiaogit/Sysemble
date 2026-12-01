# S13：一份接口定义生成命令行、校验、指南和契约（验证）

这是验证项 S13 的独立 cargo 项目，不是产品代码。两个可执行文件实现同一组
方法，分别用两种做法：

- `s13-a`：**数据为源**。`api/v1.json` 是唯一来源，运行时动态生成 clap 子命令、
  校验、Markdown 指南和契约清单。
- `s13-b`：**代码为源**。Rust 类型（`serde` + `clap` derive + `schemars`）是来源，
  `s13-b export` 导出对外的 JSON 接口定义。

完整比较见
[`docs/experiments/2026-12-01-s13-api-definition.md`](../../../../docs/experiments/2026-12-01-s13-api-definition.md)。

## 构建与运行

```bash
# 仓库根目录之外的工具链（本机在 ../.tools）；有 cargo 在 PATH 上就不需要这些变量。
export CARGO_HOME="$PWD/.cargo-home"           # 只为本 spike 下载依赖
export RUSTUP_HOME=/path/to/.tools/rustup
export PATH=/path/to/.tools/cargo/bin:$PATH

cargo build --bins
bash run.sh                                     # 把所有实际输出写到 out/
```

`Cargo.toml` 里有空的 `[workspace]`，所以不会被仓库根的工作区收进去；`target/`
和 `.cargo-home/` 都留在本目录。

## 常用命令

```bash
./target/debug/s13-a env up --help
./target/debug/s13-a env up dev
./target/debug/s13-a env exec --env dev -- make test
./target/debug/s13-a validate samples/bad-range.json
./target/debug/s13-a guide > out/guide-a.md
./target/debug/s13-a contract > out/contract-a.json
./target/debug/s13-a check-result env.up out/result-env-up.json

./target/debug/s13-b env up --help
./target/debug/s13-b export > out/b-api.json
./target/debug/s13-b guide
./target/debug/s13-b contract
./target/debug/s13-b simulate samples/valid-env-up.json

# 做法甲直接消费做法乙导出的定义（互操作）
S13_API=out/b-api.json ./target/debug/s13-a validate samples/bad-range.json
```

`S13_API` 只给做法甲用：指向另一份同形状的 JSON，替代 `include_str!` 的
`api/v1.json`。

## 目录

| 路径 | 内容 |
|---|---|
| `api/v1.json` | 做法甲的接口定义（方法、参数/结果 schema、错误码、流式/耗时标记、CLI 提示、契约例子） |
| `src/bin/a.rs` | 做法甲：动态 clap、校验、指南、契约、演示处理函数（`simulate`） |
| `src/bin/b.rs` | 做法乙：类型、clap derive、schemars、导出、校验、指南、契约、类型化处理函数 |
| `samples/` | 一条合法请求和六条非法请求（缺必填、类型、范围、正则、未知字段、env_vars 键） |
| `out/` | `run.sh` 生成的实际输出；`v1-plus.json` 和 `b-with-env-down.*` 是加第四个方法的实验产物 |
| `run.sh` | 重新生成 `out/` |

## 已知限制

- 没有套接字、没有虚拟机；`simulate` 只是打印假结果。
- 契约清单是 JSON manifest + 自检，不是生成出来的 Rust `#[test]` 函数。
- 流式只描述单条事件的形状，没有描述“零到多条事件 + 一条结果”的序列。
- `s13-b` 导出的 JSON 不包含 clap 的 `x-cli` 提示；拿它去喂 `s13-a` 的
  CLI 生成器，`name` 会从位置参数变成 `--name`。这是报告里“建议”一节要
  处理的点。
