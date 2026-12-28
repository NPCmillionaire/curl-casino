//! Punto banco from a fresh eight-deck shoe every hand.

use crate::fair::Stream;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bet {
    Player,
    Banker,
    Tie,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Winner {
    Player,
    Banker,
    Tie,
}

/// Cards are `0..=51`, in deal order; the third is `None` if not drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hand {
    pub player: [Option<u8>; 3],
    pub banker: [Option<u8>; 3],
    pub player_total: u8,
    pub banker_total: u8,
    pub winner: Winner,
}

pub const MAX_HUNDREDTHS: u32 = 900;

const SHOE: usize = 8 * 52;

/// Rank is `card % 13` with 0 as the ace; tens and faces count 0.
pub fn card_value(card: u8) -> u8 {
    match card % 13 {
        rank @ 0..=8 => rank + 1,
        _ => 0,
    }
}

/// Whether the banker draws, given the value of the player's third card.
/// Naturals are settled before this is asked.
pub fn banker_draws(banker_total: u8, player_third: Option<u8>) -> bool {
    match (banker_total, player_third) {
        (0..=2, _) => true,
        (total, None) => total <= 5,
        (3, Some(third)) => third != 8,
        (4, Some(third)) => (2..=7).contains(&third),
        (5, Some(third)) => (4..=7).contains(&third),
        (6, Some(third)) => (6..=7).contains(&third),
        _ => false,
    }
}

/// Plays a hand, asking for cards in the order player, banker, player,
/// banker, player's third, banker's third.
pub fn play(mut next_card: impl FnMut() -> u8) -> Hand {
    let (p1, b1, p2, b2) = (next_card(), next_card(), next_card(), next_card());
    let mut player = [Some(p1), Some(p2), None];
    let mut banker = [Some(b1), Some(b2), None];

    if total(&player) < 8 && total(&banker) < 8 {
        if total(&player) <= 5 {
            player[2] = Some(next_card());
        }
        if banker_draws(total(&banker), player[2].map(card_value)) {
            banker[2] = Some(next_card());
        }
    }

    let (player_total, banker_total) = (total(&player), total(&banker));
    Hand {
        player,
        banker,
        player_total,
        banker_total,
        winner: match player_total.cmp(&banker_total) {
            core::cmp::Ordering::Greater => Winner::Player,
            core::cmp::Ordering::Less => Winner::Banker,
            core::cmp::Ordering::Equal => Winner::Tie,
        },
    }
}

/// Shuffles a fresh shoe front to back and plays a hand. A hand uses at most
/// six cards, so only the first six positions need shuffling.
pub fn deal(s: &mut Stream) -> Hand {
    let mut shoe: [u16; SHOE] = core::array::from_fn(|i| i as u16);
    for i in 0..6 {
        shoe.swap(i, i + s.below((SHOE - i) as u32) as usize);
    }
    let mut cards = shoe.iter().map(|&position| (position % 52) as u8);
    play(|| cards.next().expect("a hand uses at most six cards"))
}

/// Total return in hundredths of the bet. A tie pushes the other two bets.
pub fn pays(bet: Bet, winner: Winner) -> u32 {
    match (bet, winner) {
        (Bet::Player, Winner::Player) => 200,
        (Bet::Banker, Winner::Banker) => 195,
        (Bet::Tie, Winner::Tie) => MAX_HUNDREDTHS,
        (_, Winner::Tie) => 100,
        _ => 0,
    }
}

