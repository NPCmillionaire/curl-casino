//! Buffalo: five reels, three rows, and no lines. A symbol pays when it shows
//! on enough reels in a row from the left, once for each way to pick one from
//! each reel. Wild counts as every symbol.

use crate::fair::Stream;

pub const REELS: usize = 5;
pub const MAX_HUNDREDTHS: u32 = 43_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Symbol {
    Buffalo,
    Eagle,
    Wolf,
    Ace,
    King,
    Queen,
    Jack,
    Wild,
    Dust,
}

/// The symbols that pay, and for 2, 3, 4 and 5 reels, hundredths of the bet.
pub const PAYS: [(Symbol, [u32; 4]); 7] = [
    (Symbol::Buffalo, [100, 200, 1_000, 10_000]),
    (Symbol::Eagle, [0, 150, 500, 3_000]),
    (Symbol::Wolf, [0, 150, 400, 2_000]),
    (Symbol::Ace, [0, 100, 200, 600]),
    (Symbol::King, [0, 100, 200, 600]),
    (Symbol::Queen, [0, 100, 150, 400]),
    (Symbol::Jack, [0, 100, 150, 400]),
];

/// The strips, stop 0 first: buffalo, eagle, wolf, A, K, Q, J, `*` wild, `.` dust.
pub const STRIPS: [&[u8; 32]; REELS] = [
    b"Q.JAK.AW.JKB.Q.JE.QW.EAKW.JB.E.B",
    b"Q.WE.W.AQ.KB*AJE.J.QAJQB.K.JW.K.",
    b"WAE.J.EA.BW*QJ.ABQ.W.KJ.K.QK.JQ.",
    b".JBEKA.Q.K.BWQ.AWK*.JW.Q.JE.QJ.A",
    b"WQE.BEAK.EAQB.W.KJB.Q.JW.J.A.KJ.",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Spin {
    pub stops: [u8; REELS],
    pub hundredths: u32,
}

/// The symbol at a stop, wrapping round.
pub fn at(reel: usize, stop: usize) -> Symbol {
    match STRIPS[reel][stop % 32] {
        b'B' => Symbol::Buffalo,
        b'E' => Symbol::Eagle,
        b'W' => Symbol::Wolf,
        b'A' => Symbol::Ace,
        b'K' => Symbol::King,
        b'Q' => Symbol::Queen,
        b'J' => Symbol::Jack,
        b'*' => Symbol::Wild,
        _ => Symbol::Dust,
    }
}

/// The three symbols showing on a reel, top first. The stop is the middle one.
pub fn window(reel: usize, stop: u8) -> [Symbol; 3] {
    [31, 0, 1].map(|offset| at(reel, stop as usize + offset))
}

/// How many reels in a row from the left show a symbol, and in how many ways.
pub fn run(symbol: Symbol, stops: [u8; REELS]) -> (usize, u32) {
    let (mut reels, mut ways) = (0, 1);
    for (reel, stop) in stops.into_iter().enumerate() {
        let shown = window(reel, stop);
        let count = shown
            .iter()
            .filter(|s| **s == symbol || **s == Symbol::Wild)
            .count() as u32;
        if count == 0 {
            break;
        }
        reels += 1;
        ways *= count;
    }
    (reels, ways)
}

/// What one symbol pays, in hundredths of the bet.
pub fn symbol_pays(symbol: Symbol, stops: [u8; REELS]) -> u32 {
    let (reels, ways) = run(symbol, stops);
    PAYS.iter()
        .find(|(s, _)| *s == symbol && reels >= 2)
        .map_or(0, |(_, pays)| pays[reels - 2] * ways)
}

/// Total return in hundredths of the bet: every symbol's pays added up.
pub fn pays(stops: [u8; REELS]) -> u32 {
    PAYS.iter().map(|(s, _)| symbol_pays(*s, stops)).sum()
}

/// Spins the reels left to right.
pub fn spin(s: &mut Stream) -> Spin {
    let stops = core::array::from_fn(|_| s.below(32) as u8);
    Spin {
        stops,
        hundredths: pays(stops),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For each symbol, multiplies out how often it shows on each reel, which
    /// gives the same total as adding up all 32^5 spins.
    #[test]
    fn exact_rtp() {
        let mut total = 0u64;
        for (symbol, pays) in PAYS {
            let shown: [[u64; 32]; REELS] = core::array::from_fn(|reel| {
                core::array::from_fn(|stop| {
                    let w = window(reel, stop as u8);
                    w.iter()
                        .filter(|s| **s == symbol || **s == Symbol::Wild)
                        .count() as u64
                })
            });
            for reels in 2..=REELS {
                let mut ways: u64 = shown[..reels]
                    .iter()
                    .map(|r| r.iter().sum::<u64>())
                    .product();
                if reels < REELS {
                    ways *= shown[reels].iter().filter(|n| **n == 0).count() as u64;
                    ways *= 32u64.pow((REELS - reels - 1) as u32);
                }
                total += ways * pays[reels - 2] as u64;
            }
        }
        assert_eq!(total, 3_215_444_850); // / 32^5 = 95.83%
    }

    #[test]
    fn never_pays_less_than_the_bet_or_more_than_the_most() {
        let mut s = Stream::new([3; 32]);
        let (mut total, mut wins) = (0u64, 0);
        for _ in 0..300_000 {
            let spin = spin(&mut s);
            assert!(spin.hundredths == 0 || spin.hundredths >= 100);
            assert!(spin.hundredths <= MAX_HUNDREDTHS);
            total += spin.hundredths as u64;
            wins += (spin.hundredths > 0) as u32;
        }
        assert!((270..290).contains(&(wins / 300)), "{wins}");
        assert!((85..107).contains(&(total / 300_000)), "{total}");
    }

    #[test]
    fn the_most_is_reached_and_not_passed() {
        // What a symbol still to lose can pay only depends on how often each
        // one shows, so try each different reel window once.
        let mut kinds: Vec<Vec<(u8, [u32; 7])>> = Vec::new();
        for reel in 0..REELS {
            let mut seen: Vec<(u8, [u32; 7])> = Vec::new();
            for stop in 0..32 {
                let w = window(reel, stop);
                let counts = PAYS.map(|(symbol, _)| {
                    w.iter()
                        .filter(|s| **s == symbol || **s == Symbol::Wild)
                        .count() as u32
                });
                if !seen.iter().any(|(_, c)| *c == counts) {
                    seen.push((stop, counts));
                }
            }
            kinds.push(seen);
        }
        let mut most = 0;
        for a in &kinds[0] {
            for b in &kinds[1] {
                for c in &kinds[2] {
                    for d in &kinds[3] {
                        for e in &kinds[4] {
                            most = most.max(pays_of([&a.1, &b.1, &c.1, &d.1, &e.1]));
                        }
                    }
                }
            }
        }
        assert_eq!(most, MAX_HUNDREDTHS);
    }

    fn pays_of(counts: [&[u32; 7]; REELS]) -> u32 {
        let mut sum = 0;
        for (i, (_, pays)) in PAYS.iter().enumerate() {
            let reels = counts.iter().take_while(|c| c[i] > 0).count();
            if reels >= 2 {
                let ways: u32 = counts[..reels].iter().map(|c| c[i]).product();
                sum += pays[reels - 2] * ways;
            }
        }
        sum
    }

    #[test]
    fn wilds_and_ways() {
        // Reel 1 shows a buffalo, reel 2 a buffalo beside a wild, reel 3 a wild.
        let stops = [11, 11, 10, 0, 0];
        assert!(run(Symbol::Buffalo, stops).0 >= 3);
        assert!(run(Symbol::Buffalo, stops).1 >= 4);
        assert_eq!(symbol_pays(Symbol::Dust, stops), 0);
        assert_eq!(symbol_pays(Symbol::Wild, stops), 0);
    }
}
