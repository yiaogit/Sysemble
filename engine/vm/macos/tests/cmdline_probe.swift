// Static probe for ServeCommandLine (compiled by tests/vm_test.sh, no VM).
//
// Prints one `<label>:<cmdline>` line per M1-K5/K16 serve flag combination, in
// the fixed order documented in ServeCommandLine.swift and README.md. The
// three repo modes are mutually exclusive in the CLI; here `norepo` and
// `repo-ro` are separate rows and never combined.

@main
struct CmdlineProbe {
    static func main() {
        typealias Combo = (label: String, mode: ServeMode, noRepo: Bool,
                           repoRO: Bool, egressOff: Bool)
        let combinations: [Combo] = [
            ("env-repo-on", .env, false, false, false),
            ("env-repo-off", .env, false, false, true),
            ("env-repo-ro-on", .env, false, true, false),
            ("env-repo-ro-off", .env, false, true, true),
            ("env-norepo-on", .env, true, false, false),
            ("env-norepo-off", .env, true, false, true),
            ("runner-repo-on", .runner, false, false, false),
            ("runner-repo-off", .runner, false, false, true),
            ("runner-repo-ro-on", .runner, false, true, false),
            ("runner-repo-ro-off", .runner, false, true, true),
            ("runner-norepo-on", .runner, true, false, false),
            ("runner-norepo-off", .runner, true, false, true),
        ]
        for combo in combinations {
            let line = ServeCommandLine.make(
                mode: combo.mode,
                noRepo: combo.noRepo,
                repoRO: combo.repoRO,
                egressOff: combo.egressOff
            )
            print("\(combo.label):\(line)")
        }
        // `--display` (design 0024): the fragment comes last, in env mode
        // only. The option is refused with `--mode runner` before a command
        // line is made; the composer leaves it out there all the same.
        typealias Shown = (label: String, mode: ServeMode, noRepo: Bool, egressOff: Bool)
        let shown: [Shown] = [
            ("display-env-repo-on", .env, false, false),
            ("display-env-norepo-off", .env, true, true),
            ("display-runner-repo-on", .runner, false, false),
        ]
        for combo in shown {
            let line = ServeCommandLine.make(
                mode: combo.mode,
                noRepo: combo.noRepo,
                repoRO: false,
                egressOff: combo.egressOff,
                display: true
            )
            print("\(combo.label):\(line)")
        }
    }
}
