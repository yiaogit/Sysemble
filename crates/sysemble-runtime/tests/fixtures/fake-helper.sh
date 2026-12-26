#!/bin/sh
# Fake M1-K5 helper used by the runtime tests. It speaks the real control
# channel format documented in engine/vm/macos/README.md.
set -u
# Which programs of the host it starts machines with: none, or as a test says.
if [ "${1:-}" = probe ]; then
    cat "${0%/*}/probe.json" 2>/dev/null || echo '{"supported": true}'
    exit 0
fi
state_dir=""
name=""
image_dir=""
mac=""
cpus=""
memory=""
shutdown_timeout="10"
repo_dir=""
display=""
original_args="$*"
while [ $# -gt 0 ]; do
    case "$1" in
        serve) ;;
        --state-dir) state_dir=$2; shift ;;
        --name) name=$2; shift ;;
        --image-dir) image_dir=$2; shift ;;
        --mac) mac=$2; shift ;;
        --cpus) cpus=$2; shift ;;
        --memory-mb) memory=$2; shift ;;
        --shutdown-timeout) shutdown_timeout=$2; shift ;;
        --repo) repo_dir=$2; shift ;;
        --repo-ro|--repo-rw) ;;
        --extra-disk) shift ;;
        --egress) shift ;;
        --mode) mode_arg=$2; shift ;;
        --display) display=$2; shift ;;
        --disk) disk=$2; shift ;;
        --no-repo|--control-stdin) ;;
        --net-fd) net_fd=$2; shift ;;
    esac
    shift
done
if [ -z "$state_dir" ]; then
    echo "fake-helper: --state-dir is required" >&2
    exit 2
fi
control="$state_dir/control"
mkdir -p "$control" "$state_dir/logs"
printf '%s\n' "$original_args" > "$state_dir/helper-args.txt"
printf '%s\n' "state-dir=$state_dir" "name=$name" "image-dir=$image_dir" "mac=$mac" "cpus=$cpus" "memory=$memory" "shutdown-timeout=$shutdown_timeout" >> "$state_dir/helper-args.txt"
# The network card's other end: what descriptor 3 is (a socket, or not
# there at all).
if [ -S /dev/fd/3 ]; then
    echo "fd3=socket" >> "$state_dir/helper-args.txt"
elif [ -e /dev/fd/3 ]; then
    echo "fd3=other" >> "$state_dir/helper-args.txt"
else
    echo "fd3=none" >> "$state_dir/helper-args.txt"
fi
# The environment, for the check that nothing written to the serial port
# is ever in it.
env > "$state_dir/helper-env.txt"
boot_id="$$-$(date +%s)"
paused=false
ip=""
if [ -r "$control/net" ]; then
    ip=$(sed -n 's/^address=\([0-9.][0-9.]*\)\/.*/\1/p' "$control/net" | head -n 1)
fi
[ -n "$ip" ] || ip="192.168.64.200"
host_key="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeHostKeyForTests fake@test"
started_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
mode=${FAKE_HELPER_MODE:-ok}
if [ -n "$repo_dir" ] && [ -r "$repo_dir/fake-mode" ]; then
    mode=$(cat "$repo_dir/fake-mode")
fi

write_state() {
    state=$1
    ready=$2
    reason=${3:-null}
    graceful=${4:-null}
    printf '{"state":"%s","pid":%s,"boot_id":"%s","ready":%s,"paused":%s,"stop_reason":%s,"shutdown_graceful":%s,"shutdown_ms":%s,"guest_ip":"%s","ssh_port":22,"serial_log":"%s/logs/serial.log","started_at":"%s","error":null}\n' \
        "$state" "$$" "$boot_id" "$ready" "$paused" "$reason" "$graceful" "${5:-null}" "$ip" "$state_dir" "$started_at" > "$state_dir/state.json"
}

teardown() {
    reason=$1
    write_state stopped true "\"$reason\"" true 1
    printf '{"event":"teardown","reason":"%s","graceful":true,"ms":1,"state":"stopped","paused":false}\n' "$reason"
    exit 0
}

[ -e "$state_dir/vm-disk.img" ] || : > "$state_dir/vm-disk.img"
write_state starting false null null null
case "$mode" in
    fail)
        printf 'bootstrap failed: fake-helper mode fail\n' > "$control/failed"
        write_state failed false null null null
        exit 4
        ;;
    exit-before-ready)
        exit 1
        ;;
    slow)
        slow_seconds=${FAKE_HELPER_SLOW_SECONDS:-2}
        # A test that needs its own length writes it next to the mode.
        if [ -n "$repo_dir" ] && [ -r "$repo_dir/fake-slow-seconds" ]; then
            slow_seconds=$(cat "$repo_dir/fake-slow-seconds")
        fi
        sleep "$slow_seconds"
        ;;
esac
# A second state write after a short delay makes "sudden exit" observable.
if [ "$mode" = "exit-after-start" ]; then
    sleep 0.2
    exit 1
fi

