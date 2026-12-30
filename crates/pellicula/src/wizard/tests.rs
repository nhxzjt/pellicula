use std::fs;
use std::io::Cursor;
use std::process::Command;

use pellicula::sandbox;

use super::*;

/// A fresh directory for one test, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("pellicula-wizard-{name}-{}", std::process::id()));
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

fn have_ffmpeg() -> bool {
    let found = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    assert!(
        found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
        "ffmpeg is required but was not found"
    );
    found
}

/// Run the wizard on `script`, answering every password prompt from
/// `passwords` in turn, and return what it printed.
fn talk(lang: Lang, script: &str, passwords: &[&str]) -> String {
    // The confining helper is this program started again, which a test
    // harness is not; the command-line tests cover confinement.
    sandbox::set_mode(sandbox::Mode::Off);
    let mut input = Cursor::new(script.as_bytes().to_vec());
    let mut out = Vec::new();
    let mut given = passwords.iter();
    let mut secret = |_: &str| -> Result<SecretString> {
        Ok(SecretString::from((*given.next().unwrap()).to_owned()))
    };
    let console = Console { input: &mut input, out: &mut out, secret: &mut secret };
    Wizard::new(console, lang, OsStr::new("ffmpeg"), OsStr::new("yt-dlp-not-installed"))
        .run()
        .unwrap();
    String::from_utf8(out).unwrap()
}

fn line(path: &Path) -> String {
    format!("\"{}\"\n", path.display())
}

#[test]
fn files_go_into_a_video_and_come_back_through_the_questions() {
    if !have_ffmpeg() {
        return;
    }
    let dir = Scratch::new("round-trip");
    let input = dir.0.join("notes");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("a.txt"), b"hello from the wizard").unwrap();
    fs::write(
        input.join("b.bin"),
        (0..5000u32).map(|i| (i * 7 % 251).to_le_bytes()[0]).collect::<Vec<_>>(),
    )
    .unwrap();
    let video = dir.0.join("notes.mp4");
    let back = dir.0.join("notes");

    // Encode with the suggested name, balanced speed, one video, and a
    // mistyped second password first.
    let script = format!("1\n{}2\n\n\n0\n", line(&input));
    let said = talk(Lang::En, &script, &["pw", "typo", "pw", "pw"]);
    assert!(said.contains("The passwords differ"), "{said}");
    assert!(said.contains("Done: 2 files"), "{said}");
    assert!(video.is_file());

    // Check, list, then decode into a folder that already exists (refused)
    // and then into a new one.
    fs::rename(&input, dir.0.join("original")).unwrap();
    let out = dir.0.join("restored");
    let script = format!(
        "3\n{video}5\n{video}2\n{video}{busy}{out}0\n",
        video = line(&video),
        busy = line(&dir.0.join("original")),
        out = line(&out)
    );
    let said = talk(Lang::En, &script, &["pw", "pw"]);
    assert!(said.contains("OK: all"), "{said}");
    assert!(said.contains("Each group can still lose 32 more frames."), "{said}");
    assert!(said.contains("a.txt") && said.contains("b.bin"), "{said}");
    assert!(said.contains("already exists; choose another name."), "{said}");
    assert!(said.contains("Done: 2 files"), "{said}");
    for name in ["a.txt", "b.bin"] {
        assert_eq!(
            fs::read(out.join("notes").join(name)).unwrap(),
            fs::read(dir.0.join("original").join(name)).unwrap()
        );
    }
    assert!(!back.exists());

    // A wrong password is an error, and the wizard carries on to the menu.
    let script = format!("2\n{}\n0\n", line(&video));
    let said = talk(Lang::Vi, &script, &["wrong"]);
    assert!(said.contains("Lỗi:"), "{said}");
    assert!(!dir.0.join("notes").exists(), "a failed decode left a folder");
}

