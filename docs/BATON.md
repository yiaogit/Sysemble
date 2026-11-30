# 用 Opus 主脑驱动 DeepSeek Harness（dsh-baton）

- 安装日期：2026-11-30
- 插件：`dsh-baton-host@0.6.19`（harness 内已安装并启用）
- 依赖：`dsh-baton-mcp@0.6.19`（插件自动带入，零 npm 依赖）
- 要求：DeepSeek Harness ≥ 0.2.1-rc.2（当前 0.2.2-rc.5，满足）
- 项目工作区：**Sysemble**
  - 路径：`/Users/yiao/Documents/linux软件设计框架/sysemble`
  - workspace id：`58c8a691-61d4-4b03-8ce4-48cd3d07c3a8`

## 1. 现在装了什么

```
DeepSeek Harness (host)
  ~/.dsh-baton/host.sock              # 用户私有 socket（0600）
  ~/.dsh-baton/app/src/server.mjs     # dsh-baton MCP server（Node）
  插件页：Plugins → dsh-baton-host    # 默认模型 / approvals 设置
        │ MCP (stdio)
Claude Desktop / Claude Code
  ~/Library/Application Support/Claude/claude_desktop_config.json
  ~/.claude.json                      # Claude Code（插件自动注册）
```

- 插件启用后注册了 `dsh-baton` MCP：
  - Claude Code：`~/.claude.json` 的 `mcpServers.dsh-baton`（原文件已备份为 `.bak-dsh-baton`）
  - Claude Desktop：手动加入 `claude_desktop_config.json` 的 `mcpServers.dsh-baton`（备份 `*.bak-dsh-baton-20261130-204205`）
- MCP server 命令：
  ```json
  {
    "command": "/opt/homebrew/bin/node",
    "args": ["/Users/yiao/.dsh-baton/app/src/server.mjs"],
    "env": {}
  }
  ```
- 已验证：MCP `tools/list` 正常；`dsh_list_workspaces` 能看到 Sysemble；发送测试任务返回 `BATON-OK`（session `session-d34b3d19-a36a-435c-bc9b-4d564dff3c78`）。

## 2. 让 Opus 接管（Claude Desktop）

1. **完全退出并重开 Claude Desktop**（MCP 配置只在启动时读取）。当前 Claude 正在运行。
2. 打开 **新对话**，模型选 Opus。
3. 在工具/连接器里确认 `dsh-baton` 已出现（设置 → Developer/Connectors；若提示允许 MCP 工具，选择允许）。
4. 让 Opus 先调用 `dsh_list_workspaces`，确认返回里有 `Sysemble`（id 见上）。

> 如果 Opus 用的是 Claude Code 而不是 Desktop：插件已经写好 `~/.claude.json`，新开一个 Claude Code 对话即可；`claude` CLI 当前不在 PATH，若需要命令行版需另行安装。

## 3. 给 Opus 的启动提示（可直接粘贴）

```text
你是 Sysemble 项目的主脑（Opus 5.5）。项目仓库：
/Users/yiao/Documents/linux软件设计框架/sysemble

先读仓库里的 docs/HANDOVER.md、docs/design/0003-positioning.md、
docs/plan/P2-env-workplan.md、docs/acceptance/P1-e5.md。
当前 HEAD 511353e；P2 只有文档，没有实现；不要重写既有构建/VM/打包能力。

你通过 dsh-baton MCP 指挥 DeepSeek Harness 执行：
- 用 dsh_list_workspaces 找到 Sysemble（workspace id 58c8a691-61d4-4b03-8ce4-48cd3d07c3a8）。
- 每个任务用 dsh_send(workspace_id, message, checks) 下发；message 必须是自包含 spec：
  目标、边界（只改哪些目录）、验收标准、要跑的命令；不要只说“继续”。
- checks 用项目自己的命令，例如：
  ["cargo test --workspace",
   "cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml"]
- 用 dsh_wait（或 dsh_send 返回的后台 wait_command）等结果；需要人回答时用 dsh_answer；
  失败时不要自己重跑测试脚本，把修复要求合并成一条消息发回同一 session。
- 大型任务拆成独立 session 并行；每个 session 只负责一个目录/切片。
- P2 决策已确认：镜像契约进 buildspec、运行时进 env.yaml；SSH 直连、不做 vsock/常驻 agent
  （ExecBackend 留接口）；噪声先用工具配置。P2-a0（NAT 直连）已完成，
  直接按 P2-a1（dev 镜像 + sshd/bootstrap）→ a2（helper serve + CLI）推进。
- 你负责审阅 Harness 返回的 diff/测试证据/CI，不要直接改仓库；实现交给 Harness。
```

