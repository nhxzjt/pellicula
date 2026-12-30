use std::path::Path;

use pellicula::film::Place;
use pellicula::forecast::{Contents, Longest};
use pellicula::locale::Lang;
use pellicula::ops::{Damaged, Encoded, Health, Preset, Recovered};
use pellicula::places::{Head, Scattered, ShareState};
use pellicula::reason::Reason;

use crate::form::{Missing, clock, duration, size};

macro_rules! words {
    ($($name:ident: $en:literal, $vi:literal;)*) => {
        pub(crate) struct Texts {
            $(pub(crate) $name: &'static str,)*
        }

        pub(crate) const EN: Texts = Texts { $($name: $en,)* };

        pub(crate) const VI: Texts = Texts { $($name: $vi,)* };

        #[cfg(test)]
        pub(crate) const ALL: &[(&str, &str, &str)] = &[$((stringify!($name), $en, $vi),)*];
    };
}

words! {
    task_make: "Make a video", "Tạo video";
    task_back: "Get files back", "Lấy lại file";
    task_check: "Check a video", "Kiểm tra video";
    task_places: "Many places", "Nhiều nơi";
    task_download: "Download", "Tải về";
    task_keys: "Keys", "Khóa";
    less_motion: "Less motion", "Ít chuyển động";
    other_language: "Tiếng Việt", "English";

    drop_input: "Drop a file or folder here", "Thả file hoặc thư mục vào đây";
    drop_videos: "Drop the video here, or all its parts", "Thả video vào đây, đủ mọi phần";
    drop_nothing: "Paste an address to begin", "Dán địa chỉ để bắt đầu";
    one_only: "Drop one file or one folder.", "Chỉ thả một file hoặc một thư mục.";
    drop_keys: "A public key appears here as a QR code", "Khóa công khai hiện ở đây dưới dạng mã QR";
    frame: "The frame", "Khung hình";
    first_frame: "A frame from the start of this video.", "Một khung hình ở đầu video này.";
    snail: "The snail of Pellicula, drawn in squares", "Con ốc sên của Pellicula, vẽ bằng ô vuông";
    tagline: "Files go in, a video comes out. It can be compressed again and still give every file back.", "File vào, video ra. Video bị nén lại vẫn trả đủ mọi file.";
    film: "The strip of film", "Dải phim";
    film_empty: "The video appears here as a strip of film.", "Video sẽ hiện ở đây thành một dải phim.";
    film_keys: "Move with the arrow keys", "Dùng phím mũi tên để di chuyển";
    mark_rebuilt: "Yellow with a notch: damaged and rebuilt.", "Vàng có khấc: bị hỏng, đã dựng lại.";
    mark_lost: "Cut through: lost.", "Bị cắt chéo: đã mất.";

    choose_file: "Choose a file", "Chọn file";
    choose_folder: "Choose a folder", "Chọn thư mục";
    choose_video: "Choose videos", "Chọn video";
    choose_other: "Choose others", "Chọn video khác";
    choose: "Choose", "Chọn";
    counting: "Counting the files", "Đang đếm file";
    looking: "Looking at the video", "Đang xem qua video";
    speed: "Speed", "Tốc độ";
    save_as: "Save the video as", "Lưu video thành";
    split: "Split into parts", "Chia thành nhiều phần";
    split_minutes: "Minutes in each part", "Số phút mỗi phần";
    split_note: "YouTube takes up to 12 hours in one video.", "YouTube nhận tối đa 12 giờ mỗi video.";
    single: "Single files can be taken out later", "Sau này lấy riêng từng file được";
    single_note: "Version 0.6.1 and older cannot read such a video. It starts with half a minute that tells people what it is.", "Bản 0.6.1 trở về trước không đọc được video này. Video mở đầu bằng nửa phút giới thiệu cho người xem.";
    lock_with: "Lock with", "Khóa bằng";
    unlock_with: "Unlock with", "Mở bằng";
    password: "Password", "Mật khẩu";
    password_again: "Password again", "Nhập lại mật khẩu";
    password_note: "Without the password the files are gone. Nobody can reset it.", "Mất mật khẩu là mất file. Không ai đặt lại được.";
    key: "Key", "Khóa";
    which_key: "Which key", "Khóa nào";
    another_key: "Another key file", "File khóa khác";
    no_keys: "You have no keys yet. Make one under Keys, or choose a file.", "Bạn chưa có khóa nào. Tạo ở mục Khóa, hoặc chọn một file.";
    key_password: "Password of this key", "Mật khẩu của khóa này";
    start_make: "Make the video", "Tạo video";

    put_in: "Put the files in a new folder", "Đặt file vào thư mục mới";
    start_show: "Show the files", "Xem các file";
    start_all: "Get all files", "Lấy tất cả";
    all: "All files", "Tất cả file";
    singly: "Single files can be taken out without reading the whole video.", "Lấy riêng từng file được, không cần đọc hết video.";
    looking_inside: "Looking inside also reads all of it.", "Xem bên trong cũng phải đọc hết.";
    nothing_there: "No Pellicula data was found at the start of this video.", "Không thấy dữ liệu Pellicula ở đầu video này.";

    check_note: "Reads every frame and says whether all files can still come back. No password is needed.", "Đọc mọi khung hình và cho biết còn lấy lại đủ file không. Không cần mật khẩu.";
    name_lost: "Name the files that lie in damaged places", "Nêu tên file nằm ở chỗ hỏng";
    start_check: "Check the video", "Kiểm tra video";

    address: "Address of the video", "Địa chỉ video";
    save_download: "Save it as", "Lưu thành";
    download_note: "Gets the best 1080p copy with yt-dlp, then checks it.", "Lấy bản 1080p tốt nhất bằng yt-dlp, rồi kiểm tra.";
    download_terms: "Some sites do not allow downloading or storing data in videos. Read their terms first.", "Có trang không cho tải về hoặc cất dữ liệu trong video. Hãy đọc điều khoản trước.";
    start_download: "Download and check", "Tải về và kiểm tra";

    key_name: "Name of the new key", "Tên khóa mới";
    key_lock: "Lock it with a password", "Khóa nó bằng mật khẩu";
    start_key: "Make the key", "Tạo khóa";
    keys_yours: "Your keys", "Khóa của bạn";
    keys_none: "None yet.", "Chưa có khóa nào.";
    keys_note: "A key has two halves. Give the public half to people who lock videos for you. The private half stays in the folder and opens them: if you lose it, those files are lost.", "Mỗi khóa có hai nửa. Đưa nửa công khai cho người khóa video gửi bạn. Nửa riêng tư nằm trong thư mục và dùng để mở: mất nó là mất các file đó.";
    key_is_locked: "locked with a password", "có mật khẩu";
    copy_public: "Copy the public key", "Chép khóa công khai";
    show_code: "Show as QR code", "Hiện mã QR";
    hide_code: "Hide the QR code", "Ẩn mã QR";
    open_keys: "Open the folder", "Mở thư mục";
    copied: "Copied", "Đã chép";

    way_put: "Cut", "Chia ra";
    way_back: "Bring back", "Lấy lại";
    way_care: "Look after", "Trông nom";
    places_put: "Where the parts go", "Các phần nằm ở đâu";
    places_look: "Where the parts are", "Các phần đang ở đâu";
    places_note: "A place is a folder on a USB drive, another disk, another computer, or one that a cloud program copies away.", "Một nơi là một thư mục trên USB, ổ đĩa khác, máy khác, hoặc thư mục mà chương trình đám mây tự chép đi.";
    add_place: "Add a place", "Thêm một nơi";
    take_away: "Remove", "Bỏ ra";
    enough_places: "How many places are enough", "Còn mấy nơi là đủ";
    no_password: "No password: the places together are the key", "Không mật khẩu: các nơi gộp lại chính là chìa khóa";
    no_password_needed: "No password is needed: these places together are the key.", "Không cần mật khẩu: các nơi này gộp lại là chìa khóa.";
    start_put: "Cut it over the places", "Chia ra các nơi";
    looking_places: "Looking at the places", "Đang xem các nơi";
    no_shares: "There is no part of an archive in these places.", "Các nơi này không có phần nào của kho.";
    care_note: "Reads every byte of every part. No password is needed. To replace a lost place, add a new empty folder and mend.", "Đọc từng byte của mọi phần. Không cần mật khẩu. Muốn thay một nơi đã mất, thêm một thư mục trống rồi vá.";
    start_care: "Check every byte", "Kiểm từng byte";
    start_mend: "Mend", "Vá lại";
    drop_places: "Drop the files here, then the folders", "Thả file vào đây, rồi thả các thư mục";
    drop_shares: "Drop the folders that hold the parts", "Thả các thư mục đang giữ các phần";
    bars: "Each bar is one place.", "Mỗi cột là một nơi.";
    bars_line: "Light is whole, yellow with a notch is damaged, crossed out is missing.", "Sáng là lành, vàng có khấc là hỏng, bị gạch là thiếu.";
    scattered: "It lies in every place", "Đã nằm ở mọi nơi";
    scattered_next: "Check all the places now and then. Take a drive out only when the system says it is safe.", "Thỉnh thoảng kiểm tất cả các nơi. Chỉ rút ổ khi hệ thống báo đã an toàn.";
    places_whole: "Every place is whole", "Mọi nơi đều lành";
    places_hurt: "Some places are not whole, and nothing is lost", "Có nơi không lành, nhưng chưa mất gì";
    bring_more: "These places are not enough. One more place with a whole part may bring everything back.", "Chừng này nơi không đủ. Thêm một nơi còn phần lành có thể lấy lại được hết.";
    mend_next: "Mend writes the damaged and missing parts again.", "Vá sẽ ghi lại các phần hỏng và thiếu.";
    nothing_to_mend: "There was nothing to mend.", "Không có gì phải vá.";

    stop: "Stop", "Dừng";
    cutting: "Cutting it over the places", "Đang chia ra các nơi";
    reading_places: "Reading every byte", "Đang đọc từng byte";
    mending: "Mending", "Đang vá";
    making: "Making the video", "Đang tạo video";
    listing: "Looking inside", "Đang xem bên trong";
    taking: "Getting the files", "Đang lấy file";
    checking: "Checking the video", "Đang kiểm tra";
    fetching: "Downloading", "Đang tải về";
    making_key: "Making the key", "Đang tạo khóa";
    stopping: "Stopping", "Đang dừng";
    progress: "Progress", "Tiến độ";

    another: "Do another", "Làm tiếp";
    back: "Back", "Quay lại";
    open_folder: "Open the folder", "Mở thư mục";
    made: "The video is ready", "Video đã xong";
    made_next: "Before you delete anything: upload it, download it again here, and see that the check passes.", "Trước khi xóa bất cứ gì: tải lên, tải lại về ở đây, rồi xem kiểm tra có đạt không.";
    healthy: "Every file can come back", "Lấy lại được mọi file";
    worn: "More than half of the protection is used up. Keep another copy.", "Đã dùng hơn nửa phần bảo vệ. Hãy giữ thêm một bản khác.";
    not_healthy: "Not every file can come back", "Không lấy lại đủ file";
    no_file_hit: "None of the lost places holds a file.", "Không file nào nằm ở chỗ bị mất.";
    files_unknown: "Which files are lost is not known: the list of files could not be read.", "Không biết file nào bị mất: không đọc được danh sách file.";
    name_them: "To learn which files are lost, check again and unlock the list of files.", "Muốn biết file nào mất, hãy kiểm tra lại và mở khóa danh sách file.";
    names_lost: "More files may be missing: some names could not be read either.", "Có thể còn thiếu file khác: vài tên cũng không đọc được.";
    partly: "Not everything came back", "Không lấy lại được hết";
    stopped: "Stopped", "Đã dừng";
    stopped_note: "Nothing was left behind.", "Không để lại gì.";
    failed: "That did not work", "Không thành công";
    key_made: "The key is ready", "Khóa đã xong";

    ask_close: "Stop the job and close?", "Dừng việc đang làm và đóng?";
    ask_close_note: "It is not finished. If you close now, nothing of it is kept.", "Việc chưa xong. Đóng bây giờ thì không giữ lại gì.";
    keep_working: "Keep working", "Làm tiếp";
    stop_and_close: "Stop and close", "Dừng và đóng";

    no_ffmpeg: "FFmpeg was not found", "Không tìm thấy FFmpeg";
    no_ffmpeg_note: "Without it no video can be made or read. This command installs what is missing:", "Thiếu nó thì không tạo hay đọc video được. Lệnh này cài phần còn thiếu:";
    no_yt_dlp: "yt-dlp was not found", "Không tìm thấy yt-dlp";
    no_yt_dlp_note: "Without it nothing can be downloaded. The other tasks work. This command installs what is missing:", "Thiếu nó thì không tải về được. Các việc khác vẫn chạy. Lệnh này cài phần còn thiếu:";
    copy_command: "Copy the command", "Chép lệnh";
    look_again: "Look again", "Tìm lại";
}

pub(crate) fn texts(lang: Lang) -> &'static Texts {
    match lang {
        Lang::En => &EN,
        Lang::Vi => &VI,
    }
}

