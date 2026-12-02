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
trap cleanup_record EXIT
if command -v setsid >/dev/null 2>&1; then
    setsid "$@" </dev/null &
else
    "$@" </dev/null &
fi
pid=$!
if [ -n "$record" ]; then
    needs_root=0
    case "${1:-}" in
        sudo|*/sudo) [ "$(id -u)" = 0 ] || needs_root=1 ;;
    esac
    if ( set -C; printf '%s\n%s\n' "$pid" "$needs_root" > "$record" ) 2>/dev/null; then
        chmod 600 "$record" 2>/dev/null || true
    else
        record=
    fi
fi
(
    IFS= read -r _ <&3 || true
    kill -TERM -"$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null
    sleep 5
    kill -KILL -"$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null
) &
watchdog=$!
wait "$pid"
status=$?
kill "$watchdog" 2>/dev/null || true
wait "$watchdog" 2>/dev/null || true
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

/// Build the remote command string for one exec.
pub fn remote_command(
    argv: &[String],
    env: &std::collections::BTreeMap<String, String>,
    exec_id: &str,
) -> String {
    let mut command = format!(
        "SYSEMBLE_EXEC_ID={} sh -c {} sysemble-exec",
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
}
