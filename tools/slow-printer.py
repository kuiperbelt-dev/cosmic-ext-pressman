#!/usr/bin/env python3
"""The made-up device behind the rig's printers: a raw socket printer that takes each job and
keeps the connection open for a while, so the job stays on the printer.

Usage: slow-printer.py DIR SECONDS. Writes its port to DIR/device.port. A job is let go after
SECONDS, and not while DIR/device-busy exists.
"""
import os
import socket
import sys
import threading
import time

directory, seconds = sys.argv[1], float(sys.argv[2])
busy = os.path.join(directory, "device-busy")


def take(connection):
    start = time.monotonic()
    with connection:
        try:
            while connection.recv(65536):
                pass
            while os.path.exists(busy) or time.monotonic() - start < seconds:
                time.sleep(0.05)
        except OSError:
            pass


listener = socket.create_server(("127.0.0.1", 0))
with open(os.path.join(directory, "device.port.new"), "w") as out:
    out.write(str(listener.getsockname()[1]))
os.rename(os.path.join(directory, "device.port.new"), os.path.join(directory, "device.port"))
while True:
    threading.Thread(target=take, args=(listener.accept()[0],), daemon=True).start()
