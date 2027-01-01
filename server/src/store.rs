//! Accounts, chips and settled bets, in SQLite. Every chip movement is a
//! ledger row written in the same transaction as the balance.

mod crash;

pub use crash::{CrashBet, CrashRound, CrashSeat, Revealed};

use crate::games::{Outcome, Play};
pub use engine::fair::Hash;
use engine::fair::{self, Stream};
use engine::money;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use std::path::Path;
use std::time::Duration;

pub const MIN_BET: u64 = 10;
pub const MAX_BET: u64 = 500;
pub const START_CHIPS: u64 = 1_000;
pub const BIG_WIN_HUNDREDTHS: u32 = 5_000;
const REFILL_WAIT_SECS: i64 = 3_600;
const ACTIVE_SECS: i64 = 300;

const SCHEMA_1: &str = "
CREATE TABLE accounts (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  token_hash BLOB NOT NULL UNIQUE, balance INTEGER NOT NULL CHECK (balance >= 0),
  next_seed BLOB NOT NULL, plays INTEGER NOT NULL DEFAULT 0,
  refilled_at INTEGER, last_seen INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX accounts_last_seen ON accounts (last_seen);
CREATE TABLE rounds (id INTEGER PRIMARY KEY, game TEXT NOT NULL, pick TEXT NOT NULL,
  account_id INTEGER NOT NULL REFERENCES accounts(id), request_id TEXT NOT NULL,
  bet INTEGER NOT NULL, server_seed BLOB NOT NULL, client_seed BLOB NOT NULL,
  nonce INTEGER NOT NULL, hundredths INTEGER NOT NULL, payout INTEGER NOT NULL,
  balance_after INTEGER NOT NULL, next_commitment BLOB NOT NULL, created_at INTEGER NOT NULL,
  UNIQUE (account_id, request_id));
CREATE INDEX rounds_big_wins ON rounds (id) WHERE hundredths >= 5000;
CREATE TABLE ledger (id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL REFERENCES accounts(id),
  delta INTEGER NOT NULL, reason TEXT NOT NULL, round_id INTEGER REFERENCES rounds(id),
  balance_after INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX ledger_account ON ledger (account_id, id);
PRAGMA user_version = 1;
";

const ROUND_COLUMNS: &str = "SELECT r.id, a.name, r.game, r.pick, r.bet, r.server_seed,
  r.client_seed, r.nonce, r.payout, r.balance_after, r.next_commitment, r.created_at
  FROM rounds r JOIN accounts a ON a.id = r.account_id";

pub struct Store {
    db: Connection,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub balance: u64,
    /// SHA-256 of the seed that will settle this player's next bet.
    pub commitment: Hash,
}

pub struct NewGuest {
    /// 64 lowercase hex characters. Only its hash is stored.
    pub token: String,
    pub account: Account,
}

pub struct BetRequest {
    /// Chosen by the player. Repeating it returns the same round.
    pub request_id: String,
    pub bet: u64,
    pub client_seed: Hash,
    pub play: Play,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Round {
    pub id: i64,
    pub player: String,
    pub play: Play,
    pub outcome: Outcome,
    pub hundredths: u32,
    pub bet: u64,
    pub server_seed: Hash,
    pub client_seed: Hash,
    pub nonce: u64,
    pub payout: u64,
    pub balance_after: u64,
    pub next_commitment: Hash,
    pub created_at: i64,
}

pub struct Lobby {
    pub active: Vec<String>,
    pub big_wins: Vec<BigWin>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BigWin {
    pub player: String,
    pub game: String,
    pub payout: u64,
    pub hundredths: u32,
}

#[derive(Debug)]
pub enum Error {
    UnknownToken,
    BadBet,
    NotEnoughChips { balance: u64 },
    RefillNotNeeded,
    RefillTooSoon { wait_secs: i64 },
    BadAuto,
    BetsClosed,
    AlreadyIn,
    NotIn,
    NotStarted,
    TooLate,
    Db(rusqlite::Error),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, Error> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        Store::prepare(db)
    }

    pub fn in_memory() -> Result<Store, Error> {
        Store::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut db: Connection) -> Result<Store, Error> {
        db.pragma_update(None, "foreign_keys", true)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 0 {
            tx.execute_batch(SCHEMA_1)?;
        }
        if version < 2 {
            tx.execute_batch(crash::SCHEMA_2)?;
        }
        tx.commit()?;
        Ok(Store { db })
    }

    pub fn create_guest(&mut self, now: i64) -> Result<NewGuest, Error> {
        let secret = random();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let name = loop {
            let mut numbers = Stream::new(random());
            let name = format!("guest-{}", 1_000 + numbers.below(999_000));
            let taken: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM accounts WHERE name = ?1)",
                [&name],
                |r| r.get(0),
            )?;
            if !taken {
                break name;
            }
        };
        tx.execute(
            "INSERT INTO accounts (name, token_hash, balance, next_seed, last_seen, created_at)
             VALUES (?1, ?2, 0, ?3, ?4, ?4)",
            params![name, fair::sha256(&[&secret]), random(), now],
        )?;
        let id = tx.last_insert_rowid();
        add_chips(&tx, id, START_CHIPS as i64, "start", Source::House, now)?;
        let account = tx.query_row(
            "SELECT id, name, balance, next_seed FROM accounts WHERE id = ?1",
            [id],
            account_from,
        )?;
        tx.commit()?;
        Ok(NewGuest {
            token: hex(&secret),
            account,
        })
    }

    pub fn account(&self, token: &str) -> Result<Account, Error> {
        find_account(&self.db, token)
    }

    /// Tops a player below the minimum bet back up, at most once an hour.
    pub fn refill(&mut self, token: &str, now: i64) -> Result<Account, Error> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let account = find_account(&tx, token)?;
        if account.balance >= MIN_BET {
            return Err(Error::RefillNotNeeded);
        }
        let last: Option<i64> = tx.query_row(
            "SELECT refilled_at FROM accounts WHERE id = ?1",
            [account.id],
            |r| r.get(0),
        )?;
        if let Some(last) = last {
            let wait_secs = last + REFILL_WAIT_SECS - now;
            if wait_secs > 0 {
                return Err(Error::RefillTooSoon { wait_secs });
            }
        }
        let missing = (START_CHIPS - account.balance) as i64;
        add_chips(&tx, account.id, missing, "refill", Source::House, now)?;
        tx.execute(
            "UPDATE accounts SET refilled_at = ?1, last_seen = ?1 WHERE id = ?2",
            params![now, account.id],
        )?;
        tx.commit()?;
        self.account(token)
    }

    /// Settles and saves one bet. A repeated `request_id` charges nothing and
    /// returns the first round, whatever else the repeat asks for.
    pub fn play(&mut self, token: &str, req: &BetRequest, now: i64) -> Result<Round, Error> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let account = find_account(&tx, token)?;
        let known = tx
            .query_row(
                &format!("{ROUND_COLUMNS} WHERE r.account_id = ?1 AND r.request_id = ?2"),
                params![account.id, req.request_id],
                round_from,
            )
            .optional()?;
        if let Some(round) = known {
            return Ok(round);
        }
        if !(MIN_BET..=MAX_BET).contains(&req.bet) {
            return Err(Error::BadBet);
        }
        if account.balance < req.bet {
            return Err(Error::NotEnoughChips {
                balance: account.balance,
            });
        }

        let (seed, nonce): (Hash, i64) = tx.query_row(
            "SELECT next_seed, plays FROM accounts WHERE id = ?1",
            [account.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (_, hundredths) = settle(req.play, &seed, &req.client_seed, nonce as u64);
        let payout = money::payout(req.bet, hundredths).expect("bets are at most 500 chips");
        let balance_after = account.balance - req.bet + payout;
        let next_seed = random();
        let (game, pick) = req.play.names();
        tx.execute(
            "INSERT INTO rounds (game, pick, account_id, request_id, bet, server_seed, client_seed,
               nonce, hundredths, payout, balance_after, next_commitment, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                game,
                pick,
                account.id,
                req.request_id,
                req.bet as i64,
                seed,
                req.client_seed,
                nonce,
                hundredths,
                payout as i64,
                balance_after as i64,
                fair::prev_seed(&next_seed),
                now
            ],
        )?;
        let id = tx.last_insert_rowid();
        add_chips(
            &tx,
            account.id,
            -(req.bet as i64),
            "bet",
            Source::Round(id),
            now,
        )?;
        if payout > 0 {
            add_chips(
                &tx,
                account.id,
                payout as i64,
                "win",
                Source::Round(id),
                now,
            )?;
        }
        tx.execute(
            "UPDATE accounts SET next_seed = ?1, plays = plays + 1, last_seen = ?2 WHERE id = ?3",
            params![next_seed, now, account.id],
        )?;
        let round = tx.query_row(
            &format!("{ROUND_COLUMNS} WHERE r.id = ?1"),
            [id],
            round_from,
        )?;
        tx.commit()?;
        Ok(round)
    }

    pub fn round(&self, id: i64) -> Result<Option<Round>, Error> {
        let round = self
            .db
            .query_row(
                &format!("{ROUND_COLUMNS} WHERE r.id = ?1"),
                [id],
                round_from,
            )
            .optional()?;
        Ok(round)
    }

    pub fn lobby(&self, now: i64) -> Result<Lobby, Error> {
        let active = self
            .db
            .prepare("SELECT name FROM accounts WHERE last_seen >= ?1 ORDER BY last_seen DESC, id")?
            .query_map([now - ACTIVE_SECS], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let big_wins = self
            .db
            .prepare(&format!(
                "SELECT name, game, payout, hundredths FROM (
                   SELECT * FROM (
                     SELECT a.name, r.game, r.payout, r.hundredths, r.created_at AS at, r.id
                     FROM rounds r JOIN accounts a ON a.id = r.account_id
                     WHERE r.hundredths >= {BIG_WIN_HUNDREDTHS} ORDER BY r.id DESC LIMIT 5)
                   UNION ALL
                   SELECT * FROM (
                     SELECT a.name, 'crash', b.payout, b.cashed_at, b.paid_at, b.id
                     FROM crash_bets b JOIN accounts a ON a.id = b.account_id
                     WHERE b.cashed_at >= {BIG_WIN_HUNDREDTHS} ORDER BY b.id DESC LIMIT 5))
                 ORDER BY at DESC, id DESC LIMIT 5"
            ))?
            .query_map([], |r| {
                Ok(BigWin {
                    player: r.get(0)?,
                    game: r.get(1)?,
                    payout: r.get::<_, i64>(2)? as u64,
                    hundredths: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(Lobby { active, big_wins })
    }

    /// Whether every balance equals both the sum of its ledger rows and the
    /// balance recorded by the latest one.
    pub fn ledger_matches(&self) -> Result<bool, Error> {
        let wrong: i64 = self.db.query_row(
            "SELECT count(*) FROM accounts a WHERE
               a.balance IS NOT (SELECT sum(delta) FROM ledger WHERE account_id = a.id)
               OR a.balance IS NOT (SELECT balance_after FROM ledger
                                    WHERE account_id = a.id ORDER BY id DESC LIMIT 1)",
            [],
            |r| r.get(0),
        )?;
        Ok(wrong == 0)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads exactly 64 hex characters.
pub fn from_hex(text: &str) -> Option<Hash> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn random() -> Hash {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system has no randomness");
    bytes
}

fn settle(play: Play, server_seed: &Hash, client_seed: &Hash, nonce: u64) -> (Outcome, u32) {
    play.settle(&mut Stream::new(fair::outcome(
        server_seed,
        client_seed,
        nonce,
    )))
}

fn find_account(db: &Connection, token: &str) -> Result<Account, Error> {
    let secret = from_hex(token).ok_or(Error::UnknownToken)?;
    db.query_row(
        "SELECT id, name, balance, next_seed FROM accounts WHERE token_hash = ?1",
        [fair::sha256(&[&secret])],
        account_from,
    )
    .optional()?
    .ok_or(Error::UnknownToken)
}

/// What a ledger row belongs to.
enum Source {
    House,
    Round(i64),
    CrashBet(i64),
}

/// Changes a balance and records it. Call inside a transaction.
fn add_chips(
    db: &Connection,
    account_id: i64,
    delta: i64,
    reason: &str,
    source: Source,
    now: i64,
) -> Result<(), Error> {
    let (round_id, crash_bet_id) = match source {
        Source::House => (None, None),
        Source::Round(id) => (Some(id), None),
        Source::CrashBet(id) => (None, Some(id)),
    };
    let balance: i64 = db.query_row(
        "UPDATE accounts SET balance = balance + ?1 WHERE id = ?2 RETURNING balance",
        params![delta, account_id],
        |r| r.get(0),
    )?;
    db.execute(
        "INSERT INTO ledger (account_id, delta, reason, round_id, crash_bet_id, balance_after,
           created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            account_id,
            delta,
            reason,
            round_id,
            crash_bet_id,
            balance,
            now
        ],
    )?;
    Ok(())
}

fn account_from(r: &Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: r.get(0)?,
        name: r.get(1)?,
        balance: r.get::<_, i64>(2)? as u64,
        commitment: fair::prev_seed(&r.get(3)?),
    })
}

/// Recomputes the result from the seeds, so it is never stored twice.
fn round_from(r: &Row) -> rusqlite::Result<Round> {
    let (game, pick): (String, String) = (r.get(2)?, r.get(3)?);
    let play = Play::parse(&game, &pick).ok_or(rusqlite::Error::InvalidQuery)?;
    let (server_seed, client_seed): (Hash, Hash) = (r.get(5)?, r.get(6)?);
    let nonce = r.get::<_, i64>(7)? as u64;
    let (outcome, hundredths) = settle(play, &server_seed, &client_seed, nonce);
    Ok(Round {
        id: r.get(0)?,
        player: r.get(1)?,
        play,
        outcome,
        hundredths,
        bet: r.get::<_, i64>(4)? as u64,
        server_seed,
        client_seed,
        nonce,
        payout: r.get::<_, i64>(8)? as u64,
        balance_after: r.get::<_, i64>(9)? as u64,
        next_commitment: r.get(10)?,
        created_at: r.get(11)?,
    })
}

#[cfg(test)]
impl Store {
    /// Moves a balance to `to` with a matching ledger row.
    pub fn set_balance(&self, token: &str, to: u64) {
        let account = self.account(token).unwrap();
        let delta = to as i64 - account.balance as i64;
        add_chips(&self.db, account.id, delta, "test", Source::House, 0).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::coinflip::Side;
    use engine::fair::{outcome, verify_seed, Stream};

    fn guest() -> (Store, String) {
        let mut store = Store::in_memory().unwrap();
        let token = store.create_guest(0).unwrap().token;
        (store, token)
    }

    fn request(n: u32, bet: u64, play: Play) -> BetRequest {
        BetRequest {
            request_id: format!("{n:032x}"),
            bet,
            client_seed: [n as u8; 32],
            play,
        }
    }

    fn rows(store: &Store, table: &str) -> i64 {
        store
            .db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn guest_starts_with_1000() {
        let mut store = Store::in_memory().unwrap();
        let guest = store.create_guest(5).unwrap();
        assert_eq!(guest.account.balance, 1_000);
        let digits = guest.account.name.strip_prefix("guest-").unwrap();
        assert!(digits.parse::<u32>().is_ok());
        assert_eq!(store.account(&guest.token).unwrap().id, guest.account.id);
        assert!(store.ledger_matches().unwrap());
    }

    #[test]
    fn token_is_not_stored() {
        let (store, token) = guest();
        let raw = from_hex(&token).unwrap();
        let mut q = store.db.prepare("SELECT * FROM accounts").unwrap();
        let columns = q.column_count();
        let mut found = q.query([]).unwrap();
        let row = found.next().unwrap().unwrap();
        for i in 0..columns {
            match row.get_ref(i).unwrap() {
                rusqlite::types::ValueRef::Text(t) => assert_ne!(t, token.as_bytes()),
                rusqlite::types::ValueRef::Blob(b) => assert_ne!(b, raw),
                _ => {}
            }
        }
    }

    #[test]
    fn unknown_token() {
        let (store, _) = guest();
        for token in ["0".repeat(64).as_str(), "", "x", &"é".repeat(32)] {
            assert!(matches!(store.account(token), Err(Error::UnknownToken)));
        }
    }

    #[test]
    fn refill_rules() {
        let (mut store, token) = guest();
        store.set_balance(&token, 10);
        assert!(matches!(
            store.refill(&token, 1_000),
            Err(Error::RefillNotNeeded)
        ));
        store.set_balance(&token, 9);
        assert_eq!(store.refill(&token, 1_000).unwrap().balance, 1_000);
        store.set_balance(&token, 0);
        assert!(matches!(
            store.refill(&token, 1_001),
            Err(Error::RefillTooSoon { wait_secs: 3_599 })
        ));
        assert_eq!(store.refill(&token, 4_600).unwrap().balance, 1_000);
        assert!(store.ledger_matches().unwrap());
    }

    #[test]
    fn reopen_keeps_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("casino.db");
        let token = Store::open(&path).unwrap().create_guest(0).unwrap().token;
        let store = Store::open(&path).unwrap();
        assert_eq!(store.account(&token).unwrap().balance, 1_000);
    }

    #[test]
    fn ledger_check_catches_a_wrong_balance() {
        let (store, _) = guest();
        store
            .db
            .execute("UPDATE accounts SET balance = 1001", [])
            .unwrap();
        assert!(!store.ledger_matches().unwrap());
    }

    #[test]
    fn every_game_is_verifiable() {
        let (mut store, token) = guest();
        for (n, play) in Play::ALL.into_iter().enumerate() {
            let before = store.account(&token).unwrap();
            let r = store.play(&token, &request(n as u32, 10, play), 0).unwrap();
            assert!(verify_seed(&r.server_seed, &before.commitment));
            assert_eq!(r.nonce, n as u64);
            let mut s = Stream::new(outcome(&r.server_seed, &r.client_seed, r.nonce));
            assert_eq!(play.settle(&mut s), (r.outcome, r.hundredths));
            assert_eq!(store.account(&token).unwrap().commitment, r.next_commitment);
            assert_eq!(store.round(r.id).unwrap(), Some(r));
        }
        assert_eq!(store.round(999).unwrap(), None);
    }

    #[test]
    fn chips_add_up() {
        let (mut store, token) = guest();
        for n in 0..500 {
            if store.account(&token).unwrap().balance < 50 {
                store.set_balance(&token, 1_000);
            }
            let before = store.account(&token).unwrap().balance;
            let play = Play::ALL[n as usize % Play::ALL.len()];
            let r = store.play(&token, &request(n, 50, play), 0).unwrap();
            assert_eq!(r.payout, 50 * r.hundredths as u64 / 100);
            assert_eq!(r.balance_after, before - 50 + r.payout);
            assert_eq!(store.account(&token).unwrap().balance, r.balance_after);
        }
        assert!(store.ledger_matches().unwrap());
    }

    #[test]
    fn retry_charges_once() {
        let (mut store, token) = guest();
        let first = store.play(&token, &request(1, 10, Play::Slots), 0).unwrap();
        let other = request(1, 500, Play::Coinflip(Side::Heads));
        assert_eq!(store.play(&token, &other, 9).unwrap(), first);
        assert_eq!(rows(&store, "rounds"), 1);
        assert_eq!(store.account(&token).unwrap().balance, first.balance_after);
    }

    #[test]
    fn request_ids_are_per_player() {
        let (mut store, a) = guest();
        let b = store.create_guest(0).unwrap().token;
        let one = store.play(&a, &request(1, 10, Play::Slots), 0).unwrap();
        let two = store.play(&b, &request(1, 10, Play::Slots), 0).unwrap();
        assert_ne!(one.id, two.id);
    }

    #[test]
    fn bad_bets_change_nothing() {
        let (mut store, token) = guest();
        store.set_balance(&token, 499);
        let before = store.account(&token).unwrap();
        let ledger = rows(&store, "ledger");
        for bet in [0, 9, 501, u64::MAX] {
            let result = store.play(&token, &request(1, bet, Play::Slots), 0);
            assert!(matches!(result, Err(Error::BadBet)));
        }
        assert!(matches!(
            store.play(&token, &request(1, 500, Play::Slots), 0),
            Err(Error::NotEnoughChips { balance: 499 })
        ));
        assert_eq!(rows(&store, "ledger"), ledger);
        assert_eq!(rows(&store, "rounds"), 0);
        assert_eq!(store.account(&token).unwrap(), before);
    }

    #[test]
    fn lobby_lists_active_players_and_big_wins() {
        let mut store = Store::in_memory().unwrap();
        let old = store.create_guest(0).unwrap();
        let new = store.create_guest(700).unwrap();
        for n in 0..7 {
            let r = store
                .play(&new.token, &request(n, 10, Play::Slots), 700)
                .unwrap();
            let hundredths = if n == 6 { 4_999 } else { 5_000 + n };
            store
                .db
                .execute(
                    "UPDATE rounds SET hundredths = ?1 WHERE id = ?2",
                    params![hundredths, r.id],
                )
                .unwrap();
        }
        let lobby = store.lobby(1_000).unwrap();
        assert_eq!(lobby.active, vec![new.account.name]);
        assert!(!lobby.active.contains(&old.account.name));
        let sizes: Vec<u32> = lobby.big_wins.iter().map(|w| w.hundredths).collect();
        assert_eq!(sizes, [5_005, 5_004, 5_003, 5_002, 5_001]);
        assert!(store.lobby(1_001).unwrap().active.is_empty());
    }
}
