//! The user's part of the Windows registry (HKCU), read and written with
//! Windows' own calls. It used to go through `reg.exe`, up to 25 of them at
//! every start: slow, and a program that adds itself to the sign-in list by
//! a command line is what antivirus programs take for malware (issue #81).
//! Keys are written as `HKCU\Software\…`; reading also takes `HKLM\…`.

use windows_sys::Win32::System::Registry::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn split(key: &str) -> Option<(HKEY, Vec<u16>)> {
    if let Some(k) = key.strip_prefix(r"HKCU\") {
        Some((HKEY_CURRENT_USER, wide(k)))
    } else {
        key.strip_prefix(r"HKLM\").map(|k| (HKEY_LOCAL_MACHINE, wide(k)))
    }
}

/// The text value `name` of `key` ("" is the key's default value).
pub(crate) fn get(key: &str, name: &str) -> Option<String> {
    let (root, sub) = split(key)?;
    let name = wide(name);
    let mut buf = vec![0u16; 1024];
    for _ in 0..3 {
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: both names end in a zero; `buf` and `len` describe a
        // buffer that may be written.
        let rc = unsafe { RegGetValueW(root, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
        match rc {
            0 => {
                let n = (len as usize / 2).min(buf.len());
                return Some(String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string());
            }
            234 => buf.resize(len as usize / 2 + 2, 0), // ERROR_MORE_DATA
            _ => return None,
        }
    }
    None
}

/// Whether `key` is there.
pub(crate) fn exists(key: &str) -> bool {
    let Some((root, sub)) = split(key) else { return false };
    let mut h: HKEY = std::ptr::null_mut();
    // SAFETY: a zero-ended name and a place for the handle, closed again.
    unsafe {
        let ok = RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut h) == 0;
        if ok {
            RegCloseKey(h);
        }
        ok
    }
}

/// Write the text value `name` of an HKCU `key`, made when it is missing.
/// One that already says so is left alone.
pub(crate) fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
    if get(key, name).as_deref() == Some(value) {
        return Ok(());
    }
    let (root, sub) = split(key).filter(|_| key.starts_with("HKCU")).ok_or("not the user's registry")?;
    let (name, data) = (wide(name), wide(value));
    // SAFETY: zero-ended names, and `data` with its size in bytes.
    let rc = unsafe { RegSetKeyValueW(root, sub.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) };
    done(rc)
}

/// Remove one value of an HKCU `key`; one that is not there is fine.
pub(crate) fn remove(key: &str, name: &str) -> Result<(), String> {
    let (root, sub) = split(key).filter(|_| key.starts_with("HKCU")).ok_or("not the user's registry")?;
    let name = wide(name);
    // SAFETY: zero-ended names.
    done(unsafe { RegDeleteKeyValueW(root, sub.as_ptr(), name.as_ptr()) })
}

/// Remove an HKCU `key` with what is in it; one that is not there is fine.
pub(crate) fn remove_key(key: &str) -> Result<(), String> {
    let (root, sub) = split(key).filter(|_| key.starts_with("HKCU") && key.matches('\\').count() >= 3).ok_or("not a key of ours")?;
    // SAFETY: a zero-ended name, never empty and never near the top.
    done(unsafe { RegDeleteTreeW(root, sub.as_ptr()) })
}

fn done(rc: u32) -> Result<(), String> {
    match rc {
        0 | 2 => Ok(()), // done, or not there
        n => Err(std::io::Error::from_raw_os_error(n as i32).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_read_and_removed() {
        let key = format!(r"HKCU\Software\DownloadCraft\Test-{}", std::process::id());
        assert!(!exists(&key));
        assert_eq!(get(&key, "a"), None);
        set(&key, "a", "\"D:\\বাংলা x\\y.exe\" --startup").unwrap();
        set(&key, "", "main").unwrap();
        let long = "x".repeat(5000);
        set(&key, "long", &long).unwrap();
        assert_eq!(get(&key, "a").as_deref(), Some("\"D:\\বাংলা x\\y.exe\" --startup"));
        assert_eq!(get(&key, "").as_deref(), Some("main"));
        assert_eq!(get(&key, "long"), Some(long));
        remove(&key, "a").unwrap();
        remove(&key, "a").unwrap();
        assert_eq!(get(&key, "a"), None);
        assert!(exists(&key));
        remove_key(&key).unwrap();
        remove_key(&key).unwrap();
        assert!(!exists(&key));
        assert!(set(r"HKLM\Software\DownloadCraft", "a", "b").is_err());
        assert!(remove_key(r"HKCU\Software").is_err());
    }
}
