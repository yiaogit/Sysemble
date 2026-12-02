#!/bin/sh
# Fake sysemble-guest freeze used by the runtime tests.
mode=${FAKE_FREEZE_MODE:-ok}
case "$1" in
    freeze)
        shift
        case "$mode" in
            no-frozen)
                trap '[ -n "${FAKE_FREEZE_MARKER:-}" ] && printf "closed\n" > "$FAKE_FREEZE_MARKER"' EXIT
                sleep "${FAKE_FREEZE_SLEEP:-2}"
                exit 0
                ;;
            slow)
                sleep 0.5
                ;;
            early-error)
                echo "freeze exploded" >&2
                exit 7
                ;;
        esac
        printf 'frozen\n'
        if [ "$mode" = "ignore-stdin" ]; then
            sleep 30
            exit 0
        fi
        # Wait for the runtime to close stdin, or the three-second timeout.
        # `read` returns when stdin reaches EOF; a background timer kills us.
        ( sleep 3; kill -TERM $$ 2>/dev/null ) &
        timer=$!
        IFS= read -r _ || true
        kill "$timer" 2>/dev/null || true
        [ -n "${FAKE_FREEZE_MARKER:-}" ] && printf 'closed\n' > "$FAKE_FREEZE_MARKER"
        case "$mode" in
            slow-exit) sleep 1 ;;
            exit-nonzero) echo "thaw exploded" >&2; exit 3 ;;
        esac
        exit 0
        ;;
    *)
        echo "fake-guest-tool: unsupported command $1" >&2
        exit 2
        ;;
esac
