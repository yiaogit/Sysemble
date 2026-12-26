#!/usr/bin/env bash
# Install a package of pack-linux.sh on a clean system, see that its programs
# run with nothing but what it depends on, start the app on a virtual screen,
# and take it off again.
#
#   linux_package_test.sh PACKAGE
#
# It installs into the system it runs in and takes packages off again, so it
# only runs as root in a container or a changed root, and never on a machine
# somebody uses. The repository has to be at hand; the package tools fetch.
set -uo pipefail

[ $# -eq 1 ] && [ -f "$1" ] || { echo "usage: linux_package_test.sh PACKAGE" >&2; exit 2; }
PACKAGE=$(readlink -f "$1")
ROOT=$(cd "$(dirname "$0")/../../../.." && pwd -P)
[ "$(id -u)" -eq 0 ] || { echo "to be run as root in a container" >&2; exit 2; }
if [ ! -e /.dockerenv ] && [ ! -e /run/.containerenv ] && [ "${SYSEMBLE_THROWAWAY_SYSTEM:-}" != yes ]; then
  echo "this is no container; SYSEMBLE_THROWAWAY_SYSTEM=yes says that the system may be changed" >&2; exit 2
fi
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8
passed=0 failed=0
good() { passed=$((passed + 1)); printf 'PASS: %s\n' "$*"; }
bad() { failed=$((failed + 1)); printf 'FAIL: %s\n' "$*"; }
# Say what a command printed only when it went wrong.
quiet() { local said; said=$("$@" 2>&1) || { printf '%s\n' "$said" | tail -n 20; return 1; }; }

case "$PACKAGE" in
  *.deb)
    take() { quiet apt-get install -y --no-install-recommends "$@"; }
    install_it() { quiet apt-get update && take "$PACKAGE"; }
    tools() { take xvfb openbox xdotool imagemagick x11-utils dbus python3 python3-dbus python3-gi; }
    files() { dpkg -L sysemble; }
    remove_it() { quiet apt-get purge -y sysemble; }
    ;;
  *.pkg.tar.zst)
    take() { quiet pacman -S --noconfirm --needed "$@"; }
    install_it() { quiet pacman -Syu --noconfirm && quiet pacman -U --noconfirm "$PACKAGE"; }
    tools() { take xorg-server-xvfb openbox xdotool imagemagick xorg-xprop dbus python python-dbus python-gobject; }
    files() { pacman -Qlq sysemble; }
    remove_it() { quiet pacman -Rn --noconfirm sysemble; }
    ;;
  *) echo "neither a .deb nor a .pkg.tar.zst: $PACKAGE" >&2; exit 2 ;;
esac

printf 'on %s, %s\n' "$(. /etc/os-release && echo "$PRETTY_NAME")" "$(ldd --version 2>/dev/null | head -n 1)"
if install_it; then good "it can be installed, with what it depends on"; else bad "it cannot be installed"; echo "$passed passed, $failed failed"; exit 1; fi
files | grep -v '/$' | sort > /tmp/linux-package-files
if [ -s /tmp/linux-package-files ]; then good "$(wc -l < /tmp/linux-package-files) names in it"; else bad "it holds nothing"; fi

if said=$(sysemble --version 2>&1); then good "the command line runs: ${said%%$'\n'*}"; else bad "the command line: $said"; fi
# The verifier on evidence somebody exported and signed, and on the same with
# one byte more. It goes by itself: copied out of the package it says the same.
evidence=$ROOT/docs/experiments/2026-12-25-evidence-exchange/linux-signed
cp -R "$evidence" /tmp/linux-package-evidence && cp "$(readlink -f /usr/bin/sysemble-verify)" /tmp/verify-alone
if said=$(sysemble-verify "$evidence" 2>&1) && [ "$(cd / && env -i /tmp/verify-alone --lang en "$evidence" 2>&1 | tail -n 1)" = "Everything holds." ]; then
  good "the verifier accepts exported evidence, also away from the package"
else
  bad "the verifier: $(tail -n 3 <<< "$said")"
fi
printf ' ' >> /tmp/linux-package-evidence/verdict.json
sysemble-verify /tmp/linux-package-evidence >/dev/null 2>&1; code=$?
if [ "$code" -eq 1 ]; then good "the verifier finds one byte that was added"; else bad "the verifier on changed evidence (exit $code)"; fi
/usr/lib/sysemble/bin/Sysemble --machine-window >/dev/null 2>/tmp/linux-package-app; code=$?
if [ "$code" -eq 2 ]; then good "the app finds its libraries"; else bad "the app (exit $code): $(head -n 2 /tmp/linux-package-app)"; fi
# What the helper needs from the distribution: its own look at the host. There
# may be no KVM here; anything else that is missing is the package's fault.
said=$(/usr/lib/sysemble/Helpers/sysemble-vm probe 2>&1)
for word in qemu virtiofsd passt; do
  found=$(sed -n "s/^ *$word: *//p" <<< "$said")
  if [[ $found == /* ]]; then good "the helper finds $word: $found"; else bad "the helper misses $word: $found"; fi
done
reason=$(sed -n 's/^ *reason: *//p' <<< "$said")
if [[ $reason == *old* ]]; then bad "$reason"; else good "it says of this host: $reason"; fi

# The questions that polkit asks for the app; without the file it asks none.
# (Without `cmp`: a clean Arch has none.)
if [ "$(< "$ROOT/apps/desktop/src-tauri/linux/tech.sysemble.desktop.policy")" = "$(< /usr/share/polkit-1/actions/tech.sysemble.desktop.policy)" ]; then
  good "what the system is to ask is where polkit looks for it"
else
  bad "the policy file for polkit"
fi

if tools; then
  if python3 -B "$ROOT/docs/experiments/2026-12-26-lx23-app-from-its-tree/run.py" / /tmp/linux-package-pictures; then
    good "the app on a virtual screen"
  else
    bad "the app on a virtual screen"
  fi
else
  bad "the tools of the trial cannot be installed"
fi

if remove_it; then good "it can be taken off"; else bad "it cannot be taken off"; fi
left=$(while IFS= read -r file; do [ -d "$file" ] && [ ! -L "$file" ] || { [ ! -e "$file" ] && [ ! -L "$file" ]; } || printf '%s\n' "$file"; done < /tmp/linux-package-files)
[ ! -e /usr/lib/sysemble ] || left="$left /usr/lib/sysemble"
if [ -z "$left" ]; then good "nothing of it is left"; else bad "left behind: $left"; fi
printf '%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
