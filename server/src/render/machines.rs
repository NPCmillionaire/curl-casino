//! The Buffalo and Fortune slot machines.

use super::canvas::Canvas;
use super::games::{blinks, steps_left, Art, FLASH};
use super::{Style, CYAN, DIM, GREEN, RED, YELLOW};
use engine::{buffalo, fortune};

const MAGENTA: &str = "35";
const BLUE: &str = "34";
const BROWN: &str = "1;33";

/// Frames for the herd to cross.
const STAMPEDE: usize = 24;
/// Frames for the dragon to cross.
const FLIGHT: usize = 30;

// ---- Buffalo

const BUFFALO_STOPS: [usize; 5] = [9, 13, 17, 21, 25];
/// Extra frames for each reel that could still add to a run of buffalo.
const BUFFALO_WAIT: usize = 7;

pub fn buffalo_stops(spin: &buffalo::Spin) -> [usize; 5] {
    let (herd, _) = buffalo::run(buffalo::Symbol::Buffalo, spin.stops);
    let mut stops = BUFFALO_STOPS;
    for reel in 3..=herd.min(4) {
        for stop in &mut stops[reel..] {
            *stop += BUFFALO_WAIT;
        }
    }
    stops
}

fn stampedes(spin: &buffalo::Spin) -> bool {
    buffalo::run(buffalo::Symbol::Buffalo, spin.stops).0 >= 3 || spin.hundredths >= 1_000
}

pub fn buffalo_party(spin: &buffalo::Spin) -> usize {
    match spin.hundredths {
        0 | 100 => 0,
        _ if stampedes(spin) => STAMPEDE + 14,
        _ => 12,
    }
}

fn buffalo_symbol(symbol: buffalo::Symbol, style: Style) -> (&'static str, &'static str) {
    use buffalo::Symbol::*;
    match symbol {
        Buffalo => (" \\oo/", BROWN),
        Eagle => (" \\V/ ", CYAN),
        Wolf => (" ^w^ ", ""),
        Ace => ("  A  ", RED),
        King => ("  K  ", GREEN),
        Queen => ("  Q  ", MAGENTA),
        Jack => ("  J  ", BLUE),
        Wild => ("WILD ", "1;35"),
        Dust => (style.pick("  ·  ", "  .  "), DIM),
    }
}

pub fn buffalo(art: &mut Art, spin: &buffalo::Spin, f: usize, lit: bool, style: Style) {
    let stops = buffalo_stops(spin);
    let (herd, _) = buffalo::run(buffalo::Symbol::Buffalo, spin.stops);
    // The reel that is being waited for.
    let waiting = (3..=herd.min(4)).find(|r| f >= stops[r - 1] && f < stops[*r]);
    grid(art, 4, 5, if lit { YELLOW } else { "" }, style);
    for (reel, stops_on) in stops.into_iter().enumerate() {
        let left = stops_on.saturating_sub(f);
        let steps = steps_left(left, 32);
        for (row, offset) in [31, 0, 1].into_iter().enumerate() {
            let stop = spin.stops[reel] as usize + steps + offset;
            let symbol = buffalo::at(reel, stop);
            let (text, color) = buffalo_symbol(symbol, style);
            let pays = lit
                && buffalo::PAYS.iter().any(|(paid, _)| {
                    (symbol == *paid || symbol == buffalo::Symbol::Wild)
                        && buffalo::symbol_pays(*paid, spin.stops) > 0
                        && reel < buffalo::run(*paid, spin.stops).0
                });
            let code = match () {
                _ if left > 7 => DIM,
                _ if pays => FLASH,
                _ => color,
            };
            art.put(5 + reel as i32 * 6, row as i32 + 1, text, code);
        }
        if waiting == Some(reel) && blinks(f) {
            for row in 1..4 {
                let wall = style.pick("│", "|");
                art.put(4 + reel as i32 * 6, row, wall, BROWN);
                art.put(10 + reel as i32 * 6, row, wall, BROWN);
            }
        }
    }
    let since = f.saturating_sub(stops[4]);
    if stampedes(spin) && spin.hundredths > 100 && since > 0 && since < STAMPEDE {
        stampede(art, since, style);
    }
}

/// A herd running right to left in front of the reels, trailing dust.
fn stampede(art: &mut Art, f: usize, style: Style) {
    const HERD: [(i32, i32); 4] = [(0, 1), (13, 0), (27, 2), (41, 1)];
    let dust = style.pick(["·:. ·", " .·: ", ":· .·"], [".:. .", " ..: ", ":. .."]);
    for (i, (behind, y)) in HERD.into_iter().enumerate() {
        let x = 38 - f as i32 * 4 + behind;
        let legs = if (f + i).is_multiple_of(2) {
            " /\\   /\\ "
        } else {
            " |\\   |/ "
        };
        art.put(x, y, "\\__/^^^^_ ", BROWN);
        art.put(x, y + 1, "(oo)     )~", BROWN);
        art.put(x, y + 2, &format!("  {legs}"), BROWN);
        for (row, text) in dust.into_iter().enumerate() {
            art.put(x + 11, y + ((row + f) % 3) as i32, text, DIM);
        }
    }
}

// ---- Fortune

const FORTUNE_STOPS: [usize; 3] = [11, 16, 21];
/// When the lines win, the multiplier keeps everyone waiting.
const LUCKY_STOP: usize = 36;

