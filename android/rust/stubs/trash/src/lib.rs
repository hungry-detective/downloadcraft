//! Android stand-in for `trash`: there is no trash to send to, so callers
//! fall back to deleting.
use std::path::Path;

#[derive(Debug)]
pub struct Error;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no trash on Android")
    }
}
impl std::error::Error for Error {}

pub fn delete<T: AsRef<Path>>(_path: T) -> Result<(), Error> {
    Err(Error)
}
