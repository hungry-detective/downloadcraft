"""One timed run of an app with the server's TRACE on, then a timeline.
python trace_run.py dc|mdm <file> <query> <tag>"""
import os, subprocess, sys, time
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bench_all as b
app, f, q, tag = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
name = f"{f}__{tag}.bin"
size = os.path.getsize(os.path.join(b.FILES, f + ".bin"))
dest = os.path.join(b.OUT, f"{app}_{name}")
os.makedirs(b.OUT, exist_ok=True)
if os.path.exists(dest): os.remove(dest)
t0 = time.time()
done = (b.run_dc if app == "dc" else b.run_mdm)(b.BASE + name + q, dest, size)
first = b.first_request(name)
print(f"{app}: spawn->first {first - t0:.3f}s  first->done {done - first:.3f}s")
rows = [l.split() for l in open(os.path.join(HERE, "trace.log")) if name in l]
for r in rows:
    if r[1] == "HEAD": print(f"  HEAD at {float(r[0]) - first:+.3f}")
    else: print(f"  GET {float(r[0]) - first:+.3f} .. {float(r[1]) - first:+.3f}  {r[4]}  {int(r[5])/1e6:.1f} MB")
os.remove(dest)
