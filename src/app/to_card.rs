//! Android: downloads into a folder on a memory card or USB drive that only
//! Android's document interface opens. The file is downloaded to the phone's
//! storage, as always, and copied there once it is whole.
//!
//! Part of `src/app/mod.rs`.

use super::*;

impl CraftApp {
    /// A row about to start whose folder the app cannot write to itself: it
    /// downloads into the app's own folder, and remembers where it goes.
    pub(crate) fn keep_near(&mut self, idx: usize) {
        let d = &mut self.downloads[idx];
        let dir = std::path::PathBuf::from(&d.save_dir);
        if !d.move_to.is_empty() || !crate::android::tree_holds(&dir) {
            return;
        }
        if let Some(near) = crate::android::downloads_dir() {
            d.move_to = std::mem::replace(&mut d.save_dir, near);
        }
    }

    /// Copy what has finished, one file at a time. A copy that fails leaves
    /// the file on the phone's storage and is not tried again by itself.
    pub(crate) fn card_tick(&mut self) {
        if let Some((id, res)) = self.phone.to_card_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.phone.to_card_rx = None;
            self.phone.to_card.clear();
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                let dir = std::mem::take(&mut d.move_to);
                match res {
                    Ok(name) => {
                        let old = d.dest_path();
                        d.filename = name;
                        d.save_dir = dir;
                        let _ = std::fs::remove_file(old);
                        // The "Download complete" notice now opens the copy.
                        let _ = crate::android::call("finished", &[&id.to_string(), &d.filename, &d.dest_path().to_string_lossy()]);
                        self.push_log(format!("Copied #{id} to your folder."));
                    }
                    Err(why) => {
                        let name = d.filename.clone();
                        super::notify_now("Kept on the phone", &format!("{name} could not be copied to your folder: {why}"));
                        self.push_log(format!("#{id} stays on the phone: {why}"));
                    }
                }
            }
            self.save_queue();
        }
        if self.phone.to_card_rx.is_some() {
            return;
        }
        let next = self.downloads.iter().find(|d| !d.move_to.is_empty() && matches!(d.status, Status::Completed) && !self.tasks.contains_key(&d.id));
        let Some((id, from, dir)) = next.map(|d| (d.id, d.dest_path(), d.move_to.clone())) else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        self.phone.to_card.insert(id);
        self.phone.to_card_rx = Some(rx);
        std::thread::spawn(move || {
            let res = if from.is_file() {
                crate::android::tree_put(&from, &dir)
            } else {
                Err("it is a folder of several files".into())
            };
            let _ = tx.send((id, res));
        });
    }
}
