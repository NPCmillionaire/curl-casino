# Slots by Curl Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `curl -fsSL <url>/slots | sh` plays the 3-reel slot against a server, and `curl <url>` shows a live lobby.

**Architecture:** One new crate, `server`, wraps the existing `engine`. A spin is settled and saved in one SQLite transaction, then its animation is streamed as text. The shell script only reads keys and makes requests.

**Tech Stack:** Rust 2021, axum 0.8, tokio 1, rusqlite 0.44 (`bundled`), getrandom, futures-util; POSIX sh; Python 3 standard library for terminal tests.

**Spec:** `docs/superpowers/specs/2026-12-30-curl-casino-multiplayer-design.md` (stage 1 of section 11)

## Amendment 2026-12-30: quick games

Cam approved the plan and added coinflip and other simple games. Where this
section and a task disagree, this section wins.

- **Task 0 (engine):** add `coinflip.rs` (`Side { Heads, Tails }`,
  `flip(&mut Stream) -> Side` from `below(2)`, `pays(pick, landed) -> u32`, 196)
  and `dice.rs` (`Bet { Under, Seven, Over }`, `roll(&mut Stream) -> [u8; 2]`
  from `below(6) + 1` twice, `pays(bet, roll) -> u32`, 230 or 580). Test exact
  returns over all outcomes. Append 20 golden lines for each; existing lines
  must not change. Document both in `engine/README.md`.
- **Types:** `Play { Slots, Coinflip(Side), Dice(Bet), Baccarat(Bet) }` with
  `Play::parse(game, pick)`; `Outcome` holds the matching result. `spin` becomes
  `play`, `SpinRequest` becomes `BetRequest` with a `play` field, and `Round.spin`
  becomes `play`, `outcome` and `hundredths`. `rounds` gains `pick TEXT NOT NULL`;
  `accounts.spins` is `plays`. One nonce sequence per player covers all games.
- **Routes:** `POST /v1/play/{game}` replaces `/v1/slots/spin` and takes `pick`
  (empty for slots). `GET /play`, `/slots`, `/coinflip`, `/dice` and `/baccarat`
  return one script, `play.sh`, with `@GAME@` replaced (`menu` for `/play`).
- **Drawing:** every game uses 15 frames of 8 lines: 5 for the game, 3 for
  the result. The round number moves to the last line so 40 columns always fit.
- **Keys:** slots space; coinflip `h` `t`; dice `u` `s` `o`; baccarat `p` `b` `t`;
  space repeats the last bet; `m` opens the menu. Chips carry over between games.
- **Lost connection twice:** the script keeps the request and its ID, and the
  next bet key finishes that bet instead of making a new one.
- **Tests:** settle, draw, HTTP and terminal tests cover all four games. The
  terminal test file is `play_tty.py`.

## Global Constraints

- Do not change `engine`'s existing behaviour or existing lines of `engine/tests/golden.txt`.
- Bets are whole chips, 10 to 500. New accounts get 1,000. Below 10 chips, refill to 1,000 at most once an hour.
- The server stores only the SHA-256 of a token. Tokens never appear in URLs, process arguments or logs.
- Balance and ledger row change in the same transaction.
- Script: POSIX `sh`, needs only `curl` and standard tools, fits 40 columns.
- Token file: `~/.config/curl-casino/token`, mode 0600.
- Lobby big win: 50× or more (`hundredths >= 5_000`).
- Not in this stage: installer, real names, chat, tables. The lobby must not advertise them.
- End every commit message with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

## Review Focus

1. Holding down space: one spin per animation, no queue of surprise bets (Task 5).
2. Connection drops mid-animation: the retry shows the same result and charges once (Tasks 2, 5).
3. Saved token is damaged or unknown: say so, play as a guest, leave the file alone (Task 5).
4. Bet larger than the balance: a clear message, nothing charged (Tasks 2, 5).
5. Ctrl-C mid-spin: the terminal is usable afterwards (Task 5).

## Files

