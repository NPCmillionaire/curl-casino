# Curl Casino — Multiplayer Design

**Date:** 2026-12-30
**Status:** Approved by Cam, 2026-12-30. Changed after approval to use the
existing `engine` crate (slot paytable, fairness inputs, build order). Cam
asked for coinflip and other simple games over curl the same day.
**Replaces:** the build order and client/server architecture of the
[August design](2026-08-28-curl-casino-design.md), and the offline client in the
[playable client design](2026-12-28-playable-client-design.md), whose screens and
`verify` command carry over to stage 2. August's Solana, session-key, drawing
and second-slot sections stand as later stages.

Items marked **(call)** were chosen by the designer, not by Cam.

## 1. Intent

A casino you play from a terminal, online, with other people. Everyone at a
table plays against the house and can see each other's bets, cards and chat.
Slots and the quick games can also be played with nothing but `curl`.

**Goals**
- Real casino games with standard rules.
- A stranger goes from the `curl` command to a first bet in under a minute.
- Tables are worth sitting at with one person online, and better with five.
- Any result can be checked by the player afterwards.

**Non-goals for this version:** real money, Solana, poker, the Bitcoin drawing,
the 5-reel slot, bots, native Windows (WSL works), a graphical web client.

**It has failed if** it feels like solo games with a chat box attached, if a
player's text can mess up someone else's terminal, or if chips appear or vanish.

## 2. Approaches considered

| Approach | Trade-off |
|---|---|
| **Installed Rust app** | Smooth, reconnects, can hold a wallet key locally later. Needs an install and builds for each platform. |
| **Only curl** | Purest fit for the name, no install. Choppier, and a poor place for a wallet. |
| **SSH** | Easiest to try. Not curl, and runs on the server, which conflicts with players signing with their own wallet later. |

**Cam picked the first two:** the installed app for everything, plus slots
through curl. SSH is not being built.

## 3. What people type

| Command | Result |
|---|---|
| `curl <domain>` | Lobby snapshot: tables, who is playing, recent big wins, how to join. Browsers get a small HTML page instead. |
| `curl -fsSL <domain>/install.sh \| sh` | Installs `curl-casino` |
| `curl-casino` | Full app: lobby, tables, slots |
| `curl -fsSL <domain>/play \| sh` | Menu of the curl games, with no install |
| `curl -fsSL <domain>/slots \| sh` | Straight to one game; also `/coinflip`, `/dice`, `/baccarat`, `/crash` |

The domain is one server setting; it still has to be chosen.

## 4. Games

All chips are whole numbers. Every game takes bets of 10 to 500 **(call)**.
At any table, three rounds without a bet frees the seat.

### Slots (curl and app)
The 3-reel machine already built in `engine/src/slot1.rs`: one payline, 32 stops
per reel, exact return **95.99%**, a win on 25.6% of spins, top prize 300×. Its
paytable is in the [engine README](../../../engine/README.md).

### Quick games (curl and app)
Solo games settled by one key press. Which games and the payouts are **(call)**.
Payouts are total return, rounded down to whole chips.

| Game | Bets | Pays | Return |
|---|---|---|---|
| Coinflip | heads, tails | 1.96x | 98% |
| Dice, two dice | under 7, over 7 | 2.3x | 95.83% |
| | exactly 7 | 5.8x | 96.67% |
| Baccarat | player, banker, tie | as below | as below |

Rounding costs most on small bets: a winning 10-chip coinflip returns 19.

### Crash (curl and app, no seat limit)
Approved by Cam, 2026-12-31. Everyone shares one round. A multiplier climbs from
1.00x until it crashes; cash out first to keep `bet x multiplier`.

- **Round:** the first bet opens 10 seconds of betting, as at the other tables.
  Then the climb at `e^(0.06t)` (2x after about 12 seconds, 10x after about 38),
  then a 5-second pause. One bet per player per round.
- **Crash point:** draw `r` in `0..2^32` from the round's seed. The point in
  hundredths is `floor(97 * 2^32 / (2^32 - r))`, capped at 100x. Below 1.01x
  is an instant crash. Any cash-out target returns 97%. Anyone still in at 100x
  is paid 100x.
