//! Seed chain, wager outcome, and the number stream every game draws from.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

pub type Hash = [u8; 32];

/// SHA-256 of the concatenated parts.
pub fn sha256(parts: &[&[u8]]) -> Hash {
    let mut h = Sha256::new();
    for part in parts {
        h.update(part);
    }
    h.finalize().into()
}

/// The seed published before `seed`: `seed_{i-1} = SHA256(seed_i)`.
pub fn prev_seed(seed: &Hash) -> Hash {
    sha256(&[seed])
}

/// Whether `revealed` is the seed that directly follows `previous`.
pub fn verify_seed(revealed: &Hash, previous: &Hash) -> bool {
    prev_seed(revealed) == *previous
}

/// Fills `out` backwards from `last`. `out[0]` is the tip to publish.
pub fn fill_chain(last: Hash, out: &mut [Hash]) {
    let mut seed = last;
    for slot in out.iter_mut().rev() {
        *slot = seed;
        seed = prev_seed(&seed);
    }
}

/// `HMAC-SHA256(key = seed, msg = client_seed || nonce as u64 LE)`.
pub fn outcome(seed: &Hash, client_seed: &Hash, nonce: u64) -> Hash {
    let mut mac = Hmac::<Sha256>::new_from_slice(seed).expect("HMAC accepts any key length");
    mac.update(client_seed);
    mac.update(&nonce.to_le_bytes());
    mac.finalize().into_bytes().into()
}

/// Deterministic numbers from one outcome. Block `k` is
/// `sha256(outcome || k as u32 LE)`, read as eight little-endian u32s.
pub struct Stream {
    outcome: Hash,
    block: Hash,
    next_block: u32,
    word: usize,
}

impl Stream {
    pub fn new(outcome: Hash) -> Self {
        Stream {
            outcome,
            block: [0; 32],
            next_block: 0,
            word: 8,
        }
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.word == 8 {
            self.block = sha256(&[&self.outcome, &self.next_block.to_le_bytes()]);
            self.next_block += 1;
            self.word = 0;
        }
        let i = self.word * 4;
        self.word += 1;
        u32::from_le_bytes([
            self.block[i],
            self.block[i + 1],
            self.block[i + 2],
            self.block[i + 3],
        ])
    }

    /// Uniform in `0..n`. Values past the last whole multiple of `n` are
    /// redrawn, so there is no modulo bias. Panics if `n == 0`.
    pub fn below(&mut self, n: u32) -> u32 {
        const RANGE: u64 = 1 << 32;
        let limit = RANGE / n as u64 * n as u64;
        loop {
            let v = self.next_u32();
            if (v as u64) < limit {
                return v % n;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT_SEED: Hash = [0xaa; 32];

    fn seed() -> Hash {
        core::array::from_fn(|i| i as u8)
    }

    fn hex(h: Hash) -> String {
        h.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn known_vectors() {
        assert_eq!(
            hex(prev_seed(&seed())),
            "630dcd2966c4336691125448bbb25b4ff412a49c732db2c8abc1b8581bd710dd"
        );
        let o = outcome(&seed(), &CLIENT_SEED, 7);
        assert_eq!(
            hex(o),
            "17140e5a83a89f869ef1c400dbce3e9a765d3fe7c850d6432b4aa21541a6900a"
        );
        assert_eq!(Stream::new(o).next_u32(), 0x2af9be2b);
    }

    #[test]
    fn stream_continues_into_the_next_block() {
        let o = outcome(&seed(), &CLIENT_SEED, 7);
        let mut s = Stream::new(o);
        for _ in 0..8 {
            s.next_u32();
        }
        let block1 = sha256(&[&o, &1u32.to_le_bytes()]);
        let first = u32::from_le_bytes([block1[0], block1[1], block1[2], block1[3]]);
        assert_eq!(s.next_u32(), first);
    }

    #[test]
    fn chain_links_and_rejects() {
        let mut c = [[0; 32]; 5];
        fill_chain(seed(), &mut c);
        assert_eq!(c[4], seed());
        for i in 1..5 {
            assert!(verify_seed(&c[i], &c[i - 1]));
        }
        assert!(!verify_seed(&c[3], &c[1])); // skipped seed
    }

    #[test]
    fn below_is_uniform() {
        let mut s = Stream::new(seed());
        let mut buckets = [0u32; 10];
        for _ in 0..1_000_000 {
            buckets[s.below(10) as usize] += 1;
        }
        for n in buckets {
            assert!((98_500..=101_500).contains(&n), "{buckets:?}");
        }
    }

    #[test]
    fn below_rejects_the_biased_tail() {
        // n = 2^31 + 1: only values below n are accepted. Taking `% n` without
        // rejecting would hit the low half twice as often as the high half.
        let n = (1u32 << 31) + 1;
        let mut s = Stream::new(seed());
        let low = (0..100_000).filter(|_| s.below(n) < n / 2).count();
        assert!((49_000..=51_000).contains(&low), "{low}");
    }
}
