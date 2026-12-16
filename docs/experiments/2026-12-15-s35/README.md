# S35 数据目录

2026-12-15 的 S35 验证，记录见 [`../2026-12-15-s35-peer-power-cut.md`](../2026-12-15-s35-peer-power-cut.md)。这里只有文本。

- `rounds.tsv`：20 轮主表（wait_s、wait_actual_ms、r、n、n_minus_r、ok、down_ms、stop_method、restart_up_ms）。
- `round-NN-serial.log`：第 NN 轮断电前的串口日志（这一轮起机起，到 `target down --keep` 为止；有 `SEQ-START` 和最后的 `SEQ-SYNCED <r>`）。
- `round-NN-helper.log`：第 NN 轮（含该轮断电）的辅助进程日志；有 `sysemble-vm: teardown: stop-command`。
- `round-NN-restart-serial.log`：第 NN 轮断电后再起机的串口日志开头（有 `SEQ-LAST <n>`；也是下一轮起机的那段）。
- `prep-serial.log`、`prep-helper.log`、`prep-peer.json`：装服务用的第一次起机（干净 `poweroff`，`teardown: guest-stopped`）。
- `waits.json`：开始前一次抽好的 20 个等待秒数；`run.log`：步骤与时刻。
- `definition.yaml`、`s35-boot.sh.txt`、`s35-peer-seq.service.txt`：定义和放进被测系统的两份文件原文。
- `environment.txt`、`host.log`、`oplog.jsonl`：宿主与构建的摘要、运行时 stdout、操作日志。
- `s35-2-up.tsv`、`s35-2-down.tsv`、`s35-2-sparse.json`、`s35-2-summary.json`：S35-2 的三次量与中位数。
- `s35-2-sparse.stdout`、`s35-2-sparse.stderr`：稀疏拷贝程序的原始输出。
