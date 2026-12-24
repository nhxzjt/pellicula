use std::path::{Path, PathBuf};

const LARGEST_LAUNCHER: u64 = 1024 * 1024;
const MOST_STEPS: usize = 4;

pub(crate) fn real_program(found: &Path) -> PathBuf {
    let mut program = found.to_owned();
    for _ in 0..MOST_STEPS {
        match target_of(&program) {
            Some(next) if next != program => program = next,
            _ => break,
        }
    }
    program
}

fn target_of(program: &Path) -> Option<PathBuf> {
    if std::fs::metadata(program).ok()?.len() > LARGEST_LAUNCHER {
        return None;
    }
    let folder = program.parent()?;
    let named = std::fs::read_to_string(program.with_extension("shim"))
        .ok()
        .and_then(|text| path_in_scoop_file(&text))
        .or_else(|| path_in_chocolatey_launcher(&std::fs::read(program).ok()?))?;
    Some(folder.join(named)).filter(|p| p.is_file())
}

fn path_in_scoop_file(text: &str) -> Option<PathBuf> {
    let value = |name: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().trim_matches('"'))
            .filter(|v| !v.is_empty())
    };
    if value("args").is_some() {
        return None;
    }
    value("path").map(PathBuf::from)
}

fn path_in_chocolatey_launcher(bytes: &[u8]) -> Option<PathBuf> {
    find(bytes, &wide("shimgen-noop"), 0)?;
    let ending = wide(".exe");
    let mut from = 0;
    while let Some(at) = find(bytes, &ending, from) {
        let end = at + ending.len();
        if let Some(path) = literal_that_ends_at(bytes, end) {
            return Some(PathBuf::from(path));
        }
        from = at + 1;
    }
    None
}

fn literal_that_ends_at(bytes: &[u8], end: usize) -> Option<String> {
    let mut start = end;
    while start >= 4 {
        start -= 2;
        let unit = u16::from_le_bytes([bytes[start], bytes[start + 1]]);
        if unit < 0x20 || (unit < 0x80 && b"\"<>|?*".contains(&bytes[start])) {
            return None;
        }
        let length = end - start + 1;
        let short = length < 0x80 && usize::from(bytes[start - 1]) == length;
        let long = (0x80..0x4000).contains(&length)
            && usize::from(bytes[start - 2]) == 0x80 | (length >> 8)
            && usize::from(bytes[start - 1]) == length & 0xff;
        if short || long {
            let units: Vec<u16> = bytes[start..end]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let text = String::from_utf16(&units).ok()?;
            if text.contains(['\\', '/']) {
                return Some(text);
            }
        }
    }
    None
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn find(bytes: &[u8], what: &[u8], from: usize) -> Option<usize> {
    bytes.get(from..)?.windows(what.len()).position(|w| w == what).map(|at| from + at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(text: &str) -> Vec<u8> {
        let body = wide(text);
        let length = body.len() + 1;
        let mut out = if length < 0x80 {
            vec![u8::try_from(length).unwrap()]
        } else {
            vec![u8::try_from(0x80 | (length >> 8)).unwrap(), u8::try_from(length & 0xff).unwrap()]
        };
        out.extend(body);
        out.push(0);
        out
    }

    fn launcher(path: &str) -> Vec<u8> {
        let mut out = b"MZ launcher".to_vec();
        out.extend(literal("shimgen-noop"));
        out.extend(literal("is it 'other.exe' or not"));
        out.extend(literal(path));
        out.extend(literal("the end"));
        out
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("pellicula-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        std::fs::create_dir_all(folder.join("lib")).unwrap();
        std::fs::write(folder.join("lib").join("ffmpeg.exe"), b"the real program").unwrap();
        folder
    }

    #[test]
    fn a_chocolatey_launcher_leads_to_the_real_program() {
        let folder = folder("choco");
        let real = folder.join("lib").join("ffmpeg.exe");
        let first = folder.join("bin").join("ffmpeg.exe");
        let deep = format!("{}\\{}lib\\ffmpeg.exe", folder.display(), ".\\".repeat(80));
        for path in [
            r"..\lib\ffmpeg.exe".into(),
            "../lib/ffmpeg.exe".into(),
            real.display().to_string(),
            deep,
        ] {
            std::fs::write(&first, launcher(&path)).unwrap();
            let led = std::fs::canonicalize(real_program(&first)).unwrap();
            assert_eq!(led, std::fs::canonicalize(&real).unwrap(), "{path}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_scoop_launcher_leads_to_the_real_program() {
        let folder = folder("scoop");
        let real = folder.join("lib").join("ffmpeg.exe");
        let first = folder.join("bin").join("ffmpeg.exe");
        std::fs::write(&first, b"small launcher").unwrap();
        let note = folder.join("bin").join("ffmpeg.shim");
        std::fs::write(&note, format!("path = \"{}\"\r\n", real.display())).unwrap();
        assert_eq!(real_program(&first), real);
        std::fs::write(&note, format!("path = \"{}\"\r\nargs = -v 0\r\n", real.display())).unwrap();
        assert_eq!(real_program(&first), first);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn anything_else_stays_what_it_is() {
        let folder = folder("plain");
        let real = folder.join("lib").join("ffmpeg.exe");
        assert_eq!(real_program(&real), real);
        let first = folder.join("bin").join("ffmpeg.exe");
        std::fs::write(&first, launcher(r"..\gone\ffmpeg.exe")).unwrap();
        assert_eq!(real_program(&first), first);
        let mut without_mark = b"MZ".to_vec();
        without_mark.extend(literal(r"..\lib\ffmpeg.exe"));
        std::fs::write(&first, without_mark).unwrap();
        assert_eq!(real_program(&first), first);
        assert_eq!(real_program(&folder.join("none.exe")), folder.join("none.exe"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
