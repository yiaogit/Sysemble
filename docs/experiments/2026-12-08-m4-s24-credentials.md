# S24：凭据的两条通道

## 环境

- 日期：2026-12-08（UTC 01:28 起）；HEAD `7a8f3a3`。
- 工作区里已有的 M4 未提交改动没有碰；本文件与 `engine/vm/spikes/s24-credentials/` 是这次新建的两个位置。
- 宿主：macOS 26.6.2，Apple Silicon；`ssh -V` 为 `OpenSSH_10.3p1, LibreSSL 3.3.6`。
- 基础镜像：`sysemble-vm:0.4.1`，磁盘 sha256
  `3995eab07b8c4bb7e54a35203378b4e5199607f2ac3b58b1c115409504c35832`；镜像目录是工作区的
  `engine/vm/image/build`。
- 工位：名字 `s24`，共享目录 `/tmp/s24.l93XZ8/repo`，默认内存 4096 MiB，`repo` 为 `rw`，网络
  `on`。
- 工位内：Debian GNU/Linux 13 (trixie)，内核
  `6.12.118+deb13-arm64`，`OpenSSH_10.0p2 Debian-7+deb13u4`，
  `git version 2.47.3`，`Python 3.13.5`；`nc` 不在 PATH，`socat` 在
  `/usr/bin/socat`，`ssh-add`、`ssh-keygen` 在 `/usr/bin`；`sshd` 不在 PATH，也没有可执行的
  `/usr/sbin/sshd`，所以 `sshd -T` 读不了。
- 测试宿主与工位由构建目录的二进制启动：

```sh
D=$(mktemp -d /tmp/s24.XXXXXX)
HOME=$D/home SYSEMBLE_HOME=$D/home SYSEMBLE_SESSION=s24 \
SYSEMBLE_NO_AUTOSTART=1 \
SYSEMBLE_TEST_HELPER=$PWD/engine/vm/macos/.build/release/sysemble-vm \
SYSEMBLE_TEST_IMAGE_ROOT=$D/image-root \
SYSEMBLE_TEST_DEFAULT_IMAGE=sysemble-vm:0.4.1 \
SYSEMBLE_GUEST_TOOL=$PWD/target/guest/aarch64/sysemble-guest \
SYSEMBLE_VM_HELPER=$PWD/engine/vm/macos/.build/release/sysemble-vm \
SYSEMBLE_VM_IMAGE_DIR=$PWD/engine/vm/image/build \
target/debug/sysemble-testhost --home $D/home --trust-client-actor
```

  测试宿主输出：

```text
ready /tmp/s24.l93XZ8/home/run/api.sock
```

  工位的 `env up`（当前 CLI 只有 `env exec`，没有顶层 `exec`；这一点见“与任务书的差异”）：

```text
$ target/debug/sysemble env up --name s24 --repo $D/repo --wait=600 --json
... "name":"s24","state":"ready","id":"c4027525",
    "address":"192.168.64.200","image":"sysemble-vm:0.4.1",
    "channels":{"credentials":"none","network":"on","repo":"rw"} ...
```

- 到工位的 SSH 主连接控制套接字：

```text
$ printf s24 | shasum -a 256 | cut -c1-8
eefefd2b
$ ls -l /tmp/sysemble-$(id -u)/eefefd2b
srw-------  1 yiao wheel ... eefefd2b
$ ssh -S /tmp/sysemble-501/eefefd2b -O check x
Master running (pid=72190)
```

- 测试宿主二进制的 SHA/版本不需要单独记录；工位内的 `ssh`、`git`、`python3` 版本见上。

## 一、SSH 密钥

### 1. 宿主上的钥匙、代理和标准输入加入

```text
$ ssh-keygen -t ed25519 -N '' -C s24-test -f $D/k
Generating public/private ed25519 key pair.
...
$ ssh-agent -D -a $D/agent.sock &
$ SSH_AUTH_SOCK=$D/agent.sock ssh-add - < $D/k
Identity added: (stdin) (s24-test)
$ SSH_AUTH_SOCK=$D/agent.sock ssh-add -l
256 SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc s24-test (ED25519)
$ rm -f $D/k
$ SSH_AUTH_SOCK=$D/agent.sock ssh-add -l
256 SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc s24-test (ED25519)
```

