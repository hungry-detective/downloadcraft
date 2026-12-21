//! What a frozen window's thread was doing, for freeze reports.
//!
//! The freeze watchdog (`crash.rs`) used to know only the last step label
//! the window had passed, so a report said "while handling requests from
//! other windows" and the stuck call had to be guessed (#57-#59). Here it
//! takes a snapshot of the frozen thread's call stack:
//!
//! - every frame is written as `module!function+offset` (Windows' own DLLs,
//!   from their export tables: `ntdll.dll!NtCreateFile` says "waiting for
//!   the disk") or `download_craft.exe+0x1a2b3c` (the app's own code:
//!   `tools/symbolize.py` turns it into a function name with the release's
//!   symbols zip);
//! - the thread is stopped only while its registers are read and its stack
//!   is walked, with no memory allocated meanwhile; a helper thread lets it
//!   go after a second whatever happens, so a report can never make a
//!   freeze permanent.
//!
//! Also the facts about the PC that make a window stall: which kind of drive
//! the program, its data and the downloads are on, the antivirus, and
//! whether Windows is an Insider (preview) build.

/// Most frames kept in one snapshot.
pub const MAX_FRAMES: usize = 48;

/// The call stack of thread `tid` (of this process), innermost first: the
/// addresses being run. Empty when it cannot be read (32-bit Windows, no
/// access).
#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn stack_of_thread(tid: u32) -> Vec<usize> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::{GetThreadContext, CONTEXT};
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME};

    if tid == 0 || tid == unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() } {
        return Vec::new();
    }
    // SAFETY: plain handle calls on a thread of this process.
    let handle = unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, tid) };
    if handle.is_null() {
        return Vec::new();
    }
    // The safety net, started (and running) before the thread is stopped:
    // after a second it lets the thread go even if the walk below got stuck
    // on a lock the stopped thread holds.
    let done = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let raw = Arc::new(AtomicUsize::new(handle as usize));
    let guard = {
        let (done, started, raw) = (done.clone(), started.clone(), raw.clone());
        std::thread::Builder::new().name("freeze snapshot guard".into()).spawn(move || {
            started.store(true, Ordering::SeqCst);
            let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while std::time::Instant::now() < until {
                if done.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // SAFETY: the handle stays open until this thread is joined.
            unsafe { ResumeThread(raw.load(Ordering::SeqCst) as _) };
        })
    };
    let Ok(guard) = guard else {
        unsafe { CloseHandle(handle) };
        return Vec::new();
    };
    while !started.load(Ordering::SeqCst) {
        std::thread::yield_now();
    }

    #[repr(C, align(16))]
    struct Aligned(CONTEXT);
    // Allocated before the thread stops: nothing below may allocate (the
    // stopped thread may hold the heap's lock).
    let mut pcs = [0usize; MAX_FRAMES];
    let mut n = 0usize;
    // SAFETY: `ctx` is zeroed, aligned and sized for this CPU; the stack
    // walk only reads the stopped thread's own stack and the loaded
    // modules' unwind tables.
    unsafe {
        if SuspendThread(handle) != u32::MAX {
            let mut ctx: Aligned = std::mem::zeroed();
            #[cfg(target_arch = "x86_64")]
            {
                ctx.0.ContextFlags = windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_FULL_AMD64;
            }
            #[cfg(target_arch = "aarch64")]
            {
                ctx.0.ContextFlags = windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_FULL_ARM64;
            }
            if GetThreadContext(handle, &mut ctx.0) != 0 {
                walk(&mut ctx.0, &mut pcs, &mut n);
            }
            ResumeThread(handle);
        }
    }
    done.store(true, Ordering::SeqCst);
    let _ = guard.join();
    unsafe { CloseHandle(handle) };
    pcs[..n].to_vec()
}

#[cfg(not(all(windows, any(target_arch = "x86_64", target_arch = "aarch64"))))]
pub fn stack_of_thread(_tid: u32) -> Vec<usize> {
    Vec::new()
}

/// Unwind a stopped thread's registers frame by frame (Windows' own unwind
/// tables, the ones exceptions use).
#[cfg(all(windows, target_arch = "x86_64"))]
unsafe fn walk(ctx: &mut windows_sys::Win32::System::Diagnostics::Debug::CONTEXT, pcs: &mut [usize; MAX_FRAMES], n: &mut usize) {
    use windows_sys::Win32::System::Diagnostics::Debug::{RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER};
    while *n < MAX_FRAMES {
        let pc = ctx.Rip;
        if pc == 0 {
            break;
        }
        pcs[*n] = pc as usize;
        *n += 1;
        let mut base = 0u64;
        let f = RtlLookupFunctionEntry(pc, &mut base, std::ptr::null_mut());
        if f.is_null() {
            // A leaf function: its return address is on top of the stack.
            if ctx.Rsp == 0 {
                break;
            }
            ctx.Rip = *(ctx.Rsp as *const u64);
            ctx.Rsp += 8;
        } else {
            let mut data = std::ptr::null_mut();
            let mut frame = 0u64;
            let sp = ctx.Rsp;
            RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, pc, f, ctx, &mut data, &mut frame, std::ptr::null_mut());
            if ctx.Rsp <= sp && ctx.Rip == pc {
                break; // no progress
            }
        }
    }
}

