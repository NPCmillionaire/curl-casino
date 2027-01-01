//! The moving picture for each game: five rows, drawn from the settled result.

use super::canvas::Canvas;
use super::machines;
use super::{symbol, symbol_color, Style, BOLD_GREEN, CYAN, DIM, RED, YELLOW};
use crate::games::Outcome;
use crate::store::Round;
use engine::baccarat::{self, Hand, Winner};
use engine::coinflip::Side;
use engine::slot1::{Spin, STRIP};

pub type Art = Canvas<5>;

const BOLD: &str = "1";
pub const FLASH: &str = "1;7;33";

/// The frame on which each reel stops. The last one waits longer when the
/// first two match, because three of a kind is still possible.
const REEL_STOPS: [usize; 3] = [13, 19, 25];
const LONG_STOP: usize = 37;
const COIN_LANDS: usize = 26;
const DIE_STOPS: [usize; 2] = [18, 25];
/// Frames from one card leaving the shoe to the next.
const DEAL: usize = 5;
/// Frames a card slides before it turns over.
const SLIDE: usize = 4;

/// The frame on which the result is known.
pub fn settles(outcome: &Outcome) -> usize {
    match outcome {
        Outcome::Slots(spin) => reel_stops(spin)[2],
        Outcome::Buffalo(spin) => machines::buffalo_stops(spin)[4],
        Outcome::Fortune(spin) => machines::fortune_settles(spin),
        Outcome::Coinflip(_) => COIN_LANDS,
        Outcome::Dice(_) => DIE_STOPS[1],
        Outcome::Baccarat(hand) => dealt(hand).count() * DEAL + SLIDE + 1,
    }
}

/// How many frames a win is celebrated for.
pub fn celebration(round: &Round) -> usize {
    match round.outcome {
        Outcome::Buffalo(spin) => return machines::buffalo_party(&spin),
        Outcome::Fortune(spin) => return machines::fortune_party(&spin),
        _ => {}
    }
    match round.hundredths {
        0 | 100 => 0,
        h if h < 1_000 => 10,
        h if h < 5_000 => 24,
        _ => 44,
    }
}

pub fn draw(round: &Round, f: usize, style: Style) -> Art {
    let mut art = Art::new();
    let (settles, party) = (settles(&round.outcome), celebration(round));
    let won = party > 0 && f >= settles;
    let last = f == settles + party;
    // Blinks, and ends lit.
    let lit = won && (last || blinks(f - settles));
    match round.outcome {
        Outcome::Slots(spin) => reels(&mut art, &spin, round.hundredths, f, lit, style),
        Outcome::Buffalo(spin) => machines::buffalo(&mut art, &spin, f, lit, style),
        Outcome::Fortune(spin) => machines::fortune(&mut art, &spin, f, lit, style),
        Outcome::Coinflip(side) => coin(&mut art, side, f, lit, style),
        Outcome::Dice(dice) => two_dice(&mut art, dice, f, lit, style),
        Outcome::Baccarat(hand) => cards(&mut art, &hand, f, style),
    }
    let plain = !matches!(round.outcome, Outcome::Buffalo(_) | Outcome::Fortune(_));
    if won && !last && plain {
        // A new pattern every other frame, or it is only noise.
        art.sparkle((f - settles) / 2, party * 2, style);
    }
    art
}

/// On for two frames, off for two.
pub fn blinks(f: usize) -> bool {
    f % 4 < 2
}

fn reel_stops(spin: &Spin) -> [usize; 3] {
    let [a, b, _] = spin.symbols;
    match REEL_STOPS {
        [first, second, _] if a == b => [first, second, LONG_STOP],
        stops => stops,
    }
}

/// How far a reel is from its stop. It slows, runs one past, then drops back.
pub fn steps_left(frames_left: usize, strip: usize) -> usize {
    match frames_left {
        0 => 0,
        1 => strip - 1,
        n if n <= 7 => (n - 1) * n / 5 + 1,
        n => 9 + (n - 7) * 3,
    }
}

