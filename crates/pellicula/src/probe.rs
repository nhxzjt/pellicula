//! How many frames a video has, asked of `ffprobe` so progress can be shown.
//! Only an estimate: any failure just means progress is unknown.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Stdio;

use crate::ffmpeg::FORMATS;
use crate::sandbox::{self, Grant};

/// `ffprobe` next to the FFmpeg program in use.
pub(crate) fn ffprobe_for(ffmpeg: &OsStr) -> OsString {
    let path = Path::new(ffmpeg);
    match path.file_name().and_then(OsStr::to_str) {
        Some(name) if name.contains("ffmpeg") => {
            path.with_file_name(name.replacen("ffmpeg", "ffprobe", 1)).into_os_string()
        }
        _ => OsString::from("ffprobe"),
    }
}

/// Estimated number of video frames in `input`.
pub(crate) fn frame_count(ffmpeg: &OsStr, input: &Path) -> Option<u64> {
    let program = ffprobe_for(ffmpeg);
    let (mut cmd, _hold) = sandbox::command(&program, &Grant::Read(input)).ok()?;
    let mut url = OsString::from("file:");
    url.push(std::path::absolute(input).unwrap_or_else(|_| input.to_owned()));
    cmd.args(["-v", "error", "-protocol_whitelist", "file"])
        .args(["-format_whitelist", FORMATS, "-select_streams", "v:0"])
        .args(["-show_entries", "stream=nb_frames,avg_frame_rate:format=duration"])
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// Duration in seconds and frame rate of `input`, if its container says.
pub(crate) fn timing(ffmpeg: &OsStr, input: &Path) -> Option<(f64, f64)> {
    let program = ffprobe_for(ffmpeg);
    let (mut cmd, _hold) = sandbox::command(&program, &Grant::Read(input)).ok()?;
    let mut url = OsString::from("file:");
    url.push(std::path::absolute(input).unwrap_or_else(|_| input.to_owned()));
    cmd.args(["-v", "error", "-protocol_whitelist", "file"])
        .args(["-format_whitelist", FORMATS, "-select_streams", "v:0"])
        .args(["-show_entries", "stream=avg_frame_rate,duration:format=duration,format_name"])
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_timing(&String::from_utf8_lossy(&out.stdout))
}

/// The time in seconds of video frame number `index` (from 0, in the order shown), from the
/// times of the packets of the first frames: no picture is decoded. Counted from the first frame.
pub(crate) fn time_of_frame(ffmpeg: &OsStr, input: &Path, index: u64) -> Option<f64> {
    let program = ffprobe_for(ffmpeg);
    let (mut cmd, _hold) = sandbox::command(&program, &Grant::Read(input)).ok()?;
    let mut url = OsString::from("file:");
    url.push(std::path::absolute(input).unwrap_or_else(|_| input.to_owned()));
    // some packets more than the frames wanted: a frame shown early can come later in the file
    cmd.args(["-v", "error", "-protocol_whitelist", "file"])
        .args(["-format_whitelist", FORMATS, "-select_streams", "v:0"])
        .args(["-show_entries", "packet=pts_time", "-of", "csv=p=0"])
        .arg("-read_intervals")
        .arg(format!("%+#{}", index.checked_add(32)?))
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let mut times: Vec<f64> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<f64>().ok())
        .filter(|t| t.is_finite())
        .collect();
    times.sort_by(f64::total_cmp);
    let first = *times.first()?;
    // the frames that are known to be all there: not the last few, whose neighbours may be missing
    let at = usize::try_from(index).ok()?;
    (at + 16 < times.len()).then(|| times[at] - first)
}

fn parse_timing(text: &str) -> Option<(f64, f64)> {
    let numbers = |key: &str| -> Vec<&str> {
        text.lines()
            .filter_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
            .collect()
    };
    let has_no_index = numbers("format_name").contains(&"mpegts");
    if has_no_index {
        return None;
    }
    let (num, den) = numbers("avg_frame_rate").first()?.split_once('/')?;
    let fps = num.parse::<f64>().ok()? / den.parse::<f64>().ok()?.max(1.0);
    let duration = numbers("duration").iter().find_map(|d| d.parse::<f64>().ok())?;
    (fps.is_finite() && fps > 0.0 && duration.is_finite() && duration > 0.0)
        .then_some((duration, fps))
}

fn parse(text: &str) -> Option<u64> {
    let field = |key: &str| {
        text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')).map(str::trim)
    };
    if let Some(frames) = field("nb_frames").and_then(|n| n.parse::<u64>().ok()) {
        return Some(frames).filter(|&n| n > 0);
    }
    // No frame count in the container: duration times frame rate.
    let (num, den) = field("avg_frame_rate")?.split_once('/')?;
    let (num, den): (u64, u64) = (num.parse().ok()?, den.parse().ok()?);
    let (whole, part) = field("duration")?.split_once('.').unwrap_or((field("duration")?, ""));
    let micros: String = part.chars().chain(std::iter::repeat('0')).take(6).collect();
    let micros = whole.parse::<u64>().ok()? * 1_000_000 + micros.parse::<u64>().ok()?;
    let frames = u128::from(micros) * u128::from(num) / (u128::from(den.max(1)) * 1_000_000);
    u64::try_from(frames).ok().filter(|&n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_is_the_duration_and_the_frame_rate() {
        assert_eq!(
            parse_timing("avg_frame_rate=30/1\nduration=2.5\nduration=2.6\n"),
            Some((2.5, 30.0))
        );
        assert_eq!(parse_timing("avg_frame_rate=0/0\nduration=N/A\n"), None);
        assert_eq!(parse_timing(""), None);
        let stream = "avg_frame_rate=30/1\nduration=2.5\nformat_name=";
        assert_eq!(parse_timing(&format!("{stream}mov,mp4,m4a,3gp,3g2,mj2")), Some((2.5, 30.0)));
        assert_eq!(parse_timing(&format!("{stream}mpegts")), None);
    }

    #[test]
    fn the_frame_count_comes_from_the_container_or_from_duration_and_rate() {
        assert_eq!(parse("avg_frame_rate=30/1\nnb_frames=55\nduration=1.833333\n"), Some(55));
        assert_eq!(parse("avg_frame_rate=30/1\nnb_frames=N/A\nduration=2.5\n"), Some(75));
        assert_eq!(parse("avg_frame_rate=30000/1001\nnb_frames=N/A\nduration=10\n"), Some(299));
        assert_eq!(parse("avg_frame_rate=0/0\nnb_frames=N/A\nduration=N/A\n"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn ffprobe_is_looked_for_beside_ffmpeg() {
        assert_eq!(ffprobe_for(OsStr::new("ffmpeg")), OsString::from("ffprobe"));
        let beside = ffprobe_for(OsStr::new("/opt/bin/ffmpeg.exe"));
        assert_eq!(Path::new(&beside), Path::new("/opt/bin/ffprobe.exe"));
        assert_eq!(ffprobe_for(OsStr::new("/usr/bin/avconv")), OsString::from("ffprobe"));
    }
}
