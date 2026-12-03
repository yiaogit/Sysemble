# S2: host-level VM display and input spike

- `main.swift` — AppKit/Virtualization.framework program. It creates a **hidden**
  `VZVirtualMachineView` (never ordered on screen), boots a clone of the arm64
  image with a virtio-gpu scanout (1024x768), serial log, USB keyboard and USB
  absolute pointing device. It captures the view's IOSurface sublayer to PNG
  and injects key events via the view.
- `run.sh` — copies the base disk with `cp -c` into a work directory, builds
  with `swiftc`, ad-hoc signs with the existing virtualization entitlement, and
  runs. Usage: `bash run.sh /tmp/work [seconds] [username]`.
- `frames/login-prompt.png`, `frames/after-username.png` — selected frames.
- `logs/` — capture log, serial log, 30 frame intervals, JSON summary, and the
  coexist-with-helper spike/helper logs.
