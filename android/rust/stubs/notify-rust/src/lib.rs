//! Android's `notify-rust`: a notification through the app's Java side
//! (`Platform.call("notify", title, body)`).

#[derive(Debug)]
pub struct Error;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no desktop notifications on Android")
    }
}
impl std::error::Error for Error {}

#[derive(Default, Debug, Clone)]
pub struct Notification {
    pub summary: String,
    pub body: String,
}

pub struct NotificationHandle;

impl Notification {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn summary(&mut self, s: &str) -> &mut Self {
        self.summary = s.to_string();
        self
    }
    pub fn body(&mut self, s: &str) -> &mut Self {
        self.body = s.to_string();
        self
    }
    pub fn show(&self) -> Result<NotificationHandle, Error> {
        dcjni::call("notify", &[&self.summary, &self.body]).map(|_| NotificationHandle).ok_or(Error)
    }
}

pub fn set_application(_id: &str) -> Result<(), Error> {
    Ok(())
}
