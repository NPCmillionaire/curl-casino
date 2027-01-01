//! Turns settled rounds and the lobby into text for a terminal.

mod crash;

pub use crash::{crash_frame, crash_round_text};

use crate::games::{Outcome, Play};
use crate::store::{hex, Lobby, Round};
use engine::baccarat::{self, Hand, Winner};
use engine::coinflip::Side;
use engine::fair::prev_seed;
use engine::slot1::{Spin, Symbol, STRIP};

const FRAMES: usize = 15;
const LAST: usize = FRAMES - 1;
/// The frame on which each reel stops.
const REEL_STOPS: [usize; 3] = [6, 10, LAST];
/// The frame on which each die stops.
const DIE_STOPS: [usize; 2] = [8, LAST];
/// The frame on which each card is turned over, player's cards first.
const CARD_TURNS: [[usize; 3]; 2] = [[1, 5, 9], [3, 7, 11]];

const GREEN: &str = "32";
const YELLOW: &str = "33";
const RED: &str = "31";
const CYAN: &str = "36";
const DIM: &str = "2";
const BOLD_GREEN: &str = "1;32";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Color,
    Mono,
    Ascii,
}

impl Style {
    fn paint(self, text: &str, code: &str) -> String {
        match self {
            Style::Color => format!("\x1b[{code}m{text}\x1b[0m"),
            _ => text.into(),
        }
    }

    fn pick<T>(self, unicode: T, ascii: T) -> T {
        match self {
            Style::Ascii => ascii,
            _ => unicode,
        }
    }
}

/// The animation, 8 lines a frame. Every frame after the first starts by
/// moving back over the one before it. The last one shows the result.
pub fn frames(round: &Round, style: Style) -> Vec<String> {
    (0..FRAMES)
        .map(|f| {
            let mut lines: Vec<String> = match round.outcome {
                Outcome::Slots(spin) => reels(&spin, f, style),
                Outcome::Coinflip(side) => coin(side, f, style),
                Outcome::Dice(dice) => two_dice(dice, f, style),
                Outcome::Baccarat(hand) => cards(&hand, f, style),
            }
            .into();
            lines.extend(status(round, f, style));
            let back = if f == 0 { "" } else { "\x1b[8A\r" };
            let body: String = lines.iter().map(|l| format!("{l}\x1b[K\n")).collect();
            format!("{back}{body}")
        })
        .collect()
}

fn status(round: &Round, f: usize, style: Style) -> [String; 3] {
    let bet = bet_text(round);
    if f < LAST {
        let chips = commas(round.balance_after - round.payout);
        return ["".into(), format!("  chips {chips}   {bet}"), "".into()];
    }
    let result = if round.payout == 0 {
        style.paint("no win", DIM)
    } else if round.hundredths == 100 {
        match round.play {
            Play::Baccarat(_) => "push, bet back".into(),
            _ => "bet back".into(),
        }
    } else {
        let win = format!("WIN {} ({})", commas(round.payout), times(round.hundredths));
        style.paint(&win, BOLD_GREEN)
    };
    let total = match round.outcome {
        Outcome::Dice([a, b]) => format!("total {}   ", a + b),
        _ => "".into(),
    };
    let next = &hex(&round.next_commitment)[..16];
    [
        format!("  {total}{result}"),
        format!("  chips {}   {bet}", commas(round.balance_after)),
        style.paint(&format!("  round {}  next {next}", round.id), DIM),
    ]
}

fn bet_text(round: &Round) -> String {
    match round.play.names() {
        (_, "") => format!("bet {}", round.bet),
        (_, pick) => format!("bet {} on {pick}", round.bet),
    }
}

fn symbol(symbol: Symbol, style: Style) -> &'static str {
    let (unicode, ascii) = match symbol {
        Symbol::Seven => ("7", "7"),
        Symbol::Dollar => ("$", "$"),
        Symbol::Diamond => ("◆", "D"),
        Symbol::Star => ("★", "*"),
        Symbol::Cherry => ("●", "C"),
        Symbol::Bell => ("▲", "B"),
        Symbol::Blank => ("■", "-"),
    };
    style.pick(unicode, ascii)
}

