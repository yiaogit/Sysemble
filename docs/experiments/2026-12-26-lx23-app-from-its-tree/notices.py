#!/usr/bin/env python3
"""A notification service for the trial: writes down what it is asked to show,
one JSON object a line, and says "clicked" for the last one when a file named
OUT.click appears.

  notices.py OUT      needs a session bus, python3-dbus and python3-gi
"""

import json
import os
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

NAME = "org.freedesktop.Notifications"


class Service(dbus.service.Object):
    def __init__(self, bus, out):
        super().__init__(bus, "/org/freedesktop/Notifications")
        self.out, self.last = out, 0
        GLib.timeout_add(100, self.look)

    def look(self):
        if os.path.exists(self.out + ".click"):
            os.unlink(self.out + ".click")
            self.ActionInvoked(self.last + 7, "default")  # Somebody else's.
            self.ActionInvoked(self.last, "default")
        return True

    @dbus.service.method(NAME, out_signature="as")
    def GetCapabilities(self):
        return ["body", "body-markup", "actions"]

    @dbus.service.method(NAME, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, summary, body, actions, hints, timeout):
        self.last += 1
        with open(self.out, "a") as file:
            file.write(json.dumps({"number": self.last, "app": app, "icon": icon, "summary": summary, "body": body,
                                   "actions": list(actions), "entry": hints.get("desktop-entry")}) + "\n")
        return self.last

    @dbus.service.signal(NAME, signature="us")
    def ActionInvoked(self, number, action):
        pass


dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
session = dbus.SessionBus()
name = dbus.service.BusName(NAME, session)
service = Service(session, sys.argv[1])
open(sys.argv[1], "a").close()
GLib.MainLoop().run()
