# Sysemble Linux VM helper (in development)

`sysemble-vm` for a Linux host: one process per virtual machine, on QEMU and
KVM, without root. It keeps the contract of the macOS helper
([`engine/vm/macos/README.md`](../macos/README.md)): the same arguments, the
same JSON lines, the same `state.json`, the same exit codes. The design is
[0037](../../../docs/design/0037-linux-host.md). The runtime starts it on a
Linux host as it starts the other one on a Mac.

## Build and test

```sh
cd engine/vm/linux
cargo build --release
cargo test
python3 tests/contract_test.py    # the whole contract, with pretend programs
```

[`tests/README.md`](tests/README.md) describes the contract suite and
`control_test.py`, which needs a real machine and the built image.

The package has a workspace of its own, so builds and tests at the repository
root never include it.

## Differences from the macOS helper

- `serve` adds an optional field `ssh_socket` to the `ready` event and to
  `state.json`: the Unix socket behind which the guest's port 22 is reached.
  `sysemble-vm connect <socket>` joins its stdin and stdout to it; `ssh` uses
  that as its ProxyCommand. The guest's address is reported as before, but the
  host cannot connect to it directly.
- The same two places may have an optional field `warnings`, a list of strings:
  what the user should know about this start although it worked, in words meant
  for the user. Without any the field is absent. Today: virtiofsd had to run
  without its sandbox; the disk was copied, because the file system cannot share
  blocks. The runtime adds them to the workspace's `warnings` unchanged.
- `--egress off` also cuts the guest off from the host.
- When the host's disk is full, the machine stops by itself and loses nothing;
  `resume` tries the write again.
- `serve --mode target` has a PS/2 keyboard, not a USB one: QEMU's USB keyboard
  loses releases when the guest does not take its events for a while. Its memory
  cannot be saved. `--sound` and `--restore` are refused with exit 3.
- The disc of `--disc` is in a CD-ROM drive (SATA, `/dev/sr0` in a Linux guest)
  and not a USB disk. `--data-disk`, `--usb-disk` and `--usb-disk-ro` are as on a
  Mac.
- A workspace with `--display` has a PS/2 keyboard, too.
- The helper draws no window itself. With `--window-program <path>` the `window`
  command starts that program, with one end of two socket pairs: the machine's
  picture, keyboard and pointer, straight from QEMU, and a line to the helper
  (`src/window.rs` says what goes over it). Nothing listens anywhere. Commands,
  answers and events are the macOS helper's, but for one thing: when the program
  ends without anybody having closed the window, the `close` event has no
  `cause`. Without the option `window` is refused, and closing is done.
- `run`, `recognize`, and `--sound` and `--restore` for a workspace are refused with exit 3.

## The programs it runs

QEMU (`qemu-system-x86_64`), virtiofsd 1.13 or later, and passt for workspaces
and targets that may reach the network. An older virtiofsd cannot make the files
of every user of the guest belong to one user of the host; `probe` says so, and
so does `serve`. A target needs OVMF, found by the descriptions in
`/usr/share/qemu/firmware`. Tests can replace each of them: `SYSEMBLE_VM_QEMU`,
`SYSEMBLE_VM_VIRTIOFSD`, `SYSEMBLE_VM_PASST`. The macOS helper's
`SYSEMBLE_VM_TEST_EXTRA_CMDLINE` and `SYSEMBLE_VM_TEST_SERIAL_INPUT` work here too.
`SYSEMBLE_VM_TEST_KVM=<path>` is for tests with a pretend QEMU on a host without
KVM: the file is opened for reading and writing in place of `/dev/kvm`, and not
asked anything.
