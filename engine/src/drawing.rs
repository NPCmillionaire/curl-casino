//! The Bitcoin-block drawing: pick 00-99, winners split the pot.

use crate::fair::{sha256, Hash};

const RAKE_PERCENT: u128 = 5;

/// Merkle root of the ticket seeds, computed in place (`leaves` is scratch
/// afterwards). Leaf = `sha256(0x00 || seed)`, node = `sha256(0x01 || left ||
/// right)`. An odd last node moves up unchanged. No tickets gives all zeros.
pub fn merkle_root(leaves: &mut [Hash]) -> Hash {
    if leaves.is_empty() {
        return [0; 32];
    }
    for leaf in leaves.iter_mut() {
        *leaf = sha256(&[&[0], leaf]);
    }
    let mut len = leaves.len();
    while len > 1 {
        for i in 0..len / 2 {
            leaves[i] = sha256(&[&[1], &leaves[2 * i], &leaves[2 * i + 1]]);
        }
        if len % 2 == 1 {
            leaves[len / 2] = leaves[len - 1];
        }
        len = len.div_ceil(2);
    }
    leaves[0]
}

/// `btc_hash` is in the byte order block explorers display.
pub fn draw_hash(btc_hash: &Hash, vrf: &Hash, root: &Hash) -> Hash {
    sha256(&[btc_hash, vrf, root])
}

/// The last two characters in `0-9` of the hash written as hex, skipping
/// `a-f`. `None` if it has fewer than two.
pub fn winning_number(h: &Hash) -> Option<u8> {
    let mut digits = h
        .iter()
        .rev()
        .flat_map(|byte| [byte & 0x0f, byte >> 4])
        .filter(|&nibble| nibble < 10);
    let ones = digits.next()?;
    let tens = digits.next()?;
    Some(tens * 10 + ones)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settlement {
    pub rake: u64,
    pub per_ticket: u64,
    pub carry_out: u64,
}

/// Splits the pot. The rake comes out of new sales only, never the carried
/// pot. With no winners the whole pot carries over; otherwise only the
/// indivisible remainder does. `None` if the pot does not fit in a u64.
pub fn settle(sales: u64, carry_in: u64, winning_tickets: u64) -> Option<Settlement> {
    let rake = (sales as u128 * RAKE_PERCENT / 100) as u64;
    let pot = (sales - rake).checked_add(carry_in)?;
    let per_ticket = pot.checked_div(winning_tickets).unwrap_or(0);
    Some(Settlement {
        rake,
        per_ticket,
        carry_out: pot - per_ticket * winning_tickets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_digits() {
        let ending = |tail: &[u8]| {
            let mut h = [0xff; 32];
            h[32 - tail.len()..].copy_from_slice(tail);
            winning_number(&h)
        };
        assert_eq!(ending(&[0x4a, 0x7f]), Some(47));
        assert_eq!(ending(&[0x05]), Some(5));
        assert_eq!(ending(&[0x12, 0x34]), Some(34)); // only the last two count
        assert_eq!(ending(&[]), None);
        assert_eq!(ending(&[0xf3]), None);
        // Digits at the very front are still found.
        let mut h = [0xff; 32];
        h[0] = 0x98;
        assert_eq!(winning_number(&h), Some(98));
    }

    #[test]
    fn numbers_uniform() {
        let mut buckets = [0u32; 100];
        for i in 0..1_000_000u32 {
            buckets[winning_number(&sha256(&[&i.to_le_bytes()])).unwrap() as usize] += 1;
        }
        for n in buckets {
            assert!((9_500..=10_500).contains(&n), "{buckets:?}");
        }
    }

    #[test]
    fn merkle_shapes() {
        let seeds: [Hash; 5] = core::array::from_fn(|i| [i as u8 + 1; 32]);
        let root = |n: usize| merkle_root(&mut seeds.to_vec()[..n]);
        let leaf = |i: usize| sha256(&[&[0], &seeds[i]]);
        let node = |l: Hash, r: Hash| sha256(&[&[1], &l, &r]);

        assert_eq!(root(0), [0; 32]);
        assert_eq!(root(1), leaf(0));
        let left = node(leaf(0), leaf(1));
        assert_eq!(root(2), left);
        assert_eq!(root(3), node(left, leaf(2)));
        // The odd fifth leaf moves up two levels.
        let four = node(left, node(leaf(2), leaf(3)));
        assert_eq!(root(5), node(four, leaf(4)));

        assert_ne!(merkle_root(&mut [seeds[1], seeds[0]]), left);
    }

    #[test]
    fn draw_hash_takes_inputs_in_order() {
        let mut joined = [1u8; 96];
        joined[32..64].fill(2);
        joined[64..].fill(3);
        let want = sha256(&[&joined]);
        assert_eq!(draw_hash(&[1; 32], &[2; 32], &[3; 32]), want);
    }

    #[test]
    fn settlement() {
        let s = |sales, carry, winners| {
            settle(sales, carry, winners).map(|s| (s.rake, s.per_ticket, s.carry_out))
        };
        assert_eq!(s(1000, 0, 0), Some((50, 0, 950)));
        assert_eq!(s(1000, 950, 3), Some((50, 633, 1)));
        assert_eq!(s(0, 950, 0), Some((0, 0, 950)));
        assert_eq!(s(u64::MAX, 1_000_000_000_000_000_000, 1), None);

        let amounts = [0, 1, 19, 20, 999, 1_000_003, u64::MAX / 2, u64::MAX];
        for sales in amounts {
            for carry in amounts {
                for winners in [0, 1, 2, 3, 7, 1_000, u64::MAX] {
                    let Some(s) = settle(sales, carry, winners) else {
                        continue;
                    };
                    let paid = s.per_ticket as u128 * winners as u128;
                    assert_eq!(
                        s.rake as u128 + paid + s.carry_out as u128,
                        sales as u128 + carry as u128
                    );
                }
            }
        }
    }
}