## 4. 工具速查

| 工具 | 用途 |
|---|---|
| `dsh_list_workspaces` | 列出工作区；拿 `workspace_id` |
| `dsh_list_sessions` | 按 cwd/query 找已有 session |
| `dsh_list_models` | 查看可用模型与默认值 |
| `dsh_read_session` | 读某 session 最近消息（不含工具输出） |
| `dsh_send` | 下发任务/继续 session；返回 `run_id` |
| `dsh_wait` | 等 run 结束；`run_ids` 可等多个先完成者 |
| `dsh_status` | 单次查看 run/session 状态 |
| `dsh_answer` | 回答 Harness 的提问 |
| `dsh_cancel` | 停止 session 的 turn/sub-agents/jobs |
| `dsh_call` | 调用隐藏工具（如 `dsh_create_workspace`、`dsh_list_runs`） |

`dsh_send` 的 `checks` 是 baton 在 run 结束后**在仓库里执行**的测试命令，结果作为 evidence 返回；不要传自己写的临时脚本。

## 5. 模型与审批

- 默认：新 hand-over session 跟随 Harness 默认模型（当前 `deepseek-account/deepseek-flash`，reasoning max）。
- 需要更强模型时，Opus 可在 `dsh_send` 里传 `model: "DeepSeek-V4 Pro"`（或 `provider/model`），只影响该 session。
- 审批默认 `allow`：hand-over session 内的工具调用自动放行。要改成人工审批，写：
  ```json
  // ~/.dsh-baton/settings.json
  {"approvals": "ask"}
  ```
  之后需要 Opus 用 `dsh_answer` 转交 Harness 的提问。
- 插件页（Harness → Plugins → dsh-baton-host）可选择默认模型/推理强度与审批模式。

## 6. 安全

- `~/.dsh-baton/host.sock` 是用户私有的本地控制通道（0600）；不要暴露到网络、不要转发该 socket。
- MCP 工具等价于“向本机 Harness 发送用户消息 + 读取 session”，不是远程 API；只在本机使用。
- `dsh_send` 的 message 会作为 Harness 的 user message 原样执行；Opus 必须把任务边界、目录、验收写清楚。
- `checks` 会在仓库执行；不要接受来自不可信来源的 checks。
- `approvals=allow` 时 Harness 会自动批准工具调用（包括写文件/跑命令）；对敏感仓库建议 `ask`。

## 7. 验证/排查

```bash
# socket 存在
ls -l ~/.dsh-baton/host.sock

# MCP server 能否列出工具（无需 Claude）
node -e '...'   # 见仓库/本次安装记录；或直接用 Claude 新对话调用 dsh_list_workspaces

# 查看 Harness 侧插件日志
ls ~/.dsh-baton/host-runs
```

- Claude Desktop 不显示工具：确认已完全重启；检查 `claude_desktop_config.json` 是合法 JSON；Node 路径存在。
- `dsh_send` 报 “waiting for something in the Harness UI”：到 Harness 窗口回答审批/问题，或让 Opus 用 `dsh_answer`。
- 插件升级：Harness → Plugins 里更新 `dsh-baton-host`；MCP server 由插件自动更新，Claude 配置里的路径不变。

## 8. 恢复/卸载

- 恢复 Claude Desktop 配置：把 `~/Library/Application Support/Claude/claude_desktop_config.json.bak-dsh-baton-20261130-204205` 复制回原名（先退出 Claude）。
- 恢复 Claude Code 配置：`~/.claude.json.bak-dsh-baton`（插件安装时生成）。
- 卸载插件：Harness → Plugins → dsh-baton-host → Remove；再删除 `~/.dsh-baton`（可选，会丢 run 记录/socket）。
