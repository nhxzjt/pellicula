//! Keys and passphrases.
//!
//! Encryption is the age format. Secrets are read from key files, a
//! passphrase file or the terminal, never from the command line or the
//! environment, where other processes could see them.

// Classic X25519 keys stay supported, for keys and videos made before hybrid
// ones became the default (and by `keygen --classic`), so age's notices that
// they are not quantum-safe are not wanted here: the README says it.
#![allow(deprecated)]

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use age::secrecy::ExposeSecret;
pub use age::secrecy::SecretString;
pub use age::{Encryptor, Identity};
use anyhow::{Context, Result, bail, ensure};

/// Upper bound on the scrypt cost accepted when decrypting. The cost is read
/// from the video, so without a bound a crafted video could keep the CPU
/// busy for hours. 2^22 is four times what age writes today.
const MAX_SCRYPT_LOG_N: u8 = 22;

/// Largest key file read; real ones are a few hundred bytes.
const MAX_KEY_FILE: usize = 1 << 20;

/// How a key file locked with a passphrase starts (an age file).
const LOCKED: &[u8] = b"age-encryption.org/v1\n";

/// An encryptor that a passphrase opens.
#[must_use]
pub fn passphrase_encryptor(passphrase: SecretString) -> age::Encryptor {
    age::Encryptor::with_user_passphrase(passphrase)
}

/// A public key: what a video is locked to.
///
/// New keys are hybrid (ML-KEM-768 with X25519, `age1pq1...`, about 1 950
/// characters): a video stays closed even if a quantum computer later breaks
/// X25519, and stays closed if ML-KEM turns out to be weak. Classic X25519
/// keys (`age1...`, 62 characters) made by version 0.6 and by `keygen
/// --classic` still work. age refuses to lock one file to both kinds, so a
/// quantum computer cannot be used to drop the protection.
#[derive(Clone, Debug)]
pub enum Recipient {
    /// ML-KEM-768 with X25519.
    Hybrid(age::pq::Recipient),
    /// X25519 alone.
    Classic(age::x25519::Recipient),
}

impl std::str::FromStr for Recipient {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        // Bech32 may be written all in capitals (a QR code does); the age parsers want lowercase.
        let lowered;
        let text = if text.bytes().any(|b| b.is_ascii_lowercase()) {
            text
        } else {
            lowered = text.to_ascii_lowercase();
            &lowered
        };
        if text.starts_with("age1pq1") {
            text.parse().map(Self::Hybrid).map_err(|e: &str| e.to_owned())
        } else {
            text.parse().map(Self::Classic).map_err(|e: &str| e.to_owned())
        }
    }
}

impl std::fmt::Display for Recipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Hybrid(r) => r.fmt(f),
            Self::Classic(r) => r.fmt(f),
        }
    }
}

impl age::Recipient for Recipient {
    fn wrap_file_key(
        &self,
        file_key: &age_core::format::FileKey,
    ) -> Result<(Vec<age_core::format::Stanza>, std::collections::HashSet<String>), age::EncryptError>
    {
        match self {
            Self::Hybrid(r) => r.wrap_file_key(file_key),
            Self::Classic(r) => r.wrap_file_key(file_key),
        }
    }
}

/// An encryptor that any of `keys` opens.
///
/// # Errors
///
/// When `keys` is empty, or mixes hybrid and classic keys.
pub fn recipients_encryptor(keys: &[Recipient]) -> Result<age::Encryptor> {
    let hybrid = keys.iter().filter(|k| matches!(k, Recipient::Hybrid(_))).count();
    ensure!(
        hybrid == 0 || hybrid == keys.len(),
        "one video cannot be locked to both a hybrid (age1pq1...) and a classic (age1...) key: \
         age forbids it so that the classic key cannot be used to skip the quantum protection"
    );
    let recipients = keys.iter().map(|r| -> &dyn age::Recipient { r });
    age::Encryptor::with_recipients(recipients).context("no public keys given")
}

