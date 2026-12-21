"""Turn the app's own frames in a freeze report into function names.

A freeze report lists the frozen window's call stack. Windows' own DLLs are
already named (`ntdll.dll!NtCreateFile+0x14`); the app's own code shows as
`download_craft.exe+0x1a2b3c`, because the shipped program carries no
names. This script looks those offsets up:

- a release build (MSVC): extract `DownloadCraft-<version>-windows-<cpu>-symbols.7z` (7-Zip)
  from the GitHub release (it holds `download_craft.pdb`) next to that
  release's `download_craft.exe`;
- a local build (GNU toolchain): its `target/release/download_craft.exe`
  carries the names itself (needs `addr2line` from MinGW on PATH).

Usage:
    python tools/symbolize.py <report.txt or -> <folder with download_craft.exe [and .pdb]>

The report can be pasted from the GitHub issue (use `-` to read it from the
keyboard, end with Ctrl+Z, Enter). The version and CPU in the report must
match the program you point at.
"""

import ctypes
import ctypes.wintypes as wt
import os
import re
import shutil
import struct
import subprocess
import sys

FRAME = re.compile(r"download_craft\.exe\+0x([0-9a-fA-F]+)")


def image_base(exe):
    """The preferred load address in the PE header (offsets are added to it)."""
    with open(exe, "rb") as f:
        data = f.read(4096)
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    magic = struct.unpack_from("<H", data, pe + 24)[0]
    if magic == 0x20B:  # PE32+
        return struct.unpack_from("<Q", data, pe + 24 + 24)[0]
    return struct.unpack_from("<I", data, pe + 24 + 28)[0]


class Dbghelp:
    """Names from a PDB through Windows' dbghelp.dll."""

    class SYMBOL_INFOW(ctypes.Structure):
        _fields_ = [
            ("SizeOfStruct", wt.ULONG), ("TypeIndex", wt.ULONG), ("Reserved", ctypes.c_uint64 * 2),
            ("Index", wt.ULONG), ("Size", wt.ULONG), ("ModBase", ctypes.c_uint64), ("Flags", wt.ULONG),
            ("Value", ctypes.c_uint64), ("Address", ctypes.c_uint64), ("Register", wt.ULONG),
            ("Scope", wt.ULONG), ("Tag", wt.ULONG), ("NameLen", wt.ULONG), ("MaxNameLen", wt.ULONG),
            ("Name", wt.WCHAR * 1024),
        ]

    class IMAGEHLP_LINEW64(ctypes.Structure):
        _fields_ = [("SizeOfStruct", wt.DWORD), ("Key", ctypes.c_void_p), ("LineNumber", wt.DWORD),
                    ("FileName", wt.LPWSTR), ("Address", ctypes.c_uint64)]

    def __init__(self, folder, exe):
        self.dll = ctypes.WinDLL("dbghelp.dll")
        self.proc = wt.HANDLE(0x1234)
        self.dll.SymSetOptions(0x2 | 0x10)  # undecorated names, load lines
        if not self.dll.SymInitializeW(self.proc, ctypes.c_wchar_p(folder), False):
            raise OSError("SymInitialize failed")
        self.dll.SymLoadModuleExW.restype = ctypes.c_uint64
        self.base = self.dll.SymLoadModuleExW(self.proc, None, ctypes.c_wchar_p(exe), None,
                                              ctypes.c_uint64(image_base(exe)), 0, None, 0)
        if not self.base:
            raise OSError("the program's symbols could not be loaded")

    def name(self, offset):
        addr = ctypes.c_uint64(self.base + offset)
        info = self.SYMBOL_INFOW()
        info.SizeOfStruct = ctypes.sizeof(self.SYMBOL_INFOW) - ctypes.sizeof(wt.WCHAR) * 1024 + ctypes.sizeof(wt.WCHAR)
        info.MaxNameLen = 1024
        disp = ctypes.c_uint64(0)
        if not self.dll.SymFromAddrW(self.proc, addr, ctypes.byref(disp), ctypes.byref(info)):
            return None
        text = info.Name
        line = self.IMAGEHLP_LINEW64()
        line.SizeOfStruct = ctypes.sizeof(line)
        d32 = wt.DWORD(0)
        if self.dll.SymGetLineFromAddrW64(self.proc, addr, ctypes.byref(d32), ctypes.byref(line)):
            src = (line.FileName or "").replace("\\", "/")
            src = src[src.find("/src/") + 1:] if "/src/" in src else os.path.basename(src)
            text += f" ({src}:{line.LineNumber})"
        return text


class Addr2line:
    """Names from the DWARF inside a GNU-toolchain build."""

    def __init__(self, exe):
        self.tool = shutil.which("addr2line")
        if not self.tool:
            raise OSError("addr2line (MinGW) is not on PATH")
        self.exe = exe
        self.base = image_base(exe)

    def name(self, offset):
        out = subprocess.run([self.tool, "-f", "-C", "-i", "-e", self.exe, hex(self.base + offset)],
                             capture_output=True, text=True).stdout.strip().splitlines()
        if not out or out[0] == "??":
            return None
        func, where = out[0], (out[1] if len(out) > 1 else "")
        where = where.replace("\\", "/")
        where = where[where.find("/src/") + 1:] if "/src/" in where else os.path.basename(where)
        return f"{func} ({where})" if where and not where.startswith("??") else func


def main():
    if len(sys.argv) != 3:
        print(__doc__)
        sys.exit(2)
    text = sys.stdin.read() if sys.argv[1] == "-" else open(sys.argv[1], encoding="utf-8").read()
    folder = os.path.abspath(sys.argv[2])
    exe = os.path.join(folder, "download_craft.exe")
    if not os.path.isfile(exe):
        sys.exit(f"no download_craft.exe in {folder}")
    if os.path.isfile(os.path.join(folder, "download_craft.pdb")):
        names = Dbghelp(folder, exe)
    else:
        names = Addr2line(exe)

    def swap(m):
        found = names.name(int(m.group(1), 16))
        return f"{m.group(0)}  {found}" if found else m.group(0)

    print(FRAME.sub(swap, text))


if __name__ == "__main__":
    main()