#[test]
fn a_video_in_parts_is_written_and_read_in_vietnamese() {
    if !have_ffmpeg() {
        return;
    }
    let dir = Scratch::new("parts");
    let input = dir.0.join("data.bin");
    fs::write(
        &input,
        (0..20_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24).to_le_bytes()[0])
            .collect::<Vec<_>>(),
    )
    .unwrap();
    // Safe speed, the suggested name, a bad answer, then one-minute parts.
    let script = format!("1\n{}3\n\nx\n1\n0\n", line(&input));
    let said = talk(Lang::Vi, &script, &["pw", "pw"]);
    assert!(said.contains("Gõ số phút từ 1 đến 1440."), "{said}");
    assert!(said.contains("Xong: 1 file"), "{said}");
    assert!(dir.0.join("data.001.mp4").is_file(), "{said}");

    let first = fs::read(dir.0.join("data.001.mp4")).unwrap();
    let wanted = line(&dir.0.join("data.mp4"));
    let script = format!("1\n{}3\n{wanted}1\n\n0\n", line(&input));
    let said = talk(Lang::En, &script, &["other", "other"]);
    assert!(said.contains("data.001.mp4 already exists; choose another name."), "{said}");
    assert!(dir.0.join("data (2).001.mp4").is_file(), "{said}");
    assert!(first == fs::read(dir.0.join("data.001.mp4")).unwrap(), "a part was replaced");
    assert_eq!(free_name(&dir.0.join("data.mp4")), dir.0.join("data (3).mp4"));

    // Parts dropped in the wrong order are read in the right one.
    let mut job = EncodeJob::new(input, dir.0.join("v.mp4"), Preset::Safe);
    job.volume_frames = Some(60);
    let encryptor = keys::passphrase_encryptor(SecretString::from("pw".to_owned()));
    let made = ops::encode(OsStr::new("ffmpeg"), &job, encryptor, &Meter::new()).unwrap();
    assert!(made.videos.len() >= 2);
    let dropped: Vec<String> =
        made.videos.iter().rev().map(|v| format!("\"{}\"", v.display())).collect();
    let script = format!("3\n{}\n0\n", dropped.join(" "));
    let said = talk(Lang::Vi, &script, &[]);
    assert!(said.contains("Tốt: đọc sạch"), "{said}");
}

#[test]
fn files_that_could_not_be_saved_are_named() {
    let mut found = ops::Recovered {
        files: 2,
        bytes: 10,
        stats: ops::DecodeStats { bad_frames: 9, ..ops::DecodeStats::default() },
        listed_frames: None,
        damaged: vec![ops::Damaged { path: "ảnh/hè.jpg".to_owned(), size: 2048, at: None }],
        names_lost: false,
    };
    let told = |lang: Lang, found: &ops::Recovered| {
        let mut input = Cursor::new(Vec::new());
        let mut out = Vec::new();
        let mut secret = |_: &str| -> Result<SecretString> { bail!("no password is asked for") };
        let console = Console { input: &mut input, out: &mut out, secret: &mut secret };
        Wizard::new(console, lang, OsStr::new("ffmpeg"), OsStr::new("yt-dlp"))
            .losses(found)
            .unwrap();
        String::from_utf8(out).unwrap()
    };
    let said = told(Lang::En, &found);
    assert!(said.contains("Damaged, not written: ảnh/hè.jpg (2.0 KB)"), "{said}");
    assert!(said.contains("not everything came back") && !said.contains("nothing was lost"));
    found.names_lost = true;
    assert!(told(Lang::Vi, &found).contains("có thể còn file khác không biết tên"));
    found.damaged.clear();
    found.names_lost = false;
    assert!(told(Lang::Vi, &found).contains("dữ liệu vẫn đủ."));
}

#[test]
fn wrong_answers_are_asked_again_and_an_empty_answer_goes_back() {
    let dir = Scratch::new("answers");
    let missing = dir.0.join("missing.mp4");
    let script = format!("9\n1\n{}\n2\n\n3\n{}\n4\n\nq\n", line(&missing), line(&missing));
    let said = talk(Lang::En, &script, &[]);
    assert!(said.contains("Type a number from 0 to 8."), "{said}");
    assert!(said.contains("Not found:"), "{said}");
    assert!(said.contains("Not a file:"), "{said}");
    assert_eq!(said.matches("What do you want to do?").count(), 6, "{said}");

    // The answers simply running out ends the wizard too.
    let said = talk(Lang::Vi, "1\n", &[]);
    assert!(said.contains("Bạn muốn làm gì?"), "{said}");
}

#[test]
fn a_failed_download_is_reported_and_leaves_nothing() {
    let dir = Scratch::new("fetch");
    let target = dir.0.join("got.mp4");
    let script = format!("4\nhttps://example.com/v\n{}0\n", line(&target));
    let said = talk(Lang::En, &script, &[]);
    assert!(said.contains("Downloading..."), "{said}");
    assert!(said.contains("Error:"), "{said}");
    assert!(!target.exists());

    let script = format!("4\nhttp://example.com/v\n{}0\n", line(&target));
    let said = talk(Lang::En, &script, &[]);
    assert!(said.contains("must start with https://"), "{said}");
}

#[test]
fn dropped_paths_lose_their_quotes_and_come_in_order() {
    assert_eq!(unquote("  \"C:\\a b\\c.mp4\" "), "C:\\a b\\c.mp4");
    assert_eq!(unquote("& 'D:\\x y'"), "D:\\x y");
    assert_eq!(unquote("plain"), "plain");
    assert_eq!(
        split_paths("\"v b.002.mp4\" 'v b.001.mp4'  plain.mp4"),
        [PathBuf::from("plain.mp4"), "v b.001.mp4".into(), "v b.002.mp4".into()]
    );
    assert_eq!(split_paths("   "), Vec::<PathBuf>::new());
    assert_eq!(split_paths("\"unterminated"), [PathBuf::from("unterminated")]);
}