/// Public keys from a file, one per line, such as the `.pub` file written by
/// [`generate`]. Blank lines and lines starting with `#` are ignored.
///
/// # Errors
///
/// When the file cannot be read, holds something else or holds no key.
pub fn read_recipients(path: &Path) -> Result<Vec<Recipient>> {
    let text =
        fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let mut keys = Vec::new();
    for line in lines {
        let key = line.parse().map_err(|e: String| {
            anyhow::anyhow!("{} holds something that is not a public key: {e}", path.display())
        })?;
        keys.push(key);
    }
    ensure!(!keys.is_empty(), "{} contains no public keys", path.display());
    Ok(keys)
}

/// What opens a video made with `passphrase`, however 0.6.0 may have read
/// it when the video was made: see `passphrase_variants`. The work the
/// video may ask for is capped, so a crafted video cannot keep the CPU busy
/// for hours.
#[must_use]
pub fn passphrase_identities(passphrase: SecretString) -> Vec<Box<dyn age::Identity>> {
    passphrases_identities(vec![passphrase])
}

/// The ways version 0.6.0 may have locked a video with what a person types:
/// a passphrase file that began with a byte order mark or ended in a lone
/// carriage return put those characters into the passphrase, which nobody
/// can type again. Most likely first.
fn passphrase_variants(passphrase: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for (mark, carriage) in [("", ""), ("\u{feff}", ""), ("", "\r"), ("\u{feff}", "\r")] {
        let variant = format!("{mark}{passphrase}{carriage}");
        if !all.contains(&variant) {
            all.push(variant);
        }
    }
    all
}

/// What opens a video made with any of `passphrases`, tried in order.
fn passphrases_identities(passphrases: Vec<SecretString>) -> Vec<Box<dyn age::Identity>> {
    let mut tried: Vec<String> = Vec::new();
    let mut each = Vec::new();
    for passphrase in passphrases {
        for variant in passphrase_variants(passphrase.expose_secret()) {
            if tried.contains(&variant) {
                continue;
            }
            let mut identity = age::scrypt::Identity::new(SecretString::from(variant.clone()));
            identity.set_max_work_factor(MAX_SCRYPT_LOG_N);
            each.push(identity);
            tried.push(variant);
        }
    }
    vec![Box::new(AnyPassphrase(each))]
}

/// Several passphrases as one identity. age treats a wrong passphrase as a
/// hard error because a file locked with one has no other recipient, so
/// trying them one identity at a time would stop at the first.
struct AnyPassphrase(Vec<age::scrypt::Identity>);

impl Identity for AnyPassphrase {
    fn unwrap_stanza(
        &self,
        stanza: &age_core::format::Stanza,
    ) -> Option<Result<age_core::format::FileKey, age::DecryptError>> {
        let mut failed = None;
        for identity in &self.0 {
            match identity.unwrap_stanza(stanza) {
                None => return None,
                Some(Err(age::DecryptError::DecryptionFailed)) => {
                    failed = Some(Err(age::DecryptError::DecryptionFailed));
                }
                other => return other,
            }
        }
        failed
    }
}

#[allow(missing_docs)]
#[must_use]
pub fn is_locked(path: &Path) -> bool {
    let mut start = [0u8; LOCKED.len()];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut start)).is_ok() && start == *LOCKED
}

/// The keys in key files made by [`generate`]. A key file locked with a
/// passphrase is refused; use [`read_identities_asking`] for those.
///
/// # Errors
///
/// When a file cannot be read or holds no key.
pub fn read_identities(paths: &[PathBuf]) -> Result<Vec<Box<dyn age::Identity>>> {
    read_identities_asking(paths, &mut |path| {
        bail!("{} is locked with a passphrase", path.display())
    })
}

/// The keys in key files made by [`generate`], asking `ask` for the
/// passphrase of every file that is locked with one.
///
/// # Errors
///
/// When a file cannot be read, holds no key, or the passphrase is wrong.
pub fn read_identities_asking(
    paths: &[PathBuf],
    ask: &mut dyn FnMut(&Path) -> Result<SecretString>,
) -> Result<Vec<Box<dyn age::Identity>>> {
    let mut all: Vec<Box<dyn age::Identity>> = Vec::new();
    for path in paths {
        let bytes =
            fs::read(path).with_context(|| format!("cannot read key file {}", path.display()))?;
        ensure!(bytes.len() <= MAX_KEY_FILE, "{} is too large for a key file", path.display());
        let text = if bytes.starts_with(LOCKED) {
            let mut identity = age::scrypt::Identity::new(ask(path)?);
            identity.set_max_work_factor(MAX_SCRYPT_LOG_N);
            age::decrypt(&identity, &bytes)
                .map_err(|_| anyhow::anyhow!("wrong passphrase for {}", path.display()))?
        } else {
            bytes
        };
        let keys =
            keys_in(&text).with_context(|| format!("invalid key file {}", path.display()))?;
        ensure!(!keys.is_empty(), "{} contains no keys", path.display());
        all.extend(keys);
    }
    Ok(all)
}

