# Contract interfaces

This page is the interface of release 2 of the vault, the pricing provider and the DeFindex adapter: tag
`v0.2.0-rc.2`, commit `7ad4226`, storage schema 2. It lists names, signatures, callers, types, errors and events.
The rules behind them are stated in the [revision specification](revision-specification.md), and this page points
there by section number.

Amounts are `i128`. USDC has seven decimals and vault shares twelve. A mark is the USDC price of one whole asset with
twelve decimals. A `deadline` is a ledger timestamp in seconds. The SDK's `Env` parameter is not part of the wire
interface and is left out below. Roles are in [revision specification](revision-specification.md), section 3.

## Vault

The vault has 62 entry points, the constructor included. It is a SEP-56 vault whose shares are a SEP-41 token.

**Migration window.** While the stored schema version differs from the code's, only `upgrade`, `migrate`, `locked`,
`schema_version` and `authority` answer; every other entry point reverts, with `Schema` unless an argument check
fails first ([revision specification](revision-specification.md), section 7).

### Public: depositor flows and share token (14)

The caller named in the right column must authorize the call.

| Signature | Authorization |
| --- | --- |
| `deposit(assets: i128, receiver: Address, from: Address, operator: Address) -> i128` (shares minted) | `operator`, and `from` if different |
| `deposit_bounded(assets, receiver, from, operator, min_shares: i128, deadline: u64) -> i128` | As `deposit` |
| `mint(shares: i128, receiver: Address, from: Address, operator: Address) -> i128` (assets paid) | As `deposit` |
| `mint_bounded(shares, receiver, from, operator, max_assets: i128, deadline: u64) -> i128` | As `deposit` |
| `withdraw(assets: i128, receiver: Address, owner: Address, operator: Address) -> i128` (shares burned) | `operator`; an operator other than `owner` spends the owner's allowance |
| `withdraw_bounded(assets, receiver, owner, operator, max_shares: i128, deadline: u64) -> i128` | As `withdraw` |
| `redeem(shares: i128, receiver: Address, owner: Address, operator: Address) -> i128` (assets paid) | As `withdraw` |
| `redeem_bounded(shares, receiver, owner, operator, min_assets: i128, deadline: u64) -> i128` | As `withdraw` |
| `redeem_in_kind(shares: i128, owner: Address, receiver: Address, minima: Vec<i128>, deadline: u64) -> Vec<i128>` | `owner` |
| `approve(from: Address, spender: Address, amount: i128, expiration_ledger: u32)` | `from` |
| `transfer(from: Address, to: Address, amount: i128)` | `from` |
| `transfer_from(spender: Address, from: Address, to: Address, amount: i128)` | `spender` |
| `burn(from: Address, amount: i128)` | `from` |
| `burn_from(spender: Address, from: Address, amount: i128)` | `spender` |

Exits are in [revision specification](revision-specification.md), section 9.

### Public views (30)

| Signature | Returns |
| --- | --- |
| `config() -> Config`, `state() -> State`, `holdings() -> Vec<Holding>` | Stored configuration, stored state, positions per asset |
| `query_asset() -> Address`, `liquid_assets() -> i128` | USDC; the vault's spot USDC |
| `total_assets() -> i128`, `total_supply() -> i128` | Equity on the marks; minted shares |
| `balance(id: Address) -> i128`, `allowance(from: Address, spender: Address) -> i128` | Share balance; unexpired allowance |
| `decimals() -> u32`, `name() -> String`, `symbol() -> String` | 12, "Etesia Vault", "ETESIA" |
| `convert_to_shares(assets: i128) -> i128`, `convert_to_assets(shares: i128) -> i128` | Conversions after pending fees, rounded down |
| `preview_deposit(assets: i128) -> i128`, `preview_redeem(shares: i128) -> i128` | As the conversions |
| `preview_mint(shares: i128) -> i128`, `preview_withdraw(assets: i128) -> i128` | Conversions rounded up |
| `max_deposit(receiver: Address) -> i128`, `max_mint(receiver: Address) -> i128` | Deposit limits |
| `max_withdraw(owner: Address) -> i128`, `max_redeem(owner: Address) -> i128` | Exit limits ([revision specification](revision-specification.md), section 9.2) |
| `target() -> Target`, `target_hash(target: Target) -> BytesN<32>`, `holdings_hash() -> BytesN<32>` | Stored target; a target's hash; the hash a target must carry |
| `pending_change() -> Option<Pending>` | The announced change, if any |
| `locked() -> bool`, `schema_version() -> u32`, `authority() -> Address` | Lock flag, stored schema version, the admin (answer in a migration window) |
| `executor() -> Address` | The executor |

