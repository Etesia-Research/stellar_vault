# D2 interface contract

**Tranche 3 note — 2026-12-09:** this document describes the Tranche 2 code (vault baseline `5d89acf`). Where it says that the code, the borrowing mode, the flagship's borrowing/collateral use or the pricing provider is immutable, it describes that code. In the Tranche 3 revision the vault, the pricing provider and the adapter are upgradable until a lock function is called (Etesia decisions A129, A140 and A149, 2026-12-09), and the flagship vault borrows XLM for a synthetic short (A115); the revision's interface is specified in its own documents (Tranche 3 tasks D7-02 and D7-27).

Implemented locally on 2026-09-18. The immutable source pins and validation scope
are recorded in [acceptance](acceptance.md). The generated contract specification
is embedded in each optimized WASM; Rust public types are in
[`types.rs`](../contracts/vault/src/types.rs).

## SEP-41 and SEP-56 draft 0.1.2

All amounts are signed `i128`, rejected when negative. USDC amounts have seven
decimals, shares twelve. Positive flow inputs are bounded by `MAX_AMOUNT`.
The SDK-only `Env` parameter is absent from the wire ABI.

| Methods | Authorization, result and rounding |
| --- | --- |
| `query_asset()` | USDC contract identity |
| `total_assets()`, `total_supply()` | Economic net assets; actually minted supply, respectively. The latter excludes unminted pending fees. |
| `convert_to_shares(assets)`, `convert_to_assets(shares)` | Simulate both pending fees; round down; no writes |
| `preview_deposit(assets)`, `preview_redeem(shares)` | Same fee-adjusted downward conversion |
| `preview_mint(shares)`, `preview_withdraw(assets)` | Same fee-adjusted conversion, rounded up |
| `deposit(assets, receiver, from, operator)` | Operator and asset provider authenticate; returns shares |
| `mint(shares, receiver, from, operator)` | Same auth; returns assets paid |
| `withdraw(assets, receiver, owner, operator)` | Operator authenticates; delegated operator consumes owner's share allowance; returns shares burned |
| `redeem(shares, receiver, owner, operator)` | Same auth; returns USDC paid |
| `max_deposit(receiver)`, `max_mint(receiver)` | Conservative implementation limits; zero for paused, invalid-price or locked-seed receiver states |
| `max_withdraw(owner)`, `max_redeem(owner)` | Executable idle-USDC limits, rounded down and capped by holder entitlement; zero while debt/collateral remains |
| `balance(id)`, `allowance(from, spender)`, `decimals()`, `name()`, `symbol()` | SEP-41 metadata/read methods; expired allowances read zero |
| `approve(from, spender, amount, expiration_ledger)` | Owner authenticates; expiration is inclusive |
| `transfer(from, to, amount)`, `burn(from, amount)` | Owner authenticates; seed cannot move or burn; direct burn settles fees first |
| `transfer_from(spender, from, to, amount)`, `burn_from(spender, from, amount)` | Spender authenticates and consumes unexpired allowance |

**Draft qualification:** `max_redeem` is liquidity-limited, rather than always
returning the entire balance as the draft describes. Economic claim and executable
liquidity are deliberately separate. Views requiring NAV can fail on missing
external claims/rewards or overdue fee catch-up; callers must handle contract
errors. A standard USDC exit never substitutes a basket or queue receipt.
Standard signatures and deposit/withdraw event fields match the pinned draft;
this is not an unqualified claim of every draft semantic.

Each flow also has a `_bounded` variant with the same first four arguments plus
`min_shares`, `max_assets`, `max_shares` or `min_assets`, respectively, followed by
`deadline` (UTC seconds). Prefer these for signed user transactions. Conversions
are estimates without liquidity guarantees. Standard methods use the same math.

`redeem_in_kind(shares, owner, receiver, minima, deadline)` authenticates the
owner, requires one minimum per canonically ordered asset, and verifies actual
zero supply/collateral/debt and no material unclaimed rewards. Management fees
settle first. With valid NAV, performance fees settle too; with unavailable NAV,
only the exiting fraction is waived, with no invented USDC valuation.

## Plans, roles and external boundaries

