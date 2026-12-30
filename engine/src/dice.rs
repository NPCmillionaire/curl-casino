//! Two dice: bet on a total under 7, over 7, or exactly 7.

use crate::fair::Stream;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bet {
    Under,
    Seven,
    Over,
}

pub const MAX_HUNDREDTHS: u32 = 580;

/// Two dice, each `1..=6`, in the order drawn.
pub fn roll(s: &mut Stream) -> [u8; 2] {
    core::array::from_fn(|_| s.below(6) as u8 + 1)
}

/// Total return in hundredths of the bet.
pub fn pays(bet: Bet, dice: [u8; 2]) -> u32 {
    match (bet, dice[0] + dice[1]) {
        (Bet::Under, ..=6) | (Bet::Over, 8..) => 230,
        (Bet::Seven, 7) => MAX_HUNDREDTHS,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fair::outcome;

    #[test]
    fn exact_returns() {
        let total = |bet| -> u32 {
            (1..=6)
                .flat_map(|a| (1..=6).map(move |b| pays(bet, [a, b])))
                .sum()
        };
        assert_eq!(total(Bet::Under), 3_450); // / 36 = 95.83%
        assert_eq!(total(Bet::Over), 3_450);
        assert_eq!(total(Bet::Seven), 3_480); // / 36 = 96.67%
        assert_eq!(pays(Bet::Seven, [3, 4]), MAX_HUNDREDTHS);
        assert_eq!(pays(Bet::Under, [1, 5]), 230);
        assert_eq!(pays(Bet::Over, [1, 5]), 0);
    }

    #[test]
    fn every_face_is_equally_likely() {
        let mut faces = [[0u32; 6]; 2];
        for n in 0..600_000 {
            let dice = roll(&mut Stream::new(outcome(&[1; 32], &[2; 32], n)));
            for (die, face) in dice.into_iter().enumerate() {
                faces[die][face as usize - 1] += 1;
            }
        }
        for count in faces.into_iter().flatten() {
            assert!((98_500..=101_500).contains(&count), "{faces:?}");
        }
    }
}
