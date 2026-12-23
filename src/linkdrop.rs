//! Links dragged from a browser onto a window (Windows).
//!
//! The window library takes only files dragged onto a window (Explorer's
//! CF_HDROP): a link dragged from Chrome, Edge or Firefox is text, and
//! Windows answered "no entry". [`accept`] puts a drop handler of our own on
//! the calling thread's window, which takes links (the browser's
//! "UniformResourceLocatorW", Firefox's "text/x-moz-url", or plain text) as
//! well as files; [`take`] hands over what was dropped, [`hovering`] says
//! whether something is being dragged over the window now.
//!
//! It is a small COM object written by hand (an `IDropTarget`), so only
//! the few Windows calls it needs are declared here.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

/// What a drop brought: links, and paths of dropped files.
#[derive(Default, Debug)]
pub struct Dropped {
    pub links: Vec<String>,
    pub files: Vec<std::path::PathBuf>,
}

static DROPPED: Mutex<Option<Dropped>> = Mutex::new(None);
static HOVER: AtomicBool = AtomicBool::new(false);
/// The app's own files are being dragged out: its window does not take them.
static OWN: AtomicBool = AtomicBool::new(false);

/// The window to wake when something was dropped.
static WAKE: Mutex<Option<egui::Context>> = Mutex::new(None);

/// Set around the app's own drag (`platform::drag_files_out`).
pub fn own_drag(on: bool) {
    OWN.store(on, Ordering::Relaxed);
}

/// What was dropped since the last call.
pub fn take() -> Option<Dropped> {
    DROPPED.lock().ok().and_then(|mut d| d.take())
}

/// Something is being dragged over the window.
pub fn hovering() -> bool {
    HOVER.load(Ordering::Relaxed)
}

