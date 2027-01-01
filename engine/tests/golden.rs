//! Published fixtures: `game seed_hex client_seed_hex nonce result`.
//! Regenerate with `UPDATE_GOLDEN=1 cargo test -p engine --test golden`.

use engine::baccarat::{self, Winner};
use engine::coinflip::{self, Side};
use engine::fair::{outcome, Hash, Stream};
use engine::{buffalo, crash, dice, fortune, slot1, slot2};
use std::fmt::Write;

type Game = (&'static str, fn(&mut Stream) -> String);

const PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden.txt");
const CLIENT_SEED: Hash = [0xaa; 32];

fn hex(h: &Hash) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

fn join(numbers: impl IntoIterator<Item = u8>) -> String {
    let text: Vec<String> = numbers.into_iter().map(|n| n.to_string()).collect();
    text.join(",")
}

fn slot1_line(s: &mut Stream) -> String {
    let spin = slot1::spin(s);
    format!("stops={} pays={}", join(spin.stops), spin.hundredths)
}

fn slot2_line(s: &mut Stream) -> String {
    format!("pays={}", slot2::spin(s, |_| {}))
}

fn baccarat_line(s: &mut Stream) -> String {
    let hand = baccarat::deal(s);
    let winner = match hand.winner {
        Winner::Player => "player",
        Winner::Banker => "banker",
        Winner::Tie => "tie",
    };
    let player = join(hand.player.into_iter().flatten());
    let banker = join(hand.banker.into_iter().flatten());
    format!("player={player} banker={banker} winner={winner}")
}

fn coinflip_line(s: &mut Stream) -> String {
    match coinflip::flip(s) {
        Side::Heads => "heads".into(),
        Side::Tails => "tails".into(),
    }
}

fn dice_line(s: &mut Stream) -> String {
    format!("dice={}", join(dice::roll(s)))
}

fn buffalo_line(s: &mut Stream) -> String {
    let spin = buffalo::spin(s);
    format!("stops={} pays={}", join(spin.stops), spin.hundredths)
}

fn fortune_line(s: &mut Stream) -> String {
    let spin = fortune::spin(s);
    let (stops, multiplier) = (join(spin.stops), spin.multiplier());
    format!(
        "stops={stops} multiplier={multiplier} pays={}",
        spin.hundredths
    )
}

#[test]
fn golden_vectors() {
    let seed: Hash = std::array::from_fn(|i| i as u8);
    let games: [Game; 8] = [
        ("slot1", slot1_line),
        ("slot2", slot2_line),
        ("baccarat", baccarat_line),
        ("coinflip", coinflip_line),
        ("dice", dice_line),
        ("crash", |s| format!("point={}", crash::point(s))),
        ("buffalo", buffalo_line),
        ("fortune", fortune_line),
    ];
    let mut actual = String::new();
    for (game, line) in games {
        for nonce in 0..20 {
            let result = line(&mut Stream::new(outcome(&seed, &CLIENT_SEED, nonce)));
            let (seed, client) = (hex(&seed), hex(&CLIENT_SEED));
            writeln!(actual, "{game} {seed} {client} {nonce} {result}").unwrap();
        }
    }
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::write(PATH, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(PATH).expect("golden.txt is missing");
    for (got, want) in actual.lines().zip(expected.lines()) {
        assert_eq!(got, want);
    }
    assert_eq!(actual.lines().count(), expected.lines().count());
}
