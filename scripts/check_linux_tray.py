"""Closes the main window of a Linux build and checks that it goes to the tray
(issue #76): the window is gone, the app runs on, and a click on the icon
brings the window back.

    dbus-run-session -- python3 scripts/check_linux_tray.py <download_craft> x11|wayland

Needs Xvfb (x11) or weston with XWayland (wayland), python3-dbus, python3-gi
and python3-xlib. The tray is a small stand-in for the desktop's own.
"""
import json, os, re, subprocess, sys, tempfile, threading, time

import dbus, dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
from Xlib import X, display
from Xlib.protocol import event

exe, mode = os.path.abspath(sys.argv[1]), sys.argv[2]
work = tempfile.mkdtemp()
WATCHER = "org.kde.StatusNotifierWatcher"
items = []


class Tray(dbus.service.Object):
    @dbus.service.method(WATCHER, in_signature="s", sender_keyword="sender")
    def RegisterStatusNotifierItem(self, service, sender=None):
        items.append(sender if service.startswith("/") else service)

    @dbus.service.method(WATCHER, in_signature="s")
    def RegisterStatusNotifierHost(self, service):
        pass

    def props(self):
        return {"IsStatusNotifierHostRegistered": True, "ProtocolVersion": dbus.Int32(0),
                "RegisteredStatusNotifierItems": dbus.Array(items, signature="s")}

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ss", out_signature="v")
    def Get(self, iface, name):
        return self.props()[name]

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, iface):
        return self.props()


def wait(what, test, secs=40):
    end = time.time() + secs
    while time.time() < end:
        got = test()
        if got:
            print("ok:", what, flush=True)
            return got
        time.sleep(0.3)
    raise SystemExit("FAILED: " + what)


DBusGMainLoop(set_as_default=True)
dbus.mainloop.glib.threads_init()
bus = dbus.SessionBus()
name = dbus.service.BusName(WATCHER, bus)
tray = Tray(bus, "/StatusNotifierWatcher")
threading.Thread(target=GLib.MainLoop().run, daemon=True).start()

env = dict(os.environ, DOWNLOAD_CRAFT_DATA=os.path.join(work, "data"), LIBGL_ALWAYS_SOFTWARE="1")
env.pop("WAYLAND_DISPLAY", None)
if mode == "x11":
    screen = subprocess.Popen(["Xvfb", ":77", "-screen", "0", "1280x800x24"])
    env["DISPLAY"] = ":77"
else:
    env["XDG_RUNTIME_DIR"] = os.path.join(work, "run")
    os.mkdir(env["XDG_RUNTIME_DIR"], 0o700)
    env.pop("DISPLAY", None)
    log = os.path.join(work, "weston.log")
    screen = subprocess.Popen(["weston", "--backend=headless-backend.so", "--xwayland", "--socket=wayland-7", "--idle-time=0", "--log=" + log], env=env)
    found = wait("the Wayland desktop runs", lambda: os.path.exists(log) and re.search(r"listening on display (:\d+)", open(log).read()))
    env.update(DISPLAY=found.group(1), WAYLAND_DISPLAY="wayland-7", XDG_SESSION_TYPE="wayland")

os.makedirs(env["DOWNLOAD_CRAFT_DATA"])
with open(os.path.join(env["DOWNLOAD_CRAFT_DATA"], "ui.json"), "w") as f:
    json.dump({"close_to_tray": True, "setup_at_start": False, "update_check_on": False, "update_auto": False}, f)

app = None
try:
    def connect():
        try:
            return display.Display(env["DISPLAY"])
        except Exception:
            return None

    d = wait("the X display answers", connect)
    app = subprocess.Popen([exe], env=env)

    def windows(w):
        for c in w.query_tree().children:
            yield c
            yield from windows(c)

    def main_window():
        assert app.poll() is None, "the app ended"
        for w in windows(d.screen().root):
            try:
                if w.get_wm_name() == "Download Craft" and w.get_wm_protocols() and w.get_attributes().map_state == X.IsViewable:
                    return w
            except Exception:
                pass

    wait("the icon is in the tray", lambda: items)
    win = wait("the window shows", main_window)
    time.sleep(3)
    shown = lambda: win.get_attributes().map_state == X.IsViewable
    for turn in (1, 2):
        delete = event.ClientMessage(window=win, client_type=d.intern_atom("WM_PROTOCOLS"), data=(32, [d.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0]))
        win.send_event(delete)
        d.flush()
        wait(f"closed ({turn}): the window is gone", lambda: not shown())
        time.sleep(4)
        assert app.poll() is None, "the app ended with its window"
        assert not shown(), "the window came back by itself"
        print("ok: it stays away and the app runs on", flush=True)
        item = dbus.Interface(bus.get_object(items[-1], "/StatusNotifierItem"), "org.kde.StatusNotifierItem")
        item.Activate(0, 0)
        wait(f"a click on the icon ({turn}): the window is back", shown)
        time.sleep(1)
finally:
    if app:
        app.kill()
    screen.terminate()