**成立。** 系统的 `ssh-add` 接收标准输入；删除私钥文件后，代理里仍有同一个指纹。
原始输出：`raw/01-keygen.txt`、`raw/03-ssh-add.txt`、`raw/04-agent-list.txt`、
`raw/05-agent-list-after-rm.txt`。

### 2. 经主连接把代理套接字转发进工位

```text
$ ssh -S $SOCK -O forward -R /tmp/s24-agent.sock:$D/agent.sock x
$ target/debug/sysemble env exec s24 -- sh -c 'ls -l /tmp/s24-agent.sock; stat -c "%U %G %a %F" /tmp/s24-agent.sock'
srw------- 1 dev dialout 0 Dec  8 01:29 /tmp/s24-agent.sock
dev dialout 600 socket
```

**成立。** 工位里的套接字是 `dev:dialout`、`600`。原始输出：`raw/06-forward-agent.txt`、
`raw/07-agent-socket-guest.txt`。

### 3. 工位里的 `ssh-add -l`

```text
$ target/debug/sysemble env exec s24 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l'
256 SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc s24-test (ED25519)
```

**成立。** 同一个指纹在工位里可见。原始输出：`raw/08-guest-agent-list.txt`。

### 4. 用公钥在工位里签名，在宿主上验签

```text
$ cp $D/k.pub $D/repo/k.pub
$ target/debug/sysemble env exec s24 -- sh -c \
  'echo s24 > /work/m; SSH_AUTH_SOCK=/tmp/s24-agent.sock \
   ssh-keygen -Y sign -f /work/k.pub -n s24 /work/m'
Signing file /work/m
Write signature to /work/m.sig
$ ssh-keygen -Y check-novalidate -n s24 -f $D/k.pub -s $D/repo/m.sig < $D/repo/m
Good "s24" signature with ED25519 key SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc
```

**成立。** 工位里只有公钥和待签文件；签名由代理完成，宿主用公钥验签通过。
原始输出：`raw/09-guest-sign.txt`、`raw/10-host-verify.txt`。

### 5. 工位里没有私钥

```text
$ target/debug/sysemble env exec s24 -- sh -c \
  'grep -rl --binary-files=without-match "PRIVATE KEY" /home /root /tmp /work /etc 2>/dev/null || true'
```

输出为空，**没有找到含 `PRIVATE KEY` 的文件**。原始输出：
`raw/11-guest-private-key-search.txt`。宿主上的 `$D/k` 也已删除，`ls` 失败，见
`raw/59-host-private-key-absent.txt`。

### 6. `-O cancel` 与断开后

任务书写的是 `-O cancel -R /tmp/s24-agent.sock`。这个版本的 OpenSSH 在当前控制命令上
需要目标主机参数和完整的转发规范；只带远端路径会返回用法或
`port not forwarded`。使用完整规范：

```text
$ ssh -S $SOCK -O cancel -R /tmp/s24-agent.sock:$D/agent.sock x
$ target/debug/sysemble env exec s24 -- sh -c \
  'ls -l /tmp/s24-agent.sock 2>&1; SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l; echo rc=$?'
srw------- 1 dev dialout 0 ... /tmp/s24-agent.sock
Error connecting to agent: Connection refused
rc=2
```

**摘下后不可用，但远端套接字文件还在**（`srw-------`，已无人监听）。原始输出：
`raw/12a-cancel-agent-bare.txt`（不完整规范）、`raw/13-after-cancel-agent.txt`。

### 7. 再挂同一个路径

不删工位里的旧文件直接再挂，失败：

```text
$ ssh -S $SOCK -O forward -R /tmp/s24-agent.sock:$D/agent.sock x
mux_client_forward: forwarding request failed: remote port forwarding failed for listen path /tmp/s24-agent.sock
muxclient: master forward request failed
```

在工位里 `rm -f /tmp/s24-agent.sock` 后再挂：

```text
$ target/debug/sysemble env exec s24 -- sh -c 'rm -f /tmp/s24-agent.sock'
$ ssh -S $SOCK -O forward -R /tmp/s24-agent.sock:$D/agent.sock x
$ target/debug/sysemble env exec s24 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l'
256 SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc s24-test (ED25519)
```

**结论：再挂前必须删掉旧的远端套接字文件。** 原始输出：`raw/14-refwd-stale.txt`、
`raw/15-remove-stale.txt`、`raw/16-refwd-after-rm.txt`、`raw/17-refwd-list-sshd.txt`。