#[test]
fn suggested_names_sit_beside_the_input_and_never_clash() {
    let dir = Scratch::new("names");
    let file = dir.0.join("report.pdf");
    fs::write(&file, b"x").unwrap();
    assert_eq!(video_name_for(&file), dir.0.join("report.mp4"));
    assert_eq!(
        video_name_for(&dir.0),
        dir.0.with_file_name(format!("{}.mp4", dir.0.file_name().unwrap().to_string_lossy()))
    );
    assert_eq!(folder_name_for(Path::new("a/notes.003.mp4")), Path::new("a/notes"));
    assert_eq!(folder_name_for(Path::new("a/v1.2.mp4")), Path::new("a/v1.2"));
    assert_eq!(folder_name_for(Path::new("a/.mp4")), Path::new("a/.mp4").with_file_name(".mp4"));
    assert_eq!(free_name(&file), dir.0.join("report (2).pdf"));
    fs::write(dir.0.join("report (2).pdf"), b"x").unwrap();
    assert_eq!(free_name(&file), dir.0.join("report (3).pdf"));
    assert_eq!(free_name(&dir.0.join("new")), dir.0.join("new"));
}

#[test]
fn sizes_durations_and_bars_read_naturally() {
    assert_eq!(size(0), "0 B");
    assert_eq!(size(1023), "1023 B");
    assert_eq!(size(1536), "1.5 KB");
    assert_eq!(size(303_350), "296.2 KB");
    assert_eq!(size(5 << 40), "5.0 TB");
    assert_eq!(duration(5), "0:05");
    assert_eq!(duration(3723), "1:02:03");

    let meter = Meter::new();
    meter.cancel();
    assert_eq!(bar(&meter, Duration::from_secs(1), "frames", "left"), "... 0 frames");
    let meter = Meter::new();
    meter.set_total(1000);
    meter.add(500);
    assert_eq!(
        bar(&meter, Duration::from_secs(10), "frames", "left"),
        "[##########----------]  50 %  0:10 left"
    );
    meter.add(500);
    assert_eq!(bar(&meter, Duration::from_secs(10), "f", "l"), "[####################] 100 %");
    let health = |missing, bad| Health {
        bytes: 1,
        stats: ops::DecodeStats {
            video_frames: 100,
            bad_frames: bad,
            group_parity: 32,
            worst_group_missing: missing,
            ..ops::DecodeStats::default()
        },
    };
    assert!(verdict(Lang::En, &health(0, 0)).starts_with("OK: all 100 frames"));
    assert!(verdict(Lang::En, &health(3, 3)).contains("3 of 100 frames were damaged"));
    assert!(verdict(Lang::Vi, &health(3, 3)).contains("3 trên 100 khung"));
    assert!(verdict(Lang::En, &health(20, 20)).contains("Warning"));
    assert!(verdict(Lang::Vi, &health(20, 20)).contains("Cảnh báo"));
    assert!(verdict(Lang::Vi, &health(0, 0)).contains("còn chịu được mất thêm 32"));
}

#[test]
fn files_go_over_places_and_come_back_and_are_mended_through_the_questions() {
    let dir = Scratch::new("places");
    let input = dir.0.join("notes");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("a.txt"), b"hello from three places").unwrap();
    let places: Vec<PathBuf> = ["one", "two", "three"].iter().map(|n| dir.0.join(n)).collect();
    for place in &places {
        fs::create_dir_all(place).unwrap();
    }
    let all: String = places.iter().map(|place| line(place)).collect();
    let said = talk(Lang::En, &format!("6\n{}{all}\n9\n\n0\n", line(&input)), &["pw", "pw"]);
    assert!(said.contains("Type a number from 1 to 2."), "{said}");
    assert!(said.contains("Any 2 of them bring everything back."), "{said}");

    let lost = fs::read_dir(&places[0]).unwrap().next().unwrap().unwrap().path();
    let whole = fs::read(&lost).unwrap();
    fs::remove_file(&lost).unwrap();
    let back = dir.0.join("back");
    let said = talk(Lang::Vi, &format!("7\n{all}\n{}0\n", line(&back)), &["pw"]);
    assert!(said.contains("Xong: 1 file"), "{said}");
    let files = [back.join("a.txt"), back.join("notes/a.txt")];
    assert!(files.iter().any(|p| fs::read(p).is_ok_and(|b| b == b"hello from three places")));

    let said = talk(Lang::En, &format!("8\n{all}\ny\n0\n"), &[]);
    assert!(said.contains("Part 1: missing"), "{said}");
    assert!(said.contains("Written again: part 1"), "{said}");
    assert_eq!(fs::read(&lost).unwrap(), whole);
}