fn symbol_color(symbol: Symbol) -> &'static str {
    match symbol {
        Symbol::Seven | Symbol::Cherry => RED,
        Symbol::Dollar => GREEN,
        Symbol::Diamond => CYAN,
        Symbol::Star | Symbol::Bell => YELLOW,
        Symbol::Blank => DIM,
    }
}

fn reels(spin: &Spin, f: usize, style: Style) -> [String; 5] {
    let side = style.pick("│", "|");
    let row = |offset: usize| {
        let mut line = String::from(side);
        for (stop, stops_on) in spin.stops.into_iter().zip(REEL_STOPS) {
            // A moving reel is as many steps short of its stop as it has frames left.
            let steps = stops_on.saturating_sub(f) * 3;
            let shown = STRIP[(stop as usize + steps + offset) % STRIP.len()];
            let text = style.paint(symbol(shown, style), symbol_color(shown));
            line.push_str(&format!("  {text}  {side}"));
        }
        line
    };
    [
        style
            .pick("      ┌─────┬─────┬─────┐", "      +-----+-----+-----+")
            .into(),
        format!("      {}", row(STRIP.len() - 1)),
        format!("    > {} <", row(0)),
        format!("      {}", row(1)),
        style
            .pick("      └─────┴─────┴─────┘", "      +-----+-----+-----+")
            .into(),
    ]
}

fn coin(side: Side, f: usize, style: Style) -> [String; 5] {
    let shown = match (f, f % 4) {
        (LAST, _) => Some(side),
        (_, 0) => Some(Side::Heads),
        (_, 2) => Some(Side::Tails),
        _ => None, // edge on
    };
    let gold = |line: &str| format!("          {}", style.paint(line, YELLOW));
    let Some(shown) = shown else {
        let edge = gold(style.pick("    ┃", "    |"));
        return [(); 5].map(|()| edge.clone());
    };
    let name = match shown {
        Side::Heads => "HEADS",
        Side::Tails => "TAILS",
    };
    let wall = style.pick("│", "|");
    let blank = gold(&format!("{wall}       {wall}"));
    [
        gold(style.pick("╭───────╮", ".-------.")),
        blank.clone(),
        gold(&format!("{wall} {name} {wall}")),
        blank,
        gold(style.pick("╰───────╯", "'-------'")),
    ]
}