fn pick(lang: Lang, en: String, vi: String) -> String {
    match lang {
        Lang::En => en,
        Lang::Vi => vi,
    }
}

pub(crate) fn missing(lang: Lang, missing: Missing) -> &'static str {
    let (en, vi) = match missing {
        Missing::Input => ("Choose a file or folder first.", "Chọn file hoặc thư mục trước."),
        Missing::Videos => ("Choose the video first.", "Chọn video trước."),
        Missing::Output => ("Say where to save it.", "Cho biết lưu ở đâu."),
        Missing::OutputExists => ("That name is taken.", "Tên này đã có."),
        Missing::Password => ("Type a password.", "Nhập mật khẩu."),
        Missing::PasswordsDiffer => ("The two passwords differ.", "Hai mật khẩu khác nhau."),
        Missing::KeyFile => ("Choose a key.", "Chọn một khóa."),
        Missing::Address => {
            ("Paste an address that starts with https://", "Dán địa chỉ bắt đầu bằng https://")
        }
        Missing::KeyName => ("Give the key a name.", "Đặt tên cho khóa."),
        Missing::KeyNameUnusable => {
            ("That name cannot be a file name.", "Tên này không đặt cho file được.")
        }
        Missing::Ticks => ("Tick at least one file.", "Đánh dấu ít nhất một file."),
        Missing::TwoPlaces => ("Add at least two places.", "Thêm ít nhất hai nơi."),
        Missing::Places => ("Add the places first.", "Thêm các nơi trước."),
        Missing::Shares => {
            ("No part of an archive was found there yet.", "Chưa thấy phần nào của kho ở đó.")
        }
    };
    if lang == Lang::Vi { vi } else { en }
}