pub(crate) fn keys_in(text: &[u8]) -> io::Result<Vec<Box<dyn age::Identity>>> {
    let file = age::IdentityFile::from_buffer(io::BufReader::new(text))?;
    let keys = file.into_identities().map_err(io::Error::other)?;
    Ok(keys.into_iter().map(|key| -> Box<dyn age::Identity> { key }).collect())
}

/// The first line of a file, as a passphrase: without a byte order mark and
/// without a trailing carriage return, which editors on Windows add and a
/// person cannot see or type. Version 0.6.0 kept them; [`passphrase_identities`]
/// still opens videos locked that way.
///
/// # Errors
///
/// When the file cannot be read or its first line is empty.
pub fn read_passphrase(path: &Path) -> Result<SecretString> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("cannot read passphrase file {}", path.display()))?;
    let raw = text.lines().next().unwrap_or_default();
    let clean = raw.strip_prefix('\u{feff}').unwrap_or(raw).trim_end_matches('\r');
    ensure!(!clean.is_empty(), "the first line of {} is empty", path.display());
    Ok(SecretString::from(clean.to_owned()))
}

/// Which kind of key [`generate`] makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// ML-KEM-768 with X25519: closed against a later quantum computer.
    Hybrid,
    /// X25519 alone: a 62-character public key, for tools that cannot take a long one.
    Classic,
}

/// The public key as a QR code, an SVG picture. Capitals let the code use the
/// compact alphanumeric mode: the 1,950 characters of a hybrid key then fit in
/// version 30 (137 modules a side) at error correction M.
///
/// # Errors
///
/// When the text is too long for any QR code.
pub fn qr_svg(public: &str) -> Result<String> {
    use qrcode::{EcLevel, QrCode, render::svg};
    let code = QrCode::with_error_correction_level(public.trim().to_ascii_uppercase(), EcLevel::M)
        .map_err(|error| anyhow::anyhow!("the public key does not fit in a QR code: {error}"))?;
    Ok(code
        .render::<svg::Color<'_>>()
        .min_dimensions(640, 640)
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

#[allow(missing_docs, clippy::missing_errors_doc)]
pub fn qr_cells(public: &str) -> Result<(usize, Vec<bool>)> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(public.trim().to_ascii_uppercase(), EcLevel::M)
        .map_err(|error| anyhow::anyhow!("the public key does not fit in a QR code: {error}"))?;
    Ok((code.width(), code.to_colors().into_iter().map(|c| c == Color::Dark).collect()))
}

/// Create a new key file, and next to it a `.pub` file holding the public
/// key. Returns the public key. With a `passphrase` the key file is locked
/// with it (an age file that the `age` tool opens too).
///
/// Both files appear together or not at all: they are written under
/// temporary names, readable by the user alone, and linked into place only
/// when both are complete.
///
/// # Errors
///
/// When either file exists or cannot be written. A key file is never
/// overwritten.
pub fn generate(path: &Path, passphrase: Option<SecretString>, kind: KeyKind) -> Result<String> {
    let (public, secret_key) = match kind {
        KeyKind::Hybrid => {
            let identity = age::pq::Identity::generate();
            (identity.to_public().to_string(), identity.to_string())
        }
        KeyKind::Classic => {
            let identity = age::x25519::Identity::generate();
            (identity.to_public().to_string(), identity.to_string())
        }
    };
    let mut public_name = path.file_name().context("key file has no name")?.to_os_string();
    public_name.push(".pub");
    let public_path = path.with_file_name(public_name);
    ensure!(!path.exists(), "{} already exists; a key file is never overwritten", path.display());
    ensure!(!public_path.exists(), "{} already exists", public_path.display());

    let mut text = format!("# pellicula key, in age format\n# public key: {public}\n").into_bytes();
    text.extend(secret_key.expose_secret().as_bytes());
    text.push(b'\n');
    let secret = match passphrase {
        Some(passphrase) => age::encrypt(&age::scrypt::Recipient::new(passphrase), &text)
            .context("cannot lock the key file")?,
        None => text,
    };

    let temp_key = temp_beside(path)?;
    let temp_public = temp_beside(&public_path)?;
    let written = write_private(&temp_key, &secret)
        .and_then(|()| {
            fs::write(&temp_public, format!("{public}\n"))
                .with_context(|| format!("cannot write {}", temp_public.display()))
        })
        .and_then(|()| link_new(&temp_key, path))
        .and_then(|()| {
            link_new(&temp_public, &public_path).inspect_err(|_| {
                let _ = fs::remove_file(path);
            })
        });
    let _ = fs::remove_file(&temp_key);
    let _ = fs::remove_file(&temp_public);
    written?;
    Ok(public)
}

/// A name for a temporary file next to `path`.
fn temp_beside(path: &Path) -> Result<PathBuf> {
    let mut random = [0u8; 6];
    getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let mut suffix = String::new();
    for byte in random {
        let _ = write!(suffix, "{byte:02x}");
    }
    let mut name = path.file_name().context("file has no name")?.to_os_string();
    name.push(format!(".{suffix}.tmp"));
    Ok(path.with_file_name(name))
}

/// Create `path` new, readable by the user alone from the first byte, and
/// write `bytes` to it.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file =
        options.open(path).with_context(|| format!("cannot create {}", path.display()))?;
    #[cfg(windows)]
    user_only(path)?;
    file.write_all(bytes)?;
    file.sync_all().with_context(|| format!("cannot write {}", path.display()))
}

