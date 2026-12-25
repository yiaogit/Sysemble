# SSH accepts keys only

**Proves.** `check.yaml` asks the server twice, and never reads the
configuration file itself. **Both answers are the machine's own**:

- `sshd -T`, the server's own account of its effective configuration, worked
  out for every user and client address in the parameters, so that `Match`
  blocks count: public keys on; passwords, keyboard-interactive, empty
  passwords, host-based, GSSAPI and Kerberos logins off;
- the running daemon, over loopback: the only method it offers each user is
  `publickey`. This catches a daemon that still runs with older settings or
  was started with options of its own.

**The view from outside** is `check.outside.yaml`: in a sealed verdict
(`verify.run`) the checker machine asks the SSH service, without credentials,
which logins it takes (`assert: {probe: {ssh_password: refused}}`), for the
user of the target definition only. No password is tried. A self-test has no
checker machine and refuses the file. A target definition that logs in with a
password is no substitute: when the login is refused, the check ends without a
conclusion, never with a pass.

**Does not prove.** Who holds which key, whether the keys are strong, or
anything about accounts, addresses or ports that are not in the parameters.
A second SSH server on another port is a matter for `declared-tcp-ports`.

| Parameter | Default | Meaning |
| --- | --- | --- |
| `USER` | `root` | An account asked about. Name every account that may log in. Repeatable. |
| `CLIENT_ADDRESS` | `127.0.0.1`, `192.0.2.1` | A client address the configuration is worked out for. Repeatable. |

A strict point: a server that has `PasswordAuthentication yes` and keeps
passwords out by `AuthenticationMethods` alone fails.

**The defect** (`ssh-password-login`) puts `PasswordAuthentication yes` at the
top of `sshd_config`, where it wins over everything after it.

**Needs** `sshd`, `ssh` and systemd in the machine, and a target definition
that logs in with a key.
