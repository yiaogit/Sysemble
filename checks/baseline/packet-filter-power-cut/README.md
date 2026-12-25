# The packet filter survives a power cut

**Proves.** A packet filter is in force before a power cut, and after the cut
and the next start the nftables rules are the same, line for line.

**Does not prove.** That the rules are the right ones, or that they block
anything in particular; that they are in force early enough while the machine
starts (they are read once start-up has finished); anything about rules of the
older iptables interface: when those are loaded the check fails and says so.

**How.** `guest.sh before` waits until start-up has finished, reads every
table with `nft -s list table` (counters left out, tables in the order of
their names) and writes the text and the boot's id to `/var/tmp`. The power is
cut, the machine starts, and `guest.sh after` compares. It also makes sure the
boot is another one.

| Parameter | Default | Meaning |
| --- | --- | --- |
| `REQUIRE_HOOK` | `input` | A chain must be attached to this hook before the cut. Without it, "no rules before, none after" would pass. Empty: any rules will do. |
| `IGNORE_TABLE` | the two tables Sysemble itself loads in a workspace | `family name` of a table that does not count, neither as a filter nor in the comparison: one a program rewrites while it runs. Repeatable. |

**The defect** (`filter-lost-on-power-cut`) flushes the rules at start-up when
the last shutdown was not an orderly one. An ordinary reboot keeps them, so a
check that only reboots would miss it.

**Needs** `nft` and systemd in the machine.
