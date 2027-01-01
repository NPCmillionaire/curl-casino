//! The shared crash round as text.

use super::{commas, times, Style, BOLD_GREEN, DIM, GREEN, RED, YELLOW};
use crate::crash::{SeatView, Stage, View};
use crate::store::{hex, CrashRound};
use engine::crash::MAX_HUNDREDTHS;
use engine::money;

const TRACK: f64 = 34.0;
const SEATS: usize = 4;

/// Eight lines drawn from row 6 of the script's screen. Each frame says where
/// it goes, because the script writes to the same terminal in between.
pub fn crash_frame(view: &View, style: Style) -> String {
    let reached = match view.stage {
        Stage::Running { hundredths } => hundredths,
        Stage::Over { point, .. } => point,
        _ => 100,
    };
    let (headline, code) = match view.stage {
        Stage::Open => ("Bet to start a round".into(), YELLOW),
        Stage::Betting { ms_left } => {
            let secs = ms_left.div_ceil(1_000);
            (format!("Climbing in {secs}"), YELLOW)
        }
        Stage::Running { .. } => (exact(reached), BOLD_GREEN),
        Stage::Over { point, .. } if point == MAX_HUNDREDTHS => {
            ("100x! Everyone still in is paid".into(), BOLD_GREEN)
        }
        Stage::Over { .. } => (format!("CRASHED at {}", exact(reached)), RED),
    };
    let over = matches!(view.stage, Stage::Over { .. });
    let length = (reached as f64 / 100.0).ln() / 100f64.ln() * TRACK;
    let track = format!(
        "{}{}",
        style.pick("━", "=").repeat(length as usize),
        style.pick("●", "*")
    );
    let track = match view.stage {
        Stage::Running { .. } | Stage::Over { .. } => style.paint(&track, code),
        _ => "".into(),
    };
    let mut lines = vec![
        format!("  {}", style.paint(&headline, code)),
        format!("  {track}"),
        "".into(),
    ];

    let shown = match view.seats.len() {
        n if n > SEATS => SEATS - 1,
        n => n,
    };
    lines.extend(
        view.seats[..shown]
            .iter()
            .map(|s| seat_line(s, over, style)),
    );
    if view.seats.len() > shown {
        lines.push(format!("  and {} more", view.seats.len() - shown));
    }
    lines.resize(3 + SEATS, "".into());
    let hash = &hex(&view.commitment)[..16];
    lines.push(style.paint(&format!("  round {}  hash {hash}", view.round), DIM));

    let body: String = lines.iter().map(|l| format!("{l}\x1b[K\n")).collect();
    format!("\x1b[6;1H{body}")
}

fn seat_line(seat: &SeatView, over: bool, style: Style) -> String {
    let status = match (seat.cashed, seat.auto) {
        (Some(at), _) => {
            let payout = money::payout(seat.bet, at).unwrap_or(0);
            style.paint(&format!("{} +{}", times(at), commas(payout)), GREEN)
        }
        (None, _) if over => style.paint("lost", DIM),
        (None, Some(auto)) => format!("auto {}", times(auto)),
        (None, None) => "".into(),
    };
    let mark = if seat.mine { ">" } else { " " };
    format!("{mark} {:<16} {:>3}  {status}", seat.player, seat.bet)
}

/// Always two decimals, so a climbing number does not change width.
fn exact(hundredths: u32) -> String {
    format!("{}.{:02}x", hundredths / 100, hundredths % 100)
}

