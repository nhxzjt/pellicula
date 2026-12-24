//! Drawing bits as grey cells and reading them back.

use pellicula_format::header::{self, Header};
use pellicula_format::header2::Header2;
use pellicula_format::layout::{HEADER_BAND, HEADER_CELL, HEADER_COLS, HEIGHT, WIDTH};
use pellicula_format::{FrameError, Layout, frame};

/// Bytes in one luma frame.
pub const FRAME_LEN: usize = WIDTH * HEIGHT;

/// Luma of a cell holding a 0 bit.
const DARK: u8 = 24;
/// Luma of a cell holding a 1 bit.
const BRIGHT: u8 = 232;
/// Luma of pixels that carry nothing.
const FILL: u8 = 128;

const HEADER_BITS: usize = header::ENCODED_LEN * 8;

fn bits(bytes: &[u8]) -> impl Iterator<Item = bool> + '_ {
    bytes.iter().flat_map(|&byte| (0..8).rev().map(move |shift| byte >> shift & 1 == 1))
}

/// Draw `rows` rows of square cells starting at pixel row `top`. Cells past
/// the end of `data` alternate, so that unused area stays easy to threshold.
fn draw(luma: &mut [u8], top: usize, cell: usize, cols: usize, rows: usize, data: &[u8]) {
    let mut source = bits(data);
    let mut line = vec![FILL; WIDTH];
    for row in 0..rows {
        for col in 0..cols {
            let bit = source.next().unwrap_or((row * cols + col) % 2 == 1);
            line[col * cell..(col + 1) * cell].fill(if bit { BRIGHT } else { DARK });
        }
        let start = (top + row * cell) * WIDTH;
        for target in luma[start..start + cell * WIDTH].chunks_exact_mut(WIDTH) {
            target.copy_from_slice(&line);
        }
    }
}

/// Draw one frame. `body` must be [`Layout::body_len`] bytes.
#[must_use]
pub fn render(layout: Layout, header: &[u8; header::ENCODED_LEN], body: &[u8]) -> Vec<u8> {
    let mut luma = vec![FILL; FRAME_LEN];
    let rows = HEADER_BAND / HEADER_CELL;
    draw(&mut luma, 0, HEADER_CELL, HEADER_COLS, rows, header);
    draw(&mut luma, HEIGHT - HEADER_BAND, HEADER_CELL, HEADER_COLS, rows, header);
    draw(&mut luma, HEADER_BAND, layout.cell(), layout.cols(), layout.rows(), body);
    luma
}

/// One or more copies of the same picture, averaged to cancel noise.
pub(crate) struct Accumulator {
    first: Vec<u8>,
    /// Per-pixel sum of all copies, once there is more than one.
    sum: Option<Vec<u32>>,
    frames: u32,
}

impl Accumulator {
    pub(crate) fn new(first: &[u8]) -> Self {
        Self { first: first.to_vec(), sum: None, frames: 1 }
    }

    pub(crate) fn add(&mut self, frame: &[u8]) {
        let first = &self.first;
        let sum = self.sum.get_or_insert_with(|| first.iter().map(|&p| u32::from(p)).collect());
        for (sum, &p) in sum.iter_mut().zip(frame) {
            *sum += u32::from(p);
        }
        self.frames += 1;
    }

    /// Read the body with the given threshold and repair it.
    pub(crate) fn body(&self, layout: Layout, threshold: f32) -> Result<Vec<u8>, FrameError> {
        let cells = layout.body_len() * 8;
        #[allow(clippy::cast_precision_loss, clippy::as_conversions)] // small frame counts
        let copies = self.frames as f32;
        let levels = match &self.sum {
            Some(sum) => means(sum, HEADER_BAND, layout.cell(), layout.cols(), cells),
            None => means(&self.first, HEADER_BAND, layout.cell(), layout.cols(), cells),
        };
        let scaled = threshold * copies;
        frame::decode_body_with_trust(
            layout,
            &slice(&levels, scaled),
            &trust(&levels, scaled, copies),
        )
    }
}

