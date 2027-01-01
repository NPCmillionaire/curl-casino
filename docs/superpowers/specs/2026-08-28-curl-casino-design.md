# curl casino — Design

**Date:** 2026-08-28
**Status:** Approved for planning
**Update 2026-12-30:** the build order and client/server architecture are replaced
by the approved [multiplayer design](2026-12-30-curl-casino-multiplayer-design.md).
**Target:** Beta on Solana devnet
**Build order (2026-12-28):** `engine` (done), `tui` with local play chips, `program`, `service`, then connect `tui` to `service`. See `2026-12-28-playable-client-design.md`.

## 1. Overview

A casino played entirely from the terminal. Players install a Rust TUI via a
one-line `curl … | sh`, escrow native USDC on Solana into a bounded session, and
play three games: a Bitcoin-block-anchored number drawing, two slot machines,
and baccarat.

Settlement is non-custodial. The operator never holds player funds; a Solana
program holds escrow and vault balances and enforces payout rules. Every outcome
is verifiable after the fact from public data.

### Beta scope

- Bitcoin-block drawing (pick 00–99, pari-mutuel, rollover)
- Slot machine 1: 3-reel classic, low volatility
- Slot machine 2: 5-reel cascading, high volatility
- Baccarat (punto banco)
- Rust TUI client with local-keypair wallet
- Devnet only

### Explicitly out of beta scope

Telegram/Discord bots, QR wallet pairing, trustless BTC header relay,
mainnet launch, state channels. Each is a tracked follow-up with a named
trigger in §9.

## 2. Regulatory constraint

Stated once, as an engineering constraint rather than a recommendation.

Non-custodial settlement removes money-transmitter and custody exposure: the
operator never holds player funds. It does **not** remove gambling-licensing
exposure. Gambling regulation generally attaches to where the *player* is
located, and enforcement typically targets whoever operates the front end and
the matching logic — which is this project. Geoblocking and terms of service
are the standard mitigations and are meaningful, but they are not a legal
shield.

Design consequence: mainnet launch is gated behind a licensing decision and a
geoblocking implementation, tracked separately from technical readiness. Devnet
beta carries no such exposure because no value is at risk, which is why the
beta targets devnet.

## 3. Locked decisions

| Area | Decision |
|---|---|
| Chain | Solana, native (Circle-issued) USDC |
| Custody | Non-custodial; program-held escrow and vault |
| Randomness — slots, baccarat | Pre-committed hash chain, commit-reveal, reveal-timeout slash |
| Randomness — drawing | `H(btc_hash ‖ vrf_output ‖ merkle_root(ticket_seeds))` |
| BTC hash source | Trusted oracle signer for beta; permissionless PoW relay before mainnet |
| Drawing format | Pick 00–99 from last two decimal digits of block hash |
| Drawing economics | Pari-mutuel, 5% rake, rollover on no winner, zero vault risk |
| Client | Installed Rust TUI (`ratatui`), `curl … \| sh` installer |
| Wallet | Solana CLI keypair for beta; QR pairing before mainnet |
| Session | Ephemeral in-memory ed25519 key, on-chain Session PDA with cap and expiry |
| Language | Rust throughout |
| Slot RTP target | 96%, verified by simulation |

## 4. Architecture

Single Rust workspace, four crates. One hard rule: **`engine` performs no I/O.**

```
curl-casino/
├── engine/    pure game logic; deterministic given (seed_i, client_seed, nonce)
├── program/   Anchor: vault, seed commitments, ticket pool, settlement
├── service/   reveal daemon + session API (REST + WS)
└── tui/       ratatui client
```

### engine

A function from seeds to outcomes. No network, no chain, no clock, no RNG
source of its own. This constraint exists for two reasons:

1. It permits ~10M-spin RTP simulations in tests. Verifying that a paytable's
   realized RTP matches its designed RTP is not optional — a paytable that is
   accidentally 104% bankrupts the vault silently.
2. Its types are shared verbatim with `program`, eliminating serialization
   drift between what the client computes and what the chain verifies.

### program

Anchor program owning: the vault PDA (backs slots and baccarat), Session PDAs,
the seed-chain commitment, the drawing ticket pool, and settlement logic
including the reveal-timeout slash.

### service

Holds the unrevealed seed chain and serves the session API. Deliberately
untrusted: it can stall, but stalling triggers the slash and pays the player.

The TUI talks **only** to this API. That boundary is what makes the future
Telegram and Discord bots nearly free — they become additional API consumers
rather than a retrofit.

### tui

`ratatui` client. Animated reels, card flips, drawing countdown, road
scoreboards.

## 5. Fairness protocol

### 5.1 Slots and baccarat — pre-committed hash chain

House generates the chain backwards from a random `seed_N`:

