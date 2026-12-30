#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::as_conversions
)]

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use pellicula::keys::{self, SecretString};
use pellicula::meter::Meter;
use pellicula::places::{self, Lock, ScatterJob, Scattered, Unlock};

struct Room(PathBuf);

impl Room {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pellicula-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn places(&self, count: usize) -> Vec<PathBuf> {
        (0..count)
            .map(|n| {
                let place = self.0.join(format!("place{n}"));
                fs::create_dir_all(&place).unwrap();
                place
            })
            .collect()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[3]
        })
        .collect()
}

fn album(room: &Room, big: usize) -> PathBuf {
    let album = room.0.join("album");
    fs::create_dir_all(album.join("deep/er")).unwrap();
    fs::create_dir_all(album.join("empty")).unwrap();
    fs::write(album.join("a.bin"), noise(big, 3)).unwrap();
    fs::write(album.join("deep/er/ảnh.txt"), "xin chào".repeat(500)).unwrap();
    fs::write(album.join("none"), []).unwrap();
    album
}

fn same(a: &Path, b: &Path) {
    let names = |dir: &Path| {
        let mut all: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        all.sort();
        all
    };
    assert_eq!(names(a), names(b));
    for name in names(a) {
        let (x, y) = (a.join(&name), b.join(&name));
        if x.is_dir() {
            same(&x, &y);
        } else {
            assert!(fs::read(&x).unwrap() == fs::read(&y).unwrap(), "{} differs", x.display());
        }
    }
}

fn equal(path: &Path, bytes: &[u8]) -> bool {
    fs::read(path).unwrap() == bytes
}

fn password(text: &str) -> SecretString {
    SecretString::from(text.to_owned())
}

fn cut(input: &Path, places: &[PathBuf], need: usize, lock: Lock) -> Scattered {
    let job = ScatterJob { input: input.to_owned(), places: places.to_vec(), need, times: true };
    places::scatter(&job, lock, &Meter::new()).unwrap()
}

fn back(places: &[PathBuf], unlock: Unlock, out: &Path) -> anyhow::Result<places::Gathered> {
    places::look(places)?.choose(None)?.gather(unlock, out, &[], u64::MAX, &Meter::new())
}

fn state(places: &[PathBuf]) -> places::Checked {
    places::look(places).unwrap().choose(None).unwrap().check(&Meter::new()).unwrap()
}

fn mend(places: &[PathBuf]) -> anyhow::Result<places::Mended> {
    let looked = places::look(places)?;
    looked.choose(None)?.mend(&looked, &Meter::new())
}

fn spoil(path: &Path, at: u64, len: usize) {
    let mut file = fs::OpenOptions::new().read(true).write(true).open(path).unwrap();
    let mut held = vec![0; len];
    file.seek(SeekFrom::Start(at)).unwrap();
    file.read_exact(&mut held).unwrap();
    for byte in &mut held {
        *byte ^= 0x55;
    }
    file.seek(SeekFrom::Start(at)).unwrap();
    file.write_all(&held).unwrap();
}

#[test]
fn any_three_of_five_places_bring_everything_back() {
    let room = Room::new("any3");
    let album = album(&room, 7_000_000);
    let places = room.places(5);
    let made = cut(&album, &places, 3, Lock::Shares);
    assert_eq!((made.files, made.paths.len()), (3, 5));
    assert_eq!(made.head.key_part, Vec::<u8>::new());
    for (n, skipped) in [(0, 1), (1, 2), (0, 4), (3, 4), (2, 3)].into_iter().enumerate() {
        let left: Vec<PathBuf> = (0..5)
            .filter(|k| *k != skipped.0 && *k != skipped.1)
            .map(|k| places[k].clone())
            .collect();
        let out = room.0.join(format!("out{n}"));
        let got = back(&left, Unlock::Shares, &out).unwrap();
        assert_eq!((got.files, got.lost.len()), (3, 0));
        same(&album, &out.join("album"));
    }
    let two = back(&places[..2], Unlock::Shares, &room.0.join("two")).unwrap_err();
    assert!(two.to_string().contains("2 of the 3 parts needed"), "{two}");
    assert!(!room.0.join("two").exists());
}

