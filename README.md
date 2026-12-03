# Sysemble

**English** · [Español](README.es.md) · [简体中文](README.zh-CN.md)

A Linux workbench for AI agents: real virtual machines an agent can start in seconds, checkpoint, roll back, and hand over to you.

> **Early project.** This page lists only what is implemented and backed by evidence in this repository. Anything planned is marked as planned.

## The idea

An agent can design and build a Linux system on its own. What it lacks is a safe place to do it: a machine it can break and rewind, a way to boot what it built and look at the result, and a record of what happened. Sysemble aims to supply exactly those, and to leave the architecture to the agent.

## What works today

### Workspaces for agents

*Runs on Apple-silicon macOS, using Virtualization.framework.*

A workspace is a Linux virtual machine that the agent drives through the `sysemble` command.

| The agent can | With |
| --- | --- |
| Start a workspace with a repository mounted at `/work` | `sysemble env up` |
| Run a command, or a script step by step | `sysemble env exec`, `sysemble env run` |
| Save a checkpoint, return to one, or return to the start | `sysemble env checkpoint`, `env restore`, `env reset` |
| See what changed between two checkpoints | `sysemble env diff` |
| Follow and cancel background jobs | `sysemble job status`, `job logs`, `job wait`, `job cancel` |
| Read the record of every operation and check that it is intact | `sysemble history`, `sysemble history verify` |
| Stop, remove and clean up | `sysemble env down`, `env rm`, `env finish`, `sysemble gc` |

Measured on one Apple-silicon Mac ([acceptance record](docs/acceptance/M1.md)):

| Start a workspace | Short command (median) | Checkpoint (median) | Restore | Stop |
| --- | --- | --- | --- | --- |
| about 7.8 s | about 18 ms | about 260 ms | about 7 s | about 0.8 s |

The number of running workspaces and their memory are capped by a budget; a request over the budget is refused with `SYSEMBLE_BUDGET_EXCEEDED` instead of being squeezed in.

Evidence: [tools/e2e/runtime_real.sh](tools/e2e/runtime_real.sh) (end-to-end suite on a real VM, run by the pre-push hook on an Apple-silicon machine), [crates/sysemble-runtime/tests/](crates/sysemble-runtime/tests/), [docs/acceptance/M1.md](docs/acceptance/M1.md).

### You stay in control

A desktop app hosts the runtime and shows what needs you.

- **To do** comes first: a failed job, a workspace with a problem, a workspace you are holding.
- **Take over** a workspace and the agent's new changes are refused until you **hand back**; commands already running finish.
- **History** lists what the agent and you did, one sentence per operation.
- A menu-bar menu offers the same take over and hand back without opening the window.
- Chinese and English, light and dark, following the system.

Evidence: [docs/design/0007-app-interface.md](docs/design/0007-app-interface.md), [docs/acceptance/A-interface.md](docs/acceptance/A-interface.md). The hands-on checklist is in [docs/acceptance/M1.md](docs/acceptance/M1.md) §9.

### Reference builds

*Run in Linux CI (root, mmdebstrap, QEMU/OVMF).*

- `sysemble validate` and `sysemble plan` check a `buildspec.yaml` and produce a deterministic plan. Plans support Debian and Ubuntu bases; other bases are reported as unsupported.
- An x86_64 Debian disk image (GPT, ESP, GRUB, UEFI; qcow2 or raw) is built from a spec and booted in QEMU with assertions. CI covers a minimal system and an XFCE desktop.
- An x86_64 live ISO is built and booted from the optical drive with assertions.
- A headless installer goes from live ISO to a blank disk and boots from that disk. A text-mode installer has a smoke test with known timeout jitter.

Evidence: [.github/workflows/ci.yml](.github/workflows/ci.yml) (`boot-smoke`, `desktop-smoke`, `live-smoke`, `install-smoke`, `tui-install-smoke`), [docs/acceptance/](docs/acceptance/) (`P0*.md`).

## Try it

You need a Rust toolchain and either `jq` or `python3`. This local flow stops at a dry run; real builds and boot checks run in CI.

```bash
cargo test --workspace
cargo run -q -p sysemble-cli -- validate examples/debian-kde-dev.yaml
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/sysemble-plan.json
bash builders/debian/build.sh --plan /tmp/sysemble-plan.json --out /tmp/sysemble-out --dry-run
```

To bring up a workspace on an Apple-silicon Mac, follow [examples/env-basic](examples/env-basic/README.md).

## Known limits

- **Not a security boundary.** A workspace is a separate virtual machine, but that is not a guarantee against malicious code. The repository is mounted read-write by default, so work inside the workspace can change it.
- **A checkpoint covers the workspace disk, not the mounted repository.**
- **Verified in virtual machines only.** Built images boot in QEMU and workspaces run under Virtualization.framework. Nothing has been verified on physical hardware.
- **No formal signing.** The app and its helper are ad-hoc signed and not notarized; on another Mac the quarantine flag has to be cleared by hand.
- **The spec says more than the builder does.** The builder honours the base (`debian` only), the package list, the host name taken from `meta.name`, and the output format. Users, locale, services, kernel parameters, security settings and several other fields are not applied yet. The output architecture follows the machine that runs the builder (x86_64 in CI).
- **The reference build still needs the source tree.** The app carries its own runtime, image, command-line tool and helper, but the reference build falls back to `builders/` in the repository.
- **File groups on `/work`.** On macOS, a file created in the workspace comes back owned by the host user, with the group of the repository folder.
- **`env diff` and identical timestamps.** A rewrite with the same size and modification time is still found through the change time. Only when that is unchanged too does the default comparison miss it; use `env diff --full` then.

## Planned

Not implemented yet. The plan of record is [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md); the architectural choices are in [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md).

- **Proving ground.** Boot a system the agent built, check it, and keep the evidence.
- **Scale and fault injection.**

## Repository layout

| Directory | Contents |
| --- | --- |
| `docs/` | Design decisions, plans, acceptance records (written in Chinese) |
| `spec/` | JSON Schemas for build specs and workspace files |
| `examples/` | Runnable examples |
| `crates/` | Rust workspace: command-line tool, core model, runtime |
| `builders/` | Debian builder and installer assets |
| `engine/` | Engine image, workspace image, guest scripts, macOS helper |
| `apps/desktop/` | Desktop app |
| `tools/` | Validation, boot and install checks, end-to-end suite |
| `tests/` | Black-box acceptance suite |

## License

MIT. See [LICENSE](LICENSE).