```
seed_{i-1} = SHA256(seed_i)
```

Only the tip `seed_0` is published on-chain, before any bet. Seeds are revealed
forward. A revealed `seed_i` is verified by `SHA256(seed_i) == seed_{i-1}`.

The full sequence is fixed before the first bet, so the house cannot choose
what to reveal — a substituted seed fails the hash check and a skipped seed
appears as a gap. This reduces house cheating from "select a favorable outcome"
to "refuse to play", which is far easier to punish than to detect.

Per wager:

```
outcome = HMAC-SHA256(key = seed_i, msg = client_seed ‖ nonce)
```

**Ordering** is enforced by transaction order. The player's bet transaction
carries `client_seed` and lands first; the house reveals `seed_i` to settle
after. Neither party can choose their input with knowledge of the other's.

### 5.2 The abort problem

The house's only remaining move is to stall on a losing bet. The bet
transaction starts a timer; if `seed_i` is not revealed within N slots, the
player unilaterally claims the maximum possible payout for that wager from the
vault.

Stalling is therefore strictly worse for the house than settling honestly. This
is the only guarantee that materially matters.

N is tuned so honest reveal latency never approaches it. Starting value: 150
slots (~60s).

### 5.2.1 Vault reserve and max bet

The slash pays the player the wager's maximum possible payout, so the vault
must **lock that amount at bet time**. A bet whose maximum payout exceeds the
unlocked vault balance is rejected by the program.

This is required for solvency regardless of the slash — accepting a wager you
cannot pay is the bug — but the slash makes it load-bearing: without the
reserve, a pending high-multiplier cascade could entitle a player to more than
the vault holds.

Consequence: **max bet is a function of vault size**, not a fixed constant.
For each machine, `max_bet = unlocked_vault_balance / max_payout_multiplier`.
Machine 2's ×10 ladder therefore caps its max bet far lower than machine 1's,
which is correct and should be surfaced in the TUI rather than hidden.

### 5.3 Latency budget

Two transactions per spin (bet, then reveal-settle) is roughly 1–2s on Solana.
A slot reel animation is already 1.5–2s.

The reels start on bet-transaction submission, settlement lands during spin-up,
and the reels stop on the real result. **The animation is the latency budget**
and the player perceives no wait. This is why per-spin on-chain settlement is
viable here and why no state channel is needed for the beta.

### 5.4 The drawing

```
winning_number = last two decimal digits of
                 H(btc_hash ‖ vrf_output ‖ merkle_root(ticket_seeds))
```

"Last two decimal digits" means: scan the hash from the end, taking the last
two characters in `0-9` and skipping `a-f`. This is uniform over 00–99 — each
hex nibble is uniform over 16 values, so conditioning on "is a decimal digit"
yields a uniform draw over the 10 digits, independently per position.

Taking trailing characters is correct here. Bitcoin's difficulty target
constrains only the *leading* bits of a block hash; trailing characters are
unbiased.

**Miner-withholding defence.** A miner who finds a block can discard and remine
it if the hash is unfavourable, at a cost of the block subsidy (currently
3.125 BTC plus fees). Ticket sales close *before* the target block height, so
the ticket-seed Merkle root is frozen and the VRF fulfills independently. The
miner controls one of three inputs and cannot compute what withholding would
buy them. This removes the economic ceiling that would otherwise cap the
jackpot.

## 6. Games

### 6.1 The drawing

- Player picks a number 00–99. Multiple tickets and multiple numbers allowed.
- Sales close at a published cutoff before the target BTC block height.
- All ticket revenue enters the pot. House takes a **5% rake**; the rake is the
  entire house edge.
- Winners split the post-rake pot pari-mutuel. No winner rolls the pot to the
  next draw.
- **The vault is never at risk.** The program only ever distributes funds
  already in the pot. This materially shrinks both the bankroll requirement and
  the audit surface.

### 6.2 Slot machine 1 — 3-reel classic

Single payline, three reels, low volatility. Fast (~1s per spin), chunky
symbols suited to an 80-column terminal.

Starting reel strip, 32 stops, identical across all three reels:

| Symbol | Stops |
|---|---|
| `7` | 1 |
| `$` | 2 |
| `◆` | 3 |
| `★` | 4 |
| `●` cherry | 6 |
| `▲` bell | 6 |
| `■` blank | 10 |

Paytable (total return per 1 unit bet; only the highest matching row pays):

| Combination | Pays |
|---|---|
| `7 7 7` | 300 |
| `$ $ $` | 150 |
| `◆ ◆ ◆` | 75 |
| `★ ★ ★` | 25 |
| `● ● ●` | 25 |
| `▲ ▲ ▲` | 20 |
| `■ ■ ■` | 6 |
| `● ●` (reels 1–2) | 4 |
| `▲ ▲` (reels 1–2) | 2 |
| `●` (reel 1) | 1 |

