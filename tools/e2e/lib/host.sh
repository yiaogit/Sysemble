#!/usr/bin/env bash
# What the checks of tools/e2e/runtime_real.sh need of the host and what
# differs between the two hosts: an Apple Silicon Mac and an x86_64 Linux
# machine with KVM (design 0037). The platform is chosen once, here; the
# checks call these and do not ask again.
#
# Requires bash (macOS bash 3.2 is enough).

HOST_OS=$(uname -s)

case "$HOST_OS" in
Linux)
  SHA256="sha256sum"           # reads files or standard input, digest first
  GUEST_ARCH=x86_64            # what `uname -m` says in a workspace
  DEBIAN_ARCH=amd64            # the same, as Debian calls it
  HOST_SYSTEM=Linux            # as the evidence names it
  HOST_READS_SCREENS=0         # whether text is read off a picture here
  HOST_WINDOWS=0               # whether a machine can have a window here
  HOST_SOUND=0                 # and sound
  PEER_DISK="virtio-blk cached+fdatasync" # what a peer target has
  PEER_KEYBOARD=ps/2
  PEER_BOOT='^efi, [^ /]+ sha256 [0-9a-f]{64}, new variable store from [^ /]+ sha256 [0-9a-f]{64}$'
  # One that starts from a local image, with the image's variable store.
  PEER_BOOT_LOCAL='^efi, [^ /]+ sha256 [0-9a-f]{64}, variable store of the local image, sha256 [0-9a-f]{64}$'
  HOST_HELPER=engine/vm/linux/target/release/sysemble-vm
  HOST_CARGO=cargo
  # Checkpoints are copies of a 12 GiB disk, and /tmp is often in memory.
  HOST_TMP=/var/tmp
  HOST_NET="its own network"   # what a workspace's address lies in
  AWAKE_BY=systemd-inhibit     # what keeps the host from going to sleep

  host_supported() {
    [ "$(uname -m)" = "x86_64" ] || { printf 'SKIP not x86_64 Linux\n'; return 1; }
    { [ -r /dev/kvm ] && [ -w /dev/kvm ]; } || { printf 'SKIP /dev/kvm cannot be opened\n'; return 1; }
  }
  host_version() { uname -r; } # as the evidence has it
  # The host's own address on the network it goes out by, when it has one.
  host_lan_address() { ip -4 -o route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p'; }
  host_memory_mb() { awk '/^MemTotal:/ { print int($2 / 1024) }' /proc/meminfo; }
  # The distribution's own, wherever the user has it.
  use_toolchain() { :; }
  use_fsck_toolchain() { :; }

  file_bytes() { stat -c '%s' "$1"; }
  file_blocks() { stat -c '%b' "$1"; } # of 512 bytes
  file_inode() { stat -c '%i' "$1"; }
  file_mode() { stat -c '%a' "$1"; }
  file_uid() { stat -c '%u' "$1"; }
  file_gid() { stat -c '%g' "$1"; }
  clone_file() { cp --reflink=auto --sparse=always "$1" "$2"; }
  clone_tree() { cp -R --reflink=auto --sparse=always "$1/." "$2/"; } # into a directory that is there

  # any_running PID...: whether one of these processes is still there. One that
  # has ended and that its parent has not asked about yet is not: the runtime
  # asks after a helper only when it next needs it.
  any_running() {
    local pid state
    for pid in "$@"; do
      state=$(ps -o stat= -p "$pid" 2>/dev/null)
      case "$state" in ''|Z*|X*) ;; *) return 0 ;; esac
    done
    return 1
  }
  # `sysemble-vm connect` carries an SSH connection and is no machine.
  vm_helpers() { # [workspace]
    if [ -n "${1:-}" ]; then
      pgrep -f "^/[^ ]*sysemble-vm serve .*--name $1( |\$)" 2>/dev/null
    else
      pgrep -f '^/[^ ]*sysemble-vm serve' 2>/dev/null
    fi
  }
  dev_helper() { vm_helpers dev; } # the one that runs now
  # Number and command line of every process that the pattern finds.
  process_lines() { pgrep -af "$1" 2>/dev/null; } # pattern
  # The machine is not in the helper but in the programs it started, and has
  # gone only when they have.
  vm_processes() { # helper
    local child
    [ -n "$1" ] || return 0
    printf '%s\n' "$1"
    for child in $(pgrep -P "$1" 2>/dev/null); do vm_processes "$child"; done
  }
  machine_outlived() { any_running "$@"; } # what vm_processes named before

  # The guest's address answers nobody on the host. The way in is the one the
  # workspace shows its user: the ProxyCommand of its `ssh.command`, read as
  # a shell reads the pasted line.
  guest_route() { # known_hosts
    local word words
    words=$(jq -r '.ssh.command // empty' "${1%/ssh/known_hosts}/workspace.json" 2>/dev/null)
    eval "set -- $words"
    for word in "$@"; do
      case "$word" in ProxyCommand=*) printf '%s' "$word"; return 0 ;; esac
    done
    return 1
  }
  guest_ssh() { # known_hosts ssh-argument...
    local route
    route=$(guest_route "$1") || { printf 'no way into the guest of %s\n' "$1" >&2; return 255; }
    shift
    ssh -o "$route" "$@"
  }
  # The same into the machine of a verdict: its helper says where.
  runner_ssh() { # its directory, ssh-argument...
    local socket="" _
    # The helper writes it down a moment after the guest says its address.
    for _ in $(seq 1 20); do
      socket=$(jq -r '.ssh_socket // empty' "$1/state.json" 2>/dev/null)
      [ -z "$socket" ] && [ -d "$1" ] || break
      sleep 0.5
    done
    [ -n "$socket" ] || { printf 'no way into the machine of %s\n' "$1" >&2; return 255; }
    shift
    ssh -o "ProxyCommand='$HELPER' connect '$socket'" "$@"
  }

  ppm_to_png() { python3 "$ROOT/tools/e2e/lib/ppm_to_png.py" "$1" "$2"; }

  # There is no bridge on the host: every machine has a network to itself,
  # with the documented addresses (design 0037 4.2).
  host_bridge() { printf '192.168.64.1 0xffffff00\n'; }

  # `systemd-inhibit` starts its command, a `cat`, once it holds the lock.
  # One that could not get it is seen for a moment too, without a `cat`.
  awake_holders() { # runtime
    local holder
    for holder in $(pgrep -P "$1" -f "$AWAKE_BY" 2>/dev/null); do
      pgrep -P "$holder" -x cat >/dev/null 2>&1 && printf '%s\n' "$holder"
    done
  }
  ;;
