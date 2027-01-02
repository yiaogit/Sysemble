# Sysemble

**English** · [Español](README.es.md) · [简体中文](README.zh-CN.md)

**Your agent says it works. Sysemble verifies.**

A Linux workbench for coding agents, on your own computer. Sandboxes give an agent a box to run code in; Sysemble gives it a bench: build a Linux system, boot it as separate machines, cut the power mid-write, pull the network cable, rewind in seconds — then get a verdict from a sealed machine the agent can't enter, with proof that somebody else can check without installing it.

For development, testing and verification that needs a whole machine — its own kernel, disks and network — not just a process. Linux guests only, for now. It runs on Apple-silicon Macs, and on [x86_64 Linux computers with KVM](#on-a-linux-computer), which is newer and has been tried less.

![License: MIT](https://img.shields.io/badge/license-MIT-blue) ![Runs on: Apple-silicon Macs and x86_64 Linux](https://img.shields.io/badge/runs%20on-Apple--silicon%20Macs%20%7C%20x86__64%20Linux-555) ![Local: no account, no cloud](https://img.shields.io/badge/local-no%20account%2C%20no%20cloud-555) ![Status: early project](https://img.shields.io/badge/status-early%20project-orange)

> **Early project.** This page lists only what is implemented and backed by evidence in this repository. Anything planned is marked as planned.

## Why

A coding agent can write a Linux system, a service or a data migration on its own. What it lacks is a place to find out whether the result really works: a machine it can break and rewind, a way to boot what it built and break that on purpose, a judge it cannot talk round, and a record of what happened. Sysemble supplies those on your own computer, and leaves the architecture to the agent.

## What an agent can do

| | The agent can | Starting with |
| --- | --- | --- |
| **Work** | Get a Linux virtual machine of its own in about 8 s, with your repository at `/work`; run commands and scripts, follow background jobs | `sysemble env up`, `env exec`, `job wait` |
| **Rewind** | Save a checkpoint in under half a second, go back to it in about 7 s, and see what changed since | `env checkpoint`, `env restore`, `env diff` |
| **Boot** | Boot the disk image it built — x86_64 or arm64 — follow its boot stages, read its serial console and screen, type into it, run commands in it, copy files in and out | `target up`, `target wait`, `target ui`, `target exec` |
| **Look** | Go through 29 rules on the disk of the system it built, without starting it: open accounts, programs that cannot start, keys left behind, weak settings; each pass is proven on that very disk | `audit`, `audit --draft` |
| **Break** | Put up to 8 targets on networks with no route out; cut a target's power, pull its cable, add delay and loss, make its disk fail writes, squeeze its memory, set its clock | `net create`, `target link`, `target fault`, checks |
| **Prove** | Write a check, run it as a self-test, then have it judged in a sealed machine that leaves tamper-evident evidence; run it over a matrix of settings, or bisect commits with it | `check run`, `verify`, `evidence verify`, `bisect` |
| **Back it up** | Show that the work made the difference and that the check could have failed; state what it claims to have done; export a report that others can verify | `verify compare`, `verify probe`, `claim add`, `evidence export` |
| **Hand over** | Wait for your approval where you asked for one, ask you to review a checkpoint, stop when you take over | `job wait`, `review request` |

## What it is for

Each use says whether it has been accepted as a scenario on a real machine in this repository, or whether the capability is there but the scenario has not been accepted as such.

| Use | Status |
| --- | --- |
| Check that a server's data migration survives losing power halfway through an upgrade, while a client's cable is pulled | Accepted ([M3](docs/acceptance/A-m3-milestone.md), item 9) |
| Find the commit that broke a system: each commit is built in the workspace and judged in a sealed machine | Accepted ([M3](docs/acceptance/A-m3-milestone.md), item 11) |
| Show that a program keeps what it flushed to disk when the power is cut | Accepted, 20 times out of 20 ([M2](docs/acceptance/M2-9-acceptance.md)) |
| See how two machines behave under delay, packet loss and a pulled cable | Accepted ([M3](docs/acceptance/A-m3-milestone.md), items 3–4) |
| See how software copes with disk write errors, memory pressure and a clock that jumps | Accepted ([M3](docs/acceptance/A-m3-milestone.md), items 5–7) |
| Run one check over combinations of settings, such as memory × firmware | Accepted ([M3](docs/acceptance/A-m3-milestone.md), item 10) |
| Boot a distribution's cloud image, follow it to the login prompt and read its screen exactly | Accepted ([M2](docs/acceptance/M2-9-acceptance.md)) |
| Check a built system against a minimal baseline: login prompt, listening ports, world-writable directories | Accepted ([M4a](docs/acceptance/A-m4a-milestone.md), item 9) |
| Try a risky change and roll the whole machine back in seconds | Accepted ([M1](docs/acceptance/M1.md)) |
| Ask a person to review a checkpoint, with both verdicts and the last screens side by side | Accepted ([M4a](docs/acceptance/A-m4a-milestone.md), items 6–7) |
| Boot an arm64 cloud image as a virtual machine beside the workspace and work in it over SSH | Accepted on one Mac with one Debian image ([MP](docs/plan/MP-contract.md)) |
| Tell whether an agent's change made a machine meet a requirement, or whether it met it all along | Accepted on one Mac ([record](docs/acceptance/MC-real-machine.md), R760–R771) |
| Check a hardened server against six security requirements, each check shown to notice its own planted defect | Accepted on one Mac with one Debian image ([record](docs/acceptance/MC-real-machine.md), R790–R799 and R840–R846) |
| Work without a network, and run a verdict again from its exported evidence | Accepted on one Mac, in a second home directory rather than on a second computer ([record](docs/acceptance/MC-real-machine.md), R800–R809) |
| Look at the disk of a system that is being built, without starting it: accounts, rights, keys, what starts by itself, settings, how the kernel was built | Accepted on one Mac ([record](docs/acceptance/AU-real-machine.md)) and one Linux computer ([record](docs/acceptance/AU-linux-machine.md)); tried on the images of 14 systems: eight it was written with and six opened only afterwards, where between 7 and 27 of the 29 rules gave a proven answer at first sight. What these looks turned up has been mended with the help of four more systems, but no unknown system has been looked at since: [the test planned for this](docs/plan/generality-test.md) is still to come |
| Run a project's build and tests in a clean Linux machine that can be thrown away | Possible, not accepted as a scenario |
| Boot and debug kernels, init systems, bootloaders or installers the agent built | Possible, not accepted as a scenario |
| Reproduce a bug report on a fresh machine and hand over evidence of what happened | Possible, not accepted as a scenario |

## Connect your agent

Agents drive Sysemble through the `sysemble` command; every command that talks to the runtime takes `--json`, as do `validate`, `plan`, `version`, `skill`, `config` and `doctor`; `stages` and `help` do not output JSON. It speaks English by default; `sysemble config set language zh` (or `--lang zh`, or `SYSEMBLE_LANG=zh`) switches the guide, the help and the messages to Chinese, while commands, fields and codes stay the same. `sysemble skill` prints a guide that matches the installed version: which commands to reach for in which situation, how to call them economically, and every method with its parameters, results and error codes.

The desktop app links `sysemble` into `~/.local/bin` and installs an entry skill ([skills/sysemble/SKILL.md](skills/sysemble/SKILL.md)) for an agent whose settings folder it finds. For any other agent, add these lines to its instructions:

```text
For work that needs a whole Linux machine rather than a process (building or
booting a system, testing it through power cuts, network faults or disk errors,
rolling back, or producing a verdict with evidence), use Sysemble. Before the
first Sysemble command in a task, run `sysemble skill` and follow its output.
```

## Get it

[Version 0.1.0](https://github.com/yiaogit/Sysemble/releases/tag/v0.1.0) is the first one to download. The workspace image, the runtime, the command line and the machines that judge and look are all in it, so nothing has to be built or fetched afterwards.

- **A Mac with Apple silicon, macOS 14 or later.** Unpack `Sysemble-0.1.0-macos-arm64.zip`, move `Sysemble.app` to *Applications* and open it. Apple has not notarized it, so macOS refuses it the first time; allow it under *System Settings → Privacy & Security → Open Anyway*. It has been used on the one Mac it was built on, not yet on a second one.
- **An x86_64 Linux computer with KVM.** `sudo apt install ./sysemble_0.1.0_amd64.deb` on Debian 13 and Ubuntu 26.04, `sudo pacman -U sysemble-0.1.0-1-x86_64.pkg.tar.zst` on Arch. What it needs, and what has been tried there, is [below](#on-a-linux-computer).

`SHA256SUMS` on the same page has the digests of what is there. None of the packages is signed.

## Try it from the source

You need a Rust toolchain and either `jq` or `python3`. This local flow stops at a dry run; real builds and boot checks run in CI.

```bash
cargo test --workspace
cargo run -q -p sysemble-cli -- validate examples/debian-kde-dev.yaml
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/sysemble-plan.json
bash builders/debian/build.sh --plan /tmp/sysemble-plan.json --out /tmp/sysemble-out --dry-run
```

To bring up a workspace on an Apple-silicon Mac, follow [examples/env-basic](examples/env-basic/README.md).

## On a Linux computer

Sysemble also runs on an x86_64 Linux computer with KVM. This is newer than the Mac side and has been tried on far less, so this section says what has been tried and what is missing. There is no version for arm64 Linux computers, and none that works without KVM.

**What it needs.** `/dev/kvm` open to your user, QEMU, `virtiofsd` 1.13 or later, `passt`, OVMF firmware and OpenSSH; the package names the programs as its dependencies. The `.deb` is for Debian 13 or later and Ubuntu 26.04 or later; the `virtiofsd` of Ubuntu 24.04 is too old. A filesystem that can share blocks, such as btrfs, makes a checkpoint quick and small; on ext4 each one is a full copy of what the disk holds.

**Installing.** Take the package from [the release](https://github.com/yiaogit/Sysemble/releases/tag/v0.1.0). To build it yourself you need a Rust toolchain, Docker (or podman with its `docker` command), `zstd` and the development files of GTK 3, WebKitGTK 4.1, librsvg and OpenSSL:

```bash
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
cargo fetch --locked
bash tools/build-guest.sh --arch x86_64
bash engine/vm/image/build-image.sh
bash engine/vm/bundle/build-bundle.sh
bash engine/vm/checker/build-checker.sh
bash engine/vm/reader/build-reader.sh
bash engine/vm/bundle/package-linux.sh --build --out target/linux/tree
bash engine/vm/bundle/pack-linux.sh arch target/linux/tree target/linux
sudo pacman -U target/linux/sysemble-*.pkg.tar.zst
```

For Debian and Ubuntu, write `deb` instead of `arch` and install with `sudo apt install ./target/linux/sysemble_*_amd64.deb`. Then open Sysemble from the menu, or run `sysemble env up`, which starts the app in the background. The first start unpacks the workspace image (15 s here). `sysemble doctor` names whatever is missing. The package also has `sysemble-verify`, which checks exported evidence and [works by itself](crates/sysemble-verify/README.md). CI makes both packages on every push, without a workspace image in them; the image was built on the laptop below. The whole list has not been run in one go on a fresh computer.

**What has been tried.**

| System | What was done |
| --- | --- |
| CachyOS (based on Arch) on a laptop, btrfs, Hyprland desktop on Wayland | The whole default run of the real-machine suite: 280 checks passed, none failed, 22 skipped ([record](docs/acceptance/LX-real-machine.md)). The package installed and used on the desktop: window, terminal, a machine's own window, notifications, password dialog ([record](docs/experiments/2026-12-26-lx25-installed-on-a-desktop.md)) |
| Debian 13 and Arch, clean containers | The package installs, the app starts on a virtual screen, and removal leaves nothing behind; no workspace was started (CI, every push) |
| Debian 13, Ubuntu 26.04 and Arch, clean containers on that laptop | The packages of 0.1.0: installed, a workspace started, a disk built in it and looked at, a sealed verdict, all removed again with nothing of the package left ([record](docs/experiments/2027-01-02-lx26-release-packages.md)) |
| Ubuntu 26.04, clean minimal system | Like the row about CI, once ([record](docs/experiments/2026-12-26-lx23-app-from-its-tree.md)) |
| Ubuntu 24.04 in a virtual machine, ext4 | Works once `virtiofsd` is replaced by 1.13; checkpoints took 1.4 s and missed the suite's limit of 0.5 s ([record](docs/experiments/2026-12-25-lx17-ubuntu.md)) |
| Not tried | Any other distribution installed on a computer, any with SELinux such as Fedora, the GNOME and KDE desktops, two screens, an input method in a machine's window |

**What the Mac has and Linux does not.**

- **Credentials.** None can be registered, so none can be attached to a workspace. Once you are logged in, the usual place for secrets on a Linux desktop gives them to any program of yours without asking, an agent included.
- **Suspend and resume.** A machine's memory cannot be saved; stop the machine and start it from its disk.
- **Sound.** Machines have none.
- **Reading text off a picture.** The text console of an emulated target is read exactly, as on a Mac. A graphical screen can be looked at and compared, but not read: on a peer target a check that waits for text on the screen is refused, and on an emulated target one that needs such text is inconclusive.
- **arm64 machines beside the workspace.** Peer targets and install discs have to be x86_64, as those on a Mac have to be arm64. A workspace image made for one does not start on the other.
- **An icon in the menu bar.** Closing the window leaves the app running; opening Sysemble again brings the window back, and *Quit* is in the window's own menu.
- **Touch ID.** Decisions that need you go through polkit, which asks for your login password in your desktop's own dialog. That takes the installed package and a desktop that runs a polkit agent; without them those decisions are refused.

**Measured on that laptop** (Core Ultra 5 135U, 15 GiB, btrfs; one run):

| Start a workspace | Short command (median) | Checkpoint (median) | Restore | Stop |
| --- | --- | --- | --- | --- |
| 6.2 s | 30 ms | 0.31 s | 7.6 s | 0.9 s |

How it is built is in [design 0037](docs/design/0037-linux-host.md).

## How it fits together

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/architecture.en.dark.svg">
  <img src="docs/assets/readme/architecture.en.light.svg" alt="Diagram: the agent's sysemble command and your desktop app reach one runtime hosted inside the app; the runtime starts one helper process per virtual machine; the workspace is a Linux virtual machine where the agent builds and boots its systems as targets; a sealed machine the agent cannot enter runs the same checks and keeps the evidence.">
</picture>

The agent's `sysemble` command and your desktop app reach the same runtime, so both see the same workspaces, jobs and record. Each virtual machine is held by its own helper process. In its workspace the agent builds a system and boots it as a *target*; a sealed machine that the agent cannot enter runs the same checks again and keeps the evidence of what it saw.

## In detail

*Runs on Apple-silicon macOS, using Virtualization.framework, and on x86_64 Linux, using QEMU with KVM. The text below was written on a Mac, and its figures were measured there; [On a Linux computer](#on-a-linux-computer) lists what Linux does not have.*

### Workspaces for agents

A workspace is a Linux virtual machine that the agent drives through the `sysemble` command.

| The agent can | With |
| --- | --- |
| Start a workspace with a repository mounted at `/work` | `sysemble env up` |
| Run a command, or a script step by step | `sysemble env exec`, `sysemble env run` |
| Save a checkpoint, return to one, or return to the start | `sysemble env checkpoint`, `env restore`, `env reset` |
| See what changed since a checkpoint | `sysemble env diff` |
| Follow and cancel background jobs | `sysemble job status`, `job logs`, `job wait`, `job cancel` |
| Read the record of every request except read-only ones, and check that its chain is unbroken | `sysemble history`, `sysemble history verify` |
| Stop, remove and clean up | `sysemble env down`, `env rm`, `env finish`, `sysemble gc` |

Measured on one Apple-silicon Mac ([acceptance record](docs/acceptance/M1.md)):

| Start a workspace | Short command (median) | Checkpoint (median) | Restore | Stop |
| --- | --- | --- | --- | --- |
| about 7.8 s | about 18 ms | about 0.26–0.4 s | about 7 s | about 0.8 s |

The number of running workspaces and their memory are capped by a budget; a request over the budget is refused with `SYSEMBLE_BUDGET_EXCEEDED` instead of being squeezed in.

A checkpoint is a clone of the workspace disk (copy-on-write on APFS), taken while the filesystem is frozen and the machine is paused for a moment.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/checkpoints.en.dark.svg">
  <img src="docs/assets/readme/checkpoints.en.light.svg" alt="Diagram: a workspace disk over time with two checkpoints, a failure and a restore; and the steps of taking a checkpoint: freeze the filesystem, pause the machine, clone the disk.">
</picture>

Evidence: [tools/e2e/runtime_real.sh](tools/e2e/runtime_real.sh) (end-to-end suite on a real VM, run by the pre-push hook on an Apple-silicon machine), [crates/sysemble-runtime/tests/](crates/sysemble-runtime/tests/), [docs/acceptance/M1.md](docs/acceptance/M1.md).

### Booting what the agent built

Inside its workspace the agent boots the disk image it built as a **target**: an x86_64 or arm64 machine emulated in the workspace, described by a short `target.yaml` (the image, extra disks, memory, how to log in).

| The agent can | With |
| --- | --- |
| Start, stop and see how far a target has booted (firmware, bootloader, kernel, init, login) | `sysemble target up`, `target down`, `target status`, `target wait` |
| Read the serial console and the screen (as text, or as a picture) | `sysemble target serial`, `target ui`, `target frame` |
| Type into it, run commands in it, copy files in and out | `sysemble target input`, `target exec`, `target copy` |
| Save the target's disks, put them back, and see what changed | `sysemble target checkpoint`, `target restore`, `target diff` |

Reading the screen as text took a median of 96 ms in text mode and 280 ms in graphical mode ([M2 acceptance](docs/acceptance/M2-9-acceptance.md)).

**Peer targets.** A target defined with `backend: peer` is not emulated: the helper runs it as an arm64 virtual machine beside the workspace, booting a raw disk image through EFI (a distribution's arm64 cloud image, for example). Starting and stopping it, following its boot, its screen and serial console, typing and pointing all work with the same commands. With `network: ssh`, the default, it gets one network card on which only SSH from the runtime comes in: `target exec` and `target copy` work with a key or a password, and nothing the target sends out gets anywhere; with `network: none` it has no card. On one Mac a Debian 13 cloud image showed its login prompt about 6 s after `target up`, and 32 MiB went in and out in 0.4 s each way ([contract and implementation notes](docs/plan/MP-contract.md)). A `check/v1` check can now be self-tested and given a sealed verdict on it ([second package contract](docs/plan/MP2-contract.md)); the verdict's peer machine has no network card, or, when the check goes into it (`copy`, `assert exec`, `assert file_sha256`), one that leads only to a second sealed machine holding the SSH client ([contract](docs/plan/MP2b-contract.md)).

### Checks, verdicts and evidence

A **check** is a short YAML file of steps: boot, wait for a stage or a line of text, assert on a command's output, the serial log or the screen, cut the power. It always ends in one of three results: pass, fail, or *no conclusion* — the last when the tool could not find out, so that a check never passes by accident.

- `sysemble check run` runs it in the workspace, as a self-test the agent can watch.
- `sysemble verify` runs the same file in a **sealed machine** that the agent cannot enter: the host copies the inputs from the shared folder itself and records their digests, starts a machine for this one job, runs the steps, and destroys the machine. The agent sees only the job's status and the results of finished steps.
- Each verdict of `verify` leaves an **evidence** directory — the check and target definitions, the digests of every input, each step's result, serial logs and screen frames — whose digest is written into the operation record. `sysemble evidence verify` finds any later change to it. (This is protection by detection, not prevention; see the limits below.)
- `sysemble env tree` shows which checkpoint each of these verdicts was taken on.

A verdict is only as strong as its check. Two things keep a weakened check from passing unnoticed: `--baseline minimal` adds checks the agent did not write (see below), and when the agent asks you to review a checkpoint, the comparison flags a check that changed or has fewer assertions than before.

Cutting the power of a target while it was writing and booting it again kept every write it had flushed to disk, 20 times out of 20; the fixed cost of a verdict, on top of the check itself, is about 23 s ([M2 acceptance](docs/acceptance/M2-9-acceptance.md)).

### Verdicts with a control

A check that passes proves little if it would have passed anyway. These four answer what a pass alone leaves open.

- **Did the work make the difference?** `sysemble verify compare` judges the same check on the state before the work and on the state after it: `caused`, `already_true`, `regressed` or `refuted`. It works for checks that judge the workspace's own state (`backend: workspace`): a copy of the checkpoint's disk is started in a sealed machine that only the runtime can reach.
- **Could the check have failed?** `sysemble verify probe` makes a known defect in a sealed copy and runs the check again. A check that still passes does not notice that defect, and is reported as such. Your workspace is not touched.
- **What does the agent say it did?** `sysemble claim add` records a claim and names the check that can prove it; `claim list` shows what the evidence says about each one now.
- **Has a person read the check?** You confirm a check's exact text in the app. Until then a claim that it supports is listed as `unconfirmed_check`, and any edit ends the confirmation.

The repository has six **security checks** to start from ([checks/baseline](checks/baseline/README.md)): packet filter after a power cut, declared TCP ports, SSH by key only, privileged programs, failed services after a reboot, and the audit log when the disk is full. Each comes with the defect that it has to notice. `assert probe` adds a look from outside, from the machine that does the checking, and `sbom` records what is installed in the judged machine.

### Looking at a system's disk from outside

`sysemble audit <disk>` reads the disk of a system without starting it, so it also works on one that is half finished and has no package manager. A small machine without a network card mounts a copy read-only and goes through 29 rules; no program on the disk is run.

- **The rules go by what the kernel and common file formats define**, not by which distribution it is: accounts without a password, programs that make their caller root, files everybody can change, private keys, programs that cannot start, shells handed out at boot, the settings of SSH, how the kernel was built and what it is told. `sysemble audit --rules` lists them, with the numbers of the published requirements each has to do with.
- **A pass has to be earned on this very disk.** Defects of the rule's kind are planted in a copy of it first. A rule that does not notice all of them, or was not examined, gives no answer. The report says what was planted and how much was noticed.
- **What cannot be told is said.** A rule passes, fails, does not apply or has no answer, and the report names what was not looked at.
- **What is meant is for the maker to say.** A declaration (`system.yaml`; `--draft` writes a first one from the disk, for a person to read) names the accounts, ports and privileged programs there should be. What is not in it is a finding; what somebody has looked at is accepted in it, with a reason.
- An `audit` step in a check makes the look part of a sealed verdict, with the report in its evidence.

It never says that a system is secure or meets a standard. What the method can show and where it ends is argued in [design 0039](docs/design/0039-method.md); what has spoken against it so far, and what was changed for it, is in [the ledger](docs/method/README.md).

### Evidence that travels

- `sysemble evidence export` writes a report that opens in any browser (English, Spanish or Chinese), the original records, the piece of history that covers the verdict and a list of digests; JUnit and SARIF on request. `sysemble evidence sign` signs it with your own SSH key once you approve it in the app.
- The reader does not need Sysemble. `shasum` and `ssh-keygen` can check the bundle, and `sysemble-verify`, a separate small program built from this repository, checks all of it and says what does not match.
- `sysemble verify replay` runs an exported verdict again on another installation, from an exported checkpoint or image, and compares the results.
- With `sysemble config set offline true` a workspace that asks for a network is refused, and images come in as files (`sysemble image import`). In the real-machine run the whole runtime was kept in a macOS sandbox that denies outbound connections; it started a workspace, gave a verdict, exported it and ran it again.

Evidence: [docs/acceptance/MC-real-machine.md](docs/acceptance/MC-real-machine.md) (what ran on a real machine, what failed first, what has not been tried), [docs/plan/MC-contract.md](docs/plan/MC-contract.md), designs [0032](docs/design/0032-evidence-out.md)–[0036](docs/design/0036-software-inventory.md).

### Scale and faults

A check can describe a small system rather than one machine.

- **Several targets** — up to 8 in a workspace or a sealed machine — addressed by name, on **named networks** that have no route out. In a self-test the workspace itself can join a network.
- **Link faults** on one interface of one target: delay, jitter and loss, in either direction or both; pulling the cable (the system sees the link go down) versus dropping every packet (it does not). On one Mac a 100 ms delay added about 100 ms to a round trip one way and about 200 ms both ways; setting it took about 0.1 s.
- **Write errors** on a target's disk, **memory pressure** through the balloon, and a **clock** that runs like a battery-backed one and can be set while the target is off. A fault that could not be brought about makes the step *no conclusion* rather than letting the check pass.
- **Port assertions** (open or closed), and **power cuts** of one target while the others keep running.
- **A matrix**: one check over combinations of target settings (for example memory × firmware); with `verify` every cell is a verdict with its own evidence (with `check run` the cells are self-tests), and a cell that does not fit the memory budget is recorded as such.
- **Bisection**: `sysemble bisect` takes a good and a bad commit of the repository, a build command and a check, and walks the first-parent line between them. Each step is checked out cleanly and built in the workspace, then judged in a sealed machine, with its own evidence; the result names the first bad commit, or says why it cannot.
- **History**: evidence can be listed by workspace, image, check, result, time and job; the index behind it is derived and rebuilt from the record when it is missing or damaged.

The acceptance scenario of this milestone: two targets, a client that keeps writing and a server that is upgraded; the server loses power in the middle of its data migration while the client's cable is pulled; both come back and the check asserts the new version and that every acknowledged write survived. It passes with the right migration and fails with a broken one; bisection over eight commits finds the commit that broke it.

Evidence: [docs/plan/M3-contract.md](docs/plan/M3-contract.md) (§N14, the acceptance items), [docs/acceptance/A-m3-milestone.md](docs/acceptance/A-m3-milestone.md), [tools/e2e/lib/m3_segment.sh](tools/e2e/lib/m3_segment.sh) (the real-machine checks).

### You stay in control

A desktop app hosts the runtime and shows what needs you.

- **To do** comes first: requests waiting for your approval, checkpoints the agent asked you to look at, then a failed job, a workspace with a problem, a workspace you are holding.
- **Approval points.** Removing a workspace, starting one with network access, attaching a credential, and opening a port of your Mac can each be made to wait for you (the last two wait by default). The request waits as a job until you approve or deny it in the app, with a note if you like, or until it expires after a time you set. The rules change only in the app; if their file is changed outside it, every gate that can be switched off is on again and To do says so.
- **Review.** The agent can ask you to look at a checkpoint. The comparison puts it next to the last one you confirmed: what was done in between, both verdicts, the last screen of each, and which of eight rules hit (for example fewer assertions than before, or a changed check). You confirm or reject it; the decision shows in `sysemble env tree` and in the summary.
- **Credentials.** You register an access token or an SSH key in the app; the value is kept in the macOS keychain. Attached to a workspace, a key is offered through an SSH agent and a token through a git credential helper, and neither is written to the workspace disk. A credential never passes through the agent's requests and answers or into any record the tool writes, and wherever a token's value would appear in what the tool hands out (an answer, an event, a job log, the record, evidence) it is replaced by `[credential:<name>]`. This is not the same as the agent being unable to get it: the agent is root in its workspace, so while a credential is attached it can use the key to sign anything and can read a token at the moment it is used. That is why attaching one waits for you by default.
- **Baselines.** `sysemble verify --baseline minimal` runs the checks the app ships next to the agent's own: the login prompt within 300 s, nothing listening outside the loopback address except SSH, no world-writable directory without the sticky bit. Every deviation is listed, and only you can waive one, for that verdict only.
- **Take over** a workspace and the agent's new changes are refused until you **hand back**; commands already running finish.
- **Use the machine yourself.** After taking over, open the workspace or a peer target in a native window: keyboard and mouse go into it, it scales and goes full screen, and one menu item types the text of your clipboard into it (up to 600 characters of a US keyboard; text with line breaks asks first). The window closes when you hand back ([acceptance record](docs/acceptance/MV-on-screen.md)).
- **Open a port.** A server in a workspace or a peer target can be reached at a port of `127.0.0.1` on your Mac, and from nowhere else. You open one in the app; the agent asks with `sysemble env forward`, which waits for you by default. It closes when the machine stops, when you hand back and when the runtime ends, and none opens again by itself ([real-machine record](docs/acceptance/NW-real-machine.md)). The first time, macOS asks whether the app may find devices on your local network: those devices are its own virtual machines.
- **Suspend and resume.** Put a machine you have taken over aside with its memory: the Mac has that memory back, and later the same programs go on where they were. In our run a workspace took 1.5 s to put away and 2 s to be back; ten times in a row worked. Only you can do it, in the app, for a workspace with a display and for peer targets, and only while the screen of the Mac is unlocked. After an update of macOS or Sysemble it cannot go on: you drop the memory and start from the disk ([record](docs/experiments/2026-12-25-s31-s37-suspend.md)).
- **Install a system from a disc.** Point the app at an installer ISO of your own: a machine starts from it on a new disk, you install in its window, and the result becomes an image that target definitions name as `local:<name>`, the agent's too. Disks and USB stick images can be added, and disks can grow. The installation machine has no network card, so the disc has to be a complete installer for arm64; the agent cannot see or steer it. Our automatic run installed Debian 13 in about a minute ([record](docs/experiments/2026-12-25-s39-install-from-disc.md)).
- **A way out and sound, where asked for.** A peer target whose definition says `outbound: true` gets a second network card that reaches the internet; every start of it asks you, also when the approval for network access is switched off. A machine with a display can have sound output, no microphone. The machine that gives a sealed verdict has neither.
- **Machines** shows one page for each machine: its picture, who is in control, and its own timeline. What the agent says and what a sealed verdict shows are marked differently everywhere.
- **Records** puts verdicts and recorded requests of all machines in one list that can be filtered; a verdict opens on its steps, screen frames and serial log.
- Approving a waiver, registering a credential and loosening the rules first ask macOS to verify the owner of the Mac (Touch ID or the login password).
- Notifications for new requests and failed jobs; the menu bar shows how many things wait for you and offers take over and hand back without opening the window.
- Chinese and English, light and dark, following the system.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/control.en.dark.svg">
  <img src="docs/assets/readme/control.en.light.svg" alt="Diagram: a workspace is controlled by the agent or by you, and taking over and handing back happen only in the app; every request except read-only ones is one line in a record whose lines are chained by digest.">
</picture>

Evidence: [docs/design/0007-app-interface.md](docs/design/0007-app-interface.md), [docs/plan/M4-contract.md](docs/plan/M4-contract.md) (Q15, the acceptance items), [docs/acceptance/A-m4a-milestone.md](docs/acceptance/A-m4a-milestone.md), [tools/e2e/lib/m4_segment.sh](tools/e2e/lib/m4_segment.sh) (the real-machine checks). The hands-on checklists are in [docs/acceptance/M1.md](docs/acceptance/M1.md) §9 and in part 3 of the M4a record.

### Reference builds

*Run in Linux CI (root, mmdebstrap, QEMU/OVMF).*

- `sysemble validate` and `sysemble plan` check a `buildspec.yaml` and produce a deterministic plan. Plans support Debian and Ubuntu bases; other bases are reported as unsupported.
- An x86_64 Debian disk image (GPT, ESP, GRUB, UEFI; qcow2 or raw) is built from a spec and booted in QEMU with assertions. CI covers a minimal system and an XFCE desktop.
- An x86_64 live ISO is built and booted from the optical drive with assertions.
- A headless installer goes from live ISO to a blank disk and boots from that disk. A text-mode installer has a smoke test with known timeout jitter.

Evidence: [.github/workflows/ci.yml](.github/workflows/ci.yml) (`boot-smoke`, `desktop-smoke`, `live-smoke`, `install-smoke`, `tui-install-smoke`), [docs/acceptance/](docs/acceptance/) (`P0*.md`).

## When something else fits better

Sysemble is a whole virtual machine on one computer. That is the wrong shape for some work:

- **The code only needs a process and a filesystem** — a test suite, a linter, a web app. A container or a cloud sandbox starts faster and needs less memory.
- **Agents should run away from your computer**, many at once, or for other people. Use a cloud sandbox: Sysemble runs only on your own computer, and the number of its workspaces is capped by a memory budget.
- **You need macOS, Windows or Android guests.** Sysemble's guests are Linux; a general virtual-machine manager fits better.

Sysemble is for the work in between: what the agent makes is a system, or runs on one, and the question is whether it survives booting, crashing and a bad network — answered with evidence you can check.

## Known limits

- **Not a security boundary.** A workspace is a separate virtual machine, but that is not a guarantee against malicious code. The repository is mounted read-write by default, so work inside the workspace can change it.
- **A self-test leaves no evidence.** `check run` reports its result in the job only; evidence comes from `verify`, and from the matrices and bisections built on it.
- **Evidence shows changes; it does not prevent them.** Evidence and the record are chained by digest, so a change is detected, but someone with access to your user account can still delete or rewrite them. Stronger protection is planned.
- **A checkpoint covers the workspace disk, not the mounted repository.**
- **Targets are emulated, except peer targets.** A target is an x86_64 or arm64 machine emulated in software inside the workspace (or the sealed machine), so it is much slower than the host: the test cloud image took about 30 s to reach its login prompt ([M2 acceptance](docs/acceptance/M2-9-acceptance.md)).
- **Peer target verdicts.** Only the architecture of the host (arm64 on a Mac, x86_64 on Linux), booted from a raw disk image with an EFI partition; at most two per workspace, inside the same memory budget. A `check/v1` check can be self-tested (`check run`) and given a sealed verdict (`verify`, without `baseline`). Not yet: `check/v2`, matrices, bisection, baselines, `assert text`. A sealed verdict's `copy`, `assert exec`, `assert file_sha256` and `assert probe` (the checker machine's look from outside at a named TCP port, or at whether SSH takes passwords; not in a self-test) need the image of the checker machine (built by `engine/vm/checker/build-checker.sh`) and 512 MiB more ([real-machine record](docs/acceptance/MC-real-machine.md)). Known limits: a verdict has no way out to a network; evidence with `environment: virtualized` reproduces only on a peer virtual machine, and recognition can differ across host system versions. No checkpoints; no fault injection other than `check/v1`'s `power_cut`, and no text buffer: the screen is read by recognition. SSH into one needs the image to take its address by DHCP and the workspace to be running, and its host key is not checked (as for emulated targets). Verified on one Mac with one Debian cloud image. On the real machine, a sealed verdict's fixed overhead, apart from the target's own boot and the check's steps, is about 0.2–0.5 s; taking the 3 GiB verdict image into the artifact store took about 6.0 s and scales with the image size ([MP2 contract, §4](docs/plan/MP2-contract.md#4-先验证的事s35在这台-mac-上做第一包的真机套件就在这里跑过)).
- **A comparison covers the workspace only.** The disks of targets are not in the workspace's checkpoints, so checks that judge a target have no before and after. `caused` means that this check went from failing to passing between the two states; it does not say who or what did it.
- **The judged machine answers with its own programs.** The seal keeps the agent out while a verdict runs. It cannot tell whether a disk the agent prepared holds programs that lie.
- **Whoever builds usually sets the questions too.** The check and the declaration are mostly written by the agent that builds the system. A verdict vouches for how things were looked at, not for whether enough was asked: a finding that the declaration accepts is still listed in the report, but no longer makes the outcome a fail ([record](docs/experiments/2027-01-02-who-writes-the-check.md)). Read both files before you rely on a pass.
- **The app shows the machine's own screen.** Where a device has its interface on a web page, the app does not show that page: while the machine runs, forward the port from its menu and open it in a browser. A sealed verdict shows no picture while it runs either.
- **Tried on little so far.** The checks above ran on one Mac and one Linux laptop, with one Debian image on each; inventories were taken from Debian there, and from Fedora, Arch and Alpine only in containers; no bundle has been replayed on a second computer.
- **Looking at a disk sees what is on the disk.** It is made to find what was forgotten or set up wrongly, not a back door that somebody hides on purpose. Passwords and tokens in files are not looked for, nor programs with published vulnerabilities, and what the initial memory disk does is not read. A system that makes its root at the first start, like Flatcar, cannot be read, and the report says so.
- **Installing from a disc was tried with one system.** It was Debian 13 for arm64: with its answers built in and nobody at the window, and step by step in the window with the text installer ([record](docs/acceptance/MV-in-the-app.md)). Other systems and graphical installers have not been tried. A very small system may take no notice of the power button; the app then says so and leaves the machine running.
- **The window does not change the guest's resolution.** The picture is scaled. It shows at most about 29 pictures a second.
- **Stopping a workspace cuts the power of its targets.** They and their networks stay registered and start again with `sysemble target up`, but what they had not written to disk is lost.
- **The tool does not configure targets.** Named networks have no DHCP and no route out; the system under test sets its own addresses.
- **Bisection follows the first parent only**, at most 64 verdicts and 10 000 candidates; the cells of a matrix run one after another.
- **Verified in virtual machines only.** Built images boot in QEMU and workspaces run under Virtualization.framework, or under KVM on Linux. Nothing has been verified on physical hardware.
- **No formal signing.** The app and its helper are ad-hoc signed and not notarized; on another Mac the quarantine flag has to be cleared by hand. The Linux packages are not signed.
- **The owner check is the app's word.** The runtime records that the app said it verified the owner of the Mac; it cannot check that itself, since both run in the same process.
- **Masking sees only the exact value.** A token's value is replaced where it appears byte for byte (fields that carry base64 are decoded first). Values that are encoded, split or cut short, values shown on a screen, and what workspaces and targets write to their own disks are not masked. A credential's list of hosts guards against using it in the wrong place, not against an agent that means to misuse it.
- **A killed runtime leaves its key agent.** After `kill -9`, the per-workspace SSH agent stays until you log out (its socket is in a private directory, and the next attachment replaces it); the forwarding processes end about 45 s after the workspace stops.
- **Baselines are not signed yet.** Anyone with access to your user account can edit the baselines the app ships.
- **The spec says more than the builder does.** The builder honours the base (`debian` only), the package list, the host name taken from `meta.name`, and the output format. Users, locale, services, kernel parameters, security settings and several other fields are not applied yet. The output architecture follows the machine that runs the builder (x86_64 in CI).
- **The reference build still needs the source tree.** The app carries its own runtime, image, command-line tool and helper, but the reference build falls back to `builders/` in the repository.
- **File groups on `/work`.** On macOS, a file created in the workspace comes back owned by the host user, with the group of the repository folder.
- **A program that is already running** in the workspace may be told `No such file` for up to a second about a file that was just replaced on the Mac, as editors do when they save. A command that starts after the change sees the new file ([measurement](docs/experiments/2026-12-25-s42-shared-names.md)).
- **`ping` in the workspace needs `sudo`.** The workspace image's `ping` lacks the capability to open a raw socket.
- **What the record check cannot see.** `sysemble history verify` finds a line that was changed or removed when the lines after it were left alone. It cannot detect a record cut short, or one rewritten from some line to the end (which includes rewriting only the last line). Read-only requests are not recorded.
- **`env diff` and identical timestamps.** A rewrite with the same size and modification time is still found through the change time. Only when that is unchanged too does the default comparison miss it; use `env diff --full` then.

## Planned

Not implemented yet. The plan of record is [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md); the architectural choices are in [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md).

- **Trust.** Formal signing and notarization; a release gate that signs a declaration for an artifact once its checks and `minimal` pass and you approve; signatures over the record; baselines protected by the same signature.
- **More targets.** The reference build moved into the workspace, verdicts on multiple peer targets, checkpoints and faults, Android, and virtual hardware profiles.
- **A usable virtual machine.** A machine created from an install disc, more disks, taking a machine in and out as files. The order of work is in [docs/plan/M-task-plan-v4.md](docs/plan/M-task-plan-v4.md); the first design is [docs/design/0027-usable-vm.md](docs/design/0027-usable-vm.md).
- **Evaluation** on complex scenarios.

## Repository layout

| Directory | Contents |
| --- | --- |
| `docs/` | Design decisions, plans, acceptance records (written in Chinese) |
| `spec/` | JSON Schemas for build specs, workspace files and the API |
| `examples/` | Runnable examples |
| `checks/` | Security checks with their planted defects, and example checks |
| `crates/` | Rust workspace: command-line tool, core model, runtime, guest tool, standalone evidence verifier |
| `builders/` | Debian builder and installer assets |
| `engine/` | Engine image, workspace image, guest scripts, macOS and Linux helpers |
| `apps/desktop/` | Desktop app |
| `tools/` | Validation, boot and install checks, end-to-end suite and its fixtures |
| `tests/` | Black-box acceptance suite |
| `skills/` | The entry skill the app installs for an agent |

## License

MIT. See [LICENSE](LICENSE).