pub(crate) fn preset(lang: Lang, preset: Preset) -> (&'static str, &'static str) {
    let en = match preset {
        Preset::Fast => ("Fast", "About 350 kB/s. Needs about 11 Mbit/s at 1080p, 21 at 720p."),
        Preset::Balanced => {
            ("Balanced", "About 88 kB/s. Needs about 2.7 Mbit/s at 1080p, 6.5 at 720p.")
        }
        Preset::Safe => ("Safe", "About 29 kB/s. Needs about 1.2 Mbit/s at 1080p, 2.7 at 720p."),
        Preset::Max => {
            ("Max", "About 700 kB/s, 60 frames a second. Needs about 24 Mbit/s at 1080p.")
        }
    };
    let vi = match preset {
        Preset::Fast => ("Nhanh", "Khoảng 350 kB/s. Cần khoảng 11 Mbit/s ở 1080p, 21 ở 720p."),
        Preset::Balanced => ("Vừa", "Khoảng 88 kB/s. Cần khoảng 2,7 Mbit/s ở 1080p, 6,5 ở 720p."),
        Preset::Safe => ("An toàn", "Khoảng 29 kB/s. Cần khoảng 1,2 Mbit/s ở 1080p, 2,7 ở 720p."),
        Preset::Max => {
            ("Tối đa", "Khoảng 700 kB/s, 60 hình mỗi giây. Cần khoảng 24 Mbit/s ở 1080p.")
        }
    };
    if lang == Lang::Vi { vi } else { en }
}