*)
  SHA256="shasum -a 256"
  GUEST_ARCH=aarch64
  DEBIAN_ARCH=arm64
  HOST_SYSTEM=macOS
  HOST_READS_SCREENS=1
  HOST_WINDOWS=1
  HOST_SOUND=1
  PEER_DISK="virtio-blk cached+fsync"
  PEER_KEYBOARD=usb
  PEER_BOOT='^efi, new variable store$'
  PEER_BOOT_LOCAL='^efi, variable store of the local image, sha256 [0-9a-f]{64}$'
  HOST_HELPER=engine/vm/macos/.build/release/sysemble-vm
  HOST_CARGO=""                # that of use_toolchain
  HOST_TMP=/tmp
  HOST_NET="host bridge"
  AWAKE_BY=caffeinate

  host_supported() {
    [ "$HOST_OS" = "Darwin" ] || { printf 'SKIP not macOS\n'; return 1; }
    [ "$(uname -m)" = "arm64" ] || { printf 'SKIP not Apple Silicon\n'; return 1; }
  }
  host_version() { sw_vers -productVersion; }
  host_lan_address() {
    local card
    card=$(route -n get default 2>/dev/null | awk '/interface:/{print $2}')
    ipconfig getifaddr "${card:-none}" 2>/dev/null
  }
  host_memory_mb() { echo $(( $(sysctl -n hw.memsize) / 1048576 )); }
  use_toolchain() { # repository
    export CARGO_HOME="$1/../.tools/cargo"
    export RUSTUP_HOME="$1/../.tools/rustup"
    export PATH="$CARGO_HOME/bin:$PATH"
    HOST_CARGO="$CARGO_HOME/bin/cargo"
  }
  use_fsck_toolchain() {
    export CARGO_HOME="/Users/yiao/Documents/linux软件设计框架/.tools/cargo"
    export RUSTUP_HOME="/Users/yiao/Documents/linux软件设计框架/.tools/rustup"
    export PATH="/Users/yiao/Documents/linux软件设计框架/.tools/cargo/bin:$PATH"
  }

  file_bytes() { stat -f '%z' "$1"; }
  file_blocks() { stat -f '%b' "$1"; }
  file_inode() { stat -f '%i' "$1"; }
  file_mode() { stat -f '%Lp' "$1"; }
  file_uid() { stat -f '%u' "$1"; }
  file_gid() { stat -f '%g' "$1"; }
  clone_file() { cp -c "$1" "$2" 2>/dev/null || cp "$1" "$2"; }
  clone_tree() { cp -cR "$1/." "$2/" 2>/dev/null || cp -R "$1/." "$2/"; }

  any_running() { # pid...
    local pid
    for pid in "$@"; do
      kill -0 "$pid" 2>/dev/null && return 0
    done
    return 1
  }
  vm_helpers() { # [workspace]
    if [ -n "${1:-}" ]; then
      pgrep -f "^/[^ ]*sysemble-vm.*--name $1( |\$)" 2>/dev/null
    else
      pgrep -f '^/[^ ]*sysemble-vm' 2>/dev/null
    fi
  }
  dev_helper() { vm_helpers dev; } # the one that runs now
  process_lines() { pgrep -fl "$1" 2>/dev/null; } # pattern
  # The machine is in the helper.
  vm_processes() { printf '%s\n' "$1"; } # helper
  machine_outlived() { return 1; }

  guest_ssh() { # known_hosts ssh-argument...
    shift
    ssh "$@"
  }
  runner_ssh() { # its directory, ssh-argument...
    shift
    ssh "$@"
  }

  ppm_to_png() { sips -s format png "$1" --out "$2" >/dev/null 2>&1; }

  host_bridge() {
    /sbin/ifconfig 2>/dev/null | awk '/^[A-Za-z0-9]+:/{iface=$1} iface ~ /^bridge/ && $1=="inet"{print $2, $4; exit}'
  }

  awake_holders() { pgrep -P "$1" -fl "$AWAKE_BY" 2>/dev/null; } # runtime
  ;;
esac
