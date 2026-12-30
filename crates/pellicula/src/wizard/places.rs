use std::path::PathBuf;

use anyhow::Result;
use pellicula::places::{self, Checked, Lock, Looked, ScatterJob, Unlock, Vault};
use pellicula::{keys, ops};

use super::{Wizard, free_name, size};

fn usual_need(total: usize) -> usize {
    if total == 2 { 1 } else { total / 2 + 1 }
}

impl Wizard<'_> {
    fn ask_places(&mut self, least: usize) -> Result<Vec<PathBuf>> {
        self.say(self.tr(
            "A place is a folder on a USB drive, another disk, another computer, or one that a cloud program copies away.",
            "Một nơi là một thư mục trên USB, ổ đĩa khác, máy khác, hoặc thư mục mà chương trình đám mây tự chép đi.",
        ))?;
        let mut given: Vec<PathBuf> = Vec::new();
        while given.len() < places::MAX_SHARES {
            let question = format!(
                "{} {} {}: ",
                self.tr("Place", "Nơi thứ"),
                given.len() + 1,
                self.tr("(just press Enter when there are no more)", "(hết thì chỉ cần Enter)")
            );
            match self.ask_existing(&question)? {
                Some(place) if given.contains(&place) => {
                    self.say(self.tr("That one is there already.", "Nơi này có rồi."))?;
                }
                Some(place) => given.push(place),
                None if given.is_empty() || given.len() >= least => break,
                None => {
                    self.say(self.tr("At least two places are needed.", "Cần ít nhất hai nơi."))?;
                }
            }
        }
        Ok(given)
    }

    fn ask_need(&mut self, total: usize) -> Result<usize> {
        let usual = usual_need(total);
        if total == 2 {
            return Ok(usual);
        }
        loop {
            let question = format!(
                "{} [{usual}]: ",
                self.tr(
                    "How many of these places must be enough to get everything back",
                    "Còn mấy nơi thì vẫn phải lấy lại được hết"
                )
            );
            let answer = self.ask(&question)?;
            if answer.is_empty() {
                return Ok(usual);
            }
            match answer.parse() {
                Ok(need) if (1..total).contains(&need) => return Ok(need),
                _ => {
                    let most = total - 1;
                    let line = format!(
                        "{} {most}.",
                        self.tr("Type a number from 1 to", "Hãy gõ một số từ 1 đến")
                    );
                    self.say(&line)?;
                }
            }
        }
    }

    pub(super) fn scatter(&mut self) -> Result<()> {
        let question = self.tr(
            "File or folder to keep (drag it here and press Enter): ",
            "File hoặc thư mục cần giữ (kéo vào đây rồi Enter): ",
        );
        let Some(input) = self.ask_existing(question)? else { return Ok(()) };
        let given = self.ask_places(2)?;
        if given.is_empty() {
            return Ok(());
        }
        let need = self.ask_need(given.len())?;
        for (a, b) in places::on_one_drive(&given) {
            let warning = self.tr(
                "are on one drive: if it fails, both are gone.",
                "nằm chung một ổ: ổ hỏng là mất cả hai.",
            );
            self.say(&format!("{}, {} {warning}", a.display(), b.display()))?;
        }
        let password = self.new_passphrase()?;
        let job = ScatterJob { input, places: given, need, times: true };
        let made = self.with_progress(|meter| {
            let lock = Lock::With(keys::passphrase_encryptor(password));
            places::scatter(&job, lock, meter)
        })?;
        for path in &made.paths {
            self.say(&path.display().to_string())?;
        }
        let (total, each) = (made.head.total, size(made.head.file_len()));
        let line = if self.vi() {
            format!("Xong: {total} phần, mỗi phần {each}. Có {need} phần là lấy lại được hết.")
        } else {
            format!("Done: {total} parts of {each}. Any {need} of them bring everything back.")
        };
        self.say(&line)
    }

    fn found(&mut self) -> Result<Option<(Looked, String)>> {
        let given = self.ask_places(1)?;
        if given.is_empty() {
            return Ok(None);
        }
        let looked = places::look(&given)?;
        let names: Vec<String> = looked.archives.keys().cloned().collect();
        if names.len() < 2 {
            let name = names.into_iter().next().unwrap_or_default();
            return Ok(Some((looked, name)));
        }
        loop {
            let question = format!(
                "{} ({}) [{}]: ",
                self.tr("Which archive", "Kho nào"),
                names.join(", "),
                names[0]
            );
            let answer = self.ask(&question)?;
            if answer.is_empty() || names.contains(&answer) {
                let name = if answer.is_empty() { names[0].clone() } else { answer };
                return Ok(Some((looked, name)));
            }
        }
    }

    pub(super) fn gather(&mut self) -> Result<()> {
        let Some((looked, name)) = self.found()? else { return Ok(()) };
        let vault = choose(&looked, &name)?;
        let folder = std::env::current_dir().unwrap_or_default();
        let suggested = free_name(&folder.join(format!("pellicula-{}", vault.head().name())));
        let question = self.tr("Put the files in a new folder", "Đặt file vào thư mục mới");
        let output = self.ask_new(question, &suggested, false)?;
        let password = if vault.head().key_in_shares() { None } else { Some(self.passphrase()?) };
        let got = self.with_progress(|meter| {
            let unlock =
                password.map_or(Unlock::Shares, |p| Unlock::With(keys::passphrase_identities(p)));
            let limit = ops::default_limit(&output).unwrap_or(u64::MAX);
            vault.gather(unlock, &output, &[], limit, meter)
        })?;
        for (path, bytes) in &got.lost {
            let label = self.tr("Damaged, not written:", "Bị hỏng, không ghi ra:");
            self.say(&format!("{label} {path} ({})", size(*bytes)))?;
        }
        let (files, bytes, to) = (got.files, size(got.bytes), output.display());
        let line = if self.vi() {
            format!("Xong: {files} file ({bytes}) nằm trong {to}")
        } else {
            format!("Done: {files} files ({bytes}) are in {to}")
        };
        self.say(&line)
    }

    fn tell(&mut self, checked: &Checked) -> Result<()> {
        for state in &checked.shares {
            let place = state.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
            let what = match (&state.path, state.is_whole()) {
                (None, _) => self.tr("missing", "bị thiếu"),
                (_, true) => self.tr("whole", "lành"),
                (_, false) => self.tr("damaged", "bị hỏng"),
            };
            let label = self.tr("Part", "Phần");
            self.say(format!("{label} {}: {what}  {place}", state.share + 1).trim_end())?;
        }
        let line = match (checked.opens(), self.vi()) {
            (true, false) => format!(
                "Everything can be brought back. More places that may still be lost: {}.",
                checked.can_lose
            ),
            (true, true) => {
                format!("Lấy lại được hết. Còn được phép mất thêm: {} nơi.", checked.can_lose)
            }
            (false, false) => {
                "NOT everything can be brought back from these places. Add another one.".to_owned()
            }
            (false, true) => "KHÔNG lấy lại đủ từ chừng này nơi. Hãy thêm nơi khác.".to_owned(),
        };
        self.say(&line)
    }

    pub(super) fn care(&mut self) -> Result<()> {
        let Some((looked, name)) = self.found()? else { return Ok(()) };
        let vault = choose(&looked, &name)?;
        let checked = self.with_progress(|meter| vault.check(meter))?;
        self.tell(&checked)?;
        if checked.is_whole() || !checked.opens() {
            return Ok(());
        }
        let question = self.tr(
            "Write the damaged and missing parts again now? [y/N]: ",
            "Ghi lại các phần hỏng và thiếu ngay bây giờ? [c/N]: ",
        );
        if !matches!(self.ask(question)?.as_str(), "y" | "Y" | "c" | "C") {
            return Ok(());
        }
        let mended = self.with_progress(|meter| vault.mend(&looked, meter))?;
        for (share, path) in &mended.written {
            let label = self.tr("Written again: part", "Đã ghi lại: phần");
            self.say(&format!("{label} {}  {}", share + 1, path.display()))?;
        }
        if !mended.without_place.is_empty() {
            self.say(self.tr(
                "Some parts have no place yet: add a new empty folder for each and do this again.",
                "Có phần chưa có chỗ: thêm cho mỗi phần một thư mục trống rồi làm lại.",
            ))?;
        }
        Ok(())
    }
}

fn choose(looked: &Looked, name: &str) -> Result<Vault> {
    looked.choose(Some(name).filter(|name| !name.is_empty()))
}