pub(crate) fn files(lang: Lang, count: u64) -> String {
    match (lang, count) {
        (Lang::En, 1) => "1 file".to_owned(),
        (Lang::En, _) => format!("{} files", grouped(lang, count)),
        (Lang::Vi, _) => format!("{} file", grouped(lang, count)),
    }
}

pub(crate) fn grouped(lang: Lang, number: u64) -> String {
    let digits = number.to_string();
    let mark = if lang == Lang::Vi { '.' } else { ',' };
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(digit);
    }
    out
}

fn frames(lang: Lang, count: u64) -> String {
    match (lang, count) {
        (Lang::En, 1) => "1 frame".to_owned(),
        (Lang::En, _) => format!("{} frames", grouped(lang, count)),
        (Lang::Vi, _) => format!("{} khung", grouped(lang, count)),
    }
}

pub(crate) fn contents(lang: Lang, contents: &Contents) -> String {
    format!("{}, {}", files(lang, contents.files), size(contents.bytes))
}

pub(crate) fn longest(lang: Lang, longest: &Longest) -> String {
    let time = duration(longest.seconds);
    let (mut en, mut vi) =
        (format!("At most {time} of video"), format!("Video dài nhiều nhất {time}"));
    if let Some(bytes) = longest.bytes {
        let bytes = size(bytes);
        en = format!("{en}, about {bytes}");
        vi = format!("{vi}, khoảng {bytes}");
    }
    if longest.videos > 1 {
        en = format!("{en}, in {} parts", longest.videos);
        vi = format!("{vi}, chia {} phần", longest.videos);
    }
    pick(lang, format!("{en}."), format!("{vi}."))
}

pub(crate) fn film_length(lang: Lang, seconds: f64, reels: usize) -> String {
    let time = clock(seconds);
    if reels > 1 {
        pick(
            lang,
            format!("{time} of video in {reels} parts."),
            format!("Video dài {time}, gồm {reels} phần."),
        )
    } else {
        pick(lang, format!("{time} of video."), format!("Video dài {time}."))
    }
}

pub(crate) fn film_written(lang: Lang, seconds: f64) -> String {
    let time = clock(seconds);
    pick(lang, format!("{time} of video written."), format!("Đã ghi {time} video."))
}

pub(crate) fn part_missing(lang: Lang, numbers: &[u32]) -> String {
    let list = numbers.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    match numbers {
        [_] => pick(
            lang,
            format!("Part {list} is missing: files that lie in it cannot come back."),
            format!("Thiếu phần {list}: file nằm trong đó không lấy lại được."),
        ),
        _ => pick(
            lang,
            format!("Parts {list} are missing: files that lie in them cannot come back."),
            format!("Thiếu các phần {list}: file nằm trong đó không lấy lại được."),
        ),
    }
}

pub(crate) enum Stretch {
    Unread,
    Partly,
    Read,
    Rebuilt(u64),
    Lost(u64),
    Missing,
}

