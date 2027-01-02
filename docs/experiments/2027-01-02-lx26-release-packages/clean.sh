#!/bin/bash
# clean.sh PACKAGE STATE: runs as root in a clean container with /dev/kvm. Installs the package, lets an
# ordinary user do the first things with it, takes it off again and says what is left. Not part of the product.
set -uo pipefail; export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8
package=$1 state=$2; here=$(cd "$(dirname "$0")" && pwd)
. /etc/os-release; echo "== $PRETTY_NAME, $(basename "$package")"
quiet() { local said; said=$("$@" 2>&1) || { printf '%s\n' "$said" | tail -n 20; return 1; }; }
case "$package" in
  *.deb) quiet apt-get update; quiet apt-get install -y --no-install-recommends "$package" && echo "PASS: installed" || { echo "FAIL: not installed"; exit 1; }
    quiet apt-get install -y --no-install-recommends xvfb dbus python3 procps; remove() { quiet apt-get purge -y sysemble; }; list() { dpkg -L sysemble; } ;;
  *) quiet pacman -Syu --noconfirm; quiet pacman -U --noconfirm "$package" && echo "PASS: installed" || { echo "FAIL: not installed"; exit 1; }
    quiet pacman -S --noconfirm --needed xorg-server-xvfb dbus python procps-ng; remove() { quiet pacman -Rn --noconfirm sysemble; }; list() { pacman -Qlq sysemble; } ;;
esac
list | sort > /tmp/files; sysemble --version | head -1
! id ubuntu >/dev/null 2>&1 || userdel -r ubuntu 2>/dev/null
id tester >/dev/null 2>&1 || useradd -u 1000 -m -d "$state/home" -s /bin/bash tester
mkdir -p "$state/home" /run/user/1000; chown -R tester "$state" /run/user/1000; chmod 700 /run/user/1000; ls -l /dev/kvm
su tester -c "cd $state/home && env -u SYSEMBLE_HOME QUICK=${QUICK:-} HOME=$state/home XDG_RUNTIME_DIR=/run/user/1000 LIBGL_ALWAYS_SOFTWARE=1 python3 -B $here/use.py $state $here/repo"; echo "use rc=$?"
echo "== taken off"; remove && echo "PASS: removed" || echo "FAIL: not removed"
left=$(while IFS= read -r file; do [ -d "$file" ] || { [ -e "$file" ] || [ -L "$file" ]; } && [ ! -d "$file" ] && echo "$file"; done < /tmp/files)
[ -z "$left" ] && [ ! -e /usr/lib/sysemble ] && echo "PASS: nothing of the package is left" || echo "FAIL: left: $left $(ls -d /usr/lib/sysemble 2>/dev/null)"
echo "what the user made stays:"; (cd "$state/home" && du -sh .local/share/sysemble 2>/dev/null; find . -maxdepth 4 -not -path './repo*' | sort | head -40)
