//! Slot machine 2: 5x4 cascading grid, "1024 ways", high volatility.

use crate::fair::Stream;

/// Paying symbols are `0..=9`.
pub const SCATTER: u8 = 10;
pub const WEIGHTS: [u32; 11] = [3, 4, 5, 6, 7, 8, 9, 9, 10, 10, 2];
/// Hundredths of the bet per way, for a run of 3, 4 or 5 reels.
pub const PAYS: [[u32; 3]; 10] = [
    [210, 1400, 14000],
    [85, 500, 3500],
    [42, 175, 1050],
    [21, 85, 420],
    [7, 28, 140],
    [6, 21, 105],
    [4, 14, 56],
    [4, 14, 56],
    [1, 7, 28],
    [1, 7, 28],
];
pub const LADDER: [u32; 5] = [1, 2, 3, 5, 10];
/// A spin's total is capped here, which is what makes a max bet computable.
pub const MAX_HUNDREDTHS: u32 = 250_000;

const TOTAL_WEIGHT: u32 = 73;
const FREE_SPINS: u32 = 8;
const EXTRA_SPINS: u32 = 4;
/// Free spins can only be extended before this many spins have been played.
const EXTEND_BEFORE: u32 = 25;
/// Most spins one bet can play, counting the base spin.
const MAX_SPINS: u32 = 29;

/// `[reel][row]`, row 0 on top.
pub type Grid = [[u8; 4]; 5];

