//! Background threads that must not outlive the library: preview decodes,
//! waveform peaks, exports and file searches. A plugin host may unload the
//! plugin right after its last instance goes, and a thread still running
//! would execute code that is gone, so the last instance waits for them
//! ([`wait_idle`]) before it returns.

use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

static THREADS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

fn threads() -> std::sync::MutexGuard<'static, Vec<JoinHandle<()>>> {
    THREADS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run `f` on a new thread named `name`, tracked for [`wait_idle`].
pub fn spawn<F: FnOnce() + Send + 'static>(name: &str, f: F) -> std::io::Result<()> {
    let h = std::thread::Builder::new().name(name.into()).spawn(f)?;
    let mut v = threads();
    // Finished ones are joined at once (they have returned).
    let (done, running): (Vec<_>, Vec<_>) = std::mem::take(&mut *v).into_iter().partition(JoinHandle::is_finished);
    *v = running;
    v.push(h);
    drop(v);
    for t in done {
        let _ = t.join();
    }
    Ok(())
}

/// Tracked threads still running.
pub fn running() -> usize {
    threads().iter().filter(|t| !t.is_finished()).count()
}

/// Wait up to `timeout` for every tracked thread to end, and join them;
/// false when some still ran at the deadline.
pub fn wait_idle(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let (done, running): (Vec<_>, Vec<_>) = std::mem::take(&mut *threads()).into_iter().partition(JoinHandle::is_finished);
        for t in done {
            let _ = t.join();
        }
        if running.is_empty() {
            return true;
        }
        threads().extend(running);
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn waits_for_tracked_threads() {
        let go = Arc::new(AtomicBool::new(false));
        let g = go.clone();
        spawn("jobs-test", move || {
            while !g.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap();
        assert!(!wait_idle(Duration::from_millis(20)), "still running");
        go.store(true, Ordering::Release);
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(running(), 0);
    }
}
