# Recordings of real boots

What five boots printed on the serial port and showed on the screen, taken
in a real workspace on 2026-12-04 (emulator 10.0, the firmware that ships
with the workspace image). They are the material the boot-stage rules in
`engine/rules/boot/` were written against, and what
`tests/boot_stage_recordings.rs` holds those rules to.

| Recording | What booted |
|---|---|
| `x86-bios` | a Debian 12 cloud image, x86_64, legacy firmware |
| `x86-uefi` | the same image under UEFI |
| `arm-uefi` | the arm64 build of that image, UEFI |
| `empty-bios` | a blank 64 MiB disk, legacy firmware |
| `empty-uefi` | the same blank disk under UEFI |

* `<name>.serial.log` — the serial output, byte for byte as the host stored
  it (control sequences and carriage returns included), from power-on until
  a few seconds after the login prompt. One thing was taken out: the lines
  printed by the first-boot configuration service (host key art, key
  fingerprints and the like — some 120 lines per recording, of no use
  here). A prompt line that such a message was appended to is kept as it
  was. `empty-bios` has no serial recording: legacy firmware prints nothing
  there.
* `<name>.screens.json` — the screen as `target ui` read it, about every two
  seconds (every second for the blank disks); consecutive looks that read
  the same are kept once. `source` is `textbuf` (the text buffer, exact) or
  `ocr` (text recognition, approximate — misreadings are kept as they came).
  Blank lines are left out.

Nothing in these files is secret: the machine name and the user are test
values of a throwaway image.