#[test]
fn a_password_is_asked_for_when_one_was_chosen() {
    let room = Room::new("password");
    let album = album(&room, 100_000);
    let places = room.places(3);
    let made = cut(&album, &places, 2, Lock::With(keys::passphrase_encryptor(password("right"))));
    assert!(!made.head.key_in_shares());
    let out = room.0.join("out");
    assert!(back(&places, Unlock::Shares, &out).is_err());
    let wrong = Unlock::With(keys::passphrase_identities(password("wrong")));
    assert!(back(&places, wrong, &out).is_err());
    assert!(!out.exists());
    let right = Unlock::With(keys::passphrase_identities(password("right")));
    back(&places[1..], right, &out).unwrap();
    same(&album, &out.join("album"));
}

#[test]
fn a_share_shows_nothing_of_what_it_holds() {
    let room = Room::new("private");
    let secret = room.0.join("wedding-of-somebody");
    fs::create_dir_all(&secret).unwrap();
    fs::write(secret.join("a-private-name.txt"), "a private sentence ".repeat(9000)).unwrap();
    let places = room.places(3);
    let made = cut(&secret, &places, 1, Lock::With(keys::passphrase_encryptor(password("p"))));
    for path in &made.paths {
        let bytes = fs::read(path).unwrap();
        for word in ["wedding", "private-name", "private sentence", "album"] {
            assert!(!bytes.windows(word.len()).any(|w| w == word.as_bytes()), "{word}");
        }
        assert!(bytes.starts_with(b"Pellicula share "));
        assert_eq!(bytes.len() as u64, made.head.file_len());
        assert!(!path.to_string_lossy().contains("wedding"));
    }
}

#[test]
fn damage_in_different_stretches_of_every_share_is_repaired() {
    let room = Room::new("spread");
    let album = album(&room, 12_000_000);
    let places = room.places(5);
    let made = cut(&album, &places, 3, Lock::Shares);
    let record = 1_048_576 + 6 * 32;
    spoil(&made.paths[0], 4096 + 100, 5000);
    spoil(&made.paths[1], 4096 + record + 7, 1);
    spoil(&made.paths[2], 4096 + 2 * record + 9, 70_000);
    spoil(&made.paths[3], 4096 + 1_048_576 + 3, 1);
    spoil(&made.paths[4], 3072 + 50, 4);
    let checked = state(&places);
    assert!(checked.opens() && !checked.is_whole());
    assert_eq!(checked.can_lose, 1);
    assert_eq!(checked.shares.iter().map(|s| s.damaged).collect::<Vec<_>>(), [1, 1, 1, 1, 0]);
    assert!(!checked.shares[4].ends_whole);
    let out = room.0.join("out");
    back(&places, Unlock::Shares, &out).unwrap();
    same(&album, &out.join("album"));

    let before: Vec<Vec<u8>> = made.paths.iter().map(|p| fs::read(p).unwrap()).collect();
    let mended = mend(&places).unwrap();
    assert_eq!(mended.written.len(), 5);
    let after = state(&places);
    assert!(after.is_whole());
    assert_eq!(after.can_lose, 2);
    assert!(before.iter().zip(&made.paths).all(|(old, p)| *old != fs::read(p).unwrap()));
}