fn total(cards: &[Option<u8>; 3]) -> u8 {
    cards.iter().flatten().map(|&c| card_value(c)).sum::<u8>() % 10
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fair::outcome;

    /// Plays scripted cards; panics if the hand asks for more than given.
    /// Cards 0..=8 are worth 1..=9 and card 9 is a ten, worth 0.
    fn hand(cards: &[u8]) -> Hand {
        let mut next = cards.iter();
        let hand = play(|| *next.next().expect("drew too many cards"));
        assert_eq!(next.len(), 0, "drew too few cards");
        hand
    }

    #[test]
    fn card_values() {
        let suit = [1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0, 0, 0];
        for card in 0..52 {
            assert_eq!(card_value(card), suit[card as usize % 13]);
        }
    }

    #[test]
    fn banker_table() {
        let draws: [&[u8]; 8] = [
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
            &[0, 1, 2, 3, 4, 5, 6, 7, 9],
            &[2, 3, 4, 5, 6, 7],
            &[4, 5, 6, 7],
            &[6, 7],
            &[],
        ];
        for total in 0..=7 {
            for third in 0..=9 {
                let want = draws[total as usize].contains(&third);
                assert_eq!(banker_draws(total, Some(third)), want, "{total} {third}");
            }
            assert_eq!(banker_draws(total, None), total <= 5, "{total} stood");
        }
    }

    #[test]
    fn natural_stops_drawing() {
        // Deal order is player, banker, player, banker.
        for (cards, winner) in [
            ([7, 9, 9, 9], Winner::Player), // 8 v 0
            ([9, 8, 9, 9], Winner::Banker), // 0 v 9
            ([7, 8, 9, 9], Winner::Banker), // 8 v 9
            ([7, 7, 9, 9], Winner::Tie),    // 8 v 8
        ] {
            let h = hand(&cards);
            assert_eq!((h.player[2], h.banker[2]), (None, None));
            assert_eq!(h.winner, winner);
        }
    }

    #[test]
    fn third_cards() {
        // Player 5 draws a 4 (9); banker 5 draws on a 4 and gets a 3 (8).
        let h = hand(&[4, 4, 9, 9, 3, 2]);
        assert_eq!(h.player, [Some(4), Some(9), Some(3)]);
        assert_eq!(h.banker, [Some(4), Some(9), Some(2)]);
        assert_eq!((h.player_total, h.banker_total), (9, 8));
        assert_eq!(h.winner, Winner::Player);

        // Player stands on 6; banker 5 draws a 2 (7).
        let h = hand(&[5, 4, 9, 9, 1]);
        assert_eq!((h.player[2], h.banker[2]), (None, Some(1)));
        assert_eq!(h.winner, Winner::Banker);

        // Player 0 draws an 8; banker 3 stands on an 8.
        let h = hand(&[9, 2, 9, 9, 7]);
        assert_eq!((h.player[2], h.banker[2]), (Some(7), None));
        assert_eq!((h.player_total, h.banker_total), (8, 3));

        // Player stands on 7, banker stands on 7.
        assert_eq!(hand(&[6, 6, 9, 9]).winner, Winner::Tie);
    }

    #[test]
    fn payouts() {
        assert_eq!(pays(Bet::Player, Winner::Player), 200);
        assert_eq!(pays(Bet::Banker, Winner::Banker), 195);
        assert_eq!(pays(Bet::Tie, Winner::Tie), 900);
        assert_eq!(pays(Bet::Player, Winner::Tie), 100); // push
        assert_eq!(pays(Bet::Banker, Winner::Tie), 100); // push
        assert_eq!(pays(Bet::Tie, Winner::Player), 0);
        assert_eq!(pays(Bet::Tie, Winner::Banker), 0);
        assert_eq!(pays(Bet::Player, Winner::Banker), 0);
        assert_eq!(pays(Bet::Banker, Winner::Player), 0);
    }

    #[test]
    fn frequencies() {
        const HANDS: u64 = 5_000_000;
        let (mut player, mut banker, mut tie) = (0u32, 0u32, 0u32);
        for nonce in 0..HANDS {
            match deal(&mut Stream::new(outcome(&[1; 32], &[2; 32], nonce))).winner {
                Winner::Player => player += 1,
                Winner::Banker => banker += 1,
                Winner::Tie => tie += 1,
            }
        }
        for (count, want) in [(player, 0.4462), (banker, 0.4586), (tie, 0.0952)] {
            let got = count as f64 / HANDS as f64;
            assert!((got - want).abs() < 0.001, "{got} v {want}");
        }
    }
}
