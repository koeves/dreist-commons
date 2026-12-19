//! `jobs::stop_all` (its own test binary: the stop request is process-wide
//! and would abort exports running in other tests).

use dreist_engine::jobs;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// One test at a time: each would clear the other's stop request.
static ALONE: Mutex<()> = Mutex::new(());

/// A job that only ends when asked to stop ends on `stop_all`, and the
/// request is cleared afterwards so later jobs run.
#[test]
fn stop_all_ends_jobs_that_check_stopping() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    jobs::spawn("stop-test", || {
        let until = Instant::now() + Duration::from_secs(60);
        while !jobs::stopping() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
    })
    .unwrap();
    assert!(!jobs::wait_idle(Duration::from_millis(30)), "runs until asked to stop");
    let t = Instant::now();
    assert!(jobs::stop_all(Duration::from_secs(10)), "ended when asked");
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(!jobs::stopping(), "the request is cleared");
    assert_eq!(jobs::running(), 0);
}

/// An export started while the jobs are being stopped ends with "aborted"
/// at its first progress step instead of rendering on.
#[test]
fn exports_abort_while_jobs_stop() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let p = dreist_formats::legacy::content_dir().join(dreist_formats::legacy::DEMO_FACTORY).join("Presets/Hollow.geist");
    let Ok(proj) = dreist_formats::Project::load(&p) else { return };
    let samples = dreist_formats::model::samples_dir(&p);
    let opts = dreist_engine::export::Options::default();
    let (tx, rx) = std::sync::mpsc::channel();
    jobs::spawn("stop-export", move || {
        let mut steps = 0;
        let r = dreist_engine::export::render_export(&proj.raw, &samples, 44100, &opts, &mut |_| {
            steps += 1;
            std::thread::sleep(Duration::from_millis(2));
            true
        });
        let _ = tx.send((r.err(), steps));
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(jobs::stop_all(Duration::from_secs(10)));
    let (err, _) = rx.recv().unwrap();
    assert_eq!(err.as_deref(), Some("aborted"));
}
