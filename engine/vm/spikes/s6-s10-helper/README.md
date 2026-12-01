# Spike S6 + S10: checkpoint without reboot, and teardown after parent death

Throw-away verification code for `docs/design/0005-architecture-design.md`
§3.2 (helper control channel and parent-death detection) and §6.4 (checkpoint).
The report is `docs/experiments/2026-12-01-s6-s10-checkpoint-and-teardown.md`.

## What is copied from `engine/vm/macos/`

`Sources/`, `Package.swift`, `build.sh`, `sysemble-vm.entitlements` and
`UPSTREAM-README.md` are copies; the upstream directory is not modified. This
spike only adds:

| File | Purpose |
|---|---|
| `Sources/sysemble-vm/Control.swift` | **new**: line reader for the stdin control pipe (EOF = parent gone) |
| `Sources/sysemble-vm/Serve.swift` | patched: `pause`/`resume`/`stop`/`status` commands, `--shutdown-timeout`, teardown on stdin EOF, `shutdown_graceful`/`shutdown_ms`/`stop_reason` in `state.json` |
| `Sources/sysemble-vm/Support.swift` | patched: `monotonicMillis()` |
| `Sources/sysemble-vm/CLI.swift` | patched: `--shutdown-timeout N` (default 20) |
| `build.sh` | patched: SwiftPM scratch dir and signed binary go to `/tmp/sysemble-spike-s6/`, never `.build` in the repo |
| `driver.py` | the host side: state dir + SSH key + `authorized_keys`/`uid_gid`, start helper, control channel, all S6/S10 experiments |
| `guest/a2-probe.py` | proves whether a `systemd-run --on-active` timer can thaw a frozen root fs |

## Build and run

```bash
bash engine/vm/spikes/s6-s10-helper/build.sh
python3 engine/vm/spikes/s6-s10-helper/driver.py preflight
python3 engine/vm/spikes/s6-s10-helper/driver.py s6 --reps 5
python3 engine/vm/spikes/s6-s10-helper/driver.py s10
python3 engine/vm/spikes/s6-s10-helper/driver.py cleanup   # processes + /tmp/sysemble-spike-s6
```

Everything runtime lives under `/tmp/sysemble-spike-s6/`: `bin/`, `swift-build/`,
`state/<name>/` (cloned disk, control dir, serial log), `clones/`, `results/`.

## Host-specific workarounds (not part of the design)

- Every VZ NAT VM gets its own DHCP server on the same `192.168.64.0/24` bridge,
  so concurrent VMs all claim `192.168.64.7` and the host ARP cache points at a
  dead VM. The driver gives each clone a **static** address by rewriting
  `/etc/systemd/network/20-wired.network` in a *copy* of the base disk
  (`build_disk_template()`), and resolves the guest by its ed25519 host key.
- The churn services and the "stuck" service are transient `systemd-run` units
  so they survive the SSH session that started them.