#[test]
fn a_lost_place_is_made_again_in_a_new_folder_bit_for_bit() {
    let room = Room::new("again");
    let album = album(&room, 5_000_000);
    let mut places = room.places(4);
    let made = cut(&album, &places, 2, Lock::Shares);
    let first = fs::read(&made.paths[0]).unwrap();
    let last = fs::read(&made.paths[3]).unwrap();
    fs::remove_dir_all(&places[0]).unwrap();
    fs::remove_dir_all(&places[3]).unwrap();
    let nowhere = mend(&places[1..3]).unwrap();
    assert_eq!((nowhere.written.len(), nowhere.without_place), (0, vec![0, 3]));

    let new = room.0.join("new");
    fs::create_dir_all(&new).unwrap();
    places[0] = new.clone();
    let mended = mend(&places[..3]).unwrap();
    assert_eq!(mended.without_place, [3]);
    assert_eq!(mended.written.len(), 1);
    assert!(equal(&mended.written[0].1, &first));
    let other = room.0.join("other");
    fs::create_dir_all(&other).unwrap();
    places[3] = other;
    assert!(equal(&mend(&places).unwrap().written[0].1, &last));
    assert!(state(&places).is_whole());
    let out = room.0.join("out");
    back(&[places[0].clone(), places[3].clone()], Unlock::Shares, &out).unwrap();
    same(&album, &out.join("album"));
}

