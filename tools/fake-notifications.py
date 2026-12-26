#!/usr/bin/env python3
"""A made-up notification server for checks, on the virtual desktop's session bus.

Usage: fake-notifications.py LOG COMMANDS. Appends one line to LOG for each notification:
its number, summary, body and action keys, separated by "|". A line "ID ACTION" written to the
file COMMANDS clicks that action of that notification.
"""
import os
import sys

from gi.repository import Gio, GLib

log, commands = sys.argv[1], sys.argv[2]
NAME = "org.freedesktop.Notifications"
PATH = "/org/freedesktop/Notifications"
XML = """<node><interface name="org.freedesktop.Notifications">
<method name="Notify">
  <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
  <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/>
  <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/><arg type="u" direction="out"/>
</method></interface></node>"""

address = os.environ["DBUS_SESSION_BUS_ADDRESS"]
if "/run/user/" in address:
    sys.exit("fake-notifications: refused: that is the live session's bus")
count = 0


def called(connection, sender, path, interface, method, parameters, invocation):
    global count
    count += 1
    _, _, _, summary, body, actions, _, _ = parameters.unpack()
    with open(log, "a") as out:
        out.write("|".join([str(count), summary, body, ",".join(actions[::2])]) + "\n")
    invocation.return_value(GLib.Variant("(u)", (count,)))


def click():
    if os.path.exists(commands):
        with open(commands) as source:
            lines = source.read().split("\n")
        os.remove(commands)
        for line in filter(None, lines):
            number, action = line.split()
            for signal, value in (("ActivationToken", "check-token"), ("ActionInvoked", action)):
                bus.emit_signal(None, PATH, NAME, signal, GLib.Variant("(us)", (int(number), value)))
    return True


bus = Gio.DBusConnection.new_for_address_sync(
    address,
    Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
    None,
    None,
)
bus.register_object(PATH, Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], called, None, None)
loop = GLib.MainLoop()
Gio.bus_own_name_on_connection(
    bus, NAME, Gio.BusNameOwnerFlags.NONE, lambda *_: print("ready", flush=True), lambda *_: loop.quit()
)
GLib.timeout_add(100, click)
loop.run()
