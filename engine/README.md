# engine

Pure game logic for curl casino. Seeds go in, outcomes come out. The crate does
no I/O and has no randomness of its own, so anyone can recompute a result.

## From seeds to a result

1. **Check the seed.** The casino publishes `seed_0` before any bet and reveals
   later seeds in order. A revealed `seed_i` is genuine if
   `SHA256(seed_i) == seed_{i-1}`.
2. **Compute the outcome.**
   `outcome = HMAC-SHA256(key = seed_i, msg = client_seed || nonce)`.
   `client_seed` is 32 bytes; `nonce` is 8 bytes, little-endian.
3. **Generate numbers.** Block `k` is `SHA256(outcome || k)`, with `k` as 4
   bytes, little-endian, counting from 0. Read each block as eight
   little-endian 32-bit numbers, then move to the next block.
4. **Reduce to a range.** For a number in `0..n`, take the next 32-bit value
   `v`. If `v >= floor(2^32 / n) * n`, discard it and take another. The result
   is `v mod n`.

Payouts are total return in hundredths of the bet: `100` gives the stake back.

## Slot 1

Draw three numbers in `0..32`: the stops for reels 1, 2 and 3. Every reel uses
this strip, stop 0 first:

    7■▲●■★▲■●◆■▲$■●★■▲●■◆▲■★●$■▲●■◆★

The highest matching row pays, and only that row.

| Combination | Hundredths |
|---|---|
| `7 7 7` | 30000 |
| `$ $ $` | 15000 |
| `◆ ◆ ◆` | 7500 |
| `★ ★ ★` | 2500 |
| `● ● ●` | 2500 |
| `▲ ▲ ▲` | 2000 |
| `■ ■ ■` | 600 |
| `● ●` on reels 1 and 2 | 400 |
| `▲ ▲` on reels 1 and 2 | 200 |
| `●` on reel 1 | 100 |

## Coinflip

Draw one number in `0..2`: 0 is heads, 1 is tails. A correct pick pays 196.

## Dice

Draw two numbers in `0..6` and add 1 to each. A bet on a total under 7 or over
7 pays 230. A bet on exactly 7 pays 580.

## Crash

Take the next 32-bit value `r`. The crash point in hundredths is
`floor(97 * 2^32 / (2^32 - r))`, at least 100 and at most 10000. Cashing out at
or below the point pays the multiplier. A point of 100 crashes at once.

Everyone shares the round, so its `client_seed` is the SHA-256 of all players'
32-byte values joined in the order they bet, and `nonce` is the round number.

## Other games

- **Slot 2:** `src/slot2.rs`. Symbols are drawn reel by reel, top to bottom.
  Refills go reel by reel, each new symbol landing on top of the last.
- **Baccarat:** `src/baccarat.rs`. The shoe is positions `0..416`, shuffled by
  swapping position `i` with `i + (number in 0..416-i)` for `i` from 0 to 5.
  A card is its value mod 52; its rank is that mod 13, with 0 as the ace.
- **Drawing:** `src/drawing.rs`. It uses the Bitcoin block hash, a VRF output
  and the Merkle root of the ticket seeds instead of the steps above.

## Checking your own implementation

`tests/golden.txt` has 20 results each for slot 1, slot 2, baccarat, coinflip,
dice and crash, one per line: `game seed_hex client_seed_hex nonce result`.
