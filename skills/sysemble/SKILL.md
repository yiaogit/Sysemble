---
name: sysemble
description: Use when work needs a whole Linux machine on this Mac rather than a process - running, building, testing or inspecting a project in a disposable Linux VM; booting a disk image or system the agent built and reading its boot, serial console and screen; testing software through power cuts, pulled network cables, packet loss, disk write errors, memory pressure or clock changes; rolling a machine back to a checkpoint; finding the commit that broke a system; or producing a verdict with evidence that a change works.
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

If the command is missing, or its output does not start with
`sysemble skill v<version>` and end with `<!-- sysemble-skill-end -->`, stop and
tell the user that Sysemble needs to be installed or upgraded. Ask for the
user's consent before installing or upgrading.