| File | Job |
|---|---|
| `server/src/lib.rs` | Module list |
| `server/src/store.rs` | SQLite: accounts, ledger, rounds, settling a spin |
| `server/src/render.rs` | Turns a settled round into text frames |
| `server/src/limit.rs` | Rate limits |
| `server/src/web.rs` | Routes, authentication, streaming |
| `server/src/slots.sh` | The script players run |
| `server/src/main.rs` | Settings and startup |
| `server/tests/http.rs` | Tests over HTTP |
| `server/tests/slots_tty.py` | Runs the script in a real terminal |

---

### Task 1: Accounts and ledger

**Files:** Create `server/Cargo.toml`, `server/src/lib.rs`, `server/src/store.rs`. Modify `Cargo.toml` (add `"server"` to `members`). Tests inside `store.rs`.

**Interfaces — Produces:**

```rust
pub struct Store { /* rusqlite::Connection */ }
pub struct Account { pub id: i64, pub name: String, pub balance: u64, pub commitment: Hash }
pub struct NewGuest { pub token: String, pub account: Account } // token: 64 lowercase hex
#[derive(Debug)]
pub enum Error { UnknownToken, BadBet, NotEnoughChips { balance: u64 },
                 RefillNotNeeded, RefillTooSoon { wait_secs: i64 }, Db(rusqlite::Error) }
impl Store {
    pub fn open(path: &Path) -> Result<Store, Error>;
    pub fn in_memory() -> Result<Store, Error>;
    pub fn create_guest(&mut self, now: i64) -> Result<NewGuest, Error>;
    pub fn account(&self, token: &str) -> Result<Account, Error>;
    pub fn refill(&mut self, token: &str, now: i64) -> Result<Account, Error>;
    pub fn ledger_matches(&self) -> Result<bool, Error>;
}
```

`Hash` is `engine::fair::Hash`. `now` is Unix seconds, always passed in.

Schema (`user_version = 1`, WAL, foreign keys on, `busy_timeout` 5000):

```sql
CREATE TABLE accounts (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  token_hash BLOB NOT NULL UNIQUE, balance INTEGER NOT NULL CHECK (balance >= 0),
  next_seed BLOB NOT NULL, spins INTEGER NOT NULL DEFAULT 0,
  refilled_at INTEGER, last_seen INTEGER NOT NULL, created_at INTEGER NOT NULL);
CREATE TABLE rounds (id INTEGER PRIMARY KEY, game TEXT NOT NULL,
  account_id INTEGER NOT NULL REFERENCES accounts(id), request_id TEXT NOT NULL,
  bet INTEGER NOT NULL, server_seed BLOB NOT NULL, client_seed BLOB NOT NULL,
  nonce INTEGER NOT NULL, hundredths INTEGER NOT NULL, payout INTEGER NOT NULL,
  balance_after INTEGER NOT NULL, next_commitment BLOB NOT NULL, created_at INTEGER NOT NULL,
  UNIQUE (account_id, request_id));
CREATE TABLE ledger (id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL REFERENCES accounts(id),
  delta INTEGER NOT NULL, reason TEXT NOT NULL, round_id INTEGER REFERENCES rounds(id),
  balance_after INTEGER NOT NULL, created_at INTEGER NOT NULL);
```

- [ ] **Step 1: Write failing tests**
  - `guest_starts_with_1000`: balance 1000; name matches `guest-` plus digits; `account(&token)` returns the same id; `ledger_matches()`.
  - `token_is_not_stored`: no column of `accounts` contains the token as text or as its 32 raw bytes.
  - `unknown_token`: 64 zeros, an empty string and `"x"` all give `UnknownToken`.
  - `refill_rules`, setting balances through a test-only helper that also writes a ledger row: balance 10 → `RefillNotNeeded`; balance 9 at `now=1000` → balance 1000; balance 0 at `now=1001` → `RefillTooSoon { wait_secs: 3599 }`; at `now=4600` → 1000.
  - `reopen_keeps_accounts`: open a file in a temp directory, create a guest, drop, reopen, same balance.
- [ ] **Step 2:** `cargo test -p server` — fails to compile.
- [ ] **Step 3: Implement.** Token and seeds come from `getrandom::fill`. `commitment` is `engine::fair::prev_seed(&next_seed)`. Guest numbers are random from 1000 to 999999, redrawn if taken. `ledger_matches` checks that each balance equals both the sum of its deltas and its latest `balance_after`. Every write uses `transaction_with_behavior(Immediate)`.
- [ ] **Step 4:** `cargo test -p server` — passes.
- [ ] **Step 5:** Commit `feat(server): add accounts and chip ledger`.

