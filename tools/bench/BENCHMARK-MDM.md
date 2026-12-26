# Download Craft against MDM

MDM (Mister Download Manager, misterdownloadmanager) is the closest
download manager to ours: also Rust, also free. This report is for
improving Download Craft, the same way the README's "Speed, measured"
section reports IDM. MDM is GPL: learn from what it does, never copy its
code.

## Results (2026-12-26): against MDM 0.6.1

Download Craft 0.14.0 against the official portable build of MDM 0.6.1 (its newest),
same PC, same local test server, 8 connections each, both from their command line,
run in turns so that a busy moment hits both. The middle run counts; files up to
300 MB were checked byte for byte. OBS was running (about 10% CPU).

| Speed | Download Craft | MDM 0.6.1 | |
|---|---|---|---|
| 1 GB file (average of 27 runs) | **3.51 s** | 3.46 s | level |
| 300 MB, each connection capped at 4 MB/s | **9.42 s** | 9.49 s | level |
| 300 MB, connections cut every 20 MB | **0.27 s** | 0.92 s | **3.4× faster** |
| 1 MB file | **16 ms** | 33 ms | **2.1× faster** |

| When things go wrong (60 MB) | Download Craft | MDM 0.6.1 | |
|---|---|---|---|
| Busy server, first 6 requests refused (503) | **7.37 s** | did not finish | **only ours finishes** |
| Two connections go silent | **1.57 s** | 2.38 s | **1.5× faster** |
| Server gone for 12 s in the middle | **14.13 s** | 15.89 s | **12% faster** |
| More than 2 connections refused (429) | **2.89 s** | 3.01 s | **4% faster** |
| Connections reset every 8 MB | **0.76 s** | 0.90 s | **18% faster** |
| Replies end early, every 5 MB | **0.90 s** | 0.91 s | level |
| No resume, cut once in the middle | **8.06 s** | 8.24 s | **2% faster** |

All runs (seconds, – = not finished in 40 s):

| Test | Download Craft | MDM |
|---|---|---|
| 1 GB file (average of 27 runs) | 3.169, 3.119, 2.989, 3.321, 2.996, 2.947, 3.064, 3.077, 3.084, 3.378, 2.899, 3.228, 3.089, 3.043, 3.358, 3.783, 3.885, 3.366, 4.079, 4.362, 3.842, 3.858, 3.946, 3.936, 4.153, 4.235, 4.472 | 2.821, 2.879, 2.968, 2.973, 2.976, 3.138, 2.976, 2.9, 3.095, 2.934, 2.911, 3.15, 2.914, 2.972, 3.082, 3.927, 3.888, 3.981, 4.014, 4.032, 4.765, 4.111, 3.831, 3.7, 4.462, 4.104, 3.968 |
| 300 MB, each connection capped at 4 MB/s | 9.439, 9.413, 9.419, 9.427, 9.422 | 9.493, 9.488, 9.495, 9.471, 9.494 |
| 300 MB, connections cut every 20 MB | 0.264, 0.276, 0.266, 0.276, 0.27, 0.257, 0.264 | 0.893, 0.972, 0.902, 0.966, 0.899, 0.995, 0.917 |
| 1 MB file | 0.015, 0.016, 0.015, 0.015, 0.016, 0.016, 0.034 | 0.035, 0.023, 0.032, 0.033, 0.038, 0.033, 0.024 |
| Busy server, first 6 requests refused (503) | 7.36, 7.37 | –, – |
| Two connections go silent | 1.57, 1.69, 1.54 | 2.37, 2.39, 2.38 |
| Server gone for 12 s in the middle | 14.49, 14.11, 14.13 | 15.95, 15.89, 15.88 |
| More than 2 connections refused (429) | 2.89, 2.92, 2.83 | 3.04, 2.97, 3.01 |
| Connections reset every 8 MB | 0.78, 0.75, 0.76 | 0.88, 0.91, 0.9 |
| Replies end early, every 5 MB | 0.89, 0.9, 0.9 | 0.91, 0.94, 0.89 |
| No resume, cut once in the middle | 8.94, 8.05, 8.06 | 8.25, 8.24, 8.2 |

The 1 GB file is limited by this PC's disk. Medians went either way from race to race,
so all 27 runs are counted and their average is shown: MDM is about 1% ahead there
(it won 18 of the 27 pairs). The last two failure cases are close as well.

What changed for it: silent connections are replaced after 1.2 s when nothing else is
left to do (`TAIL_STALL`), waits after a failure end at 4 s (`LONGEST_WAIT`), an outage is
not taken for a connection limit, no forced disk save near the end of a very fast
download (`nearly_done`), and larger writes on very fast connections.

Run them: `bench_all.py` (speed; `CASES=big,capped,small,drops`, `BASE=` for another port)
and `recover.py` (failures; it starts its own server). `MDM_EXE` may be
`misterdownloadmanager-cli.exe` of the portable build.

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
