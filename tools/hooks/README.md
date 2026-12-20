# Sysemble pre-push hook

`tools/hooks/pre-push` runs the real-VM end-to-end test (`tools/e2e/runtime_real.sh`)
before a push, but only when the inputs it covers have changed. It also skips on
hosts that cannot run Virtualization.framework (or do not have `cargo`/`swift`)
and never records a pass for those runs.

The run has three parts: the M1 checks (`R01`–`R68`), the M2 segment
(`R100`–`R124`) and the M3 segment (`R200`–`R224`). The hook runs the default
set; three M2 checks that only wait (an empty disk for 60 s, 20 power cuts
instead of one, three verdicts in a row) and the M3 checks that start a
verifier many times (the scenario, a matrix, bisection, history: `R220`–`R224`)
are left to `--long`, which the acceptance of a milestone uses. The M2 and M3
segments need the cloud image named in `tools/e2e/fixtures/m2/manifest.json`
in the cache (`../.tools/e2e-cache/m2/<sha256>`, or `$SYSEMBLE_E2E_CACHE/m2`);
when it is not there the segment is reported as skipped, and nothing is
downloaded unless `SYSEMBLE_E2E_FETCH=1` is set.

## Install

```bash
bash tools/hooks/install.sh          # install .git/hooks/pre-push
bash tools/hooks/install.sh --force  # replace a hook this script did not install
bash tools/hooks/install.sh --uninstall
```

The installed hook is a three-line forwarder to `tools/hooks/pre-push` in this
checkout, so it follows the repository. The installer refuses to overwrite a
hook it did not install unless `--force` is given, removes only its own hook on
`--uninstall`, and never changes `core.hooksPath`.

If `cargo` is not on `PATH`, the hook falls back to the sibling `../.tools`
toolchain layout that `tests/acceptance/run.sh` also uses.

## Skip

- `SYSEMBLE_E2E=skip git push` — skip for this push.
- `git push --no-verify` — bypass all hooks.
- `SYSEMBLE_E2E=force git push` — ignore the pass record and run anyway.

`SYSEMBLE_E2E_CMD` overrides the end-to-end command and
`SYSEMBLE_E2E_BUILD_CMD` overrides the build command. They are mainly for
`tools/hooks/tests/pre_push_test.sh`; the defaults are `bash tools/e2e/runtime_real.sh`
and `cargo build -p sysemble-cli` followed by `bash engine/vm/macos/build.sh`.

## Staying awake

On macOS the hook starts `caffeinate -is -w $$` in the background before the
build, so the machine does not sleep during the hour-long real-VM test. The
`-w` watches the hook's own process: caffeinate ends when the hook does. The
skip paths do not start it, and without `caffeinate` (or away from macOS)
nothing happens. `SYSEMBLE_E2E_CAFFEINATE` names another program to use in its
place, mainly for the tests; an empty value disables this.

## Fingerprint

The fingerprint is a SHA-256 over the output of `git ls-tree -r HEAD` for:

`crates/`, `engine/vm/macos/`, `engine/vm/guest/`, `engine/vm/image/`,
`spec/env.schema.json`, `tools/e2e/`, `examples/env-basic/`, `Cargo.toml`,
`Cargo.lock`,

plus `disk.sha256` from `engine/vm/image/build/sysemble-vm.json` (recorded as
`no-image` when the manifest does not exist).

If the fingerprint matches the last pass, both the build and the test are
skipped. A pass is not recorded when the fingerprinted paths have uncommitted
changes, and a `SKIP` from the test is not recorded either — the next push will
run it again.

## Pass record

The record lives at `<git dir>/sysemble/e2e-pass`; for a normal clone that is
`.git/sysemble/e2e-pass`. Delete the file to force a fresh run.

## Test

`bash tools/hooks/tests/pre_push_test.sh` builds temporary repositories under
`/tmp`, uses fake build/e2e scripts and a local bare remote, and never boots a
VM.