/// Remove every right to `path` but the current user's. Windows gives a new
/// file the rights of its folder, which often include other accounts; where
/// the folder passes none on (a runner's temporary folder, seen with an
/// administrator's token) the file gets the default rights of the token
/// instead, as rights of its own: the system and the administrators group
/// next to the user. Both are taken away by name (S-1-5-18 and S-1-5-32-544),
/// so the user is the only one left.
#[cfg(windows)]
fn user_only(path: &Path) -> Result<()> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let user = std::env::var("USERNAME").context("cannot tell which user this is")?;
    let mut cmd = std::process::Command::new(Path::new(&root).join("System32").join("icacls.exe"));
    cmd.arg(path).arg("/inheritance:r").arg("/grant:r").arg(format!("{user}:(F)"));
    cmd.args(["/remove", "*S-1-5-18", "*S-1-5-32-544"]);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
    crate::sandbox::quiet(&mut cmd);
    let status = cmd.status().context("cannot restrict the key file to your account")?;
    ensure!(status.success(), "cannot restrict {} to your account", path.display());
    Ok(())
}

/// Give `temp` the final name `to`, failing if `to` exists. A hard link does
/// both at once; where the file system has none, fall back to checking and
/// renaming.
fn link_new(temp: &Path, to: &Path) -> Result<()> {
    match fs::hard_link(temp, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            bail!("{} already exists; a key file is never overwritten", to.display())
        }
        Err(_) => {
            ensure!(!to.exists(), "{} already exists", to.display());
            fs::rename(temp, to).with_context(|| format!("cannot create {}", to.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_order_mark_and_carriage_returns_are_not_part_of_the_passphrase() {
        let dir = Dir::new();
        let read = |text: &str| {
            fs::write(dir.0.join("p"), text).unwrap();
            read_passphrase(&dir.0.join("p")).map(|p| p.expose_secret().to_owned())
        };
        assert_eq!(read("hunter2\n").unwrap(), "hunter2");
        assert_eq!(read("hunter2\r\nsecond").unwrap(), "hunter2");
        assert_eq!(read("\u{feff}hunter2\r\n").unwrap(), "hunter2");
        assert_eq!(read("hunter2\r").unwrap(), "hunter2");
        assert!(read("\r\n").is_err());
        assert!(read("\u{feff}\n").is_err());
    }

    #[test]
    fn a_video_locked_with_the_old_reading_still_opens() {
        use std::io::{Read, Write};
        // 0.6.0 locked the line as stored, byte order mark included; the
        // person types what they see.
        let old = SecretString::from("\u{feff}hunter2".to_owned());
        let mut locked = Vec::new();
        let mut out = age::Encryptor::with_user_passphrase(old).wrap_output(&mut locked).unwrap();
        out.write_all(b"data").unwrap();
        out.finish().unwrap();

        let identities = passphrase_identities(SecretString::from("hunter2".to_owned()));
        let decryptor = age::Decryptor::new(&locked[..]).unwrap();
        let mut plain = Vec::new();
        decryptor
            .decrypt(identities.iter().map(|i| &**i))
            .unwrap()
            .read_to_end(&mut plain)
            .unwrap();
        assert_eq!(plain, b"data");
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let place = temp_beside(&std::env::temp_dir().join("pellicula-keys")).unwrap();
            fs::create_dir(&place).unwrap();
            Self(place)
        }
        fn names(&self) -> Vec<String> {
            let mut all: Vec<_> = fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            all.sort();
            all
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keygen_leaves_the_pair_and_nothing_else() {
        let dir = Dir::new();
        let public = generate(&dir.0.join("k"), None, KeyKind::Hybrid).unwrap();
        assert_eq!(dir.names(), ["k", "k.pub"]);
        assert_eq!(read_recipients(&dir.0.join("k.pub")).unwrap()[0].to_string(), public);
        assert_eq!(read_identities(&[dir.0.join("k")]).unwrap().len(), 1);
    }

    #[test]
    fn keygen_with_either_file_present_creates_neither_and_changes_nothing() {
        let dir = Dir::new();
        fs::write(dir.0.join("k.pub"), "mine").unwrap();
        assert!(generate(&dir.0.join("k"), None, KeyKind::Hybrid).is_err());
        assert_eq!(dir.names(), ["k.pub"]);
        assert_eq!(fs::read_to_string(dir.0.join("k.pub")).unwrap(), "mine");
        // The second step failing after the first succeeded must not leave
        // a lone key file: link the key, then fail on the public file.
        let temp = dir.0.join("t");
        fs::write(&temp, "x").unwrap();
        assert!(link_new(&temp, &dir.0.join("k.pub")).is_err());
        assert_eq!(fs::read_to_string(dir.0.join("k.pub")).unwrap(), "mine");
    }

    #[test]
    fn a_locked_key_file_opens_only_with_its_passphrase() {
        let dir = Dir::new();
        let path = dir.0.join("k");
        generate(&path, Some(SecretString::from("open sesame".to_owned())), KeyKind::Hybrid)
            .unwrap();
        assert!(fs::read(&path).unwrap().starts_with(LOCKED));
        assert!(read_identities(std::slice::from_ref(&path)).is_err());
        let wrong = read_identities_asking(std::slice::from_ref(&path), &mut |_| {
            Ok(SecretString::from("nope".to_owned()))
        });
        assert!(wrong.is_err());
        let right = read_identities_asking(&[path], &mut |_| {
            Ok(SecretString::from("open sesame".to_owned()))
        });
        assert_eq!(right.unwrap().len(), 1);
    }

    /// Lock `data` to the public key file of `key`, open it with the key file.
    fn round_trip(dir: &Dir, key: &Path, data: &[u8]) -> Vec<u8> {
        use std::io::{Read, Write};
        let mut public = key.as_os_str().to_owned();
        public.push(".pub");
        let recipients = read_recipients(Path::new(&public)).unwrap();
        let mut locked = Vec::new();
        let mut out = recipients_encryptor(&recipients).unwrap().wrap_output(&mut locked).unwrap();
        out.write_all(data).unwrap();
        out.finish().unwrap();
        let identities = read_identities(&[key.to_path_buf()]).unwrap();
        let mut plain = Vec::new();
        age::Decryptor::new(&locked[..])
            .unwrap()
            .decrypt(identities.iter().map(|i| &**i))
            .unwrap()
            .read_to_end(&mut plain)
            .unwrap();
        let _ = dir;
        plain
    }

    #[test]
    fn a_new_key_is_hybrid_and_opens_what_is_locked_to_it() {
        let dir = Dir::new();
        let public = generate(&dir.0.join("k"), None, KeyKind::Hybrid).unwrap();
        assert!(public.starts_with("age1pq1"), "{}", &public[..12]);
        assert!((1900..2000).contains(&public.len()), "{}", public.len());
        assert!(matches!(public.parse::<Recipient>().unwrap(), Recipient::Hybrid(_)));
        assert_eq!(round_trip(&dir, &dir.0.join("k"), b"hello"), b"hello");
    }

    #[test]
    fn a_classic_key_still_works() {
        let dir = Dir::new();
        let public = generate(&dir.0.join("k"), None, KeyKind::Classic).unwrap();
        assert!(public.starts_with("age1") && !public.starts_with("age1pq1") && public.len() == 62);
        assert!(matches!(public.parse::<Recipient>().unwrap(), Recipient::Classic(_)));
        assert_eq!(round_trip(&dir, &dir.0.join("k"), b"hello"), b"hello");
    }

    #[test]
    fn one_video_is_never_locked_to_a_hybrid_and_a_classic_key_together() {
        let dir = Dir::new();
        let a = generate(&dir.0.join("a"), None, KeyKind::Hybrid).unwrap();
        let b = generate(&dir.0.join("b"), None, KeyKind::Classic).unwrap();
        let both = [a.parse().unwrap(), b.parse().unwrap()];
        assert!(recipients_encryptor(&both).is_err());
        assert!(recipients_encryptor(&both[..1]).is_ok());
        assert!(recipients_encryptor(&both[1..]).is_ok());
    }

    #[test]
    fn a_public_key_in_capitals_or_with_spaces_around_it_is_read() {
        let dir = Dir::new();
        let public = generate(&dir.0.join("k"), None, KeyKind::Hybrid).unwrap();
        let shouted = format!("  {}\n", public.to_uppercase());
        assert!(shouted.parse::<Recipient>().is_ok());
    }

    #[test]
    fn the_qr_code_of_a_hybrid_key_is_read_back_as_the_same_key() {
        use qrcode::{EcLevel, QrCode};
        let dir = Dir::new();
        let public = generate(&dir.0.join("k"), None, KeyKind::Hybrid).unwrap();
        let svg = qr_svg(&public).unwrap();
        assert!(svg.starts_with("<?xml") && svg.contains("<svg") && svg.contains("#000000"));
        // Draw the same code as pixels (4 per module, 4 modules of quiet zone) and read it.
        let code =
            QrCode::with_error_correction_level(public.to_ascii_uppercase(), EcLevel::M).unwrap();
        let (modules, scale, quiet) = (code.width(), 4, 4);
        let side = (modules + 2 * quiet) * scale;
        let colors = code.to_colors();
        let pixel = |x: usize, y: usize| {
            let (mx, my) = (x / scale, y / scale);
            let dark = mx >= quiet
                && my >= quiet
                && mx < quiet + modules
                && my < quiet + modules
                && colors[(my - quiet) * modules + (mx - quiet)] == qrcode::Color::Dark;
            if dark { 0 } else { 255 }
        };
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(side, side, pixel);
        let grids = image.detect_grids();
        assert_eq!(grids.len(), 1);
        let (_, text) = grids[0].decode().unwrap();
        assert_eq!(text, public.to_ascii_uppercase());
        assert_eq!(text.parse::<Recipient>().unwrap().to_string(), public);
        assert_eq!(modules, 137, "a hybrid public key is a version 30 code");
    }

    #[cfg(unix)]
    #[test]
    fn the_key_file_is_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new();
        generate(&dir.0.join("k"), None, KeyKind::Hybrid).unwrap();
        let mode = fs::metadata(dir.0.join("k")).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    #[cfg(windows)]
    #[test]
    fn the_key_file_is_for_its_owner_alone() {
        let dir = Dir::new();
        let path = dir.0.join("k");
        generate(&path, None, KeyKind::Hybrid).unwrap();
        let root = std::env::var_os("SystemRoot").unwrap();
        let shown = std::process::Command::new(Path::new(&root).join("System32/icacls.exe"))
            .arg(&path)
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
        let user = std::env::var("USERNAME").unwrap();
        let entries: Vec<_> = shown.lines().filter(|l| l.contains(":(")).collect();
        assert_eq!(entries.len(), 1, "{shown}");
        assert!(entries[0].contains(&user), "{shown}");
    }
}