### Executor (9)

| Signature |
| --- |
| `publish_target(target: Target) -> BytesN<32>` |
| `execute(plan: Plan)` |
| `unwind(actions: Vec<Action>, nonce: u64, deadline: u64)` |
| `recover_supply(asset: Address, amount: i128)` |
| `repay(asset: Address, amount: i128)` |
| `claim_rewards() -> i128` |
| `collect_fees() -> State`, `checkpoint_fees() -> State` |
| `extend_ttl(owners: Vec<Address>, spenders: Vec<Address>)` |

Targets are in section 6, `unwind` in section 10.2 and swap venues in section 11 of the
[revision specification](revision-specification.md). The executor chooses targets within the contract's limits; the
contract does not prove that it ran the quant model.

### Admin (7) and guardian (2)

| Signature | Caller |
| --- | --- |
| `__constructor(config: Config, seed_from: Address)` | `config.admin`, and `seed_from` if different |
| `announce(change: Change) -> BytesN<32>` | Admin |
| `apply_change(hash: BytesN<32>)` | Admin, and the new holder for a role change |
| `configure(config: Config)` | Admin |
| `upgrade(new_wasm_hash: BytesN<32>)`, `migrate(config: Config)`, `lock()` | Admin |
| `pause()` | Guardian |
| `cancel(hash: BytesN<32>)` | Guardian |

Upgrade, lock, migration and `configure` are in section 7, fees and the timelock in section 8 of the
[revision specification](revision-specification.md).

### Types

`Config` has 22 fields. Its bounds are in [revision specification](revision-specification.md), section 4.2.

| Field | Type | Meaning |
| --- | --- | --- |
| `assets` | `Vec<Asset>` | The configured assets, ascending by address |
| `usdc` | `Address` | The settlement asset |
| `oracle` | `Address` | The pricing provider |
| `router` | `Address` | The Soroswap Aggregator v3 that every swap calls |
| `route_contracts` | `Vec<Address>` | Soroswap, SushiSwap V3 and Comet pools a hop may name |
| `aqua_pools` | `Vec<(Vec<Address>, BytesN<32>)>` | Aquarius (token list, pool hash) pairs a step may name |
| `pool` | `Option<Address>` | The Blend pool |
| `pool_assets` | `Vec<Address>` | Assets the vault may hold at the pool |
| `admin`, `executor`, `guardian` | `Address` | Role holders |
| `fees` | `Fees` | Fee terms |
| `borrowing` | `bool` | Collateral, release and borrow allowed |
| `max_price_age` | `u64` | Oldest usable mark, in seconds |
| `max_slippage_bps` | `u32` | Swap loss against the marks |
| `max_leg_bps` | `u32` | Largest leg, share of equity |
| `max_turnover_bps`, `max_loss_bps` | `u32` | Turnover and loss per window, share of equity |
| `cooldown` | `u32` | Ledgers that an `execute` waits after the last `execute` or `unwind` |
| `max_debt_bps` | `u32` | Debt bound, share of equity |
| `min_health_bps`, `max_health_bps` | `u32` | Health floor; health ceiling of a plan that posts collateral |

