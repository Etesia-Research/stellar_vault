# Tranche 3, Deliverable 8: the models against the recorded venue data

The volatility, volume and liquidity, depth and borrow models are run on the archived record of the venue ([capture record](t3-d8-capture-record.md)): fitted on its first half and compared with its second half. Their impact estimates are also compared with the vault's own mainnet swaps.

| Item | Value |
| --- | --- |
| Dataset | Snapshot SHA-256 `d1dad104fbe71874efa8bbb83f5f708f707e0b9a84ba29acf1493228c7977945`, mainnet ledgers 65,910,977 to 65,948,528, 106,758 rows |
| Fitting range | Ledgers 65,910,977 to 65,929,752 (18,776 ledgers; 47,384 rows read, 157 of them backfilled) |
| Comparison range | Ledgers 65,929,753 to 65,948,528 (18,776 ledgers; 49,972 rows read, none backfilled) |
| Reproducible | Two runs, outputs byte-identical |

## Verdicts

An error is the estimate minus the observed value. Each line is one of three verdicts: **held over this range** (no failure seen, on the count given), **did not hold**, or **not tested**. The models set no pass mark; the criteria used here are:

- cost by size: held when the mean absolute error is at most 5% of the estimate at every ladder size;
- volatility: held when the 95% interval of the bias contains 1 and the 95% interval of `coverage_90` contains 0.90;
- a state carried forward (depth, capacity): held when the relative error stays within ±10% on every row;
- volume: held when the median ratio of observed to estimate lies between 0.5 and 2.

