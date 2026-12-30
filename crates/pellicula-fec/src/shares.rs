#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::{Error, MAX_CODEWORD, gf256};

fn row(need: usize, share: usize) -> Vec<u8> {
    if share < need {
        return (0..need).map(|column| u8::from(column == share)).collect();
    }
    let point = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
    (0..need)
        .map(|column| {
            let first = point(need) ^ point(column);
            let here = point(share) ^ point(column);
            gf256::div(first, here).unwrap_or(0)
        })
        .collect()
}

fn invert(mut rows: Vec<Vec<u8>>) -> Result<Vec<Vec<u8>>, Error> {
    let n = rows.len();
    let mut inverse: Vec<Vec<u8>> = (0..n).map(|share| row(n, share)).collect();
    for column in 0..n {
        let pivot =
            (column..n).find(|&line| rows[line][column] != 0).ok_or(Error::TooManyErrors)?;
        rows.swap(column, pivot);
        inverse.swap(column, pivot);
        let scale = gf256::div(1, rows[column][column]).ok_or(Error::TooManyErrors)?;
        for cell in rows[column].iter_mut().chain(inverse[column].iter_mut()) {
            *cell = gf256::mul(*cell, scale);
        }
        for line in (0..n).filter(|&line| line != column) {
            let factor = rows[line][column];
            if factor == 0 {
                continue;
            }
            for at in 0..n {
                let (a, b) = (rows[column][at], inverse[column][at]);
                rows[line][at] ^= gf256::mul(factor, a);
                inverse[line][at] ^= gf256::mul(factor, b);
            }
        }
    }
    Ok(inverse)
}

pub fn recipe(have: &[usize], wanted: usize) -> Result<Vec<u8>, Error> {
    let need = have.len();
    let largest = have.iter().copied().chain([wanted]).max().unwrap_or(0);
    if need == 0 || largest >= MAX_CODEWORD {
        return Err(Error::InvalidLength);
    }
    if have.iter().enumerate().any(|(at, share)| have[..at].contains(share)) {
        return Err(Error::InvalidErasure);
    }
    let inverse = invert(have.iter().map(|&share| row(need, share)).collect())?;
    let target = row(need, wanted);
    Ok((0..need)
        .map(|at| (0..need).fold(0, |sum, k| sum ^ gf256::mul(target[k], inverse[k][at])))
        .collect())
}

pub fn combine(recipe: &[u8], blocks: &[&[u8]], out: &mut [u8]) -> Result<(), Error> {
    if recipe.len() != blocks.len() || blocks.iter().any(|block| block.len() != out.len()) {
        return Err(Error::InvalidLength);
    }
    out.fill(0);
    for (&factor, block) in recipe.iter().zip(blocks) {
        match factor {
            0 => {}
            1 => out.iter_mut().zip(*block).for_each(|(sum, &byte)| *sum ^= byte),
            _ => {
                let mut times = [0u8; 256];
                for (value, slot) in (0..=u8::MAX).zip(&mut times) {
                    *slot = gf256::mul(factor, value);
                }
                out.iter_mut()
                    .zip(*block)
                    .for_each(|(sum, &byte)| *sum ^= times[usize::from(byte)]);
            }
        }
    }
    Ok(())
}

fn mul_steady(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0;
    for _ in 0..8 {
        product ^= a & 0u8.wrapping_sub(b & 1);
        a = (a << 1) ^ (0x1D & 0u8.wrapping_sub(a >> 7));
        b >>= 1;
    }
    product
}

pub fn split_secret(
    secret: &[u8],
    need: usize,
    total: usize,
    random: &[u8],
) -> Result<Vec<Vec<u8>>, Error> {
    if need == 0 || total < need || total >= MAX_CODEWORD {
        return Err(Error::InvalidParity);
    }
    if random.len() != secret.len() * (need - 1) {
        return Err(Error::InvalidLength);
    }
    (1..=total)
        .map(|share| {
            let point = u8::try_from(share).map_err(|_| Error::InvalidLength)?;
            Ok(secret
                .iter()
                .enumerate()
                .map(|(at, &byte)| {
                    let above = (0..need - 1)
                        .rev()
                        .fold(0, |sum, k| mul_steady(sum ^ random[k * secret.len() + at], point));
                    above ^ byte
                })
                .collect())
        })
        .collect()
}

fn read_secret_at(shares: &[(usize, &[u8])], point: u8) -> Result<Vec<u8>, Error> {
    let len = shares.first().ok_or(Error::InvalidLength)?.1.len();
    let mut out = vec![0; len];
    for (at, &(share, bytes)) in shares.iter().enumerate() {
        if bytes.len() != len || share + 1 >= MAX_CODEWORD {
            return Err(Error::InvalidLength);
        }
        let x = u8::try_from(share + 1).map_err(|_| Error::InvalidLength)?;
        let mut weight = 1;
        for (other, &(theirs, _)) in shares.iter().enumerate() {
            if other == at {
                continue;
            }
            let y = u8::try_from(theirs + 1).map_err(|_| Error::InvalidLength)?;
            let part = gf256::div(point ^ y, x ^ y).ok_or(Error::InvalidErasure)?;
            weight = gf256::mul(weight, part);
        }
        out.iter_mut().zip(bytes).for_each(|(sum, &byte)| *sum ^= mul_steady(byte, weight));
    }
    Ok(out)
}

