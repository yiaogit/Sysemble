# Example: a software inventory from the sealed copy

[简体中文](README.zh.md) · [Español](README.es.md)

[check.yaml](check.yaml) asks the running system which packages are installed, and expects two of them not to be there and one to be there. In a sealed verdict the answer goes into the evidence as `sbom.cdx.json`, in the CycloneDX 1.5 format.

1. Put this directory into your repository under the same path, and your image and login into `target.yaml`.
2. Run it: `sysemble verify <workspace> --file checks/examples/inventory/check.yaml --wait`. For a peer target (`backend: peer`) this needs the image of the checker machine.
3. Read it: `sysemble evidence show <id>` says where the evidence is. `sysemble evidence export <id> --out <dir>` takes the inventory along, and the report describes it.
4. Compare two verdicts: `sysemble evidence sbom-diff <before> <after>`, with `--json` for programs.

**What the inventory is.** What the package manager of the running sealed copy reported: dpkg, rpm, pacman or apk. **Not in it:** files copied in by hand, the contents of containers, and packages of language package managers (pip, npm, cargo and the like). A system whose package manager lies gives a wrong inventory. It says nothing about vulnerabilities or licences.

- A name in `expect` is the whole name as the package manager writes it. There are no patterns and no versions.
- Where no known package manager keeps a database, or one does not answer whole, the step has no conclusion, with the reason. There is never a partial inventory.
- The same packages give the same file, byte for byte. There is no date in it.
- A self-test (`sysemble check run`) carries out the step too, but keeps no file.

Design: [0036](../../../docs/design/0036-software-inventory.md) (Chinese).
