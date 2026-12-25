#!/bin/sh
# A stand-in for a helper with a window, for the tests of the control channel
# and the window ledger. The `title` of an `open` picks what it does:
#   stray    a receipt with another id comes first
#   by-user  the window's event says the user caused it
#   refuse   the command fails with "no screen"
#   leave    the helper ends without a receipt
#   late     no receipt until the file `answer-now` is in the state directory
set -u
state_dir=""
while [ $# -gt 0 ]; do
    if [ "$1" = "--state-dir" ]; then state_dir=$2; fi
    shift
done
seq=0
open=false

# $1: a word of a line's beginning, already JSON. The window state follows.
say() {
    printf '{%s,"window":{"seq":%s,"open":%s,"fullscreen":false,"resizes":false,"width":1280,"height":800}}\n' "$1" "$seq" "$open"
}

say '"event":"ready","state":"running","boot_id":"boot-1","guest_ip":"192.168.64.9","ssh_port":22,"started_at":"2026-12-23T00:00:00Z"'

while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    case "$line" in
        *'"cmd":"window"'*)
            cause=app
            case "$line" in
                *'"title":"refuse"'*)
                    say "\"ok\":false,\"cmd\":\"window\",\"id\":$id,\"error\":\"no screen\""
                    continue
                    ;;
                *'"title":"stray"'*) say '"ok":true,"cmd":"window","id":999,"ms":1' ;;
                *'"title":"leave"'*) exit 0 ;;
                *'"title":"by-user"'*) cause=window ;;
                *'"title":"late"'*)
                    while [ ! -e "$state_dir/answer-now" ]; do sleep 0.02; done
                    ;;
            esac
            kind=close
            open=false
            case "$line" in
                *'"action":"open"'*) kind=open; open=true ;;
            esac
            seq=$((seq + 1))
            say "\"event\":\"window\",\"kind\":\"$kind\",\"cause\":\"$cause\",\"at\":\"2026-12-23T00:00:00Z\""
            say "\"ok\":true,\"cmd\":\"window\",\"id\":$id,\"ms\":1"
            ;;
        *'"cmd":"status"'*)
            say '"ok":true,"cmd":"status","ms":1,"state":"running","paused":false,"ready":true'
            ;;
        *'"cmd":"farewell"'*)
            while [ "$seq" -lt 20 ]; do
                seq=$((seq + 1))
                say '"event":"window","kind":"close","cause":"system","at":"2026-12-23T00:00:00Z"'
            done
            exit 0
            ;;
        *'"cmd":"stop"'*)
            printf '{"event":"teardown","reason":"stop-command","state":"stopped"}\n'
            exit 0
            ;;
        *)
            cmd=$(printf '%s' "$line" | sed -n 's/.*"cmd":"\([^"]*\)".*/\1/p')
            printf '{"ok":false,"cmd":"%s","error":"unknown command"}\n' "$cmd"
            ;;
    esac
done
