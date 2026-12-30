//! One fair coin.

use crate::fair::Stream;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Heads,
    Tails,
}

pub const MAX_HUNDREDTHS: u32 = 196;

/// 0 is heads, 1 is tails.
pub fn flip(s: &mut Stream) -> Side {
    match s.below(2) {
        0 => Side::Heads,
        _ => Side::Tails,
    }
}

/// Total return in hundredths of the bet.
pub fn pays(pick: Side, landed: Side) -> u32 {
    if pick == landed {
        MAX_HUNDREDTHS
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fair::outcome;

    #[test]
    fn exact_returns() {
        for pick in [Side::Heads, Side::Tails] {
            // Two equally likely results, so 98.00%.
            assert_eq!(pays(pick, Side::Heads) + pays(pick, Side::Tails), 196);
            assert_eq!(pays(pick, pick), MAX_HUNDREDTHS);
        }
    }

    #[test]
    fn coin_is_fair() {
        let heads = (0..1_000_000)
            .filter(|&n| flip(&mut Stream::new(outcome(&[1; 32], &[2; 32], n))) == Side::Heads)
            .count();
        assert!((498_000..=502_000).contains(&heads), "{heads}");
    }
}
