# Curl Casino

A casino you play from a terminal. Slots, coinflip, dice, baccarat and crash
need nothing but `curl`. Play chips only: they cannot be bought, sold or cashed out.

## Play it locally

You need Rust. Start the server:

    cargo run --release -p server

Then, in another terminal:

    curl -fsSL http://127.0.0.1:7777/play | sh

Each game also has its own address: `/slots`, `/coinflip`, `/dice`,
`/baccarat` and `/crash`. `curl http://127.0.0.1:7777` shows who is playing.

You start with 1,000 chips. Bets are 10 to 500. Below 10 chips, press `r` to go
back to 1,000, once an hour. When you quit, you can save your login to
`~/.config/curl-casino/token` and keep your chips.

## Crash

Everyone shares one round. The first bet starts a 10-second countdown, then the
multiplier climbs until it crashes. Press space before that to take your bet
times the multiplier. Press `a` before betting to cash out automatically at 1.5x
to 10x. Leaving does not cancel a bet, so set that first if you plan to go.

If the server restarts during a round, bets still in it are refunded.

## Settings

| Variable | Default | Meaning |
|---|---|---|
| `CASINO_ADDR` | `127.0.0.1:7777` | Where the server listens |
| `CASINO_DB` | `casino.db` | The SQLite file |
| `CASINO_URL` | `http://127.0.0.1:7777` | The address players use |
| `CASINO_CRASH_BETTING_SECS` | `10` | Countdown after the first crash bet |
| `CASINO_CRASH_PAUSE_SECS` | `5` | Pause after each crash |
| `CASINO_TRUST_PROXY` | `0` | `1` takes player addresses from `X-Forwarded-For`. Use it only behind a proxy |

Behind Caddy, `flush_interval -1` keeps the animation smooth:

```
casino.example.com {
    reverse_proxy 127.0.0.1:7777 {
        flush_interval -1
    }
}
```

## Check a result

Every result ends with a round number and `next`, the start of the SHA-256 of
the seed for your next bet. After that bet, `curl <address>/round/<number>`
shows the seed. Hash it to check it was not changed, then follow
[engine/README.md](engine/README.md) to recompute the result. Crash rounds are at
`/crash/round/<number>`.

## Tests

    cargo test --workspace
    cargo build -p server && python3 server/tests/play_tty.py sh

The second plays the script in a real terminal. Repeat it with `dash`, `bash`
and `zsh`.
