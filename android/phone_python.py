#!/usr/bin/env python3
"""Puts Python into the phone app, so yt-dlp (a Python program) runs there.

python.org's own Android build (arm64 phones, x86_64 emulators; there is none
for 32-bit phones) goes in as:

  jniLibs/<abi>/libpython3.14.so ...   Python and the libraries it needs
  jniLibs/<abi>/libpy_<module>.so      its compiled modules (_ssl, zlib, ...)
  jniLibs/<abi>/libdcpy.so             a one-line program that starts it
  assets/python.zip                    its standard library, without the parts
                                       a downloader never uses

Android starts programs only from the app's own library folder, which is why
everything compiled is a "lib*.so" there. yt-dlp itself is NOT in the app: it
is a separate file the app fetches and renews (src/engine/phone_ytdlp.rs).

Run before Gradle (build.ps1 and the CI do):  python phone_python.py
Needs ANDROID_NDK_HOME. The downloads are kept in $DC_PYTHON_CACHE, else in
build/python beside this file.
"""
import hashlib
import io
import os
import pathlib
import platform
import subprocess
import sys
import tarfile
import urllib.request
import zipfile

VERSION = "3.14.11"
SHORT = "3.14"
# Android's name, python.org's name, the file's SHA-256 (as downloaded from
# python.org on 2026-12-23).
BUILDS = [
    ("arm64-v8a", "aarch64", "7d4ee7897a964d7045a4f0938d19491583a5e747165d69ad25dfa038189e8ab4"),
    ("x86_64", "x86_64", "01b813a6500a0408a5294883dec293ccd8aff1c8a906e4701aa097176c4b0cd0"),
]
LIBS = [f"libpython{SHORT}.so", "libcrypto_python.so", "libssl_python.so"]
# Compiled modules yt-dlp and the library under it do not use.
NO_MODULES = ("_test", "_xx", "xx", "_codecs_", "_ctypes_test", "_interp", "_lsprof", "_remote_debugging", "_sqlite3", "_zoneinfo", "_statistics", "syslog", "termios", "resource")
NO_LIBRARY = {"test", "idlelib", "ensurepip", "pydoc_data", "tkinter", "turtledemo", "lib-dynload", "site-packages", "_pyrepl", "sqlite3", "venv", "unittest", "curses", "dbm", "wsgiref", "__phello__"}
NO_FILES = {"turtle.py", "pdb.py", "pydoc.py", "doctest.py", "antigravity.py", "this.py", "cProfile.py", "profile.py", "pstats.py"}

HERE = pathlib.Path(__file__).resolve().parent
MAIN = HERE / "app" / "src" / "main"
START = "#include <Python.h>\nint main(int argc, char **argv) { return Py_BytesMain(argc, argv); }\n"


def fetch(arch: str, want: str, cache: pathlib.Path) -> bytes:
    name = f"python-{VERSION}-{arch}-linux-android.tar.gz"
    at = cache / name
    if not at.is_file():
        print(f"downloading {name}")
        with urllib.request.urlopen(f"https://www.python.org/ftp/python/{VERSION}/{name}", timeout=120) as r:
            data = r.read()
        cache.mkdir(parents=True, exist_ok=True)
        at.write_bytes(data)
    data = at.read_bytes()
    have = hashlib.sha256(data).hexdigest()
    if have != want:
        at.unlink()
        sys.exit(f"{name}: the checksum is {have}, expected {want}")
    return data


def clang(arch: str) -> list:
    ndk = os.environ.get("ANDROID_NDK_HOME") or sys.exit("ANDROID_NDK_HOME is not set")
    host = {"Windows": "windows-x86_64", "Linux": "linux-x86_64", "Darwin": "darwin-x86_64"}[platform.system()]
    exe = pathlib.Path(ndk) / "toolchains" / "llvm" / "prebuilt" / host / "bin" / ("clang.exe" if os.name == "nt" else "clang")
    return [str(exe), f"--target={arch}-linux-android26"]


def main() -> None:
    cache = pathlib.Path(os.environ.get("DC_PYTHON_CACHE") or HERE / "build" / "python")
    library = None
    for abi, arch, want in BUILDS:
        out = MAIN / "jniLibs" / abi
        out.mkdir(parents=True, exist_ok=True)
        for old in [*out.glob("libpy*.so"), out / "libdcpy.so"]:
            old.unlink(missing_ok=True)
        work = cache / f"work-{arch}"
        (work / "include").mkdir(parents=True, exist_ok=True)
        files, modules = {}, 0
        with tarfile.open(fileobj=io.BytesIO(fetch(arch, want, cache))) as tar:
            for m in tar:
                if not m.isfile() or not m.name.startswith("./prefix/"):
                    continue
                path = m.name[len("./prefix/"):]
                name = path.rsplit("/", 1)[-1]
                read = lambda: tar.extractfile(m).read()
                if path.startswith(f"include/python{SHORT}/"):
                    to = work / path
                    to.parent.mkdir(parents=True, exist_ok=True)
                    to.write_bytes(read())
                elif path == f"lib/{name}" and name in LIBS:
                    (out / name).write_bytes(read())
                elif "/lib-dynload/" in path and name.endswith(".so"):
                    module = name.split(".", 1)[0]
                    if not module.startswith(NO_MODULES):
                        (out / f"libpy_{module}.so").write_bytes(read())
                        modules += 1
                elif path.startswith(f"lib/python{SHORT}/") and (name.endswith(".py") or path == f"lib/python{SHORT}/LICENSE.txt"):
                    inside = path[len(f"lib/python{SHORT}/"):]
                    top = inside.split("/", 1)[0]
                    if top not in NO_LIBRARY and top not in NO_FILES and not top.startswith("config-"):
                        files[inside] = read()
        missing = [l for l in LIBS if not (out / l).is_file()]
        if missing:
            sys.exit(f"{arch}: not in the archive: {missing}")
        source = work / "dcpy.c"
        source.write_text(START)
        subprocess.run(
            clang(arch) + ["-O2", "-fPIE", "-pie", "-s", f"-I{work / 'include' / ('python' + SHORT)}", str(source), "-o", str(out / "libdcpy.so"), f"-L{out}", f"-lpython{SHORT}", "-Wl,-rpath,$ORIGIN", "-Wl,-z,max-page-size=16384"],
            check=True,
        )
        print(f"{abi}: {modules} modules, {sum(f.stat().st_size for f in out.glob('lib*py*.so')) / 1e6:.1f} MB")
        # Both builds have the same library, but for one generated file each.
        library = {**(library or {}), **files}
    assets = MAIN / "assets"
    assets.mkdir(exist_ok=True)
    with zipfile.ZipFile(assets / "python.zip", "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name in sorted(library):
            z.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), library[name], zipfile.ZIP_DEFLATED, 9)
    print(f"python.zip: {len(library)} files, {(assets / 'python.zip').stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
