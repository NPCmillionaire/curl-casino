# Curl Casino

A casino you play from a terminal, live at [curl.casino](https://curl.casino). Slots, coinflip, dice, baccarat and crash
need nothing but `curl`. Play chips only: they cannot be bought, sold or cashed out.

## Play it locally

You need Rust. Start the server:

    cargo run --release -p server

Then, in another terminal:

    curl -fsSL http://127.0.0.1:7777/play | sh

Each game also has its own address: `/slots`, `/buffalo`, `/fortune`,
`/coinflip`, `/dice`, `/baccarat` and `/crash`. `curl http://127.0.0.1:7777` shows who is playing.

You start with 1,000 chips. Bets are 10 to 500. Below 10 chips, press `r` to go
back to 1,000, once an hour. When you quit, you can save your login to
`~/.config/curl-casino/token` and keep your chips.

## Edit it in Docker

    docker compose up -d

Open http://localhost:7777. Saving a file rebuilds the server; refresh to see it.
Errors are in `docker compose logs`. The help pages are text files in
`server/src/pages`. `docker compose down` stops it and keeps its chips.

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

## Deploy

curl.casino runs as one container behind a shared Caddy. On the server,
`/srv/sites/curl-casino` holds `compose.yaml` (from `deploy/`), the source in
`app/` and the database in `data/`, which belongs to user 10001. Caddy joins the
`site_curl-casino` network and has the blocks in `deploy/Caddyfile`.

To update it, from a clean checkout:

    git archive HEAD Cargo.toml Cargo.lock engine server Dockerfile .dockerignore |
        ssh vps 'sudo tar -x --no-same-owner -C /srv/sites/curl-casino/app'
    ssh vps 'cd /srv/sites/curl-casino && sudo docker compose build && sudo docker compose up -d'

Players are interrupted for a second or two, and open crash bets are refunded.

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
