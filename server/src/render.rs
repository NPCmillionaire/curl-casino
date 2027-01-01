//! Turns settled rounds and the lobby into text for a terminal.

mod canvas;
mod crash;
mod games;
mod machines;

pub use crash::{crash_frame, crash_round_text};

use crate::games::{Outcome, Play};
use crate::store::{hex, Lobby, Round};
use engine::coinflip::Side;
use engine::fair::prev_seed;
use engine::slot1::Symbol;
use engine::{buffalo, fortune};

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

/// Between frames.
pub const FRAME_MS: u64 = 50;

/// The animation, 8 lines a frame. Every frame after the first starts by
/// moving back over the one before it. The last one shows everything.
pub fn frames(round: &Round, style: Style) -> Vec<String> {
    let last = games::settles(&round.outcome) + games::celebration(round);
    (0..=last)
        .map(|f| {
            let mut lines = games::draw(round, f, style).lines(style);
            lines.extend(status(round, f, style));
            let back = if f == 0 { "" } else { "\x1b[8A\r" };
            let body: String = lines.iter().map(|l| format!("{l}\x1b[K\n")).collect();
            format!("{back}{body}")
        })
        .collect()
}

fn status(round: &Round, f: usize, style: Style) -> [String; 3] {
    let bet = bet_text(round);
    let (settles, party) = (
        games::settles(&round.outcome),
        games::celebration(round) as u64,
    );
    let before = round.balance_after - round.payout;
    if f < settles {
        let chips = commas(before);
        return ["".into(), format!("  chips {chips}   {bet}"), "".into()];
    }
    // A win counts up, reaching the full amount on the last frame.
    let counted = match party {
        0 => round.payout,
        _ => round.payout * (f - settles) as u64 / party,
    };
    let done = counted == round.payout;
    let result = if round.payout == 0 {
        style.paint("no win", DIM)
    } else if round.hundredths == 100 {
        match round.play {
            Play::Baccarat(_) => "push, bet back".into(),
            _ => "bet back".into(),
        }
    } else {
        let win = format!("WIN {} ({})", commas(counted), times(round.hundredths));
        style.paint(&win, BOLD_GREEN)
    };
    let total = match round.outcome {
        Outcome::Dice([a, b]) => format!("total {}   ", a + b),
        _ => "".into(),
    };
    let next = &hex(&round.next_commitment)[..16];
    [
        format!("  {total}{result}"),
        format!("  chips {}   {bet}", commas(before + counted)),
        if done {
            style.paint(&format!("  round {}  next {next}", round.id), DIM)
        } else {
            "".into()
        },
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

fn list(numbers: &[u8]) -> String {
    let text: Vec<String> = numbers.iter().map(u8::to_string).collect();
    text.join(",")
}

/// Everything needed to check a finished round.
pub fn round_text(round: &Round) -> String {
    let result = match round.outcome {
        Outcome::Slots(spin) => {
            let [a, b, c] = spin.stops;
            let symbols = spin.symbols.map(|s| symbol(s, Style::Mono)).join(" ");
            format!("{symbols}  (stops {a},{b},{c})")
        }
        Outcome::Buffalo(spin) => {
            let rows = (0..3).map(|row| {
                let shown = (0..5).map(|reel| {
                    let strip = buffalo::STRIPS[reel];
                    strip[(spin.stops[reel] as usize + 31 + row) % 32] as char
                });
                shown.collect::<String>()
            });
            let rows: Vec<String> = rows.collect();
            format!("{}  (stops {})", rows.join(" / "), list(&spin.stops))
        }
        Outcome::Fortune(spin) => {
            let rows = (0..3).map(|row| {
                let shown = (0..3).map(|reel| {
                    let strip = fortune::STRIPS[reel];
                    strip[(spin.stops[reel] as usize + 31 + row) % 32] as char
                });
                shown.collect::<String>()
            });
            let rows: Vec<String> = rows.collect();
            format!(
                "{} times {}  (stops {},{})",
                rows.join(" / "),
                spin.multiplier(),
                list(&spin.stops),
                spin.multiplier_stop
            )
        }
        Outcome::Coinflip(Side::Heads) => "heads".into(),
        Outcome::Coinflip(Side::Tails) => "tails".into(),
        Outcome::Dice([a, b]) => format!("{a} and {b}, total {}", a + b),
        Outcome::Baccarat(hand) => {
            let list = |cards: [Option<u8>; 3]| {
                let cards: Vec<String> = cards
                    .into_iter()
                    .flatten()
                    .map(|c| games::card_name(c, Style::Mono))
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
  Help     curl {url}/how-to-play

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

pub fn lobby_html(lobby: &Lobby, url: &str) -> String {
    let text = lobby_text(lobby, url) + "\n  Paste the Play line into a terminal.\n";
    page("Curl Casino", &text)
}

/// Plain text as a web page, with links to the others.
pub fn page(title: &str, text: &str) -> String {
    let text = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!doctype html>
<html lang=\"en\">
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width\">
<title>{title}</title>
<style>
body {{ background: #111; color: #ddd; margin: 2rem 1rem; }}
pre {{ font: 1rem/1.5 ui-monospace, Menlo, Consolas, monospace; white-space: pre-wrap; }}
a {{ color: inherit; }}
</style>
<pre>
  <a href=\"/\">home</a>   <a href=\"/how-to-play\">how to play</a>   <a href=\"/fair-play\">fair play</a>
{text}</pre>
</html>
"
    )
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
    use engine::baccarat::{self, Winner};
    use engine::fair::{outcome, Stream};
    use engine::slot1::STRIP;

    const STYLES: [Style; 3] = [Style::Color, Style::Mono, Style::Ascii];

    fn round(play: Play, n: u64) -> Round {
        let (server_seed, client_seed) = ([7; 32], [9; 32]);
        let mut s = Stream::new(outcome(&server_seed, &client_seed, n));
        let (outcome, hundredths) = play.settle(&mut s);
        Round {
            id: 9_999_999,
            player: "guest-999999".into(),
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
    fn result_appears_only_once_settled() {
        for play in Play::ALL {
            for n in 0..50 {
                let r = round(play, n);
                let all = frames(&r, Style::Mono);
                let settles = games::settles(&r.outcome);
                for (f, frame) in all.iter().enumerate() {
                    let told = ["WIN", "no win", "bet back"]
                        .iter()
                        .any(|words| frame.contains(words));
                    assert_eq!(told, f >= settles, "{play:?} {n} frame {f}");
                }
            }
        }
    }

    #[test]
    fn winnings_count_up_to_the_payout() {
        for play in Play::ALL {
            for n in 0..200 {
                let r = round(play, n);
                let all = frames(&r, Style::Mono);
                let counted: Vec<u64> = all
                    .iter()
                    .filter_map(|f| {
                        let (_, n) = f.split_once("WIN ")?;
                        n.split_once(" (")?.0.replace(',', "").parse().ok()
                    })
                    .collect();
                assert_eq!(!counted.is_empty(), r.hundredths > 100);
                assert!(counted.is_sorted());
                if let Some((last, rest)) = counted.split_last() {
                    assert_eq!(*last, r.payout);
                    assert!(rest.iter().all(|n| *n < r.payout));
                }
                // The round number says the animation is over.
                let ends = all.iter().filter(|f| f.contains("round 9999999")).count();
                assert_eq!(ends, 1);
            }
        }
    }

    #[test]
    fn short_when_lost_and_never_long() {
        for play in Play::ALL {
            for n in 0..400 {
                let r = round(play, n);
                let ms = frames(&r, Style::Mono).len() as u64 * FRAME_MS;
                let most = if r.payout == 0 { 2_000 } else { 4_500 };
                assert!(ms <= most, "{play:?} {n}: {ms} ms");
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
                            let wide: usize = line.chars().map(canvas::columns).sum();
                            assert!(wide <= 40, "{line:?}");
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
            assert!(all.len() > 20);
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
                player: "guest-999999".into(),
                game: "slots".into(),
                payout: 750,
                hundredths: 7_500,
            }],
        };
        let text = lobby_text(&lobby, "http://x");
        assert!(text.contains("12 playing") && text.contains("and 2 more"));
        assert!(text.contains("guest-999999"));
        let html = lobby_html(&lobby, "http://x");
        assert!(html.contains("&lt;b&gt;0") && !html.contains("<b>0"));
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
