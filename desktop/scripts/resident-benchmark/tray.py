"""tray.py list | tray.py click <label>: reads or clicks the menu of the only tray item."""
import sys, time
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)

def call(name, path, interface, method, parameters):
    return bus.call_sync(name, path, interface, method, parameters, None, 0, 5000, None).unpack()

def prop(name, path, interface, key):
    return call(name, path, "org.freedesktop.DBus.Properties", "Get", GLib.Variant("(ss)", (interface, key)))[0]

items = prop("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems")
if not items:
    sys.exit("no tray item")
name, path = items[-1].split("/", 1)
menu = prop(name, "/" + path, "org.kde.StatusNotifierItem", "Menu")
layout = call(name, menu, "com.canonical.dbusmenu", "GetLayout", GLib.Variant("(iias)", (0, -1, [])))[1]
labels = {child[1].get("label", "").replace("_", ""): child[0] for child in layout[2]}
if sys.argv[1] == "list":
    print(" | ".join(filter(None, labels)))
else:
    wanted = sys.argv[2].split("|")
    target = next(labels[label] for label in wanted if label in labels)
    print(int(time.time() * 1000))  # The moment of the click.
    try:
        call(name, menu, "com.canonical.dbusmenu", "Event", GLib.Variant("(isvu)", (target, "clicked", GLib.Variant("i", 0), 0)))
    except GLib.Error as error:  # Quit may end the app before it answers.
        if "NoReply" not in error.message:
            raise