pub fn fortune_settles(spin: &fortune::Spin) -> usize {
    if spin.hundredths > 0 {
        LUCKY_STOP
    } else {
        FORTUNE_STOPS[2]
    }
}

fn dragon_flies(spin: &fortune::Spin) -> bool {
    spin.hundredths >= 800
}

pub fn fortune_party(spin: &fortune::Spin) -> usize {
    match spin.hundredths {
        0 | 100 => 0,
        _ if dragon_flies(spin) => FLIGHT + 12,
        _ => 14,
    }
}

fn fortune_symbol(symbol: fortune::Symbol, style: Style) -> (&'static str, &'static str) {
    use fortune::Symbol::*;
    let (sign, word, color) = match symbol {
        Dragon => ("龍", "DRA", "1;31"),
        Luck => ("福", "FU ", "1;33"),
        Gold => ("金", "AU ", YELLOW),
        Jade => ("玉", "JAD", GREEN),
        Fish => ("魚", "FSH", CYAN),
        Tea => ("茶", "TEA", ""),
    };
    (style.pick(sign, word), color)
}

pub fn fortune(art: &mut Art, spin: &fortune::Spin, f: usize, lit: bool, style: Style) {
    let won = spin.hundredths > 0;
    let lines_in = f >= FORTUNE_STOPS[2];
    let settles = fortune_settles(spin);
    // While the multiplier is still turning, the paying lines are already lit.
    let glow = lit || won && lines_in && (f < settles && blinks(f));
    grid(art, 5, 3, if glow { YELLOW } else { RED }, style);
    for reel in 0..3 {
        let left = FORTUNE_STOPS[reel].saturating_sub(f);
        let steps = steps_left(left, 32);
        for (row, offset) in [31, 0, 1].into_iter().enumerate() {
            let symbol = fortune::at(reel, spin.stops[reel] as usize + steps + offset);
            let (text, color) = fortune_symbol(symbol, style);
            let pays = fortune::LINES
                .iter()
                .any(|line| line[reel] == row && fortune::line_pays(*line, spin.stops) > 0);
            let code = match () {
                _ if left > 7 => DIM,
                _ if pays && glow => FLASH,
                _ => color,
            };
            let x = 7 + reel as i32 * 6;
            art.put(x, row as i32 + 1, text, code);
        }
    }

    // The multiplier reel, in its own small window.
    let left = settles.saturating_sub(f);
    let stop = spin.multiplier_stop as usize + steps_left(left, 32);
    let code = match () {
        _ if left > 7 || lines_in && !won => DIM,
        _ if lit => FLASH,
        _ => "1;33",
    };
    let (top, bottom) = style.pick(("┌────┐", "└────┘"), ("+----+", "+----+"));
    let wall = style.pick("│", "|");
    let edge = if won && lines_in { YELLOW } else { RED };
    art.put(28, 1, top, edge);
    art.put(28, 2, wall, edge);
    art.put(
        29,
        2,
        &format!(" {}x ", fortune::MULTIPLIERS[stop % 32]),
        code,
    );
    art.put(33, 2, wall, edge);
    art.put(28, 3, bottom, edge);

    let since = f.saturating_sub(settles);
    if since > 0 && fortune_party(spin) > since {
        coins(art, since, style);
        if dragon_flies(spin) && since < FLIGHT {
            dragon(art, since, style);
        }
    }
}

/// Coins falling through the empty space around the reels.
fn coins(art: &mut Art, f: usize, style: Style) {
    for (i, x) in [1, 3, 25, 27, 35, 37, 39, 30].into_iter().enumerate() {
        let y = (f + i * 4) % 9;
        if y < 5 && art.is_empty(x, y) {
            art.put(x as i32, y as i32, style.pick("●", "o"), YELLOW);
        }
    }
}

/// A long dragon winding across from the left.
fn dragon(art: &mut Art, f: usize, style: Style) {
    const LENGTH: i32 = 22;
    let head = f as i32 * 9 / 4;
    let height = |x: i32| (2.0 + 1.7 * (x as f64 / 4.0).sin()).round() as i32;
    for back in (1..LENGTH).rev() {
        let x = head - back;
        let scale = match (back, back % 4) {
            (20.., _) => style.pick("~", "~"),
            (_, 0) => style.pick("▲", "^"),
            _ => style.pick("≈", "="),
        };
        let code = if back % 4 == 0 { "1;33" } else { "1;31" };
        art.put(x, height(x), scale, code);
    }
    art.put(head, height(head), "{@>", "1;31");
    if f % 6 < 3 {
        art.put(head + 3, height(head), "~*", "1;33");
    }
}

// ---- Shared

/// The box round a set of reels, each five columns wide and three rows tall.
fn grid<const H: usize>(
    art: &mut Canvas<H>,
    x: i32,
    reels: usize,
    code: &'static str,
    style: Style,
) {
    let row = |left: &str, fill: &str, middle: &str, right: &str| {
        let reels = vec![fill.repeat(5); reels].join(middle);
        format!("{left}{reels}{right}")
    };
    let (top, bar, bottom) = style.pick(
        (
            row("┌", "─", "┬", "┐"),
            row("│", " ", "│", "│"),
            row("└", "─", "┴", "┘"),
        ),
        (
            row("+", "-", "+", "+"),
            row("|", " ", "|", "|"),
            row("+", "-", "+", "+"),
        ),
    );
    for (y, line) in [&top, &bar, &bar, &bar, &bottom].into_iter().enumerate() {
        art.put(x, y as i32, line, code);
    }
}