- **Fairness:** as for tables in section 8, with the round number as `nonce` and
  players in the order they bet. The point is fixed before the climb and its
  seed is revealed after the crash, at `/crash/round/<id>`.
- **Cash out:** the server's clock decides, using when the request arrives.
  An automatic cash-out set with the bet protects players on slow connections.
  Leaving does not cancel a bet.
- **Restart mid-round:** bets not yet cashed out are refunded.
- **Over curl:** the script streams the shared round in the background while
  reading keys, and sends the cash-out as a second request.

### Blackjack (app, 5 seats)
Rules **(call)**: 6 decks, freshly shuffled each round; dealer stands on all 17s
and checks for blackjack; blackjack pays 3:2, rounded down; double on any first
two cards, including after a split; split equal-value cards up to four hands;
split aces get one card each, and 21 on them is not a blackjack. No insurance
or surrender.

- The first bet starts a 15-second betting window, which closes early once
  every seated player has bet.
- Each decision has 15 seconds, then the hand stands.
- People joining mid-round watch and can bet on the next one.
- Doubles and splits can take the total past 500, and are offered only if the
  player has enough chips.

### Roulette (app, 8 seats)
European single zero. Straight, split, street, corner, six-line, dozen, column,
red/black, odd/even and high/low, at standard payouts. The betting window is 25
seconds from the first bet. The minimum and maximum apply to a player's total.

### Baccarat (app, 8 seats)
Punto banco with standard third-card rules, a fresh 8-deck shoe each round, and
bead plate and big road scoreboards. Player pays 1:1, Banker 0.95:1 rounded
down, Tie 8:1. Betting window: 20 seconds from the first bet.

## 5. Playing together

```
 CURL CASINO    blackjack #2 · 3/5 seats    chips 1,240
 ──────────────────────────────────────────────────────
              DEALER   K♠ ▒▒

   mike         > cam <  0:12       zed
   9♦ 7♣ (16)   A♥ 6♠ (soft 17)     10♣ 10♦ (20)
   bet 50       bet 100             bet 25

 zed:  dealer's got a 6 under there, trust me
 ──────────────────────────────────────────────────────
 [h]it  [s]tand  [d]ouble  [t]alk  [l]eave
```

- Everyone at a table sees the same thing at the same time.
- A second table opens when all tables of a game are full, and closes when
  empty. One table per game is always open.
- Chat is per table, 200 characters, with a rate limit. Players can mute
  anyone. The operator can mute, kick or ban from the server's command line.
- Wins of 50× or more, from curl or the app, appear in the lobby and at tables.
- **Disconnects:** the hand stands and the seat is held for 60 seconds.
  Reconnecting within that time restores it. Bets always settle.

## 6. Players and chips

- Pick a name of 3–16 letters, digits, `-` or `_`. No email or password.
- The server issues a random token, stored by the app in
  `~/.config/curl-casino/token` (readable only by the user). The server keeps
  only its hash. Losing the token means losing the account **(call)**.
- New players get 1,000 chips. Below 10 chips, they can refill to 1,000 once an
  hour **(call)**.
- Chips cannot be bought, sold, transferred or cashed out.
- One player can be connected in several places. Balance changes are applied
  one at a time, so the same chips cannot be bet twice.

## 7. Playing over curl

`/play`, `/slots`, `/coinflip`, `/dice` and `/baccarat` return a short POSIX `sh` script that needs only `curl` and standard
tools.

1. Uses the app's token if there is one, so chips are shared. Otherwise it
   starts a guest account with 1,000 chips and a name like `guest-4821`, limited
   per IP address. Guests can choose a real name in the app if they keep the token.
2. Reads single keys from `/dev/tty`: one key per bet (space spins, `h`/`t` for
   heads or tails), space repeats it, `+`/`-` changes the bet, `m` opens the
   menu, `q` quits.
3. Each bet is one `curl -N` request. The server decides the result, then
   streams the animation as plain text, ending on the balance.
4. On quit, a guest is asked whether to save the token. Default is no, which
   leaves nothing on the machine.

