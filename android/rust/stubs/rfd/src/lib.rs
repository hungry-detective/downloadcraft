//! Android's `rfd`: the "..." buttons through Android's own pickers (the
//! app's Java side, `Platform.call("pick_folder" / "pick_file" / "save_path")`).
//! The call waits on this thread while Android shows the picker on its own.
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Debug)]
pub struct FileDialog {
    exts: Vec<String>,
    name: String,
}

impl FileDialog {
    pub fn new() -> Self {
        FileDialog::default()
    }
    pub fn add_filter(mut self, _name: impl Into<String>, extensions: &[impl ToString]) -> Self {
        self.exts.extend(extensions.iter().map(|e| e.to_string()));
        self
    }
    pub fn set_directory<P: AsRef<Path>>(self, _path: P) -> Self {
        self
    }
    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
    pub fn set_title(self, _title: impl Into<String>) -> Self {
        self
    }
    /// A file to open: Android's picker, the file copied into the app's cache.
    pub fn pick_file(self) -> Option<PathBuf> {
        dcjni::call("pick_file", &[&self.exts.join(",")]).filter(|p| !p.is_empty()).map(PathBuf::from)
    }
    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.pick_file().map(|p| vec![p])
    }
    /// A folder on the phone's storage, as a path.
    pub fn pick_folder(self) -> Option<PathBuf> {
        dcjni::call("pick_folder", &[]).filter(|p| !p.is_empty()).map(PathBuf::from)
    }
    /// A file to save: the app's own folder in Download (no picker).
    pub fn save_file(self) -> Option<PathBuf> {
        let name = if self.name.is_empty() { "download-craft.txt".to_string() } else { self.name };
        dcjni::call("save_path", &[&name]).filter(|p| !p.is_empty()).map(PathBuf::from)
    }
}
