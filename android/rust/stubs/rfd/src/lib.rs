//! Android's `rfd`: the "..." buttons through Android's own pickers (the
//! app's Java side, `Platform.call("pick_folder" / "pick_file" / "save_path")`).
//! The call waits for the answer, so never make it on the thread that draws:
//! Android waits for that one before it goes on (`platform::ask_path`).
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Debug)]
pub struct FileDialog {
    exts: Vec<String>,
    name: String,
    dir: String,
    title: String,
}

impl FileDialog {
    pub fn new() -> Self {
        FileDialog::default()
    }
    pub fn add_filter(mut self, _name: impl Into<String>, extensions: &[impl ToString]) -> Self {
        self.exts.extend(extensions.iter().map(|e| e.to_string()));
        self
    }
    /// The folder in use now: marked in the list of places.
    pub fn set_directory<P: AsRef<Path>>(mut self, path: P) -> Self {
        self.dir = path.as_ref().to_string_lossy().into_owned();
        self
    }
    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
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
        dcjni::call("pick_folder", &[&self.dir, &self.title]).filter(|p| !p.is_empty()).map(PathBuf::from)
    }
    /// A file to save: the app's own folder in Download (no picker).
    pub fn save_file(self) -> Option<PathBuf> {
        let name = if self.name.is_empty() { "download-craft.txt".to_string() } else { self.name };
        dcjni::call("save_path", &[&name]).filter(|p| !p.is_empty()).map(PathBuf::from)
    }
}
