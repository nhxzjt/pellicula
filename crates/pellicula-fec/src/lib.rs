//! Reed-Solomon error and erasure correction over GF(2^8).
//!
//! A codeword is up to 255 bytes: the data followed by `parity` check bytes.
//! With `parity` check bytes the decoder repairs any mix of `e` bytes that are
//! wrong at unknown positions and `s` bytes that are known to be missing, as
//! long as `2 * e + s <= parity`.
//!
//! ```
//! use pellicula_fec::ReedSolomon;
//!
//! let rs = ReedSolomon::new(8)?;
//! let mut word = *b"hello, world\0\0\0\0\0\0\0\0";
//! let (data, parity) = word.split_at_mut(12);
//! rs.encode(data, parity)?;
//!
//! word[0] ^= 0xFF; // damage at an unknown position
//! word[5] = 0; // damage at a known position
//! let repaired = rs.decode(&mut word, &[5])?;
//! assert_eq!(repaired, 2);
//! assert_eq!(&word[..12], b"hello, world");
//! # Ok::<(), pellicula_fec::Error>(())
//! ```

// Polynomial arithmetic is index-heavy by nature; every index below is bounded
// by a length checked at the public entry points.
#![allow(clippy::indexing_slicing)]

mod gf256;
pub mod shares;

use core::fmt;

/// Longest codeword the field allows.
pub const MAX_CODEWORD: usize = gf256::ORDER;

/// Why an operation was refused or a codeword could not be repaired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The parity count is outside `1..=254`.
    InvalidParity,
    /// The buffers do not form a codeword of valid length for this code.
    InvalidLength,
    /// An erasure position is outside the codeword or listed twice.
    InvalidErasure,
    /// There is more damage than the code can repair.
    TooManyErrors,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidParity => "parity count must be between 1 and 254",
            Self::InvalidLength => "buffer lengths do not form a valid codeword",
            Self::InvalidErasure => "erasure position is out of range or repeated",
            Self::TooManyErrors => "too much damage to repair",
        })
    }
}

impl core::error::Error for Error {}

/// A systematic Reed-Solomon code with a fixed number of parity bytes.
#[derive(Debug, Clone)]
pub struct ReedSolomon {
    /// Generator polynomial, highest degree first, monic. Length is `parity + 1`.
    generator: Vec<u8>,
}

impl ReedSolomon {
    /// Create a code that appends `parity` check bytes to every codeword.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidParity`] unless `1 <= parity <= 254`.
    pub fn new(parity: usize) -> Result<Self, Error> {
        if parity == 0 || parity >= MAX_CODEWORD {
            return Err(Error::InvalidParity);
        }
        // g(x) = (x - 2^0)(x - 2^1)...(x - 2^(parity-1)), highest degree first.
        let mut generator = vec![0u8; parity + 1];
        generator[0] = 1;
        for (degree, root_power) in (0..parity).enumerate() {
            let root = gf256::exp(root_power);
            for j in (1..=degree + 1).rev() {
                generator[j] ^= gf256::mul(generator[j - 1], root);
            }
        }
        Ok(Self { generator })
    }

    /// Number of parity bytes per codeword.
    #[must_use]
    pub fn parity(&self) -> usize {
        self.generator.len() - 1
    }

    /// Largest data length that fits in one codeword.
    #[must_use]
    pub fn max_data(&self) -> usize {
        MAX_CODEWORD - self.parity()
    }

    /// Compute the parity bytes for `data` into `parity`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidLength`] if `parity` is not exactly [`Self::parity`]
    /// bytes or `data` is longer than [`Self::max_data`].
    pub fn encode(&self, data: &[u8], parity: &mut [u8]) -> Result<(), Error> {
        let r = self.parity();
        if parity.len() != r || data.len() > self.max_data() {
            return Err(Error::InvalidLength);
        }
        parity.fill(0);
        for &byte in data {
            let feedback = byte ^ parity[0];
            parity.copy_within(1.., 0);
            parity[r - 1] = 0;
            if feedback != 0 {
                for (p, &g) in parity.iter_mut().zip(&self.generator[1..]) {
                    *p ^= gf256::mul(feedback, g);
                }
            }
        }
        Ok(())
    }

    /// Feed one data byte into a running parity computation.
    ///
    /// `state` is [`Self::parity`] bytes, all zero at the start. After the
    /// data bytes of a codeword have been fed in order, `state` holds exactly
    /// what [`Self::encode`] would have produced for them. This lets parity be
    /// built up as data arrives, without keeping the data.
    ///
    /// A `state` of the wrong length is left untouched.
    pub fn absorb(&self, state: &mut [u8], byte: u8) {
        let r = self.parity();
        if state.len() != r {
            return;
        }
        let feedback = byte ^ state[0];
        state.copy_within(1.., 0);
        state[r - 1] = 0;
        if feedback != 0 {
            for (p, &g) in state.iter_mut().zip(&self.generator[1..]) {
                *p ^= gf256::mul(feedback, g);
            }
        }
    }

