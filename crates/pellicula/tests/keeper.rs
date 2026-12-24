#![cfg(windows)]
#![allow(missing_docs, clippy::unwrap_used, clippy::format_collect)]

use std::io::{BufRead, BufReader, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const PELLICULA: &str = env!("CARGO_BIN_EXE_pellicula");

struct Kept {
    child: Child,
    answers: BufReader<std::process::ChildStdout>,
    container: String,
}

impl Kept {
    fn start() -> Self {
        let mut child = Command::new(PELLICULA)
            .arg("sandbox-keep")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut answers = BufReader::new(child.stdout.take().unwrap());
        let mut container = String::new();
        answers.read_line(&mut container).unwrap();
        Self { child, answers, container: container.trim_end().to_owned() }
    }

    fn ask(&mut self, what: &str, path: &Path) -> String {
        let hex: String = path.as_os_str().encode_wide().map(|u| format!("{u:04x}")).collect();
        writeln!(self.child.stdin.as_mut().unwrap(), "{what} {hex}").unwrap();
        let mut answer = String::new();
        self.answers.read_line(&mut answer).unwrap();
        answer.trim_end().to_owned()
    }

    fn home(&self) -> PathBuf {
        let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        root.join("Packages").join(&self.container)
    }
}

fn containers_named_on(path: &Path) -> usize {
    let out = Command::new("icacls").arg(path).output().unwrap();
    String::from_utf8_lossy(&out.stdout).matches("S-1-15-2-").count()
}

fn room(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pellicula-keeper-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(60), "{what} did not happen in a minute");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_right_goes_when_it_is_released_and_the_rest_when_the_caller_is_gone() {
    let dir = room("rights");
    let (first, second) = (dir.join("phim số 1.mp4"), dir.join("second.mp4"));
    std::fs::write(&first, "1").unwrap();
    std::fs::write(&second, "2").unwrap();
    let mut kept = Kept::start();
    assert!(kept.home().is_dir());
    assert_eq!(kept.ask("read", &first), "ok");
    assert_eq!(kept.ask("write", &second), "ok");
    assert_eq!((containers_named_on(&first), containers_named_on(&second)), (1, 1));
    assert_eq!(kept.ask("release", &first), "ok");
    assert_eq!((containers_named_on(&first), containers_named_on(&second)), (0, 1));
    assert!(kept.ask("read", &dir.join("missing.mp4")).starts_with("no: "));
    drop(kept.child.stdin.take());
    until("the end of the keeper", || kept.child.try_wait().unwrap().is_some());
    assert_eq!(containers_named_on(&second), 0);
    assert!(!kept.home().exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_program_stopped_half_way_leaves_nothing_behind() {
    let dir = room("stopped");
    let video = dir.join("video.mp4");
    std::fs::write(&video, "not a video").unwrap();
    let mut kept = Kept::start();
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    assert_eq!(kept.ask("read", &video), "ok");
    let mut confined = Command::new(PELLICULA)
        .args(["sandbox-exec", "--require", "--container", &kept.container, "--"])
        .arg(system.join("waitfor.exe"))
        .args(["/t", "50", "PelliculaNever"])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    confined.kill().unwrap();
    confined.wait().unwrap();
    drop(kept.child.stdin.take());
    until("the end of the keeper", || kept.child.try_wait().unwrap().is_some());
    assert_eq!(containers_named_on(&video), 0);
    assert!(!kept.home().exists());
    let _ = std::fs::remove_dir_all(dir);
}
