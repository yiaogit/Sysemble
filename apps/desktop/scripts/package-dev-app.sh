#!/bin/bash
# One-command development build of the self-contained Sysemble.app.
#
# This wrapper calls the shared macOS packager (engine/vm/bundle/package-macos.sh),
# which reuses the frozen payload bundle and the existing signing/verification
# code. Output goes to apps/desktop/dist (ignored by git) unless overridden.
#
#   apps/desktop/scripts/package-dev-app.sh
#   apps/desktop/scripts/package-dev-app.sh --out /tmp/Sysemble.app-dir
#
# Prerequisites: the release binaries, the signed helper, sysemble-guest
# (tools/build-guest.sh) and engine/vm/bundle/build (build-bundle.sh).
set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(cd "$script_dir/../../.." && pwd -P)"

bundle="$repo_root/engine/vm/bundle/build/bundle.json"
image_manifest="$repo_root/engine/vm/image/build/sysemble-vm.json"
need_bundle=0
if [ ! -f "$bundle" ]; then
    need_bundle=1
elif [ -f "$image_manifest" ]; then
    image_version=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$image_manifest")
    bundle_version=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["vm_version"])' "$bundle")
    [ "$image_version" = "$bundle_version" ] || need_bundle=1
fi
if [ "$need_bundle" = 1 ]; then
    bash "$repo_root/engine/vm/bundle/build-bundle.sh" --app-min-version 0.0.1
fi

exec bash "$repo_root/engine/vm/bundle/package-macos.sh" --build "$@"
