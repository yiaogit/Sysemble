---
name: sysemble
description: Use when work needs a whole Linux machine on this computer rather than a process - running, building, testing or inspecting a project in a disposable Linux VM; booting a disk image or system the agent built and reading its boot, serial console and screen; testing software through power cuts, pulled network cables, packet loss, disk write errors, memory pressure or clock changes; rolling a machine back to a checkpoint; finding the commit that broke a system; or producing a verdict with evidence that a change works.
metadata:
  version: "0.0.1"
---

# Sysemble

Before any Sysemble task, run:

```bash
sysemble skill
```

and follow its output. It prints the guide that matches the installed Sysemble
version.

The guide covers `backend: peer` targets: a `check/v1` check can be
self-tested and given a sealed verdict on one. `check/v2`, matrices,
bisection, baselines and `assert text` are not there yet. A sealed verdict's
`copy`, `sbom`, `assert exec` and `assert file_sha256` need the checker machine's image
on the host. `assert probe`, that machine's own look from outside at a named TCP
port or at the SSH logins on offer, works in a sealed verdict only.

If the command is missing, or its output does not start with
`sysemble skill v<version>` and end with `<!-- sysemble-skill-end -->`, stop and
tell the user that Sysemble needs to be installed or upgraded. Ask for the
user's consent before installing or upgrading.
