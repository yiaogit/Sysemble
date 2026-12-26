# sysemble-verify

Checks evidence that somebody exported with `sysemble evidence export`. It is a
program of its own: it needs neither Sysemble nor a virtual machine, a network
or an account, and it changes nothing.

## Get it

**From the Linux package.** The packages for Arch and Debian have it as
`/usr/bin/sysemble-verify`. To use it without installing the rest, take the one
file out:

```bash
# .deb
dpkg-deb --fsys-tarfile sysemble_*_amd64.deb | tar -xO ./usr/lib/sysemble/Helpers/sysemble-verify > sysemble-verify
# .pkg.tar.zst
tar -xOf sysemble-*-x86_64.pkg.tar.zst usr/lib/sysemble/Helpers/sysemble-verify > sysemble-verify
chmod +x sysemble-verify
```

It runs on x86_64 Linux whose C library is not older than the one it was built
with (glibc 2.39 for the packages CI makes). A signature is checked by
`ssh-keygen`, which comes with OpenSSH.

**From the Mac app.** It is `Sysemble.app/Contents/Helpers/sysemble-verify`, and
runs from any other place too: copy the one file.

**From the source**, on Linux or macOS, with a Rust toolchain and nothing else:

```bash
cargo build --release -p sysemble-verify
```

If the evidence is what you distrust, do not take the program from whoever
gave you the evidence: build it, or take it from a package you trust.

## Use it

```bash
sysemble-verify DIR [--signers FILE] [--lang en|zh|es]
```

`DIR` is the exported directory, the one with `MANIFEST.sha256` in it. Four
things are looked at, each with its own answer:

1. the files are the ones that were exported, and there are no others;
2. the piece of history in it is unbroken and registers this evidence;
3. the stated verdict is the one in the evidence;
4. the signature is good, if there is one.

The name in a signature is only worth something with `--signers` and a list
that you got from the signer: the list inside the directory is made by whoever
made the directory. Without it the program says so.

| Exit code | |
| --- | --- |
| 0 | everything holds |
| 1 | something does not; do not rely on this evidence |
| 2 | the command line is wrong |

What it cannot tell: whether the check itself was a good one, and whether the
machine that gave the verdict was what it says it was. There are three
directories to try it on in
[docs/experiments/2026-12-25-evidence-exchange](../../docs/experiments/2026-12-25-evidence-exchange);
the format is in [design 0032](../../docs/design/0032-evidence-out.md).
