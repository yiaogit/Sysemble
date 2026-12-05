D=/var/tmp/m27; O=/work/m27/out
mkdir -p "$D" "$O"; chmod 700 "$D"
printf '%s' 'm2bpass' > "$D/pw"; chmod 600 "$D/pw"
printf '#!/bin/sh\ncat %s/pw\n' "$D" > "$D/askpass"; chmod 700 "$D/askpass"
export SSH_ASKPASS="$D/askpass" SSH_ASKPASS_REQUIRE=force
OPTS="-p 2222 -F /dev/null -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o GlobalKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=10 -o ServerAliveInterval=5 -o ServerAliveCountMax=3 -o NumberOfPasswordPrompts=1 -o PreferredAuthentications=password,keyboard-interactive -o PubkeyAuthentication=no -o ControlPath=$D/ctl -T"
run(){ name=$1; shift; start=$(python3 -c "import time;print(time.time())"); sh -c "$*" > "$O/$name.out" 2> "$O/$name.err"; rc=$?; end=$(python3 -c "import time;print(time.time())"); python3 -c "print('real %.3f' % (float('$end')-float('$start')))" > "$O/$name.time"; echo "==== $name rc=$rc" >> "$O/rc.txt"; cat "$O/$name.time" >> "$O/rc.txt"; }
