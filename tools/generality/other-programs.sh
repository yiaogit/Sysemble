#!/usr/bin/env bash
# What other programs than our own say about the places a look found
# something, for those who judge the findings. As root, inside a workspace:
#
#   other-programs.sh <root> <findings.json>
#
# <root> is where the system is mounted (mounted.sh does that), and
# <findings.json> a list of {"rule", "what"}. Prints for each the rule, the
# place and the output of ls, stat, getfattr, file, readelf and the first
# lines of a text file; for an account, a setting, a driver or a mount the
# lines that speak of it. Nothing of the system is run.
set -euo pipefail
root=$(cd "$1" && pwd -P) findings=$2
command -v getfattr >/dev/null 2>&1 || { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq attr binutils file >/dev/null; } >&2
seen=""
jq -r '.[] | [.rule, .what] | @tsv' "$findings" | while IFS=$'\t' read -r rule what; do
  echo "### $rule | $what"
  case "$what" in
    /*) ;;
    *)
      # An account or a setting: what the files say about it.
      grep -nE "^$(printf '%s' "$what" | sed 's/[][\.*^$(){}?+|/]/\\&/g')(:|[[:space:]]|=)" "$root/etc/passwd" "$root/etc/shadow" "$root/etc/group" 2>/dev/null | sed "s#$root##; s#:\\\$[^:]*:#:<hash>:#" | head -5 || true
      grep -rnsiE "^[[:space:]]*#?[[:space:]]*$(printf '%s' "$what" | sed 's/[][\.*^$(){}?+|/]/\\&/g')([[:space:]]|=)" "$root/etc/ssh" "$root/etc/sysctl.conf" "$root/etc/sysctl.d" "$root/usr/lib/sysctl.d" 2>/dev/null | sed "s#$root##" | head -5 || true
      case "$rule" in
        kernel-settings)
          # How the kernel was built, wherever that is written down.
          grep -sE "^(# )?$what[ =]" "$root"/boot/config* "$root"/usr/lib/modules/*/config "$root"/lib/modules/*/config "${BESIDE:-/nowhere}"/*/config* 2>/dev/null |
            sed "s#$root##" | sort -u | head -6 || true
          grep -hrsE '^[[:space:]]*(linux|options|append|APPEND)[[:space:]]' "$root/boot/grub/grub.cfg" "$root/boot/loader/entries" "$root/boot/extlinux" 2>/dev/null | sort -u | head -2 | cut -c1-300 || true ;;
        unneeded-drivers-kept-out)
          name=$(printf '%s' "$what" | tr _ -) other=$(printf '%s' "$what" | tr - _)
          find "$root/usr/lib/modules" "$root/lib/modules" -xdev '(' -name "$name.ko*" -o -name "$other.ko*" ')' 2>/dev/null | sed "s#$root##" | sort -u | head -3 || true
          grep -hE "/($name|$other)\.ko" "$root"/usr/lib/modules/*/modules.builtin "$root"/lib/modules/*/modules.builtin 2>/dev/null | sort -u | sed 's/^/built in: /' | head -2 || true
          # Another driver that needs it brings it in, by names of its own.
          { echo "$other"; grep -hE "^[^:]+:.*/($name|$other)\.ko" "$root"/usr/lib/modules/*/modules.dep "$root"/lib/modules/*/modules.dep 2>/dev/null |
            sed 's/:.*//; s#.*/##; s/\.ko.*//' | tr - _ | sort -u | head -8; } | while read -r one; do
            grep -hE "[[:space:]]$one\$" "$root"/usr/lib/modules/*/modules.alias "$root"/lib/modules/*/modules.alias 2>/dev/null | sort -u | head -3 || true
          done || true
          grep -rnsE "($name|$other)([[:space:]]|\$)" "$root/etc/modprobe.d" "$root/usr/lib/modprobe.d" "$root/lib/modprobe.d" 2>/dev/null | sed "s#$root##" | sort -u | head -4 || true ;;
      esac
      continue ;;
  esac
  case "$seen" in *"|$what|"*) echo "(as above)"; continue ;; esac
  seen="$seen|$what|"
  path=$root$what
  if [ "$rule" = mounts-restricted ]; then
    # Who mounts it, and how.
    grep -nsE "^[^#]*[[:space:]]$what[[:space:]]" "$root/etc/fstab" | sed 's/^/fstab: /' || true
    grep -rlsE "^Where=$what/?\$" "$root/etc/systemd/system" "$root/usr/lib/systemd/system" 2>/dev/null | sort -u | while read -r unit; do
      echo "${unit#"$root"}:" "$(grep -E '^(What|Where|Type|Options)=' "$unit" | tr '\n' ' ')"
    done || true
  fi
  ls -ldn "$path" 2>&1 | sed "s#$root##" || true
  stat -c 'mode %a owner %u group %g type %F links %h device %t,%T' "$path" 2>&1 | sed "s#$root##" || true
  if [ -f "$path" ] && [ ! -L "$path" ]; then
    getfattr -h -d -m - "$path" 2>/dev/null | grep -v '^#' | grep . | head -5 || true
    file -b "$path" | cut -c1-300
    case "$(head -c 4 "$path" | od -An -tx1 | tr -d ' \n')" in
      7f454c46) readelf -W -h -l -d "$path" 2>/dev/null | grep -E 'Type:|Machine:|interpreter|NEEDED|RPATH|RUNPATH|GNU_STACK|GNU_RELRO|FLAGS' | sed 's/^ */  /' | head -30 || true ;;
      *) if head -c 4096 "$path" | LC_ALL=C grep -qP '\x00'; then :; else grep -vE '^[[:space:]]*(#|$)' "$path" | head -12 | cut -c1-200 | sed -E 's/([A-Za-z0-9+/]{40})[A-Za-z0-9+/=]+/\1.../; s/^/  | /' || true; fi ;;
    esac
  fi
done