### Task 2: Settle a spin

**Files:** Modify `server/src/store.rs`.

**Interfaces — Consumes:** Task 1; `engine::{fair, money, slot1}`. **Produces:**

```rust
pub struct SpinRequest { pub request_id: String, pub bet: u64, pub client_seed: Hash }
pub struct Round { pub id: i64, pub player: String, pub bet: u64, pub server_seed: Hash,
    pub client_seed: Hash, pub nonce: u64, pub spin: slot1::Spin, pub payout: u64,
    pub balance_after: u64, pub next_commitment: Hash, pub created_at: i64 }
pub struct Lobby { pub active: Vec<String>, pub big_wins: Vec<Round> }
impl Store {
    pub fn spin(&mut self, token: &str, req: &SpinRequest, now: i64) -> Result<Round, Error>;
    pub fn round(&self, id: i64) -> Result<Option<Round>, Error>;
    pub fn lobby(&self, now: i64) -> Result<Lobby, Error>;
}
```

- [ ] **Step 1: Write failing tests**
  - `spin_is_verifiable`: read the commitment, spin, then `verify_seed(&round.server_seed, &commitment)`; recomputing `slot1::spin(&mut Stream::new(outcome(&server_seed, &client_seed, nonce)))` equals `round.spin`; `account().commitment == round.next_commitment`; nonces run 0, 1, 2.
  - `chips_add_up`: `balance_after == before - bet + payout`; `ledger_matches()` after 500 spins, refilling when needed.
  - `retry_charges_once`: the same `request_id` twice gives the same round id and one charge, also when the retry has a different bet.
  - `request_ids_are_per_player`: two players using the same `request_id` get two rounds.
  - `bad_bets`: 0, 9 and 501 → `BadBet`; bet 500 with 499 chips → `NotEnoughChips { balance: 499 }`; no ledger rows added, seed unchanged.
  - `lobby_lists`: active means seen in the last 300 seconds; big wins are the latest 5 with `hundredths >= 5_000`, newest first (insert rows directly).
- [ ] **Step 2:** `cargo test -p server` — new tests fail.
- [ ] **Step 3: Implement.** In one transaction: find the account, return the existing round if `request_id` is known, check the bet, settle with `money::payout`, save the round, write one ledger row each for `bet` and `win` (skip a zero win), then store a fresh `next_seed`, `spins + 1` and `last_seen`. `round` recomputes `spin` from the seeds.
- [ ] **Step 4:** `cargo test -p server` — passes.
- [ ] **Step 5:** Commit `feat(server): settle slot spins`.

### Task 3: Draw the reels

**Files:** Create `server/src/render.rs`.

**Interfaces — Consumes:** `Round`, `Lobby`. **Produces:**

```rust
#[derive(Clone, Copy)] pub enum Style { Color, Mono, Ascii }
pub fn frames(round: &Round, style: Style) -> Vec<String>;  // the last one is the result
pub fn round_text(round: &Round) -> String;
pub fn lobby_text(lobby: &Lobby, url: &str) -> String;
pub fn lobby_html(lobby: &Lobby, url: &str) -> String;
```

The final frame, 8 lines:

```
      ┌─────┬─────┬─────┐
      │  ■  │  ★  │  ▲  │
    > │  ●  │  ●  │  $  │ <
      │  ▲  │  ◆  │  ■  │
      └─────┴─────┴─────┘
  WIN 100  (4x)
  chips 1,075   bet 25   round 128
  next 9f2c4e0b7a1d5533
```

A loss prints `no win`. `next` is the first 16 hex characters of the next commitment. ASCII symbols are `7 $ D * C B -`, with `+`, `-` and `|` borders.

- [ ] **Step 1: Write failing tests**
  - `last_frame_shows_the_result`: for 200 seeds, the middle row equals `round.spin.symbols`; the rows above and below are the neighbouring stops on `STRIP`, wrapping at 0 and 31.
  - `fits_40_columns`: with escape codes removed, no line is over 40 characters, including balance 999,999,999 and round 9,999,999.
  - `styles`: `Ascii` output is all ASCII; `Mono` and `Ascii` contain no colour codes (`ESC[...m`).
  - `frames_overwrite`: every frame has 8 lines, and each after the first starts with `ESC[8A\r`.
  - `round_text_has_everything`: contains full hex for server seed, client seed and commitment, plus nonce, stops, bet and payout.
  - `lobby`: text contains `curl -fsSL <url>/slots | sh`; HTML escapes `<` in a name.
