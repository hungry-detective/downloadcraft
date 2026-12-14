"""Repro for the tray freeze (a shelf app re-placing itself ~10x a second).

Starts a test copy of Download Craft on a throwaway data folder, on screen,
and floods its windows with WM_SETTINGCHANGE (SPI_SETWORKAREA) and
WM_DISPLAYCHANGE ~10 times a second for 30 s; then closes it to the tray
(Close parks it there) and floods again for 30 s. Every 250 ms it checks that the main
window still answers (SendMessageTimeout, 1 s). At the end it prints the
longest silence, the window's size, and any freeze report the copy wrote.

    python tools/flood_settingchange.py [exe] [--real] [--secs N]

--real also changes the real work area through SystemParametersInfo
(SPI_SETWORKAREA, restored at the end): every window on the desktop sees it.
Without it only the test copy's windows get the messages.
"""
import ctypes, ctypes.wintypes as wt, json, os, subprocess, sys, tempfile, time

u32 = ctypes.WinDLL("user32", use_last_error=True)
args = [a for a in sys.argv[1:] if not a.startswith("--")]
REAL = "--real" in sys.argv
SECS = int(sys.argv[sys.argv.index("--secs") + 1]) if "--secs" in sys.argv else 30
if "--secs" in sys.argv:
    args = [a for a in args if a != str(SECS)]
exe = os.path.abspath(args[0] if args else os.path.join(os.path.dirname(__file__), "..", "target", "release", "download_craft.exe"))

WM_SETTINGCHANGE, WM_DISPLAYCHANGE, WM_NULL = 0x1A, 0x7E, 0
SPI_SETWORKAREA, SPI_GETWORKAREA = 0x2F, 0x30
SMTO_ABORTIFHUNG = 2

data = tempfile.mkdtemp(prefix="dc-flood-")
json.dump({"theme": os.environ.get("DC_THEME", "system"), "setup_at_start": False, "update_check_on": False,
           "update_auto": False, "close_to_tray": True}, open(os.path.join(data, "ui.json"), "w"))
env = dict(os.environ, DOWNLOAD_CRAFT_DATA=data)
env.setdefault("DOWNLOAD_CRAFT_RENDERER", "d3d")
env.setdefault("DOWNLOADCRAFT_BORDERLESS_GUARD", "1")
app = subprocess.Popen([exe], env=env)
print("test copy", app.pid, "data", data)

EnumProc = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)


def windows():
    found = []

    def each(h, _):
        pid = wt.DWORD()
        u32.GetWindowThreadProcessId(h, ctypes.byref(pid))
        if pid.value == app.pid and u32.IsWindowVisible(h):
            found.append(h)
        return True
    u32.EnumWindows(EnumProc(each), 0)
    return found


def main_window():
    best, area = None, -1
    for h in windows():
        r = wt.RECT()
        u32.GetWindowRect(h, ctypes.byref(r))
        a = (r.right - r.left) * (r.bottom - r.top)
        if a > area:
            best, area = h, a
    return best


def rect(h):
    r = wt.RECT()
    u32.GetWindowRect(h, ctypes.byref(r))
    return (r.left, r.top, r.right - r.left, r.bottom - r.top)


def answers(h):
    res = ctypes.c_size_t()
    return u32.SendMessageTimeoutW(h, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 1000, ctypes.byref(res)) != 0


work = wt.RECT()
u32.SystemParametersInfoW(SPI_GETWORKAREA, 0, ctypes.byref(work), 0)
original = (work.left, work.top, work.right, work.bottom)
area_name = ctypes.create_unicode_buffer("WorkArea")


def flood(label, secs):
    h = main_window()
    print(f"[{label}] window {h and rect(h)}")
    worst, silent_since, n = 0.0, None, 0
    end = time.time() + secs
    shrink = False
    while time.time() < end and app.poll() is None:
        if REAL:
            shrink = not shrink
            r = wt.RECT(*original)
            if shrink:
                r.bottom -= 40
            u32.SystemParametersInfoW(SPI_SETWORKAREA, 0, ctypes.byref(r), 2)  # SPIF_SENDCHANGE
        for w in windows():
            u32.PostMessageW(w, WM_SETTINGCHANGE, SPI_SETWORKAREA, ctypes.cast(area_name, ctypes.c_void_p))
            u32.PostMessageW(w, WM_DISPLAYCHANGE, 32, 0)
        n += 1
        for _ in range(2):
            time.sleep(0.05)
            h = main_window()
            if h is None:
                continue
            if answers(h):
                if silent_since:
                    worst = max(worst, time.time() - silent_since)
                silent_since = None
            elif silent_since is None:
                silent_since = time.time() - 1.0
    if silent_since:
        worst = max(worst, time.time() - silent_since)
    h = main_window()
    print(f"[{label}] {n} bursts, longest silence {worst:.1f} s, window now {h and rect(h)}")
    return worst


try:
    time.sleep(6)  # start, first frames
    w1 = flood("on screen", SECS)
    h = main_window()
    if h:  # the title bar's Close: parks the window in the tray
        u32.PostMessageW(h, 0x0010, 0, 0)  # WM_CLOSE
        time.sleep(2)
    w2 = flood("in the tray", SECS)
    time.sleep(2)
    reports = os.path.join(data, "crash-reports")
    names = os.listdir(reports) if os.path.isdir(reports) else []
    print("freeze reports:", names or "none")
    for n in names:
        print(open(os.path.join(reports, n), encoding="utf-8", errors="replace").read()[:600])
    ok = w1 < 5 and w2 < 5 and not names and app.poll() is None
    print("RESULT:", "PASS" if ok else "FAIL")
finally:
    if REAL:
        u32.SystemParametersInfoW(SPI_SETWORKAREA, 0, ctypes.byref(wt.RECT(*original)), 2)
    if app.poll() is None:
        app.kill()
