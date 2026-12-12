# Tranche 3, Deliverable 8: the venue's market data record

A hosted collector records Stellar mainnet data for the vault's venue: the Blend v2 pool the vault borrows XLM from and the swap routes of its assets through Soroswap Aggregator v3. This file describes the record as archived for the Tranche 3 submission.

## What is recorded

| Kind | What it holds | Series | Rows |
| --- | --- | --- | --- |
| `pool` | Reserves of the swap pools on the vault's routes | 7 | 21,938 |
| `reserve` | The Blend pool's XLM and USDC reserves: borrow rate, utilisation, free liquidity (funding) | 2 | 6,268 |
| `quote` | The aggregator's quotes at a ladder of sizes on every route (order book depth) | 84 | 52,640 |
| `swap` | Swap events of the venues on those routes (trades) | 6 | 7,108 |
| `mark` | The Reflector mark the vault prices with | 3 | 9,402 |
| `price` | A venue price series per asset (index) | 3 | 9,402 |

Every row is stored in one schema (series, ledger, close time, source, data). The state and swap collectors read on every cycle; the quote ladder runs every 300 seconds.

## The archived snapshot

| Item | Value |
| --- | --- |
| Ledgers | 65,910,977 (the record's first) to 65,948,528 |
| Rows | 106,758 in 105 series |
| SHA-256 | `d1dad104fbe71874efa8bbb83f5f708f707e0b9a84ba29acf1493228c7977945` |
| Size | 233,578,496 bytes (SQLite, taken read-only with `VACUUM INTO` while the collector ran; `integrity_check` ok) |

The snapshot covers every transaction of the mainnet vault from its creation at ledger 65,944,274 to ledger 65,948,528.

## Gap detection and the gap log

A gap check runs on every cycle and writes each gap to the record's `gaps` table; gaps are backfilled from the public ledger archive and from contract events.

- **Gaps detected: 22**, all inside ledgers 65,911,938 to 65,912,059, a stop of the collector made on purpose to test detection and backfill. **All 22 are backfilled**: 193 rows (144 from the ledger archive, 13 from contract events, 36 derived). None is open.
- **Independent check of the record:** the state and swap collectors ran 3,122 cycles each with no error; their only step over 60 ledgers is that stop. No state series has a step over 25 ledgers once backfilled. The quote ladder ran 624 cycles with no error.
- **Explained, not backfilled:** the quote ladder's two cycles inside the same stop. A quote is the aggregator's answer at the moment it is asked; no ledger archive holds it.
