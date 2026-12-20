//! Android stand-in for `arboard`: the clipboard cannot be opened.
use std::borrow::Cow;

#[derive(Debug)]
pub struct Error;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no clipboard on Android yet")
    }
}
impl std::error::Error for Error {}

pub struct Clipboard;

impl Clipboard {
    pub fn new() -> Result<Self, Error> {
        Err(Error)
    }
    pub fn get_text(&mut self) -> Result<String, Error> {
        Err(Error)
    }
    pub fn set_text<'a, T: Into<Cow<'a, str>>>(&mut self, _text: T) -> Result<(), Error> {
        Err(Error)
    }
}
