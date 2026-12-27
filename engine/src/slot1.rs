//! Slot machine 1: three reels, one payline, low volatility.

use crate::fair::Stream;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Symbol {
    Seven,
    Dollar,
    Diamond,
    Star,
    Cherry,
    Bell,
    Blank,
}

/// The reel strip, stop 0 first. All three reels use it.
#[rustfmt::skip]
pub const STRIP: [Symbol; 32] = [
    Symbol::Seven,
    Symbol::Blank,
    Symbol::Bell,
    Symbol::Cherry,
    Symbol::Blank,
    Symbol::Star,
    Symbol::Bell,
    Symbol::Blank,
    Symbol::Cherry,
    Symbol::Diamond,
    Symbol::Blank,
    Symbol::Bell,
    Symbol::Dollar,
    Symbol::Blank,
    Symbol::Cherry,
    Symbol::Star,
    Symbol::Blank,
    Symbol::Bell,
    Symbol::Cherry,
    Symbol::Blank,
    Symbol::Diamond,
    Symbol::Bell,
    Symbol::Blank,
    Symbol::Star,
    Symbol::Cherry,
    Symbol::Dollar,
    Symbol::Blank,
    Symbol::Bell,
    Symbol::Cherry,
    Symbol::Blank,
    Symbol::Diamond,
    Symbol::Star,
];

pub const MAX_HUNDREDTHS: u32 = 30_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Spin {
    pub stops: [u8; 3],
    pub symbols: [Symbol; 3],
    pub hundredths: u32,
}

/// Total return in hundredths of the bet. Only the highest matching row pays.
pub fn pays(symbols: [Symbol; 3]) -> u32 {
    use Symbol::*;
    match symbols {
        [Seven, Seven, Seven] => MAX_HUNDREDTHS,
        [Dollar, Dollar, Dollar] => 15_000,
        [Diamond, Diamond, Diamond] => 7_500,
        [Star, Star, Star] => 2_500,
        [Cherry, Cherry, Cherry] => 2_500,
        [Bell, Bell, Bell] => 2_000,
        [Blank, Blank, Blank] => 600,
        [Cherry, Cherry, _] => 400,
        [Bell, Bell, _] => 200,
        [Cherry, _, _] => 100,
        _ => 0,
    }
}

/// Spins the reels left to right.
pub fn spin(s: &mut Stream) -> Spin {
    let stops: [u8; 3] = core::array::from_fn(|_| s.below(STRIP.len() as u32) as u8);
    let symbols = stops.map(|stop| STRIP[stop as usize]);
    Spin {
        stops,
        symbols,
        hundredths: pays(symbols),
    }
}

#[cfg(test)]
mod tests {
    use super::Symbol::*;
    use super::*;

    #[test]
    fn exact_rtp() {
        let (mut total, mut wins) = (0u32, 0u32);
        for a in STRIP {
            for b in STRIP {
                for c in STRIP {
                    let p = pays([a, b, c]);
                    total += p;
                    wins += (p > 0) as u32;
                    assert!(p <= MAX_HUNDREDTHS);
                }
            }
        }
        assert_eq!(total, 3_145_300); // / 32768 = 95.99%
        assert_eq!(wins, 8_396); // / 32768 = 25.62%
    }

    #[test]
    fn highest_row_only() {
        assert_eq!(pays([Cherry, Cherry, Cherry]), 2_500);
        assert_eq!(pays([Cherry, Cherry, Bell]), 400);
        assert_eq!(pays([Cherry, Bell, Bell]), 100);
        assert_eq!(pays([Blank, Cherry, Cherry]), 0);
        assert_eq!(pays([Bell, Bell, Bell]), 2_000);
        assert_eq!(pays([Bell, Bell, Cherry]), 200);
        assert_eq!(pays([Seven, Seven, Seven]), MAX_HUNDREDTHS);
    }
}
