//! The one shared crash round. Time is passed in, as milliseconds on a clock
//! that never goes back, so the rules can be tested without waiting.

use crate::store::{CrashBet, CrashSeat, Error, Store};
use engine::crash::{INSTANT, MAX_HUNDREDTHS};
use engine::fair::Hash;
#[cfg(test)]
use engine::fair::Stream;

/// The usual climb is `e^(GROWTH * ms)`: 2x after about 12 seconds.
pub const GROWTH: f64 = 0.00006;

#[derive(Clone, Copy)]
pub struct Timing {
    /// From the first bet to the climb.
    pub betting_ms: u64,
    /// From the crash to the next round.
    pub pause_ms: u64,
    /// The climb is `e^(growth * ms)`.
    pub growth: f64,
}

pub struct Table {
    timing: Timing,
    round: i64,
    commitment: Hash,
    phase: Phase,
    seats: Vec<Seat>,
}

#[derive(Clone, Copy)]
enum Phase {
    /// Waiting for a first bet.
    Open,
    Betting {
        closes: u64,
    },
    Running(Flight),
    /// Until the given time.
    Over(Flight, u64),
}

/// A climb. `point` is secret until `ends`.
#[derive(Clone, Copy)]
struct Flight {
    started: u64,
    ends: u64,
    point: u32,
    growth: f64,
}

