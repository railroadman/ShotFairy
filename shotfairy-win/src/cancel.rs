//! Cancellation with optional deadline — stands in for .NET `CancellationToken` + `CancelAfter`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{WinError, WinResult};

#[derive(Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
    deadline: Option<Instant>,
    parent: Option<Arc<CancelToken>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Child token that also cancels itself after `timeout`.
    pub fn with_timeout(&self, timeout: Duration) -> Self {
        Self { flag: Arc::new(AtomicBool::new(false)), deadline: Some(Instant::now() + timeout), parent: Some(Arc::new(self.clone())) }
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
            || self.deadline.is_some_and(|deadline| Instant::now() >= deadline)
            || self.parent.as_ref().is_some_and(|parent| parent.is_cancelled())
    }

    /// True when the parent chain (not this token's own deadline) was cancelled.
    pub fn parent_cancelled(&self) -> bool {
        self.parent.as_ref().is_some_and(|parent| parent.is_cancelled())
    }

    pub fn check(&self) -> WinResult<()> {
        if self.is_cancelled() {
            Err(WinError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// `Task.Delay(duration, token)`.
    pub fn sleep(&self, duration: Duration) -> WinResult<()> {
        let end = Instant::now() + duration;
        loop {
            self.check()?;
            let now = Instant::now();
            if now >= end {
                return Ok(());
            }
            std::thread::sleep((end - now).min(Duration::from_millis(10)));
        }
    }
}