- [ ] **Step 2:** `cargo test -p server render` — fails.
- [ ] **Step 3: Implement.** 15 frames; reels stop on frames 7, 11 and 15; moving reels step through `STRIP`. Each line ends with `ESC[K`.
- [ ] **Step 4:** `cargo test -p server render` — passes.
- [ ] **Step 5:** Commit `feat(server): draw slot frames and lobby`.

### Task 4: HTTP server

**Files:** Create `server/src/limit.rs`, `server/src/web.rs`, `server/src/main.rs`, `server/tests/http.rs`, and a placeholder `server/src/slots.sh` containing only a comment.

**Interfaces — Consumes:** Tasks 1–3. **Produces:**

```rust
pub struct Config { pub url: String, pub trust_proxy: bool, pub frame_ms: u64 }
pub fn app(store: Store, config: Config) -> axum::Router;
pub struct Limiter; // new(max: u32, window_secs: i64); allow(&mut self, key: &str, now: i64) -> bool
```

| Route | Response |
|---|---|
| `GET /` | HTML if `Accept` includes `text/html`, otherwise text |
| `GET /slots` | The script, with `@URL@` replaced |
| `POST /v1/guest` | `token=`, `name=`, `balance=`, `commitment=`, one per line |
| `GET /v1/me` | The same without `token` |
| `POST /v1/refill` | The same as `/v1/me` |
| `POST /v1/slots/spin` | Form fields `id` (32 hex), `bet`, `client_seed` (64 hex), `style` (`color`, `mono`, `ascii`). Streams frames, `frame_ms` apart |
| `GET /round/{id}` | `round_text`, or 404 |

Authentication is `Authorization: Bearer <token>`. Errors are one plain sentence: 400 bad input, 401 unknown token, 409 not enough chips or refill refused, 429 too many requests. All responses are `Cache-Control: no-store`.

Limits: 10 guests an hour per IP, 120 spins a minute per account. Request bodies up to 1 KB. With `trust_proxy`, the IP is the last `X-Forwarded-For` entry; otherwise that header is ignored.

Settings: `CASINO_ADDR` (`127.0.0.1:7777`), `CASINO_DB` (`casino.db`), `CASINO_URL` (`http://127.0.0.1:7777`), `CASINO_TRUST_PROXY` (`0`). Startup fails if `CASINO_URL` does not match `^https?://[A-Za-z0-9.:-]+$`, since it goes into a shell script.

- [ ] **Step 1: Write failing tests** in `http.rs`, with `frame_ms: 0` and a database file, so tests can open a second `Store` to check it
  - `guest_then_spin`: 200; the last frame's balance matches `/v1/me`.
  - `spin_settles_before_streaming`: drop the body after the first chunk; `/v1/me` shows the new balance; the same `id` returns the same round number.
  - `errors`: no token 401; bet 501, bet `abc`, a short seed and a short id 400; bet above balance 409; refill at 1,000 chips 409.
  - `guest_limit`: the 11th guest from one IP gets 429; a changing `X-Forwarded-For` does not avoid it unless `trust_proxy` is on.
  - `parallel_spins`: 50 at once on one account; `ledger_matches()` and no negative balance.
  - `lobby_formats`: curl's default `Accept: */*` gets text, a browser's gets HTML.
  - `limiter_forgets`: allowed again after the window, and expired keys are removed.
- [ ] **Step 2:** `cargo test -p server --test http` — fails.
- [ ] **Step 3: Implement.** `Arc<Mutex<Store>>`, used inside `tokio::task::spawn_blocking`. Stream with `Body::from_stream` over `futures_util::stream::unfold`. `main` shuts down cleanly on Ctrl-C and SIGTERM.
- [ ] **Step 4:** `cargo test -p server` — passes. Then run the server and check `curl -s 127.0.0.1:7777` prints the lobby.
- [ ] **Step 5:** Add `*.db`, `*.db-shm` and `*.db-wal` to `.gitignore`. Commit `feat(server): serve slots and lobby over HTTP`.

