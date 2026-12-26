use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

const STOPPED_BY_PERSON: i32 = 130;

static ASKED: AtomicBool = AtomicBool::new(false);
static UNFINISHED: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug)]
pub(crate) struct Unfinished(());

impl Unfinished {
    pub(crate) fn begin() -> Self {
        UNFINISHED.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        UNFINISHED.fetch_sub(1, Ordering::SeqCst);
    }
}

#[allow(missing_docs)]
#[must_use]
pub fn asked() -> bool {
    ASKED.load(Ordering::SeqCst)
}

#[allow(missing_docs)]
pub fn forget() {
    ASKED.store(false, Ordering::SeqCst);
}

#[allow(missing_docs)]
#[must_use]
pub fn exit_code() -> u8 {
    u8::try_from(STOPPED_BY_PERSON).unwrap_or(1)
}

fn stop(console_is_closing: bool) {
    let asked_before = ASKED.swap(true, Ordering::SeqCst);
    if UNFINISHED.load(Ordering::SeqCst) == 0 || (asked_before && !console_is_closing) {
        std::process::exit(STOPPED_BY_PERSON);
    }
    while console_is_closing && UNFINISHED.load(Ordering::SeqCst) > 0 {
        thread::sleep(Duration::from_millis(20));
    }
}

#[allow(missing_docs)]
pub fn listen() {
    #[cfg(windows)]
    pellicula_winbox::when_the_console_stops_us(stop);
    #[cfg(unix)]
    if let Ok(mut signals) = signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGTERM,
    ]) {
        thread::spawn(move || signals.forever().for_each(|_| stop(false)));
    }
}
