use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use pellicula::ops::first_volume_there;
pub(crate) fn find_tool(
    name: &str,
    beside: Option<&Path>,
    path: Option<&OsStr>,
) -> Option<PathBuf> {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
    let listed = path.map(|p| env::split_paths(p).collect::<Vec<_>>()).unwrap_or_default();
    beside
        .map(Path::to_owned)
        .into_iter()
        .chain(listed.into_iter().filter(|dir| dir.is_absolute()))
        .map(|dir| dir.join(&file))
        .find(|path| path.is_file())
}
pub(crate) fn video_for(input: &Path) -> PathBuf {
    let stem = if input.is_dir() { input.file_name() } else { input.file_stem() };
    let stem = stem.map_or_else(|| "video".into(), |s| s.to_string_lossy().into_owned());
    free_name(&input.with_file_name(format!("{stem}.mp4")))
}
pub(crate) fn folder_for(video: &Path) -> PathBuf {
    let stem = video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let base = match stem.rsplit_once('.') {
        Some((base, number)) if number.len() == 3 && number.bytes().all(|b| b.is_ascii_digit()) => {
            base
        }
        _ => stem.as_str(),
    };
    free_name(&video.with_file_name(if base.is_empty() { "files" } else { base }))
}
pub(crate) fn free_name(path: &Path) -> PathBuf {
    let is_free = |path: &Path| !path.exists() && first_volume_there(path).is_none();
    if is_free(path) {
        return path.to_owned();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..10_000)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|candidate| is_free(candidate))
        .unwrap_or_else(|| path.to_owned())
}
pub(crate) fn in_order(mut videos: Vec<PathBuf>) -> Vec<PathBuf> {
    videos.sort();
    videos.dedup();
    videos
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    Input,
    Videos,
    Output,
    OutputExists,
    Password,
    PasswordsDiffer,
    KeyFile,
    Address,
    KeyName,
    KeyNameUnusable,
    Ticks,
    TwoPlaces,
    Places,
    Shares,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lock {
    Password,
    KeyFile,
}
pub(crate) fn encode_ready(
    input: Option<&Path>,
    output: &str,
    is_split: bool,
    lock: Lock,
    passwords: (&str, &str),
    key: Option<&Path>,
) -> Result<(), Missing> {
    if !input.is_some_and(Path::exists) {
        return Err(Missing::Input);
    }
    new_place(output)?;
    if is_split && first_volume_there(Path::new(output.trim())).is_some() {
        return Err(Missing::OutputExists);
    }
    lock_ready(lock, passwords, key, true)
}
pub(crate) fn decode_ready(
    videos: &[PathBuf],
    output: Option<&str>,
    lock: Lock,
    password: &str,
    key: Option<&Path>,
) -> Result<(), Missing> {
    if videos.is_empty() || !videos.iter().all(|v| v.is_file()) {
        return Err(Missing::Videos);
    }
    if let Some(output) = output {
        new_place(output)?;
    }
    lock_ready(lock, (password, password), key, false)
}
pub(crate) fn download_ready(url: &str, output: &str) -> Result<(), Missing> {
    if !url.trim().starts_with("https://") {
        return Err(Missing::Address);
    }
    new_place(output)
}

pub(crate) fn new_place(output: &str) -> Result<(), Missing> {
    match output.trim() {
        "" => Err(Missing::Output),
        path if Path::new(path).exists() => Err(Missing::OutputExists),
        _ => Ok(()),
    }
}

pub(crate) fn lock_ready(
    lock: Lock,
    (first, again): (&str, &str),
    key: Option<&Path>,
    twice: bool,
) -> Result<(), Missing> {
    match lock {
        Lock::Password if first.is_empty() => Err(Missing::Password),
        Lock::Password if twice && first != again => Err(Missing::PasswordsDiffer),
        Lock::Password => Ok(()),
        Lock::KeyFile if key.is_some_and(Path::is_file) => Ok(()),
        Lock::KeyFile => Err(Missing::KeyFile),
    }
}
pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut unit = 0;
    let mut scaled = u128::from(bytes) * 10;
    while scaled >= 10 * 1024 && unit < UNITS.len() - 1 {
        scaled /= 1024;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{}.{} {}", scaled / 10, scaled % 10, UNITS[unit])
    }
}
pub(crate) fn duration(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}
pub(crate) fn clock(seconds: f64) -> String {
    duration(Duration::try_from_secs_f64(seconds).map_or(0, |time| time.as_secs()))
}

