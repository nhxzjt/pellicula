#![allow(missing_docs)]

use std::error::Error;
use std::io;

use pellicula_archive::ArchiveError;
use pellicula_codec::{DecodeError, FrameLost};

use crate::meter::is_cancelled;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Stopped,
    WrongKey,
    KeyIsLocked,
    NotOurs,
    Damaged,
    CutShort,
    NoRoom,
    NotAllowed,
    Other,
}

const WRONG_KEY_FILE: &str = "wrong passphrase for ";
const LOCKED_KEY_FILE: &str = " is locked with a passphrase";
const NOTHING_READABLE: [&str; 2] =
    ["no frame of format 2 could be read", "holds a frame of format 2 that can be read"];
const FULL_DISK: &str = "the disk is full";

#[must_use]
pub fn reason(error: &anyhow::Error) -> Reason {
    if is_cancelled(error) {
        return Reason::Stopped;
    }
    error.chain().find_map(of_cause).unwrap_or(Reason::Other)
}

fn of_cause(cause: &(dyn Error + 'static)) -> Option<Reason> {
    if let Some(error) = cause.downcast_ref::<io::Error>() {
        let inside = error.get_ref().map(|e| -> &(dyn Error + 'static) { e });
        return std::iter::successors(inside, |&e| e.source())
            .find_map(of_cause)
            .or_else(|| of_kind(error.kind()));
    }
    if let Some(error) = cause.downcast_ref::<age::DecryptError>() {
        return match error {
            age::DecryptError::Io(e) => of_cause(e),
            age::DecryptError::InvalidHeader | age::DecryptError::InvalidMac => {
                Some(Reason::Damaged)
            }
            _ => Some(Reason::WrongKey),
        };
    }
    if cause.is::<FrameLost>() {
        return Some(Reason::Damaged);
    }
    match cause.downcast_ref::<DecodeError>() {
        Some(DecodeError::NoStream) => return Some(Reason::NotOurs),
        Some(DecodeError::GroupLost { .. } | DecodeError::Inconsistent) => {
            return Some(Reason::Damaged);
        }
        Some(DecodeError::Truncated) => return Some(Reason::CutShort),
        _ => {}
    }
    match cause.downcast_ref::<ArchiveError>() {
        Some(ArchiveError::TooLarge { .. }) => return Some(Reason::NoRoom),
        Some(ArchiveError::Malformed(_)) => return Some(Reason::Damaged),
        _ => {}
    }
    of_words(&cause.to_string())
}

fn of_kind(kind: io::ErrorKind) -> Option<Reason> {
    match kind {
        io::ErrorKind::StorageFull => Some(Reason::NoRoom),
        io::ErrorKind::PermissionDenied => Some(Reason::NotAllowed),
        _ => None,
    }
}

fn of_words(said: &str) -> Option<Reason> {
    if said.starts_with(WRONG_KEY_FILE) {
        Some(Reason::WrongKey)
    } else if said.ends_with(LOCKED_KEY_FILE) {
        Some(Reason::KeyIsLocked)
    } else if NOTHING_READABLE.iter().any(|words| said.contains(words)) {
        Some(Reason::NotOurs)
    } else if said.starts_with(FULL_DISK) {
        Some(Reason::NoRoom)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use anyhow::{Error, anyhow};

    use super::*;
    use crate::keys;

    fn wrapped(cause: impl std::error::Error + Send + Sync + 'static) -> Error {
        Error::new(io::Error::other(cause)).context("reading").context("decoding")
    }

    #[test]
    fn a_cause_is_found_however_deeply_it_is_wrapped() {
        assert_eq!(reason(&wrapped(crate::Cancelled)), Reason::Stopped);
        assert_eq!(reason(&wrapped(FrameLost(3))), Reason::Damaged);
        assert_eq!(reason(&wrapped(DecodeError::NoStream)), Reason::NotOurs);
        assert_eq!(reason(&wrapped(DecodeError::Truncated)), Reason::CutShort);
        assert_eq!(reason(&wrapped(age::DecryptError::NoMatchingKeys)), Reason::WrongKey);
        let full = ArchiveError::TooLarge { declared: 9, limit: 1 };
        assert_eq!(reason(&Error::new(full).context("x")), Reason::NoRoom);
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(reason(&Error::new(denied).context("x")), Reason::NotAllowed);
        assert_eq!(reason(&anyhow!("the disk is full: no")), Reason::NoRoom);
        assert_eq!(reason(&anyhow!("something else")), Reason::Other);
    }

    #[test]
    fn a_locked_key_file_and_a_wrong_password_for_it_are_told_apart() {
        let dir = std::env::temp_dir().join(format!("pellicula-reason-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.key");
        let word = |text: &str| keys::SecretString::from(text.to_owned());
        keys::generate(&path, Some(word("right")), keys::KeyKind::Classic).unwrap();
        assert!(keys::is_locked(&path));
        let paths = std::slice::from_ref(&path);
        let refused = keys::read_identities(paths).err().unwrap();
        assert_eq!(reason(&refused), Reason::KeyIsLocked);
        let wrong = keys::read_identities_asking(paths, &mut |_| Ok(word("wrong"))).err().unwrap();
        assert_eq!(reason(&wrong), Reason::WrongKey);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