/// How clearly each byte was read: the distance of its least clear cell from
/// the threshold, in grey levels.
fn trust(levels: &[f32], threshold: f32, copies: f32) -> Vec<u8> {
    levels
        .chunks_exact(8)
        .map(|cells| {
            let nearest =
                cells.iter().map(|&level| (level - threshold).abs()).fold(f32::MAX, f32::min);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::as_conversions
            )]
            let clear = (nearest / copies).min(255.0) as u8; // clamped just before
            clear
        })
        .collect()
}

/// Mean of the inner part of each of the first `count` cells of a grid.
/// The outer quarter of every cell is skipped: that is where neighbours bleed in.
fn means<T: Copy + Into<u32>>(
    luma: &[T],
    top: usize,
    cell: usize,
    cols: usize,
    count: usize,
) -> Vec<f32> {
    let margin = cell / 4;
    let inner = cell - 2 * margin;
    #[allow(clippy::cast_precision_loss, clippy::as_conversions)] // at most 64 pixels
    let area = (inner * inner) as f32;
    (0..count)
        .map(|index| {
            let x = index % cols * cell + margin;
            let y = top + index / cols * cell + margin;
            let total: u32 = (y..y + inner)
                .map(|row| {
                    let start = row * WIDTH + x;
                    luma[start..start + inner].iter().map(|&p| p.into()).sum::<u32>()
                })
                .sum();
            #[allow(clippy::cast_precision_loss, clippy::as_conversions)] // below 2^24
            let total = total as f32;
            total / area
        })
        .collect()
}

/// Turn cell levels into bytes: above the threshold is a 1.
fn slice(levels: &[f32], threshold: f32) -> Vec<u8> {
    levels
        .chunks_exact(8)
        .map(|cell| cell.iter().fold(0u8, |byte, &level| byte << 1 | u8::from(level > threshold)))
        .collect()
}

/// A threshold for cells whose contents are not known yet: midway between
/// the darker and the brighter tenth.
fn blind_threshold(levels: &[f32]) -> f32 {
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    let low = sorted.get(sorted.len() / 10).copied().unwrap_or(0.0);
    let high = sorted.get(sorted.len() - 1 - sorted.len() / 10).copied().unwrap_or(255.0);
    f32::midpoint(low, high)
}

/// Read and repair the header of a single frame.
///
/// Returns the header and the threshold to use for the body, measured from
/// the header cells now that their true contents are known.
pub(crate) fn read_header(luma: &[u8]) -> Option<(Header, f32)> {
    read_with(luma, |bytes| {
        let header = Header::decode(bytes, &[]).ok()?;
        let truth = header.encode().ok()?;
        Some((header, truth))
    })
}

/// Like [`read_header`] for a format 2 header.
pub(crate) fn read_header2(luma: &[u8]) -> Option<(Header2, f32)> {
    read_with(luma, |bytes| {
        let header = Header2::decode(bytes, &[]).ok()?;
        let truth = header.encode().ok()?;
        Some((header, truth))
    })
}

/// The version of a frame whose header envelope is intact (any version).
pub(crate) fn read_version(luma: &[u8]) -> Option<u8> {
    read_with(luma, |bytes| Header2::envelope(bytes).ok()).map(|(version, _)| version)
}

/// Read the header band with `parse`, which returns what it found and the
/// repaired bytes of the header as they were drawn.
fn read_with<T>(
    luma: &[u8],
    parse: impl Fn(&[u8; header::ENCODED_LEN]) -> Option<(T, [u8; header::ENCODED_LEN])>,
) -> Option<(T, f32)> {
    if luma.len() != FRAME_LEN {
        return None;
    }
    let top = means(luma, 0, HEADER_CELL, HEADER_COLS, HEADER_BITS);
    let bottom = means(luma, HEIGHT - HEADER_BAND, HEADER_CELL, HEADER_COLS, HEADER_BITS);
    let both: Vec<f32> = top.iter().zip(&bottom).map(|(&a, &b)| f32::midpoint(a, b)).collect();

    // Both bands averaged is the cleanest signal; a band on its own still
    // works when the other one is covered or cut off.
    [both, top, bottom].iter().find_map(|levels| {
        let bytes: [u8; header::ENCODED_LEN] =
            slice(levels, blind_threshold(levels)).try_into().ok()?;
        let (header, truth) = parse(&bytes)?;
        let (mut dark, mut bright, mut dark_n, mut bright_n) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (&level, bit) in levels.iter().zip(bits(&truth)) {
            if bit {
                bright += level;
                bright_n += 1.0;
            } else {
                dark += level;
                dark_n += 1.0;
            }
        }
        (dark_n > 0.0 && bright_n > 0.0)
            .then(|| (header, f32::midpoint(dark / dark_n, bright / bright_n)))
    })
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::as_conversions)]
mod tests {
    use super::*;

