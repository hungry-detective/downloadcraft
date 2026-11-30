"""How fast Download Craft reaches full speed on a server that caps each
connection (the "capped" case of bench_all.py, with 16 connections as a
user has by default instead of the 8 the IDM comparison uses).

    python server.py files 8765     (in another window)
    python grow.py [connections] [runs]
"""
import os, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
DC = os.environ.get("DC_EXE", os.path.join(HERE, "..", "..", "target", "release", "download_craft.exe"))
URL = "http://127.0.0.1:8765/file300m.bin?rate=4194304"
SIZE = 300 << 20
conns = sys.argv[1] if len(sys.argv) > 1 else "16"
runs = int(sys.argv[2]) if len(sys.argv) > 2 else 3
times = []
for i in range(runs):
    dest = os.path.join(HERE, "out", f"grow{i}.bin")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    for p in (dest,):
        if os.path.exists(p):
            os.remove(p)
    t = time.time()
    subprocess.run([DC, "get", URL, "-o", dest, "-c", conns], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    took = time.time() - t
    ok = os.path.exists(dest) and os.path.getsize(dest) == SIZE
    times.append(took)
    print(f"run {i + 1}: {took:.2f} s, {SIZE / took / 1048576:.1f} MB/s{'' if ok else ' (INCOMPLETE)'}")
    if os.path.exists(dest):
        os.remove(dest)
times.sort()
print(f"median {times[len(times) // 2]:.2f} s with {conns} connections (ideal {SIZE / (int(conns) * 4 * 1048576):.2f} s)")
