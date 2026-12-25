#!/bin/sh
# Runs inside the machine, as root. Usage: guest.sh <params>
# Asks the SSH server twice whether anything but a key gets in: its effective
# configuration (sshd -T, for each user and client address in the parameters),
# and the running daemon, over the loopback address.
set -u
LC_ALL=C
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL PATH
umask 077

fail() { printf 'baseline: FAIL: %s\n' "$*"; exit 1; }
ok() { printf 'baseline: ok: %s\n' "$*"; exit 0; }
need() { command -v "$1" >/dev/null 2>&1 || fail "the machine has no '$1', so this check cannot be made"; }

[ "$(id -u)" -eq 0 ] || fail "this script must run as root"
PARAMS=${1:?usage: guest.sh <params>}
[ -r "$PARAMS" ] || fail "no parameters file at $PARAMS"

# Every value of a key, one a line. The file is read, never executed.
values() { sed -n "s/^$1=//p" "$PARAMS"; }

# Until the system manager has no start-up work left. A machine that is
# still starting has not reached the state this check is about.
settle() {
  need systemctl
  settle_state=$(timeout 240 systemctl is-system-running --wait 2>/dev/null)
  case "$settle_state" in
    running | degraded) ;;
    *) fail "the machine did not finish starting within 240 s (state: ${settle_state:-unknown})" ;;
  esac
}

need sshd
need ssh
settle
users=$(values USER)
addresses=$(values CLIENT_ADDRESS)
[ -n "$users" ] || fail "params: no USER"
[ -n "$addresses" ] || fail "params: no CLIENT_ADDRESS"
mkdir -p /run/sshd

expect() { # name wanted
  said=$(printf '%s\n' "$config" | awk -v name="$1" '$1 == name { print $2; exit }')
  # A server built without a method does not list it.
  [ "$said" = "$2" ] || { [ -z "$said" ] && [ "$2" = no ]; } \
    || fail "$1 is '$said' for $user from $address, expected '$2'"
}

for user in $users; do
  for address in $addresses; do
    config=$(sshd -T -C "user=$user,host=$address,addr=$address" 2>&1) || fail "sshd -T: $(printf '%s' "$config" | head -n 1)"
    expect pubkeyauthentication yes
    expect passwordauthentication no
    expect kbdinteractiveauthentication no
    expect permitemptypasswords no
    expect hostbasedauthentication no
    expect gssapiauthentication no
    expect kerberosauthentication no
  done
done

port=$(printf '%s\n' "$config" | awk '$1 == "port" { print $2; exit }')
for user in $users; do
  offered=""
  for _ in 1 2 3; do
    answer=$(timeout 30 ssh -F none -p "${port:-22}" -o BatchMode=yes -o PreferredAuthentications=none \
      -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o GlobalKnownHostsFile=/dev/null \
      -o LogLevel=ERROR "$user@127.0.0.1" true 2>&1 </dev/null) && fail "$user got in with no authentication at all"
    offered=$(printf '%s\n' "$answer" | sed -n 's/.*Permission denied (\(.*\))\..*/\1/p' | tail -n 1)
    [ -n "$offered" ] && break
    sleep 10
  done
  [ "$offered" = publickey ] || fail "the running server offers [$offered] to $user, expected [publickey]: $(printf '%s' "$answer" | tail -n 1)"
done
ok "keys only, for $(echo $users)"
