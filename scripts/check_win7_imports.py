#!/usr/bin/env python3
"""Fail when a Windows build imports something Windows 7 SP1 lacks.

Windows refuses to start a program whose import table names a DLL or a
function it does not have ("The procedure entry point ... could not be
located"), so the Windows 7 build is checked before it is packaged.
DLLs that are delay-loaded (loaded only when called) are not in the import
table `objdump -p` prints, so they do not count here.

    python scripts/check_win7_imports.py target/x86_64-win7-windows-msvc/release/download_craft.exe
"""
import re
import subprocess
import sys

# DLLs Windows 7 does not have at all.
NEW_DLLS = {
    'api-ms-win-core-synch-l1-2-0.dll',   # WaitOnAddress (Windows 8)
    'api-ms-win-core-winrt-l1-1-0.dll',   # WinRT (Windows 8)
    'api-ms-win-core-winrt-string-l1-1-0.dll',
    'bcryptprimitives.dll',               # ProcessPrng (Windows 10 in practice)
    'd3d12.dll',
    'd3dcompiler_47.dll',                 # only with an optional update
    'shcore.dll',                         # Windows 8.1
    'dcomp.dll',                          # Windows 8
}

# Functions added after Windows 7, in DLLs Windows 7 has.
NEW_FUNCTIONS = {
    'GetDpiForWindow', 'GetDpiForSystem', 'GetDpiForMonitor', 'GetSystemMetricsForDpi',
    'AdjustWindowRectExForDpi', 'SetProcessDpiAwarenessContext', 'SetThreadDpiAwarenessContext',
    'EnableNonClientDpiScaling', 'SetProcessDpiAwareness', 'GetPointerType', 'GetPointerInfo',
    'GetSystemTimePreciseAsFileTime', 'CreateFile2', 'CopyFile2', 'SetThreadDescription',
    'GetThreadDescription', 'GetCurrentThreadStackLimits', 'GetOverlappedResultEx',
    'WaitOnAddress', 'WakeByAddressAll', 'WakeByAddressSingle', 'ProcessPrng',
    'RoGetActivationFactory', 'RoInitialize', 'WindowsCreateString', 'D3DCompile',
    'CreateDXGIFactory2', 'PrefetchVirtualMemory', 'SetCoalescableTimer',
    'GetSystemDpiForProcess', 'AreDpiAwarenessContextsEqual', 'GetAwarenessFromDpiAwarenessContext',
    'GetPackageFamilyName', 'GetCurrentPackageFullName', 'DiscardVirtualMemory', 'OfferVirtualMemory',
}


def imports(exe):
    # pefile reads the import table itself (no objdump needed; objdump
    # builds print it in different layouts). Delay-loaded DLLs are in a
    # table of their own, so they are left out here too.
    try:
        import pefile
    except ImportError:
        return imports_objdump(exe)
    pe = pefile.PE(exe, fast_load=True)
    pe.parse_data_directories(directories=[pefile.DIRECTORY_ENTRY['IMAGE_DIRECTORY_ENTRY_IMPORT']])
    found = []
    for entry in getattr(pe, 'DIRECTORY_ENTRY_IMPORT', []):
        dll = entry.dll.decode(errors='replace')
        for imp in entry.imports:
            name = imp.name.decode(errors='replace') if imp.name else f'#{imp.ordinal}'
            found.append((dll, name))
    return found


def imports_objdump(exe):
    out = subprocess.run(['objdump', '-p', exe], capture_output=True, text=True, check=True).stdout
    dll = None
    found = []
    for line in out.splitlines():
        m = re.match(r'\s*DLL Name:\s*(\S+)', line)
        if m:
            dll = m.group(1)
            continue
        m = re.match(r'\s+[0-9a-fA-F]+\s+[0-9a-fA-F]+\s+(\S+)\s*$', line)
        if dll and m:
            found.append((dll, m.group(1)))
    return found


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    table = imports(sys.argv[1])
    if not table:
        raise SystemExit('no imports read (is objdump on PATH?)')
    bad = sorted({(d, f) for d, f in table if d.lower() in NEW_DLLS or f in NEW_FUNCTIONS})
    dlls = sorted({d.lower() for d, _ in table})
    print(f'{len(table)} imports from {len(dlls)} DLLs: {", ".join(dlls)}')
    if bad:
        print('Windows 7 lacks:')
        for d, f in bad:
            print(f'  {d}: {f}')
        raise SystemExit(1)
    print('Windows 7 has every imported DLL and function on the list.')


if __name__ == '__main__':
    main()