fn reels(art: &mut Art, spin: &Spin, hundredths: u32, f: usize, lit: bool, style: Style) {
    let stops = reel_stops(spin);
    let waiting = stops[2] == LONG_STOP && f >= stops[1] && f < stops[2];
    let frame = if waiting && blinks(f) || lit {
        YELLOW
    } else {
        ""
    };
    let (top, bar, bottom) = style.pick(
        (
            "┌─────┬─────┬─────┐",
            "│     │     │     │",
            "└─────┴─────┴─────┘",
        ),
        (
            "+-----+-----+-----+",
            "|     |     |     |",
            "+-----+-----+-----+",
        ),
    );
    for (y, line) in [top, bar, bar, bar, bottom].into_iter().enumerate() {
        art.put(10, y as i32, line, frame);
    }
    let (left, right) = if lit || waiting && blinks(f) {
        (">>", "<<")
    } else {
        (" >", "< ")
    };
    art.put(7, 2, left, frame);
    art.put(30, 2, right, frame);

    let [a, b, c] = spin.symbols;
    let paying = match hundredths {
        0 => 0,
        100 => 1,
        _ if a == b && b == c => 3,
        _ => 2,
    };
    for (i, stop) in spin.stops.into_iter().enumerate() {
        let left = stops[i].saturating_sub(f);
        let steps = steps_left(left, STRIP.len());
        for (row, offset) in [STRIP.len() - 1, 0, 1].into_iter().enumerate() {
            let shown = STRIP[(stop as usize + steps + offset) % STRIP.len()];
            let code = match () {
                _ if left > 7 => DIM,
                _ if row == 1 && i < paying && lit => FLASH,
                _ if row != 1 && f >= stops[2] => DIM,
                _ => symbol_color(shown),
            };
            let text = format!("  {}  ", symbol(shown, style));
            art.put(11 + i as i32 * 6, row as i32 + 1, &text, code);
        }
    }
}

fn coin(art: &mut Art, side: Side, f: usize, lit: bool, style: Style) {
    // Turns fast, then slower, and lies flat with the right side up.
    let left = COIN_LANDS.saturating_sub(f) as f64 / COIN_LANDS as f64;
    let half_turns = 7.0 * left.powf(1.6);
    let face = (half_turns * std::f64::consts::PI).cos();
    let shown = if (half_turns.round() as u32).is_multiple_of(2) {
        side
    } else {
        other(side)
    };
    let name = match shown {
        Side::Heads => "HEADS",
        Side::Tails => "TAILS",
    };
    let code = if lit { "1;33" } else { YELLOW };
    let wall = style.pick("│", "|");
    let inner = (face.abs() * 9.0).round() as usize;
    let inner = if inner.is_multiple_of(2) {
        inner + 1
    } else {
        inner
    };
    if face.abs() < 0.12 {
        for y in 0..5 {
            art.put(19, y, style.pick("┃", "|"), code);
        }
        return;
    }
    let x = 19 - inner as i32 / 2 - 1;
    let (tl, tr, bl, br, dash) = style.pick(('╭', '╮', '╰', '╯', "─"), ('.', '.', '\'', '\'', "-"));
    let edge = dash.repeat(inner);
    art.put(x, 0, &format!("{tl}{edge}{tr}"), code);
    art.put(x, 4, &format!("{bl}{edge}{br}"), code);
    for y in 1..4 {
        let text = match y {
            2 if inner >= 7 => name,
            2 if inner >= 3 => &name[..1],
            _ => "",
        };
        art.put(x, y, &format!("{wall}{text:^inner$}{wall}"), code);
    }
}

fn other(side: Side) -> Side {
    match side {
        Side::Heads => Side::Tails,
        Side::Tails => Side::Heads,
    }
}

fn two_dice(art: &mut Art, dice: [u8; 2], f: usize, lit: bool, style: Style) {
    let pip = style.pick('●', 'o');
    let (top, bar, bottom) = style.pick(
        ("┌───────┐", "│       │", "└───────┘"),
        ("+-------+", "|       |", "+-------+"),
    );
    for (i, face) in dice.into_iter().enumerate() {
        let left = DIE_STOPS[i].saturating_sub(f);
        let part = left as f64 / DIE_STOPS[i] as f64;
        // Rolls in from the right. The second die starts behind the first.
        let x = [9, 21][i] + (part * part * [14.0, 24.0][i]).round() as i32;
        // Each roll lasts longer than the one before.
        let rolls = ((left * 2) as f64).sqrt().ceil() as u8;
        let shown = (face - 1 + rolls * 5) % 6 + 1;
        let on_side = rolls % 2 == 1;
        let code = match () {
            _ if lit => "1;33",
            _ if left > 0 => DIM,
            _ => "",
        };
        for (y, line) in [top, bar, bar, bar, bottom].into_iter().enumerate() {
            art.put(x, y as i32, line, code);
        }
        let pips = pips(shown);
        for at in 0..9 {
            let (row, col) = (at / 3, at % 3);
            let on = match on_side {
                true => pips[col][row],
                false => pips[row][col],
            };
            if on {
                let code = if left > 0 { "" } else { BOLD };
                let (x, y) = (x + 2 + col as i32 * 2, row as i32 + 1);
                art.put(x, y, pip.encode_utf8(&mut [0; 4]), code);
            }
        }
    }
}

