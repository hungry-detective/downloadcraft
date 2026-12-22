//! Android's `arboard`: the phone's clipboard, through the app's Java side
//! (`Platform.call("clip_get" / "clip_set")`).
use std::borrow::Cow;

#[derive(Debug)]
pub struct Error;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the clipboard could not be read")
    }
}
impl std::error::Error for Error {}

pub struct Clipboard;

impl Clipboard {
    pub fn new() -> Result<Self, Error> {
        Ok(Clipboard)
    }
    pub fn get_text(&mut self) -> Result<String, Error> {
        dcjni::call("clip_get", &[]).ok_or(Error)
    }
    pub fn set_text<'a, T: Into<Cow<'a, str>>>(&mut self, text: T) -> Result<(), Error> {
        let t: Cow<'a, str> = text.into();
        dcjni::call("clip_set", &[&t]).map(|_| ()).ok_or(Error)
    }
}
