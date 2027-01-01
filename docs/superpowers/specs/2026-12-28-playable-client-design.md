# Playable client — Design

**Date:** 2026-12-28
**Status:** Replaced 2026-12-30 by the [multiplayer design](2026-12-30-curl-casino-multiplayer-design.md); screens and `verify` carry over
**Builds on:** `2026-08-28-curl-casino-design.md` (Rust, Solana devnet, installed TUI: all unchanged)

## Intent

Make curl casino something you can play now, so the feel of the games can be
judged and tuned before the money side is built.

**Goals**

- Play both slots and baccarat in the terminal with play chips, offline.
- Check any past bet with `curl-casino verify`.
- Let the Solana service replace the local house later without rewriting the
  game screens.

**Non-goals:** wallets, sessions, network access, multiplayer, the
`curl … | sh` installer, sound, autoplay.

**It has failed if** spins feel slow or flat, a result on screen ever differs
from what the engine paid, or the client implies that local play is protected
against cheating. It is not: the seeds are on the player's own machine.

## Approaches

| Approach | Trade-off |
|---|---|
| **Client first, local house (picked)** | Playable soonest and needs no Solana tools. The local house is partly throwaway. |
| Solana program first | Takes on the hardest part early. Nothing to play until the service and client also exist. |

Within the client, game screens talk to a `House` interface instead of calling
the engine for results directly. Direct calls would be less code, but every
screen would need changing when bets go over the network.

## What you see

Lobby:

```
 curl casino                                   PLAY CHIPS  1,000.00

   > 1  Three-reel slot     steady, wins about 1 spin in 4
     2  Cascade slot        swingy, up to 2,500x
     3  Baccarat            player, banker or tie
     4  Bitcoin drawing     demo, no chips

 up/down choose   enter play   h history   q quit
```

Three-reel slot:

```
 THREE-REEL SLOT                               PLAY CHIPS    995.00

              ┌─────┬─────┬─────┐
              │  ■  │  ★  │  ▲  │
            > │  ●  │  ●  │  $  │ <        WIN 20.00  (4x)
              │  ▲  │  ◆  │  ■  │
              └─────┴─────┴─────┘

 bet 5.00                                      bet #128
 space spin   left/right bet   p paytable   esc lobby
```

- **Three-reel slot:** reels stop left to right, about 1 second in total. The
  rows above and below are the real neighbouring stops on the strip.
- **Cascade slot:** a 5x4 grid. Winning cells flash, dissolve and refill, about
  a third of a second per step. The x1 x2 x3 x5 x10 ladder, the running win and
  free spins left stay visible.
- **Baccarat:** pick one of player, banker or tie, then deal. Cards appear in
  deal order. The bead plate and big road sit below and start empty each launch.
- **Bitcoin drawing:** pick 00–99 and see how a made-up block hash becomes a
  winning number. It is labelled a demo, uses no chips and is not in the history.
- **Any key during an animation** jumps to its result.

## Rules

- **Chips:** start at 1,000. Amounts are whole millionths of a chip, matching
  USDC, and use the engine's `money::payout`. Below the smallest bet, the player
  is offered a reset to 1,000.
- **Bets:** 1, 5, 25, 100 or 500 chips.
- **Max bet:** the local house has a fixed bankroll of 1,000,000 chips, and
  limits come from `money::max_bet`. The cascade slot therefore tops out at 400
  chips, and the screen says why 500 is unavailable.
- **Settled before shown:** a bet is paid and saved before its animation starts,
  so quitting mid-spin changes nothing.

## Parts

One new crate, `tui/`, producing the `curl-casino` binary with `ratatui`.

| Part | Job |
|---|---|
| `House` | Takes a wager and returns a settled record. Requests and replies are separate steps, so a slow network house fits later. |
| Local house | Holds the seed chain, settles with `engine`, saves to disk |
| Screens | Lobby, one per game, history. Drawing code only; never decides a result. |
| Verify | Recomputes saved bets using `engine` alone |

**Seeds.** The local house makes a chain of 10,000 seeds from the operating
system's randomness and shows its first hash before any bet. Each bet uses the
next seed. A used-up chain is replaced. The player's `client_seed` is random
per launch, and `nonce` counts bets within that launch.

**Saved data** lives in `~/.local/share/curl-casino/` (or `XDG_DATA_HOME`):
the current state, and a history with one JSON line per bet. Each line has
the bet number, game, bet type, amount, payout, balance after, chain's first
hash, seed position, revealed seed, `client_seed`, `nonce` and result.

- A crash must never reuse a seed or lose a settled bet.
- A second copy started at the same time exits with a clear message.
- Unreadable saved data is reported and left alone, never silently reset.

**`curl-casino verify <bet number>`** (or `--all`) checks that the revealed seed
hashes back to the chain's first hash, recomputes the result and payout, and
prints each step. It exits with an error on any mismatch.

**Terminal:** needs 80x24 and asks for more room below that. Honours
`NO_COLOR`; wins are shown in words as well as colour. The terminal is restored
on exit, including after a crash.

## Testing

- Local house: balances, limits, chain replacement, restart, interrupted save.
- Every animation's final frame matches the settled record, over many seeds.
- Snapshots of each screen at 80x24.
- `verify` accepts real history and rejects an edited seed, result or payout.
- A real run in a terminal: play each game, quit mid-spin, reopen, verify all.

## Left to the builder

Colours, exact animation timing, cascade-slot symbols, file layout inside
`tui/`, and the exact shape of the `House` interface.
