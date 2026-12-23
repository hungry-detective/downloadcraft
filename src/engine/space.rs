//! Room on the disk. A download that cannot fit is stopped when its size is
//! known, counting what the other downloads to the same disk still need, and
//! every download stops while there is still a little room left: a disk
//! filled to its last byte breaks other programs, and Windows with them.
//!
//! Disks that set a file's whole size aside when it is made (FAT and exFAT:
//! memory cards, USB sticks) are left to themselves: they refuse a file too
//! big at once, and what is set aside already must not be counted again.
//!
//! What came stays: with room made, Retry goes on from there.

use super::*;
use std::path::Path;
use std::sync::{Mutex, Weak};

/// Left free on the disk after a big download; a small one leaves its own
/// size (a 1 MB file still goes on a disk with 50 MB free).
const SPARE: u64 = 64 << 20;

/// A download whose size nobody knows stops with this much left.
const LAST: u64 = 16 << 20;

/// The downloads running now that were found to fit, by disk: one too big
/// is stopped, and claims nothing from the others meanwhile. The flag: only the finished file goes
/// there (its unfinished data is in the temporary folder, on another disk).
static RUNNING: Mutex<Vec<(String, bool, Weak<SharedState>)>> = Mutex::new(Vec::new());

/// The nearest folder of `path` that is there (the save folder may not be
/// made yet).
fn standing(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| p.is_dir())
}

/// Bytes this user may still write where `dir` is, and the disk's name.
#[cfg(windows)]
pub fn free_on(dir: &Path) -> Option<(u64, String)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumePathNameW};
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    let mut root = [0u16; 300];
    // SAFETY: both strings end with a zero, the buffer's length is given.
    unsafe {
        if GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            return None;
        }
        GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32);
    }
    let end = root.iter().position(|c| *c == 0).unwrap_or(0);
    Some((free, String::from_utf16_lossy(&root[..end]).trim_end_matches('\\').to_string()))
}

/// Files here take room only as they are written.
#[cfg(windows)]
fn grows(dir: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW};
    const SPARSE_FILES: u32 = 0x40; // FILE_SUPPORTS_SPARSE_FILES
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut root = [0u16; 300];
    let mut flags = 0u32;
    // SAFETY: both strings end with a zero; what is not asked for is null.
    unsafe {
        GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) != 0
            && GetVolumeInformationW(root.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut flags, std::ptr::null_mut(), 0) != 0
            && flags & SPARSE_FILES != 0
    }
}

/// The same, seen on a small file made and removed there: the system names
/// a card's format only behind Android's own layer.
#[cfg(unix)]
fn grows(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    const SIZE: u64 = 1 << 20;
    let probe = dir.join(format!(".dcroom-{}-{:?}", std::process::id(), std::thread::current().id()));
    let blocks = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).and_then(|f| {
        f.set_len(SIZE)?;
        Ok(f.metadata()?.blocks())
    });
    let _ = std::fs::remove_file(&probe);
    blocks.is_ok_and(|b| b * 512 < SIZE / 2)
}

#[cfg(unix)]
pub fn free_on(dir: &Path) -> Option<(u64, String)> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `c` ends with a zero; `st` is read only after success.
    let st = unsafe {
        if libc::statvfs(c.as_ptr(), st.as_mut_ptr()) != 0 {
            return None;
        }
        st.assume_init()
    };
    // Some network and virtual disks tell no size at all: not "full".
    if st.f_blocks == 0 {
        return None;
    }
    let unit = if st.f_frsize > 0 { st.f_frsize as u64 } else { st.f_bsize as u64 };
    Some(((st.f_bavail as u64).saturating_mul(unit), format!("disk {}", std::fs::metadata(dir).ok()?.dev())))
}

/// Bytes `s` still has to write: nothing known, nothing counted.
fn still_needs(s: &SharedState) -> u64 {
    if !s.has_total.load(Ordering::SeqCst) || s.succeeded.load(Ordering::SeqCst) || s.cancelled.load(Ordering::SeqCst) {
        return 0;
    }
    let total = s.total.load(Ordering::SeqCst);
    let left = total.saturating_sub(s.downloaded.load(Ordering::SeqCst));
    // Picture and sound apart: the joined file is written beside them.
    if s.merged.load(Ordering::SeqCst) { left.saturating_mul(2) } else { left }
}