pub(crate) fn stretch(
    lang: Lang,
    part: Option<u32>,
    from: Place,
    to: Place,
    state: &Stretch,
    names: &[&str],
) -> String {
    let part_name = |n: u32| pick(lang, format!("Part {n}"), format!("Phần {n}"));
    if let Stretch::Missing = state {
        let name = part.map(part_name).unwrap_or_default();
        return pick(lang, format!("{name} is missing."), format!("{name} bị thiếu."));
    }
    let time = format!("{} \u{2013} {}", clock(from.seconds), clock(to.seconds));
    let time = part.map_or_else(|| time.clone(), |n| format!("{}, {time}", part_name(n)));
    let what = match state {
        Stretch::Unread => pick(lang, "not read".into(), "chưa đọc".into()),
        Stretch::Partly => pick(lang, "read in part".into(), "đọc một phần".into()),
        Stretch::Read => pick(lang, "read".into(), "đã đọc".into()),
        Stretch::Rebuilt(n) => pick(
            lang,
            format!("{} damaged and rebuilt", frames(lang, *n)),
            format!("{} hỏng, đã dựng lại", frames(lang, *n)),
        ),
        Stretch::Lost(n) => {
            pick(lang, format!("{} lost", frames(lang, *n)), format!("mất {}", frames(lang, *n)))
        }
        Stretch::Missing => String::new(),
    };
    let mut said = format!("{time}: {what}.");
    if !names.is_empty() {
        let shown = names.iter().take(3).copied().collect::<Vec<_>>().join(", ");
        let more = names.len().saturating_sub(3);
        let rest = match more {
            0 => String::new(),
            _ => pick(lang, format!(" and {more} more"), format!(" và {more} file nữa")),
        };
        said = pick(
            lang,
            format!("{said} Here lies {shown}{rest}."),
            format!("{said} Ở đây có {shown}{rest}."),
        );
    }
    said
}

pub(crate) fn and_more(lang: Lang, count: usize) -> String {
    pick(lang, format!("and {count} more"), format!("và {count} mục nữa"))
}

pub(crate) fn seen_bits(lang: Lang, name: &str) -> String {
    pick(
        lang,
        format!("The first bytes of {name}. Each square is one bit."),
        format!("Những byte đầu của {name}. Mỗi ô là một bit."),
    )
}

pub(crate) fn seen_frame(lang: Lang, number: u64, is_writing: bool) -> String {
    let number = grouped(lang, number);
    if is_writing {
        pick(
            lang,
            format!("Frame {number}, as it is written. Locked data looks like noise."),
            format!("Khung {number}, đúng lúc đang ghi. Dữ liệu đã khóa trông như nhiễu."),
        )
    } else {
        pick(
            lang,
            format!("Frame {number}, as it is read."),
            format!("Khung {number}, đúng lúc đang đọc."),
        )
    }
}

pub(crate) fn seen_last(lang: Lang, number: u64) -> String {
    let number = grouped(lang, number);
    pick(
        lang,
        format!("Frame {number}, the last one seen."),
        format!("Khung {number}, khung cuối đã thấy."),
    )
}

pub(crate) fn seen_code(lang: Lang, name: &str) -> String {
    pick(lang, format!("The public key of {name}."), format!("Khóa công khai của {name}."))
}

pub(crate) fn must_read_all(lang: Lang, seconds: f64) -> String {
    let time = clock(seconds);
    pick(
        lang,
        format!("To take out anything, all {time} of this video must be read."),
        format!("Muốn lấy gì cũng phải đọc hết {time} của video này."),
    )
}

pub(crate) fn left(lang: Lang, seconds: u64) -> String {
    let time = duration(seconds);
    pick(lang, format!("{time} left"), format!("còn {time}"))
}

pub(crate) fn take_some(lang: Lang, count: u64, bytes: u64) -> String {
    pick(
        lang,
        format!("Get {}, {}", files(lang, count), size(bytes)),
        format!("Lấy {}, {}", files(lang, count), size(bytes)),
    )
}

pub(crate) fn encoded(lang: Lang, done: &Encoded) -> String {
    let (count, bytes, time) = (files(lang, done.files), size(done.bytes), duration(done.seconds));
    pick(
        lang,
        format!("{count}, {bytes}, in {time} of video."),
        format!("{count}, {bytes}, trong {time} video."),
    )
}

pub(crate) fn skipped(lang: Lang, count: usize) -> String {
    pick(
        lang,
        format!("{count} left out because they are links or devices, not files."),
        format!("Bỏ qua {count} mục vì là liên kết hoặc thiết bị, không phải file."),
    )
}

pub(crate) fn recovered(lang: Lang, found: &Recovered) -> String {
    let lost = u64::try_from(found.damaged.len()).unwrap_or(u64::MAX);
    let all = found.files.saturating_add(lost);
    let of = |n| grouped(lang, n);
    if lost > 0 {
        pick(
            lang,
            format!("{} of {} came back", of(found.files), files(lang, all)),
            format!("Lấy lại được {} trong {}", of(found.files), files(lang, all)),
        )
    } else if found.names_lost {
        texts(lang).partly.to_owned()
    } else if all == 1 {
        pick(lang, "The file is back".into(), "Đã lấy lại file".into())
    } else {
        pick(
            lang,
            format!("All {} are back", files(lang, all)),
            format!("Đã lấy lại đủ {}", files(lang, all)),
        )
    }
}

pub(crate) fn damaged_file(lang: Lang, file: &Damaged) -> String {
    let bytes = size(file.size);
    match (&file.at, lang) {
        (Some(at), Lang::En) => format!("{bytes}, {at}"),
        (Some(at), Lang::Vi) => format!("{bytes}, {}", place_in_vietnamese(at)),
        (None, _) => bytes,
    }
}

