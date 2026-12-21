# Download Craft against MDM

MDM (Mister Download Manager, misterdownloadmanager) is the closest
download manager to ours: also Rust, also free. This report is for
improving Download Craft, the same way the README's "Speed, measured"
section reports IDM. MDM is GPL: learn from what it does, never copy its
code.

## Results (2026-12-22): Download Craft wins every test

Download Craft 0.12.0 with the speed work of 2026-12-22 (uncommitted)
against MDM 0.5.2 built from source, on the same PC, the same local test
server ([`server.py`](server.py)) and the same files. Both used 8
connections and both ran from their command line. Each test ran five
times; the table shows the middle run. Every file up to 300 MB was checked
byte for byte. The PC was busy during the runs (about 34% CPU, OBS
running), the same for both programs.

| Test | Download Craft | MDM 0.5.2 | Who wins |
|---|---|---|---|
| 1 GB file | **2.99 s** | 3.09 s | Download Craft, 3% |
| 300 MB, each connection capped at 4 MB/s | **9.45 s** | 9.52 s | Download Craft (the ideal is 9.375 s) |
| 300 MB, connections cut every 20 MB | **0.32 s** | 1.01 s | Download Craft, 3.2× |
| 1 MB file | **26 ms** | 56 ms | Download Craft, 2.2× |

All five runs (seconds):

| Test | Download Craft | MDM |
|---|---|---|
| 1 GB | 3.27, 2.99, 2.91, 2.91, 3.10 | 3.12, 3.14, 3.01, 3.09, 3.04 |
| 300 MB capped | 9.41, 9.42, 9.60, 9.49, 9.45 | 9.52, 9.52, 9.51, 9.55, 9.52 |
| 300 MB cut | 0.33, 0.32, 0.33, 0.31, 0.31 | 1.01, 0.97, 1.04, 0.98, 1.02 |
| 1 MB | 0.029, 0.019, 0.019, 0.033, 0.026 | 0.054, 0.051, 0.056, 0.056, 0.060 |

On a quiet PC earlier the same day: 1 GB 2.95 s against 3.39 s, capped
9.40 s against 9.50 s (every one of our five capped runs within
9.40-9.42 s). The raw numbers are in [`results_mdm.json`](results_mdm.json).

### Before (2026-12-21)

MDM won the 1 GB test (3.04 s against our 3.19 s) and the capped test
(9.49 s against 9.90 s); we won cut connections (0.91 s against 0.98 s)
and the 1 MB file (23 ms against 38 ms).

## What changed (2026-12-22)

- **No flush to the disk at the end.** The engine forced the whole file
  onto the disk (`sync_data`) before renaming it: up to a second for 1 GB,
  different every run. Windows writes its cache out by itself; the resume
  journal still flushes before each save. This alone took the
  cut-connections test from 0.9 s to 0.3 s.
- **No timer per network chunk** when a chunk is already waiting (about
  100,000 timers per gigabyte).
- **Speeds measured every 200 ms in the first 1.5 s** (then every second
  as before), so a connection that crawls near the end of a short download
  has its piece split; it used to hold the finished file for 0.6 s.
- **The drain** (reading the rest of a split piece so its connection can
  be reused) runs only while there is another piece to fetch, and stops
  when the file is whole.
- **The test server** now has a normal listen queue (128; Python's
  default is 5). With 5, the eighth connection opened at once was dropped
  and Windows retried it only after 0.5 s, a delay no real server causes
  (nginx queues 511). The benchmark also reads each test file once before
  a test, so the first program no longer gets a cold disk.

## What to improve next

- The 1 GB test is limited by the Python test server (one CPU core, about
  330 MB/s); a faster server would show more of the difference.
- Capped runs on a busy PC still vary by up to 0.2 s.

## How to run it again

```sh
cd tools/bench
python server.py files 8765                          # in another window
# TRACE=trace.log python server.py ...  logs every request (trace_run.py reads it)
APPS=dc,mdm RESULTS=results_mdm.json python bench_all.py
```

`APPS` can also include `idm` and `one` (curl, one connection);
`RESULTS` keeps these numbers apart from the README's `results.json`.
`MDM_EXE` points at another MDM build.

### Building MDM on this PC

MDM's source is in `misterdownloadmanager-sourcec/` (local research, never
committed). Its default build needs BoringSSL (clang, NASM) and the MSVC
linker, which this PC lacks, so build it with the GNU toolchain and
without its browser-like connection (only used against bot shields):

```sh
cd misterdownloadmanager-sourcec
# a stub for the one MSVC runtime function MinGW lacks
printf '#include <wchar.h>\nvoid _invoke_watson(const wchar_t*a,const wchar_t*b,const wchar_t*c,unsigned d,unsigned long long e){__builtin_trap();}\n' > watson.c
gcc -c -O2 watson.c -o watson.o
cargo +stable-x86_64-pc-windows-gnu rustc --release -p mdm-app \
  --bin misterdownloadmanager --no-default-features -- -C link-arg=watson.o
```

The program is `target/release/misterdownloadmanager.exe`; its command
line is `misterdownloadmanager.exe --cli get <url> -o <file> -c 8`.
