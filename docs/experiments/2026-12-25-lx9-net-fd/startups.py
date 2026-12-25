"""Sessions that fail when many start at once: is it sshd's MaxStartups or the way there?"""
from common import *
for spec, marker in (({"egress_off": True}, "sysemble.egress=off"), ({}, "")):
    with Guest(spec, marker) as v:
        v.ready(); name = v.at["netdev"].split(",")[0]; info(f"{name}: sshd's setting", v.sh("sudo -n sshd -T | grep -i ^maxstartups")[1])
        for _ in range(2): info(f"{name}: 30 at once (ok, seconds, errors)", many(v, 30, "echo ok"))
        v.sh("echo MaxStartups 200 | sudo -n tee /etc/ssh/sshd_config.d/00-trial.conf; sudo -n systemctl reload ssh"); time.sleep(1)
        for _ in range(3): n = many(v, 60, "echo ok"); check(f"{name}: with MaxStartups 200, 60 at once", n[0] == 60, n)
