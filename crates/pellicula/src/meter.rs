//! Progress of a running job, and a way to stop it.

use std::error::Error;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::film::{Cells, Film, Window};

/// Shared between a job and whoever shows its progress. The job advances it;
/// anyone may cancel it, and the job stops at its next frame.
#[derive(Debug, Default)]
pub struct Meter {
    done: AtomicU64,
    /// Zero while the total is unknown.
    total: AtomicU64,
    cancelled: AtomicBool,
    window: Option<Window>,
}

impl Meter {
    /// A meter at zero with no known total.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(missing_docs)]
    #[must_use]
    pub fn with_window() -> Self {
        Self { window: Some(Window::open()), ..Self::default() }
    }

    #[allow(missing_docs)]
    #[must_use]
    pub fn cells(&self) -> Option<Arc<Cells>> {
        self.window.as_ref().and_then(Window::newest)
    }

    #[allow(missing_docs)]
    #[must_use]
    pub fn film(&self) -> Film {
        self.window.as_ref().map(Window::film).unwrap_or_default()
    }

    pub(crate) fn window(&self) -> Option<&Window> {
        self.window.as_ref()
    }

    pub(crate) fn expect_all_frames(&self) {
        if let Some(frames) = self.window().and_then(Window::frames) {
            self.set_total(self.done().saturating_add(frames));
        }
    }

    pub(crate) fn expect_nothing(&self) {
        if self.window.is_some() {
            self.set_total(0);
        }
    }

    /// Ask the job to stop. It cleans up and fails with [`Cancelled`].
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Whether [`Meter::cancel`] was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || crate::stop::asked()
    }

    /// Work done so far, in the job's own unit (bytes or video frames).
    #[must_use]
    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    pub(crate) fn frames_read(&self) -> u64 {
        let all = self.window().and_then(Window::frames).unwrap_or(u64::MAX);
        self.done().min(all)
    }

    /// Thousandths of the job done, or `None` while the total is unknown.
    /// Never more than 1000, even if the total was an estimate.
    #[must_use]
    pub fn per_mille(&self) -> Option<u16> {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return None;
        }
        let share = u128::from(self.done()) * 1000 / u128::from(total);
        Some(u16::try_from(share.min(1000)).unwrap_or(1000))
    }

    /// Set the amount of work the job will do in all.
    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
    }

    /// Count `amount` more work done.
    pub fn add(&self, amount: u64) {
        self.done.fetch_add(amount, Ordering::Relaxed);
    }

    /// Fail with [`Cancelled`] if the job should stop.
    pub(crate) fn check(&self) -> io::Result<()> {
        if self.is_cancelled() { Err(io::Error::other(Cancelled)) } else { Ok(()) }
    }
}

/// The error of a job stopped through [`Meter::cancel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cancelled")
    }
}

impl Error for Cancelled {}

/// Whether `error` comes from a cancelled job, however deeply it is wrapped.
#[must_use]
pub fn is_cancelled(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<Cancelled>()
            || cause
                .downcast_ref::<io::Error>()
                .and_then(io::Error::get_ref)
                .is_some_and(<dyn Error + Send + Sync>::is::<Cancelled>)
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_unknown_until_a_total_is_set_and_never_passes_the_end() {
        let meter = Meter::new();
        meter.add(5);
        assert_eq!(meter.per_mille(), None);
        meter.set_total(20);
        assert_eq!(meter.per_mille(), Some(250));
        meter.add(100);
        assert_eq!(meter.per_mille(), Some(1000));
        assert_eq!(meter.done(), 105);
    }

    #[test]
    fn a_cancelled_meter_fails_its_checks_with_a_recognisable_error() {
        let meter = Meter::new();
        assert!(meter.check().is_ok());
        meter.cancel();
        let error = meter.check().unwrap_err();
        let wrapped = anyhow::Error::new(error).context("reading").context("decoding");
        assert!(is_cancelled(&wrapped));
        assert!(is_cancelled(&anyhow::Error::new(Cancelled)));
        assert!(!is_cancelled(&anyhow::anyhow!("cancelled")));
        assert_eq!(Cancelled.to_string(), "cancelled");
    }
}
