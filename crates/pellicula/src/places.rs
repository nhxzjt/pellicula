#![allow(missing_docs, clippy::missing_errors_doc)]

mod head;
mod read;
mod write;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

pub use head::{Head, MAX_SHARES};
pub use read::{Checked, Gathered, Mended, ShareState, Unlock, Vault};
pub use write::{Lock, ScatterJob, Scattered, on_one_drive, scatter};

pub const EXTENSION: &str = "share";

fn stream_id(id: &[u8; 16]) -> [u8; 8] {
    let mut short = [0; 8];
    short.copy_from_slice(&id[..8]);
    short
}

#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub place: PathBuf,
    pub head: Head,
}

#[derive(Clone, Debug)]
pub struct Looked {
    pub archives: BTreeMap<String, Vec<Found>>,
    pub unreadable: Vec<PathBuf>,
    pub places: Vec<PathBuf>,
    pub absent: Vec<PathBuf>,
}

fn share_files(place: &Path) -> Result<Vec<PathBuf>> {
    if place.is_file() {
        return Ok(vec![place.to_owned()]);
    }
    let entries =
        fs::read_dir(place).with_context(|| format!("cannot look into {}", place.display()))?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    Ok(files)
}

pub fn look(places: &[PathBuf]) -> Result<Looked> {
    ensure!(!places.is_empty(), "no place given");
    let mut looked = Looked {
        archives: BTreeMap::new(),
        unreadable: Vec::new(),
        places: Vec::new(),
        absent: Vec::new(),
    };
    let mut seen = Vec::new();
    for place in places {
        let Ok(real) = fs::canonicalize(place) else {
            looked.absent.push(place.clone());
            continue;
        };
        if seen.contains(&real) {
            continue;
        }
        seen.push(real);
        if place.is_dir() {
            looked.places.push(place.clone());
        }
        for path in share_files(place)? {
            match head::read(&path) {
                Ok(Some(head)) => looked.archives.entry(head.name()).or_default().push(Found {
                    path,
                    place: place.clone(),
                    head,
                }),
                Ok(None) | Err(_) => looked.unreadable.push(path),
            }
        }
    }
    Ok(looked)
}

impl Looked {
    pub fn choose(&self, which: Option<&str>) -> Result<Vault> {
        let wanted = which.map(str::to_ascii_lowercase);
        let fits: Vec<&String> = self
            .archives
            .keys()
            .filter(|name| wanted.as_ref().is_none_or(|w| name.starts_with(w.as_str())))
            .collect();
        match fits[..] {
            [] => {
                let absent: Vec<String> =
                    self.absent.iter().map(|p| p.display().to_string()).collect();
                let hint = if absent.is_empty() {
                    String::new()
                } else {
                    format!("; not reachable: {}", absent.join(", "))
                };
                match which {
                    Some(name) => bail!("no share of an archive {name} is in these places{hint}"),
                    None => bail!("there is no share in these places{hint}"),
                }
            }
            [name] => Vault::open(&self.archives[name]),
            _ => {
                let names: Vec<String> = fits
                    .iter()
                    .map(|name| {
                        let made = self.archives[*name].first().map_or(0, |f| f.head.made);
                        format!("{name} ({})", head::day(made))
                    })
                    .collect();
                bail!(
                    "these places hold {} archives: {}; choose one with --which",
                    names.len(),
                    names.join(", ")
                )
            }
        }
    }
}