fn forge(path: &Path, id: &[u8; 16], total: usize) {
    use sha2::{Digest, Sha256};
    let mut bytes = fs::read(path).unwrap();
    let head = places::Head::parse(&bytes).unwrap();
    let len = usize::try_from(head.sealed).unwrap().div_ceil(head.need).min(1 << 20);
    let (start, sums) = (4096, 4096 + len);
    bytes[start] ^= 0xFF;
    let sum = Sha256::digest(&bytes[start..start + len]);
    bytes[sums + head.share * 32..sums + (head.share + 1) * 32].copy_from_slice(&sum);
    let mut seal = Sha256::new();
    seal.update(id);
    seal.update(0u64.to_be_bytes());
    seal.update(&bytes[sums..sums + total * 32]);
    let seal = seal.finalize();
    bytes[sums + total * 32..sums + (total + 1) * 32].copy_from_slice(&seal);
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_place_that_changed_its_share_and_its_sums_is_found_out() {
    let room = Room::new("liar");
    let album = album(&room, 300_000);
    let places = room.places(4);
    let made = cut(&album, &places, 2, Lock::Shares);
    forge(&made.paths[1], &made.head.id, 4);
    let checked = state(&places);
    assert_eq!(checked.shares.iter().map(|s| s.damaged).collect::<Vec<_>>(), [0, 1, 0, 0]);
    let out = room.0.join("out");
    back(&places, Unlock::Shares, &out).unwrap();
    same(&album, &out.join("album"));
    let pair = [places[0].clone(), places[1].clone()];
    assert!(back(&pair, Unlock::Shares, &room.0.join("pair")).is_err());
    assert!(mend(&pair).is_err());
    assert_eq!(mend(&places).unwrap().written.len(), 1);
    assert!(state(&places).is_whole());
}

#[test]
fn one_file_can_be_taken_out_alone_and_the_list_needs_no_extraction() {
    let room = Room::new("only");
    let album = album(&room, 9_000_000);
    let places = room.places(3);
    cut(&album, &places, 2, Lock::Shares);
    let vault = places::look(&places).unwrap().choose(None).unwrap();
    let mut names = Vec::new();
    let sum = vault
        .list(Unlock::Shares, &Meter::new(), |path, size| names.push((path.to_owned(), size)))
        .unwrap();
    assert_eq!(sum.0, 3);
    assert!(names.contains(&("album/a.bin".to_owned(), Some(9_000_000))));
    assert!(names.contains(&("album/empty".to_owned(), None)));
    let out = room.0.join("out");
    let wanted = ["album/deep".to_owned()];
    let got = vault.gather(Unlock::Shares, &out, &wanted, u64::MAX, &Meter::new()).unwrap();
    assert_eq!(got.files, 1);
    assert!(out.join("album/deep/er/ảnh.txt").is_file() && !out.join("album/a.bin").exists());
    let small = vault.gather(Unlock::Shares, &room.0.join("small"), &[], 1000, &Meter::new());
    assert!(small.unwrap_err().to_string().contains("may be written"));
}

#[test]
fn files_beside_a_stretch_that_is_gone_still_come_back() {
    let room = Room::new("hole");
    let dir = room.0.join("many");
    fs::create_dir_all(&dir).unwrap();
    for n in 0..9 {
        fs::write(dir.join(format!("{n}.bin")), noise(1_500_000, 100 + n)).unwrap();
    }
    let places = room.places(3);
    let made = cut(&dir, &places, 2, Lock::Shares);
    let record = 1_048_576 + 4 * 32;
    for path in &made.paths[..2] {
        spoil(path, 4096 + 3 * record + 10, 10);
    }
    let checked = state(&places);
    assert_eq!((checked.lost_stretches, checked.can_lose, checked.opens()), (1, 0, false));
    assert_eq!(checked.shares.iter().map(|s| s.damaged).collect::<Vec<_>>(), [1, 1, 0]);
    let out = room.0.join("out");
    let got = back(&places, Unlock::Shares, &out).unwrap();
    assert!(!got.lost.is_empty() && got.lost.len() <= 3, "{:?}", got.lost);
    assert_eq!(got.files as usize + got.lost.len(), 9);
    for entry in fs::read_dir(out.join("many")).unwrap() {
        let path = entry.unwrap().path();
        let first = fs::read(dir.join(path.file_name().unwrap())).unwrap();
        assert!(equal(&path, &first));
    }
    assert!(mend(&places).is_err());
}

#[test]
fn a_cut_off_share_and_a_foreign_file_do_no_harm() {
    let room = Room::new("short");
    let album = album(&room, 4_000_000);
    let places = room.places(3);
    let made = cut(&album, &places, 2, Lock::Shares);
    let file = fs::OpenOptions::new().write(true).open(&made.paths[2]).unwrap();
    file.set_len(1_200_000).unwrap();
    drop(file);
    fs::write(places[0].join("song.share"), b"not one of ours").unwrap();
    let looked = places::look(&places).unwrap();
    assert_eq!(looked.unreadable, [places[0].join("song.share")]);
    let checked = state(&places);
    assert!(checked.shares[2].damaged >= 1 && checked.opens());
    assert_eq!(mend(&places).unwrap().written.len(), 1);
    assert!(state(&places).is_whole());
    assert_eq!(fs::read(places[0].join("song.share")).unwrap(), b"not one of ours");
}

#[test]
fn two_archives_in_the_same_places_are_told_apart() {
    let room = Room::new("both");
    let album = album(&room, 1000);
    let places = room.places(3);
    let one = cut(&album, &places, 2, Lock::Shares);
    let two = cut(&album, &places, 1, Lock::Shares);
    let looked = places::look(&places).unwrap();
    assert_eq!(looked.archives.len(), 2);
    let both = looked.choose(None).err().unwrap().to_string();
    assert!(both.contains(&one.head.name()) && both.contains(&two.head.name()), "{both}");
    assert_eq!(looked.choose(Some(&one.head.name())).unwrap().head().need, 2);
    assert!(looked.choose(Some("zz")).is_err());
}

#[test]
fn wrong_wishes_are_refused_and_leave_nothing_behind() {
    let room = Room::new("refuse");
    let album = album(&room, 1000);
    let places = room.places(3);
    let run = |places: &[PathBuf], need| {
        let job = ScatterJob { input: album.clone(), places: places.to_vec(), need, times: false };
        places::scatter(&job, Lock::Shares, &Meter::new())
    };
    assert!(run(&places[..1], 1).is_err());
    assert!(run(&places, 0).is_err());
    assert!(run(&places, 3).is_err());
    assert!(run(&[places[0].clone(), places[0].join(".")], 1).is_err());
    assert!(run(&[places[0].clone(), room.0.join("absent")], 1).is_err());
    let stopped = Meter::new();
    stopped.cancel();
    let job = ScatterJob { input: album.clone(), places: places.clone(), need: 2, times: false };
    assert!(places::scatter(&job, Lock::Shares, &stopped).is_err());
    for place in &places {
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);
    }
}
