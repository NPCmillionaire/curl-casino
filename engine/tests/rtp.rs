//! 10M-spin simulations: the return players actually get must match the design.

use engine::fair::{outcome, Stream};
use engine::{slot1, slot2};

const SPINS: u64 = 10_000_000;

struct Stats {
    rtp: f64,
    hit_rate: f64,
    std_dev: f64,
}

/// Plays nonces `0..SPINS`. `play` returns hundredths; results are in bets.
fn simulate(mut play: impl FnMut(&mut Stream) -> u32) -> Stats {
    let (mut sum, mut squares, mut hits) = (0.0, 0.0, 0u64);
    for nonce in 0..SPINS {
        let win = play(&mut Stream::new(outcome(&[1; 32], &[2; 32], nonce))) as f64 / 100.0;
        sum += win;
        squares += win * win;
        hits += (win > 0.0) as u64;
    }
    let n = SPINS as f64;
    let rtp = sum / n;
    Stats {
        rtp,
        hit_rate: hits as f64 / n,
        std_dev: (squares / n - rtp * rtp).sqrt(),
    }
}

#[test]
fn slot1_simulated_rtp() {
    let s = simulate(|stream| slot1::spin(stream).hundredths);
    println!("slot1 rtp {} hits {} sd {}", s.rtp, s.hit_rate, s.std_dev);
    assert!((s.rtp - 0.95987).abs() < 0.005, "rtp {}", s.rtp);
    assert!((s.hit_rate - 0.2562).abs() < 0.001, "hits {}", s.hit_rate);
    assert!((s.std_dev - 4.664).abs() < 0.1, "sd {}", s.std_dev);
}

#[test]
fn slot2_simulated_rtp() {
    let s = simulate(|stream| slot2::spin(stream, |_| {}));
    println!("slot2 rtp {} hits {} sd {}", s.rtp, s.hit_rate, s.std_dev);
    assert!((s.rtp - 0.960).abs() < 0.012, "rtp {}", s.rtp);
    assert!((0.40..0.43).contains(&s.hit_rate), "hits {}", s.hit_rate);
    assert!(s.std_dev > 2.0 * 4.664, "sd {}", s.std_dev); // clearly wilder than slot 1
}
