#!/bin/bash
# carry.sh [bin]: put the suite, the images and the programs into that machine.
here=$(cd "$(dirname "$0")" && pwd); main=$here/../..; trial=$main/target/l3/trial
in="bash $here/in.sh"
$in 'mkdir -p ~/sysemble/target/debug ~/bin' || exit 1
$in 'tar xzf - -C ~/bin && cp ~/bin/sysemble ~/bin/sysemble-testhost ~/bin/sysemble-verify ~/sysemble/target/debug/' < "$here/bin.tar.gz"
[ "${1:-}" = bin ] && exit 0
git -C "$trial" archive HEAD | $in 'tar xf - -C ~/sysemble'
tar -C "$trial" -cf - target/guest | $in 'tar xf - -C ~/sysemble'
tar -C "$main" -Scf - engine/vm/image/build target/checker | gzip -1 | $in 'tar xzSf - -C ~/sysemble'
[ -d "$trial/target/e2e-cache/mp" ] && tar -C "$trial" -Scf - target/e2e-cache/mp | gzip -1 | $in 'tar xzSf - -C ~/sysemble'
$in 'du -sh ~/sysemble/engine/vm/image/build ~/sysemble/target/*; ls -la ~/bin'
echo "END carry"