`sshd -T | grep -i streamlocal` **读不了**：工位里没有 `sshd` 命令，也没有可执行的
`/usr/sbin/sshd`；原始输出中为 `sshd -T unavailable`。

### 8. 并行、停机与再起

并行两个 `ssh-add -l`：

```text
a_rc=0
256 SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc s24-test (ED25519)
b_rc=0
256 SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc s24-test (ED25519)
```

`env down s24` 后控制套接字主连接消失：

```text
$ ssh -S $SOCK -O check x
Control socket connect(/tmp/sysemble-501/eefefd2b): No such file or directory
```

`env up` 同一工位后主连接重建：

```text
Master running (pid=96571)
```

工位里的 `/tmp/s24-agent.sock` 不再存在，`ssh-add -l` 失败：

```text
ls: cannot access '/tmp/s24-agent.sock': No such file or directory
Error connecting to agent: No such file or directory
ssh_add_rc=2
```

重新挂同一个路径（先删旧文件）后工位里又能列出指纹：

```text
$ ssh -S $SOCK -O forward -R /tmp/s24-agent.sock:$D/agent.sock x
$ target/debug/sysemble env exec s24 -- sh -c 'SSH_AUTH_SOCK=/tmp/s24-agent.sock ssh-add -l'
256 SHA256:S8E7itrfX3CG4+RiKdgXv6AB+pB8KKWJfMY6vivNMhc s24-test (ED25519)
```

**成立；停机/再起后的转发不会自动保留，要重新挂。** 原始输出：`raw/18-parallel-agent-list.txt`、
`raw/19-before-down-control-check.txt`、`raw/20-env-down.txt`、
`raw/21-after-down-control-check.txt`、`raw/22-env-up-again.txt`、
`raw/23-after-up-control-check.txt`、`raw/24-agent-after-up.txt`、
`raw/25-remove-agent-after-up.txt`、`raw/26-refwd-agent-after-up.txt`、
`raw/27-agent-after-up-list.txt`、`raw/28-cancel-agent-after-up.txt`。

## 二、HTTPS 口令

### 1. 宿主上的小服务

脚本是 `engine/vm/spikes/s24-credentials/cred_server.py`。它监听 `$D/cred.sock`，每一份请求读
`key=value` 行到空行；只有 `protocol=https` 且 `host=git.example.test` 才回：

```text
username=x-access-token
password=s24-fake-token-0123456789
```

别的主机只回一个空行。日志在服务的标准错误上，记录 protocol/host/served，不记口令。
原始日志：

```text
credential request protocol=https host=git.example.test served=yes
credential request protocol=https host=other.example.test served=no
credential request protocol=https host=git.example.test served=yes
```

第三条是后面用 `socat` 直接测试服务时产生的。

### 2. 转发与工位里的套接字

```text
$ ssh -S $SOCK -O forward -R /tmp/s24-cred.sock:$D/cred.sock x
$ target/debug/sysemble env exec s24 -- sh -c 'ls -l /tmp/s24-cred.sock; stat -c "%U %G %a %F" /tmp/s24-cred.sock'
srw------- 1 dev dialout 0 ... /tmp/s24-cred.sock
dev dialout 600 socket
```

**成立。** 原始输出：`raw/42-forward-cred.txt`、`raw/43-cred-socket-guest.txt`。

### 3. 工位里能连 Unix 套接字的工具

- `python3`：**能用**；下面的凭据助手就是 Python 写的，匹配主机的 `fill` 成功。
- `nc`：**没有**（`command -v nc` 为空）。
- `socat`：**能用**；再次转发后用
  `printf 'protocol=https\nhost=git.example.test\n\n' | socat - UNIX-CONNECT:/tmp/s24-cred.sock`
  得到了同样的用户名与口令，见 `raw/52-socat-cred.txt`。

凭据助手放在共享目录的 `/work/s24-helper`（`chmod 755`），`get` 把标准输入转给
`/tmp/s24-cred.sock`，`store`/`erase` 什么也不做；脚本副本是
`engine/vm/spikes/s24-credentials/guest_helper.py`，不含口令。原始输出：
`raw/44-helper-install.txt`。

### 4. 主机匹配

```text
$ target/debug/sysemble env exec s24 --timeout 20 -- sh -c \
  "printf 'protocol=https\nhost=git.example.test\n\n' | \
   git -c credential.helper=/work/s24-helper credential fill"
protocol=https
host=git.example.test
username=x-access-token
password=s24-fake-token-0123456789
```