pub(crate) fn key_file(folder: &Path, name: &str) -> Result<PathBuf, Missing> {
    const RESERVED: [&str; 6] = ["con", "prn", "aux", "nul", "com", "lpt"];
    let name = name.trim();
    if name.is_empty() {
        return Err(Missing::KeyName);
    }
    let lower = name.to_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    let is_device =
        RESERVED.contains(&stem.trim_end_matches(|c: char| c.is_ascii_digit())) && stem.len() < 5;
    let is_strange = name.len() > 100
        || name.starts_with('.')
        || name.ends_with('.')
        || name.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c));
    if is_strange || is_device {
        return Err(Missing::KeyNameUnusable);
    }
    let path = folder.join(format!("{name}.key"));
    if path.exists() || folder.join(format!("{name}.key.pub")).exists() {
        return Err(Missing::OutputExists);
    }
    Ok(path)
}

pub(crate) fn keys_folder() -> Option<PathBuf> {
    let from = |name: &str| env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    if cfg!(windows) {
        from("APPDATA").map(|dir| dir.join("Pellicula").join("keys"))
    } else if cfg!(target_os = "macos") {
        from("HOME").map(|dir| dir.join("Library/Application Support/Pellicula/keys"))
    } else {
        from("XDG_DATA_HOME")
            .or_else(|| from("HOME").map(|dir| dir.join(".local/share")))
            .map(|dir| dir.join("pellicula/keys"))
    }
}