| Model | What was compared | Result | Verdict |
| --- | --- | --- | --- |
| `d8-depth-v1`, cost by size, one hop | Median half round trip of the fitting range against each round trip of the comparison range, 312 or 313 per size | Mean absolute error as a share of the estimate, largest over the sizes: XLM 4.4% (1.40 bps on 31.8 at 1,000 USDC), AQUA 0.6%, USTRY below 0.01%. Largest single error: XLM 7.2 bps on 21.2, AQUA 14.5 on 1,170. Up to 21.7% (AQUA) and 14.4% (XLM) of comparison round trips cost more than the largest of the fitting range | **Held over this range**, for XLM, AQUA and USTRY |
| `d8-depth-v1`, cost by size, two hops | Same, `maxHops` 2 | XLM 4.7%. AQUA 20.3% (7.1 bps on 35.1 at 100 USDC), 11.6% at 500; largest single error 42.6 bps on 319 at 10,000. USTRY 6.1% at 100 USDC (2.1 bps on 34.7), at most 1.0% at the other sizes | **Held for XLM; did not hold for AQUA; did not hold for USTRY at 100 USDC** (held at the other sizes) |
| `d8-depth-v1`, constant-product cost | The output from the pool row against each one-hop quote on one pool, in the comparison range itself: a check of the formula and the assumed fee, not a forecast | Aquarius AQUA/USDC 4,922 quotes: mean absolute 0.74 bps, largest 30.5. Aquarius XLM/USDC 3,633: 0.84, largest −33.7. Aquarius USTRY/USDC 6,836: 0.00005, largest 0.03 | **Held at the quoted sizes** (up to 25,000 USDC) for the three Aquarius USDC pools, with single quotes up to 34 bps off; **not tested** above 25,000 USDC or on the Soroswap pools and Aquarius XLM/AQUA (no one-hop quote on them) |
| `d8-depth-v1`, pool depth | Depth at the last fitting row (65,929,750) against each later row, 1,565 rows | Relative error from −6.1% (Aquarius XLM/AQUA) to +1.1%; medians −0.0% to −2.2% | **Held over this range** |
| `d8-borrow-v1`, capacity | Capacity at the last fitting row against each later row | USDC: median relative error −99.0% (observed about 100 times the estimate), from −99.9% to +694%, and 90 rows at zero capacity (utilisation at or above 90%), on 1,475 rows with a ratio. XLM: median −48.0%, from −55.1% to +0.01%, 1,565 rows | **Did not hold**, for both reserves: other accounts supplied and borrowed at a scale of the reserves themselves (above) |
| `d8-borrow-v1`, rate carried forward | The rate of the last fitting row, carried with no flow, against the recorded rate | USDC: mean error −72.7 bps, mean absolute 104.6, largest −383.1 (1,565 rows). XLM: mean −0.01 bps, largest −0.14 | **Did not hold for USDC; held over this range for XLM** |
| `d8-borrow-v1`, rate against the chain | Each comparison row's rate recomputed from its own entries | 1,565 of 1,565 rows reproduced, over USDC utilisation from 0.94% to 90.1% | **Not tested**: the recorded rate is computed by the capture with the function the model calls, so the agreement holds by construction. It does show the rate function evaluated across a wide range of utilisation, not against a rate read from the chain |
| `d8-vol-v1`, `ewma`, XLM 60, 300, 600 s | One-step forecast against 1,563, 312 and 155 returns | Bias 1.000 (95% interval 0.854 to 1.165), 1.006 (0.749 to 1.313), 1.026 (0.658 to 1.508). `coverage_90` 0.889 (0.873 to 0.904), 0.875 (0.834 to 0.907), 0.903 (0.846 to 0.940) | **Held over this range** at 60, 300 and 600 s |
| `d8-vol-v1`, `ewma`, AQUA 60 s | Same, 1,563 returns | Bias 1.000 (0.730 to 1.314); `coverage_90` 0.931 (0.917 to 0.942): the forecast interval holds more returns than 90%. 1,341 of 1,563 returns are zero; `qlike` −9.53 against −11.09 for the fitting range's constant | **Did not hold** |
| `d8-vol-v1`, `ewma`, AQUA 300 and 600 s | Same, 312 and 155 returns | Bias 1.002 (0.575 to 1.589), 1.011 (0.450 to 1.784); `coverage_90` 0.901 (0.862 to 0.929), 0.923 (0.870 to 0.955). Zero returns 195 of 312 and 72 of 155 | **Held over this range**, with wide intervals |
| `d8-vol-v1`, the fitting range's realised volatility as a constant (benchmark) | Same | Bias 3.31 to 8.78, every interval above 1 (XLM 60 s 2.81 to 3.87; AQUA 600 s 3.96 to 15.24): the comparison range's variance was 3 to 9 times the fitting range's | **Did not hold**, every asset and horizon |
| `d8-vol-v1`, 3,600 s and above | — | 25 comparison returns at 3,600 s (30 needed), 6 at 14,400 s, 1 at 86,400 s | **Not tested**: not supported |
| `d8-volume-v1`, XLM 900, 3,600, 14,400 s | Typical volume of the fitting windows against each comparison window: 103, 25, 6 windows | Median ratio observed / estimate: bought 2.76, 3.34, 3.13; sold 2.41, 2.86, 2.27 | **Did not hold** |
| `d8-volume-v1`, AQUA 3,600 and 14,400 s | 25 and 6 windows | Median ratio: bought 12.1 and 6.97; sold 12.9 and 6.83 | **Did not hold** |
| `d8-volume-v1`, USTRY bought, 3,600 and 14,400 s | 25 and 6 windows | Median ratio 0.99 (single windows 0 to 74) and 0.83 (0.09 to 21), on a typical volume of 1.68 and 6.76 USDC | **Held over this range** in the median, on volumes of a few USDC |
| `d8-volume-v1`, AQUA and USTRY 900 s; USTRY sold; every asset at 86,400 s | — | Typical volume zero (ratio undefined), or no complete fitting window at 86,400 s | **Not tested** |

**The comparison range was not quiet.** Over it the Blend pool's USDC reserve went from 122,933 to 13,048,157 USDC supplied and from 98,271 to 11,360,523 borrowed, utilisation ranging from 0.94% to 90.1%, and its XLM reserve from 143.0M to 319.2M XLM supplied. The borrow-capacity and USDC-rate lines that did not hold were carried forward from the fitting range across that move.

## What the record does not support

| Item | Needs | The snapshot has |
| --- | --- | --- |
| Volatility at 3,600 s; 14,400 s; 86,400 s | 30 comparison returns | 25; 6; 1 |
| Volume and participation at 86,400 s | 4 complete fitting windows | 0 |
| Cost above 25,000 USDC, on a route or one venue | Quotes above 25,000 USDC | None: the ladder ends there |
| Cost below 100 USDC | Quotes below 100 USDC | None: every mainnet swap below was smaller (section "Shortfall") |
| The borrow rate against the chain | A rate read from the chain (the pool has no getter) | None |
| The constant-product figure of the Soroswap pools and Aquarius XLM/AQUA | A one-hop quote on the pool alone | None |
| SushiSwap V3 depth beyond the active range | The tick map | Not captured |
| Any regime outside the one recorded | A longer record | 37,552 ledgers, 187,775 s; XLM between 0.1165 and 0.1260 USDC |

