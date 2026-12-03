# S2 frames

- `login-prompt.png`: captured from the virtio-gpu scanout after the guest's tty1 getty printed `Debian GNU/Linux 13 sysemble-vm tty1` / `sysemble-vm login:`.
- `after-username.png`: same VM after injecting `dev` + Return through `VZVirtualMachineView`; the scanout shows `sysemble-vm login: dev` and `Password:`.

These are the VM's own framebuffer scanout (virtio-gpu IOSurface), not a host screen/window capture. The serial log in `../logs/serial.log` independently shows the same guest boot and tty1 login prompt.
