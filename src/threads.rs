//! Work of its own thread, started so that a computer short of resources does
//! not close the app: `std::thread::spawn` panics when Windows refuses a
//! thread ("Insufficient system resources", os error 1450, issue #63).

use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often a refused thread is asked for again, and how long between.
/// Short, as the window may be the one asking.
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_millis(40);

/// Run `work` on a thread of its own. Refused five times in a row, it is
/// left out: what waits for its answer sees the channel closed, and what
/// comes back regularly is tried again the next time.
pub(crate) fn go<T: 'static, F: FnOnce() -> T + Send + 'static>(work: F) {
    go_with(work, |run| std::thread::Builder::new().spawn(run).map(|_| ()));
}

fn go_with<T: 'static, F: FnOnce() -> T + Send + 'static>(work: F, start: impl Fn(Box<dyn FnOnce() + Send>) -> std::io::Result<()>) -> bool {
    // A refused thread drops what it was given: the work stays here.
    let work = Arc::new(Mutex::new(Some(work)));
    let mut why = String::new();
    for n in 0..TRIES {
        if n > 0 {
            std::thread::sleep(PAUSE);
        }
        let mine = work.clone();
        let run = Box::new(move || {
            let w = mine.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(w) = w {
                w();
            }
        });
        match start(run) {
            Ok(()) => return true,
            Err(e) => why = e.to_string(),
        }
    }
    eprintln!("no thread for a background step, left out: {why}");
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn refusal() -> std::io::Error {
        std::io::Error::from_raw_os_error(1450)
    }

    #[test]
    fn a_thread_refused_at_first_still_does_its_work() {
        let (tx, rx) = std::sync::mpsc::channel();
        let asked = AtomicU32::new(0);
        let ok = go_with(move || tx.send(7).unwrap(), |run| {
            if asked.fetch_add(1, Ordering::SeqCst) < 2 {
                return Err(refusal());
            }
            std::thread::spawn(run);
            Ok(())
        });
        assert!(ok);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(7));
    }

    #[test]
    fn a_thread_never_given_closes_the_channel_and_nothing_panics() {
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        assert!(!go_with(move || tx.send(7).unwrap(), |_| Err(refusal())));
        assert_eq!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected));
    }
}
