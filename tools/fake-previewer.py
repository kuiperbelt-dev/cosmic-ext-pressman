#!/usr/bin/env python3
"""A made-up cosmic-ext-previewer for checks, on the virtual desktop's session bus.

Usage: fake-previewer.py LOG COMMANDS. ShowFile appends "show MODE SHA256 PATH" to LOG, read from
the file at that moment; the same file again closes the preview, as Close and a line "closed"
written to the file COMMANDS do. Closing appends "closed" and sends the Closed signal.
"""
import hashlib
import os
import stat
import sys
import urllib.parse

from gi.repository import Gio, GLib

log, commands = sys.argv[1], sys.argv[2]
NAME = "io.github.prestonbrown.cosmic-ext-previewer"
INTERFACE = "io.github.prestonbrown.cosmic_ext_previewer1"
PATH = "/io/github/prestonbrown/cosmic_ext_previewer"
XML = f"""<node><interface name="{INTERFACE}">
<method name="ShowFile"><arg type="s" direction="in"/><arg type="s" direction="in"/></method>
<method name="Close"/>
<signal name="Closed"/>
</interface></node>"""

address = os.environ["DBUS_SESSION_BUS_ADDRESS"]
if "/run/user/" in address:
    sys.exit("fake-previewer: refused: that is the live session's bus")
showing = None


def say(line):
    with open(log, "a") as out:
        out.write(line + "\n")


def close():
    global showing
    if showing is None:
        return
    showing = None
    say("closed")
    bus.emit_signal(None, PATH, INTERFACE, "Closed", None)


def called(connection, sender, path, interface, method, parameters, invocation):
    global showing
    if method == "ShowFile":
        uri = parameters.unpack()[0]
        if uri == showing:
            close()
        else:
            showing = uri
            file = urllib.parse.unquote(uri.removeprefix("file://"))
            mode = stat.S_IMODE(os.stat(file).st_mode)
            with open(file, "rb") as source:
                digest = hashlib.sha256(source.read()).hexdigest()
            say(f"show {mode:o} {digest} {file}")
    else:
        close()
    invocation.return_value(None)


def told():
    if os.path.exists(commands):
        os.remove(commands)
        close()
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
GLib.timeout_add(100, told)
loop.run()
