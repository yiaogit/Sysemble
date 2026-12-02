---
name: sysemble
description: Use when the user needs a Linux development VM on this Mac, or asks to run, build, test, or inspect a project inside a disposable Linux environment.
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