fn place_in_vietnamese(at: &str) -> String {
    at.replace("lost at ", "mất ở ")
        .replace(" of the video", " trong video")
        .replace(" of volume ", " của phần ")
        .replace("in volume ", "nằm ở phần ")
        .replace(", which is missing", " bị thiếu")
        .replace("in one of the missing volumes ", "nằm ở một trong các phần bị thiếu ")
}

pub(crate) fn saved_in(lang: Lang, bytes: u64, folder: &Path) -> String {
    let (bytes, folder) = (size(bytes), folder.display());
    pick(lang, format!("{bytes} saved in {folder}"), format!("Đã lưu {bytes} vào {folder}"))
}

pub(crate) fn could_not_save(lang: Lang, count: usize) -> String {
    match count {
        1 => pick(
            lang,
            "This file is damaged and was not saved:".into(),
            "File này bị hỏng nên không lưu:".into(),
        ),
        _ => pick(
            lang,
            format!("These {count} files are damaged and were not saved:"),
            format!("{count} file này bị hỏng nên không lưu:"),
        ),
    }
}

pub(crate) fn lie_in_loss(lang: Lang, count: usize) -> String {
    match count {
        1 => pick(lang, "This file is lost:".into(), "File này đã mất:".into()),
        _ => pick(lang, format!("These {count} files are lost:"), format!("{count} file đã mất:")),
    }
}

pub(crate) fn beyond_repair(lang: Lang, count: u64) -> String {
    pick(
        lang,
        format!("{} cannot be rebuilt.", frames(lang, count)),
        format!("{} không dựng lại được.", frames(lang, count)),
    )
}

pub(crate) fn health(lang: Lang, health: &Health) -> String {
    let stats = &health.stats;
    let spare = u32::from(stats.group_parity).saturating_sub(stats.worst_group_missing);
    let hurt = stats
        .rebuilt_frames
        .max(stats.bad_frames + stats.unreadable_headers)
        .max(u64::from(stats.worst_group_missing));
    let (spare, all) = (frames(lang, u64::from(spare)), frames(lang, stats.video_frames));
    if hurt == 0 {
        pick(
            lang,
            format!("All {all} read cleanly. Any group of frames can still lose {spare}."),
            format!("Đọc sạch cả {all}. Mỗi nhóm khung còn chịu mất được {spare}."),
        )
    } else {
        let hurt = frames(lang, hurt);
        pick(
            lang,
            format!(
                "{hurt} of {} damaged and rebuilt. Any group of frames can still lose {spare}.",
                grouped(lang, stats.video_frames)
            ),
            format!(
                "{hurt} trên {} bị hỏng và đã dựng lại. Mỗi nhóm khung còn chịu mất được {spare}.",
                grouped(lang, stats.video_frames)
            ),
        )
    }
}

pub(crate) fn one_drive(lang: Lang, a: &Path, b: &Path) -> String {
    let (a, b) = (a.display(), b.display());
    pick(
        lang,
        format!(
            "{a} and {b} are on one drive. If it fails, both are gone, unless a cloud program copies one of them away."
        ),
        format!(
            "{a} và {b} nằm chung một ổ. Ổ hỏng là mất cả hai, trừ khi có chương trình đám mây chép đi."
        ),
    )
}

pub(crate) fn may_lose(lang: Lang, need: usize, total: usize) -> String {
    let lose = total.saturating_sub(need);
    pick(
        lang,
        format!("Any {need} of the {total} bring everything back: {lose} may be lost."),
        format!("Bất kỳ {need} trong {total} nơi là lấy lại đủ: mất {lose} nơi vẫn không sao."),
    )
}

pub(crate) fn who_can_open(lang: Lang, need: usize) -> String {
    pick(
        lang,
        format!("Whoever holds {need} of the places can open it. Fewer show nothing."),
        format!("Ai cầm {need} nơi thì mở được. Ít hơn thì không thấy gì."),
    )
}

pub(crate) fn each_place(lang: Lang, bytes: u64) -> String {
    let bytes = size(bytes);
    pick(
        lang,
        format!("About {bytes} in each place, before packing."),
        format!("Khoảng {bytes} ở mỗi nơi, khi chưa nén."),
    )
}

pub(crate) fn not_reached(lang: Lang, place: &Path) -> String {
    let place = place.display();
    pick(lang, format!("{place} cannot be reached."), format!("Không vào được {place}."))
}

pub(crate) fn not_a_share(lang: Lang, path: &Path) -> String {
    let path = path.display();
    pick(lang, format!("{path} cannot be read as a part."), format!("Không đọc được {path}."))
}

pub(crate) fn archive(lang: Lang, head: &Head, here: usize) -> String {
    let (name, day, need, total) = (head.name(), head.day(), head.need, head.total);
    pick(
        lang,
        format!("Archive {name} of {day}: {here} of {total} parts are here, {need} are enough."),
        format!("Kho {name} ngày {day}: có {here} trong {total} phần, đủ {need} là lấy lại được."),
    )
}

