//! Store files in a video that survives lossy re-encoding, and get them back.
//!
//! This is the engine behind the `pellicula` command and the desktop app.
//! [`ops`] holds the jobs, [`keys`] what they encrypt and decrypt with, and
//! a [`Meter`] follows a running job and can stop it.
//!
//! A program using this crate must call [`sandbox::helper`] first thing in
//! `main`, because confining FFmpeg starts the same program again.

pub mod calibrate;
mod cards;
pub mod doctor;
mod f2;
mod fetch;
mod ffmpeg;
pub mod film;
pub mod forecast;
#[cfg(windows)]
mod keeper;
pub mod keys;
#[cfg(windows)]
mod launcher;
pub mod locale;
pub mod meter;
pub mod ops;
mod padding;
mod pipe;
pub mod places;
mod probe;
pub mod reason;
pub mod sandbox;
mod source;
#[allow(missing_docs)]
pub mod stop;
mod vols;

/// Reads `data` as the padded stream a video holds, to its end or its first
/// error. Only for the fuzz targets: it must neither panic nor use memory out
/// of proportion to `data`.
#[doc(hidden)]
pub fn fuzz_unpadded(data: &[u8]) {
    let mut sink = std::io::sink();
    let _ = std::io::copy(&mut padding::Unpadded::new(data), &mut sink);
}

pub use meter::{Cancelled, Meter, is_cancelled};