`publish_target(Target)` requires executor auth. Canonical SHA-256 input is the
Soroban XDR tuple `(Symbol("target_v1"), Target)`. `Target` binds network, vault,
epoch/expiry, model/dataset hashes, ordered identities/weights, residual-yield
fraction, equity, fee-adjusted supply and a raw spot/Blend-position holdings hash.
The reference hash excludes accrued interest so ledger-time accrual alone does
not invalidate sizing. Publication compares current balances; execution permits
at most 100 bps equity/supply drift. New holdings or larger drift require a fresh
publication. Golden vectors are shared with Python in
[`fixtures/d2-target-v1.json`](../fixtures/d2-target-v1.json).

`execute(Plan)` binds target hash/epoch, nonce, configuration version, deadline,
and up to eight typed actions. It requires executor auth and a strict reduction
in target distance. Supply includes only the approved settlement asset. Lending
cannot exceed the chosen fraction (at most 1,000 bps) of residual reserve.
Shrinking reserves block incompatible allocations until claims are withdrawn;
permissionless partial recovery remains available when a full correction cannot
fit one plan. Normal plans preserve already-established 2.5% liquid buffers;
initial buffer deficits can be built up in bounded steps. Reward-only assets cannot
be swap outputs; held rewards can still be sold or routed through as intermediate
assets without increasing their final balance. Recovery is independent of strategy
targets and can reduce an overweight position in bounded steps.

Recovery purchases of non-USDC debt assets are capped by actual outstanding debt
minus already-held spot tokens, using measured output. Across the whole unwind,
purchases must be covered by debt reduction, allowing at most one atomic unit per
asset for Blend repayment rounding and requiring positive debt reduction. If debt
or pool health remains outside its normal limit, the unwind must strictly reduce
economic debt and debt/equity, and preserve or improve pool risk-weighted health.
Fresh prices and all leg, loss and turnover limits still apply. Ordinary execution
must satisfy the full configured limits.

Only `Swap`, `Supply`, `Withdraw`, `Collateral`, `Release`, `Borrow`, `Repay`
are executable. Flagship borrowing/collateral use is immutable off. Total debt
is capped at 50% of equity at constructor maximum, implying at most 150% gross
assets; flagship risk/XLM exposure has a 40% per-asset ordinary-plan cap. Health
uses the pinned pool's risk factors and oracle, with at least 125% coverage.
Standard exits conservatively require **all** debt and collateral recovered;
proportional leveraged payout optimization is not activated.

`Config.router` holds the Soroswap Aggregator v3 (mainnet code SHA-256
`437653282e9c93b0b4d736d8fde01bf002adefb61bfb75917e609f5336ee3190`, pinned in
`fixtures/wasm/SHA256SUMS`), called as `swap_exact_in(user, token_in, amount_in,
token_out, min_out, routes, partner) -> i128` with `user` = the vault, `amount_in`
= `amount`, `min_out` = `minimum` and no partner. `Swap` is `{ token_in, token_out,
amount, minimum, routes }`; `Route { amount_in, hops }` and the five `Hop` variants
(`Soroswap`, `Aqua`, `Sushi`, `Phoenix`, `Comet`) mirror v3's types exactly, so any
v3 route decodes. v3 takes its `protocol_bps` fee in `token_in` from `amount`; the
route amounts carry the rest.

Before any price read, a swap needs 1–15 routes of 1–4 hops. Every hop must be
`Hop::Soroswap` (otherwise `Unauthorized`), name configured assets, repeat no token
within its route (otherwise `Invalid`) and name a pair in `route_contracts`
(otherwise `Unauthorized`). Route continuity and route sums are left to v3
(`BadRoute`). The Reflector floor then bounds `minimum`. The vault authorizes one
call only: `token_in.transfer(vault, router, amount)`. It is **not** an invocation
API. There is no arbitrary execute, unlimited token allowance, external payout
recipient, sweep, code upgrade or direct-venue fallback. Afterwards the input must
have fallen by exactly `amount`, the output risen by at least `minimum` and every
intermediate balance be unchanged, so pre-existing holdings cannot subsidize a route.
v3 and vault error codes 1–12 overlap; identify a failure by its contract. Of the
Soroswap code v3 meets on mainnet, the router, factory and pair are pinned in
`SHA256SUMS`, and the native tests and local smoke use those binaries. On testnet,
`Config.router` is an Etesia-deployed copy of the same v3 code (`CBE32GUT…V5TH`,
same SHA-256), listed with the other code identities in the
[testnet manifest](../deploy/testnet/pre-2026-12-16-reset.json).