/// Everything needed to check a finished round.
pub fn crash_round_text(round: &CrashRound) -> String {
    let mut text = format!(
        "crash round  {}\ncommitment   {}\n",
        round.id,
        hex(&round.commitment)
    );
    let Some(shown) = &round.revealed else {
        text.push_str("\nNot finished. The seed is shown here after the crash.\n");
        return text;
    };
    text.push_str(&format!("server seed  {}\n", hex(&shown.server_seed)));
    match shown.point {
        Some(point) => text.push_str(&format!(
            "client seed  {}\nnonce        {}\ncrashed at   {}\n",
            hex(&shown.client_seed),
            round.id,
            exact(point)
        )),
        None => text.push_str("\nVoid: the server restarted. Open bets were refunded.\n"),
    }
    text.push_str("\nBets, in order, each with its player's value:\n");
    for bet in &round.bets {
        let result = match bet.cashed_at {
            Some(at) => format!("out at {} for {}", times(at), commas(bet.payout)),
            None if round.void => "refunded".into(),
            None => "lost".into(),
        };
        text.push_str(&format!(
            "  {} bet {}, {result}\n    {}\n",
            bet.player,
            bet.bet,
            hex(&bet.client_seed)
        ));
    }
    text.push_str(
        "
The commitment is the SHA-256 of the server seed. Players were shown it
before betting. The client seed is the SHA-256 of the values above, joined
in order. Steps to recompute the crash point: engine/README.md
",
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::plain;

    fn seat(name: &str, mine: bool, auto: Option<u32>, cashed: Option<u32>) -> SeatView {
        SeatView {
            player: name.into(),
            bet: 500,
            auto,
            cashed,
            mine,
        }
    }

    fn view(stage: Stage, seats: Vec<SeatView>) -> View {
        View {
            round: 9_999_999,
            commitment: [0xab; 32],
            stage,
            seats,
        }
    }

    fn stages() -> Vec<Stage> {
        vec![
            Stage::Open,
            Stage::Betting { ms_left: 9_001 },
            Stage::Running { hundredths: 100 },
            Stage::Running { hundredths: 9_999 },
            Stage::Over {
                point: 100,
                ms_left: 5_000,
            },
            Stage::Over {
                point: 10_000,
                ms_left: 0,
            },
        ]
    }

    #[test]
    fn headlines() {
        let first = |stage| {
            let text = plain(&crash_frame(&view(stage, vec![]), Style::Mono));
            text.lines().next().unwrap().trim().to_string()
        };
        assert_eq!(first(Stage::Open), "Bet to start a round");
        assert_eq!(first(Stage::Betting { ms_left: 9_001 }), "Climbing in 10");
        assert_eq!(first(Stage::Running { hundredths: 240 }), "2.40x");
        assert_eq!(
            first(Stage::Over {
                point: 247,
                ms_left: 9
            }),
            "CRASHED at 2.47x"
        );
        assert!(first(Stage::Over {
            point: 10_000,
            ms_left: 9
        })
        .starts_with("100x!"));
    }

    #[test]
    fn seats_show_how_they_did() {
        let seats = || {
            vec![
                seat("guest-999999", true, Some(250), None),
                seat("guest-2", false, None, Some(10_000)),
            ]
        };
        let text = plain(&crash_frame(
            &view(Stage::Running { hundredths: 150 }, seats()),
            Style::Mono,
        ));
        assert!(text.contains("> guest-999999") && text.contains("auto 2.5x"));
        assert!(text.contains("100x +50,000") && !text.contains("lost"));
        let text = plain(&crash_frame(
            &view(
                Stage::Over {
                    point: 150,
                    ms_left: 0,
                },
                seats(),
            ),
            Style::Mono,
        ));
        assert!(text.contains("lost") && !text.contains("auto"));
    }

    #[test]
    fn a_crowd_is_summed_up() {
        let seats = |n| {
            (0..n)
                .map(|i| seat(&format!("p{i}"), false, None, None))
                .collect()
        };
        let four = crash_frame(&view(Stage::Open, seats(4)), Style::Mono);
        assert!(four.contains("p3") && !four.contains("more"));
        let many = crash_frame(&view(Stage::Open, seats(9)), Style::Mono);
        assert!(many.contains("p2") && !many.contains("p3") && many.contains("and 6 more"));
    }

    #[test]
    fn every_frame_fits() {
        for stage in stages() {
            let seats = (0..5)
                .map(|n| {
                    seat(
                        "a-name-16-chars-",
                        n == 0,
                        Some(9_999),
                        (n > 1).then_some(10_000),
                    )
                })
                .collect();
            let view = view(stage, seats);
            for style in [Style::Color, Style::Mono, Style::Ascii] {
                let frame = crash_frame(&view, style);
                assert!(frame.starts_with("\x1b[6;1H"));
                assert_eq!(frame.matches('\n').count(), 8);
                for line in plain(&frame).lines() {
                    assert!(line.chars().count() <= 40, "{line:?}");
                }
                assert!(style != Style::Ascii || frame.is_ascii());
                assert_eq!(style == Style::Color, frame.contains("\x1b[0m"));
            }
        }
    }
}