pub(crate) fn scattered(lang: Lang, made: &Scattered) -> String {
    let (count, bytes) = (files(lang, made.files), size(made.bytes));
    let (need, total, each) = (made.head.need, made.head.total, size(made.head.file_len()));
    pick(
        lang,
        format!("{count}, {bytes}, in {total} parts of {each}. Any {need} bring everything back."),
        format!("{count}, {bytes}, chia {total} phần, mỗi phần {each}. Có {need} phần là đủ."),
    )
}

pub(crate) fn came_back(lang: Lang, count: u64, lost: usize) -> String {
    let all = count.saturating_add(u64::try_from(lost).unwrap_or(u64::MAX));
    match (lost, count) {
        (0, 1) => pick(lang, "The file is back".into(), "Đã lấy lại file".into()),
        (0, _) => pick(
            lang,
            format!("All {} are back", files(lang, all)),
            format!("Đã lấy lại đủ {}", files(lang, all)),
        ),
        _ => pick(
            lang,
            format!("{} of {} came back", grouped(lang, count), files(lang, all)),
            format!("Lấy lại được {} trong {}", grouped(lang, count), files(lang, all)),
        ),
    }
}

pub(crate) fn can_lose(lang: Lang, count: usize) -> String {
    match count {
        0 => pick(
            lang,
            "Everything can come back, but no other place may be lost.".into(),
            "Vẫn lấy lại được hết, nhưng không được mất thêm nơi nào.".into(),
        ),
        1 => pick(
            lang,
            "Everything can come back, even if one more place is lost.".into(),
            "Lấy lại được hết, kể cả khi mất thêm một nơi.".into(),
        ),
        _ => pick(
            lang,
            format!("Everything can come back, even if {count} more places are lost."),
            format!("Lấy lại được hết, kể cả khi mất thêm {count} nơi."),
        ),
    }
}

pub(crate) fn share_number(lang: Lang, share: usize) -> String {
    let number = share + 1;
    pick(lang, format!("Part {number}"), format!("Phần {number}"))
}

pub(crate) fn share_state(lang: Lang, state: &ShareState, stretches: u64) -> String {
    if state.path.is_none() {
        return pick(lang, "missing".into(), "bị thiếu".into());
    }
    let number = share_number(lang, state.share);
    let what = if state.is_whole() {
        pick(lang, "whole".into(), "lành".into())
    } else if state.damaged > 0 {
        let (hurt, all) = (grouped(lang, state.damaged), grouped(lang, stretches));
        pick(
            lang,
            format!("damaged in {hurt} of {all} stretches"),
            format!("hỏng {hurt} trong {all} đoạn"),
        )
    } else {
        pick(lang, "damaged at its beginning or end".into(), "hỏng ở phần đầu hoặc cuối".into())
    };
    format!("{number}: {what}")
}

pub(crate) fn mended(lang: Lang, count: usize) -> String {
    match count {
        0 => pick(lang, "Nothing was written".into(), "Chưa ghi gì".into()),
        1 => pick(lang, "One part is whole again".into(), "1 phần đã lành lại".into()),
        _ => pick(
            lang,
            format!("{count} parts are whole again"),
            format!("{count} phần đã lành lại"),
        ),
    }
}

pub(crate) fn still_missing(lang: Lang, count: usize) -> String {
    match count {
        1 => pick(
            lang,
            "One part is still missing. Add a new folder for it and mend again.".into(),
            "Còn thiếu một phần. Thêm một thư mục mới cho nó rồi vá lại.".into(),
        ),
        _ => pick(
            lang,
            format!("{count} parts are still missing. Add a new folder for each and mend again."),
            format!("Còn thiếu {count} phần. Thêm cho mỗi phần một thư mục mới rồi vá lại."),
        ),
    }
}

pub(crate) fn why(lang: Lang, reason: Reason, with_key: bool) -> Option<&'static str> {
    let (en, vi) = match reason {
        Reason::Stopped | Reason::Other => return None,
        Reason::WrongKey if with_key => ("This key does not open it.", "Khóa này không mở được."),
        Reason::WrongKey => ("This password does not open it.", "Mật khẩu này không mở được."),
        Reason::KeyIsLocked => ("Type the password of this key.", "Nhập mật khẩu của khóa này."),
        Reason::NotOurs => (
            "No Pellicula data was found. It may be another video, or a copy that is too small or compressed too hard.",
            "Không thấy dữ liệu Pellicula. Có thể đây là video khác, hoặc bản sao quá nhỏ hay bị nén quá mạnh.",
        ),
        Reason::Damaged => (
            "Too much of the video is damaged. Try another copy, in a larger picture size.",
            "Video hỏng quá nhiều. Thử bản khác có khung hình lớn hơn.",
        ),
        Reason::CutShort => ("The end of the video is missing.", "Video bị thiếu phần cuối."),
        Reason::NoRoom => {
            ("There is not enough free space on the disk.", "Ổ đĩa không còn đủ chỗ trống.")
        }
        Reason::NotAllowed => (
            "The system does not allow access to that place.",
            "Hệ thống không cho truy cập chỗ đó.",
        ),
    };
    Some(if lang == Lang::Vi { vi } else { en })
}