### Task 5: The slots script

**Files:** Replace `server/src/slots.sh`. Create `server/tests/slots_tty.py`.

**Interfaces — Consumes:** Task 4's routes.

What it does:
- The first line is a comment telling anyone who sees the source to add `| sh`. Everything else is in `main()`, called on the last line.
- Checks for `curl` and an openable `/dev/tty`, with a one-line error otherwise.
- Style: `ascii` if `TERM=dumb` or the locale is not UTF-8; `mono` if `NO_COLOR` is set; otherwise `color`.
- A token file must be exactly 64 hex characters and accepted by `/v1/me`. Otherwise it prints `Saved login didn't work, playing as a guest.` and leaves the file alone. A network failure exits with an error instead of creating a guest.
- Keys: space spins; `+` (or `=`) and `-` move through 10, 25, 50, 100, 250, 500; `r` refills; `q` quits.
- Sends the token with `printf 'header = "Authorization: Bearer %s"\n' "$token" | curl -K - ...`.
- Each spin makes a new `id` and `client_seed` with `od -An -tx1` from `/dev/urandom`. If curl fails to connect or is cut off, it retries once with the same values.
- After each spin, throws away keys pressed during the animation (`stty min 0 time 0`, read, then restore).
- `trap` on EXIT, INT, TERM and HUP restores the saved `stty` state and shows the cursor.
- On quit, a guest without a token file sees `Save this login to keep your chips? [y/N]`. If a file exists, it is never overwritten.

- [ ] **Step 1: Write failing tests.** `slots_tty.py <shell>` starts the built server on a free port with a temporary database and `HOME`, runs `curl -fsSL $URL/slots | <shell>` in a `pty` at 40×24, and checks:
  - `play_and_quit`: space gives `round 1`; `q` then `n` exits 0 and leaves `HOME` empty.
  - `save_login`: `q` then `y` writes the file with mode 0600; the next run has the same balance.
  - `held_space`: 20 spaces during one animation create exactly 1 round.
  - `dropped_connection`: a small proxy inside the test cuts the first spin response after one frame; the script shows a result, and the database has 1 round.
  - `bad_token`: a damaged file and an unknown token each print the message; the file is unchanged.
  - `too_poor`: balance set to 20, bet 25: the server's message is shown, no round is created, and the script keeps running.
  - `ctrl_c`: sent mid-animation; `termios` settings equal those from before.
  - `cut_off_download`: for 20 cut points before the last line, running the partial script makes no requests.
  - `no_token_in_ps`: a fake `curl` early in `PATH` records its arguments; none contains the token.
- [ ] **Step 2:** `cargo build -p server && python3 server/tests/slots_tty.py sh` — fails.
- [ ] **Step 3: Implement the script.**
- [ ] **Step 4:** Run for `dash`, `bash` and `zsh` at the same time — all pass. Run `shellcheck -s sh server/src/slots.sh` if it is installed.
- [ ] **Step 5:** Commit `feat: play slots with curl`.

### Task 6: Run it for real

**Files:** Create `README.md`.

- [ ] **Step 1:** Write `README.md`: what it is, how to run the server and play locally, the four settings, how to check a round by hand (pointing to `engine/README.md`), and this Caddy block with a note that `flush_interval -1` keeps the animation smooth:

```
casino.example.com {
    reverse_proxy 127.0.0.1:7777 {
        flush_interval -1
    }
}
```

- [ ] **Step 2:** In a separate clone of the branch, follow the README exactly. Play 10 spins, quit, save, return, and confirm the balance.
- [ ] **Step 3:** Take one round from `/round/<id>` and recompute it with a throwaway Python script written only from `engine/README.md`. The stops and payout must match.
- [ ] **Step 4:** Repeat Task 5's `dash` and `bash` runs on Linux (the `arch` machine, with Cam's OK).
- [ ] **Step 5:** `cargo fmt --check`, `cargo clippy --workspace -- -D warnings` and `cargo test --workspace` all pass. Commit `docs: add README`.

Putting it on the VPS under a real domain is a separate step that needs Cam's go-ahead.
