//! The games played with one key: what was bet, and what came up.

use engine::baccarat::{self, Hand};
use engine::coinflip::{self, Side};
use engine::dice;
use engine::fair::Stream;
use engine::slot1::{self, Spin};
use engine::{buffalo, fortune};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Play {
    Slots,
    Buffalo,
    Fortune,
    Coinflip(Side),
    Dice(dice::Bet),
    Baccarat(baccarat::Bet),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Slots(Spin),
    Buffalo(buffalo::Spin),
    Fortune(fortune::Spin),
    Coinflip(Side),
    Dice([u8; 2]),
    Baccarat(Hand),
}

impl Play {
    pub const ALL: [Play; 11] = [
        Play::Slots,
        Play::Buffalo,
        Play::Fortune,
        Play::Coinflip(Side::Heads),
        Play::Coinflip(Side::Tails),
        Play::Dice(dice::Bet::Under),
        Play::Dice(dice::Bet::Seven),
        Play::Dice(dice::Bet::Over),
        Play::Baccarat(baccarat::Bet::Player),
        Play::Baccarat(baccarat::Bet::Banker),
        Play::Baccarat(baccarat::Bet::Tie),
    ];

    /// The names used in URLs and the database. Slots have an empty pick.
    pub fn names(self) -> (&'static str, &'static str) {
        match self {
            Play::Slots => ("slots", ""),
            Play::Buffalo => ("buffalo", ""),
            Play::Fortune => ("fortune", ""),
            Play::Coinflip(Side::Heads) => ("coinflip", "heads"),
            Play::Coinflip(Side::Tails) => ("coinflip", "tails"),
            Play::Dice(dice::Bet::Under) => ("dice", "under"),
            Play::Dice(dice::Bet::Seven) => ("dice", "seven"),
            Play::Dice(dice::Bet::Over) => ("dice", "over"),
            Play::Baccarat(baccarat::Bet::Player) => ("baccarat", "player"),
            Play::Baccarat(baccarat::Bet::Banker) => ("baccarat", "banker"),
            Play::Baccarat(baccarat::Bet::Tie) => ("baccarat", "tie"),
        }
    }

    pub fn parse(game: &str, pick: &str) -> Option<Play> {
        Play::ALL.into_iter().find(|p| p.names() == (game, pick))
    }

    /// The result and its total return in hundredths of the bet.
    pub fn settle(self, s: &mut Stream) -> (Outcome, u32) {
        match self {
            Play::Slots => {
                let spin = slot1::spin(s);
                (Outcome::Slots(spin), spin.hundredths)
            }
            Play::Buffalo => {
                let spin = buffalo::spin(s);
                (Outcome::Buffalo(spin), spin.hundredths)
            }
            Play::Fortune => {
                let spin = fortune::spin(s);
                (Outcome::Fortune(spin), spin.hundredths)
            }
            Play::Coinflip(pick) => {
                let side = coinflip::flip(s);
                (Outcome::Coinflip(side), coinflip::pays(pick, side))
            }
            Play::Dice(bet) => {
                let roll = dice::roll(s);
                (Outcome::Dice(roll), dice::pays(bet, roll))
            }
            Play::Baccarat(bet) => {
                let hand = baccarat::deal(s);
                (Outcome::Baccarat(hand), baccarat::pays(bet, hand.winner))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for play in Play::ALL {
            let (game, pick) = play.names();
            assert_eq!(Play::parse(game, pick), Some(play));
        }
        for (game, pick) in [
            ("slots", "heads"),
            ("coinflip", ""),
            ("dice", "tie"),
            ("", ""),
        ] {
            assert_eq!(Play::parse(game, pick), None);
        }
    }
}
