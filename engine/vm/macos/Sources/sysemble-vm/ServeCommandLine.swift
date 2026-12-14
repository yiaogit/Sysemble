// Kernel command-line composition for `serve`.
//
// This file deliberately imports nothing (no Virtualization.framework), so
// `tests/vm_test.sh` can compile it with a tiny @main probe and assert the
// flag-combination matrix without booting a VM.
//
// Fixed fragment order (M1-K5, extended by M1-2b and M1-2d/K16):
//
//   <base> sysemble.mode=env [sysemble.repo=ro] [sysemble.norepo=1]
//          [sysemble.egress=off] [sysemble.runner=1] [sysemble.display=1]
//
// `sysemble.mode=env` is always present. `--repo-ro` adds
// `sysemble.repo=ro`; `--no-repo` adds `sysemble.norepo=1` (the two are
// mutually exclusive). `--egress off` adds `sysemble.egress=off`, except in
// runner mode: `sysemble.runner=1` already implies the stricter closed-runner
// rules, so the egress marker is not duplicated. `--mode runner` adds
// `sysemble.runner=1`. `--display` adds `sysemble.display=1` last, and only
// in env mode: a runner never has a display (the option is refused before
// this is reached; the fragment is left out here all the same).

/// `serve --mode`. `target` is a peer target (Target.swift): no kernel
/// command line of ours at all, so nothing here applies to it.
enum ServeMode: String {
    case env
    case runner
    case target
}

/// `serve --egress`.
enum EgressMode: String {
    case on
    case off
}

enum ServeCommandLine {
    /// The frozen `run` cmdline (P1-e3); `serve` always extends it.
    static let base =
        "console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target"

    /// `serve` always carries the env-mode marker; the v3 guest keys its
    /// bootstrap on it (P2-a2 section 2.1).
    static let envModeFragment = "sysemble.mode=env"

    /// `--no-repo`: no repository share, and the guest bootstrap must not wait
    /// for `/work` (M1-K5 revision).
    static let noRepoFragment = "sysemble.norepo=1"

    /// `--repo-ro`: the repository share is read-only and the guest is told so.
    static let repoROFragment = "sysemble.repo=ro"

    /// `--egress off`: drop outbound traffic outside the host/subnet (K16).
    static let egressOffFragment = "sysemble.egress=off"

    /// `--mode runner`: keep the env marker (same one-shot bootstrap) and tell
    /// the guest to add the stricter closed-runner rules (K9/K16).
    static let runnerModeFragment = "sysemble.runner=1"

    /// `--display`: the workspace has a display, and an image with a
    /// desktop starts it (design 0024).
    static let displayFragment = "sysemble.display=1"

    static func make(
        mode: ServeMode,
        noRepo: Bool,
        repoRO: Bool,
        egressOff: Bool,
        display: Bool = false
    ) -> String {
        var line = base + " " + envModeFragment
        if repoRO {
            line += " " + repoROFragment
        }
        if noRepo {
            line += " " + noRepoFragment
        }
        // Runner mode already installs a stricter outbound policy; K16 says not
        // to add the generic egress marker there.
        if egressOff && mode != .runner {
            line += " " + egressOffFragment
        }
        if mode == .runner {
            line += " " + runnerModeFragment
        }
        if display && mode != .runner {
            line += " " + displayFragment
        }
        return line
    }
}