#[cfg(test)]
mod tests {
    use pellicula::ops::DecodeStats;

    use super::*;

    const BOTH: [Lang; 2] = [Lang::En, Lang::Vi];

    #[test]
    fn every_sentence_is_there_in_both_languages_and_plain() {
        for (name, en, vi) in ALL {
            assert_ne!(en, vi, "{name}");
            for text in [en, vi] {
                assert!(!text.is_empty() && text.trim() == *text, "{name}");
                assert_ne!(*text, text.to_uppercase(), "{name}");
                assert!(!text.contains('!') && !text.contains('\u{2014}'), "{name}");
            }
        }
        let reasons = [
            Missing::Input,
            Missing::Videos,
            Missing::Output,
            Missing::OutputExists,
            Missing::Password,
            Missing::PasswordsDiffer,
            Missing::KeyFile,
            Missing::Address,
            Missing::KeyName,
            Missing::KeyNameUnusable,
            Missing::Ticks,
            Missing::TwoPlaces,
            Missing::Places,
            Missing::Shares,
        ];
        for reason in reasons {
            assert_ne!(missing(Lang::En, reason), missing(Lang::Vi, reason));
        }
        for speed in [Preset::Fast, Preset::Balanced, Preset::Safe, Preset::Max] {
            assert_ne!(preset(Lang::En, speed), preset(Lang::Vi, speed));
        }
    }

    #[test]
    fn numbers_and_plurals_read_naturally() {
        assert_eq!(files(Lang::En, 1), "1 file");
        assert_eq!(files(Lang::En, 5000), "5,000 files");
        assert_eq!(files(Lang::Vi, 5000), "5.000 file");
        assert_eq!(grouped(Lang::En, 999), "999");
        assert_eq!(grouped(Lang::En, 1_234_567), "1,234,567");
        let most = Longest { seconds: 65, videos: 2, bytes: Some(2 << 20) };
        assert_eq!(longest(Lang::En, &most), "At most 1:05 of video, about 2.0 MB, in 2 parts.");
        assert_eq!(part_missing(Lang::En, &[2]).split(':').next(), Some("Part 2 is missing"));
        assert_eq!(
            part_missing(Lang::En, &[2, 4]).split(':').next(),
            Some("Parts 2, 4 are missing")
        );
    }

    #[test]
    fn a_result_that_is_not_everything_does_not_say_all() {
        let lost = |path: &str| Damaged {
            path: path.to_owned(),
            size: 2048,
            at: Some("lost at 0:00:12 of volume 2".to_owned()),
        };
        let mut found = Recovered {
            files: 10,
            bytes: 1,
            stats: DecodeStats::default(),
            listed_frames: None,
            damaged: vec![lost("a"), lost("b")],
            names_lost: false,
        };
        assert_eq!(recovered(Lang::En, &found), "10 of 12 files came back");
        assert_eq!(recovered(Lang::Vi, &found), "Lấy lại được 10 trong 12 file");
        assert_eq!(damaged_file(Lang::Vi, &found.damaged[0]), "2.0 KB, mất ở 0:00:12 của phần 2");
        found.damaged.clear();
        assert_eq!(recovered(Lang::En, &found), "All 10 files are back");
        found.names_lost = true;
        for lang in BOTH {
            assert_eq!(recovered(lang, &found), texts(lang).partly);
        }
    }

    #[test]
    fn a_stretch_of_film_says_its_time_its_state_and_what_lies_there() {
        let at = |seconds| Place { reel: 0, seconds };
        let names = ["a", "b", "c", "d", "e"];
        let said = stretch(Lang::En, Some(2), at(12.0), at(20.0), &Stretch::Rebuilt(3), &names);
        assert_eq!(
            said,
            "Part 2, 0:12 \u{2013} 0:20: 3 frames damaged and rebuilt. Here lies a, b, c and 2 more."
        );
        let gone = stretch(Lang::Vi, Some(3), at(0.0), at(0.0), &Stretch::Missing, &[]);
        assert_eq!(gone, "Phần 3 bị thiếu.");
    }

    #[test]
    fn a_checked_video_says_what_was_damaged_and_what_is_left() {
        let of = |rebuilt, missing| Health {
            bytes: 1,
            stats: DecodeStats {
                video_frames: 9000,
                rebuilt_frames: rebuilt,
                group_parity: 32,
                worst_group_missing: missing,
                ..DecodeStats::default()
            },
        };
        assert!(health(Lang::En, &of(0, 0)).starts_with("All 9,000 frames read cleanly"));
        assert!(health(Lang::En, &of(4, 3)).starts_with("4 frames of 9,000 damaged and rebuilt"));
        assert!(health(Lang::Vi, &of(4, 3)).ends_with("chịu mất được 29 khung."));
        assert_ne!(why(Lang::En, Reason::WrongKey, true), why(Lang::En, Reason::WrongKey, false));
        assert!(why(Lang::En, Reason::Other, true).is_none());
    }
}