| Type | Shape |
| --- | --- |
| `Asset` | `{ address: Address, decimals: u32, kind: AssetKind }` |
| `AssetKind` | `Settlement`, `Xlm`, `Risk`, `Reserve`, `Reward` |
| `Fees` | `{ management_bps: u32, performance_bps: u32, recipient: Address }` |
| `State` | `{ supply: i128, high_water: i128, last_fee: u64, management_dust: i128, performance_dust: i128, nonce: u64, version: u32, paused: bool, last_execution: u32, window_ledger: u32, window_equity: i128, turnover: i128, loss: i128 }` |
| `Holding` | `{ asset: Address, spot: i128, supply: i128, collateral: i128, debt: i128 }`, in the asset's units |
| `Target` | `{ network: BytesN<32>, vault: Address, epoch: u64, expiry: u64, model: BytesN<32>, dataset: BytesN<32>, holdings: BytesN<32>, assets: Vec<Address>, weights: Vec<i32>, yield_bps: u32, equity: i128, supply: i128 }` |
| `Plan` | `{ target: BytesN<32>, epoch: u64, nonce: u64, deadline: u64, version: u32, actions: Vec<Action> }` |
| `Action` | `Swap(Swap)`, `Supply(Address, i128)`, `Withdraw(Address, i128)`, `Collateral(Address, i128)`, `Release(Address, i128)`, `Borrow(Address, i128)`, `Repay(Address, i128)` |
| `Swap` | `{ token_in: Address, token_out: Address, amount: i128, minimum: i128, routes: Vec<Route> }` |
| `Route` | `{ amount_in: i128, hops: Vec<Hop> }` |
| `Hop` | `Soroswap(SoroswapHop)`, `Aqua(AquaHop)`, `Sushi(SushiHop)`, `Phoenix(PhoenixHop)`, `Comet(CometHop)` |
| `SoroswapHop` | `{ pair: Address, token_in: Address, token_out: Address }` |
| `AquaHop` | `{ steps: Vec<(Vec<Address>, BytesN<32>, Address)>, token_in: Address }`; a step is (token list, pool hash, output token) |
| `SushiHop` | `{ pool: Address, token_in: Address, token_out: Address, zero_for_one: bool }` |
| `PhoenixHop`, `CometHop` | `{ pool: Address, token_in: Address, token_out: Address }` |
| `Change` | `Fees(Fees)`, `Role(Role, Address)`, `Resume`; `Role` is `Admin`, `Executor` or `Guardian` |
| `Pending` | `{ hash: BytesN<32>, earliest: u32, change: Change }`; `earliest` is a ledger |
| `Mark` | `{ price: i128, timestamp: u64 }` |

A target's hash is the SHA-256 of the XDR of `(Symbol("target_v2"), Target)`; `fixtures/d7-target-v2.json` holds the
shared vectors ([revision specification](revision-specification.md), section 6). The vault passes `Route` and `Hop` to
the aggregator as they are; which hops it accepts is in section 11.

### Errors

`Error`, codes 1 to 22. Causes in detail: [revision specification](revision-specification.md), section 5.2.