Blend request IDs are 0 supply, 1 withdraw, 2 collateral supply, 3 collateral
release, 4 borrow and 5 repay. Exact pre/post positions and underlying transfers
are checked. Repayment requests themselves are capped at accrued debt because
the pinned implementation transfers the request amount before refunding excess.
Supply rounds down, debt up at the 12-decimal reserve-rate scalar. Rewards use
the pinned emission-index units; zero atomic units is the materiality threshold.
A positive unclaimed entitlement blocks priced flows until realized. Held rewards
are valued once through the same pricing boundary.

`pause()` is guardian-only. `announce(Change)` is admin-only, with one pending
change. `cancel(hash)` is guardian-only. `apply_change(hash)` is permissionless
after 34,560 ledgers, and new role holders must authenticate acceptance. Changes
are limited to bounded fee terms, roles and resume. Resume requires healthy NAV;
fee changes settle old terms first. Assets, dependency identities, risk limits,
borrowing mode and code are immutable; changes require a reviewed new deployment.

The executor can choose targets within hard limits; the contract does not prove
that it honestly ran the quant model. This trust remains explicit.

## DeFindex adapter

The adapter implements the actual vendored `DeFindexStrategyTrait` and
`StrategyError`, including `harvest(from, Option<Bytes>)`. Constructor arguments
are the underlying asset and `Vec<Val>[vault, parent]`. Binding is immutable.
`deposit(amount, from)` and `withdraw(amount, from, to)` authenticate that parent;
`balance(from)` returns its USDC economic claim after pending Etesia fees, never
raw shares. Withdraw burns rounded-up shares and verifies exact USDC receipt at
the parent-authorized recipient (upstream can send directly to its depositor).
`harvest` accepts only `None` and settles Etesia fees; it has no trading authority.

A shortage returns the upstream strategy error and rolls back the parent's burn.
Anyone can use the vault's bounded public unwind and retry. The adapter cannot
return a basket. DeFindex's separate vault/protocol fee layer is demonstrated by
the pinned upstream WASM harness.

## Event schema v1

Standard token events use `soroban-token-sdk`. Standard deposit topics are
`[deposit, operator, from, receiver]`; withdraw topics are
`[withdraw, operator, receiver, owner]`; data maps contain `assets` and `shares`.
Custom events have topics `[name, 1u32]` and these ordered payloads:

| Name | Payload |
| --- | --- |
| `init` | config, funded seed assets, locked shares |
| `fees` | management shares, performance shares, start/end timestamps, resulting HWM, fee terms |
| `waiver` | owner, exiting shares, pre-exit supply, retained HWM; deliberately no USDC amount |
| `basket` | owner, receiver, burned shares, ordered asset payouts |
| `target` | canonical hash, full target |
| `plan` | consumed nonce, target hash, pre/post NAV, turnover |
| `unwind` | consumed nonce, pre/post NAV |
| `position` | request type, asset, requested amount, pre/post raw Blend positions |
| `rewards` | reward asset, actual claimed atoms |
| `pause` | true |
| `announce` / `cancel` | full pending change / hash |
| `config` | incremented version, executed pending change |

Price/position views and public manifests supplement event indexing; interest
between transactions is read from accrued reserves, separately from cash flows,
share dilution, paper returns and externally paid network costs.

## D3 pricing amendment

The [immutable D3 provider](pricing.md) returns `Mark { price, timestamp }`:
the Reflector mark and its oldest feed-leg time. The vault rejects only oracle
failure, a nonpositive price, a future timestamp or age above `max_price_age`;
D2's `reference`/`ready` fields and `max_divergence_bps` check are removed. Fee/share/NAV
rounding, independent execution-loss bounds and qualified price-free exits are
unchanged. Fresh vaults bind the provider at construction; existing vaults cannot
switch oracle identity. [Local integration and acceptance](d3-acceptance.md).