**成立。** 原始输出：`raw/45-credential-fill-match.txt`。

### 5. 主机不匹配

```text
$ target/debug/sysemble env exec s24 --timeout 20 -- sh -c \
  "printf 'protocol=https\nhost=other.example.test\n\n' | \
   GIT_TERMINAL_PROMPT=0 git -c credential.helper=/work/s24-helper credential fill"
fatal: could not read Username for 'https://other.example.test': terminal prompts disabled
rc=128
```

**成立：拿不到口令。** 原始输出：`raw/46-credential-fill-other.txt`。

### 6. 口令不落盘

```text
$ target/debug/sysemble env exec s24 --timeout 30 -- sh -c \
  'grep -rl --binary-files=without-match s24-fake-token-0123456789 /home /root /tmp /work /etc /var 2>/dev/null || true'
```

输出为空，**没有找到口令**。`git config --list --show-origin` 也为空，没有
`credential.helper=store` 或 `cache`。原始输出：`raw/47-token-search.txt`、
`raw/48-git-config.txt`；最终再查一次同样是空，见 `raw/57-final-token-search.txt` 与
`raw/58-final-git-config.txt`。

### 7. 摘下

```text
$ ssh -S $SOCK -O cancel -R /tmp/s24-cred.sock:$D/cred.sock x
$ target/debug/sysemble env exec s24 --timeout 20 -- sh -c \
  "printf 'protocol=https\nhost=git.example.test\n\n' | \
   GIT_TERMINAL_PROMPT=0 git -c credential.helper=/work/s24-helper credential fill"
srw------- ... /tmp/s24-cred.sock
Traceback (most recent call last):
  ...
ConnectionRefusedError: [Errno 111] Connection refused
fatal: could not read Username for 'https://git.example.test': terminal prompts disabled
rc=128
```

**成立：取下后拿不到口令，远端套接字文件仍在但已无人监听。** 原始输出：
`raw/49-cancel-cred.txt`、`raw/50-credential-after-cancel.txt`。

## 三、两件附带的事

### 1. `env.exec` 的环境变量

```text
$ target/debug/sysemble env exec s24 --timeout 20 -- env
USER=dev
...
SYSEMBLE_EXEC_ID=...
PWD=/home/dev
```

**默认没有 `SSH_AUTH_SOCK`。** `--env` 可以带变量：

```text
$ target/debug/sysemble env exec s24 --timeout 20 --env S24_MARKER=yes -- sh -c \
  'printf "S24_MARKER=%s\nSSH_AUTH_SOCK=%s\n" "${S24_MARKER:-}" "${SSH_AUTH_SOCK:-}"'
S24_MARKER=yes
SSH_AUTH_SOCK=
```

原始输出：`raw/51-env-exec.txt`、`raw/54-env-exec-with-env.txt`。

读 `crates/sysemble-runtime/src/exec/wrapper.rs`：远端命令字符串由 `remote_command` 组装，
它已经支持把 `env` map 里的键值放在 `env` 之后。最省事的是在 runtime 的 exec 调用/`remote_command`
构造这一层，把 `SSH_AUTH_SOCK` 加进那个 map，而不是改远端 wrapper 的 shell 文本。

### 2. 一条转发的开销

每次先删工位里的旧 `/tmp/s24-timing.sock`，从 `-O forward` 发出前计时，到工位里
`SSH_AUTH_SOCK=/tmp/s24-timing.sock ssh-add -l` 成功返回为止（包含一次
`env exec` 的 SSH 往返与工位进程启动，不只是 `bind`）：

```text
iteration=1 ... elapsed_ms=64
iteration=2 ... elapsed_ms=78
iteration=3 ... elapsed_ms=77
iteration=4 ... elapsed_ms=54
iteration=5 ... elapsed_ms=64
```

平均 67.4 ms，范围 54–78 ms。5 次都成功列出同一个指纹。原始输出：
`raw/55-forward-timing.txt`。

## 结论

