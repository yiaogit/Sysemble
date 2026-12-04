# M2-2 真机：读屏、按键、等待

- 日期：2026-12-04
- 开始：HEAD **`90c4812`**，`git status --short` **39 行**，指纹 **`8bf936f24733a8de`**；`/tmp/m21r` 在。
- 构建：第一次 `cargo build` 因本机缓存只读失败（`failed to open .../.tools/cargo/registry/cache/.../crc32fast-1.5.6.crate: Operation not permitted`）。把 `.tools/cargo` 复制到 `/tmp/m22-cargo`，用 `CARGO_HOME=/tmp/m22-cargo` 重试成功；`tools/build-guest.sh` 与 `engine/vm/macos/build.sh` 都成功。helper 摘要 `50f91e72…7d04`，工位工具 `89ed8c4d…1dcf`。
- 运行：`SYSEMBLE_HOME=/tmp/m21r/home6`，testhost 用本次构建的 helper；只用构建目录的绝对路径程序。运行文字识别没有弹出系统授权。
- 记录里不描述画面内容；只记尺寸、字节数、摘要与路径。

## 1. 开始前：符合

`90c4812` / 39 行 / `8bf936f24733a8de` / `/tmp/m21r` 都在。构建过程同上；testhost、`env up dev` 成功。

## 2. BIOS 精确读屏：符合

- `target up dev --file t-bios.yaml` 0.28 s，rc 0。
- `target wait dev --serial "login:" --timeout 300`：rc 0，**38.15 s**，`line:"m2b-test login: "`，`source:"serial"`，`waited_ms:38133`。
- `target wait dev --serial "Linux version" --timeout 1`：rc 0，**0.08 s**，立即命中，`waited_ms:64`。
- `target ui dev` 0.12 s，原文：

```text
text (textbuf) 720x400 frame b5467349798f 2026-12-04T18:55:02.786Z

Debian GNU/Linux 12 m2b-test tty1

m2b-test login:
```

`target ui dev --json` 的 `source` 是 `textbuf`，25 行、`mode:"text"`、`omitted_lines:0`，`frame` 的 `width:720,height:400`。
- 连续 5 次 `target ui dev`：**0.08 / 0.09 / 0.08 / 0.09 / 0.08 s**。
- `target status`: `display_mode:"text"`。

## 3. BIOS 取帧/裁剪/放大：符合

| 命令 | rc | 结果 |
|---|---:|---|
| `frame dev --out .../bios-whole.png` | 0 | 720×400，1,724 bytes，`539ead6c…bbdd` |
| `frame dev --out .../bios-part.png --region 0,0,360,200 --scale 2` | 0 | 720×400，2,659 bytes，`de7f8523…e7dd` |
| `frame ... --region 700,0,100,100` | 64 | “region ... is empty or reaches outside the frame, which is 720x400”，无 `x.png` |
| `frame ... --scale 5` | 64 | “expected a value <= 4”，无 `x.png` |
| `frame dev`（无 `--out`） | 64 | “requires `--out <path>`” |

第三个错误消息里有画面尺寸 720x400；`x.png` 未生成。

## 4. 键盘/串口输入：部分不符合

- `input dev --type 'm2btest\n'` 0.83 s；`wait --text "Password:" --timeout 30` **0.12 s** 命中，`source:"textbuf"`，`line:"Password:"`，`frame_digest:6ec06a26…`。
- `input dev --type 'm2bpass\n'`；`wait --text '$'` **0.12 s** 命中，`line:"$"`，`source:"textbuf"`。
- `input dev --type 'echo Hello-KBD_1|2 > /tmp/k.txt\n'`：`{"sent":32,"to":"keyboard"}`，3.30 s；随后 `ui` 里出现：

```text
$ echo Hello-KBD_1|2 > /tmp/k.txt
-sh: 1: 2: not found
```

- 串口那一路：`input --to serial` 的用户/口令/命令分别 `sent 8/8/30`；`wait --serial CAT-DONE` 0.09 s 命中；`serial --tail 6`：

```text
Debian GNU/Linux comes with ABSOLUTELY NO WARRANTY, to the extent
permitted by applicable law.
Last login: Fri Dec  4 18:55:11 UTC 2026 on tty1
$ cat /tmp/k.txt; echo CAT-DONE
CAT-DONE
$
```