    /// Repair `codeword` (data followed by parity) in place.
    ///
    /// `erasures` lists positions known to be unreliable; their current
    /// contents are ignored. Returns how many bytes were changed or erased.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidLength`] if the codeword is not longer than the
    ///   parity or exceeds [`MAX_CODEWORD`].
    /// - [`Error::InvalidErasure`] for an out-of-range or repeated position.
    /// - [`Error::TooManyErrors`] if the damage exceeds what the code can
    ///   repair. The codeword is left exactly as it was passed in.
    pub fn decode(&self, codeword: &mut [u8], erasures: &[usize]) -> Result<usize, Error> {
        let r = self.parity();
        let n = codeword.len();
        if n <= r || n > MAX_CODEWORD {
            return Err(Error::InvalidLength);
        }
        let mut erased = [false; MAX_CODEWORD];
        for &pos in erasures {
            if pos >= n || erased[pos] {
                return Err(Error::InvalidErasure);
            }
            erased[pos] = true;
        }
        if erasures.len() > r {
            return Err(Error::TooManyErrors);
        }

        let syndromes = syndromes(codeword, r);
        if erasures.is_empty() && syndromes.iter().all(|&s| s == 0) {
            return Ok(0);
        }

        // Position `i` holds the coefficient of x^(n-1-i); its locator is 2^(n-1-i).
        let locator_of = |pos: usize| gf256::exp(n - 1 - pos);

        let locator = errata_locator(&syndromes, erasures.iter().map(|&p| locator_of(p)));
        let errata = locator.len() - 1;
        if 2 * errata > r + erasures.len() {
            return Err(Error::TooManyErrors);
        }

        // Chien search: position `i` is damaged when the locator vanishes at 1 / locator_of(i).
        let mut positions = Vec::with_capacity(errata);
        for pos in 0..n {
            let inverse = gf256::exp(gf256::ORDER - (n - 1 - pos) % gf256::ORDER);
            if gf256::poly_eval(&locator, inverse) == 0 {
                positions.push((pos, inverse));
            }
        }
        if positions.len() != errata {
            return Err(Error::TooManyErrors);
        }

        // Evaluator: S(x) * locator(x) mod x^r.
        let mut evaluator = vec![0u8; r];
        for (i, &s) in syndromes.iter().enumerate() {
            for (j, &l) in locator.iter().enumerate().take(r - i) {
                evaluator[i + j] ^= gf256::mul(s, l);
            }
        }

        // Forney: magnitude = X * evaluator(1/X) / locator'(1/X).
        // In characteristic 2 the derivative keeps only the odd-degree terms.
        let mut repaired = codeword.to_vec();
        for &(pos, inverse) in &positions {
            let inverse_sq = gf256::mul(inverse, inverse);
            let derivative = locator
                .iter()
                .skip(1)
                .step_by(2)
                .rev()
                .fold(0, |acc, &coef| gf256::mul(acc, inverse_sq) ^ coef);
            let numerator = gf256::mul(locator_of(pos), gf256::poly_eval(&evaluator, inverse));
            let magnitude = gf256::div(numerator, derivative).ok_or(Error::TooManyErrors)?;
            repaired[pos] ^= magnitude;
        }

        // A decoder that returns a non-codeword is worse than one that gives up.
        if self::syndromes(&repaired, r).iter().any(|&s| s != 0) {
            return Err(Error::TooManyErrors);
        }
        codeword.copy_from_slice(&repaired);
        Ok(errata)
    }
}

/// `S_j = C(2^j)` for `j` in `0..count`, reading the codeword highest degree first.
fn syndromes(codeword: &[u8], count: usize) -> Vec<u8> {
    (0..count)
        .map(|j| {
            let root = gf256::exp(j);
            codeword.iter().fold(0, |acc, &byte| gf256::mul(acc, root) ^ byte)
        })
        .collect()
}

/// Berlekamp-Massey, seeded with the erasure locator so that one run finds the
/// polynomial whose roots mark both the erased and the unknown bad positions.
///
/// The result is lowest degree first with a constant term of 1.
fn errata_locator(syndromes: &[u8], erasure_locators: impl Iterator<Item = u8>) -> Vec<u8> {
    let r = syndromes.len();

    // gamma(x) = product of (1 - X_k x) over the erasures.
    let mut gamma = vec![1u8];
    for x in erasure_locators {
        gamma.push(0);
        for j in (1..gamma.len()).rev() {
            gamma[j] ^= gf256::mul(gamma[j - 1], x);
        }
    }
    let erasures = gamma.len() - 1;

    let mut lambda = gamma.clone();
    let mut prev = gamma;
    let mut len = erasures;
    lambda.resize(r + 1, 0);
    prev.resize(r + 1, 0);

    for step in erasures..r {
        let discrepancy =
            (0..=len.min(step)).fold(0, |acc, j| acc ^ gf256::mul(lambda[j], syndromes[step - j]));
        // prev <- x * prev
        prev.copy_within(0..r, 1);
        prev[0] = 0;
        if discrepancy == 0 {
            continue;
        }
        let update: Vec<u8> =
            lambda.iter().zip(&prev).map(|(&l, &p)| l ^ gf256::mul(discrepancy, p)).collect();
        if 2 * len <= step + erasures {
            len = step + 1 + erasures - len;
            for (p, &l) in prev.iter_mut().zip(&lambda) {
                // discrepancy != 0, so the division is defined.
                *p = gf256::div(l, discrepancy).unwrap_or(0);
            }
        }
        lambda = update;
    }

    let degree = lambda.iter().rposition(|&c| c != 0).unwrap_or(0);
    lambda.truncate(degree + 1);
    lambda
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]
mod tests {
    #[test]
    fn absorbing_byte_by_byte_equals_encoding() {
        for r in [1usize, 2, 8, 32] {
            let rs = ReedSolomon::new(r).unwrap();
            let data: Vec<u8> = (0..200u32).map(|i| (i * 37 + 11) as u8).collect();
            let mut want = vec![0u8; r];
            rs.encode(&data, &mut want).unwrap();
            let mut state = vec![0u8; r];
            for &b in &data {
                rs.absorb(&mut state, b);
            }
            assert_eq!(state, want, "r = {r}");
        }
    }