Exact RTP is 95.99% with a hit frequency of 25.6% (about 1 spin in 4), counted
over all 32,768 stop combinations in `engine/src/slot1.rs`.

*Updated 2026-12-28: this replaces the August starting table, which was stated
as ≈96.4% but actually returned 99.24%.*

### 6.3 Slot machine 2 — 5-reel cascading

5×4 grid, high volatility.

- Winning symbols dissolve; symbols above fall to refill; new symbols enter
  from the top.
- A **multiplier ladder** advances on each successive cascade within one spin:
  ×1 → ×2 → ×3 → ×5 → ×10.
- 3+ scatters trigger free spins. The multiplier ladder does **not** reset
  between free spins, which is where the machine's large outcomes originate.

Reel strips and paytable are deliberately not specified here. A cascading
machine's RTP cannot be derived by hand — the multiplier ladder makes outcomes
path-dependent. It must be established by Monte Carlo simulation in `engine`
tests, and the reel strips are an output of that tuning process rather than an
input to it.

Contrast with machine 1 is the design goal: choosing between the two should be
a real decision about what kind of session the player wants, not a choice of
ASCII art.

### 6.4 Baccarat

Punto banco, standard rules including third-card drawing rules.

| Bet | Pays | House edge |
|---|---|---|
| Player | 1:1 | 1.24% |
| Banker | 0.95:1 (5% commission) | 1.06% |
| Tie | 8:1 | 14.4% |

Each hand deals from its own fresh 8-deck shoe, Fisher–Yates shuffled from
`HMAC-SHA256(seed_i, client_seed ‖ nonce)`, so every hand is independently
verifiable.

This makes card counting meaningless. That is an accepted tradeoff — counting
has no real edge in baccarat regardless. The **bead plate and big road**
scoreboards are still rendered: they are the ritual of the game, and their
absence would make it not feel like baccarat.

## 7. Session and key model

Safety property: **compromising the session key costs at most the session
escrow, never the wallet.**

1. TUI generates an ephemeral ed25519 keypair in memory. Never written to
   disk; discarded on exit.
2. The player's real wallet signs one transaction opening a **Session PDA**:
   `{ owner, session_pubkey, escrow, spend_cap, expiry }`, moving a
   player-chosen USDC amount into escrow.
3. Every bet is signed by the session key. The program verifies the session is
   unexpired, under `spend_cap`, and drawing only on its own escrow.
4. On cash-out or expiry the remainder returns to `owner`. Only `owner` can
   withdraw.

No signature prompt appears between spins, which is what makes rapid slot play
possible at all.

This is also the model the future Telegram and Discord bots require, since a
bot cannot legitimately hold a user's wallet key. A bot receives a session,
never a wallet.

### Wallet connection

Beta reads a standard Solana CLI keypair (`~/.config/solana/id.json`, or
`--keypair`). Every Solana developer already has one and it needs no new
infrastructure on devnet.

QR pairing — terminal-rendered QR via unicode half-blocks, scanned by Phantom
or Solflare mobile, main key never touching the game machine — is the intended
end state and is required before mainnet, when an on-disk hot key starts to
matter.

## 8. Testing and verification

- **`engine`** — deterministic replay from fixed seed vectors. ~10M-spin
  simulations asserting realized RTP is within tolerance of 96.0% for both
  machines, plus hit-frequency and volatility assertions.
- **Golden vectors** — published `(seed_i, client_seed, nonce) → outcome`
  fixtures so third parties can verify the implementation independently.
- **`program`** — Anchor tests on a local validator, weighted toward
  adversarial cases:
  - house stalls past timeout → player successfully claims the slash
  - expired session rejected
  - over-`spend_cap` bet rejected
  - replayed or skipped seed rejected
  - non-`owner` withdrawal rejected
  - pari-mutuel split correctness, including rollover and single-winner cases
- **`service`** — integration tests against a local validator.
- **`tui`** — snapshot tests of rendered frames.
- **`curl-casino verify`** — a subcommand re-deriving any historical outcome
  from public data. This is not a test; it is the product. A provably-fair
  casino whose verification requires the player to write their own script is
  not meaningfully verifiable.

## 9. Follow-up work and triggers

| Item | Trigger |
|---|---|
| Permissionless BTC PoW header relay | Before mainnet |
| QR wallet pairing | Before mainnet |
| Vault program security audit | Before mainnet |
| Licensing decision + geoblocking | Before mainnet |
| Telegram / Discord bots | After beta is stable |
| State channels | Only if fee volume justifies |

## 10. Open questions

None blocking. Reel strips for machine 2 and final tuning for machine 1 are
outputs of the implementation's simulation work, not decisions needed in
advance.
