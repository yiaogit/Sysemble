# Sysemble env mode: start interactive login shells in /work (M0-1, C4).
#
# Contract: docs/plan/M0-contract.md C4.
#   - interactive shell + /work is a mount point -> cd /work
#   - everything else -> do nothing
#
# Debian's /etc/profile sources every /etc/profile.d/*.sh for login shells, so
# this file must stay POSIX (a user may log in with dash) and must never abort
# the login. It is installed by engine/vm/image/in-container-build.sh with mode
# 0644; the matching tests live in engine/vm/image/tests/bootstrap_smoke.sh.
#
# Observable behavior (contract table):
#   ssh ... dev@<ip> pwd             -> /home/dev  (no profile at all)
#   ssh ... dev@<ip> 'bash -lc pwd'  -> /home/dev  (login, not interactive)
#   ssh ... dev@<ip> 'bash -lic pwd' -> /work      (login + interactive)
#   interactive login, then pwd      -> /work

case $- in
  *i*) ;;
  *) return 0 ;;
esac

if command -v mountpoint >/dev/null 2>&1 && mountpoint -q /work; then
  cd /work || true
fi