1. **SSH 密钥通道成立。** 私钥只存在于宿主 `ssh-agent` 的内存中；标准输入 `ssh-add -`
   可用；`-O forward -R` 能把宿主代理套接字转到工位，工位里可以列出指纹、用公钥请求签名，
   宿主用公钥验签通过；工位的 `/home`、`/root`、`/tmp`、`/work`、`/etc` 没有含
   `PRIVATE KEY` 的文件。
   前提是控制主连接仍在、OpenSSH 支持流式本地/远端转发；**每次再挂前要删除上一轮的远端
   套接字文件**（`cancel` 后文件仍在，直接再挂会报 listen path 已占用）。工位停机再起后主连接
   重建，但转发不会保留，要重新挂。`sshd -T` 在这个工位里读不了（没有 `sshd` 可执行文件）。

2. **HTTPS 口令通道成立。** 宿主服务只对 `protocol=https` + `host=git.example.test` 给出固定
   假口令；工位里的 `git` 凭据助手经远端 Unix 套接字拿到的口令正确，别的主机得到空回答并
   失败；匹配与不匹配两次之后都没有在工位磁盘上找到该假口令，也没有 `store`/`cache`
   配置；取消转发后立即拿不到。前提是工位里有可用的 Unix 套接字客户端（这次是 `python3`
   和 `socat`，`nc` 不在），以及助手在 `/work` 上可执行。

3. **`env.exec` 不会自动带 `SSH_AUTH_SOCK`。** 它支持显式 `--env`；要让每条执行都带，应在
   runtime 组远端命令的 `env` map 处加入，而不是在每个命令或远端 wrapper 里重复。

## 与任务书的差异 / 遇到的问题

1. 任务书用 `sysemble exec s24 -- ...`，当前构建没有顶层 `exec`；实际命令是
   `sysemble env exec s24 -- ...`。顶层 `exec` 的原样失败见 `raw/64-sysemble-exec-missing.txt`。
2. 任务书的 `-O cancel -R /tmp/s24-agent.sock` 在这个 OpenSSH 上不能直接取消（缺目标参数；
   只给远端路径会报 `port not forwarded`）。实际用完整的
   `-O cancel -R /tmp/s24-agent.sock:$D/agent.sock x`；见 raw 12a。
3. 小服务的第一个版本用 `socket.makefile` 读取请求，连接没有及时关闭，工位里的 `fill`
   第一次挂住；改成直接 `recv` 读到空行后关闭连接，重试成功。挂住的那次没有计入结果。
4. `sshd -T` 读不了（没有 `sshd`）；`nc` 没有，`socat` 有且可用。
5. 已存在的测试宿主进程 `37289` 是别的会话的，不是这次启动的；没有碰它。收尾后的
   `raw/66-final-processes.txt` 里只剩它，没有本次的 `ssh-agent`、小服务、测试宿主或
   `sysemble-vm`。

## 收尾

- `env rm s24`：

```text
{"data":{"archived":false,"env":"s24","kept_checkpoints":[],"removed":true},
 "job":null,"ok":true,"warnings":[]}
```

- 停掉本次的 `ssh-agent`、Python 小服务和测试宿主；控制套接字
  `/tmp/sysemble-501/eefefd2b` 已不存在。
- `rm -rf $D` 成功（`raw/65-rm-D.txt`）。
- `pgrep -fl "ssh-agent -D -a $D"` 与 `pgrep -fl "cred_server.py $D"` 均为空；
  `pgrep -fl sysemble-testhost` 只剩上面提到的别的会话进程；没有本次的 `sysemble-vm`。
- 原始检查：`raw/63-cleanup-processes.txt`、`raw/66-final-processes.txt`。

## 原始输出与脚本

脚本：

- `engine/vm/spikes/s24-credentials/cred_server.py`
- `engine/vm/spikes/s24-credentials/guest_helper.py`
- `engine/vm/spikes/s24-credentials/run.sh`

原始输出在 `engine/vm/spikes/s24-credentials/raw/`，共 64 个文本文件（`raw/00-*` 到
`raw/66-*`，编号有跳号），关键文件已在上面逐节引用。

## 没有做到

- 没有读 `sshd -T` 的 streamlocal 配置：工位没有 `sshd` 可执行文件。
- 没有使用任务书的顶层 `sysemble exec`；该命令在当前构建里不存在，实际使用等价的
  `sysemble env exec`。
- 没有尝试真实的外部 HTTPS 服务；这一项按任务书只用本地假服务。
- 没有使用、读取或写入用户自己的密钥、口令或 `~/.ssh`；所有密钥在 `/tmp` 现生成，私钥
  在加入代理后立即删除，假口令只出现在实验的假服务和原始输出中。
