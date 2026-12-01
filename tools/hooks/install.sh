#!/usr/bin/env bash
# Install or remove the Sysemble pre-push hook in the current repository.
#
# The installed hook is a short forwarder to tools/hooks/pre-push in this
# checkout, so the real logic follows the repository. Nothing here changes
# core.hooksPath.

set -u

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd -P) || exit 1
REPO=$(cd "$SCRIPT_DIR/../.." && pwd -P) || exit 1
FORCE=0
UNINSTALL=0

usage() {
  cat <<'EOF'
Usage: bash tools/hooks/install.sh [--force | --uninstall]

  (no option)   install the pre-push hook if no other hook is installed
  --force       replace an existing pre-push hook that this script did not install
  --uninstall   remove the hook, but only if this script installed it
  -h, --help    show this help

The hook is installed as <git dir>/hooks/pre-push. It forwards to
tools/hooks/pre-push in this checkout. core.hooksPath is never changed.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --force)
      FORCE=1
      shift
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      printf 'error: unknown argument: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

CONTENT="$REPO/tools/hooks/pre-push"
if [ ! -f "$CONTENT" ]; then
  printf 'error: missing hook implementation: %s\n' "$CONTENT" >&2
  exit 1
fi

GIT_DIR=$(git -C "$REPO" rev-parse --git-dir 2>/dev/null) || {
  printf 'error: %s is not inside a git work tree\n' "$REPO" >&2
  exit 1
}
case "$GIT_DIR" in
  /*) ;;
  *) GIT_DIR="$REPO/$GIT_DIR" ;;
esac
HOOKS_DIR="$GIT_DIR/hooks"
TARGET="$HOOKS_DIR/pre-push"
MARKER='# sysemble pre-push forwarder (installed by tools/hooks/install.sh)'

is_ours() {
  [ -f "$TARGET" ] && grep -Fq "$MARKER" "$TARGET"
}

if [ "$UNINSTALL" -eq 1 ]; then
  if [ ! -e "$TARGET" ]; then
    printf 'sysemble pre-push hook is not installed in %s\n' "$REPO"
    exit 0
  fi
  if is_ours; then
    rm -f "$TARGET" || {
      printf 'error: cannot remove %s\n' "$TARGET" >&2
      exit 1
    }
    printf 'removed %s\n' "$TARGET"
    exit 0
  fi
  printf 'error: %s exists but was not installed by this script; not removing it.\n' "$TARGET" >&2
  exit 1
fi

if [ -e "$TARGET" ] && ! is_ours; then
  if [ "$FORCE" -ne 1 ]; then
    printf 'error: %s already exists and was not installed by this script.\n' "$TARGET" >&2
    printf '       Re-run with --force to overwrite it.\n' >&2
    exit 1
  fi
  printf 'warning: overwriting existing pre-push hook: %s\n' "$TARGET" >&2
fi

mkdir -p "$HOOKS_DIR" || {
  printf 'error: cannot create %s\n' "$HOOKS_DIR" >&2
  exit 1
}

TMP_HOOK="$TARGET.tmp.$$"
{
  printf '#!/usr/bin/env bash\n'
  printf '%s\n' "$MARKER"
  printf 'exec bash %q "$@"\n' "$CONTENT"
} >"$TMP_HOOK" || {
  rm -f "$TMP_HOOK"
  printf 'error: cannot write %s\n' "$TMP_HOOK" >&2
  exit 1
}
chmod 755 "$TMP_HOOK" || {
  rm -f "$TMP_HOOK"
  printf 'error: cannot make %s executable\n' "$TMP_HOOK" >&2
  exit 1
}
mv -f "$TMP_HOOK" "$TARGET" || {
  rm -f "$TMP_HOOK"
  printf 'error: cannot install %s\n' "$TARGET" >&2
  exit 1
}

printf 'installed %s\n' "$TARGET"
if git -C "$REPO" config --get core.hooksPath >/dev/null 2>&1; then
  printf 'warning: core.hooksPath is set; git will not use %s until it is unset.\n' "$TARGET" >&2
fi