pub fn join_secret(shares: &[(usize, &[u8])]) -> Result<Vec<u8>, Error> {
    read_secret_at(shares, 0)
}

pub fn secret_for(shares: &[(usize, &[u8])], share: usize) -> Result<Vec<u8>, Error> {
    let point = u8::try_from(share + 1).map_err(|_| Error::InvalidLength)?;
    read_secret_at(shares, point)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn choices(total: usize, need: usize) -> Vec<Vec<usize>> {
        (0u32..1 << total)
            .filter(|set| (0..total).filter(|at| set >> at & 1 == 1).count() == need)
            .map(|set| (0..total).filter(|at| set >> at & 1 == 1).collect())
            .collect()
    }

    #[test]
    fn every_choice_of_enough_shares_gives_every_share() {
        for (need, total) in [(1, 3), (2, 3), (3, 5), (4, 6), (5, 9)] {
            let data: Vec<Vec<u8>> = (7..).take(need).map(|seed| noise(200, seed)).collect();
            let sources: Vec<&[u8]> = data.iter().map(Vec::as_slice).collect();
            let first: Vec<usize> = (0..need).collect();
            let all: Vec<Vec<u8>> = (0..total)
                .map(|share| {
                    let mut out = vec![0; 200];
                    combine(&recipe(&first, share).unwrap(), &sources, &mut out).unwrap();
                    out
                })
                .collect();
            assert_eq!(all[..need], data[..]);
            for have in choices(total, need) {
                let blocks: Vec<&[u8]> = have.iter().map(|&k| all[k].as_slice()).collect();
                for (wanted, expected) in all.iter().enumerate() {
                    let mut out = vec![0; 200];
                    combine(&recipe(&have, wanted).unwrap(), &blocks, &mut out).unwrap();
                    assert_eq!(&out, expected, "{need} of {total}, from {have:?}, share {wanted}");
                }
            }
        }
    }

    #[test]
    fn large_groups_can_be_inverted_too() {
        for (need, total) in [(16, 32), (31, 32), (100, 254)] {
            let have: Vec<usize> = (total - need..total).collect();
            for wanted in [0, need / 2, total - 1] {
                assert_eq!(recipe(&have, wanted).unwrap().len(), need);
            }
        }
    }

    #[test]
    fn wrong_requests_are_refused() {
        assert_eq!(recipe(&[], 0), Err(Error::InvalidLength));
        assert_eq!(recipe(&[1, 1], 0), Err(Error::InvalidErasure));
        assert_eq!(recipe(&[0, 255], 0), Err(Error::InvalidLength));
        assert_eq!(combine(&[1], &[&[1, 2]], &mut [0]), Err(Error::InvalidLength));
        assert_eq!(split_secret(b"ab", 3, 2, &[0; 4]), Err(Error::InvalidParity));
        assert_eq!(split_secret(b"ab", 2, 3, &[0; 3]), Err(Error::InvalidLength));
        assert_eq!(join_secret(&[]), Err(Error::InvalidLength));
        assert_eq!(join_secret(&[(1, b"a"), (1, b"b")]), Err(Error::InvalidErasure));
    }

    #[test]
    fn steady_multiplication_equals_the_tables() {
        for a in 0..=u8::MAX {
            for b in 0..=u8::MAX {
                assert_eq!(mul_steady(a, b), gf256::mul(a, b));
            }
        }
    }

    #[test]
    fn enough_parts_of_a_secret_give_it_back_and_make_a_lost_part_again() {
        let secret = noise(75, 99);
        for (need, total) in [(1, 2), (2, 3), (3, 5), (5, 8)] {
            let parts = split_secret(&secret, need, total, &noise(75 * (need - 1), 5)).unwrap();
            for have in choices(total, need) {
                let given: Vec<(usize, &[u8])> =
                    have.iter().map(|&k| (k, parts[k].as_slice())).collect();
                assert_eq!(join_secret(&given).unwrap(), secret);
                for (share, part) in parts.iter().enumerate() {
                    assert_eq!(&secret_for(&given, share).unwrap(), part);
                }
            }
        }
    }

    #[test]
    fn one_part_too_few_fits_every_secret_equally() {
        let (need, total) = (3, 5);
        for held in [[0usize, 1], [2, 4]] {
            let mut seen = std::collections::HashMap::new();
            for a in 0..=u8::MAX {
                for b in 0..=u8::MAX {
                    let parts = split_secret(&[0x5A], need, total, &[a, b]).unwrap();
                    *seen.entry((parts[held[0]][0], parts[held[1]][0])).or_insert(0u32) += 1;
                }
            }
            assert_eq!(seen.len(), 65536);
            assert!(seen.values().all(|&times| times == 1));
        }
    }
}
