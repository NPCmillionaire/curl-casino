//! Fortune: three reels, three rows, five lines, and a fourth reel that
//! multiplies every win.

use crate::fair::Stream;

pub const MAX_HUNDREDTHS: u32 = LARGEST_LINES * 8;
/// The most the five lines can pay together, before the multiplier.
const LARGEST_LINES: u32 = 5_200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Symbol {
    Dragon,
    Luck,
    Gold,
    Jade,
    Fish,
    Tea,
}

/// The strips, stop 0 first: dragon, luck, gold, jade, fish, tea.
pub const STRIPS: [&[u8; 32]; 3] = [
    b"JFTLGFJTGJTFDGLTFJLFDJGFTLGTJFDT",
    b"TJFGTFJTFGJFTLJDTLDGJTFDTLJFGLFG",
    b"JTFLGFJTFDTJGTLFDLGTFJLTFJGTJGFD",
];

/// The multiplier reel, stop 0 first.
pub const MULTIPLIERS: [u32; 32] = [
    1, 2, 1, 1, 3, 1, 2, 1, 1, 5, 1, 2, 1, 1, 2, 1, //
    1, 3, 1, 1, 2, 1, 1, 8, 1, 1, 2, 1, 3, 1, 2, 1,
];

/// The row each line crosses on reels 1, 2 and 3. The top row is 0.
pub const LINES: [[usize; 3]; 5] = [[0, 0, 0], [1, 1, 1], [2, 2, 2], [0, 1, 2], [2, 1, 0]];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Spin {
    pub stops: [u8; 3],
    pub multiplier_stop: u8,
    pub hundredths: u32,
}

impl Spin {
    pub fn multiplier(&self) -> u32 {
        MULTIPLIERS[self.multiplier_stop as usize]
    }
}

/// What three of a kind on a line pays, in hundredths of the bet.
pub fn symbol_pays(symbol: Symbol) -> u32 {
    match symbol {
        Symbol::Dragon => 4_000,
        Symbol::Luck => 1_200,
        Symbol::Gold => 500,
        Symbol::Jade => 200,
        Symbol::Fish | Symbol::Tea => 100,
    }
}

pub fn at(reel: usize, stop: usize) -> Symbol {
    match STRIPS[reel][stop % 32] {
        b'D' => Symbol::Dragon,
        b'L' => Symbol::Luck,
        b'G' => Symbol::Gold,
        b'J' => Symbol::Jade,
        b'F' => Symbol::Fish,
        _ => Symbol::Tea,
    }
}

/// What a line pays before the multiplier.
pub fn line_pays(line: [usize; 3], stops: [u8; 3]) -> u32 {
    let [a, b, c]: [Symbol; 3] =
        core::array::from_fn(|reel| at(reel, stops[reel] as usize + 31 + line[reel]));
    if a == b && b == c {
        symbol_pays(a)
    } else {
        0
    }
}

/// What all five lines pay before the multiplier.
pub fn lines_pay(stops: [u8; 3]) -> u32 {
    LINES.iter().map(|line| line_pays(*line, stops)).sum()
}

/// Spins the reels left to right, then the multiplier.
pub fn spin(s: &mut Stream) -> Spin {
    let stops = core::array::from_fn(|_| s.below(32) as u8);
    let multiplier_stop = s.below(32) as u8;
    Spin {
        stops,
        multiplier_stop,
        hundredths: lines_pay(stops) * MULTIPLIERS[multiplier_stop as usize],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_rtp() {
        let (mut total, mut wins, mut most) = (0u64, 0u32, 0);
        for a in 0..32 {
            for b in 0..32 {
                for c in 0..32 {
                    let pays = lines_pay([a, b, c]);
                    assert!(pays == 0 || pays >= 100);
                    total += pays as u64;
                    wins += (pays > 0) as u32;
                    most = most.max(pays);
                }
            }
        }
        let multipliers: u32 = MULTIPLIERS.iter().sum();
        assert_eq!(multipliers, 56);
        // The multiplier is independent of the lines.
        assert_eq!(total * multipliers as u64, 100_548_000); // / 32^4 = 95.89%
        assert_eq!(wins, 5_385); // / 32768 = 16.43%
        assert_eq!(most, LARGEST_LINES);
    }

    #[test]
    fn multiplier_applies_to_the_lines() {
        let mut s = Stream::new([5; 32]);
        for _ in 0..10_000 {
            let spin = spin(&mut s);
            assert_eq!(spin.hundredths, lines_pay(spin.stops) * spin.multiplier());
            assert!(spin.hundredths <= MAX_HUNDREDTHS);
        }
    }
}