/// The same for the disk the finished file is moved to from the temporary
/// folder: all of it.
fn whole(s: &SharedState) -> u64 {
    if still_needs(s) == 0 { 0 } else { s.total.load(Ordering::SeqCst) }
}

/// The disk as the message says it: Windows' names say something ("D:"),
/// numbers do not.
fn named(disk: &str) -> &str {
    if disk.is_empty() || disk.starts_with("disk ") { "the disk" } else { disk }
}

/// Why `need` more bytes do not fit, with `free` there and `others` wanted by
/// other downloads. `None`: they do.
fn short_of(need: u64, free: u64, others: u64, disk: &str) -> Option<String> {
    if need == 0 || need.saturating_add(others).saturating_add(need.min(SPARE)) <= free {
        return None;
    }
    let fmt = crate::model::format_bytes;
    let on = named(disk);
    let rest = if others > 0 { format!("; other downloads still need {}", fmt(others)) } else { String::new() };
    Some(format!("not enough space on {on} ({} more is needed, {} is free{rest})", fmt(need), fmt(free)))
}

/// Room for `need` bytes on `disk`, taken for `me` when it is there; else why
/// not. One at a time, so two that start together both count.
fn take_room(disk: &str, moved: bool, me: &Arc<SharedState>, need: u64, free: u64) -> Option<String> {
    let mut all = mutex_guard(&RUNNING);
    all.retain(|(_, _, s)| s.strong_count() > 0);
    let others = all
        .iter()
        .filter(|(d, _, _)| d == disk)
        .filter_map(|(_, moved, s)| Some((*moved, s.upgrade()?)))
        .filter(|(_, s)| !Arc::ptr_eq(s, me))
        .map(|(moved, s)| if moved { whole(&s) } else { still_needs(&s) })
        .fold(0, u64::saturating_add);
    let why = short_of(need, free, others, disk);
    if why.is_none() && !all.iter().any(|(d, m, s)| d == disk && *m == moved && std::ptr::eq(s.as_ptr(), Arc::as_ptr(me))) {
        all.push((disk.to_string(), moved, Arc::downgrade(me)));
    }
    why
}

async fn look(dir: PathBuf) -> Option<(u64, String)> {
    tokio::task::spawn_blocking(move || free_on(&dir)).await.ok().flatten()
}

/// Resolves when `shared`'s download has no room; else never.
async fn no_room(dest: &Path, shared: &Arc<SharedState>) -> String {
    let Some(home) = standing(dest).map(Path::to_path_buf) else { return std::future::pending().await };
    let Some((_, home_disk)) = look(home.clone()).await else { return std::future::pending().await };
    // Unfinished data goes to the temporary folder, when Settings has one.
    let (mut dir, mut disk) = (home.clone(), home_disk.clone());
    if let Some(work) = work_dir().and_then(|w| standing(&w.join("x")).map(Path::to_path_buf)) {
        if let Some((_, d)) = look(work.clone()).await {
            (dir, disk) = (work, d);
        }
    }
    let moved = disk != home_disk;
    let (d, h) = (dir.clone(), home.clone());
    let Ok((counts, home_counts)) = tokio::task::spawn_blocking(move || {
        let counts = grows(&d);
        (counts, if d == h { counts } else { grows(&h) })
    })
    .await
    else {
        return std::future::pending().await;
    };
    let mut judged = 0u64;
    let mut wait = 50u64;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        let total = if shared.has_total.load(Ordering::SeqCst) { shared.total.load(Ordering::SeqCst) } else { 0 };
        wait = if total == 0 { 200 } else { 2000 };
        let Some((free, _)) = look(dir.clone()).await else { continue };
        // The size was just learnt (or grew): room for the whole of it.
        // Later only the floor counts: others come and go meanwhile.
        if total > judged.saturating_add(judged / 10) {
            judged = total;
            let why = if counts { take_room(&disk, false, shared, still_needs(shared), free) } else { None };
            if let Some(why) = why {
                return why;
            }
            if moved && home_counts {
                if let Some((free, _)) = look(home.clone()).await {
                    if let Some(why) = take_room(&home_disk, true, shared, whole(shared), free) {
                        return why;
                    }
                }
            }
        }
        let left = still_needs(shared);
        if free < SPARE && !shared.paused.load(Ordering::SeqCst) && ((counts && left > free) || (total == 0 && free < LAST)) {
            return format!("not enough space on {} (only {} is free)", named(&disk), crate::model::format_bytes(free));
        }
    }
}

