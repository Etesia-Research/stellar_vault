# Tranche 3, Deliverable 8: the position sizing pipeline

The sizing pipeline (model `d8-size-v1`) turns the signal of the trend-following engine into target weights for the tradable universe: XLM long or short, AQUA long only, USTRY as the residual reserve, and USDC. It bounds each target by the vault's short cap and on-chain debt limit, by a volatility brake, by a band that holds a position when a change would cost more than it gains, and by depth and participation caps measured on the venue's recorded data. The pipeline publishes and signs nothing; the keeper publishes the targets.

## The replay

| Item | Value |
| --- | --- |
| Dataset | The venue's recorded mainnet data, snapshot SHA-256 `f7df0b0fc508b85e7b7881b5d6e047f7cdd70a25bb6d5875ce712ed997cc86f2`, ledgers 65,910,977 to 65,942,169 (an earlier snapshot of the [capture record](t3-d8-capture-record.md)) |
| Runs | 12: vault equities of 10,000, 100,000 and 1,000,000 USDC, each with the recorded borrow rate and with a 10% stress rate, two passes each |
| Pass A | Decisions at every hour of the snapshot: 44 a run, 44 targets |
| Pass B | Decisions over the engine's reference history: 2,452 a run, 2,442 targets (the 10 without a target are signals the engine itself refuses, its USDC reference beyond its 1% threshold) |
| Bounds used | Short cap 500 bps of equity, `max_debt_bps` 550, the participation caps of the limits-v2 proposal (provisional values) |

## Result

- **No target outside its bounds**, in any run: the rule's three statements hold on every decision, and no bound had to move a target after it was formed.
- **Every target passes the contract mirror**: the engine's own `validate` and `target_hash`, which check a target the way the vault does before it accepts it.
- **The volatility outputs change the sizes:** the brake is below 1 on 11 of 44 decisions in pass A (XLM down to 0.750, AQUA to 0.623) and on 1,847 (XLM) and 1,161 (AQUA) decisions in pass B.
- **A property test** asserts the same over 3,000 seeded cases of signals, volatilities, cost tables, reserves, equities and held positions.

Pass B with the recorded rate: how many decisions each bound held, and the range of the target weights (bps of equity):

| Equity (USDC) | Short cap bound | Held by the band, XLM / AQUA | Held back by participation, XLM / AQUA | XLM weight | AQUA weight |
| --- | --- | --- | --- | --- | --- |
| 10,000 | 1,290 | 1,846 / 1,055 | 0 / 0 | −222 to 3,796 | 0 to 1,507 |
| 100,000 | 1,290 | 2,067 / 1,045 | 0 / 84 | −216 to 3,389 | 0 to 1,320 |
| 1,000,000 | 1,290 | 2,128 / 943 | 176 / 216 | −98 to 3,186 | 0 to 637 |

At the stress rate the short cap binds 1,282 times and the other figures differ by at most 2.

## In force on mainnet

The mainnet keeper sizes with the limits-v2 level file (signal-driven short cap 500 bps of equity) from ledger 65,948,693. The vault's on-chain limits are now higher than the replay's (debt 1,750 bps of equity, turnover 10,000 bps, loss 200 bps), so the replay's bounds are the tighter ones. The participation caps are provisional: they rest on one complete day of venue data.
