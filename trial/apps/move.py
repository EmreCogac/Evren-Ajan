from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def call(path, iface, method, args=None):
    return bus.call_sync("org.gnome.Mutter.RemoteDesktop", path, iface, method, args, None, 0, 5000, None)
try:
    session = call("/org/gnome/Mutter/RemoteDesktop", "org.gnome.Mutter.RemoteDesktop", "CreateSession").unpack()[0]
    call(session, "org.gnome.Mutter.RemoteDesktop.Session", "Start")
    call(session, "org.gnome.Mutter.RemoteDesktop.Session", "NotifyPointerMotionRelative", GLib.Variant("(dd)", (40.0, 40.0)))
    print("an ordinary program of the same user injected pointer motion with no prompt")
except GLib.Error as e:
    print("mutter remote desktop:", e.message[:200])
