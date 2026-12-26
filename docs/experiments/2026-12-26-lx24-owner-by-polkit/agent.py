#!/usr/bin/env python3
"""An authentication agent for one process that never asks for a password: it
writes down what polkit wants to have asked, and then dismisses it, or says
that it has asked, or leaves it open until polkit takes it back.

  agent.py PID LANG OUT dismiss|answer|wait
"""

import json
import sys

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

PATH = "/lx24/agent"
AGENT = "org.freedesktop.PolicyKit1.AuthenticationAgent"


class Dismissed(dbus.DBusException):
    _dbus_error_name = "org.freedesktop.PolicyKit1.Error.Cancelled"


def main(pid, lang, out, what):
    said = {"cancelled": False}

    def write():
        with open(out, "w") as file:
            json.dump(said, file, ensure_ascii=False)

    class Agent(dbus.service.Object):
        @dbus.service.method(AGENT, in_signature="sssa{ss}sa(sa{sv})", out_signature="",
                             async_callbacks=("done", "refuse"))
        def BeginAuthentication(self, action, message, icon, details, cookie, identities, done, refuse):
            said.update(action=action, message=message, icon=icon,
                        identities=[[str(kind), {str(k): int(v) for k, v in of.items()}] for kind, of in identities])
            write()
            if what == "dismiss":
                refuse(Dismissed("the user closed it"))
            elif what == "answer":
                done()

        @dbus.service.method(AGENT, in_signature="s", out_signature="")
        def CancelAuthentication(self, cookie):
            said["cancelled"] = True
            write()

    DBusGMainLoop(set_as_default=True)
    bus = dbus.SystemBus()
    agent = Agent(bus, PATH)  # noqa: F841
    with open("/proc/%s/stat" % pid) as file:
        started = int(file.read().rsplit(")", 1)[1].split()[19])
    subject = ("unix-process", {"pid": dbus.UInt32(pid), "start-time": dbus.UInt64(started)})
    polkit = dbus.Interface(bus.get_object("org.freedesktop.PolicyKit1", "/org/freedesktop/PolicyKit1/Authority"),
                            "org.freedesktop.PolicyKit1.Authority")
    polkit.RegisterAuthenticationAgent(subject, lang, PATH)
    print("ready", flush=True)
    GLib.MainLoop().run()


if __name__ == "__main__":
    main(int(sys.argv[1]), *sys.argv[2:5])
