//! NAPI binding for the `vis staged` run lock (`vis_core::run_lock`).
//!
//! Node has no `flock`, so `vis staged` takes the lock through the addon. The lock lives as long as the returned
//! handle holds the file: `release()` drops it, and so does the end of the process (or a garbage collection of the
//! handle), whichever comes first.

use std::fs::File;
use std::path::Path;
use std::sync::Mutex;

use napi_derive::napi;
use vis_core::run_lock::{try_acquire, Attempt};

/// The answer of one try for the lock, and the lock itself when `status` is `"acquired"`.
#[napi]
pub struct RunLock {
    status: &'static str,
    detail: String,
    file: Mutex<Option<File>>,
}

#[napi]
impl RunLock {
    /// `"acquired"`, `"busy"` (another run holds it) or `"unsupported"` (this file system or directory cannot lock).
    #[napi(getter)]
    pub fn status(&self) -> String {
        self.status.to_owned()
    }

    /// For `"unsupported"`, why. Empty otherwise.
    #[napi(getter)]
    pub fn detail(&self) -> String {
        self.detail.clone()
    }

    /// Lets go of the lock. Safe to call twice.
    #[napi]
    pub fn release(&self) {
        if let Ok(mut file) = self.file.lock() {
            file.take();
        }
    }
}

/// One try, without waiting: the caller decides how long to wait, so the event loop stays free meanwhile.
#[napi(catch_unwind)]
pub fn try_acquire_run_lock(path: String) -> RunLock {
    match try_acquire(Path::new(&path)) {
        Attempt::Acquired(file) => RunLock { status: "acquired", detail: String::new(), file: Mutex::new(Some(file)) },
        Attempt::Busy => RunLock { status: "busy", detail: String::new(), file: Mutex::new(None) },
        Attempt::Unsupported(detail) => RunLock { status: "unsupported", detail, file: Mutex::new(None) },
    }
}
