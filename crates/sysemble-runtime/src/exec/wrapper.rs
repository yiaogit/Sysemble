//! The remote POSIX-shell wrapper for `env.exec`.
//!
//! It runs the command in its own session/process group, keeps a watchdog on
//! the SSH stdin channel (which the runtime closes on timeout or disconnect),
//! sends TERM to the group, waits five seconds, then KILLs it. stdout and
//! stderr are inherited, so the two SSH streams stay separate.

/// Full wrapper text (reported verbatim in the session report).
pub const WRAPPER: &str = r#"# sysemble exec wrapper (M1-K7)
exec 3<&0
exec_id=${SYSEMBLE_EXEC_ID:-}
record=
if [ -n "$exec_id" ]; then
    dir=/run/sysemble-exec
    if [ ! -d "$dir" ]; then
        if command -v sudo >/dev/null 2>&1; then
            sudo -n install -d -m 1733 -o root -g root "$dir" >/dev/null 2>&1 || true
        fi
        [ -d "$dir" ] || mkdir -p "$dir" >/dev/null 2>&1 || true
    fi
    record="$dir/$exec_id.pgid"
fi
cleanup_record() { [ -n "$record" ] && rm -f "$record" 2>/dev/null; }
if command -v setsid >/dev/null 2>&1; then
    setsid "$@" </dev/null &
else
    "$@" </dev/null &
fi
pid=$!
# The command has its own copy of stderr. From here on the wrapper has nothing
# to say, and whatever a shell reports by itself (a stopped background job, a
# command ended by a signal, its own warnings) must not land in the command's
# stderr, so the wrapper's stderr is closed for the rest of the script.
exec 2>/dev/null
needs_root=0
if [ -n "$record" ]; then
    case "${1:-}" in
        sudo|*/sudo) [ "$(id -u)" = 0 ] || needs_root=1 ;;
    esac
fi
# The watchdog writes nowhere, so nothing it leaves behind (its `sleep`) keeps
# the command's output open after the wrapper has exited.
(
    IFS= read -r _ <&3 || true
    kill -TERM -"$pid" || kill -TERM "$pid"
    sleep 5
    kill -KILL -"$pid" || kill -KILL "$pid"
) >/dev/null 2>&1 &
watchdog=$!
# Everything that forks is done. A just-forked shell still carries its
# parent's traps for an instant; with no fork between here and `wait`, no
# child can ever run this cleanup and remove the record of a running command.
# The trap is set before the record is written, so a record never exists
# without its cleanup; the record is created by the shell itself, private
# from the start (the command was forked earlier and keeps its own umask).
trap cleanup_record EXIT
if [ -n "$record" ]; then
    umask 077
    set -C
    printf '%s\n%s\n' "$pid" "$needs_root" > "$record" || record=
    set +C
fi
wait "$pid"
status=$?
kill "$watchdog" || true
wait "$watchdog" || true
exit "$status"
"#;

/// Shell-quote one argument with single quotes.
pub fn shell_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".to_string();
    }
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}

/// Has the workspace forget which files the directories it shares with the
/// host hold, before a command looks: for a second after it last looked at a
/// file it remembers the one that was there, and says `No such file` when the
/// host has put another in its place, as every editor does when it saves
/// (docs/experiments/2026-12-25-s42-shared-names.md). A remount changes nothing
/// else, and what is open stays open. Measured with the shares of the macOS
/// helper; what those of a Linux host do, and what a remount costs there, is
/// another matter.
const FORGET_NAMES: &str = r#"while read -r _ at type _; do case "$at $type" in "/work virtiofs"|"/run/sysemble virtiofs") mount -o remount "$at" </dev/null ;; esac; done </proc/mounts"#;

/// What goes in front of a command that may read what the host just wrote.
pub fn forget_names() -> String {
    if cfg!(target_os = "macos") {
        forgetting()
    } else {
        String::new()
    }
}

fn forgetting() -> String {
    format!(
        "sudo -n sh -c {} </dev/null >/dev/null 2>&1; ",
        shell_quote(FORGET_NAMES)
    )
}