| Code | Name | In short |
| --- | --- | --- |
| 1 | `Invalid` | An argument, a `Config` or a pool state the call refuses |
| 2 | `Overflow` | Arithmetic overflow |
| 3 | `Unauthorized` | A missing or spent allowance; a hop venue that is not allowed |
| 4 | `InsufficientBalance` | Share balance below the amount |
| 5 | `Expired` | A deadline or the target's expiry has passed |
| 6 | `Paused` | The vault is paused; an adding leg in `unwind` |
| 7 | `Pricing` | A mark, or the pool oracle's price while debt is open, is unusable |
| 8 | `Insolvent` | Equity is not positive, in a flow, a conversion or a preview. `execute` and `unwind` answer it with `Invalid`; an exit that would leave it with debt open answers `Liquidity` |
| 9 | `Liquidity` | An exit that cannot be paid or would breach the debt or health bound |
| 10 | `ExternalClaim` | A pool position outside `pool_assets`; `redeem_in_kind` with a pool position |
| 11 | `CatchUp` | More than a year since the last fee settlement |
| 12 | `Reentrant` | A call into the vault during one of its calls |
| 13 | `SeedLocked` | A move of the seed shares, or the vault as share receiver |
| 14 | `Slippage` | A flow's or a swap's bound is not met |
| 15 | `Target` | No target, a target the rules refuse, or a plan that does not match or approach it |
| 16 | `Replay` | Wrong nonce or configuration version; a target epoch not above the stored one |
| 17 | `Limit` | A risk, window, count or recovery limit |
| 18 | `Timelock` | No such pending change, one already pending, or too early |
| 19 | `BorrowingDisabled` | A collateral, release or borrow, or the health read, with `borrowing` off |
| 20 | `Rewards` | `claim_rewards` without a Reward asset, or a claim that does not add up |
| 21 | `Locked` | After `lock` |
| 22 | `Schema` | In a migration window; `migrate` on a newer stored schema |

### Events

The vault has 24 publish sites for 23 event names. Custom events carry the topics `(name, version)`.

| Event | Topics | Data |
| --- | --- | --- |
| `deposit` | `(deposit, operator, from, receiver)` | Map `{ assets, shares }` |
| `withdraw` | `(withdraw, operator, receiver, owner)` | Map `{ assets, shares }` |
| `mint` | `(mint, vault, to)` | Shares, `i128` |
| `transfer` | `(transfer, from, to)` | Shares, `i128` |
| `burn` | `(burn, from)` | Shares, `i128` |
| `approve` | `(approve, from, spender)` | `(amount, expiration_ledger)` |
| `init` | `(init, 2)` | `(Config, seed assets, seed shares)` |
| `fees` | `(fees, 1)` | `(management shares, performance shares, start, end, high-water mark, Fees)` |
| `waiver` | `(waiver, 1)` | `(owner, shares, supply, high-water mark)` |
| `basket` | `(basket, 1)` | `(owner, receiver, shares, amounts paid)` |
| `target` | `(target, 2)` | `(hash, Target)` |
| `plan` | `(plan, 1)` | `(nonce, target hash, equity before, equity after, turnover)` |
| `unwind` | `(unwind, 1)` | `(nonce, equity before, equity after)` |
| `position` (two sites) | `(position, 1)` | `(request type, asset, amount, positions before, positions after)` |
| `rewards` | `(rewards, 1)` | `(reward asset, amount)` |
| `pause` | `(pause, 1)` | `true` |
| `announce` | `(announce, 1)` | `Pending` |
| `cancel` | `(cancel, 1)` | Hash |
| `config` | `(config, 1)` | `(State.version after the call, Pending)` |
| `configure` | `(configure, 2)` | `(State.version after the call, Config)` |
| `upgrade` | `(upgrade, 1)` | New WASM hash |
| `lock` | `(lock, 1)` | `true` |
| `migrate` | `(migrate, 1)` | `(schema before, schema after)` |

A pool request publishes `position`; a Repay that deletes an open liquidation auction publishes a second one, for
request 9, before it ([revision specification](revision-specification.md), sections 5.1 and 10.3).

### Contracts the vault calls

- **Pricing provider** (`Config.oracle`): `mark(asset: Address) -> Mark`.
- **Tokens**: `balance`, `transfer`, and `decimals` when a `Config` is checked.
- **Soroswap Aggregator v3** (`Config.router`): `swap_exact_in(user: Address, token_in: Address, amount_in: i128,
  token_out: Address, min_out: i128, routes: Vec<Route>, partner: Option<Partner>) -> i128`, with `user` the vault,
  `amount_in` the swap's `amount`, `min_out` its `minimum` and no partner (`Partner` is `{ bps: u32, id: Symbol }`).
  The vault authorizes one sub-call only: `token_in.transfer(vault, router, amount)`. The aggregator is named by
  address, not by code hash; the test fixtures pin its mainnet code in `fixtures/wasm/SHA256SUMS`.