fn pips(face: u8) -> [[bool; 3]; 3] {
    let corner = face >= 4;
    let slant = face >= 2;
    let side = face == 6;
    [
        [slant, false, corner],
        [side, face % 2 == 1, side],
        [corner, false, slant],
    ]
}

/// The cards in the order they are dealt: hand (0 is the player), place, card.
fn dealt(hand: &Hand) -> impl Iterator<Item = (usize, usize, u8)> + '_ {
    (0..3).flat_map(move |place| {
        [hand.player, hand.banker]
            .into_iter()
            .enumerate()
            .filter_map(move |(who, cards)| Some((who, place, cards[place]?)))
    })
}

fn cards(art: &mut Art, hand: &Hand, f: usize, style: Style) {
    let settled = f >= settles(&Outcome::Baccarat(*hand));
    let won = [hand.winner != Winner::Banker, hand.winner != Winner::Player];
    let mut totals = [0; 2];
    for (n, (who, place, card)) in dealt(hand).enumerate() {
        let Some(age) = f.checked_sub(n * DEAL) else {
            break;
        };
        let home = [2, 21][who] + place as i32 * 5;
        // Out of the shoe at the top right, slowing down as it arrives.
        let left = SLIDE.saturating_sub(age) as i32;
        let x = home + (35 - home) * left * left / (SLIDE * SLIDE) as i32;
        match age {
            _ if age < SLIDE => face_down(art, x, style),
            SLIDE => {
                for y in 1..4 {
                    art.put(x + 2, y, style.pick("│", "|"), CYAN);
                }
            }
            _ => {
                totals[who] += baccarat::card_value(card);
                let code = if settled && !won[who] { DIM } else { "" };
                face_up(art, x, card, code, style);
            }
        }
    }
    for (who, name) in ["PLAYER", "BANKER"].into_iter().enumerate() {
        let code = match () {
            _ if !settled => "",
            _ if won[who] => BOLD_GREEN,
            _ => DIM,
        };
        let text = format!("{name}  {}", totals[who] % 10);
        art.put([2, 21][who], 0, &text, code);
    }
    if settled {
        let text = match hand.winner {
            Winner::Player => "PLAYER WINS",
            Winner::Banker => "BANKER WINS",
            Winner::Tie => "TIE",
        };
        let x = if hand.winner == Winner::Banker { 21 } else { 2 };
        art.put(x, 4, text, BOLD);
    }
}

fn face_down(art: &mut Art, x: i32, style: Style) {
    let rows = style.pick(["┌───┐", "│▒▒▒│", "└───┘"], ["+---+", "|###|", "+---+"]);
    for (y, row) in rows.into_iter().enumerate() {
        art.put(x, y as i32 + 1, row, CYAN);
    }
}

fn face_up(art: &mut Art, x: i32, card: u8, code: &'static str, style: Style) {
    let rows = style.pick(["┌───┐", "│   │", "└───┘"], ["+---+", "|   |", "+---+"]);
    for (y, row) in rows.into_iter().enumerate() {
        art.put(x, y as i32 + 1, row, code);
    }
    let red = matches!(card / 13, 1 | 2);
    let code = if red && code.is_empty() { RED } else { code };
    art.put(x + 1, 2, &card_name(card, style), code);
}

/// Rank and suit. Suits do not affect the game.
pub fn card_name(card: u8, style: Style) -> String {
    const RANKS: [&str; 13] = [
        "A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K",
    ];
    let marks = style.pick(["♠", "♥", "♦", "♣"], ["s", "h", "d", "c"]);
    let card = card as usize;
    format!("{}{}", RANKS[card % 13], marks[card / 13])
}