fn two_dice(dice: [u8; 2], f: usize, style: Style) -> [String; 5] {
    let faces: [u8; 2] = std::array::from_fn(|i| {
        if f >= DIE_STOPS[i] {
            dice[i]
        } else {
            (f * 5 / 2 + i * 2) as u8 % 6 + 1
        }
    });
    let pip = style.pick("●", "o");
    let wall = style.pick("│", "|");
    let row = |line: usize| {
        let [a, b] = faces.map(|face| {
            let [l, c, r] = pips(face)[line].map(|on| if on { pip } else { " " });
            format!("{wall} {l} {c} {r} {wall}")
        });
        format!("      {a}   {b}")
    };
    let edge = |part: &str| format!("      {part}   {part}");
    [
        edge(style.pick("┌───────┐", "+-------+")),
        row(0),
        row(1),
        row(2),
        edge(style.pick("└───────┘", "+-------+")),
    ]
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

fn cards(hand: &Hand, f: usize, style: Style) -> [String; 5] {
    let row = |name: &str, cards: [Option<u8>; 3], turns: [usize; 3]| {
        let mut line = format!("  {name}  ");
        let mut total = 0;
        for (i, (card, turn)) in cards.into_iter().zip(turns).enumerate() {
            line.push_str(&match card {
                Some(card) if f >= turn => {
                    total += baccarat::card_value(card);
                    card_text(card, style)
                }
                _ if i < 2 => format!("{}  ", style.pick("▒▒", "##")),
                _ => "    ".into(),
            });
        }
        format!("{line}  {}", total % 10)
    };
    let winner = match hand.winner {
        Winner::Player => "PLAYER WINS",
        Winner::Banker => "BANKER WINS",
        Winner::Tie => "TIE",
    };
    [
        "".into(),
        row("PLAYER", hand.player, CARD_TURNS[0]),
        row("BANKER", hand.banker, CARD_TURNS[1]),
        "".into(),
        if f == LAST {
            format!("  {winner}")
        } else {
            "".into()
        },
    ]
}

/// A card padded to four columns. Suits do not affect the game.
fn card_text(card: u8, style: Style) -> String {
    const RANKS: [&str; 13] = [
        "A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K",
    ];
    let rank = RANKS[card as usize % 13];
    let suit = card as usize / 13;
    let mark = style.pick(["♠", "♥", "♦", "♣"], ["s", "h", "d", "c"])[suit];
    let text = format!("{rank}{mark}");
    let text = match suit {
        1 | 2 => style.paint(&text, RED),
        _ => text,
    };
    format!("{text}{}", " ".repeat(3 - rank.len()))
}

/// Everything needed to check a finished round.
pub fn round_text(round: &Round) -> String {
    let result = match round.outcome {
        Outcome::Slots(spin) => {
            let [a, b, c] = spin.stops;
            let symbols = spin.symbols.map(|s| symbol(s, Style::Mono)).join(" ");
            format!("{symbols}  (stops {a},{b},{c})")
        }
        Outcome::Coinflip(Side::Heads) => "heads".into(),
        Outcome::Coinflip(Side::Tails) => "tails".into(),
        Outcome::Dice([a, b]) => format!("{a} and {b}, total {}", a + b),
        Outcome::Baccarat(hand) => {
            let list = |cards: [Option<u8>; 3]| {
                let cards: Vec<String> = cards
                    .into_iter()
                    .flatten()
                    .map(|c| card_text(c, Style::Mono).trim().to_string())
                    .collect();
                cards.join(" ")
            };
            format!(
                "player {} ({}), banker {} ({})",
                list(hand.player),
                hand.player_total,
                list(hand.banker),
                hand.banker_total
            )
        }
    };
    format!(
        "round        {}
player       {}
game         {}
{}
result       {result}
payout       {}

commitment   {}
server seed  {}
client seed  {}
nonce        {}

The commitment is the SHA-256 of the server seed. The player was shown it
before betting. Steps to recompute the result: engine/README.md
",
        round.id,
        round.player,
        round.play.names().0,
        bet_text(round).replacen("bet ", "bet          ", 1),
        commas(round.payout),
        hex(&prev_seed(&round.server_seed)),
        hex(&round.server_seed),
        hex(&round.client_seed),
        round.nonce,
    )
}

pub fn lobby_text(lobby: &Lobby, url: &str) -> String {
    let mut text = format!(
        "
  CURL CASINO
  play chips only, no real money

  Play     curl -fsSL {url}/play | sh
  Games    slots coinflip dice baccarat crash

"
    );
    match lobby.active.len() {
        0 => text.push_str("  Nobody is playing right now\n"),
        n => {
            text.push_str(&format!("  {n} playing\n"));
            for name in lobby.active.iter().take(10) {
                text.push_str(&format!("    {name}\n"));
            }
            if n > 10 {
                text.push_str(&format!("    and {} more\n", n - 10));
            }
        }
    }
    if !lobby.big_wins.is_empty() {
        text.push_str("\n  Big wins\n");
        for win in &lobby.big_wins {
            text.push_str(&format!(
                "    {} won {} on {} ({})\n",
                win.player,
                commas(win.payout),
                win.game,
                times(win.hundredths)
            ));
        }
    }
    text.push('\n');
    text
}

/// The page for browsers.
pub fn lobby_html(lobby: &Lobby, url: &str) -> String {
    let board = match lobby.active.len() {
        0 => "Tables are open".to_string(),
        n => format!("{n} playing now"),
    };
    let mut wins = String::new();
    if !lobby.big_wins.is_empty() {
        wins.push_str("  <section>\n    <h2>Big wins</h2>\n    <ul class=\"wins\">\n");
        for win in &lobby.big_wins {
            wins.push_str(&format!(
                "      <li>{} won <b>{}</b> on {}, {} the bet</li>\n",
                escape(&win.player),
                commas(win.payout),
                escape(&win.game),
                times(win.hundredths)
            ));
        }
        wins.push_str("    </ul>\n  </section>\n");
    }
    include_str!("lobby.html")
        .replace("@URL@", &escape(url))
        .replace("@BOARD@", &board)
        .replace("@WINS@", &wins)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A multiplier without trailing zeros: 196 is `1.96x`, 400 is `4x`.
pub fn times(hundredths: u32) -> String {
    format!("{}x", hundredths as f64 / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{BigWin, Store};
    use engine::fair::{outcome, Stream};
    use engine::slot1::STRIP;

    const STYLES: [Style; 3] = [Style::Color, Style::Mono, Style::Ascii];

    fn round(play: Play, n: u64) -> Round {
        let (server_seed, client_seed) = ([7; 32], [9; 32]);
        let mut s = Stream::new(outcome(&server_seed, &client_seed, n));
        let (outcome, hundredths) = play.settle(&mut s);
        Round {
            id: 9_999_999,
            player: "<i>guest-999999".into(),
            play,
            outcome,
            hundredths,
            bet: 500,
            server_seed,
            client_seed,
            nonce: n,
            payout: 5 * hundredths as u64,
            balance_after: 999_999_999,
            next_commitment: [0xab; 32],
            created_at: 0,
        }
    }

    /// Removes `ESC [ ... letter` codes and carriage returns.
    pub(super) fn plain(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            match c {
                '\x1b' => while !chars.next().unwrap().is_ascii_alphabetic() {},
                '\r' => {}
                c => out.push(c),
            }
        }
        out
    }

    fn last(round: &Round, style: Style) -> String {
        plain(frames(round, style).last().unwrap())
    }

    #[test]
    fn slots_show_the_stops_and_their_neighbours() {
        for n in 0..200 {
            let r = round(Play::Slots, n);
            let Outcome::Slots(spin) = r.outcome else {
                panic!()
            };
            let text = last(&r, Style::Ascii);
            for (line, offset) in text.lines().skip(1).take(3).zip([31, 0, 1]) {
                let shown: Vec<&str> = line.split('|').skip(1).take(3).map(str::trim).collect();
                let want = spin
                    .stops
                    .map(|s| symbol(STRIP[(s as usize + offset) % 32], Style::Ascii));
                assert_eq!(shown, want);
            }
        }
    }

    #[test]
    fn dice_show_the_right_pips() {
        for n in 0..100 {
            let r = round(Play::Dice(engine::dice::Bet::Over), n);
            let Outcome::Dice(dice) = r.outcome else {
                panic!()
            };
            let text = last(&r, Style::Mono);
            let pips = text.matches('●').count();
            assert_eq!(pips, (dice[0] + dice[1]) as usize);
        }
    }

    #[test]
    fn coin_and_cards_show_the_result() {
        for n in 0..100 {
            let r = round(Play::Coinflip(Side::Heads), n);
            let text = last(&r, Style::Mono);
            let heads = r.outcome == Outcome::Coinflip(Side::Heads);
            assert_eq!(text.contains("HEADS"), heads);
            assert_eq!(text.contains("TAILS"), !heads);
            assert_eq!(text.contains("WIN 980 (1.96x)"), heads, "{text}");
            assert_eq!(text.contains("no win"), !heads);

            let r = round(Play::Baccarat(baccarat::Bet::Player), n);
            let Outcome::Baccarat(hand) = r.outcome else {
                panic!()
            };
            let text = last(&r, Style::Mono);
            let cards = text.matches(['♠', '♥', '♦', '♣']).count();
            let dealt = hand.player.iter().chain(&hand.banker).flatten().count();
            assert_eq!(cards, dealt);
            let winner = match hand.winner {
                Winner::Player => "PLAYER WINS",
                Winner::Banker => "BANKER WINS",
                Winner::Tie => "TIE",
            };
            assert!(text.contains(winner));
            if hand.winner == Winner::Tie {
                assert!(text.contains("push, bet back"));
            }
        }
    }

    #[test]
    fn result_appears_only_in_the_last_frame() {
        for play in Play::ALL {
            let all = frames(&round(play, 3), Style::Mono);
            for frame in &all[..all.len() - 1] {
                assert!(!frame.contains("WIN") && !frame.contains("no win"));
                assert!(!frame.contains("WINS") && !frame.contains("bet back"));
            }
        }
    }

    #[test]
    fn fits_40_columns() {
        for play in Play::ALL {
            for n in 0..50 {
                for style in STYLES {
                    for frame in frames(&round(play, n), style) {
                        for line in plain(&frame).lines() {
                            assert!(line.chars().count() <= 40, "{line:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn styles() {
        for play in Play::ALL {
            for n in 0..50 {
                let r = round(play, n);
                assert!(frames(&r, Style::Ascii).concat().is_ascii());
                for style in [Style::Ascii, Style::Mono] {
                    for code in frames(&r, style).concat().split('\x1b').skip(1) {
                        let end = code.find(|c: char| c.is_ascii_alphabetic()).unwrap();
                        assert_ne!(&code[end..=end], "m");
                    }
                }
            }
        }
        assert!(frames(&round(Play::Slots, 0), Style::Color)
            .concat()
            .contains("\x1b[0m"));
    }

    #[test]
    fn frames_overwrite() {
        for play in Play::ALL {
            let all = frames(&round(play, 1), Style::Color);
            assert_eq!(all.len(), 15);
            for (i, frame) in all.iter().enumerate() {
                assert_eq!(frame.matches('\n').count(), 8);
                assert_eq!(frame.starts_with("\x1b[8A\r"), i > 0);
            }
        }
    }

    #[test]
    fn round_text_has_everything() {
        let r = round(Play::Baccarat(baccarat::Bet::Banker), 4);
        let text = round_text(&r);
        for want in [
            hex(&r.server_seed),
            hex(&r.client_seed),
            hex(&prev_seed(&r.server_seed)),
            "nonce        4".into(),
            "bet          500 on banker".into(),
            format!("payout       {}", commas(r.payout)),
        ] {
            assert!(text.contains(&want), "{want} missing from\n{text}");
        }
        let r = round(Play::Slots, 4);
        let Outcome::Slots(spin) = r.outcome else {
            panic!()
        };
        let [a, b, c] = spin.stops;
        assert!(round_text(&r).contains(&format!("stops {a},{b},{c}")));
    }

    #[test]
    fn lobby() {
        let empty = Store::in_memory().unwrap().lobby(0).unwrap();
        let text = lobby_text(&empty, "http://x");
        assert!(text.contains("curl -fsSL http://x/play | sh"));
        assert!(text.contains("Nobody is playing right now"));

        let lobby = Lobby {
            active: (0..12).map(|n| format!("<b>{n}")).collect(),
            big_wins: vec![BigWin {
                player: "<i>guest-999999".into(),
                game: "slots".into(),
                payout: 750,
                hundredths: 7_500,
            }],
        };
        let text = lobby_text(&lobby, "http://x");
        assert!(text.contains("12 playing") && text.contains("and 2 more"));
        assert!(text.contains("guest-999999"));
        let html = lobby_html(&lobby, "http://x");
        assert!(html.contains("&lt;i&gt;guest") && !html.contains("<i>guest"));
        assert!(html.contains("12 playing now"));
        assert!(html.contains("guest-999999") && html.contains("75x"));
        assert!(html.contains("curl -fsSL http://x/play | sh"));
        assert!(
            !["@URL@", "@BOARD@", "@WINS@"]
                .iter()
                .any(|p| html.contains(p)),
            "a placeholder was left in the page"
        );
        let html = lobby_html(&empty, "http://x");
        assert!(html.contains("Tables are open") && !html.contains("Big wins"));
    }

    #[test]
    fn numbers() {
        assert_eq!(commas(0), "0");
        assert_eq!(commas(999), "999");
        assert_eq!(commas(1_000), "1,000");
        assert_eq!(commas(1_234_567), "1,234,567");
        assert_eq!(times(196), "1.96x");
        assert_eq!(times(230), "2.3x");
        assert_eq!(times(400), "4x");
    }
}