/// `job`, stopped with the reason when its file does not fit on the disk.
pub async fn with_room(dest: PathBuf, shared: Arc<SharedState>, log: String, job: impl std::future::Future<Output = Result<()>>) -> Result<()> {
    let mut job = std::pin::pin!(job);
    let why = tokio::select! {
        biased;
        r = &mut job => return r,
        why = no_room(&dest, &shared) => why,
    };
    job_log(&log, format!("stopped: {why}"));
    // Stopped as by the user, so every part and helper lets go and what
    // came is kept; then the reason is told instead.
    let by_user = shared.cancelled.swap(true, Ordering::SeqCst);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), &mut job).await;
    if !by_user {
        shared.cancelled.store(false, Ordering::SeqCst);
    }
    Err(anyhow!("{why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_is_shared_with_the_other_downloads() {
        let gb = 1u64 << 30;
        assert!(short_of(5 * gb, 6 * gb, 0, "D:").is_none());
        let why = short_of(5 * gb, 6 * gb, 2 * gb, "D:").unwrap();
        assert!(why.contains("not enough space on D:") && why.contains("other downloads still need"), "{why}");
        assert!(crate::model::failure_next_step(&why).contains("disk is full"));
        assert!(short_of(5 * gb, 5 * gb, 0, "disk 7").unwrap().contains("on the disk"));
        assert!(short_of(0, 0, gb, "D:").is_none());
        let mb = 1u64 << 20;
        assert!(short_of(mb, 50 * mb, 0, "D:").is_none(), "a small file on a nearly full disk");
        assert!(short_of(40 * mb, 50 * mb, 0, "D:").is_some());
    }

    #[test]
    fn this_disk_tells_its_room() {
        let (free, disk) = free_on(&std::env::temp_dir()).expect("no answer for the temp folder");
        assert!(free > 0 && !disk.is_empty());
        #[cfg(any(windows, target_os = "linux"))]
        assert!(grows(&std::env::temp_dir()));
        assert_eq!(standing(&std::env::temp_dir().join("not/made/yet.bin")).unwrap(), std::env::temp_dir().as_path());
    }

    #[test]
    fn one_too_big_takes_no_room() {
        let gb = 1u64 << 30;
        let row = |n: u64| {
            let s = Arc::new(SharedState::new());
            s.total.store(n, Ordering::SeqCst);
            s.has_total.store(true, Ordering::SeqCst);
            s
        };
        let (big, a, b) = (row(900 * gb), row(6 * gb), row(6 * gb));
        assert!(take_room("T1:", false, &big, 900 * gb, 10 * gb).is_some());
        assert!(take_room("T1:", false, &a, 6 * gb, 10 * gb).is_none(), "the big one was stopped");
        assert!(take_room("T1:", false, &b, 6 * gb, 10 * gb).unwrap().contains("still need 6.00 GB"));
        a.succeeded.store(true, Ordering::SeqCst);
        assert!(take_room("T1:", false, &b, 6 * gb, 10 * gb).is_none(), "the first has finished");
        assert!(take_room("T2:", false, &row(gb), gb, 10 * gb).is_none(), "another disk");
    }

    /// Bigger than any disk: stopped with the reason, though the job would
    /// never end, and not left marked as cancelled.
    #[tokio::test]
    async fn a_download_that_cannot_fit_stops() {
        let shared = Arc::new(SharedState::new());
        let s = shared.clone();
        let job = async move {
            s.total.store(1 << 60, Ordering::SeqCst);
            s.has_total.store(true, Ordering::SeqCst);
            while !s.cancelled.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            Err(anyhow!("cancelled"))
        };
        let t = std::time::Instant::now();
        let e = with_room(std::env::temp_dir().join("dc-too-big.bin"), shared.clone(), String::new(), job).await.unwrap_err();
        assert!(e.to_string().contains("not enough space"), "{e}");
        assert!(t.elapsed().as_secs() < 3 && !shared.cancelled.load(Ordering::SeqCst));
        // One that fits runs through.
        with_room(std::env::temp_dir().join("dc-fits.bin"), Arc::new(SharedState::new()), String::new(), async { Ok(()) }).await.unwrap();
    }
}
