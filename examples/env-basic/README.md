# env-basic: the smallest M1 environment

This directory is the minimal `env.yaml` example. It needs:

- `env.yaml` — name `dev`, sharing this directory read-write at `/work`.
  Everything else is defaulted (4 vCPU, 4096 MiB, the current default image,
  a generated SSH key).
- `hello.sh` — a script to run inside the guest.

## 1. Build the helper and get the image

The host must run Apple Silicon macOS. Build the helper once:

```bash
bash engine/vm/macos/build.sh
```

The runtime resolves the image in K15 order: an explicit development image
override (`SYSEMBLE_VM_IMAGE_DIR`) > `$SYSEMBLE_HOME/images/<name>-<version>/`
> the App resources > `engine/vm/image/build/` (only when its manifest ref
matches). For a development tree, point the override at the built image:

```bash
export SYSEMBLE_HOME=/tmp/sysemble-example
export SYSEMBLE_VM_HELPER="$PWD/engine/vm/macos/.build/release/sysemble-vm"
export SYSEMBLE_VM_IMAGE_DIR="$PWD/engine/vm/image/build"
```

## 2. Bring the environment up

From this directory:

```bash
../../target/debug/sysemble env up --name dev --repo . --file env.yaml --wait --json
```

`env up` reads `env.yaml` through the runtime, resolves the image with the K15
search order, starts the helper, waits for the guest to become ready, checks
SSH, and prints the workspace record inside `data.result` (because of `--wait`).
Its `data.result.ssh.command` field is the exact command to paste into a terminal. It is idempotent while the configuration,
image, and cloned disk all match.

## 3. Log in and run the script

Copy the `ssh.command` value from the JSON output, or use:

```bash
../../target/debug/sysemble env status dev --json
```

Inside the guest:

```bash
cd /work
bash hello.sh
```

`hello.sh` prints the guest hostname, the logged-in user, and whether `/work`
is writable. The repository is mounted read-write at `/work`; the guest user
(`dev`, fixed by the image manifest) maps to the host uid/gid.

## 4. Stop the environment

```bash
../../target/debug/sysemble env down dev
```

`env down dev` asks the running helper to shut down; if it does not exit within
the runtime's shutdown window it is force-stopped. After a runtime restart, when
there is no control channel, the runtime signals the recorded helper process
instead. The command is idempotent: an already stopped workspace returns
`stopped`. It does not delete the workspace data under
`$SYSEMBLE_HOME/workspaces/dev/` (`workspace.json`, `vm-disk.img`,
`checkpoints/`, and `ssh/`); the next `env up` reuses the cloned disk. Use
`sysemble env rm dev` to remove the workspace. If a command is still running in
the workspace, `down` returns `SYSEMBLE_BUSY`.

## Notes

- `env.yaml` may set `resources.cpus` (1–8) and `resources.memory_mb`
  (2048–16384), and `ssh.key` (a private key next to its `.pub`).
- The name comes from `--name` or the repository directory; `--file` supplies
  `env.yaml` for repo/cpus/memory/image settings. `image` accepts `name:x.y.z`
  or a directory path; `spec` only records a buildspec path and its SHA-256,
  it is not parsed.
- Ports are not configured or forwarded in this milestone; use the guest IP.