#[cfg(all(windows, target_arch = "aarch64"))]
unsafe fn walk(ctx: &mut windows_sys::Win32::System::Diagnostics::Debug::CONTEXT, pcs: &mut [usize; MAX_FRAMES], n: &mut usize) {
    use windows_sys::Win32::System::Diagnostics::Debug::{RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER};
    while *n < MAX_FRAMES {
        let pc = ctx.Pc;
        if pc == 0 {
            break;
        }
        pcs[*n] = pc as usize;
        *n += 1;
        let mut base = 0usize;
        let f = RtlLookupFunctionEntry(pc as usize, &mut base, std::ptr::null_mut());
        if f.is_null() {
            // A leaf function: it returns to the link register (only
            // meaningful for the innermost frame).
            if *n > 1 {
                break;
            }
            ctx.Pc = ctx.Anonymous.Anonymous.Lr;
        } else {
            let mut data = std::ptr::null_mut();
            let mut frame = 0usize;
            let sp = ctx.Sp;
            RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, pc as usize, f, ctx, &mut data, &mut frame, std::ptr::null_mut());
            if ctx.Sp <= sp && ctx.Pc == pc {
                break;
            }
        }
    }
}

/// One line per frame: `module!function+0x..` for Windows' DLLs (their
/// exported names), `module+0x..` for code without exported names (the
/// app's own: see `tools/symbolize.py`). Only file names, never folders
/// (they hold the user's name).
pub fn describe(pcs: &[usize]) -> Vec<String> {
    pcs.iter()
        .enumerate()
        // A return address points after its call: look up the call itself.
        .map(|(i, pc)| frame_name(if i == 0 { *pc } else { pc.saturating_sub(1) }))
        .collect()
}

#[cfg(windows)]
fn frame_name(pc: usize) -> String {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
    let mut module = std::ptr::null_mut();
    // SAFETY: the address is only used to find the module holding it.
    let found = unsafe {
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, pc as *const u16, &mut module)
    } != 0;
    if !found || module.is_null() {
        return format!("0x{pc:x}");
    }
    let mut buf = [0u16; 520];
    let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or("?").to_string();
    let base = module as usize;
    let rva = pc - base;
    // SAFETY: `base` is a loaded module's image, mapped while it stays loaded.
    match unsafe { export_name(base, rva) } {
        Some(name) => format!("{file}!{name}"),
        None => format!("{file}+0x{rva:x}"),
    }
}

#[cfg(not(windows))]
fn frame_name(pc: usize) -> String {
    format!("0x{pc:x}")
}

/// The exported function nearest below `rva` in the image at `base`, as
/// `name+0x..`. None when the image exports nothing near it.
#[cfg(windows)]
unsafe fn export_name(base: usize, rva: usize) -> Option<String> {
    let p = base as *const u8;
    let rd16 = |o: usize| (p.add(o) as *const u16).read_unaligned() as usize;
    let rd32 = |o: usize| (p.add(o) as *const u32).read_unaligned() as usize;
    if rd16(0) != 0x5A4D {
        return None;
    }
    let nt = rd32(0x3C);
    if rd32(nt) != 0x4550 {
        return None;
    }
    let opt = nt + 24;
    let dirs = opt + if rd16(opt) == 0x20B { 112 } else { 96 };
    let (exp, exp_size) = (rd32(dirs), rd32(dirs + 4));
    if exp == 0 || exp_size == 0 {
        return None;
    }
    let names = rd32(exp + 0x18);
    let (funcs, name_rvas, ords) = (rd32(exp + 0x1C), rd32(exp + 0x20), rd32(exp + 0x24));
    let mut best: Option<(usize, usize)> = None;
    for i in 0..names.min(20_000) {
        let ord = rd16(ords + i * 2);
        let f = rd32(funcs + ord * 4);
        // A forwarder's "address" is a name inside the export table.
        if f >= exp && f < exp + exp_size {
            continue;
        }
        if f <= rva && best.is_none_or(|(b, _)| f > b) {
            best = Some((f, i));
        }
    }
    let (f, i) = best?;
    // Far past the nearest export: an unexported function inside the DLL.
    if rva - f > 0x4000 {
        return None;
    }
    let name = std::ffi::CStr::from_ptr(p.add(rd32(name_rvas + i * 4)) as *const std::ffi::c_char);
    Some(format!("{}+0x{:x}", name.to_string_lossy(), rva - f))
}

/// The frame that best names what the thread waits for: the innermost one
/// in Windows' DLLs is usually the call that blocks (`NtWriteFile`,
/// `NtWaitForSingleObject`), unless the app's own code is running.
pub fn headline(frames: &[String]) -> String {
    frames.first().cloned().unwrap_or_default()
}

