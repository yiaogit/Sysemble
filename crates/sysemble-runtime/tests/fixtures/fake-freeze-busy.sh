#!/bin/sh
# Fake freeze tool for the reservation test: a second concurrent freeze fails
# with the same "already frozen" shape the real guest tool uses.
mode=${FAKE_FREEZE_MODE:-busy}
marker=${FAKE_FREEZE_MARKER:-/tmp/fake-freeze-marker}
lock="$marker.lock"
case "$1" in
    freeze)
        shift
        if [ "$mode" = "busy" ]; then
            if [ -e "$lock" ]; then
                echo "error: cannot freeze /: Resource busy (the filesystem is already frozen)" >&2
                exit 4
            fi
            : > "$lock"
            trap 'rm -f "$lock"' EXIT
        fi
        printf 'frozen\n'
        IFS= read -r _ || true
        [ "$mode" = "busy" ] && rm -f "$lock"
        printf 'closed\n' > "$marker"
        exit 0
        ;;
    *)
        echo "fake-freeze-busy: unsupported command $1" >&2
        exit 2
        ;;
esac