**不符合**：串口里没有 `Hello-KBD_1|2` 这一行；任务给的那条未加引号的命令被 shell 把 `|` 当成管道，`2` 成为命令，`/tmp/k.txt` 没有拿到期望内容。键盘输入本身送达了（`sent:32`），这是测试命令的写法导致的结果，不是按键丢失。
- `input dev --key ctrl-c --key enter`：rc 0，`{"sent":2}`。
- `input dev --type 'café'`：rc 64，`character 4 of the text ('é') is not on a US keyboard; nothing was typed`。

## 5. 等不到与并发：符合

`wait --serial never-printed-xyz --timeout 5`：rc **70**，**5.18 s**。完整消息：

```text
waited 5 s and did not see "never-printed-xyz" on the serial port
--- boot stages reached: none observed ---
--- the last 20 line(s) of serial output ---



Debian GNU/Linux 12 m2b-test ttyS0

m2b-test login: m2btest

Password: 
Linux m2b-test 6.1.0-57-cloud-amd64 #1 SMP PREEMPT_DYNAMIC Debian 6.1.192-3 (2026-11-26) x86_64

The programs included with the Debian GNU/Linux system are free software;
the exact distribution terms for each program are described in the
individual files in /usr/share/doc/*/copyright.

Debian GNU/Linux comes with ABSOLUTELY NO WARRANTY, to the extent
permitted by applicable law.
Last login: Fri Dec  4 18:55:11 UTC 2026 on tty1
$ cat /tmp/k.txt; echo CAT-DONE
CAT-DONE
$
--- the screen (from the text buffer, exact) ---
Debian GNU/Linux 12 m2b-test tty1
m2b-test login: m2btest
Password:
Linux m2b-test 6.1.0-57-cloud-amd64 #1 SMP PREEMPT_DYNAMIC Debian 6.1.192-3 (202
6-11-26) x86_64
The programs included with the Debian GNU/Linux system are free software;
the exact distribution terms for each program are described in the
individual files in /usr/share/doc/*/copyright.
Debian GNU/Linux comes with ABSOLUTELY NO WARRANTY, to the extent
permitted by applicable law.
$ echo Hello-KBD_1|2 > /tmp/k.txt
-sh: 1: 2: not found
$ ^C
$
$
```

- 后台 `wait --serial never-printed-xyz --timeout 20`：**20.19 s**，rc 70；同时前台 5 次 `target status`：**0.05/0.09/0.03/0.03/0.03 s**，都成功、running。
- `wait --stage login`：rc 64，“waiting for a boot stage is not available in this version”。
- `down --keep`：`{"kept":true,"was":"running"}`；`ui` rc 78 `TARGET_EXITED`，带最后 20 行串口；`wait --serial "login:" --timeout 5` **命中**（`line:"m2b-test login: m2btest"`，63 ms）；`wait --serial never --timeout 5` rc 78，**0.10 s** 立即返回。
- 再 `down`：`was:"stopped"`。

## 6. UEFI OCR：符合

- `up --file t-main.yaml`；`wait --serial login:` 30.94 s。
- 第一次 `target ui dev` **0.34 s**：

```text
graphics (ocr) 800x600 frame d0b77148006d 2026-12-04T18:56:41.794Z
[1] top_left Debian GNU/Linux 12 m2b-test tty1
[2] top_left m2b-test login:
```

再 3 次：**0.31 / 0.25 / 0.06 s**。识别里没有出现系统授权提示。
- `wait --text "login:" --timeout 30`：rc 0，`source:"ocr"`，0.09 s，`line:"m2b-test login:"`。
- `frame dev --out .../uefi-whole.png`：800×600、2,258 bytes、`d0b77148…bd634`；`frame ... --region 0,0,400,100 --scale 3`：1200×300、2,702 bytes、`68ee84c0…71e7`。
- 键盘登录：username `sent:8`；`wait --text "Password"` 0.30 s，`source:"ocr"`；password `sent:8`；5 秒后 `ui`：

```text
graphics (ocr) 800x600 frame f59a96ed4b90 2026-12-04T18:56:56.070Z
[1] top_left Debian GNU/Linux 12 m2b-test tty1
[2] top_left mZb-test login: mzbtest
[3] top_left Password:
[4] top_center Linux m2b-test 6.1.0-57-cloud-amd64 #1 SMP PREEMPT_DYNAMIC Debian 6.1.192-3 (2026-11-26) x86_64
[5] top_center The programs included with the Debian GNU/Linux system are free software;
[6] top_left the exact distribution terms for each program are described in the
[7] top_left individual files in /usr/share/doc/x/copyright.
[8] top_left Debian GNU/Linux comes with ABSOLUTELY NO WARRANTY, to the extent
[9] middle_left permitted by applicable law.
```

