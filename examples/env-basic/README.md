# env-basic: the smallest P2 environment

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
../../target/debug/sysemble env up --name dev --repo . --file env.yaml --json
```

`env up` reads `env.yaml` through the runtime, resolves the image with the K15
search order, starts the helper, waits for the guest to become ready, checks
SSH, and prints the workspace record. Its `ssh.command` field is the exact
command to paste into a terminal. It is idempotent while the configuration,
image, and cloned disk all match.

## 3. Log in and run the script

Copy the `ssh.command` value from the JSON output, or use:

```bash
../../target/debug/sysemble env status --name dev --json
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
../../target/debug/sysemble env down --name dev
```

`down` sends SIGTERM, waits up to 60 s, then SIGKILLs. The cloned disk
(`<state>/dev/vm-disk.img`) and the SSH keys are kept, so the next `env up`
reuses them. If the recorded helper cannot be verified (for example after a host
reboot with a reused pid), `down` sends no signal and reports the environment as
`stale`; inspect the state directory before deleting it.

## Notes

- `env.yaml` may set `resources.cpus` (1–8) and `resources.memory_mb`
  (2048–16384), and `ssh.key` (a private key next to its `.pub`).
- The name comes from `--name` or the repository directory; `--file` supplies
  `env.yaml` for repo/cpus/memory/image settings. `image` accepts `name:x.y.z`
  or a directory path; `spec` only records a buildspec path and its SHA-256,
  it is not parsed.
- Ports are not configured or forwarded in this milestone; use the guest IP.