Safeguards:
- The whole script is one function called on the last line, so a cut-off
  download runs nothing.
- Terminal settings are restored on quit, Ctrl-C or error.
- The token is passed to curl on standard input, never in the URL or arguments.
- Every spin has an ID. Retrying after a dropped connection replays the same
  result and never charges twice.
- Works at 40 columns. `NO_COLOR` turns colour off; without UTF-8 it
  uses plain ASCII symbols.

## 8. Fairness

- **Tables:** before betting opens, the server publishes `SHA256(server_seed)`.
  Each bet carries a random value from the player's app. The round is derived
  with the engine's `outcome(server_seed, client_seed, nonce)`, where
  `client_seed` is the SHA-256 of the player values in seat order and `nonce` is
  the table's round count. The seed is revealed when the round ends.
- **Slots and quick games:** the same, per player, with `nonce` as that player's
  count of these bets. The first commitment arrives when play starts,
  and each result includes the one for the next spin. The curl script sends a random value read from `/dev/urandom`.
- Cards and stops are drawn without modulo bias, by rejection sampling.
- `curl-casino verify <round-id>` recomputes any finished round. `curl
  <domain>/round/<id>` shows its public data.

**Limit:** a dishonest operator could still void a round or play a seat
themselves. That is acceptable for play chips. The August hash chain and on-chain
penalty are still required before real money.

## 9. Architecture

One Rust workspace. The app and the script only ask; the server decides
everything.

```
engine/    game rules and payouts; no I/O or randomness of its own. Built:
           slots, baccarat, drawing. Still to add: blackjack, roulette
protocol/  messages shared by server and app, with a version number
server/    HTTP, WebSocket, tables, accounts, SQLite
client/    ratatui app, installed as `curl-casino`
```

- **Server:** one process using `axum` and `tokio`. Each table is its own task
  that owns its state and handles one message at a time.
- **App connection:** WebSocket. On reconnect, the server sends the full table
  state rather than missed messages.
- **Storage:** SQLite. Every chip movement is a ledger row, written in the same
  transaction as the balance.
- **Restart mid-round:** unfinished rounds are refunded and marked void.
- **Hidden information:** the dealer's face-down card is never sent early.
- **Old app versions** get a clear "please update" message.
- **Hosting:** the planned VPS, behind Caddy for HTTPS. Runs on a Mac for
  development.
- **Installer:** Mac and Linux, Intel and ARM. Downloads from GitHub Releases,
  checks the SHA-256, installs to `~/.local/bin`, never uses `sudo`.

**Terminal safety:** names and chat are stripped of control and escape
characters on the server *and* in the app.

## 10. Testing

- **Slots:** exact return over all combinations must be 95.99% (already tested).
- **Blackjack:** 10M simulated rounds of basic strategy must land between 99.0%
  and 100%. **Roulette and baccarat:** checked against known house edges.
- **Rules:** fixed hands for splits, soft totals, dealer blackjack, third cards.
- **Chips:** random sequences of bets, disconnects, retries and restarts must
  keep every balance equal to its ledger.
- **Tables:** simulated players joining, timing out and reconnecting.
- **Curl slots:** run under `dash`, `bash` and `zsh`, on Mac and Linux.
- **Hostile text:** escape codes in names and chat never reach a terminal.
- **Load:** 200 connected players on a 2 GB machine.

## 11. Build order

Each stage is playable.

1. **Slots and quick games by curl:** server, accounts, `/play`, lobby snapshot.
   Crash over curl follows as 1b.
2. **App and blackjack:** installer, lobby, shared table, chat, reconnect, and
   slots in the app.
3. **Roulette and baccarat.**
4. **Later, each designed separately:** 5-reel slot and Bitcoin drawing (rules
   already in `engine`), then Solana.
   Real money stays blocked until August's licensing, geoblocking, audit and
   wallet requirements are met.

## 12. Left to the builder

Screen layouts beyond the sketch, animation timing, exact rate limits, message
formats and database schema.

**Open, not blocking:** the domain, and whether the GitHub repo is public. The
installer needs public downloads by stage 2.