    fn sample(layout: Layout) -> (Header, Vec<u8>, Vec<u8>) {
        let header = Header {
            profile: layout.profile(),
            stream_id: [9; 8],
            sequence: 77,
            group_data: 10,
            group_parity: 2,
            stream_len: None,
        };
        let payload: Vec<u8> = (0..layout.payload_len()).map(|i| (i * 7 + i / 3) as u8).collect();
        let body = frame::encode_body(layout, &payload).unwrap();
        let luma = render(layout, &header.encode().unwrap(), &body);
        (header, payload, luma)
    }

    #[test]
    fn a_rendered_frame_reads_back_for_every_profile() {
        for profile in Layout::CELLS {
            let layout = Layout::from_profile(profile).unwrap();
            let (header, payload, luma) = sample(layout);
            assert_eq!(luma.len(), FRAME_LEN);
            let (read, threshold) = read_header(&luma).unwrap();
            assert_eq!(read, header);
            assert!((threshold - 128.0).abs() < 1.0);
            assert_eq!(Accumulator::new(&luma).body(layout, threshold).unwrap(), payload);
        }
    }

    #[test]
    fn brightness_and_contrast_shifts_are_followed() {
        let layout = Layout::from_profile(8).unwrap();
        let (header, payload, luma) = sample(layout);
        // Squeeze 24..232 into 90..142: everything is on one side of 128 for half the cells.
        let washed: Vec<u8> = luma.iter().map(|&p| (u16::from(p) / 4 + 84) as u8).collect();
        let (read, threshold) = read_header(&washed).unwrap();
        assert_eq!(read, header);
        assert_eq!(Accumulator::new(&washed).body(layout, threshold).unwrap(), payload);
    }

    #[test]
    fn one_header_band_is_enough() {
        let layout = Layout::from_profile(8).unwrap();
        let (header, _, mut luma) = sample(layout);
        luma[..HEADER_BAND * WIDTH].fill(0);
        assert_eq!(read_header(&luma).unwrap().0, header);
        let (_, _, mut luma) = sample(layout);
        luma[(HEIGHT - HEADER_BAND) * WIDTH..].fill(255);
        assert_eq!(read_header(&luma).unwrap().0, header);
    }

    #[test]
    fn pictures_without_a_header_are_refused() {
        assert!(read_header(&vec![0; FRAME_LEN]).is_none());
        assert!(read_header(&vec![200; FRAME_LEN]).is_none());
        let gradient: Vec<u8> = (0..FRAME_LEN).map(|i| (i % WIDTH / 8) as u8).collect();
        assert!(read_header(&gradient).is_none());
    }

    #[test]
    fn averaging_copies_recovers_a_frame_that_no_single_copy_carries() {
        let layout = Layout::from_profile(8).unwrap();
        let (_, payload, luma) = sample(layout);
        // Each copy has a different third of the picture blanked to mid grey.
        let third = FRAME_LEN / 3;
        let copies: Vec<Vec<u8>> = (0..3)
            .map(|k| {
                let mut copy = luma.clone();
                copy[k * third..(k + 1) * third].fill(128);
                copy
            })
            .collect();
        let (_, threshold) = read_header(&luma).unwrap();
        for copy in &copies {
            assert!(Accumulator::new(copy).body(layout, threshold).is_err());
        }
        let mut sum = Accumulator::new(&copies[0]);
        sum.add(&copies[1]);
        sum.add(&copies[2]);
        assert_eq!(sum.body(layout, threshold).unwrap(), payload);
    }

    #[test]
    fn a_picture_of_another_size_has_no_header() {
        for len in [0, 1, FRAME_LEN - 1, FRAME_LEN + 1] {
            let luma = vec![0; len];
            assert!(read_header(&luma).is_none() && read_header2(&luma).is_none());
            assert!(read_version(&luma).is_none());
        }
    }
}