pub(crate) fn remaining(elapsed_secs: u64, per_mille: u16) -> Option<u64> {
    (20..1000)
        .contains(&per_mille)
        .then(|| elapsed_secs * u64::from(1000 - per_mille) / u64::from(per_mille))
}
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pellicula-gui-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn helper_programs_shipped_beside_the_app_win_over_the_path() {
        let dir = Scratch::new("tools");
        let (beside, listed) = (dir.0.join("beside"), dir.0.join("listed"));
        fs::create_dir(&beside).unwrap();
        fs::create_dir(&listed).unwrap();
        let path = env::join_paths([dir.0.join("nothing"), listed.clone()]).unwrap();
        let find = |path| find_tool("ffmpeg", Some(&beside), path);
        assert_eq!(find(None), None);
        assert_eq!(find(Some(&path)), None);
        assert_eq!(find_tool("ffmpeg", None, None), None);
        let file = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        fs::write(listed.join(file), b"").unwrap();
        assert_eq!(find(Some(&path)), Some(listed.join(file)));
        fs::write(beside.join(file), b"").unwrap();
        assert_eq!(find(Some(&path)), Some(beside.join(file)));
    }

    #[test]
    fn a_key_gets_a_name_that_every_system_can_store() {
        let dir = Scratch::new("keys");
        let of = |name: &str| key_file(&dir.0, name);
        assert_eq!(of(" photos "), Ok(dir.0.join("photos.key")));
        assert_eq!(of("ảnh gia đình"), Ok(dir.0.join("ảnh gia đình.key")));
        assert_eq!(of("console"), Ok(dir.0.join("console.key")));
        assert_eq!(of("  "), Err(Missing::KeyName));
        for name in ["a/b", "a\\b", "..", ".hidden", "a.", "c:d", "NUL", "com1", "lpt2.x", "a\nb"] {
            assert_eq!(of(name), Err(Missing::KeyNameUnusable), "{name}");
        }
        fs::write(dir.0.join("old.key.pub"), b"").unwrap();
        assert_eq!(of("old"), Err(Missing::OutputExists));
    }

    #[test]
    fn suggested_names_sit_beside_the_input_and_never_clash() {
        let dir = Scratch::new("names");
        let file = dir.0.join("report.pdf");
        fs::write(&file, b"x").unwrap();
        assert_eq!(video_for(&file), dir.0.join("report.mp4"));
        fs::write(dir.0.join("report.001.mp4"), b"x").unwrap();
        assert_eq!(video_for(&file), dir.0.join("report (2).mp4"));
        fs::remove_file(dir.0.join("report.001.mp4")).unwrap();
        fs::write(dir.0.join("report.mp4"), b"x").unwrap();
        assert_eq!(video_for(&file), dir.0.join("report (2).mp4"));
        let folder = dir.0.join("notes");
        fs::create_dir(&folder).unwrap();
        assert_eq!(video_for(&folder), dir.0.join("notes.mp4"));
        assert_eq!(folder_for(&dir.0.join("notes.002.mp4")), dir.0.join("notes (2)"));
        assert_eq!(folder_for(&dir.0.join("clip.mp4")), dir.0.join("clip"));
        assert_eq!(folder_for(&dir.0.join("v1.25.mp4")), dir.0.join("v1.25"));
        assert_eq!(folder_for(&dir.0.join(".mp4")), dir.0.join(".mp4"));
        assert_eq!(
            in_order(vec!["b.002.mp4".into(), "b.001.mp4".into(), "b.002.mp4".into()]),
            [PathBuf::from("b.001.mp4"), "b.002.mp4".into()]
        );
    }

    #[test]
    fn forms_say_what_is_missing_first() {
        let dir = Scratch::new("forms");
        let file = dir.0.join("a.bin");
        fs::write(&file, b"x").unwrap();
        let key = dir.0.join("k.pub");
        let (pw, none) = (("pw", "pw"), None);
        let input = Some(file.as_path());

        assert_eq!(
            encode_ready(None, "o.mp4", false, Lock::Password, pw, none),
            Err(Missing::Input)
        );
        assert_eq!(encode_ready(input, " ", false, Lock::Password, pw, none), Err(Missing::Output));
        let empty = ("", "");
        assert_eq!(
            encode_ready(input, "o", false, Lock::Password, empty, none),
            Err(Missing::Password)
        );
        let differ = ("pw", "pW");
        assert_eq!(
            encode_ready(input, "o", false, Lock::Password, differ, none),
            Err(Missing::PasswordsDiffer)
        );
        assert_eq!(encode_ready(input, "o", false, Lock::Password, pw, none), Ok(()));
        let missing_key = Some(key.as_path());
        assert_eq!(
            encode_ready(input, "o", false, Lock::KeyFile, empty, missing_key),
            Err(Missing::KeyFile)
        );
        fs::write(&key, b"age1").unwrap();
        assert_eq!(encode_ready(input, "o", false, Lock::KeyFile, empty, missing_key), Ok(()));

        let videos = vec![file.clone()];
        assert_eq!(decode_ready(&[], None, Lock::Password, "pw", none), Err(Missing::Videos));
        let gone = vec![dir.0.join("gone.mp4")];
        assert_eq!(decode_ready(&gone, None, Lock::Password, "pw", none), Err(Missing::Videos));
        assert_eq!(
            decode_ready(&videos, Some(""), Lock::Password, "pw", none),
            Err(Missing::Output)
        );
        let taken = dir.0.to_string_lossy().into_owned();
        assert_eq!(
            decode_ready(&videos, Some(&taken), Lock::Password, "pw", none),
            Err(Missing::OutputExists)
        );
        assert_eq!(decode_ready(&videos, None, Lock::Password, "", none), Err(Missing::Password));
        assert_eq!(decode_ready(&videos, Some("new"), Lock::Password, "pw", none), Ok(()));
        assert_eq!(decode_ready(&videos, None, Lock::KeyFile, "", missing_key), Ok(()));

        assert_eq!(download_ready("http://x", "o.mp4"), Err(Missing::Address));
        assert_eq!(download_ready("https://x", ""), Err(Missing::Output));
        assert_eq!(download_ready("https://x", &taken), Err(Missing::OutputExists));
        assert_eq!(download_ready(" https://x ", "o.mp4"), Ok(()));
    }

    #[test]
    fn numbers_read_naturally() {
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(5 << 40), "5.0 TB");
        assert_eq!(duration(65), "1:05");
        assert_eq!(duration(3723), "1:02:03");
        assert_eq!(remaining(10, 500), Some(10));
        assert_eq!(remaining(10, 10), None);
        assert_eq!(remaining(10, 1000), None);
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(-1.0), "0:00");
    }
}