    use super::*;

    #[test]
    fn every_error_says_something_different() {
        let all = [
            Error::InvalidParity,
            Error::InvalidLength,
            Error::InvalidErasure,
            Error::TooManyErrors,
        ];
        let said: std::collections::HashSet<String> = all.iter().map(ToString::to_string).collect();
        assert_eq!(said.len(), all.len());
        assert!(said.iter().all(|text| text.len() > 10));
    }

    fn codeword(rs: &ReedSolomon, data: &[u8]) -> Vec<u8> {
        let mut word = data.to_vec();
        word.resize(data.len() + rs.parity(), 0);
        let (d, p) = word.split_at_mut(data.len());
        rs.encode(d, p).unwrap();
        word
    }

    #[test]
    fn rejects_bad_parameters() {
        assert_eq!(ReedSolomon::new(0).unwrap_err(), Error::InvalidParity);
        assert_eq!(ReedSolomon::new(255).unwrap_err(), Error::InvalidParity);
        let rs = ReedSolomon::new(4).unwrap();
        assert_eq!(rs.encode(&[0; 252], &mut [0; 4]).unwrap_err(), Error::InvalidLength);
        assert_eq!(rs.encode(&[0; 10], &mut [0; 3]).unwrap_err(), Error::InvalidLength);
        assert_eq!(rs.decode(&mut [0; 4], &[]).unwrap_err(), Error::InvalidLength);
        assert_eq!(rs.decode(&mut [0; 256], &[]).unwrap_err(), Error::InvalidLength);
        assert_eq!(rs.decode(&mut [0; 10], &[10]).unwrap_err(), Error::InvalidErasure);
        assert_eq!(rs.decode(&mut [0; 10], &[2, 2]).unwrap_err(), Error::InvalidErasure);
    }

    #[test]
    fn every_generator_root_is_a_codeword_root() {
        let rs = ReedSolomon::new(16).unwrap();
        let word = codeword(&rs, b"the quick brown fox jumps over the lazy dog");
        assert!(syndromes(&word, 16).iter().all(|&s| s == 0));
    }

    #[test]
    fn clean_codeword_is_untouched() {
        let rs = ReedSolomon::new(32).unwrap();
        let mut word = codeword(&rs, &[7; 223]);
        let before = word.clone();
        assert_eq!(rs.decode(&mut word, &[]).unwrap(), 0);
        assert_eq!(word, before);
    }

    #[test]
    fn repairs_errors_up_to_half_the_parity() {
        let rs = ReedSolomon::new(32).unwrap();
        let clean = codeword(&rs, &(0..223).map(|i| (i * 7) as u8).collect::<Vec<_>>());
        let mut word = clean.clone();
        for i in 0..16 {
            word[i * 15] ^= (i + 1) as u8;
        }
        assert_eq!(rs.decode(&mut word, &[]).unwrap(), 16);
        assert_eq!(word, clean);
    }

    #[test]
    fn repairs_erasures_up_to_the_full_parity() {
        let rs = ReedSolomon::new(32).unwrap();
        let clean = codeword(&rs, &[0xA5; 100]);
        let mut word = clean.clone();
        let erased: Vec<usize> = (0..32).map(|i| i * 4).collect();
        for &p in &erased {
            word[p] = 0;
        }
        assert_eq!(rs.decode(&mut word, &erased).unwrap(), 32);
        assert_eq!(word, clean);
    }

    #[test]
    fn failure_leaves_the_input_alone() {
        let rs = ReedSolomon::new(4).unwrap();
        let clean = codeword(&rs, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        let mut word = clean.clone();
        word[0] ^= 1;
        word[3] ^= 2;
        word[7] ^= 3;
        let damaged = word.clone();
        // Three errors against four parity bytes: either refused, or (rarely)
        // "repaired" into a different valid codeword. Never a non-codeword.
        match rs.decode(&mut word, &[]) {
            Err(Error::TooManyErrors) => assert_eq!(word, damaged),
            Ok(_) => assert!(syndromes(&word, 4).iter().all(|&s| s == 0)),
            Err(other) => panic!("unexpected {other}"),
        }
    }
}
