#!/bin/sh
# A deterministic stand-in for the target SSH client.
#
# It understands the master, control, and session invocations the tool makes.
# The behavior for the current test lives in <state>/fake-ssh.conf; the calls
# are appended to <state>/fake-ssh.log. The state directory is derived from
# the ControlPath argument, so the master (whose environment is deliberately
# reduced) can find it too.

set -u

ctl=""
operation=""
master=0
probe=0
command=""
previous=""
original_args=""
for arg in "$@"; do
    original_args="$original_args$arg\n"
    case "$arg" in
        ControlPath=*)
            ctl=${arg#ControlPath=}
            ;;
        ControlMaster=yes)
            master=1
            ;;
        -N)
            master=1
            ;;
        -O)
            previous="-O"
            ;;
        check|exit)
            if [ "$previous" = "-O" ]; then
                operation=$arg
            fi
            previous=""
            ;;
        --)
            previous="--"
            ;;
        *)
            if [ "$previous" = "--" ] && [ -z "$command" ]; then
                command=$arg
            elif [ "$previous" = "-O" ]; then
                previous=""
            fi
            ;;
    esac
done

if [ -z "$ctl" ]; then
    echo "fake ssh: missing ControlPath" >&2
    exit 255
fi
call_dir=$(dirname "$ctl")
ssh_dir=$(dirname "$call_dir")
state_dir=$(dirname "$ssh_dir")
config="$state_dir/fake-ssh.conf"
log="$state_dir/fake-ssh.log"
marker="$ctl.fake"

exec 9>>"$log" || true
if [ -w /proc/self/fd/9 ]; then
    /usr/bin/flock 9
    {
        printf 'BEGIN\n'
        for arg in "$@"; do
            printf 'ARG=%s\n' "$arg"
        done
        # What this script was started with, before its shell added anything
        # of its own (PWD; bash also SHLVL and _).
        if [ -r "/proc/$$/environ" ]; then
            /bin/cat "/proc/$$/environ" | /usr/bin/tr '\0' '\n' | while IFS= read -r line; do
                printf 'ENV=%s\n' "$line"
            done
        fi
        printf 'END\n'
    } >&9 2>/dev/null || true
    /usr/bin/flock -u 9
fi
exec 9>&-

conf_get() {
    value=""
    if [ -r "$config" ]; then
        while IFS='=' read -r key val; do
            if [ "$key" = "$1" ]; then
                value=$val
            fi
        done <"$config"
    fi
    printf '%s' "$value"
}

if [ "$operation" = "check" ]; then
    if [ "$(conf_get check_fail)" = "1" ]; then
        exit 255
    fi
    if [ -r "$marker" ]; then
        pid=$(cat "$marker" 2>/dev/null || true)
        if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
            exit 0
        fi
    fi
    exit 255
fi

if [ "$operation" = "exit" ]; then
    if [ -r "$marker" ]; then
        pid=$(cat "$marker" 2>/dev/null || true)
        if [ -n "$pid" ]; then
            kill -TERM "$pid" 2>/dev/null || true
        fi
        rm -f "$marker"
    fi
    exit 0
fi

if [ "$master" = "1" ]; then
    pid_file=$(conf_get pid_file)
    if [ -n "$pid_file" ]; then
        printf '%s\n' "$$" >>"$pid_file"
    fi
    if [ "$(conf_get master_fail)" = "1" ]; then
        echo "fake ssh: master one failed" >&2
        echo "fake ssh: master two failed" >&2
        echo "fake ssh: master three failed" >&2
        echo "fake ssh: master four failed" >&2
        echo "fake ssh: master five failed" >&2
        echo "fake ssh: master six failed" >&2
        exit 255
    fi
    trap 'rm -f "$marker"; exit 0' TERM INT
    if [ "$(conf_get master_hang)" = "1" ]; then
        while :; do
            /bin/sleep 1
        done
    fi
    printf '%s\n' "$$" >"$marker"
    while :; do
        /bin/sleep 1
    done
fi

if [ "$command" = "exit 0" ]; then
    probe=1
fi
if [ "$probe" = "1" ]; then
    if [ "$(conf_get probe_fail)" = "1" ]; then
        exit 255
    fi
    if [ "$(conf_get probe_kill_master)" = "1" ] && [ -r "$marker" ]; then
        pid=$(cat "$marker" 2>/dev/null || true)
        [ -n "$pid" ] && kill -KILL "$pid" 2>/dev/null || true
        exit 255
    fi
    probe_sleep=$(conf_get probe_sleep)
    if [ -n "$probe_sleep" ]; then
        /bin/sleep "$probe_sleep"
    fi
    exit 0
fi

if [ "$(conf_get kill_master)" = "1" ] && [ -r "$marker" ]; then
    pid=$(cat "$marker" 2>/dev/null || true)
    [ -n "$pid" ] && kill -KILL "$pid" 2>/dev/null || true
fi

pid_file=$(conf_get pid_file)
if [ -n "$pid_file" ]; then
    printf '%s\n' "$$" >>"$pid_file"
fi
sleep_ms=$(conf_get sleep_ms)
if [ -n "$sleep_ms" ]; then
    /bin/sleep "$sleep_ms"
fi
if [ "$(conf_get kill_master_after_sleep)" = "1" ] && [ -r "$marker" ]; then
    pid=$(cat "$marker" 2>/dev/null || true)
    [ -n "$pid" ] && kill -KILL "$pid" 2>/dev/null || true
fi

capture=$(conf_get capture_stdin)
if [ -n "$capture" ]; then
    /bin/cat >"$capture"
fi

stream_bytes=$(conf_get stream_bytes)
if [ -n "$stream_bytes" ] && [ "$stream_bytes" -gt 0 ]; then
    printf 'streaming\n' >"$state_dir/fake-ssh.streaming"
    remaining=$stream_bytes
    while [ "$remaining" -gt 0 ]; do
        count=65536
        if [ "$remaining" -lt "$count" ]; then
            count=$remaining
        fi
        /usr/bin/head -c "$count" /dev/zero
        remaining=$((remaining - count))
        stream_sleep=$(conf_get stream_sleep)
        if [ -n "$stream_sleep" ]; then
            /bin/sleep "$stream_sleep"
        fi
    done
    rm -f "$state_dir/fake-ssh.streaming"
fi

stdout_file=$(conf_get stdout_file)
if [ -n "$stdout_file" ]; then
    /bin/cat "$stdout_file"
fi

stderr_file=$(conf_get stderr_file)
if [ -n "$stderr_file" ]; then
    /bin/cat "$stderr_file" >&2
fi

code=$(conf_get exit_code)
if [ -z "$code" ]; then
    code=0
fi
exit "$code"
