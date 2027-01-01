//! Crash rounds and bets in the database.

use super::{
    add_chips, fair, find_account, random, Error, Hash, Source, Store, Stream, MAX_BET, MIN_BET,
};
#[cfg(test)]
use super::{BetRequest, Connection};
use engine::crash::{self, INSTANT, MAX_HUNDREDTHS};
use engine::money;
use rusqlite::{params, OptionalExtension, Row, Transaction, TransactionBehavior};

/// `client_seed` is set when betting closes. `cashed_at` is in hundredths.
pub(super) const SCHEMA_2: &str = "
CREATE TABLE crash_rounds (id INTEGER PRIMARY KEY, status TEXT NOT NULL DEFAULT 'open'
    CHECK (status IN ('open', 'done', 'void')),
  server_seed BLOB NOT NULL, client_seed BLOB, created_at INTEGER NOT NULL);
CREATE INDEX crash_rounds_open ON crash_rounds (id) WHERE status = 'open';
CREATE TABLE crash_bets (id INTEGER PRIMARY KEY,
  round_id INTEGER NOT NULL REFERENCES crash_rounds(id),
  account_id INTEGER NOT NULL REFERENCES accounts(id), request_id TEXT NOT NULL,
  bet INTEGER NOT NULL, auto INTEGER, client_seed BLOB NOT NULL,
  cashed_at INTEGER, payout INTEGER NOT NULL DEFAULT 0, paid_at INTEGER,
  created_at INTEGER NOT NULL,
  UNIQUE (round_id, account_id), UNIQUE (account_id, request_id));
CREATE INDEX crash_big_wins ON crash_bets (id) WHERE cashed_at >= 5000;
ALTER TABLE ledger ADD COLUMN crash_bet_id INTEGER REFERENCES crash_bets(id);
PRAGMA user_version = 2;
";

pub struct CrashBet {
    /// Chosen by the player. Repeating it never charges twice.
    pub request_id: String,
    pub bet: u64,
    /// Cash out by itself at this multiplier, in hundredths.
    pub auto: Option<u32>,
    pub client_seed: Hash,
}

/// A saved bet, with its player's balance now.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CrashSeat {
    pub bet_id: i64,
    pub round_id: i64,
    pub account_id: i64,
    pub player: String,
    pub bet: u64,
    pub auto: Option<u32>,
    pub balance: u64,
}

/// What anyone may see of a round. Nothing but the commitment until it ends.
pub struct CrashRound {
    pub id: i64,
    pub commitment: Hash,
    pub void: bool,
    pub revealed: Option<Revealed>,
    pub bets: Vec<SettledBet>,
}

pub struct Revealed {
    pub server_seed: Hash,
    pub client_seed: Hash,
    /// `None` if the round was void.
    pub point: Option<u32>,
}

pub struct SettledBet {
    pub player: String,
    pub bet: u64,
    pub client_seed: Hash,
    pub cashed_at: Option<u32>,
    pub payout: u64,
}

impl Store {
    /// The round to bet on next, and its commitment. Call it on startup and
    /// after each round: a round cut off by a restart is voided and refunded.
    pub fn open_crash(&mut self, now: i64) -> Result<(i64, Hash), Error> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let unfinished: Vec<(i64, Hash, bool)> = tx
            .prepare(
                "SELECT id, server_seed, EXISTS (SELECT 1 FROM crash_bets WHERE round_id = r.id)
                 FROM crash_rounds r WHERE status = 'open' ORDER BY id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut unused = None;
        for (id, seed, has_bets) in unfinished {
            if has_bets {
                void(&tx, id, now)?;
            } else {
                unused = Some((id, seed));
            }
        }
        let (id, seed) = match unused {
            Some(round) => round,
            None => {
                let seed = random();
                tx.execute(
                    "INSERT INTO crash_rounds (server_seed, created_at) VALUES (?1, ?2)",
                    params![seed, now],
                )?;
                (tx.last_insert_rowid(), seed)
            }
        };
        tx.commit()?;
        Ok((id, fair::prev_seed(&seed)))
    }

