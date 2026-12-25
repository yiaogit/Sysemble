# Security baseline checks

[中文](README.zh.md) · [Español](README.es.md)

Six ready-made checks for a hardened Linux machine. Each one ships with its
own planted defect: a small script that breaks exactly the property the check
is about. A check that passes on your machine and fails on a copy with the
defect in it has shown that it can notice.

**A baseline is a starting point, not a certification.** Six properties hold,
as far as each check looks. Nothing follows about the rest of the machine, and
no published standard is claimed.

| Check | It passes when | Its defect |
| --- | --- | --- |
| [packet-filter-power-cut](packet-filter-power-cut/README.md) | the packet filter's rules are the same after a power cut as before it | the rules are lost after an unclean shutdown |
| [declared-tcp-ports](declared-tcp-ports/README.md) | only the declared TCP ports answer | something listens on port 47021 |
| [ssh-keys-only](ssh-keys-only/README.md) | SSH accepts keys and nothing else | passwords are accepted again |
| [privileged-programs](privileged-programs/README.md) | there is no setuid or setgid program and no file capability beyond the declared list | an undeclared setuid program |
| [services-after-reboot](services-after-reboot/README.md) | every declared service is active after a reboot and no unit has failed | a unit that fails at every start |
| [audit-disk-full](audit-disk-full/README.md) | audit records keep being written when the disk is full | the log is on the disk that fills up |

Each check's own page says what it proves, what it does not, its parameters
and what it needs in the machine.

## Start

1. Copy `checks/baseline/` into your repository at the same path. The check
   files name their scripts by it.
2. Put your machine into `target.yaml`: its image and an SSH key. The login
   user must be root or may use `sudo` without a password. The machine should
   offer a login only when its SSH server answers; a check that comes too
   early ends without a conclusion, not with a failure.
3. Set the site's values in each `params.conf`: ports, privileged programs,
   services. Read the defaults before you accept them.
4. Write the new digests into the check files: `sh checks/baseline/pin.sh`.

## Run

| Method | What it says |
| --- | --- |
| `check.run`: `sysemble check run <workspace> --file checks/baseline/ssh-keys-only/check.yaml --wait` | a self-test while you work; no evidence |
| `verify.run`: `sysemble verify <workspace> --file … --wait` | a sealed verdict with evidence |
| `verify.compare` | the same check on the state before the work and after it: did the work cause the pass? |
| `verify.probe`, with the check's `defect.sh` | the check on a sealed copy with the defect in it, where it has to fail |

`verify.compare` judges a workspace itself and takes the `check.workspace.yaml`
beside each check: see [Comparing before and after](#comparing-before-and-after).
`verify.probe` takes either file.

**Peer targets** (`backend: peer`): these checks go into the machine over SSH.
A sealed verdict therefore starts a second machine, the checker, and needs its
image; without the image the verdict is refused and says where it looked.

A probe says something only if the check passes without the defect. A check
that fails anyway "notices" everything.

## What is in a directory

| File | |
| --- | --- |
| `check.yaml` | the check. It holds the SHA-256 of the two files it copies in, so whoever confirms this file confirms what they contain too |
| `guest.sh` | does the judging inside the machine; its answer begins with `baseline: ok` or `baseline: FAIL` |
| `params.conf` | the site's values, `KEY=value`. It is read, never executed |
| `defect.sh` | the planted defect: line 2 is `# defect: <name>`, line 3 `# breaks: <one line>`. **Only for a sealed copy**; nothing takes it out again |
| `meta.json` | the mark `security_baseline` and the names of the files above |
| `check.outside.yaml` | two checks have one: the same property seen from outside, by the checker machine (`assert: {probe: …}`). It copies nothing in, and runs in a sealed verdict on a peer target only: `verify.run`, not `check.run` |

The mark is in the check file itself: the top-level line
`security_baseline: {id: …, title: …}` makes a check a security baseline
check, and an exported `results.sarif` uses its `id` as the rule. A run does
not look at it. `meta.json` beside the check file repeats the mark for
programs that only list this library, and `"defect"` names the defect script.

After a change to a script or to parameters, `pin.sh` has to run again;
`pin.sh --verify` says what does not match. The check file then has a new
digest itself, and a confirmation of the old one no longer holds. That is
meant: a check with other parameters is another check.

## Limits

- The checks ask programs inside the machine (`nft`, `ss`, `sshd`, `getcap`,
  `systemctl`): the machine under test reports about itself. One whose tools
  lie can pass. The two outside files close part of that gap: the checker
  machine looks at the named ports and at the SSH service itself.
- Every check looks at one moment, not over time.
- They are written for Debian-family systems with systemd. A missing tool is
  a failure that says so, never a pass.
- A failed check says what it found in at most 200 characters; the whole
  output is in the evidence.

## Comparing before and after

A peer target's disk is in no checkpoint, so its state from before the work is
gone. When the machine you harden is the workspace itself, use the second form
of each check, `check.workspace.yaml`: the same script, the same parameters,
the same `security_baseline`, and `target.workspace.yaml` in place of
`target.yaml`. A sealed copy of a checkpoint is judged; the workspace is not
touched, and no checker machine is needed.

1. Keep the state before the work: `sysemble env checkpoint <workspace>`.
2. Let the work be done.
3. `sysemble verify compare <workspace> --check checks/baseline/packet-filter-power-cut/check.workspace.yaml --base <checkpoint> --wait`
4. `sysemble verify probe <workspace> --check checks/baseline/packet-filter-power-cut/check.workspace.yaml --wait`
   (`meta.json` names the defect).

`caused` means: it failed before and passes now. `already_true` means that the
work did not bring it about.

What is particular about a workspace:

- Sysemble's start-up script has rules of its own in the sealed copy. The
  parameters of `packet-filter-power-cut` leave its two tables out
  (`IGNORE_TABLE`); take the lines away and a machine without a filter passes.
- Sysemble also sets up the workspace's SSH server, for keys only, at every
  start. `ssh-keys-only` therefore says `already_true` unless something undid
  that. Put the workspace's user into `USER`: root cannot log in at all.
- `/work` is not there in the copy, and there is no way out. A service that
  needs either fails in `services-after-reboot`, before the work and after it.
- A workspace has more privileged programs than a small server, its desktop's
  among them: the first run of `privileged-programs` lists them.
- `check.run` and a bisection do not take these files.