/// What happened during a spin, in order, for animating or auditing it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event<'a> {
    SpinStart {
        free: bool,
        grid: &'a Grid,
    },
    /// `won` includes `multiplier` but not the cap; `grid` is after the refill.
    Cascade {
        won: u32,
        multiplier: u32,
        removed: &'a [[bool; 4]; 5],
        grid: &'a Grid,
    },
    FreeSpins {
        added: u32,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Win {
    pub hundredths: u32,
    pub removed: [[bool; 4]; 5],
}

/// Scores a grid, before the ladder multiplier. A symbol on reels 1 to L
/// (L >= 3) pays once per way: the product of its counts on those reels.
pub fn evaluate(grid: &Grid) -> Win {
    let mut win = Win {
        hundredths: 0,
        removed: [[false; 4]; 5],
    };
    for (symbol, pays) in PAYS.iter().enumerate() {
        let symbol = symbol as u8;
        let (mut run, mut ways) = (0, 1);
        for reel in grid {
            let count = reel.iter().filter(|&&c| c == symbol).count() as u32;
            if count == 0 {
                break;
            }
            run += 1;
            ways *= count;
        }
        if run < 3 {
            continue;
        }
        win.hundredths += pays[run - 3] * ways;
        for (reel, removed) in grid.iter().zip(&mut win.removed).take(run) {
            for (&cell, gone) in reel.iter().zip(removed) {
                *gone |= cell == symbol;
            }
        }
    }
    win
}

/// Plays one bet, free spins included. Returns the total in hundredths.
pub fn spin(s: &mut Stream, mut on_event: impl FnMut(Event)) -> u32 {
    let mut total = 0;
    let mut step = 0;
    let mut played = 0;
    let mut granted = 1;
    while played < granted {
        let free = played > 0;
        let mut grid: Grid = [[0; 4]; 5];
        for cell in grid.iter_mut().flatten() {
            *cell = draw_symbol(s);
        }
        played += 1;
        on_event(Event::SpinStart { free, grid: &grid });

        loop {
            let win = evaluate(&grid);
            if win.hundredths == 0 {
                break;
            }
            let multiplier = LADDER[step];
            step = (step + 1).min(LADDER.len() - 1);
            let won = win.hundredths * multiplier;
            total += won;
            refill(s, &mut grid, &win.removed);
            on_event(Event::Cascade {
                won,
                multiplier,
                removed: &win.removed,
                grid: &grid,
            });
            if total >= MAX_HUNDREDTHS {
                return MAX_HUNDREDTHS;
            }
        }

        if grid.iter().flatten().filter(|&&c| c == SCATTER).count() >= 3 {
            let added = if free {
                retrigger(played, granted)
            } else {
                step = 0;
                FREE_SPINS
            };
            if added > 0 {
                granted += added;
                on_event(Event::FreeSpins { added });
            }
        }
    }
    total
}

/// Free spins added by scatters in a free spin.
fn retrigger(played: u32, granted: u32) -> u32 {
    if played < EXTEND_BEFORE {
        EXTRA_SPINS.min(MAX_SPINS - granted)
    } else {
        0
    }
}

fn draw_symbol(s: &mut Stream) -> u8 {
    let mut r = s.below(TOTAL_WEIGHT);
    for (symbol, &weight) in WEIGHTS.iter().enumerate() {
        if r < weight {
            return symbol as u8;
        }
        r -= weight;
    }
    unreachable!("TOTAL_WEIGHT is the sum of WEIGHTS")
}

/// Drops survivors to the bottom, then stacks new symbols on top of them.
fn refill(s: &mut Stream, grid: &mut Grid, removed: &[[bool; 4]; 5]) {
    for (reel, gone) in grid.iter_mut().zip(removed) {
        let mut free = reel.len();
        for row in (0..reel.len()).rev() {
            if !gone[row] {
                free -= 1;
                reel[free] = reel[row];
            }
        }
        for cell in reel[..free].iter_mut().rev() {
            *cell = draw_symbol(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fair::outcome;

    #[test]
    fn ways_multiply() {
        // Symbol 4 appears 2, 1, 3 times on reels 1-3 and not on reel 4.
        let grid = [
            [4, 4, 0, 1],
            [2, 4, 3, 5],
            [4, 6, 4, 4],
            [7, 7, 8, 9],
            [4, 4, 4, 4],
        ];
        let win = evaluate(&grid);
        assert_eq!(win.hundredths, 7 * 2 * 3);
        assert_eq!(
            win.removed,
            [
                [true, true, false, false],
                [false, true, false, false],
                [true, false, true, true],
                [false; 4],
                [false; 4],
            ]
        );
    }

    #[test]
    fn all_winning_symbols_pay_together() {
        // Five reels: symbol 8 pays 28 x 2^5 ways, symbol 9 pays 28 x 1 way.
        let win = evaluate(&[[8, 8, 9, SCATTER]; 5]);
        assert_eq!(win.hundredths, 28 * 32 + 28);
        assert_eq!(win.removed, [[true, true, true, false]; 5]);
    }

    #[test]
    fn needs_adjacent_reels_from_left() {
        let hit = [0, 0, 0, 0];
        let win = evaluate(&[[1, 2, 3, 4], hit, hit, hit, hit]);
        assert_eq!(win.hundredths, 0);
        assert_eq!(win.removed, [[false; 4]; 5]);
        // Two reels are not enough.
        assert_eq!(evaluate(&[hit, hit, [1; 4], hit, hit]).hundredths, 0);
    }

    #[test]
    fn scatters_do_not_pay_or_dissolve() {
        let grid = [
            [SCATTER, 0, 0, 0],
            [SCATTER, 1, 1, 1],
            [SCATTER, 2, 2, 2],
            [SCATTER, 3, 3, 3],
            [SCATTER, 4, 4, 4],
        ];
        let win = evaluate(&grid);
        assert_eq!(win.hundredths, 0);
        assert_eq!(win.removed, [[false; 4]; 5]);
    }

    #[test]
    fn free_spins_never_pass_the_limit() {
        // (spins played, spins granted so far) -> spins added
        assert_eq!(retrigger(2, 9), 4);
        assert_eq!(retrigger(24, 25), 4);
        assert_eq!(retrigger(25, 25), 0); // too many played
        assert_eq!(retrigger(10, 29), 0); // stacked retriggers
    }

    #[test]
    fn fills_reels_left_to_right_top_to_bottom() {
        let mut first = None;
        spin(&mut Stream::new([3; 32]), |e| {
            if let Event::SpinStart { grid, .. } = e {
                first.get_or_insert(*grid);
            }
        });
        let mut s = Stream::new([3; 32]);
        let grid = first.unwrap();
        for reel in grid {
            for symbol in reel {
                let r = s.below(73);
                let below: u32 = WEIGHTS[..symbol as usize].iter().sum();
                assert!((below..below + WEIGHTS[symbol as usize]).contains(&r));
            }
        }
    }

    #[test]
    fn event_invariants() {
        let (mut free_rounds, mut capped) = (0, 0);
        for nonce in 0..200_000 {
            let mut s = Stream::new(outcome(&[1; 32], &[2; 32], nonce));
            let (mut won_sum, mut starts) = (0u32, 0u32);
            let mut current: Grid = [[0; 4]; 5];
            let mut multipliers = LADDER.iter();
            let mut last_multiplier = 0;
            let mut in_free = false;
            let total = spin(&mut s, |event| match event {
                Event::SpinStart { free, grid } => {
                    assert_eq!(free, in_free);
                    starts += 1;
                    current = *grid;
                }
                Event::Cascade {
                    won,
                    multiplier,
                    removed,
                    grid,
                } => {
                    // The ladder climbs one rung per win and stays on top.
                    last_multiplier = *multipliers.next().unwrap_or(&last_multiplier);
                    assert_eq!(multiplier, last_multiplier);
                    let win = evaluate(&current);
                    assert!(won > 0);
                    assert_eq!(won, win.hundredths * multiplier);
                    assert_eq!(*removed, win.removed);
                    for reel in 0..5 {
                        // Survivors keep their order at the bottom.
                        let left: Vec<u8> = (0..4)
                            .filter(|&row| !removed[reel][row])
                            .map(|row| current[reel][row])
                            .collect();
                        assert_eq!(grid[reel][4 - left.len()..], left[..]);
                    }
                    won_sum += won;
                    current = *grid;
                }
                Event::FreeSpins { added } => {
                    let scatters = current.iter().flatten().filter(|&&c| c == SCATTER);
                    assert!(scatters.count() >= 3);
                    assert_eq!(added, if in_free { 4 } else { 8 });
                    if !in_free {
                        multipliers = LADDER.iter();
                        free_rounds += 1;
                    }
                    in_free = true;
                }
            });
            assert_eq!(total, won_sum.min(MAX_HUNDREDTHS));
            assert!(starts <= 29);
            capped += (total == MAX_HUNDREDTHS) as u32;
        }
        assert!(free_rounds > 0);
        println!("free rounds {free_rounds}, capped {capped}");
    }

    #[test]
    fn capped_spin_stops_at_the_maximum() {
        let mut s = Stream::new(outcome(&[1; 32], &[2; 32], 245_320));
        let mut won_sum = 0;
        let mut events_after_cap = 0;
        let total = spin(&mut s, |event| {
            if won_sum >= MAX_HUNDREDTHS {
                events_after_cap += 1;
            }
            if let Event::Cascade { won, .. } = event {
                won_sum += won;
            }
        });
        assert!(won_sum > MAX_HUNDREDTHS);
        assert_eq!(total, MAX_HUNDREDTHS);
        assert_eq!(events_after_cap, 0);
    }

    #[test]
    fn refill_drops_survivors_and_stacks_new_symbols_on_top() {
        let mut grid = [[1, 2, 3, 4]; 5];
        let mut removed = [[false; 4]; 5];
        removed[0] = [false, true, false, true];
        removed[3] = [false, false, true, false];
        refill(&mut Stream::new([3; 32]), &mut grid, &removed);

        let mut s = Stream::new([3; 32]);
        let new: [u8; 3] = core::array::from_fn(|_| draw_symbol(&mut s));
        assert_ne!(new[0], new[1]); // otherwise the order is not tested
        assert_eq!(grid[0], [new[1], new[0], 1, 3]);
        assert_eq!(grid[1], [1, 2, 3, 4]);
        assert_eq!(grid[3], [new[2], 1, 2, 4]);
    }
}