struct Seat {
    saved: CrashSeat,
    cashed: Option<u32>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Placed {
    pub bet: u64,
    pub balance: u64,
    /// False if this repeats a bet from a round that is over.
    pub live: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CashedOut {
    pub hundredths: u32,
    pub payout: u64,
    pub balance: u64,
}

/// What one player sees.
pub struct View {
    pub round: i64,
    pub commitment: Hash,
    pub stage: Stage,
    /// In betting order, the viewer's own first.
    pub seats: Vec<SeatView>,
}

#[derive(Debug)]
pub enum Stage {
    Open,
    Betting { ms_left: u64 },
    Running { hundredths: u32 },
    Over { point: u32, ms_left: u64 },
}

pub struct SeatView {
    pub player: String,
    pub bet: u64,
    pub auto: Option<u32>,
    pub cashed: Option<u32>,
    pub mine: bool,
}

/// The multiplier after `ms`, in hundredths, rounded down.
fn multiplier(ms: u64, growth: f64) -> u32 {
    let hundredths = 100.0 * (growth * ms as f64).exp();
    hundredths.min(MAX_HUNDREDTHS as f64) as u32
}

/// How long the climb to `point` lasts: until the multiplier would pass it,
/// or reaches the top.
fn end_ms(point: u32, growth: f64) -> u64 {
    if point <= INSTANT {
        return 0;
    }
    let target = (point + 1).min(MAX_HUNDREDTHS);
    let mut ms = ((target as f64 / 100.0).ln() / growth) as u64;
    while multiplier(ms, growth) >= target {
        ms -= 1;
    }
    while multiplier(ms, growth) < target {
        ms += 1;
    }
    ms
}

impl Flight {
    /// The multiplier at `now`, whether or not the round has crashed.
    fn multiplier(&self, now: u64) -> u32 {
        multiplier(now.saturating_sub(self.started), self.growth)
    }

    /// What an automatic cash-out or the top has earned a seat by `now`.
    fn earned(&self, seat: &Seat, now: u64) -> Option<u32> {
        if self.point <= INSTANT {
            return None;
        }
        let reached = self.multiplier(now).min(self.point);
        match seat.saved.auto {
            Some(auto) if auto <= reached => Some(auto),
            _ if reached == MAX_HUNDREDTHS => Some(reached),
            _ => None,
        }
    }
}

impl Table {
    pub fn new(store: &mut Store, timing: Timing, unix: i64) -> Result<Table, Error> {
        let (round, commitment) = store.open_crash(unix)?;
        Ok(Table {
            timing,
            round,
            commitment,
            phase: Phase::Open,
            seats: Vec::new(),
        })
    }

    /// Whether nothing can change without a new bet.
    pub fn is_idle(&self) -> bool {
        matches!(self.phase, Phase::Open)
    }

    pub fn bet(
        &mut self,
        store: &mut Store,
        token: &str,
        req: &CrashBet,
        now: u64,
        unix: i64,
    ) -> Result<Placed, Error> {
        if let Some(seat) = store.find_crash_bet(token, &req.request_id)? {
            return Ok(Placed {
                bet: seat.bet,
                balance: seat.balance,
                live: seat.round_id == self.round && !matches!(self.phase, Phase::Over(..)),
            });
        }
        let closes = match self.phase {
            Phase::Open => now + self.timing.betting_ms,
            Phase::Betting { closes } if now < closes => closes,
            _ => return Err(Error::BetsClosed),
        };
        let saved = store.crash_bet(token, self.round, req, unix)?;
        let placed = Placed {
            bet: saved.bet,
            balance: saved.balance,
            live: true,
        };
        self.phase = Phase::Betting { closes };
        self.seats.push(Seat {
            saved,
            cashed: None,
        });
        Ok(placed)
    }

    /// Cashes out at the multiplier when the request `arrived`, even if the
    /// round has crashed since.
    pub fn cash_out(
        &mut self,
        store: &mut Store,
        token: &str,
        arrived: u64,
        unix: i64,
    ) -> Result<CashedOut, Error> {
        let account = store.account(token)?;
        let seat = self
            .seats
            .iter_mut()
            .find(|s| s.saved.account_id == account.id)
            .ok_or(Error::NotIn)?;
        let hundredths = match (seat.cashed, self.phase) {
            (Some(hundredths), _) => hundredths,
            (None, Phase::Running(f) | Phase::Over(f, _)) => {
                if arrived < f.started {
                    return Err(Error::NotStarted);
                }
                if let Some(earned) = f.earned(seat, arrived) {
                    earned
                } else if arrived < f.ends {
                    f.multiplier(arrived)
                } else {
                    return Err(Error::TooLate);
                }
            }
            _ => return Err(Error::NotStarted),
        };
        let (payout, balance) = store.pay_crash(seat.saved.bet_id, hundredths, unix)?;
        seat.cashed = Some(hundredths);
        Ok(CashedOut {
            hundredths,
            payout,
            balance,
        })
    }

    /// Moves the round on. After an error, call it again: nothing is paid twice.
    pub fn tick(&mut self, store: &mut Store, now: u64, unix: i64) -> Result<(), Error> {
        match self.phase {
            Phase::Betting { closes } if now >= closes => {
                let point = store.start_crash(self.round)?;
                self.phase = Phase::Running(Flight {
                    started: now,
                    ends: now + end_ms(point, self.timing.growth),
                    point,
                    growth: self.timing.growth,
                });
            }
            Phase::Running(f) => {
                for seat in self.seats.iter_mut().filter(|s| s.cashed.is_none()) {
                    if let Some(hundredths) = f.earned(seat, now) {
                        store.pay_crash(seat.saved.bet_id, hundredths, unix)?;
                        seat.cashed = Some(hundredths);
                    }
                }
                if now >= f.ends {
                    store.finish_crash(self.round)?;
                    self.phase = Phase::Over(f, now + self.timing.pause_ms);
                }
            }
            Phase::Over(_, until) if now >= until => {
                *self = Table::new(store, self.timing, unix)?;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn view(&self, now: u64, account_id: Option<i64>) -> View {
        let stage = match self.phase {
            Phase::Open => Stage::Open,
            Phase::Betting { closes } => Stage::Betting {
                ms_left: closes.saturating_sub(now),
            },
            Phase::Running(f) if now < f.ends => Stage::Running {
                hundredths: f.multiplier(now),
            },
            Phase::Running(f) => Stage::Over {
                point: f.point,
                ms_left: self.timing.pause_ms,
            },
            Phase::Over(f, until) => Stage::Over {
                point: f.point,
                ms_left: until.saturating_sub(now),
            },
        };
        let mut seats: Vec<SeatView> = self
            .seats
            .iter()
            .map(|s| SeatView {
                player: s.saved.player.clone(),
                bet: s.saved.bet,
                auto: s.saved.auto,
                cashed: s.cashed,
                mine: Some(s.saved.account_id) == account_id,
            })
            .collect();
        seats.sort_by_key(|s| !s.mine);
        View {
            round: self.round,
            commitment: self.commitment,
            stage,
            seats,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMING: Timing = Timing {
        betting_ms: 1_000,
        pause_ms: 500,
        growth: GROWTH,
    };

    fn multiplier(ms: u64) -> u32 {
        super::multiplier(ms, GROWTH)
    }

    fn end_ms(point: u32) -> u64 {
        super::end_ms(point, GROWTH)
    }

    struct World {
        store: Store,
        table: Table,
        now: u64,
        bets: u32,
    }

    impl World {
        fn new() -> World {
            let mut store = Store::in_memory().unwrap();
            let table = Table::new(&mut store, TIMING, 0).unwrap();
            World {
                store,
                table,
                now: 0,
                bets: 0,
            }
        }

        fn guest(&mut self) -> String {
            self.store.create_guest(0).unwrap().token
        }

        fn request(&mut self, bet: u64, auto: Option<u32>) -> CrashBet {
            self.bets += 1;
            CrashBet {
                request_id: format!("{:032x}", self.bets),
                bet,
                auto,
                client_seed: [self.bets as u8; 32],
            }
        }

        fn bet(&mut self, token: &str, bet: u64, auto: Option<u32>) -> Result<Placed, Error> {
            let request = self.request(bet, auto);
            self.table
                .bet(&mut self.store, token, &request, self.now, 0)
        }

        fn cash_out(&mut self, token: &str, at: u64) -> Result<CashedOut, Error> {
            self.table.cash_out(&mut self.store, token, at, 0)
        }

        fn tick(&mut self, now: u64) {
            self.now = now;
            self.table.tick(&mut self.store, now, 0).unwrap();
        }

        fn balance(&self, token: &str) -> u64 {
            self.store.account(token).unwrap().balance
        }

        fn flight(&self) -> Flight {
            match self.table.phase {
                Phase::Running(f) | Phase::Over(f, _) => f,
                _ => panic!("not flying"),
            }
        }

        /// Plays rounds until one starts whose point suits `want`. Everyone in
        /// `seats` is in it. Earlier rounds are lost; balances are topped up.
        fn start(&mut self, seats: &[(&str, Option<u32>)], want: impl Fn(u32) -> bool) -> Flight {
            loop {
                for (token, auto) in seats {
                    self.store.set_balance(token, 1_000);
                    self.bet(token, 100, *auto).unwrap();
                }
                self.tick(self.now + TIMING.betting_ms);
                let f = self.flight();
                if want(f.point) {
                    return f;
                }
                self.tick(f.ends);
                self.tick(f.ends + TIMING.pause_ms);
            }
        }
    }

    #[test]
    fn climb_matches_the_design() {
        assert_eq!(multiplier(0), 100);
        assert_eq!(multiplier(11_553), 200);
        assert_eq!(multiplier(11_552), 199);
        for point in [101, 200, 247, 9_999] {
            let end = end_ms(point);
            assert!(
                multiplier(end - 1) == point && multiplier(end) > point,
                "{point}"
            );
        }
        assert_eq!(end_ms(100), 0);
        assert_eq!(multiplier(end_ms(10_000)), 10_000);
        assert_eq!(multiplier(end_ms(10_000) - 1), 9_999);
    }

    #[test]
    fn a_round_from_start_to_finish() {
        let mut w = World::new();
        let a = w.guest();
        w.tick(99_000);
        assert!(matches!(w.table.view(w.now, None).stage, Stage::Open));
        w.bet(&a, 100, None).unwrap();
        assert!(matches!(
            w.table.view(w.now + 1, None).stage,
            Stage::Betting { ms_left: 999 }
        ));
        w.tick(w.now + 999);
        assert!(matches!(w.table.phase, Phase::Betting { .. }));
        w.tick(w.now + 1);
        let f = w.flight();
        assert_eq!(f.started, w.now);
        w.tick(f.ends);
        assert!(matches!(
            w.table.view(w.now, None).stage,
            Stage::Over { point, .. } if point == f.point
        ));
        let id = w.table.view(w.now, None).round;
        w.tick(f.ends + 499);
        assert!(matches!(w.table.phase, Phase::Over(..)));
        w.tick(f.ends + 500);
        let view = w.table.view(w.now, None);
        assert!(matches!(view.stage, Stage::Open) && view.round == id + 1);
        assert!(view.seats.is_empty());
    }

    #[test]
    fn cash_out_pays_the_multiplier_on_arrival() {
        let mut w = World::new();
        let a = w.guest();
        let f = w.start(&[(&a, None)], |p| p >= 200);
        let out = w.cash_out(&a, f.started + 7_000).unwrap(); // 1.52x
        assert_eq!((out.hundredths, out.payout, out.balance), (152, 152, 1_052));
        // Again, later: same answer, paid once.
        assert_eq!(w.cash_out(&a, f.started + 9_000).unwrap(), out);
        assert_eq!(w.balance(&a), 1_052);
        assert!(w.store.ledger_matches().unwrap());
    }

    #[test]
    fn arrival_decides_even_if_handled_after_the_crash() {
        let mut w = World::new();
        let (a, b) = (w.guest(), w.guest());
        let f = w.start(&[(&a, None), (&b, None)], |p| p > 101 && p < 10_000);
        w.tick(f.ends);
        let out = w.cash_out(&a, f.ends - 1).unwrap();
        assert_eq!(out.hundredths, f.point);
        assert!(matches!(w.cash_out(&b, f.ends), Err(Error::TooLate)));
        assert_eq!(w.balance(&b), 900);
    }

    #[test]
    fn automatic_cash_out() {
        let mut w = World::new();
        let (a, b, c) = (w.guest(), w.guest(), w.guest());
        let seats = [(&*a, Some(150)), (&*b, Some(200)), (&*c, Some(300))];
        let f = w.start(&seats, |p| (200..300).contains(&p));
        w.tick(f.started + end_ms(149) - 1);
        assert_eq!(w.balance(&a), 900);
        w.tick(f.started + end_ms(149));
        assert_eq!(w.balance(&a), 1_050);
        // One late tick still pays everyone the point covers.
        w.tick(f.ends + 50);
        assert_eq!((w.balance(&b), w.balance(&c)), (1_100, 900));
        // A hand cash-out after the automatic one changes nothing.
        assert_eq!(w.cash_out(&a, f.ends - 1).unwrap().hundredths, 150);
        assert_eq!(w.balance(&a), 1_050);
    }

    #[test]
    fn hand_cash_out_never_beats_the_automatic_one() {
        let mut w = World::new();
        let a = w.guest();
        let f = w.start(&[(&a, Some(150))], |p| p >= 200);
        assert_eq!(w.cash_out(&a, f.ends - 1).unwrap().hundredths, 150);
    }

    #[test]
    fn instant_crash_pays_nobody() {
        let mut w = World::new();
        let a = w.guest();
        let f = w.start(&[(&a, Some(101))], |p| p == 100);
        assert!(matches!(w.cash_out(&a, f.started), Err(Error::TooLate)));
        w.tick(w.now + 1);
        assert_eq!(w.balance(&a), 900);
    }

    #[test]
    fn the_top_pays_everyone_still_in() {
        let mut w = World::new();
        let a = w.guest();
        let f = w.start(&[(&a, None)], |p| p == 10_000);
        w.tick(f.ends);
        assert_eq!(w.balance(&a), 900 + 10_000);
        assert_eq!(w.cash_out(&a, f.ends + 10).unwrap().hundredths, 10_000);
    }

    #[test]
    fn refusals() {
        let mut w = World::new();
        let (a, b) = (w.guest(), w.guest());
        assert!(matches!(w.cash_out(&a, 0), Err(Error::NotIn)));
        w.bet(&a, 100, None).unwrap();
        assert!(matches!(w.bet(&a, 100, None), Err(Error::AlreadyIn)));
        assert!(matches!(w.cash_out(&a, 5), Err(Error::NotStarted)));
        assert!(matches!(w.cash_out("x", 5), Err(Error::UnknownToken)));
        w.now += 1_000; // closed on time, even before the tick that starts it
        assert!(matches!(w.bet(&b, 100, None), Err(Error::BetsClosed)));
        w.tick(w.now);
        assert!(matches!(w.bet(&b, 100, None), Err(Error::BetsClosed)));
        assert!(matches!(w.cash_out(&b, w.now), Err(Error::NotIn)));
        assert_eq!((w.balance(&a), w.balance(&b)), (900, 1_000));
    }

    #[test]
    fn a_repeated_bet_is_charged_once() {
        let mut w = World::new();
        let a = w.guest();
        let request = w.request(100, None);
        let first = w.table.bet(&mut w.store, &a, &request, 0, 0).unwrap();
        assert!(first.live && first.balance == 900);
        assert_eq!(
            w.table.bet(&mut w.store, &a, &request, 1, 0).unwrap(),
            first
        );
        w.tick(1_000);
        let f = w.flight();
        w.tick(f.ends);
        w.tick(f.ends + 500);
        let late = w.table.bet(&mut w.store, &a, &request, w.now, 0).unwrap();
        assert!(!late.live);
        // The bet rode to the end, which pays only at the top.
        let won = if f.point == 10_000 { 10_000 } else { 0 };
        assert_eq!(w.balance(&a), 900 + won);
        assert!(w.table.view(w.now, None).seats.is_empty());
    }

    #[test]
    fn view_never_gives_the_point_away() {
        let mut w = World::new();
        let (a, b) = (w.guest(), w.guest());
        let f = w.start(&[(&a, None), (&b, None)], |p| (150..10_000).contains(&p));
        let mine = w.store.account(&b).unwrap().id;
        let view = w.table.view(f.started + 1_000, Some(mine));
        assert!(matches!(view.stage, Stage::Running { hundredths: 106 }));
        assert!(view.seats[0].mine && !view.seats[1].mine);
        // Shown as crashed on time, even if the tick is late.
        let view = w.table.view(f.ends, None);
        assert!(matches!(view.stage, Stage::Over { point, .. } if point == f.point));
    }

    #[test]
    fn chips_survive_a_long_random_run() {
        let mut w = World::new();
        let players: Vec<String> = (0..4).map(|_| w.guest()).collect();
        let mut dice = Stream::new([3; 32]);
        for step in 0..20_000 {
            let player = &players[dice.below(4) as usize];
            match dice.below(40) {
                0..=7 => {
                    if w.balance(player) < 500 {
                        w.store.set_balance(player, 5_000);
                    }
                    let auto = [None, Some(150), Some(101)][dice.below(3) as usize];
                    let _ = w.bet(player, 10 + dice.below(491) as u64, auto);
                }
                8..=15 => {
                    let late = dice.below(200) as u64;
                    let _ = w.cash_out(player, w.now.saturating_sub(late));
                }
                16 if step % 5 == 0 => {
                    w.table = Table::new(&mut w.store, TIMING, 0).unwrap();
                }
                _ => w.tick(w.now + dice.below(400) as u64),
            }
            if step % 200 == 0 {
                assert!(w.store.ledger_matches().unwrap());
            }
        }
        assert!(w.store.ledger_matches().unwrap());
        assert!(w.table.view(w.now, None).round > 50);
    }
}
