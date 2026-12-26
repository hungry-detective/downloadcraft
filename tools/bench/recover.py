"""How two download managers get over a server's failures: Download Craft
and MDM, both from their command line, on the same local test server.

    python recover.py            (about 3 minutes; writes results_recover.json)
    CASES=stall,down RUNS=1 python recover.py

A run counts only when the file is byte for byte right. Times are from the
start of the program to the finished file under its name.
"""
import hashlib, http.server, json, os, random, re, shutil, statistics, subprocess, sys, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")
DC = os.environ.get("DC_EXE", os.path.join(HERE, "..", "..", "target", "release", "download_craft.exe"))
MDM = os.environ["MDM_EXE"] if "MDM_EXE" in os.environ else ""
RUNS = int(os.environ.get("RUNS", "3"))
LIMIT = float(os.environ.get("LIMIT", "150"))
MB = 1 << 20
DATA = random.Random(7).randbytes(60 * MB)
SUM = hashlib.sha256(DATA).hexdigest()
CASES = {
    "busy": "busy server: the first 6 requests get 503",
    "stall": "two connections go silent and stay open",
    "short": "replies end early, every 5 MB",
    "down": "the server is gone for 12 s in the middle",
    "norange": "no resume support, cut once in the middle",
    "refuse": "more than 2 connections get 429",
    "reset": "connections reset (not closed) every 8 MB",
}


class State:
    def __init__(self):
        self.lock, self.n, self.sent, self.open, self.down_at, self.stalled, self.cut = threading.Lock(), 0, 0, 0, 0.0, 0, False


STATES = {}


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def do_HEAD(self):
        self.answer(False)

    def do_GET(self):
        self.answer(True)

    def fail(self, code, extra=()):
        self.send_response(code)
        for k, v in extra:
            self.send_header(k, v)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def drop(self, reset=False):
        import socket, struct
        try:
            if reset:
                self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("hh", 1, 0))
            self.connection.close()
        except OSError:
            pass
        self.close_connection = True

    def answer(self, body):
        m = re.match(r"/(\w+)/", self.path)
        case = m.group(1) if m else ""
        st = STATES.setdefault(self.path, State())
        with st.lock:
            st.n += 1
            n = st.n
        if case == "busy" and n <= 6:
            return self.fail(503)
        if st.down_at and time.time() < st.down_at + 12:
            return self.drop(True)
        ranged = case != "norange"
        a, b = 0, len(DATA) - 1
        r = re.match(r"bytes=(\d+)-(\d*)", self.headers.get("Range") or "")
        if r and ranged:
            a, b = int(r.group(1)), min(int(r.group(2) or b), b)
            if a > b:
                return self.fail(416)
        with st.lock:
            st.open += 1
            many = st.open > 2
        try:
            if case == "refuse" and many:
                return self.fail(429)
            self.send_response(206 if r and ranged else 200)
            if r and ranged:
                self.send_header("Content-Range", f"bytes {a}-{b}/{len(DATA)}")
            self.send_header("Accept-Ranges", "bytes" if ranged else "none")
            self.send_header("ETag", '"one"')
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(b - a + 1))
            self.end_headers()
            if not body:
                return
            sent = 0
            while a <= b:
                k = min(65536, b - a + 1)
                self.wfile.write(DATA[a:a + k])
                a, sent = a + k, sent + k
                # About 12 MB/s a connection: failures meet a download at work.
                time.sleep(0.005)
                with st.lock:
                    st.sent += k
                    total = st.sent
                    if case == "down" and not st.down_at and total > 25 * MB:
                        st.down_at = time.time()
                    quiet = case == "stall" and st.stalled < 2 and sent >= 2 * MB
                    st.stalled += quiet
                    once = case == "norange" and not st.cut and sent > 30 * MB
                    st.cut |= once
                if quiet:
                    for _ in range(int(LIMIT * 2)):
                        time.sleep(0.5)
                    return self.drop()
                if once or (case == "short" and sent >= 5 * MB and a <= b):
                    return self.drop()
                if (case == "reset" and sent >= 8 * MB and a <= b) or (st.down_at and time.time() < st.down_at + 12):
                    return self.drop(True)
        except OSError:
            self.close_connection = True
        finally:
            with st.lock:
                st.open -= 1


class Server(http.server.ThreadingHTTPServer):
    request_queue_size = 128
    daemon_threads = True

    def handle_error(self, *a):
        pass


def run(cmd, dest):
    t = time.time()
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    done = None
    while time.time() - t < LIMIT:
        if os.path.exists(dest) and os.path.getsize(dest) == len(DATA):
            try:
                os.rename(dest, dest + ".chk")
                os.rename(dest + ".chk", dest)
                done = time.time() - t
                break
            except OSError:
                pass
        if p.poll() is not None and not os.path.exists(dest):
            break
        time.sleep(0.01)
    if p.poll() is None:
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
    if done is None or hashlib.sha256(open(dest, "rb").read()).hexdigest() != SUM:
        return None
    return round(done, 2)


def main():
    os.makedirs(OUT, exist_ok=True)
    s = Server(("127.0.0.1", 0), H)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{s.server_port}"
    apps = {"dc": [DC, "get"]}
    if MDM:
        apps["mdm"] = [MDM, "get"] if "cli" in os.path.basename(MDM).lower() else [MDM, "--cli", "get"]
    path = os.path.join(HERE, os.environ.get("RESULTS", "results_recover.json"))
    res = json.load(open(path)) if os.path.exists(path) else {}
    wanted = [c for c in os.environ.get("CASES", ",".join(CASES)).split(",") if c in CASES]

    # Two cases at a time: they mostly wait, and each has a file of its own.
    def one(case):
        row = {"label": CASES[case]}
        for i in range(RUNS):
            for app, cmd in apps.items():
                name = f"r_{app}_{case}_{random.randint(1000, 9999)}.bin"
                dest = os.path.join(OUT, name)
                row.setdefault(app, []).append(run(cmd + [f"{base}/{case}/{name}", "-o", dest, "-c", "8"], dest))
                print(case, app, row[app][-1], flush=True)
                for f in os.listdir(OUT):
                    if f.startswith(name[:-4]):
                        p = os.path.join(OUT, f)
                        shutil.rmtree(p, ignore_errors=True) if os.path.isdir(p) else os.remove(p)
        for app in apps:
            good = [x for x in row[app] if x is not None]
            row[app + "_median"] = statistics.median(good) if good else None
            row[app + "_ok"] = f"{len(good)}/{len(row[app])}"
        res[case] = row
        json.dump(res, open(path, "w"), indent=2)

    todo, lock = list(wanted), threading.Lock()

    def worker():
        while True:
            with lock:
                if not todo:
                    return
                c = todo.pop(0)
            one(c)

    ts = [threading.Thread(target=worker) for _ in range(int(os.environ.get("AT_ONCE", "2")))]
    [t.start() for t in ts]
    [t.join() for t in ts]
    for c in wanted:
        print(f"{CASES[c]:50}", {a: (res[c].get(a + "_median"), res[c].get(a + "_ok")) for a in apps})


if __name__ == "__main__":
    main()