识别有近似错误（`mZb`/`mzbtest`、`x` 代替 `*`）。
- `status` 的 `display_mode:"graphics"`；down 成功。

## 7. aarch64：符合

- `up --file t-arm.yaml`；`wait --serial login:` **39.54 s**；回执行带 `m2b-test login:` 与 cloud-init 的 SSH key 提示。
- `ui` **0.33 s**：

```text
graphics (ocr) 800x600 frame d0b77148006d 2026-12-04T18:57:39.222Z
[1] top_left Debian GNU/Linux 12 m2b-test tty1
[2] top_left m2b-test login:
```

- `frame --out .../arm-whole.png`：800×600、2,258 bytes、`d0b77148…bd634`。
- 键盘登录后 `ui`：

```text
graphics (ocr) 800x600 frame a91af1f98b66 2026-12-04T18:57:49.340Z
[1] top_left Debian GNU/Linux 12 m2b-test tty1
[2] top_left mZb-test login: mzbtest
[3] top_left Password:
[4] top_center Linux m2b-test 6.1.0-57-cloud-arm64 #1 SMP Debian 6.1.192-3 (2026-11-26) aarch64|
[5] top_center The programs included with the Debian GNU/Linux system are l free software;
[6] top_left the exact distribution terms for each program are described in the
[7] top_left individual files in /usr/share/doc/x/copyright.
[8] top_left Debian GNU/Linux comes with ABSOLUTELY NO WARRANTY, to the extent
[9] middle_left permitted by applicable law.
```

down 成功。

## 8. 没有显示设备：符合（第一次调用写错，已重试）

第一次循环把子命令名丢掉了，四条都 rc 2 `unknown target subcommand dev`；这是测试脚本写法错误。重新 `target up` 后按正确命令做：

| 命令 | rc | 消息 |
|---|---:|---|
| `ui dev` | 64 | “has no display: its definition says `display: false`” |
| `frame dev --out .../none.png` | 64 | 同上；未生成 |
| `input dev --type x` | 64 | 同上 |
| `wait dev --text x --timeout 5` | 64 | “no display ... no text can appear on its screen” |

`wait --serial login: --timeout 300` 成功（29.62 s）；`input --to serial --type 'm2btest\r'` 成功（`sent:8`）；down 成功。

## 9. 收尾：符合

`history verify --json`：`ok:true`、`lines:26`；`env rm dev` 成功；testhost 已停止；`pgrep` 无输出。结束 HEAD `90c4812`、`git status --short` **40 行**（多本记录）、指纹 **`8bf936f24733a8de`**。`/tmp/m21r` 保留。

## 与期望不同的地方

1. **第 4 步串口没有 `Hello-KBD_1|2`**。任务给的 `echo Hello-KBD_1|2 > /tmp/k.txt` 未加引号，shell 把 `|` 当管道、`2` 当命令（`-sh: 1: 2: not found`），`/tmp/k.txt` 没有期望内容；按键本身 `sent:32` 已送达。不是按键丢失。
2. **第 8 步第一次四条命令 rc 2**，原因是我的循环丢了子命令名；重新 up 后四条都按预期 rc 64。
3. UEFI/arm OCR 有近似错字（`mZb`/`mzbtest`、`x` 代替 `*`），属识别近似，不是命令错误。
4. 第一次 `cargo build` 因本机缓存只读失败；用 `/tmp/m22-cargo` 复制的缓存重试成功（见开头）。

## 图片

| 文件 | 宽×高 | 字节 | sha256 |
|---|---|---:|---|
| `target/reports/m2-2-real/bios-whole.png` | 720×400 | 1,724 | `539ead6c983eeaf34e17e6d2eff57099aae25043fc8b601739494eadac98bbdd` |
| `target/reports/m2-2-real/bios-part.png` | 720×400 | 2,659 | `de7f852303a068229a16fc8008f55b1e42a87f97f988638e74230ecba7b5e7dd` |
| `target/reports/m2-2-real/uefi-whole.png` | 800×600 | 2,258 | `d0b77148006ddb207205a952e24d48d495c278cf25fd573a40d1bd26b03bd634` |
| `target/reports/m2-2-real/uefi-part.png` | 1200×300 | 2,702 | `68ee84c0c44c5fc23bee12aa9feec0d61736f8429ccd48920a2695a1f06971e7` |
| `target/reports/m2-2-real/arm-whole.png` | 800×600 | 2,258 | `d0b77148006ddb207205a952e24d48d495c278cf25fd573a40d1bd26b03bd634` |

没有 `none.png` 或 `x.png`。