/// Facts about this PC that make a window stall: which kind of drive the
/// program, its data and the downloads are on, the antivirus, and whether
/// Windows is an Insider (preview) build. Slow parts (asking Windows for
/// the antivirus) are limited to a few seconds.
pub fn pc_facts() -> String {
    let mut out = Vec::new();
    let program = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let data = crate::model::config_dir();
    let downloads = Some(std::path::PathBuf::from(crate::model::ui_pref_str("save_dir", ""))).filter(|p| !p.as_os_str().is_empty()).or_else(dirs::download_dir);
    for (what, path) in [("program", program), ("data", data), ("downloads", downloads)] {
        if let Some(p) = path {
            out.push(format!("{what}: {}", drive_kind(&p)));
        }
    }
    let mut lines = vec![out.join(", ")];
    if let Some(av) = antivirus() {
        lines.push(format!("Antivirus: {av}"));
    }
    if let Some(channel) = insider_channel() {
        lines.push(format!("Windows Insider: {channel}"));
    }
    lines.join("\n")
}

/// "local disk", "USB or removable drive", "network drive", "OneDrive
/// folder"... for the drive holding `path`.
#[cfg(windows)]
fn drive_kind(path: &std::path::Path) -> String {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
    let text = path.to_string_lossy().to_string();
    let low = text.to_ascii_lowercase();
    let cloud = if low.contains("\\onedrive") {
        ", OneDrive folder"
    } else if low.contains("\\dropbox") || low.contains("\\google drive") || low.contains("\\icloud") {
        ", cloud-synced folder"
    } else {
        ""
    };
    if text.starts_with("\\\\") {
        return format!("network share{cloud}");
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut root = [0u16; 520];
    // SAFETY: both buffers are NUL-terminated / sized as passed.
    let kind = unsafe {
        if GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) == 0 {
            return format!("unknown drive{cloud}");
        }
        GetDriveTypeW(root.as_ptr())
    };
    let kind = match kind {
        2 => "USB or removable drive",
        3 => "local disk",
        4 => "network drive",
        5 => "CD/DVD",
        6 => "RAM disk",
        _ => "unknown drive",
    };
    format!("{kind}{cloud}")
}

#[cfg(not(windows))]
fn drive_kind(path: &std::path::Path) -> String {
    let t = path.to_string_lossy();
    if t.starts_with("/media/") || t.starts_with("/run/media/") || t.starts_with("/Volumes/") {
        "removable or external drive".into()
    } else {
        "local disk".into()
    }
}

/// The antivirus products Windows knows of (Security Center), at most 5 s.
#[cfg(windows)]
fn antivirus() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "(Get-CimInstance -Namespace root/SecurityCenter2 -ClassName AntiVirusProduct -ErrorAction SilentlyContinue | ForEach-Object displayName) -join ', '",
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null())
    .creation_flags(0x0800_0000);
    let mut child = cmd.spawn().ok()?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
    let mut text = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut text).ok()?;
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(not(windows))]
fn antivirus() -> Option<String> {
    None
}

/// The Insider channel ("Canary", "Dev", "Beta"...) when Windows is a
/// preview build.
#[cfg(windows)]
fn insider_channel() -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let read = |key: &str, value: &str| -> Option<String> {
        let k: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
        let v: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = [0u16; 128];
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: NUL-terminated names; `buf`/`len` describe a writable buffer.
        let rc = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
        (rc == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]).trim_end_matches('\0').to_string())
    };
    read(r"SOFTWARE\Microsoft\WindowsSelfHost\UI\Selection", "UIBranch")
        .or_else(|| read(r"SOFTWARE\Microsoft\WindowsSelfHost\Applicability", "BranchName"))
        .filter(|s| !s.is_empty())
}

#[cfg(not(windows))]
fn insider_channel() -> Option<String> {
    None
}

#[cfg(all(test, windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests {
    use super::*;

    /// A thread stuck in a long sleep: its snapshot shows the wait in
    /// Windows' own DLLs, and the thread runs on afterwards.
    #[test]
    fn a_sleeping_threads_stack_names_the_wait() {
        let (tx, rx) = std::sync::mpsc::channel();
        let sleeper = std::thread::spawn(move || {
            tx.send(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1500));
            42
        });
        let tid = rx.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let pcs = stack_of_thread(tid);
        let frames = describe(&pcs);
        assert!(frames.len() >= 3, "{frames:?}");
        let text = frames.join("\n").to_ascii_lowercase();
        assert!(text.contains("ntdll.dll!") && (text.contains("wait") || text.contains("delayexecution") || text.contains("sleep")), "{text}");
        assert!(text.contains("basethreadinitthunk"), "the walk reaches the thread start: {text}");
        // Stopped only for the snapshot: it still finishes its work.
        assert_eq!(sleeper.join().unwrap(), 42);
    }

    #[test]
    fn this_threads_own_stack_is_not_taken() {
        let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        assert!(stack_of_thread(me).is_empty());
    }

    #[test]
    fn pc_facts_name_the_drives() {
        let f = pc_facts();
        assert!(f.contains("program: ") && f.contains("data: "), "{f}");
    }
}
