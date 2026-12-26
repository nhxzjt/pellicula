//! Running a program in a Windows AppContainer.
//!
//! An AppContainer is a process identity that owns nothing and is a member of
//! no group: it can open only the files whose access list names it (and the
//! system folders that name every AppContainer), and, given no capability, it
//! can neither reach the network nor open sockets. Here the program gets
//! exactly the files named in `Spec` and the folder it is installed in; it
//! may not start another program; and it is killed when the calling process
//! ends.
//!
//! Access lists are changed with the system's `icacls`, so that the only
//! `unsafe` code is the process launch itself, in one module.

#[cfg(windows)]
mod container;
#[cfg(windows)]
mod spec;
#[cfg(windows)]
mod sys;

#[cfg(windows)]
pub use container::{Access, Session};
#[cfg(windows)]
pub use spec::{Spec, run};
#[cfg(windows)]
pub use sys::{keep_streams_from_children, when_the_console_stops_us};

/// Whether this system can run a program in an AppContainer.
#[cfg(not(windows))]
#[must_use]
pub fn available() -> bool {
    false
}

/// Whether this system can run a program in an AppContainer.
#[cfg(windows)]
#[must_use]
pub fn available() -> bool {
    container::Container::create().is_ok()
}