printf '%s ready\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$control/ready"
printf '%s\n' "$ip" > "$control/ip.txt"
printf '%s\n' "$host_key" > "$control/host_ed25519.pub"
printf 'fake-helper: ready\n' > "$control/bootstrap.log"
write_state running true null null null
# What only the Linux helper does, and only when there is something to say.
warnings=
[ "$mode" != "warn" ] || warnings=',"warnings":["no sandbox here","the disk was copied"]'
[ "$mode" != "socket" ] || warnings=',"ssh_socket":"/run/user/1000/sysemble/ab.ssh"'
printf '{"event":"ready","state":"running","name":"%s","pid":%s,"boot_id":"%s","guest_ip":"%s","ssh_port":22,"serial_log":"%s/logs/serial.log","started_at":"%s"%s}\n' \
    "$name" "$$" "$boot_id" "$ip" "$state_dir" "$started_at" "$warnings"

if [ "$mode" = "ignore-control" ]; then
    trap '' TERM INT
    while :; do sleep 1; done
fi
trap 'teardown sigterm' TERM
trap 'teardown sigint' INT

while IFS= read -r line; do
    cmd=$(printf '%s' "$line" | sed -n 's/.*"cmd"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
    case "$cmd" in
        status)
            if [ "$mode" = "status-delay" ]; then
                sleep 5
            fi
            if [ "${mode_arg:-}" = "target" ]; then
                printf '{"ok":true,"cmd":"status","state":"running","paused":%s,"display":{"width":1280,"height":800,"shown":false}}\n' "$paused"
            else
                printf '{"ok":true,"cmd":"status","ms":1,"state":"running","paused":%s,"ready":true}\n' "$paused"
            fi
            ;;
        keys)
            sent=$(printf '%s' "$line" | python3 -c 'import json,sys; print(len(json.load(sys.stdin).get("presses", [])))')
            printf '{"ok":true,"cmd":"keys","sent":%s}\n' "$sent"
            ;;
        pointer)
            sent=$(printf '%s' "$line" | python3 -c 'import json,sys; print(len(json.load(sys.stdin).get("actions", [])))')
            printf '{"ok":true,"cmd":"pointer","sent":%s,"width":1280,"height":800}\n' "$sent"
            ;;
        serial)
            sent=$(printf '%s' "$line" | python3 -c 'import base64,json,sys; print(len(base64.b64decode(json.load(sys.stdin).get("data", ""))))')
            printf '{"ok":true,"cmd":"serial","sent":%s}\n' "$sent"
            ;;
        pause)
            if [ "$mode" = "pause-fail" ]; then
                printf '{"ok":false,"cmd":"pause","error":"injected pause failure"}\n'
            else
                paused=true
                write_state running true null null null
                printf '{"ok":true,"cmd":"pause","ms":1,"state":"running","paused":true}\n'
            fi
            ;;
        resume)
            if [ "$mode" = "resume-fail" ]; then
                paused=false
                write_state running true null null null
                printf '{"ok":false,"cmd":"resume","error":"injected resume failure"}\n'
            else
                paused=false
                write_state running true null null null
                printf '{"ok":true,"cmd":"resume","ms":1,"state":"running","paused":false}\n'
            fi
            ;;
        frame)
            # The picture is whatever the test put beside the mode file:
            # `fake-frame.png`, with `fake-frame-seed` naming its state.
            frame_path=$(printf '%s' "$line" | sed -n 's/.*"path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
            known=$(printf '%s' "$line" | sed -n 's/.*"known"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
            printf '%s\n' "$line" >> "$state_dir/frame-questions.txt"
            if [ -z "$display" ]; then
                printf '{"ok":false,"cmd":"frame","error":"this workspace has no display"}\n'
            elif [ "${mode_arg:-}" = "target" ]; then
                printf '{"ok":false,"cmd":"frame","error":"no picture yet","kind":"no_picture"}\n'
            elif [ -z "$repo_dir" ] || [ ! -r "$repo_dir/fake-frame.png" ]; then
                printf '{"ok":false,"cmd":"frame","error":"no picture yet"}\n'
            else
                seed=$(cat "$repo_dir/fake-frame-seed" 2>/dev/null || echo 1)
                # Its size, as the real helper answers it: from the PNG's header.
                # Every number of every line is taken: some `od`s end their
                # output with a line of blanks.
                size=$(od -An -tu1 -j16 -N8 "$repo_dir/fake-frame.png" | awk '{ for (i = 1; i <= NF; i++) v[++n] = $i } END { if (n >= 8) printf "\"width\":%d,\"height\":%d", (v[1]*256+v[2])*65536+v[3]*256+v[4], (v[5]*256+v[6])*65536+v[7]*256+v[8] }')
                if [ -n "$known" ] && [ "$known" = "$seed" ]; then
                    printf '{"ok":true,"cmd":"frame","ms":0,"unchanged":true,"seed":"%s",%s}\n' "$seed" "$size"
                else
                    cp "$repo_dir/fake-frame.png" "$frame_path.tmp" && mv "$frame_path.tmp" "$frame_path"
                    printf 'x' >> "$state_dir/frames-written.txt"
                    printf '{"ok":true,"cmd":"frame","ms":1,"seed":"%s",%s}\n' "$seed" "$size"
                fi
            fi
            ;;
        stop)
            teardown stop-command
            ;;
        *)
            printf '{"ok":false,"cmd":"%s","error":"unknown command"}\n' "$cmd"
            ;;
    esac
done
teardown stdin-eof