## The vault's mainnet swaps against the impact estimates

Every vault execution with a swap in ledgers 65,944,274 to 65,948,528: 12 swaps, one hop each, on two Aquarius pools (USTRY/USDC with a 30 bps pool fee, XLM/USDC with 10 bps). Shortfall = 10,000 × (1 − realised / estimate), in bps; positive when the vault received less than the estimate.

- **A, the route cost:** the model's median one-hop cost at 100 USDC (the smallest size of the quote ladder; every swap was smaller), applied to the pool's spot: 40.87 bps for USTRY, 21.18 bps for XLM. Its median covers the whole record, so it is not out of sample.
- **B, the constant-product output** of the model on the pool's last recorded state before the swap.

| Swap | Ledger | Pair | Size in | Realised out | Shortfall vs A (bps) | Shortfall vs B (bps) |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| 72bd7c9b | 65,945,173 | USDC → USTRY | 24.9745000 | 23.0101935 | −0.68 | 0.00002 |
| 8f5698fb | 65,945,239 | USDC → USTRY | 24.9646234 | 23.0000515 | −0.68 | 0.00001 |
| 1193abed | 65,945,480 | USDC → USTRY | 24.9548798 | 22.9899633 | −0.68 | 0.00002 |
| bef20fb5 | 65,945,954 | USDC → USTRY | 24.9452345 | 22.9800370 | −0.68 | 0.00001 |
| 3670cacd | 65,946,018 | USDC → USTRY | 24.9357082 | 22.9702215 | −0.68 | 0.00005 |
| 507345e5 | 65,946,084 | USDC → USTRY | 24.9261846 | 22.9604099 | −0.68 | 0.00002 |
| 886d82ec | 65,946,147 | USDC → USTRY | 24.9168637 | 22.9507862 | −0.68 | 0.00001 |
| 9f56ab24 | 65,946,210 | USDC → USTRY | 24.9076617 | 22.9412732 | −0.68 | 0.00003 |
| d4f85b83 | 65,946,337 | USDC → USTRY | 2.8779964 | 2.6507119 | −0.88 | −0.00004 |
| 4932ba42 | 65,947,154 | USDC → USTRY | 11.6877474 | 10.7645867 | −0.80 | 0.00000 |
| f516b43b | 65,947,337 | XLM → USDC (test short) | 22.9128828 XLM | 2.7909195 USDC | −11.96 | −10.81 |
| b9e8db1d | 65,947,654 | USDC → XLM (its close) | 2.7970672 | 22.6814865 XLM | −1.16 | −0.00013 |

Each swap received at least estimate A, and estimate B to within one base unit. For the test short's open, three other swaps hit the pool between its last recorded state and the swap, so B is not the state that swap met. The aggregator fee paid was 10 bps on every swap, the value the model assumes.

**Limits of this comparison.** Twelve swaps of 2.8 to 25 USDC on two pools: they show that the vault received what the pool's formula gives, less the aggregator fee. They say nothing about cost at the ladder's sizes (100 to 25,000 USDC) or above, about multi-venue routes, or about AQUA, which the vault did not trade.

## Limits of the validation

- One fitting range and one comparison range, adjacent, of 18,776 ledgers each; each figure rests on the count beside it.
- Impact, volume, capacity and depth are forecasts from the fitting range alone; the volatility forecast is one step ahead; the constant-product comparison and the rate reproduction forecast nothing.
- The volatility intervals come from a bootstrap that treats the pairs as independent, so the true uncertainty is larger.
- The criteria above are stated so that anyone can apply them again to the same figures; with other criteria a line near its threshold could read otherwise (XLM cost at 4.4% and 4.7% of the estimate, against 5%).
- The record spans 37,552 ledgers (about 52 hours) of one market regime, XLM between 0.1165 and 0.1260 USDC.
