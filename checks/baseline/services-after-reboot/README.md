# Declared services are active after a reboot, no unit has failed

**Proves.** After the machine lost its power and started again, start-up
finished, every declared unit is active, and systemd lists no failed unit.

**Does not prove.** That a service does its work: "active" is systemd's view.
Nor that it stays up: the check looks once, when start-up has finished. The
reboot is a power cut, not an orderly one, so a unit that only fails while
shutting down is not noticed.

| Parameter | Default | Meaning |
| --- | --- | --- |
| `SERVICE` | `ssh.service` | A unit that must be active. Repeatable. |

**The defect** (`unit-fails-at-boot`) adds a unit that fails at every start.
It proves that the check notices a failed unit; it does not exercise the half
about declared services. Stopping SSH, the only service declared by default,
would shut the check out and end without a conclusion instead of a failure.

**Needs** systemd in the machine.
