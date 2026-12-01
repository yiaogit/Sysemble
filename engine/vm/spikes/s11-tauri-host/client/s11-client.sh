#!/bin/bash
# Minimal client for the S11 spike interface service.
#
#   ./s11-client.sh ping
#   ./s11-client.sh state
#   ./s11-client.sh busy.set '{"value":true}'
#   ./s11-client.sh --launch ping        # start the .app in the background if
#                                        # nothing answers, then retry
#
# One request per connection, one JSON line back. Uses nc(1), no build step.
set -u

SOCK=${S11_SOCKET:-/tmp/sysemble-spike-s11/run/api.sock}
APP=${S11_APP:-/tmp/sysemble-spike-s11/S11Spike.app}
LAUNCH=0
LAUNCH_MODE=open
WAIT_SECONDS=15

while [ $# -gt 0 ]; do
  case "${1:-}" in
    --launch) LAUNCH=1; shift ;;
    --exec) LAUNCH_MODE=exec; LAUNCH=1; shift ;;
    --open) LAUNCH_MODE=open; LAUNCH=1; shift ;;
    *) break ;;
  esac
done
METHOD=${1:?usage: s11-client.sh [--launch] METHOD [PARAMS_JSON]}
PARAMS=${2:-'{}'}

request() {
  local payload
  payload=$(printf '{"v":1,"id":"c1","method":"%s","params":%s}' "$1" "$2")
  printf '%s\n' "$payload" | nc -U -w 3 "$SOCK" 2>/dev/null
}

answer=$(request "$METHOD" "$PARAMS")
if [ "$LAUNCH" = "1" ] && [[ "$answer" != *'"result"'* ]]; then
  # Not running (or not answering): ask LaunchServices to start the app in the
  # background. -g keeps it from taking focus; --background tells the app not
  # to create a window.
  if [ "$LAUNCH_MODE" = "exec" ]; then
    # Direct exec of the bundled binary reliably receives argv. It is the
    # fallback for macOS 26, where `open` dropped --args/--env in this spike.
    nohup "$APP/Contents/MacOS/S11Spike" --background >/dev/null 2>&1 &
  else
    # The form design 0005 implies. On macOS 26 the flags did not reach the
    # app (measured); kept to document the failure.
    open -g -a "$APP" --env S11_BACKGROUND=1 --args --background >/dev/null 2>&1
  fi
  deadline=$((SECONDS + WAIT_SECONDS))
  while [ "$SECONDS" -lt "$deadline" ]; do
    answer=$(request ping '{}')
    if [[ "$answer" == *'"ready":true'* ]]; then
      break
    fi
    sleep 0.05
  done
fi

if [ -z "$answer" ]; then
  echo "s11-client: no answer from $SOCK" >&2
  exit 2
fi
printf '%s\n' "$answer"