- **Blend pool** (`Config.pool`), wire types from the Blend v2 source at commit `ba22b487` (`blend.rs`):
  `get_config() -> PoolConfig`, `get_reserve(asset: Address) -> Reserve`, `get_positions(address: Address) -> Positions`,
  `submit(from: Address, spender: Address, to: Address, requests: Vec<Request>) -> Positions`,
  `claim(from: Address, reserve_token_ids: Vec<u32>, to: Address) -> i128`, and
  `get_auction(auction_type: u32, user: Address)`, of which only success is read. The client also declares
  `get_reserve_list`, which the vault does not call. `Request` is `{ request_type: u32, address: Address,
  amount: i128 }`; the vault sends types 0 supply, 1 withdraw, 2 collateral, 3 release, 4 borrow, 5 repay and
  9 delete liquidation auction. `Positions` is `{ liabilities, collateral, supply }`, each `Map<u32, i128>` by reserve
  index. `PoolConfig` is `{ oracle: Address, min_collateral: i128, bstop_rate: u32, status: u32, max_positions: u32 }`;
  `Reserve` is `{ asset: Address, config: ReserveConfig, data: ReserveData, scalar: i128 }`. `ReserveConfig` is
  `{ index, decimals, c_factor, l_factor, util, max_util, r_base, r_one, r_two, r_three, reactivity: u32,
  supply_cap: i128, enabled: bool }` (the first eleven are `u32`); `ReserveData` is `{ d_rate, b_rate, ir_mod,
  b_supply, d_supply, backstop_credit: i128, last_time: u64 }` (the first six are `i128`).
- **The pool's oracle** (`PoolConfig.oracle`), for health while debt is open:
  `lastprice(asset: OracleAsset) -> Option<PriceData>`, with `OracleAsset` `Stellar(Address)` or `Other(Symbol)` and
  `PriceData` `{ price: i128, timestamp: u64 }`.

## Pricing provider

The provider has 11 entry points. `config`, `config_hash`, `diagnose`, `mark` and `lock` return `Schema` in a
migration window; `upgrade`, `migrate`, `locked`, `schema_version` and `authority` answer in it. Its rules are in
[revision specification](revision-specification.md), section 7.6.

| Signature | Caller |
| --- | --- |
| `__constructor(c: Config, authority: Address) -> Result<(), Error>` | Deployer; no authorization |
| `config() -> Result<Config, Error>`, `config_hash() -> Result<BytesN<32>, Error>` | Public |
| `diagnose(asset: Address) -> Result<Diagnostic, Error>`, `mark(asset: Address) -> Result<Mark, Error>` | Public |
| `upgrade(new_wasm_hash: BytesN<32>) -> Result<(), Error>`, `migrate(c: Config) -> Result<(), Error>`, `lock() -> Result<(), Error>` | Pricing authority |
| `locked() -> bool`, `schema_version() -> u32`, `authority() -> Address` | Public |

| Type | Shape |
| --- | --- |
| `Config` | `{ usdc: Address, sources: Vec<Source> }` |
| `Source` | `{ asset: Address, numerator: Feed, denominator: Vec<Feed> }`; zero or one denominator |
| `Feed` | `{ contract: Address, asset: FeedAsset, base: FeedAsset, decimals: u32, resolution: u32, max_age: u64 }` |
| `FeedAsset` | `Stellar(Address)` or `Other(Symbol)` |
| `Mark` | `{ price: i128, timestamp: u64 }`; the price has twelve decimals, the timestamp is the oldest feed's |
| `Diagnostic` | `{ source: Source, numerator: Vec<PriceData>, denominator: Vec<PriceData>, mark: Mark, error: u32 }`; `error` 0 means ready |
| `PriceData` | `{ price: i128, timestamp: u64 }` |

