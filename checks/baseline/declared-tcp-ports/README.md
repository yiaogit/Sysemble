# Only the declared TCP ports answer

**Proves.** Once start-up has finished, no TCP socket listens beyond loopback
on an undeclared port, and every declared port has a listener. **This is what
the machine under test reports about itself** (`ss`).

**Does not prove.** That a declared port can be reached, or an undeclared one
cannot: a listener that the packet filter hides is still reported, and a
forwarding rule that needs no listener is not seen. Nothing about UDP, or
about what the services do.

| Parameter | Default | Meaning |
| --- | --- | --- |
| `PORT` | `22` | A declared TCP port. Repeatable. |
| `REQUIRE_DECLARED` | `yes` | Every declared port must answer too. `no`: only undeclared ones are looked for. |

**The view from outside** is `check.outside.yaml`: in a sealed verdict
(`verify.run`) the checker machine itself connects to the ports the file names
(`assert: {probe: {tcp: …}}`). A self-test has no such machine and refuses the
file. It judges only the ports it names, so it adds to `check.yaml` and does
not replace it. Keep its ports in step with `PORT` by hand. A port named as
closed passes when it refuses and, with `or_silent: true`, also when nothing
comes back; the evidence says which of the two it was.

**The defect** (`undeclared-tcp-port`) listens on port 47021. Where the packet
filter drops undeclared ports, that port does not answer from outside, so this
defect proves the outside file only on a machine without such a filter.

**Needs** `ss` and systemd in the machine.