    /// Takes the chips and saves the bet.
    pub fn crash_bet(
        &mut self,
        token: &str,
        round_id: i64,
        req: &CrashBet,
        now: i64,
    ) -> Result<CrashSeat, Error> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let account = find_account(&tx, token)?;
        if !(MIN_BET..=MAX_BET).contains(&req.bet) {
            return Err(Error::BadBet);
        }
        if req.auto.is_some_and(|a| a <= INSTANT || a > MAX_HUNDREDTHS) {
            return Err(Error::BadAuto);
        }
        let seated: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM crash_bets WHERE round_id = ?1 AND account_id = ?2)",
            [round_id, account.id],
            |r| r.get(0),
        )?;
        if seated {
            return Err(Error::AlreadyIn);
        }
        if account.balance < req.bet {
            return Err(Error::NotEnoughChips {
                balance: account.balance,
            });
        }
        tx.execute(
            "INSERT INTO crash_bets (round_id, account_id, request_id, bet, auto, client_seed,
               created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                round_id,
                account.id,
                req.request_id,
                req.bet as i64,
                req.auto,
                req.client_seed,
                now
            ],
        )?;
        let bet_id = tx.last_insert_rowid();
        let source = Source::CrashBet(bet_id);
        add_chips(&tx, account.id, -(req.bet as i64), "bet", source, now)?;
        tx.execute(
            "UPDATE accounts SET last_seen = ?1 WHERE id = ?2",
            params![now, account.id],
        )?;
        tx.commit()?;
        Ok(CrashSeat {
            bet_id,
            round_id,
            account_id: account.id,
            player: account.name,
            bet: req.bet,
            auto: req.auto,
            balance: account.balance - req.bet,
        })
    }

    pub fn find_crash_bet(
        &self,
        token: &str,
        request_id: &str,
    ) -> Result<Option<CrashSeat>, Error> {
        let account = find_account(&self.db, token)?;
        let seat = self
            .db
            .query_row(
                "SELECT id, round_id, bet, auto FROM crash_bets
                 WHERE account_id = ?1 AND request_id = ?2",
                params![account.id, request_id],
                |r| {
                    Ok(CrashSeat {
                        bet_id: r.get(0)?,
                        round_id: r.get(1)?,
                        account_id: account.id,
                        player: account.name.clone(),
                        bet: r.get::<_, i64>(2)? as u64,
                        auto: r.get(3)?,
                        balance: account.balance,
                    })
                },
            )
            .optional()?;
        Ok(seat)
    }

    /// Fixes the players' share of the seed once betting has closed, and
    /// returns the crash point. Keep it secret until the round ends.
    pub fn start_crash(&mut self, round_id: i64) -> Result<u32, Error> {
        let values: Vec<Hash> = self
            .db
            .prepare("SELECT client_seed FROM crash_bets WHERE round_id = ?1 ORDER BY id")?
            .query_map([round_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let parts: Vec<&[u8]> = values.iter().map(|v| v.as_slice()).collect();
        let client_seed = fair::sha256(&parts);
        let server_seed: Hash = self.db.query_row(
            "UPDATE crash_rounds SET client_seed = ?1 WHERE id = ?2 RETURNING server_seed",
            params![client_seed, round_id],
            |r| r.get(0),
        )?;
        Ok(point(&server_seed, &client_seed, round_id))
    }

    /// Pays a bet at `hundredths`, unless it was paid before. Returns the
    /// payout on record and the player's balance.
    pub fn pay_crash(
        &mut self,
        bet_id: i64,
        hundredths: u32,
        now: i64,
    ) -> Result<(u64, u64), Error> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (account_id, bet, paid, recorded): (i64, i64, bool, i64) = tx.query_row(
            "SELECT account_id, bet, paid_at IS NOT NULL, payout FROM crash_bets WHERE id = ?1",
            [bet_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let payout = if paid {
            recorded
        } else {
            let payout = money::payout(bet as u64, hundredths).expect("bets are small") as i64;
            tx.execute(
                "UPDATE crash_bets SET cashed_at = ?1, payout = ?2, paid_at = ?3 WHERE id = ?4",
                params![hundredths, payout, now, bet_id],
            )?;
            add_chips(
                &tx,
                account_id,
                payout,
                "win",
                Source::CrashBet(bet_id),
                now,
            )?;
            payout
        };
        let balance: i64 = tx.query_row(
            "SELECT balance FROM accounts WHERE id = ?1",
            [account_id],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok((payout as u64, balance as u64))
    }

    /// Marks a round as over, which makes its seed public.
    pub fn finish_crash(&mut self, round_id: i64) -> Result<(), Error> {
        self.db.execute(
            "UPDATE crash_rounds SET status = 'done' WHERE id = ?1 AND status = 'open'",
            [round_id],
        )?;
        Ok(())
    }

    pub fn crash_round(&self, id: i64) -> Result<Option<CrashRound>, Error> {
        let found: Option<(String, Hash, Option<Hash>)> = self
            .db
            .query_row(
                "SELECT status, server_seed, client_seed FROM crash_rounds WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((status, server_seed, client_seed)) = found else {
            return Ok(None);
        };
        let mut round = CrashRound {
            id,
            commitment: fair::prev_seed(&server_seed),
            void: status == "void",
            revealed: None,
            bets: Vec::new(),
        };
        if status != "open" {
            let client_seed = client_seed.unwrap_or_default();
            round.revealed = Some(Revealed {
                server_seed,
                client_seed,
                point: (!round.void).then(|| point(&server_seed, &client_seed, id)),
            });
            round.bets = self
                .db
                .prepare(
                    "SELECT a.name, b.bet, b.client_seed, b.cashed_at, b.payout
                     FROM crash_bets b JOIN accounts a ON a.id = b.account_id
                     WHERE b.round_id = ?1 ORDER BY b.id",
                )?
                .query_map([id], settled_bet_from)?
                .collect::<Result<_, _>>()?;
        }
        Ok(Some(round))
    }
}

fn point(server_seed: &Hash, client_seed: &Hash, round_id: i64) -> u32 {
    let outcome = fair::outcome(server_seed, client_seed, round_id as u64);
    crash::point(&mut Stream::new(outcome))
}

fn void(tx: &Transaction, round_id: i64, now: i64) -> Result<(), Error> {
    let open: Vec<(i64, i64, i64)> = tx
        .prepare(
            "UPDATE crash_bets SET payout = bet, paid_at = ?1
             WHERE round_id = ?2 AND paid_at IS NULL RETURNING id, account_id, bet",
        )?
        .query_map([now, round_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (bet_id, account_id, bet) in open {
        add_chips(tx, account_id, bet, "refund", Source::CrashBet(bet_id), now)?;
    }
    tx.execute(
        "UPDATE crash_rounds SET status = 'void' WHERE id = ?1",
        [round_id],
    )?;
    Ok(())
}

fn settled_bet_from(r: &Row) -> rusqlite::Result<SettledBet> {
    Ok(SettledBet {
        player: r.get(0)?,
        bet: r.get::<_, i64>(1)? as u64,
        client_seed: r.get(2)?,
        cashed_at: r.get(3)?,
        payout: r.get::<_, i64>(4)? as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Play, SCHEMA_1};
    use engine::crash;

    fn bet(n: u8, chips: u64) -> CrashBet {
        CrashBet {
            request_id: format!("{n:032x}"),
            bet: chips,
            auto: None,
            client_seed: [n; 32],
        }
    }

    #[test]
    fn upgrades_a_stage_1_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("casino.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(SCHEMA_1).unwrap();
        old.execute_batch(
            "INSERT INTO accounts VALUES (1, 'guest-1', x'00', 1000, zeroblob(32), 0, NULL, 0, 0);
             INSERT INTO ledger VALUES (1, 1, 1000, 'start', NULL, 1000, 0);",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let mut store = Store::open(&path).unwrap();
            assert!(store.ledger_matches().unwrap());
            assert_eq!(store.open_crash(0).unwrap().0, 1);
        }
    }

    #[test]
    fn a_finished_round_is_verifiable() {
        let mut store = Store::in_memory().unwrap();
        let (a, b) = (
            store.create_guest(0).unwrap(),
            store.create_guest(0).unwrap(),
        );
        let (id, commitment) = store.open_crash(0).unwrap();
        // b bets first, so b's value comes first.
        let second = store.crash_bet(&b.token, id, &bet(2, 20), 0).unwrap();
        store.crash_bet(&a.token, id, &bet(1, 10), 0).unwrap();
        let point = store.start_crash(id).unwrap();

        let hidden = store.crash_round(id).unwrap().unwrap();
        assert_eq!(hidden.commitment, commitment);
        assert!(hidden.revealed.is_none() && hidden.bets.is_empty());

        store.pay_crash(second.bet_id, 150, 0).unwrap();
        store.finish_crash(id).unwrap();
        let round = store.crash_round(id).unwrap().unwrap();
        let shown = round.revealed.unwrap();
        assert_eq!(fair::prev_seed(&shown.server_seed), commitment);
        assert_eq!(shown.client_seed, fair::sha256(&[&[2; 32], &[1; 32]]));
        let outcome = fair::outcome(&shown.server_seed, &shown.client_seed, id as u64);
        assert_eq!(crash::point(&mut Stream::new(outcome)), point);
        assert_eq!(shown.point, Some(point));
        assert_eq!(round.bets[0].cashed_at, Some(150));
        assert_eq!((round.bets[0].payout, round.bets[1].payout), (30, 0));
        assert_ne!(store.open_crash(0).unwrap().0, id);
    }

    #[test]
    fn a_bet_is_charged_and_paid_once() {
        let mut store = Store::in_memory().unwrap();
        let token = store.create_guest(0).unwrap().token;
        let (id, _) = store.open_crash(0).unwrap();
        let first = store.crash_bet(&token, id, &bet(1, 100), 0).unwrap();
        assert_eq!(first.balance, 900);
        let found = store.find_crash_bet(&token, &bet(1, 0).request_id).unwrap();
        assert_eq!(found.as_ref(), Some(&first));
        assert!(store.crash_bet(&token, id, &bet(2, 100), 0).is_err());
        assert_eq!(store.account(&token).unwrap().balance, 900);

        assert_eq!(store.pay_crash(first.bet_id, 247, 0).unwrap(), (247, 1_147));
        assert_eq!(store.pay_crash(first.bet_id, 900, 0).unwrap(), (247, 1_147));
        assert!(store.ledger_matches().unwrap());
    }

    #[test]
    fn bad_bets() {
        let mut store = Store::in_memory().unwrap();
        let token = store.create_guest(0).unwrap().token;
        let (id, _) = store.open_crash(0).unwrap();
        for auto in [Some(100), Some(10_001), Some(0)] {
            let bet = CrashBet { auto, ..bet(1, 10) };
            assert!(matches!(
                store.crash_bet(&token, id, &bet, 0),
                Err(Error::BadAuto)
            ));
        }
        for chips in [9, 501] {
            let result = store.crash_bet(&token, id, &bet(1, chips), 0);
            assert!(matches!(result, Err(Error::BadBet)));
        }
        store.crash_bet(&token, id, &bet(1, 500), 0).unwrap();
        store.finish_crash(id).unwrap();
        let (id, _) = store.open_crash(0).unwrap();
        store.crash_bet(&token, id, &bet(2, 400), 0).unwrap();
        store.finish_crash(id).unwrap();
        let (id, _) = store.open_crash(0).unwrap();
        assert!(matches!(
            store.crash_bet(&token, id, &bet(3, 200), 0),
            Err(Error::NotEnoughChips { balance: 100 })
        ));
    }

    #[test]
    fn restart_refunds_open_bets_once() {
        let mut store = Store::in_memory().unwrap();
        let (a, b) = (
            store.create_guest(0).unwrap(),
            store.create_guest(0).unwrap(),
        );
        let (id, _) = store.open_crash(0).unwrap();
        assert_eq!(store.open_crash(0).unwrap().0, id); // nobody bet: same round
        store.crash_bet(&a.token, id, &bet(1, 100), 0).unwrap();
        let paid = store.crash_bet(&b.token, id, &bet(2, 100), 0).unwrap();
        store.start_crash(id).unwrap();
        store.pay_crash(paid.bet_id, 200, 0).unwrap();

        let next = store.open_crash(0).unwrap().0;
        assert_ne!(next, id);
        assert_eq!(store.open_crash(0).unwrap().0, next);
        assert_eq!(store.account(&a.token).unwrap().balance, 1_000);
        assert_eq!(store.account(&b.token).unwrap().balance, 1_100);
        assert!(store.ledger_matches().unwrap());
        let round = store.crash_round(id).unwrap().unwrap();
        assert!(round.void && round.revealed.unwrap().point.is_none());
    }

    #[test]
    fn big_crash_wins_reach_the_lobby() {
        let mut store = Store::in_memory().unwrap();
        let guest = store.create_guest(0).unwrap();
        for (n, at) in [(1, 4_999), (2, 5_000)] {
            let (id, _) = store.open_crash(0).unwrap();
            let placed = store.crash_bet(&guest.token, id, &bet(n, 10), 0).unwrap();
            store.pay_crash(placed.bet_id, at, n as i64).unwrap();
            store.finish_crash(id).unwrap();
        }
        let slots = BetRequest {
            request_id: "s".into(),
            bet: 10,
            client_seed: [0; 32],
            play: Play::Slots,
        };
        let spin = store.play(&guest.token, &slots, 9).unwrap();
        store
            .db
            .execute(
                "UPDATE rounds SET hundredths = 7500 WHERE id = ?1",
                [spin.id],
            )
            .unwrap();
        let wins = store.lobby(9).unwrap().big_wins;
        let found: Vec<_> = wins
            .iter()
            .map(|w| (w.game.as_str(), w.hundredths))
            .collect();
        assert_eq!(found, [("slots", 7_500), ("crash", 5_000)]);
        assert_eq!(wins[1].payout, 500);
    }
}
