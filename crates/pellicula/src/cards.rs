//! The two cards at the start of every volume of a format 2 video (FORMAT-2.md, chapter 8):
//! pictures of text for a person who finds the video and does not know the program. They have no
//! header and are no frames of the stream; a reader passes over them.
//!
//! The letters are `DejaVu` Sans Mono Bold, drawn once into `assets/card-font.bin` by
//! `tools/leader/make_font.py` (Bitstream Vera licence, `assets/LICENSE-DejaVu.txt`). The program
//! draws the cards from that file and uses no font of the computer and no font library.

use pellicula_codec::FRAME_LEN;

const FONT: &[u8] = include_bytes!("../assets/card-font.bin");
const WIDTH: usize = 1920;
const HEIGHT: usize = 1080;
const PAPER: u8 = 235;
const INK: u8 = 16;
const LEFT: usize = 110;
const TOP: usize = 60;
const BIG: u8 = 130;
const SMALL: u8 = 64;

/// Seconds each of the three cards is shown.
pub(crate) const SHOWN: [u32; 3] = [5, 10, 10];

struct Glyph {
    size: u8,
    ch: u8,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    grey: Vec<u8>,
}

struct Alphabet {
    glyphs: Vec<Glyph>,
    /// Width of one letter in hundredths of a pixel, for the two sizes.
    advance: [u32; 2],
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]))
}

fn alphabet() -> Option<Alphabet> {
    let raw = lz4_flex::block::decompress_size_prepended(FONT).ok()?;
    let count = usize::from(le16(&raw, 0)?);
    let mut at = 2;
    let mut glyphs = Vec::with_capacity(count);
    for _ in 0..count {
        let head = raw.get(at..at + 10)?;
        let (w, h) = (usize::from(le16(head, 6)?), usize::from(le16(head, 8)?));
        let grey = raw.get(at + 10..at + 10 + w * h)?.to_vec();
        glyphs.push(Glyph {
            size: head[0],
            ch: head[1],
            x: i32::from(i16::from_le_bytes([head[2], head[3]])),
            y: i32::from(i16::from_le_bytes([head[4], head[5]])),
            w,
            h,
            grey,
        });
        at += 10 + w * h;
    }
    let advance = [u32::from(le16(&raw, at)?), u32::from(le16(&raw, at + 2)?)];
    Some(Alphabet { glyphs, advance })
}

/// One card: lines of text, each with the size it is drawn at.
fn draw(alphabet: &Alphabet, lines: &[(&str, u8)]) -> Vec<u8> {
    let mut luma = vec![PAPER; WIDTH * HEIGHT];
    let mut y = TOP;
    for &(text, size) in lines {
        let advance = alphabet.advance[usize::from(size == BIG)];
        for (i, ch) in text.bytes().enumerate() {
            let Some(glyph) = alphabet.glyphs.iter().find(|g| g.size == size && g.ch == ch) else {
                continue;
            };
            let step = (u64::try_from(i).unwrap_or(0) * u64::from(advance) + 50) / 100;
            let origin = i64::try_from(LEFT).unwrap_or(0) + i64::try_from(step).unwrap_or(0);
            let top = i64::try_from(y).unwrap_or(0);
            for row in 0..glyph.h {
                for col in 0..glyph.w {
                    let cover = u32::from(glyph.grey[row * glyph.w + col]);
                    let px = origin + i64::from(glyph.x) + i64::try_from(col).unwrap_or(0);
                    let py = top + i64::from(glyph.y) + i64::try_from(row).unwrap_or(0);
                    if let (Ok(px), Ok(py)) = (usize::try_from(px), usize::try_from(py)) {
                        if px < WIDTH && py < HEIGHT {
                            let at = &mut luma[py * WIDTH + px];
                            let back = u32::from(*at);
                            // ink over paper: more cover, darker (never lighter than what is there)
                            let ink = back - back.saturating_sub(u32::from(INK)) * cover / 255;
                            *at = (*at).min(u8::try_from(ink).unwrap_or(PAPER));
                        }
                    }
                }
            }
        }
        y += usize::from(size) * 132 / 100;
    }
    luma
}

