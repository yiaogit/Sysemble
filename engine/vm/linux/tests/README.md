# Tests of the Linux VM helper

| Suite | Needs | Proves |
|---|---|---|
| `contract_test.py` | Linux, Python 3.10 or newer | The helper keeps the documented contract: arguments and exit codes, `state.json`, the JSON lines, every way to start and to end, what it asks QEMU, virtiofsd and passt for, `connect`. The three programs are pretend ones, so it says nothing about the real ones. |
| `control_test.py` | KVM, QEMU, virtiofsd, passt, `ssh`, the built image | The same machine the runtime will use: T01 to T13 and V2 to W4 of `engine/vm/macos/tests/control_test.py` under the same names and with the same limits, and two tests of what only Linux has. |
| `target_test.py` | KVM, QEMU, OVMF, systemd-boot, mtools, dosfstools, the built image | `serve --mode target`: the picture from the first moment, every key and pointer action the runtime sends, the serial port, the card, every way to end. The disk is put together out of the workspace image (`target/make-disk.sh`); nothing is downloaded. |
| `fake/selftest.py` | Linux, Python 3.10 or newer | The pretend programs behave as their notes say, without the helper. |

The expected behaviour comes from [`engine/vm/macos/README.md`](../../macos/README.md) ("serve", "state.json",
"Control channel", exit codes), [`../README.md`](../README.md) and design
[0037](../../../../docs/design/0037-linux-host.md). Python's standard library is all they use.

## Contract suite

```sh
cd engine/vm/linux
cargo build
python3 tests/contract_test.py             # about two minutes
python3 tests/contract_test.py paused disk # tests whose name contains a word
python3 tests/contract_test.py --list
```

`SYSEMBLE_VM_HELPER` names another helper. Each check prints PASS, FAIL or SKIP; the exit code is 1 after any FAIL.
`--verbose` adds the details of what passed and the time each test took. Every test has a directory of its own in `/tmp`
and removes it, together with every process it started, also after Ctrl-C.

Where `/dev/kvm` cannot be opened, the tests that start a machine need the helper to accept
`SYSEMBLE_VM_TEST_KVM=<path>`: a file to open for reading and writing in place of `/dev/kvm`, without asking it
anything. A helper that does not know the variable gets a SKIP for each of them, with its own refusal as the reason.

To see whose fault a failure is:

```sh
python3 tests/fake/selftest.py           # the pretend programs, a few seconds
python3 tests/fake/selftest.py --suite   # and this whole suite with fake/stand_in.py in the helper's place
```

`stand_in.py` is a small `serve` written from the same documents. A check that passes with it and fails with the helper
is about the helper.

## The pretend programs

`fake/qemu-system-x86_64`, `fake/virtiofsd` and `fake/passt` are put in place through `SYSEMBLE_VM_QEMU`,
`SYSEMBLE_VM_VIRTIOFSD` and `SYSEMBLE_VM_PASST`. They refuse what the real ones refuse, in the same words (taken from
QEMU 11.2.0, virtiofsd 1.15.0 and passt 2026_12_04), and note in `SYSEMBLE_FAKE_DIR` how they were started and what
happened. The pretend QEMU answers QMP on whatever monitor its arguments describe, and plays the guest: it learns from
the pretend virtiofsd, by a request of their own, where the control directory is, writes there what the image's bootstrap writes, writes the
serial log, reacts to the power button, and has an "sshd" on port 22 that says a banner, returns what it gets, and says
`goodbye` at the end. Its clock stops while the machine is paused. A device or an option that it does not know is an
error; add it there when the helper has a reason to use it.

`SYSEMBLE_FAKE_SCENARIO` is a JSON object that says what should be different:

| Key | Meaning |
|---|---|
| `ready_ms` | the guest is ready after so many milliseconds (60); `null`: never |
| `failed` | the bootstrap writes `failed` with this reason instead |
| `ip` | what the guest writes to `ip.txt` |
| `power`, `power_ms` | `"ignore"`: the power button does nothing; how long a shutdown takes (30) |
| `button_before_ready` | `"seen"`: the power button works before the guest is ready; otherwise it is lost |
| `crash_ms`, `crash` | QEMU dies so long after ready, by a signal or (`"exit"`) with a message |
| `poweroff_ms`, `reboot_ms` | the guest powers off or reboots by itself |
| `start_error` | `{"message", "code", "times"}`: QEMU ends at once, the first `times` times |
| `ports_taken` | the first so many forwarded ports turn out to be taken, in QEMU and in passt |
| `monitor` | `"silent"`: it never greets |
| `qmp_delay_ms` | every answer takes so long |
| `stop_event_delay_ms` | STOP and RESUME, and what they stand for, come so long after the answer |
| `refuse` | QMP commands that fail |
| `stuck` | neither `quit` nor SIGTERM ends it |
| `version` | another version; before 10.2 there is no `exit-with-parent` |
| `display_ms` | a machine under test sets up its display after so many milliseconds (30); `null`: never |
| `virtiofsd` | `{"error"}`, `{"no_user_namespaces"}`, `{"exit_ms"}` |
| `passt` | `{"error"}`, `{"old_messages"}` (another wording for a taken port), `{"exit_ms"}` |
| `window` | `{"error"}`, `{"slow_ms"}`: the window program comes up so long after it was told to |

`fake/window` stands for the program that draws a machine's window (`--window-program`). It notes what it was started
with and what it was told; a signal does what a user would do in the window (its first lines say which). The pretend
QEMU gives it a greeting and nothing more: the real picture is not part of this suite.

## Real machine

```sh
SYSEMBLE_VM_HELPER=$PWD/target/release/sysemble-vm SYSEMBLE_VM_IMAGE_DIR=../image/build \
    python3 tests/control_test.py          # or: control_test.py T04 V2 …
```

One machine of 2 GiB at a time; the run holds `/run/user/<uid>/sysemble-vm.lock` (`SYSEMBLE_VM_LOCK` names another), and
also works inside `flock <that file> …`. The state directories are made next to the helper, or next to the image when that
is another file system, so that the disk can be cloned without copying it; `SYSEMBLE_VM_TEST_DIR` names another place.
V2 needs the internet.

`target_test.py` takes the same variables and the same lock; it runs in about two minutes.