It calls each feed's Reflector contract: `base()`, `decimals()` and `resolution()` when a `Config` is checked, and
`lastprice(asset: FeedAsset) -> Option<PriceData>` for a mark.

| Code | Name | In short |
| --- | --- | --- |
| 1 | `Config` | A `Config` the checks refuse; a `migrate` that changes `usdc` |
| 2 | `Unknown` | No source for the asset |
| 3 | `Invocation` | A call to a feed failed |
| 4 | `Identity` | A feed's base, decimals or resolution differ; construction and migration only |
| 5 | `Missing` | The feed has no price |
| 6 | `Invalid` | A price that is not positive |
| 7 | `Future` | A feed time in the future |
| 8 | `Stale` | A feed price older than its `max_age` |
| 9 | `Overflow` | The mark does not fit |
| 10 | `Locked` | After `lock` |
| 11 | `Schema` | In a migration window; `migrate` on a newer stored schema |

Events, topics `(name, 1)`: `upgrade` (new WASM hash), `lock` (`true`), `migrate` (`(schema before, schema after)`).

## DeFindex adapter

The adapter implements the DeFindex strategy trait for one DeFindex vault, its parent, over one Etesia vault. It has
10 entry points. Its rules are in [revision specification](revision-specification.md), section 12.

| Signature | Caller |
| --- | --- |
| `__constructor(asset: Address, init_args: Vec<Val>)`; `init_args` is `[vault]` | Deployer; no authorization |
| `asset() -> Result<Address, StrategyError>` | Public |
| `balance(from: Address) -> Result<i128, StrategyError>` | Public; `from` must be the parent |
| `deposit(amount: i128, from: Address) -> Result<i128, StrategyError>` | The parent |
| `withdraw(amount: i128, from: Address, to: Address) -> Result<i128, StrategyError>` | The parent |
| `harvest(from: Address, data: Option<Bytes>) -> Result<(), StrategyError>` | The Etesia vault's executor |
| `bind(parent: Address) -> Result<(), StrategyError>` | The Etesia vault's admin (its `authority()`) |
| `upgrade(new_wasm_hash: BytesN<32>) -> Result<(), StrategyError>` | The Etesia vault's admin (its `authority()`) |
| `vault() -> Address`, `parent() -> Result<Address, StrategyError>` | Public |

It calls eight functions of the Etesia vault: `query_asset`, `balance`, `convert_to_assets`, `deposit`, `withdraw`,
`executor`, `authority` and `locked`.

`StrategyError` mirrors the DeFindex codes; the adapter returns these six and no other:

| Code | Name | In short |
| --- | --- | --- |
| 401 | `NotInitialized` | Before `bind` |
| 411 | `InvalidArgument` | `harvest` with `data` present |
| 412 | `InsufficientBalance` | The Etesia vault's `withdraw` failed with a contract error |
| 417 | `OnlyPositiveAmountAllowed` | `deposit` or `withdraw` of zero or less |
| 418 | `NotAuthorized` | Wrong `from`, a re-entry, a second `bind`, `upgrade` after the vault's lock, or `to` the adapter or the vault |
| 422 | `ExternalError` | The receiver did not get exactly the amount |

Events, topics `(String "Etesia", Symbol)`:

| Event | Data |
| --- | --- |
| `deposit` | `DepositEvent { amount: i128, from: Address }` |
| `withdraw` | `WithdrawEvent { amount: i128, from: Address }` |
| `harvest` | `HarvestEvent { amount: i128, from: Address, price_per_share: i128 }`; `amount` is 0 |
| `bind` | The parent's address |
| `upgrade` | New WASM hash |

The three event structs are those of the vendored DeFindex strategy core,
`vendor/defindex/strategies/core/src/event.rs`.
