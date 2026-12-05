# M2-6 真机记录：断电 20 次与重复

- 日期：2026-12-05；HEAD `4b124dd`；开始/结束指纹 **`62e15be87e9afc4e`**；开始/结束状态行数 5 / 6（只多本记录）。
- 构建：`cargo build` 成功；工位工具 sha256 `1871736584a74d2fb2f15d1e80f424e3bcbb5314fa437e636da4ba0e04fe0596`，helper `50f91e729d63f1c4f6912fb26d2d641aebc48e5d3125171c5ce4ef8cace57d04`。`SYSEMBLE_HOME=/tmp/m21r/home32`。
- 写入器 `m26/seq-writer.sh` 的 sha256：`d0e0e199a2f2f912bcd8b3f072294a50ab3c4c239ffc8653c6bd5e50e9230032`。
- 文中没有口令原文。

## 第 2 步：判的程序自测

`bash tools/tests/m2-power-cut-check-test.sh` 退出码 0，最后一行：

```text
m2-power-cut-check-test: 20 passed, 0 failed
```

## 第 3 步：20 个等待秒数（一次定下）

```json
[12, 16, 11, 15, 10, 13, 18, 9, 6, 10, 19, 13, 7, 8, 6, 14, 13, 10, 11, 12]
```

## 第 4 步：先试一次（cut-01，等待 12 秒）

`verify dev --file m26/cut-01.yaml --wait`：rc **0**、**90.03 s**，9 步全 pass，证据 **e1**。

- 第 4 步（起写入器）：manifest 的起止 `18:18:43.381Z`–`18:18:44.016Z`，**0.635 s**。
- 第 5 步（等到 `SEQ-SYNCED 10`）：`18:18:44.016Z`–`18:18:45.223Z`，**1.207 s**；输出说明“saw SEQ-SYNCED 10 after 1.2 s”。
- 断电那一步：`after 12 s; the power was cut 0.0 s later`；起止 `18:18:45.223Z`–`18:18:57.455Z`。
- `serial/boot-1.raw` 的 `grep -a -c SEQ-SYNCED` 是 **11**；最后一条 **`SEQ-SYNCED 110`**。`steps/9/stdout` 的 `tail -5` 是 `106 107 108 109 110`。
- `python3 tools/e2e/m2_power_cut_check.py $H/evidence/e1`：`e1: r=110 n=110 holds`、`1 of 1 hold`，rc 0。

## 第 5–6 步：20 次与判定

20 次（e1…e20）的 `verify` 都退出码 0；判的程序全文：

```text
e1: r=110 n=110 holds
e2: r=140 n=140 holds
e3: r=100 n=100 holds
e4: r=130 n=130 holds
e5: r=90 n=90 holds
e6: r=120 n=120 holds
e7: r=160 n=160 holds
e8: r=80 n=80 holds
e9: r=60 n=60 holds
e10: r=90 n=90 holds
e11: r=160 n=160 holds
e12: r=120 n=120 holds
e13: r=70 n=70 holds
e14: r=70 n=70 holds
e15: r=60 n=60 holds
e16: r=120 n=120 holds
e17: r=120 n=120 holds
e18: r=90 n=90 holds
e19: r=100 n=100 holds
e20: r=110 n=110 holds
20 of 20 hold
```

| 次 | 等待 s | 证据 | 判定耗时 s | r | n | n-r | 成立 |
|---:|---:|---|---:|---:|---:|---:|---|
| 1 | 12 | e1 | 90.03 | 110 | 110 | 0 | yes |
| 2 | 16 | e2 | 92.318 | 140 | 140 | 0 | yes |
| 3 | 11 | e3 | 88.266 | 100 | 100 | 0 | yes |
| 4 | 15 | e4 | 96.195 | 130 | 130 | 0 | yes |
| 5 | 10 | e5 | 95.117 | 90 | 90 | 0 | yes |
| 6 | 13 | e6 | 91.154 | 120 | 120 | 0 | yes |
| 7 | 18 | e7 | 104.544 | 160 | 160 | 0 | yes |
| 8 | 9 | e8 | 87.482 | 80 | 80 | 0 | yes |
| 9 | 6 | e9 | 84.233 | 60 | 60 | 0 | yes |
| 10 | 10 | e10 | 87.492 | 90 | 90 | 0 | yes |
| 11 | 19 | e11 | 99.942 | 160 | 160 | 0 | yes |
| 12 | 13 | e12 | 88.290 | 120 | 120 | 0 | yes |
| 13 | 7 | e13 | 85.591 | 70 | 70 | 0 | yes |
| 14 | 8 | e14 | 83.045 | 70 | 70 | 0 | yes |
| 15 | 6 | e15 | 84.791 | 60 | 60 | 0 | yes |
| 16 | 14 | e16 | 94.381 | 120 | 120 | 0 | yes |
| 17 | 13 | e17 | 92.706 | 120 | 120 | 0 | yes |
| 18 | 10 | e18 | 92.832 | 90 | 90 | 0 | yes |
| 19 | 11 | e19 | 89.273 | 100 | 100 | 0 | yes |
| 20 | 12 | e20 | 97.493 | 110 | 110 | 0 | yes |

`evidence verify`：`ok: e1 e2 e3 e4 e5 e6 e7 e8 e9 e10 e11 e12 e13 e14 e15 e16 e17 e18 e19 e20`；`check.json` 里 `held:20, of:20`。

## 第 7 步：重复

1. `verify dev --file m24/pass.yaml --repeat 3 --wait`：rc **0**、**194.39 s**，证据 **e21**；`run 1/2/3: pass`，合计 `3 runs: 3 pass, 0 fail, 0 inconclusive`；`frames/run-1/2/3` 分别 **30 / 32 / 31** 张。
2. `verify dev --file m26/cut-01.yaml --repeat 3 --wait`：rc **0**、**223.09 s**，证据 **e22**；三次都 pass；判的程序：

```text
e22 run-1: r=110 n=110 holds
e22 run-2: r=110 n=110 holds
e22 run-3: r=110 n=110 holds
3 of 3 hold
```

## 第 8 步：收尾

- `du -sh evidence artifacts`：`26M evidence` / `337M artifacts`。
- `doctor` rc 0、`doctor: all checks passed`；`runtime-artifacts 4 file(s) taken as verdict inputs, 356058387 bytes (353591296 on disk)`。
- `env rm dev`：`archived:true, removed:false`，保留 **22 个检查点** c1…c22（被 e1…e22 引用）。
- testhost 停止；`pgrep -fl 'sysemble-testhost|^/[^ ]*sysemble-vm|qemu-system'` 无输出。
- 结束核对：HEAD `4b124dd`、指纹 `62e15be87e9afc4e`。

## 与期望不同

- 没有判定结果上的不同：20 条全部 `holds`，20 次 `verify` 都 rc 0，repeat 两条都符合。
- 过程上有一个任务管理失误：第一次批量跑 03–20 的后台循环与前一条后台命令冲突，03–20 的若干首次尝试立即得到 BUSY；原来的循环继续完成了 03–20，最终证据 e3–e20 都是成功结果，表里的耗时是完成那些判定的实际时间。没有重抽等待秒数。
