#!/bin/sh
set -u
D=/var/tmp/m27; O=/work/m27/out; rm -rf "$D"; rm -rf "$O"; mkdir -m 700 "$D" "$O"
printf '%s' 'm2bpass' > "$D/pw"; chmod 600 "$D/pw"
printf '#!/bin/sh\ncat %s/pw\n' "$D" > "$D/askpass"; chmod 700 "$D/askpass"
export SSH_ASKPASS="$D/askpass" SSH_ASKPASS_REQUIRE=force
OPTS="-p 2222 -F /dev/null -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o GlobalKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=10 -o ServerAliveInterval=5 -o ServerAliveCountMax=3 -o NumberOfPasswordPrompts=1 -o PreferredAuthentications=password,keyboard-interactive -o PubkeyAuthentication=no -o ControlPath=$D/ctl -T"
run(){ name=$1; shift; start=$(python3 -c "import time;print(time.time())"); sh -c "$*" > "$O/$name.out" 2> "$O/$name.err"; rc=$?; end=$(python3 -c "import time;print(time.time())"); python3 -c "print('real %.3f' % (float('$end')-float('$start')))" > "$O/$name.time"; echo "==== $name rc=$rc" >> "$O/rc.txt"; cat "$O/$name.time" >> "$O/rc.txt"; }
run q1_master "ssh $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null"
run q1_check "ssh $OPTS -O check m2btest@127.0.0.1"
run q1_ls "ls -l $D/ctl"
run q1_ps "ps -eo pid,ppid,sid,args | grep 'ssh .*m2btest@127.0.0.1' | grep -v grep"
run q1_nosetsid "ssh $OPTS -O exit m2btest@127.0.0.1; sleep 0.2; SSH_ASKPASS=$D/askpass SSH_ASKPASS_REQUIRE=force ssh $OPTS -o ControlMaster=yes -N -f m2btest@127.0.0.1 </dev/null; ssh $OPTS -O check m2btest@127.0.0.1"
run q1_versions "ssh -V"
run q1_guest_sshd "sshd -V"
