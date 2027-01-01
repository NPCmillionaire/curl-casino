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

## Buffalo

Draw five numbers in `0..32`: the stops for reels 1 to 5. Each reel shows the
symbol at its stop, the one before it and the one after it, wrapping round. The
strips, stop 0 first, are:

    1  Q.JAK.AW.JKB.Q.JE.QW.EAKW.JB.E.B
    2  Q.WE.W.AQ.KB*AJE.J.QAJQB.K.JW.K.
    3  WAE.J.EA.BW*QJ.ABQ.W.KJ.K.QK.JQ.
    4  .JBEKA.Q.K.BWQ.AWK*.JW.Q.JE.QJ.A
    5  WQE.BEAK.EAQB.W.KJB.Q.JW.J.A.KJ.

`B` is buffalo, `E` eagle, `W` wolf, `*` wild and `.` dust, which never pays.
For each other symbol, count how many times it or a wild shows on reel 1, then
reel 2, and so on until a reel has none. Multiply those counts together and by
the row below for the number of reels. The result is the sum for all symbols.

| Symbol | 2 reels | 3 | 4 | 5 |
|---|---|---|---|---|
| `B` | 100 | 200 | 1000 | 10000 |
| `E` | 0 | 150 | 500 | 3000 |
| `W` | 0 | 150 | 400 | 2000 |
| `A`, `K` | 0 | 100 | 200 | 600 |
| `Q`, `J` | 0 | 100 | 150 | 400 |

It returns 95.83% on average and pays at most 43000.

## Fortune

Draw four numbers in `0..32`: the stops for reels 1, 2 and 3, then the
multiplier. Each reel shows three symbols, as in Buffalo. The strips are:

    1  JFTLGFJTGJTFDGLTFJLFDJGFTLGTJFDT
    2  TJFGTFJTFGJFTLJDTLDGJTFDTLJFGLFG
    3  JTFLGFJTFDTJGTLFDLGTFJLTFJGTJGFD

The multipliers, stop 0 first, are:

    1 2 1 1 3 1 2 1 1 5 1 2 1 1 2 1 1 3 1 1 2 1 1 8 1 1 2 1 3 1 2 1

There are five lines: the three rows and the two diagonals. A line with three of
a kind pays 4000 for `D` dragon, 1200 for `L` luck, 500 for `G` gold, 200 for `J`
jade, and 100 for `F` fish or `T` tea. Add up the lines, then multiply.

It returns 95.89% on average and pays at most 41600.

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
