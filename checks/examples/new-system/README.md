# Example: a system made from nothing, looked at before it starts

[简体中文](README.zh.md) · [Español](README.es.md)

Tools that look for weaknesses know the big distributions. A system you build yourself has no package database and no release they recognise, and most of what they say about it is "not applicable". Here the maker writes down what the system is, and everything on the disk that is not written down is a finding.

[build.sh](build.sh) builds the disk of *Fieldbox*, a very small Linux system: BusyBox, a few settings, a web page. [system.yaml](system.yaml) says what it is meant to be: its parts and their files, its accounts, its ports, the programs that may give more rights. Nothing of the system is started. A virtual machine of its own, without a network, opens a copy of the disk read-only, so this works before the first boot and for any processor.

1. Put this directory into your repository under the same path. In [target.yaml](target.yaml), `arch` is the processor the system is for.
2. Build the disk in the workspace:
   `sysemble env exec <workspace> -- sh /work/checks/examples/new-system/build.sh`
3. Look at it as often as you like while you build:
   `sysemble audit <workspace> out/fieldbox.raw --system checks/examples/new-system/system.yaml`
4. Let a sealed verdict keep the evidence:
   `sysemble verify <workspace> --file checks/examples/new-system/check.yaml --wait`

**See it find something.** `build.sh careless` makes `out/fieldbox-careless.raw` with eight mistakes that nobody notices while the system starts and works. Look at that disk with the same command:

| The mistake | The rule that finds it |
| --- | --- |
| A second account with the rights of root | `one-root-account` |
| No password for root | `no-empty-password` |
| Everybody can read `/etc/shadow` | `account-files-protected` |
| A hidden program that makes anybody root | `privileged-programs-accounted-for` |
| A login over the network without encryption | `no-remote-shell-at-boot` |
| Everybody can change what starts at boot | `no-file-anyone-can-change` |
| A program whose library was forgotten | `programs-can-start` |
| A private key that every copy of the system shares | `no-secrets-on-disk` |

**For your own system.** `sysemble audit <workspace> <disk> --draft system.yaml` writes a first declaration from what is on the disk. Read it line by line and take out what should not be there: a declaration that only repeats the disk finds nothing. Something you have looked at and decided to keep goes under `accept`, with the reason; it stays in the evidence. `sysemble audit --rules` lists every rule.

**When a pass counts.** Before a rule's pass counts, the rule has to notice a mistake planted for it in a second copy of this very disk. A rule that misses it says so, and the check has no conclusion.

**What it does not show.** This is the disk, not the running system: open ports, kernel settings in force and files made at boot are not in it. For the ports of the running system there is `assert: {probe: {tcp_only: [8080]}}`: no other TCP port may be open. Finding nothing means that the listed rules found nothing. It does not mean that the system is secure, or that it meets a standard; the numbers of published requirements beside a rule say what it has to do with, not what is fulfilled.

Design: [0038](../../../docs/design/0038-audit.md) (Chinese).