/// Build the remote command string for one exec.
pub fn remote_command(
    argv: &[String],
    env: &std::collections::BTreeMap<String, String>,
    exec_id: &str,
) -> String {
    let mut command = format!(
        "{}SYSEMBLE_EXEC_ID={} sh -c {} sysemble-exec",
        forget_names(),
        shell_quote(exec_id),
        shell_quote(WRAPPER)
    );
    if !env.is_empty() {
        command.push_str(" env");
        for (key, value) in env {
            command.push(' ');
            command.push_str(&shell_quote(&format!("{key}={value}")));
        }
    }
    for argument in argv {
        command.push(' ');
        command.push_str(&shell_quote(argument));
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_is_valid_posix_shell() {
        let status = std::process::Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(WRAPPER)
            .status()
            .expect("sh -n");
        assert!(status.success());
    }

    /// With a `sudo` and a `mount` that say what they are asked, on a machine
    /// that need not have either share.
    #[test]
    fn only_the_shares_forget_their_names_and_nothing_is_said_of_it() {
        let dir =
            std::env::temp_dir().join(format!("sysemble-forget-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = |name: &str, script: &str| {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let at = dir.to_str().unwrap();
        program("sudo", r#"[ "$1" = -n ] && shift; exec "$@""#);
        program(
            "mount",
            &format!(
                "cat >>{at}/input; echo \"$*\" >>{at}/asked; echo said; echo said >&2; exit 32"
            ),
        );
        std::fs::write(
            dir.join("mounts"),
            "/dev/vda / ext4 rw 0 0\nsysemble-control /run/sysemble virtiofs rw 0 0\n\
             sysemble-repo /work virtiofs ro 0 0\nother /work/x virtiofs rw 0 0\n\
             /dev/vdb /work ext4 rw 0 0\n",
        )
        .unwrap();
        let script = forgetting().replace("/proc/mounts", &format!("{at}/mounts"));
        let output = std::process::Command::new("sh")
            .args(["-c", &format!("echo input | {{ {script}cat; }}")])
            .env(
                "PATH",
                format!("{at}:{}", std::env::var("PATH").unwrap_or_default()),
            )
            .output()
            .unwrap();
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(
            read("asked"),
            "-o remount /run/sysemble\n-o remount /work\n"
        );
        assert_eq!(read("input"), "");
        assert_eq!(output.stdout, b"input\n");
        assert_eq!(output.stderr, b"");
        assert!(output.status.success());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quoting_round_trips_through_sh() {
        for value in [
            "plain",
            "with space",
            "a'b",
            "$HOME `cmd`",
            "line\nbreak",
            "",
        ] {
            let quoted = shell_quote(value);
            let script = format!("printf %s {}", quoted);
            let output = std::process::Command::new("sh")
                .args(["-c", &script])
                .output()
                .expect("sh");
            assert_eq!(output.stdout, value.as_bytes());
        }
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn missing_record_directory_never_contaminates_command_stderr() {
        let script = format!(
            "sleep 1 | SYSEMBLE_EXEC_ID=r8-test sh -c {} sysemble-exec sh -c 'printf \'command-error\' >&2; exit 5'",
            shell_quote(WRAPPER)
        );
        let output = Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("sh");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "command-error");
        assert_eq!(output.status.code(), Some(5));
        assert_eq!(output.stdout, b"");
    }

    const RECORD_DIR: &str = "/run/sysemble-exec";

    /// The shells the wrapper may meet: `sh` is dash in the workspace image and
    /// bash on macOS, and they report background jobs differently.
    fn available_shells() -> Vec<&'static str> {
        ["sh", "bash", "dash"]
            .into_iter()
            .filter(|shell| {
                Command::new(shell)
                    .args(["-c", "exit 0"])
                    .status()
                    .map(|status| status.success())
                    .unwrap_or(false)
            })
            .collect()
    }

    /// A private record directory, so the record is really written and removed
    /// without root. Its path replaces the fixed one in the wrapper text.
    fn wrapper_with_record_dir(tag: &str) -> (String, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("sysemble-wrapper-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("record dir");
        let path = dir.to_str().expect("utf-8 temp dir");
        assert!(
            path.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)),
            "temp dir must be safe to paste into the script unquoted: {path}"
        );
        assert!(WRAPPER.contains(RECORD_DIR));
        (WRAPPER.replace(RECORD_DIR, path), dir)
    }

    struct Run {
        stdout: String,
        stderr: String,
        code: Option<i32>,
        elapsed: std::time::Duration,
    }

    /// Runs `command` under the wrapper. With `hold_stdin` the wrapper's stdin
    /// stays open until the wrapper has exited, as it does for a live caller;
    /// without it stdin is closed from the start, which asks for a stop.
    fn run(shell: &str, wrapper: &str, id: &str, command: &[&str], hold_stdin: bool) -> Run {
        use std::io::Read;
        use std::process::Stdio;
        let started = std::time::Instant::now();
        let mut child = Command::new(shell)
            .arg("-c")
            .arg(wrapper)
            .arg("sysemble-exec")
            .args(command)
            .env("SYSEMBLE_EXEC_ID", id)
            .stdin(if hold_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn wrapper");
        let held = child.stdin.take();
        let mut stdout = String::new();
        let mut stderr = String::new();
        child
            .stdout
            .take()
            .expect("stdout")
            .read_to_string(&mut stdout)
            .expect("read stdout");
        child
            .stderr
            .take()
            .expect("stderr")
            .read_to_string(&mut stderr)
            .expect("read stderr");
        let status = child.wait().expect("wait");
        drop(held);
        Run {
            stdout,
            stderr,
            code: status.code(),
            elapsed: started.elapsed(),
        }
    }

    #[test]
    fn stopping_the_watchdog_never_writes_to_command_stderr() {
        // The command ends at once, so the watchdog is stopped moments after it
        // was forked: the window in which a shell can leak its own messages.
        // Several workers run at once because the leak depends on timing.
        const WORKERS: usize = 8;
        const ROUNDS: usize = 100;
        let (wrapper, dir) = wrapper_with_record_dir("quiet");
        let shells = available_shells();
        assert!(!shells.is_empty(), "no shell to run the wrapper with");
        for shell in shells {
            std::thread::scope(|scope| {
                for worker in 0..WORKERS {
                    let (wrapper, dir) = (&wrapper, &dir);
                    scope.spawn(move || {
                        let command = ["sh", "-c", "printf command-error >&2; exit 5"];
                        for round in 0..ROUNDS {
                            let id = format!("quiet-{shell}-{worker}-{round}");
                            let result = run(shell, wrapper, &id, &command, true);
                            assert_eq!(result.stderr, "command-error", "{shell}, {id}");
                            assert_eq!(result.code, Some(5), "{shell}, {id}");
                            assert_eq!(result.stdout, "", "{shell}, {id}");
                            assert!(
                                !dir.join(format!("{id}.pgid")).exists(),
                                "{shell}, {id}: record left behind"
                            );
                        }
                    });
                }
            });
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn closing_stdin_stops_the_command_promptly_and_quietly() {
        let (wrapper, dir) = wrapper_with_record_dir("stop");
        let shells = available_shells();
        assert!(!shells.is_empty(), "no shell to run the wrapper with");
        for shell in shells {
            let id = format!("stop-{shell}");
            let result = run(shell, &wrapper, &id, &["sleep", "30"], false);
            // 128 + SIGTERM, and not a word from the shell about the stopped
            // command: `sleep` itself prints nothing.
            assert_eq!(result.code, Some(143), "{shell}");
            assert_eq!(result.stderr, "", "{shell}");
            assert_eq!(result.stdout, "", "{shell}");
            // Nothing the wrapper leaves behind may hold the streams open for
            // the watchdog's five-second grace period; a healthy run takes a
            // few milliseconds.
            assert!(
                result.elapsed < std::time::Duration::from_secs(4),
                "{shell}: took {:?}, expected far less than the 5 s grace period",
                result.elapsed
            );
            assert!(
                !dir.join(format!("{id}.pgid")).exists(),
                "{shell}: record left behind"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_command_ended_by_its_own_signal_keeps_only_its_own_stderr() {
        let (wrapper, dir) = wrapper_with_record_dir("signal");
        for shell in available_shells() {
            let id = format!("signal-{shell}");
            let command = ["sh", "-c", "printf mine >&2; kill -TERM $$"];
            let result = run(shell, &wrapper, &id, &command, true);
            assert_eq!(result.code, Some(143), "{shell}");
            assert_eq!(result.stderr, "mine", "{shell}");
            assert_eq!(result.stdout, "", "{shell}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_existing_record_is_neither_overwritten_nor_removed() {
        let (wrapper, dir) = wrapper_with_record_dir("taken");
        for shell in available_shells() {
            let id = format!("taken-{shell}");
            let record = dir.join(format!("{id}.pgid"));
            std::fs::write(&record, "someone else\n").expect("write record");
            let command = ["sh", "-c", "printf mine >&2; exit 3"];
            let result = run(shell, &wrapper, &id, &command, true);
            assert_eq!(result.code, Some(3), "{shell}");
            assert_eq!(result.stderr, "mine", "{shell}");
            assert_eq!(
                std::fs::read_to_string(&record).expect("record still there"),
                "someone else\n",
                "{shell}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_record_is_private_and_the_command_keeps_its_own_umask() {
        let (wrapper, dir) = wrapper_with_record_dir("private");
        let plain = Command::new("sh")
            .args(["-c", "umask"])
            .output()
            .expect("sh");
        let expected_umask = String::from_utf8_lossy(&plain.stdout).trim().to_string();
        for shell in available_shells() {
            let id = format!("private-{shell}");
            let record = dir.join(format!("{id}.pgid"));
            // The record is written just after the command is forked, so the
            // command waits for it (two seconds at most) before looking.
            let script = format!(
                "i=0; while [ ! -e {path} ] && [ $i -lt 200 ]; do i=$((i+1)); sleep 0.01; done; \
                 ls -l {path} | cut -c1-10; umask",
                path = record.display()
            );
            let result = run(shell, &wrapper, &id, &["sh", "-c", &script], true);
            assert_eq!(result.code, Some(0), "{shell}: {}", result.stderr);
            let mut lines = result.stdout.lines();
            assert_eq!(lines.next(), Some("-rw-------"), "{shell}");
            assert_eq!(lines.next(), Some(expected_umask.as_str()), "{shell}");
            assert!(!record.exists(), "{shell}: record left behind");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_command_that_cannot_start_still_reports_why() {
        // Closing the wrapper's own stderr must not swallow the launch error:
        // that message comes from the command's side of the fork.
        let (wrapper, dir) = wrapper_with_record_dir("missing");
        for shell in available_shells() {
            let id = format!("missing-{shell}");
            let result = run(shell, &wrapper, &id, &["sysemble-no-such-command"], true);
            assert_eq!(result.code, Some(127), "{shell}");
            assert!(
                result.stderr.contains("sysemble-no-such-command"),
                "{shell}: {:?}",
                result.stderr
            );
            assert_eq!(result.stdout, "", "{shell}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