/// The cards, each as a luma picture of the size of a frame and the seconds it is shown. `version`
/// is the number a reader needs ("0.7"); `pictures` is how many pictures carry the text.
pub(crate) fn cards(version: &str, pictures: usize) -> Vec<(Vec<u8>, u32)> {
    let Some(alphabet) = alphabet() else { return Vec::new() };
    let need = format!("Pellicula {version} or newer and your key:");
    let first: [(&str, u8); 13] = [
        ("PELLICULA", BIG),
        ("Encrypted files are stored in this film.", SMALL),
        ("It is data, not a film to watch.", SMALL),
        ("Format 2. Do not edit or re-compress it.", SMALL),
        ("", 18),
        ("To get the files back you need", SMALL),
        (&need, SMALL),
        ("  pellicula decode FILE.mp4 FOLDER", SMALL),
        ("", 18),
        ("pellicula.nhaajt.com", SMALL),
        ("github.com/nhxzjt/pellicula", SMALL),
        ("", 18),
        ("Next: how to read it.", SMALL),
    ];
    let seconds = SHOWN.iter().sum::<u32>();
    let lines = [
        "Part 1 of 2: where the text is.".to_owned(),
        "Scale the film to 1920x1080, grey.".to_owned(),
        format!("These cards last {seconds} s ({} frames at", seconds * 30),
        format!("30 per second). Then come {pictures} pictures,"),
        "each shown for 3 frames: read any one.".to_owned(),
        format!("The first {} carry the text; the", pictures / 2),
        format!("other {} are repair: skip them.", pictures / 2),
        "In a picture skip 24 pixels at top and".to_owned(),
        "bottom. Then 64 rows of 16x16 squares,".to_owned(),
        "120 per row. Bright = 1, dark = 0.".to_owned(),
    ];
    let second: Vec<(&str, u8)> = std::iter::once(("HOW TO READ IT", BIG))
        .chain(lines.iter().map(|l| (l.as_str(), SMALL)))
        .collect();
    let carry = format!("Join the {} pictures. The text ends", pictures / 2);
    let third: Vec<(&str, u8)> = [
        ("HOW TO READ IT", BIG),
        ("Part 2 of 2: from squares to text.", SMALL),
        ("Read row by row, left to right. 8", SMALL),
        ("squares make a byte, the first is the", SMALL),
        ("high bit: 960 bytes a picture. Lay them", SMALL),
        ("in rows of 3. Down each of the 3 columns", SMALL),
        ("take the first 223; join the 3 pieces:", SMALL),
        ("669 bytes. The last 4 are a CRC-32C", SMALL),
        ("check: drop them; 665 bytes are text.", SMALL),
        (&carry, SMALL),
        ("at the line END.", SMALL),
    ]
    .to_vec();
    debug_assert_eq!(FRAME_LEN, WIDTH * HEIGHT);
    vec![
        (draw(&alphabet, &first), SHOWN[0]),
        (draw(&alphabet, &second), SHOWN[1]),
        (draw(&alphabet, &third), SHOWN[2]),
    ]
}

/// Video frames between two key frames that x264 puts when it is not told otherwise.
const KEY_DISTANCE: u32 = 250;

/// Everything a volume begins with, in order: each picture and how many video frames it is
/// shown for. The two cards, then the description of the format.
///
/// # Errors
///
/// The description cannot be drawn.
pub(crate) fn leader(fps: u8) -> anyhow::Result<Vec<(Vec<u8>, u32)>> {
    let described = pellicula_codec::description_frames(pellicula_codec::FORMAT_CARD)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut shown: Vec<(Vec<u8>, u32)> = cards(pellicula_codec::READER_VERSION, described.len())
        .into_iter()
        .map(|(luma, seconds)| (luma, seconds * u32::from(fps)))
        .collect();
    shown.extend(described.into_iter().map(|luma| (luma, u32::from(pellicula_codec::CARD_HOLD))));
    // The description lasts 250 video frames, the key-frame distance x264 uses unless told
    // otherwise, so that a re-encode which puts a key frame where the cards change to the
    // description puts the next one on the first body frame. A body that does not begin on a
    // key frame came out with 40 % of its frames unreadable at 720p and 7 Mbit/s (PROOFS.md).
    let used: u32 = shown.iter().skip(3).map(|(_, n)| n).sum();
    if let Some(last) = shown.last_mut() {
        last.1 += KEY_DISTANCE.saturating_sub(used);
    }
    Ok(shown)
}

pub(crate) fn leader_frames(fps: u8) -> u64 {
    let cards = u64::from(pellicula_codec::CARDS_SECONDS) * u64::from(fps);
    cards + u64::from(KEY_DISTANCE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leader_is_as_long_as_it_is_said_to_be() {
        for fps in [30, 60] {
            let shown: u32 = leader(fps).unwrap().iter().map(|(_, n)| n).sum();
            assert_eq!(u64::from(shown), leader_frames(fps));
        }
    }

    #[test]
    fn the_cards_last_as_long_as_the_format_says() {
        assert_eq!(SHOWN.iter().sum::<u32>(), pellicula_codec::CARDS_SECONDS);
    }
}