/// Links in dropped text: every http(s) or magnet link, one per line or
/// separated by spaces (a browser's URL format is "link\r\ntitle").
pub fn links_in(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace())
        .map(|w| w.trim_matches(|c: char| c == '"' || c == '<' || c == '>' || c == '\0'))
        .map(crate::model::plain_link)
        .filter(|w| w.starts_with("http://") || w.starts_with("https://") || w.starts_with("magnet:?"))
        .fold(Vec::new(), |mut v, w| {
            if !v.contains(&w) {
                v.push(w);
            }
            v
        })
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;

    type Hresult = i32;
    const S_OK: Hresult = 0;
    const E_NOINTERFACE: Hresult = 0x8000_4002u32 as i32;
    const DROPEFFECT_NONE: u32 = 0;
    const DROPEFFECT_COPY: u32 = 1;
    const DROPEFFECT_LINK: u32 = 4;
    const TYMED_HGLOBAL: u32 = 1;
    const DVASPECT_CONTENT: u32 = 1;
    const CF_UNICODETEXT: u16 = 13;
    const CF_HDROP: u16 = 15;

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_IDROPTARGET: Guid = Guid(0x0000_0122, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

    #[repr(C)]
    struct FormatEtc {
        cf: u16,
        ptd: *mut c_void,
        aspect: u32,
        lindex: i32,
        tymed: u32,
    }
    #[repr(C)]
    struct StgMedium {
        tymed: u32,
        handle: *mut c_void,
        release: *mut c_void,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PointL {
        _x: i32,
        _y: i32,
    }

    /// Windows' helper that draws the picture under the pointer. A window
    /// that does not pass the drag on to it makes the picture vanish over
    /// it and come back half drawn (white, black or without its label).
    const CLSID_DRAGDROPHELPER: Guid = Guid(0x4657_278A, 0x411B, 0x11d2, [0x83, 0x9A, 0, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
    const IID_IDROPTARGETHELPER: Guid = Guid(0x4657_278B, 0x411B, 0x11d2, [0x83, 0x9A, 0, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);

    #[repr(C)]
    struct HelperVtbl {
        _unknown: [*const c_void; 3],
        drag_enter: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *const PointL, u32) -> Hresult,
        drag_leave: unsafe extern "system" fn(*mut c_void) -> Hresult,
        drag_over: unsafe extern "system" fn(*mut c_void, *const PointL, u32) -> Hresult,
        drop: unsafe extern "system" fn(*mut c_void, *mut c_void, *const PointL, u32) -> Hresult,
        _show: *const c_void,
    }

    /// The helper's table and object, when Windows gave one.
    unsafe fn helper<'a>(this: *mut Target) -> Option<(&'a HelperVtbl, *mut c_void)> {
        let h = (*this).helper;
        (!h.is_null()).then(|| (&**(h as *const *const HelperVtbl), h))
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> Hresult;
        fn OleInitialize(reserved: *mut c_void) -> Hresult;
        fn RegisterDragDrop(hwnd: *mut c_void, target: *mut c_void) -> Hresult;
        fn RevokeDragDrop(hwnd: *mut c_void) -> Hresult;
        fn ReleaseStgMedium(medium: *mut StgMedium);
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(h: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(h: *mut c_void) -> i32;
        fn GlobalSize(h: *mut c_void) -> usize;
    }
    #[link(name = "user32")]
    extern "system" {
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn DragQueryFileW(drop: *mut c_void, index: u32, file: *mut u16, len: u32) -> u32;
    }

    /// IDataObject's table: IUnknown's three, then GetData.
    #[repr(C)]
    struct DataObjectVtbl {
        _qi: *const c_void,
        _add_ref: *const c_void,
        _release: *const c_void,
        get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> Hresult,
    }

    #[repr(C)]
    struct DropTargetVtbl {
        qi: unsafe extern "system" fn(*mut Target, *const Guid, *mut *mut c_void) -> Hresult,
        add_ref: unsafe extern "system" fn(*mut Target) -> u32,
        release: unsafe extern "system" fn(*mut Target) -> u32,
        drag_enter: unsafe extern "system" fn(*mut Target, *mut c_void, u32, PointL, *mut u32) -> Hresult,
        drag_over: unsafe extern "system" fn(*mut Target, u32, PointL, *mut u32) -> Hresult,
        drag_leave: unsafe extern "system" fn(*mut Target) -> Hresult,
        drop: unsafe extern "system" fn(*mut Target, *mut c_void, u32, PointL, *mut u32) -> Hresult,
    }

    #[repr(C)]
    struct Target {
        vtbl: *const DropTargetVtbl,
        refs: AtomicU32,
        hwnd: *mut c_void,
        helper: *mut c_void,
    }

    static VTBL: DropTargetVtbl = DropTargetVtbl { qi, add_ref, release, drag_enter, drag_over, drag_leave, drop };

    unsafe extern "system" fn qi(this: *mut Target, iid: *const Guid, out: *mut *mut c_void) -> Hresult {
        if !iid.is_null() && (*iid == IID_IUNKNOWN || *iid == IID_IDROPTARGET) {
            *out = this as *mut c_void;
            add_ref(this);
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
    unsafe extern "system" fn add_ref(this: *mut Target) -> u32 {
        (*this).refs.fetch_add(1, Ordering::SeqCst) + 1
    }
    // The object lives as long as the process (its window does): never freed.
    unsafe extern "system" fn release(this: *mut Target) -> u32 {
        (*this).refs.fetch_sub(1, Ordering::SeqCst).saturating_sub(1).max(1)
    }
    unsafe extern "system" fn drag_enter(this: *mut Target, data: *mut c_void, _: u32, at: PointL, effect: *mut u32) -> Hresult {
        let ok = !OWN.load(Ordering::Relaxed) && !read(data, true).is_empty();
        HOVER.store(ok, Ordering::Relaxed);
        *effect = pick_effect(ok, *effect);
        if let Some((v, h)) = helper(this) {
            (v.drag_enter)(h, (*this).hwnd, data, &at, *effect);
        }
        S_OK
    }
    unsafe extern "system" fn drag_over(this: *mut Target, _: u32, at: PointL, effect: *mut u32) -> Hresult {
        *effect = pick_effect(HOVER.load(Ordering::Relaxed), *effect);
        if let Some((v, h)) = helper(this) {
            (v.drag_over)(h, &at, *effect);
        }
        S_OK
    }
    /// Copy when the source allows it, else link; nothing when unwanted.
    fn pick_effect(ok: bool, allowed: u32) -> u32 {
        if !ok {
            DROPEFFECT_NONE
        } else if allowed & DROPEFFECT_COPY != 0 || allowed & DROPEFFECT_LINK == 0 {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_LINK
        }
    }
    unsafe extern "system" fn drag_leave(this: *mut Target) -> Hresult {
        HOVER.store(false, Ordering::Relaxed);
        if let Some((v, h)) = helper(this) {
            (v.drag_leave)(h);
        }
        S_OK
    }
    unsafe extern "system" fn drop(this: *mut Target, data: *mut c_void, _: u32, at: PointL, effect: *mut u32) -> Hresult {
        HOVER.store(false, Ordering::Relaxed);
        let got = read(data, false);
        *effect = if got.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT_COPY };
        if let Some((v, h)) = helper(this) {
            (v.drop)(h, data, &at, *effect);
        }
        if !got.is_empty() {
            if let Ok(mut d) = DROPPED.lock() {
                let slot = d.get_or_insert_with(Dropped::default);
                slot.links.extend(got.links);
                slot.files.extend(got.files);
            }
            if let Some(ctx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                ctx.request_repaint();
            }
        }
        S_OK
    }

    impl Dropped {
        fn is_empty(&self) -> bool {
            self.links.is_empty() && self.files.is_empty()
        }
    }

    fn format(name: &str) -> u16 {
        let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: a NUL-terminated name.
        unsafe { RegisterClipboardFormatW(w.as_ptr()) as u16 }
    }

    /// The data in `cf` as an HGLOBAL, given to `f` while locked.
    unsafe fn with_global<R>(data: *mut c_void, cf: u16, f: impl FnOnce(*mut c_void, *mut c_void, usize) -> R) -> Option<R> {
        if data.is_null() || cf == 0 {
            return None;
        }
        let vtbl = *(data as *const *const DataObjectVtbl);
        let fe = FormatEtc { cf, ptd: std::ptr::null_mut(), aspect: DVASPECT_CONTENT, lindex: -1, tymed: TYMED_HGLOBAL };
        let mut m = StgMedium { tymed: 0, handle: std::ptr::null_mut(), release: std::ptr::null_mut() };
        if ((*vtbl).get_data)(data, &fe, &mut m) != S_OK || m.tymed != TYMED_HGLOBAL || m.handle.is_null() {
            return None;
        }
        let p = GlobalLock(m.handle);
        let out = if p.is_null() { None } else { Some(f(m.handle, p, GlobalSize(m.handle))) };
        if !p.is_null() {
            GlobalUnlock(m.handle);
        }
        ReleaseStgMedium(&mut m);
        out
    }

    unsafe fn wide_text(p: *mut c_void, size: usize) -> String {
        let n = size / 2;
        let s = std::slice::from_raw_parts(p as *const u16, n);
        let end = s.iter().position(|c| *c == 0).unwrap_or(n);
        String::from_utf16_lossy(&s[..end])
    }

    /// Links and files in a drag. `peek`: only whether there is any.
    unsafe fn read(data: *mut c_void, peek: bool) -> Dropped {
        let mut out = Dropped::default();
        // Files from Explorer (a .txt or .url of links).
        // (The file list is read through its handle, an HDROP.)
        let _ = with_global(data, CF_HDROP, |h, _, _| {
            let n = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
            for i in 0..n {
                let len = DragQueryFileW(h, i, std::ptr::null_mut(), 0);
                let mut buf = vec![0u16; len as usize + 1];
                DragQueryFileW(h, i, buf.as_mut_ptr(), len + 1);
                out.files.push(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
            }
        });
        if !out.files.is_empty() {
            return out;
        }
        // A link: the browsers' own formats first, then plain text.
        for cf in [format("UniformResourceLocatorW"), format("text/x-moz-url"), CF_UNICODETEXT] {
            if let Some(text) = with_global(data, cf, |_, p, size| wide_text(p, size)) {
                out.links = links_in(&text);
                if !out.links.is_empty() {
                    break;
                }
            }
        }
        if peek && out.links.is_empty() {
            // Some sources answer only on drop: let the drag in when there is
            // text at all, and judge it then.
            if with_global(data, CF_UNICODETEXT, |_, _, _| ()).is_some() {
                out.links.push(String::new());
            }
        }
        out
    }

    pub fn accept() -> bool {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, IsWindowVisible};
        static FOUND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
        unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> i32 {
            if IsWindowVisible(hwnd) != 0 {
                FOUND.store(hwnd as isize, Ordering::SeqCst);
                return 0;
            }
            1
        }
        // SAFETY: this thread's own top-level windows; the drop target is a
        // static-lifetime object registered on the window's own thread.
        unsafe {
            FOUND.store(0, Ordering::SeqCst);
            EnumThreadWindows(GetCurrentThreadId(), Some(each), 0);
            let hwnd = FOUND.load(Ordering::SeqCst) as *mut c_void;
            accept_on(hwnd)
        }
    }

    /// Our handler on `hwnd`, a window of this thread.
    pub fn accept_on(hwnd: *mut c_void) -> bool {
        // SAFETY: as above.
        unsafe {
            if hwnd.is_null() {
                return false;
            }
            OleInitialize(std::ptr::null_mut());
            let mut helper: *mut c_void = std::ptr::null_mut();
            // 1 = CLSCTX_INPROC_SERVER. Without it drops still work.
            if CoCreateInstance(&CLSID_DRAGDROPHELPER, std::ptr::null_mut(), 1, &IID_IDROPTARGETHELPER, &mut helper) != S_OK {
                helper = std::ptr::null_mut();
            }
            let target = Box::into_raw(Box::new(Target { vtbl: &VTBL, refs: AtomicU32::new(1), hwnd, helper }));
            RevokeDragDrop(hwnd);
            RegisterDragDrop(hwnd, target as *mut c_void) == S_OK
        }
    }
}

/// Take links and files dragged onto this thread's window from now on.
/// True once in place (call it each frame until it is).
pub fn accept() -> bool {
    #[cfg(windows)]
    {
        win::accept()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// [`accept`] for one window, which is redrawn when something is dropped.
/// The window library's own handler takes only files and does not pass the
/// drag on to Windows' picture (see the helper above).
#[cfg(windows)]
pub fn accept_on(ctx: &egui::Context, hwnd: isize) -> bool {
    if let Ok(mut w) = WAKE.lock() {
        *w = Some(ctx.clone());
    }
    win::accept_on(hwnd as *mut std::ffi::c_void)
}

#[cfg(not(windows))]
pub fn accept_on(_ctx: &egui::Context, _hwnd: isize) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_in_dropped_text() {
        assert_eq!(links_in("https://example.com/file.zip\r\nThe file"), vec!["https://example.com/file.zip"]);
        assert_eq!(links_in("a https://x.test/1 and <https://x.test/2> https://x.test/1"), vec!["https://x.test/1", "https://x.test/2"]);
        assert_eq!(links_in("magnet:?xt=urn:btih:abc"), vec!["magnet:?xt=urn:btih:abc"]);
        assert!(links_in("just words").is_empty());
    }
}
