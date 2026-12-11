# Revision specification (Tranche 3, D7-02)

This document specifies the Tranche 3 revision of the three Etesia contracts as released: the vault, the pricing provider and the DeFindex adapter. It states the rules of the contracts and why they are what they are. It contains no code. The entry points, types, errors and events are listed in [interfaces](interfaces.md), the pricing provider is described in [pricing](pricing.md), and the procedures are in [operations](operations.md).

## 1. How to read it

**The code described.** Every statement about the code describes release 2: commit `7ad4226`, tag `v0.2.0-rc.2`, storage schema 2. Two earlier states and one later release are named where a rule changed:

| Name | Tag | What it is |
| --- | --- | --- |
| The Tranche 2 code, or the baseline | `v0.1.0` | The contracts before the revision |
| Release 1 | `v0.2.0-rc.1` | Storage schema 1: the upgrade, the lock, the schema gate, the migration, the access restrictions, the configuration call and the valuation fix |
| Release 2 | `v0.2.0-rc.2` | Storage schema 2: target v2, the venue hops, the exits while short, the `unwind` exemption, the liquidation backstop and the revised adapter |
| Release 3 | `v0.2.0-rc.4` | Release 2 with the seed the constructor takes (`SEED_ASSETS`, `types.rs:7`) lowered from 1,000 USDC to 1 USDC. Every other statement of this document holds for it as for release 2 |

**Citations.** A code citation names the function, the type, the constant or the test, and then the file and the lines at `7ad4226`: `validate` (`lib.rs:51-122`). A path such as `execution.rs` is under `contracts/vault/src/`; `pricing/lib.rs` is under `contracts/pricing/src/`, and `adapter/lib.rs` under `contracts/adapter/src/`. A statement about the Tranche 2 code or about release 1 carries no line citation; the tag gives the code.

**Sources of a rule.** Each rule carries one of four labels.

| Label | Meaning |
| --- | --- |
| **Decided** | Taken from a recorded decision of the project. The identifier is the decision's number in Etesia's decision register (`A…`, `Q…`) or in the Tranche 3 development plan (`DT-n`, `T3-Qn`, `T3-Pn`, `P1`–`P11`). The rule is stated in full here: nothing in this document depends on reading those records |
| **Settled here** | A detail that the plan leaves to this document. Section 2 lists all of them |
| **As built** | What the released code does, on a point that no decision and no settled detail fixes |
| **Measured** | A result of a measurement with the harness in `tools/d7-01-harness/` |

**The measurements.** Each figure was measured on a local network with mainnet's per-transaction limits and cost parameters, against the pinned mainnet code of the venues, the Blend pool and the DeFindex vault, on test values. A figure is the one of the applied transaction unless it says "simulation". A share is a share of the mainnet per-transaction limit, unless it says "of the simulation's memory allowance" (section 5.3). The figures are those of release 2. A figure that was measured only on the prototype contracts of the feasibility measurement (checkpoint C1, before the build) says so.

**Code tasks.** A change names the task of the development plan that built it (`D7-nn`), and an off-chain component that uses it is named by its task (`D8-nn`, `D9-nn`). Section 15 gives the full table of decisions against tasks.

**External facts.** A Stellar or DeFindex fact cites the documentation page it was read from, or the vendored DeFindex source under `vendor/defindex/`. No documentation covers the Blend pool at the level this document needs: a Blend fact was read in the source of the pinned Blend v2 pool, and where the vault's own code rests on such a fact, the comment at that place in the vault's source names the pool's source file.

## 2. Settled details

The plan leaves these details to this document. Each is stated where it applies; this list is the index.

| # | Detail | Settled as | Section |
| --- | --- | --- | --- |
| S1 | Whether a USDC buffer above the 250 bps floor needs the yield supply as its own target field | No new field. The equality that ties the USDC weight to `yield_bps` becomes a lower bound | 6.5 |
| S2 | The range of the signed XLM weight | `250 − max_debt_bps` to 4,000 with borrowing on; 250 to 4,000 with it off. The weight keeps its 250 bps buffer | 6.3 |
| S3 | How the residual is computed | From the Reserve and Settlement weights, in the target check and in the yield limit alike | 6.4 |
| S4 | Rounding of a negative desired value | Toward zero | 6.6 |
| S5 | Hash tag and event versions | Tag `target_v2`. An event whose payload changes shape is published as version 2 | 6.8, 5.1 |
| S6 | The stored target across a change of its format or of the values its rules read | It is removed, and the keeper publishes a new one | 4.3 |
| S7 | Plans across a configuration change | The configuration call and a migration raise `State.version` | 7.4 |
| S8 | How the adapter reads the vault's executor | One address view on the vault, not a decode of `Config` | 12.2 |
| S9 | The values of `HarvestEvent` | `amount` 0; `price_per_share` in 12 decimals | 12.3 |
| S10 | The error of a withdraw above the bound | `Liquidity`, with one exception that only storage written by release 1 could reach | 9.1 |
| S11 | The form of the health-ceiling check | Run when the plan holds a Collateral action, on the same quotient as the minimum check | 6.7 |
| S12 | Which path carries the auction-deletion request | Every executor path that sends a Repay | 10.3 |
| S13 | How swaps are attributed to the short leg in the PnL | By the amounts borrowed and repaid in the same call | 13 |
| S14 | Whether a collateral release inside a withdraw counts as a plan leg | It does not: it is outside the turnover window and `max_leg_bps` | 9.1 |

## 3. Contracts, roles and functions

### 3.1 Contracts (P1)

**Decided.** Three separate contracts stay.

| Contract | Role | Trading authority |
| --- | --- | --- |
| Vault | SEP-56 vault and SEP-41 share token; holds the assets and the Blend position; the only swap caller | The executor, within the contract's limits |
| Pricing provider | Returns one mark per asset from Reflector feeds | None |
| DeFindex adapter | Implements the DeFindex strategy trait for one DeFindex vault | None |

### 3.2 Roles (P4)

**Decided** (A121–A123, T3-Q1, T3-Q10, T3-Q13, T3-Q24, Q22). Built in D7-04 unless a row says otherwise.

| Role | Holder | May call |
| --- | --- | --- |
| Public | Anyone; each state change still needs the share owner's or the approved spender's authorization | SEP-56 flows, SEP-41 share functions, `redeem_in_kind`, every view |
| Executor | The keeper's key | `publish_target`, `execute`, `unwind`, `recover_supply`, `repay`, `claim_rewards`, `collect_fees`, `checkpoint_fees`, `extend_ttl`; the adapter's `harvest` (D7-11) |
| Admin | The Etesia cold wallet | `announce`, `apply_change`, `upgrade`, `migrate`, `lock`, `configure` (D7-03, D7-28); the adapter's `bind` and `upgrade` (D7-11) |
| Guardian | A separate Etesia account | `pause`, `cancel`. Nothing that trades |
| Pricing authority | The address stored in the pricing contract at its construction (DT-11): the Etesia cold wallet | The pricing contract's `upgrade`, `migrate` and `lock` (D7-03) |

A role change also needs the new holder's authorization: `apply_change` (`governance.rs:87`).

The pricing authority is not a role of the vault. It is the same account as the admin at deployment, and it is a second stored address: a change of the vault's admin does not move it (section 7.6).

### 3.3 Vault functions

The vault has 62 entry points, the constructor included: the 54 of the Tranche 2 code and eight new ones (`upgrade`, `migrate`, `lock`, `configure`, `locked`, `schema_version`, `authority`, `executor`). The tables give each function's authorization in release 2 and what changed against the Tranche 2 code. "Had none" means that the Tranche 2 code ran the function without any authorization.

**Depositor flows and share token: public, unchanged authorization.**

| Function | Authorization | Change from the Tranche 2 code | Task |
| --- | --- | --- | --- |
| `deposit`, `deposit_bounded`, `mint`, `mint_bounded` | Operator, and the asset provider if different: `issue` (`lib.rs:144-147`) | None | — |
| `withdraw`, `withdraw_bounded`, `redeem`, `redeem_bounded` | Operator; a delegated operator spends the owner's share allowance: `exit` (`lib.rs:188-189`) | Pays from spot USDC, then releases collateral within the bound (section 9.1) | D7-08 |
| `redeem_in_kind` | Owner: `redeem_in_kind` (`lib.rs:662`) | None. It requires that no Blend position is open: `transferable` (`pricing.rs:163-172`) | — |
| `approve`, `transfer`, `burn` | Share owner: `approve` (`lib.rs:395`), `transfer` (`lib.rs:422`), `burn` (`lib.rs:436`) | None | — |
| `transfer_from`, `burn_from` | Spender: `transfer_from` (`lib.rs:428`), `burn_from` (`lib.rs:442`) | None | — |

**Views: public, no authorization.**

| Function | Change from the Tranche 2 code | Task |
| --- | --- | --- |
| `config`, `state`, `target`, `pending_change`, `query_asset`, `total_supply`, `balance`, `decimals`, `name`, `symbol`, `allowance`, `liquid_assets`, `holdings_hash`, `target_hash` | `config` returns the new `Config` (section 4.2); `target` and `target_hash` use target v2 (section 6) | D7-07 |
| `holdings`, `total_assets`, `convert_to_shares`, `convert_to_assets`, `preview_deposit`, `preview_mint`, `preview_withdraw`, `preview_redeem`, `max_deposit`, `max_mint` | A pending BLND reward no longer makes them revert (section 9.3) | D7-09 |
| `max_withdraw`, `max_redeem` | Return the bound of section 9.2: `max_withdraw_of` (`lib.rs:249-297`). The Tranche 2 code returned zero while debt or collateral was open | D7-08 |
| `locked`, `schema_version`, `authority` (new) | Lock status, schema version and upgrade authority; all three answer whatever the stored schema version (section 7.5) | D7-03 |
| `executor` (new) | The executor's address, for the adapter (section 12.2). It is behind the schema gate and reverts with `Schema` in a migration window: `executor` (`upgrade.rs:147-150`) | D7-11 |

**Executor only.**

| Function | Authorization | Change from the Tranche 2 code | Task |
| --- | --- | --- | --- |
| `publish_target` | Executor: `publish_target` (`execution.rs:648`) | Target v2 | D7-07 |
| `execute` | Executor: `execute` (`execution.rs:668`) | Position checks of section 6.7; hop types of section 11; the valuation fix | D7-07, D7-06, D7-05 |
| `unwind` | Executor: `unwind` (`execution.rs:759`) | Had none. The exemption of section 10.2 | D7-04, D7-10 |
| `recover_supply` | Executor: `recover_supply` (`execution.rs:817`) | Had none | D7-04 |
| `repay` | Executor: `repay` (`execution.rs:837`) | Had none. Carries the auction-deletion request (section 10.3) | D7-04, D7-10 |
| `claim_rewards` | Executor: `claim_rewards` (`execution.rs:852`) | Had none. It needs a Reward asset, and the launch list has none (Q20) | D7-04 |
| `collect_fees`, `checkpoint_fees` | Executor: `collect_fees` (`lib.rs:640`), `checkpoint_fees` (`lib.rs:648`) | Had none | D7-04 |
| `extend_ttl` | Executor: `extend_ttl` (`lib.rs:718`) | Had none | D7-04 |

**Admin only.**

| Function | Authorization | Change from the Tranche 2 code | Task |
| --- | --- | --- | --- |
| `__constructor` | Admin, and the seed payer if different: `__constructor` (`lib.rs:302-305`) | Takes the new `Config`; bounds of section 4.2 | D7-03, D7-07 |
| `announce` | Admin: `announce` (`governance.rs:23`) | None | — |
| `apply_change` | Admin, and the new holder for a role change: `apply_change` (`governance.rs:73`), `apply_change` (`governance.rs:87`) | The admin's authorization is new; the Tranche 2 code asked only the new holder's, for a role change | D7-04 |
| `upgrade(new_wasm_hash)`, `migrate(config)`, `lock()` (new) | Admin | Section 7 | D7-03 |
| `configure(config)` (new) | Admin | Section 7.4 | D7-28 |

**Guardian only.**

| Function | Authorization | Change from the Tranche 2 code |
| --- | --- | --- |
| `pause` | Guardian: `pause` (`governance.rs:13`) | None |
| `cancel` | Guardian: `cancel` (`governance.rs:62`) | None |

**Pause.** The pause refuses deposits and mints, `publish_target` and `execute`: `enter_flow` (`lib.rs:125-127`), `publish_target` (`execution.rs:649-651`), `execute` (`execution.rs:676-678`). It leaves withdrawals, `unwind`, `recover_supply` and `repay` open.

**Schema gate.** Every entry point and every view, except `upgrade`, `migrate`, `locked`, `schema_version` and `authority`, reverts with `Schema` while the stored schema version differs from the code's: `ready` (`storage.rs:70-75`). `authority` (`upgrade.rs:143-146`) reads the admin by its field name, as `upgrade` does. Section 7.2 gives the rule. A few gated calls check an argument before the gate, and a call with a bad argument fails on it first: `extend_ttl` on its limit of 16 owners and 16 spenders (`Limit`), and the depositor flows on their deadline (`Expired`) and their amounts (`Invalid`): `extend_ttl` (`lib.rs:714-717`), `deposit_bounded` (`lib.rs:526-529`).

### 3.4 Pricing provider functions

| Function | Release 2 | Change from the Tranche 2 code | Task |
| --- | --- | --- | --- |
| `__constructor(c, authority)` | No authorization. Checks the configuration, and each feed's base, decimals and resolution against the feed contract; writes the configuration, the authority address (DT-11) and the schema version: `__constructor` (`pricing/lib.rs:97-104`) | The Tranche 2 constructor took the configuration alone and did not read the feeds | D7-03, D7-05 |
| `config`, `config_hash`, `diagnose` | Views. Return `Schema` while a migration is pending: `config` (`pricing/lib.rs:13-24`) | The schema check. Otherwise none | D7-03 |
| `mark(asset)` | View; the only function the vault calls: `Oracle` (`pricing.rs:9-12`). Returns `Schema` while a migration is pending. Reads the feed's price only: `feed` (`pricing/sources.rs:43-54`) | The Tranche 2 code re-read the feed's base, decimals and resolution on each call. They are checked at construction and at a migration, not on each read: `identity` (`pricing/sources.rs:22-41`), called from `validate` (`pricing/lib.rs:76-81`) | D7-03, D7-05 |
| `upgrade(new_wasm_hash)`, `migrate(c)`, `lock()` (new) | Authority only. Section 7.6 | New | D7-03 |
| `locked`, `schema_version`, `authority` (new) | Views. All three answer whatever the stored schema version | New | D7-03 |

### 3.5 Adapter functions

| Function | Release 2 | Change from the Tranche 2 code | Task |
| --- | --- | --- | --- |
| `__constructor(asset, init_args)` | `init_args` holds the vault only; the parent is absent until `bind`: `__constructor` (`adapter/lib.rs:122-138`) | `init_args` held the vault and the parent | D7-11 |
| `asset` | View; answers before the binding: `asset` (`adapter/lib.rs:139-141`) | None | — |
| `vault()`, `parent()` (new) | Views. `vault()` answers before the binding; `parent()` returns `NotInitialized` (401) before it: `parent` (`adapter/lib.rs:257-259`) | New | D7-11 |
| `balance(from)` | Refuses any `from` but the parent (418); returns 401 before the binding: `balance` (`adapter/lib.rs:142-148`) | The 401 before the binding | D7-11 |
| `deposit(amount, from)`, `withdraw(amount, from, to)` | An amount of zero or less returns `OnlyPositiveAmountAllowed` (417), before anything else. Parent's authorization, 401 before the binding: `enter` (`adapter/lib.rs:102-111`). Publish `deposit` and `withdraw`. `withdraw` answers any contract error of the vault's `withdraw` with 412 (section 12.5) | The 401 before the binding and the events. The Tranche 2 `withdraw` read the vault's `max_withdraw` first | D7-11 |
| `harvest(from, data)` | `data` must be absent (`None`), else `InvalidArgument` (411); `from` must equal the vault's `executor()`, else `NotAuthorized` (418), and must authorize; 401 before the binding. Settles no fee; publishes `harvest`: `harvest` (`adapter/lib.rs:204-228`) | The Tranche 2 `harvest` needed the parent's authorization and called the vault's `collect_fees`, which reverts for the adapter once that function is executor-only | D7-11; the removal of the `collect_fees` call in D7-04 |
| `bind(parent)` (new) | Authorization of the vault's `authority()`; binds the parent once; a second call returns `NotAuthorized` (418); publishes `bind`: `bind` (`adapter/lib.rs:232-242`) | New | D7-11 |
| `upgrade(new_wasm_hash)` (new) | Authorization of the vault's `authority()`; returns 418 once the vault's `locked()` is true; publishes `upgrade`: `upgrade` (`adapter/lib.rs:243-253`) | New | D7-11 |

`bind` and `upgrade` both pass during a vault migration window, because the vault's `authority()` and `locked()` are outside the schema gate (section 3.3). Section 12 gives the rules and lists the adapter's error codes.

## 4. Storage and versions

### 4.1 Keys (P3)

**Decided.** The vault's keys stay as they are, and two are added, appended to the `Key` enum: `Key` (`storage.rs:18-19`).

| Key | Class | Value | Change |
| --- | --- | --- | --- |
| `Config` | Instance | `Config` | Two new fields (section 4.2) |
| `State` | Instance | `State` (`types.rs:107-123`) | None |
| `Guard` | Instance | `bool` | None |
| `Target` | Instance | `Target` | Target v2 (section 6) |
| `Pending` | Instance | `Pending` (`types.rs:273-279`) | None |
| `Balance(Address)` | Persistent | `i128` | None |
| `Allowance(Address, Address)` | Persistent | `Allowance` (`storage.rs:21-26`) | None |
| `Schema` (new) | Instance | `u32` | The schema version, written by the constructor and by `migrate`. Section 4.3 |
| `Locked` (new) | Instance | `bool` | The lock flag, absent until `lock` writes `true`. Section 7.3 |

The token metadata that the token SDK stores in the instance is unchanged: `__constructor` (`lib.rs:339-343`). The time-to-live rules are unchanged. The instance is extended on every guarded call: `guard` (`storage.rs:93`). A balance or an allowance is extended on every write: `write_balance` (`storage.rs:110-112`), `spend` (`storage.rs:141-143`), `approve` (`lib.rs:410-412`).

The pricing contract keeps `Config { usdc, sources }`: `Config` (`pricing/types.rs:56-59`). It adds the authority address, a schema version and a lock flag, as three instance keys appended to its `Key` enum, `Authority`, `Locked` and `Schema`: `Key` (`pricing/types.rs:79-81`). The authority has its own key, so `Config` and `config_hash` are unchanged, and the manifests and the monitor that pin that hash are not affected.

The adapter keeps its two keys, the binding and the guard: `Key` (`adapter/lib.rs:58-61`). The binding is `Binding { asset, vault, parent: Option<Address> }`: `Binding` (`adapter/lib.rs:64-68`). Its parent is absent until `bind` sets it. Every entry point of the adapter after the constructor decodes the whole `Binding`, so a release that changes its shape must still decode the earlier shape in every entry point, `upgrade` first.

### 4.2 `Config`

`Config` has 22 fields: `Config` (`types.rs:78-105`). Release 2 adds two to the twenty of the Tranche 2 code: `aqua_pools: Vec<(Vec<Address>, BytesN<32>)>`, the Aquarius allowlist (section 11), and `max_health_bps: u32` (**Decided**, Q23). The other twenty fields are unchanged.

A Soroban struct is stored as a map keyed by field name, so the position of a new field in the declaration does not matter on the wire.

**As built: every release keeps a field named `admin` in `Config`.** `upgrade` and `migrate` authorize the admin, and `authority` returns it; all three find it by reading the stored `Config` as a map and taking the field `admin`: `admin` (`storage.rs:32-39`), called from `upgrade` (`upgrade.rs:73`), `migrate` (`upgrade.rs:95`) and `authority` (`upgrade.rs:143-146`). `upgrade` decodes no other stored value whose shape a release may change. It therefore runs on the storage of an earlier and of a later release, and this is what lets a second upgrade roll back a release whose migration fails (section 7.2). `migrate` decodes the whole `Config` only once it knows that the stored schema is behind the code's, and its writer then decodes `State`: `migrate` (`upgrade.rs:97-121`), `rewrite` (`upgrade.rs:55`). That is where a release converts a stored shape; the conversion of schema 1's `Config` is stated in section 7.2. Two tests on built WASM hold the rule in both directions: `the_release_over_schema_1_storage_refuses_a_users_upgrade_and_rolls_back_to_the_schema_1_build_with_no_migration` (`upgrade_tests.rs:789-805`) and `the_schema_1_build_runs_upgrade_over_storage_that_the_release_migrated` (`upgrade_tests.rs:807-842`).

Bounds, checked by the constructor, by `configure` and by a migration alike, in one function: `validate` (`lib.rs:51-122`).

| Value | Bound |
| --- | --- |
| `assets` | 1 to 8, strictly ascending by address, decimals at most 12 and equal to the token's own; the Settlement asset is `usdc` with 7 decimals; at most one asset of kind `Xlm`: `validate` (`lib.rs:72-100`) |
| `route_contracts` | At most 16 |
| `aqua_pools` (new) | At most 16 entries. Each entry's token list has at least two tokens, strictly ascending by address, each a configured asset. Entries may repeat. The 32-byte value is not checked: `validate` (`lib.rs:106-121`) |
| `pool_assets` | At most 7, each one a configured asset; empty when there is no pool: `validate` (`lib.rs:89-105`) |
| `max_price_age` | 1 to 3,600 seconds |
| `max_slippage_bps` | At most 100 |
| `max_leg_bps` | At most 2,000 |
| `max_turnover_bps` | At most 10,000 |
| `max_loss_bps` | At most 200 |
| `cooldown` | At least 1 ledger; no upper bound |
| `max_debt_bps` | At most 5,000 |
| `min_health_bps` | At least 12,500 |
| `max_health_bps` (new) | Above `min_health_bps`; no upper bound (a very high value switches the ceiling off) |
| Fees | At most the ceilings of section 8; the recipient is not the vault: `validate` (`fees.rs:9-16`) |

**What the bounds do not check.** A `max_leg_bps` or a `max_turnover_bps` of 0 is accepted. With `max_leg_bps` 0, every `execute` and every `unwind` with a leg of positive value is refused with `Limit`; with `max_turnover_bps` 0, every `execute`, and every `unwind` that counts toward the window (section 10.2), whose legs have a positive value. The addresses `oracle`, `router` and `pool` and the entries of `route_contracts` are not checked against the chain. A `Config` without a pool may have `borrowing` on. The admin reads the whole `Config` before it locks (section 7.3).

The allowlists of the swap venues are `route_contracts` (Soroswap, SushiSwap V3 and Comet pools, by address) and `aqua_pools` (Aquarius). Section 11 gives the rules.

### 4.3 Versions and layout changes

Two version numbers exist, and they mean different things.

| Number | Where | Raised by | Binds |
| --- | --- | --- | --- |
| `State.version` | `State` (`types.rs:116`) | `apply_change` (`governance.rs:105-110`); also `configure` and every migration that writes: `rewrite` (`upgrade.rs:55-60`) (section 7.4) | Every plan: `execute` (`execution.rs:679-681`). It is also an input of the hash of an announced change: `announce` (`governance.rs:38`); `apply_change` compares the stored hash with its argument, so a later raise of the version does not cancel a pending change |
| Schema version (new) | Its own instance key | A migration | The storage layout that the running code expects |

**Decided** (P2, P3). A release that changes the shape of a stored value ships with a migration and with a test that decodes storage written by the previous release (D7-12).

**As built.** The vault's `SCHEMA` is 2 in release 2: `SCHEMA` (`types.rs:13-20`); release 1 stored 1. The provider's `SCHEMA` is 1: `SCHEMA` (`pricing/types.rs:5-6`). The features `schema-3`, `schema-4` (vault) and `schema-2` (provider) exist for the upgrade tests' builds only. The constructor stores the constant under the `Schema` key, and a migration sets the stored value to the code's. A release that changes a stored shape raises the constant. Section 7.2 gives the gate that compares the two.

**Settled here (S6).** The stored target is not converted, it is removed:

- by the migration from schema 1, always and without decoding it, because schema 1's target is target v1: `migrate` (`upgrade.rs:113`);
- by `configure` and by any migration, when one of five values changes: `assets`, `borrowing`, `max_debt_bps`, `pool`, `pool_assets`. These are the values that the target's weight rules read: `rewrite` (`upgrade.rs:46-53`).

Until the keeper publishes a new target, `execute` reverts with `Target`: `target` (`storage.rs:48-54`). Reasons: a stored target expires within 86,400 seconds: `validate_target` (`execution.rs:72-73`); the hash of a target v1 is bound to the old tag, so no plan built on it could execute after the migration; and a target whose vectors no longer match the asset list, or whose weights were checked against other values of the five, must not be read at all.

## 5. Events and errors

### 5.1 Vault events

The vault publishes 23 events: the 19 of the Tranche 2 code and the four that release 1 added (`upgrade`, `migrate`, `lock`, `configure`). Custom events carry the topics `[name, version]`. The share events (`deposit`, `withdraw`, `mint`, `transfer`, `burn`, `approve`) carry their name and addresses as topics, and no version.

**Settled here (S5).** An event whose payload changes shape is published with version `2u32`; an unchanged event keeps version 1. The indexer, the keeper and the Builder change in the same release as the contract (P3).

| Event | Site | Payload | Version in release 2 | Change from the Tranche 2 code |
| --- | --- | --- | --- | --- |
| `deposit` | `flow_event` (`lib.rs:43-44`) | Topics `[deposit, operator, from, receiver]`; data `{assets, shares}` | None (share event) | Unchanged |
| `withdraw` | `flow_event` (`lib.rs:47-48`) | Topics `[withdraw, operator, receiver, owner]`; data `{assets, shares}` | None (share event) | Unchanged. A withdraw that releases collateral also publishes `position` |
| `mint`, `transfer`, `burn`, `approve` | `credit` (`token.rs:14-21`), `transfer` (`token.rs:45-48`), `burn` (`token.rs:57-58`), `approve` (`lib.rs:414-417`) | Share token events | None (share events) | Unchanged |
| `init` | `__constructor` (`lib.rs:345-346`) | `Config`, seed assets, seed shares | 2 | `Config` has two new fields (section 4.2) |
| `fees` | `settle` (`fees.rs:99-102`) | Management shares, performance shares, start, end, high-water mark, fee terms | 1 | Unchanged |
| `waiver`, `basket` | `redeem_in_kind` (`lib.rs:700-703`), `redeem_in_kind` (`lib.rs:706-709`) | In-kind redemption | 1 | Unchanged |
| `target` | `publish_target` (`execution.rs:660-661`) | Hash, target | 2 | Target v2 (section 6) |
| `plan` | `execute` (`execution.rs:751-754`) | Nonce, target hash, equity before, equity after, turnover | 1 | Unchanged |
| `unwind` | `unwind` (`execution.rs:811-812`) | Nonce, equity before, equity after | 1 | Unchanged |
| `position` | `pool_action` (`execution.rs:419-436`) | Request type, asset, amount, positions before, positions after | 1 | Unchanged in shape. Also published by a withdraw that releases collateral, and for the auction-deletion request (below; section 10.3) |
| `rewards` | `claim_rewards` (`execution.rs:880-881`) | Reward asset, amount | 1 | Unchanged |
| `pause`, `announce`, `cancel`, `config` | `pause` (`governance.rs:18`), `announce` (`governance.rs:56`), `cancel` (`governance.rs:68`), `apply_change` (`governance.rs:113-114`) | Governance | 1 | Unchanged |
| `upgrade` | `upgrade` (`upgrade.rs:78-79`) | The new WASM hash, `BytesN<32>` | 1 | New in release 1 (D7-03) |
| `migrate` | `migrate` (`upgrade.rs:124-125`) | `(schema version before, schema version after)`, both `u32` | 1 | New in release 1 (D7-03) |
| `lock` | `lock` (`upgrade.rs:89`) | `true` | 1 | New in release 1 (D7-03) |
| `configure` | `rewrite` (`upgrade.rs:62-63`) | `(State.version after the call, Config)` | 2 | New in release 1 (D7-28) |

`init`, `target` and `configure` are at version 2 because each payload holds the `Config` or the target, whose shape changed in release 2. Every other custom event is at version 1.

**The auction-deletion request.** When a Repay finds a liquidation auction open on the vault, the submit carries request 9 before the Repay (section 10.3), and the vault publishes two `position` events at version 1: first `(9, asset, 0, positions before, positions after)`, then the Repay's `(5, asset, amount, positions before, positions after)`. Both carry the same two position values, those before and after the one submit: `pool_action` (`execution.rs:419-436`).

Two points for a reader of the events:

- A migration goes through the writer of the configuration call, so it publishes `configure` and then `migrate`. A reader that counts `configure` events sees one for each migration.
- A `migrate` call that finds the stored schema version equal to the code's publishes nothing.

The host also emits a system event on every change of executable, with the topics `executable_update`, the old executable and the new one, and no data (stellar-docs, "Upgrading Wasm bytecode for a deployed contract"; "Events"). The monitor reads that event as well as the contract's own `upgrade` event (P10; D9-07).

The pricing contract publishes `upgrade`, `migrate` and `lock` at version 1, with the topics and the data of the vault's: `upgrade` (`pricing/lib.rs:153-154`), `migrate` (`pricing/lib.rs:193-194`), `lock` (`pricing/lib.rs:168`). It has no `configure` event, because it has no configuration call.

The adapter publishes five events (section 12.3): the three DeFindex strategy events, and `bind` and `upgrade`.

### 5.2 Vault errors

The vault's codes are `Error` (`types.rs:25-48`): the 20 codes of the Tranche 2 code, with their numbers, and `Locked` (21) and `Schema` (22), which release 1 added. The table gives what raises each code in release 2; a cause points to the section that states its rule.

| Error | Code | What raises it |
| --- | --- | --- |
| `Invalid` | 1 | A `Config` outside the bounds of section 4.2, and the refusals of `configure` and of a migration that section 7.2 lists, including the switch of `borrowing` from on to off while the pool position holds collateral or debt; a Blend leg whose asset is not a pool asset, a Supply or Collateral that does not name USDC, a Borrow that does not name the XLM asset (section 6.7); a Blend leg that would change nothing, or after which the pool's positions or the vault's balance are not exactly what the request implies; an Aquarius hop with no step or more than four (section 11); in `unwind`, a swap whose output is neither USDC nor an asset in which the vault has debt (section 10.2); a pool reserve whose asset, decimals or scalar differ from the configured asset, or that the pool has not accrued to the current ledger, and a negative position on a configured pool reserve (section 9.3). Unchanged: an amount that is not positive, an unknown asset, a swap whose route breaks a route rule |
| `Unauthorized` | 3 | A Phoenix hop; a Soroswap, SushiSwap V3 or Comet hop whose pool is not in `route_contracts`; an Aquarius step whose (token list, pool hash) pair is not in `aqua_pools` (section 11). The pool check of a hop runs before its asset checks. A Curve hop does not reach this code: the vault's `Hop` has no Curve variant, the plan fails to decode, and the caller sees the host's error `Error(Context, InvalidAction)`; nothing moves: `curve_hop_fails_to_decode_in_the_native_and_the_wasm_vault_and_moves_nothing` (`venue_tests.rs:531-573`). Unchanged: an allowance that does not cover the call (share `transfer_from` and `burn_from`, a delegated withdraw or redeem) |
| `Paused` | 6 | A deposit, a mint, `publish_target` or `execute` while the vault is paused; a Supply, Collateral or Borrow leg inside `unwind`, paused or not (section 10.2) |
| `Pricing` | 7 | A mark that is stale, missing, dated in the future or not positive (section 9.3); and, while debt is open, a price of the pool's oracle for a reserve the vault holds that is missing, not positive, dated in the future or older than the smaller of `max_price_age` and 86,400 seconds: `priced_health` (`blend.rs:154-158`), raised by `health_detail` (`blend.rs:116-119`) |
| `Liquidity` | 9 | All from a withdraw or redeem (section 9.1): the amount is above spot USDC plus USDC collateral (refused before any pool call); the pool refuses the release, for any reason; with debt open, the state left has equity of zero or less, debt above `max_debt_bps` of equity, or health below `min_health_bps` |
| `ExternalClaim` | 10 | The pool reports a position of the vault on a reserve outside `pool_assets`: `holdings` (`pricing.rs:104-114`); `redeem_in_kind` while any Blend supply, collateral or debt is open: `transferable` (`pricing.rs:164-172`). No longer raised by a withdraw because debt or collateral is open |
| `CatchUp` | 11 | Unchanged: a priced call more than a year after the last fee settlement; `checkpoint_fees` clears it |
| `Target` | 15 | At publication: the weight rules of section 6.3, the unchanged checks that bind a target to the vault, the network, the time, the equity, the supply and the holdings (an epoch that is not above the stored target's raises `Replay`, not this code). In `execute`: no stored target (section 4.3); a plan whose epoch or target hash is not the stored target's, or equity or supply more than 100 bps away from the target's; a distance that does not fall (section 6.6) |
| `Limit` | 17 | The window limits and `max_leg_bps`; a plan or an `unwind` with no action or more than eight; the cooldown, including a sum `last_execution + cooldown` that overflows; the spot floors of USDC and XLM in `execute` (section 6.2); the position checks of section 6.7 (the 40% cap on each Risk and XLM asset with `borrowing` on or off, a supply of an asset other than USDC, the yield cap, the debt bound, the health floor, the health ceiling, collateral without debt); in `unwind`: a position that grows, a call that reduces nothing, a buy-back above its bound, the recovery rule while limits stay breached (section 10.2); `recover_supply` and `repay` whose effect is not exactly a recovery or a repayment; `extend_ttl` with more than 16 owners or 16 spenders |
| `BorrowingDisabled` | 19 | With `borrowing` off: a Collateral, Release or Borrow request, checked after the check that the leg names a pool asset and before the check of which asset it names (section 6.7); and the health read while debt is open. Section 9.1 states what this means for an exit |
| `Rewards` | 20 | `claim_rewards` without a Reward asset: `claim_rewards` (`execution.rs:856-858`); `claim_rewards` when the amount the pool reports is negative or is not the rise of the vault's balance of the Reward asset. Not raised when a reward is pending (section 9.3); the configuration call and a migration read the holdings without this gate (section 7.2) |
| `Locked` | 21 | `upgrade`, `migrate`, `configure` or a second `lock`, after `lock` |
| `Schema` | 22 | Every entry point and view except `upgrade`, `migrate`, `locked`, `schema_version` and `authority`, while the stored schema version differs from the code's: `ready` (`storage.rs:71-75`), after the argument checks that section 3.3 names; `migrate`, while the stored version is ahead of the code's (section 7.2) |
| The other nine | — | Unchanged, except that a target's weights are summed in 64 bits and no longer raise `Overflow` (section 6.3) |

Pricing errors have codes 1 to 11: `Error` (`pricing/types.rs:11-23`). Codes 1 to 9 are those of the Tranche 2 code; release 1 added `Locked` (10), for a call after the lock, and `Schema` (11), for the schema gate. `Identity` (4) is raised at construction and at a migration only, by the check of a feed's base, decimals and resolution: `identity` (`pricing/sources.rs:23-40`). An unauthorized call has no contract code, in the pricing contract as in the vault: it fails in the host's authorization check. The adapter's `StrategyError` codes are listed in section 12.

### 5.3 Events and the transaction limits

**Measured** on release 2 with the harness `tools/d7-01-harness/`, on a local network with mainnet's limits and the pinned mainnet code of the venues, on test values.

The mainnet limits of one transaction, read at ledger 65,910,352, are 400,000,000 instructions, 41,943,040 B of memory, 16,384 B of contract events, 400 footprint entries, 200 write entries, 132,096 B written and a transaction size of 132,096 B. The event limit counts the events that a transaction emits and the return value of its top-level call (stellar-docs, "Fees, Resource Limits, and Metering").

**The simulation's memory allowance binds first.** A transaction is built from an RPC simulation, and the simulation has a memory allowance of its own, 83,886,080 B, twice the transaction limit. What the simulation counts against that allowance is not the memory that the transaction is charged: on these shapes it is about four times larger (a withdraw from spot is charged 6.8 MB when applied and uses 22.9 MB of the allowance). Every shape below uses a larger share of that allowance than of any mainnet limit. Below, "the simulation's memory use" and "the allowance" mean this quantity; a memory figure with a share of the mainnet limit is the memory charged to the transaction.

The result:

- Every shape of the list fits, in simulation and applied: the open and the close of a short on each of the four hop types, a swap split over two and over four venues, a withdraw while short from spot and with a release, the DeFindex deposit, withdraw, rebalance and rescue with the short open, a full flatten in one `unwind`, and a Repay that deletes an auction.
- **Open or close on one hop** (applied): 46.8M to 56.9M instructions (11.7% to 14.2%), 10.5 to 11.5 MB of memory (24.9% to 27.5%), 4,320 to 5,172 B of events (26.4% to 31.6%); 47.9% to 53.5% of the simulation's memory allowance. Split over four venues: 49.7% (open) and 50.4% (close) of the event limit, 58.5% and 60.4% of the allowance. Events are the highest share of a mainnet limit on a Soroswap, Aquarius or Comet hop; memory on a SushiSwap V3 hop.
- **Withdraw while short** (applied): from spot 5.98% of instructions, 16.3% of memory, 27.3% of the allowance; with a release 8.37%, 21.2% and 39.3%.
- **DeFindex**, with the DeFindex vault's fee at 0 (section 12.5), share of the allowance: withdraw from spot 53.8%, withdraw with a release 65.9%, rescue 66.2%, a rescue above what the vault pays (it reverts) 67.6%. No DeFindex row is above 60% of a mainnet limit when applied.
- **A full flatten in one `unwind`** (buy-back, Repay, Release), on each hop type: at most 13.7% of instructions, 25.8% of memory, 32.2% of events and 54.7% of the allowance.
- **Call counts.** One DeFindex rescue calls the adapter's `balance` twice and its `withdraw` once, and those value the vault three times (`convert_to_assets`) beside the one vault `withdraw`. A rebalance `Unwind` calls `balance` once and `withdraw` once, and values the vault twice.
- **Not every shape that the contract allows fits.** A plan holds up to 8 actions (`run` (`execution.rs:474`)) and a swap up to 15 routes of 4 hops (section 11). Each further one-hop route adds between 1.4 and 4.0 MB to the simulation's memory use, depending on the venue. The contract keeps these bounds, and the keeper bounds every plan by simulating it (D9-03).

Two facts about the figures:

- The memory charged to a transaction is a few percent higher when it is applied than the figure that its simulation reports for it. A shape near the memory limit can pass simulation and fail when applied.
- The event figure of a simulation leaves out the return value, which the limit counts. The applied figure is the one to cite for events.

**The events added in release 2, measured.** Request 9 adds 660 B of events to a Repay: the pool's own event, 128 B, and the vault's type-9 `position` event, 532 B. An adapter `deposit` or `withdraw` event is 184 B and its `harvest` event 232 B; the adapter's `bind` event is 120 B and its `upgrade` event 124 B.

**The rule for a new event.** An event added to an `execute`, an `unwind`, a withdraw, a deposit or a call of the adapter is measured with the harness `tools/d7-01-harness/` on the build that adds it. The measurement reports every resource, because the mainnet limit that comes closest differs by path.

## 6. Target v2

Built in D7-07 (contract) and D9-02 (quant mirror). Both run the fixture of section 6.9.

### 6.1 Fields

**Decided** (Q23, P5): one target format, a signed XLM weight, no collateral field.

Target v2 has the twelve fields of target v1: `Target` (`types.rs:144-157`). One type changes.

| Field | Type | Meaning |
| --- | --- | --- |
| `network` | `BytesN<32>` | Network id |
| `vault` | `Address` | The vault |
| `epoch` | `u64` | Above the epoch of the stored target. When no target is stored, at first or after a removal (section 4.3), any epoch is accepted: `publish_target` (`execution.rs:653-656`) |
| `expiry` | `u64` | Between now and now plus 86,400 seconds: `validate_target` (`execution.rs:72-73`) |
| `model`, `dataset` | `BytesN<32>` | Hashes of the model and of its data |
| `holdings` | `BytesN<32>` | Hash of the vault's raw balances and pool positions at publication: `holdings_hash` (`execution.rs:40-50`) |
| `assets` | `Vec<Address>` | The configured assets, in the configured order |
| `weights` | `Vec<i32>` (was `Vec<u32>`) | One net weight per asset, in basis points of equity |
| `yield_bps` | `u32` | Share of the residual to supply to Blend for yield, at most 1,000 |
| `equity`, `supply` | `i128` | Equity and fee-adjusted share supply at publication |

### 6.2 What a weight means

A weight is the asset's net position as a share of equity: spot plus Blend supply plus Blend collateral, less Blend debt, valued at the vault's marks. This is what the distance measures: `distance` (`execution.rs:165-168`).

The XLM weight keeps its 250 bps buffer, as in target v1. With an XLM weight `x`:

- `x − 250` is the trend exposure when `x` is at least 250.
- `250 − x` is the short notional when `x` is below 250. With the 250 bps buffer held in spot, the vault owes that notional as XLM debt.

The spot floors do not change: an execute may not lower the spot value of USDC or of XLM below the smaller of its value before and 2.5% of equity: `execute` (`execution.rs:714-729`). The spot floors are checks of `execute` only; an `unwind` has none (section 10.2).

### 6.3 Weight rules

The checks that bind a target to the vault, the network, the time, the equity, the supply and the holdings are unchanged: `validate_target` (`execution.rs:70-96`). The weight rules are these. A breach reverts with `Target`. The identifiers are those of the fixture.

| Rule | Asset kind | Rule in v2 | In v1 |
| --- | --- | --- | --- |
| `W-XLM` | Xlm | With `borrowing` on: `250 − max_debt_bps ≤ x ≤ 4,000`. With it off: `250 ≤ x ≤ 4,000` | `250 ≤ x ≤ 4,000` |
| `W-RISK` | Risk | `0 ≤ w ≤ 4,000` | `w ≤ 4,000`, unsigned |
| `W-RESERVE` | Reserve | `w ≥ 0` | Unsigned |
| `W-REWARD` | Reward | `w = 0` | Same |
| `W-SUM` | All | The weights sum to 10,000; the sum is taken in 64 bits | Same |
| `W-USDC` | Settlement | `w ≥ 250`, and `w − 250 ≥ floor(R × yield_bps / 10,000)`, with `R` as in section 6.4 | `w ≥ 250` and `w − 250 = floor(R × yield_bps / 10,000)` |
| `W-YIELD-CAP` | — | `yield_bps ≤ 1,000` | Same |
| `W-YIELD-POOL` | — | `yield_bps > 0` needs a pool that lists USDC | Same |
| No rule | All | A single weight may exceed 10,000 | Any weight above 10,000 is refused |

The rules are checked by `validate_target` (`execution.rs:97-125`).

**Decided** (A115, Q23): only XLM can be short. `W-RISK` and `W-RESERVE` refuse a negative weight for any other asset.

**Settled here (S2).** The lower bound of `W-XLM` is the lowest weight whose short notional fits under the debt bound while the vault holds its XLM buffer. A lower weight could never be reached, because the position check refuses debt above `max_debt_bps` of equity: `check_positions` (`execution.rs:578-580`).

`W-XLM` is the same whether or not XLM is a pool asset. A target with a negative XLM weight on a vault whose pool does not list XLM is accepted at publication and can never be reached, because a Borrow must name a pool asset (section 6.7).

**The floor of the USDC weight is its own check.** `W-USDC` states `w ≥ 250`, as v1 did. The second part of the rule does not give it: with `R` negative and `yield_bps` above zero, the floor of the negative product is below zero, and a USDC weight of 249 with no Reserve weight would pass. With the floor stated, `R` is never negative, because no Reserve weight is negative (`W-RESERVE`). The text and an implementation then cannot differ on how a negative product is rounded. The contract checks both parts: `validate_target` (`execution.rs:103-121`).

**A single weight may exceed 10,000.** With a short the weights still sum to 10,000 while the XLM weight is negative, so the USDC weight or a Reserve weight can be above 10,000: an XLM weight of −2,750 with no Risk weight leaves 12,750 for USDC and the reserve. Target v1 refused any single weight above 10,000; that refusal would refuse targets that the rules above accept, and target v2 has none. The weights are summed in 64 bits, so no set of 32-bit weights overflows the sum, and the sum must be 10,000. Every weight stays bounded: from below by its own rule, and from above by the sum rule and the lower bound of `W-XLM`, at 14,750 for the largest `max_debt_bps` that section 4.2 allows. The contract's suite publishes a target with a Reserve weight of 14,500 and refuses a set of weights whose sum is beyond 32 bits: `only_xlm_can_be_short_and_each_weight_bound_holds_at_its_edge` (`target_tests.rs:356-415`).

### 6.4 Residual and yield limit

**Decided** (A42, A118; D7-07): the yield cap stays, and USTRY stays the residual reserve.

The residual `R` is what is neither trend exposure nor a 250 bps floor:

`R = (sum of Reserve weights) + (USDC weight) − 250`

By the sum rule and with one XLM asset, this equals `9,500 − (sum of Risk weights) − (x − 250)`, the expression of the yield limit of target v1. With a short, `x − 250` is negative and the residual grows by the short notional: the proceeds of the short sale are cash.

**Settled here (S3).** The vault holds at most one Xlm asset (`validate`, section 4.2). The target check and the yield limit both compute `R` from the Reserve and Settlement weights: `residual` (`execution.rs:127-136`). The v1 expression, in unsigned arithmetic, cannot hold a negative trend.

The yield limit is unchanged in value:

`yield_limit = floor(equity × R × yield_bps / 100,000,000)`

It is the largest USDC supply to Blend that the target allows: `yield_limit` (`execution.rs:137-146`). The rule of A112 is unchanged, `check_positions` (`execution.rs:563-576`): an execute with a Supply may not end above the limit, and one without may end at most `max_slippage_bps` of the limit above it, unless it only withdraws.

### 6.5 The USDC weight, and why no new field is needed

This is the detail that Q18 leaves to this document.

**The problem.** In target v1 the USDC weight is fully determined: 250 bps plus the yield share, by the equality of its `W-USDC` (section 6.3). Spot USDC is therefore always targeted at exactly 250 bps. The revision needs more USDC than that, for three uses:

1. the keeper's buffer of spot USDC for exits (Q18);
2. the collateral of a short, which is USDC in Blend (Q23);
3. the proceeds of the short sale, which stay as spot USDC (A117).

The second and third are not optional. Under the equality, the sale of borrowed XLM for USDC would close the XLM gap and open an equal USDC gap, so the distance would not fall and the execute would revert: `execute` (`execution.rs:711-713`). The collateral could come only out of the 250 bps of spot USDC, which the spot floor refuses: `execute` (`execution.rs:714-729`). No short can be opened while the equality stands.

**Settled here (S1).** Target v2 adds no field. The equality becomes a lower bound, rule `W-USDC`: the USDC weight must cover the floor and the yield share, and may exceed them. The excess is free USDC. It is held as spot (buffer, proceeds) or as Blend collateral; the Reserve weight is lower by the same amount.

**Why this is enough.** The yield supply already has its own field, `yield_bps`. The yield limit is computed from it and from the residual, and never from how the residual is split between USTRY and USDC: `yield_limit` (`execution.rs:137-146`). The only place that tied the USDC weight to `yield_bps` was the equality. Loosening it frees the buffer and leaves the yield cap exactly where A42 set it: for the same Risk and XLM weights, the limit is the same number as in v1.

**What free USDC can do.** It adds no new path for funds. It can sit as spot; it can go to Blend supply only up to the yield limit; it can go to Blend collateral only while there is debt and only up to the health ceiling (section 6.7).

**Rejected: a separate yield-supply field.** A field such as a supply weight, with the USDC weight left free, would also work. It was rejected because it would state the supply twice (once as a share of equity, once through `yield_bps` and the residual), would need a new check to restate the 10% cap, and would change the wire layout for no gain.

**Rejected: keep the equality and let the keeper under-supply.** The buffer would be capped at 10% of the residual, every unit of buffer would be a unit not supplied, and a permanent distance would remain. It also cannot carry collateral or proceeds, for the reason given above.

### 6.6 Distance

Unchanged in form, `distance` (`execution.rs:157-176`): the sum over the assets of the absolute difference between net value and desired value, plus the absolute difference between the USDC supply and the yield limit. An execute must lower it: `execute` (`execution.rs:711-713`).

**Settled here (S4).** The desired value of a negative weight is `−floor(equity × |w| / 10,000)`: the magnitude is rounded down, so the value is rounded toward zero. The helper refuses a negative operand, `mul_div` (`math.rs:30-32`), so the sign is handled outside it: `desired` (`execution.rs:147-155`). The fixture holds the desired values of each vector.

Two consequences, both from the form of the distance:

- Collateral and Release move USDC between spot and collateral, and Borrow and Repay move XLM between spot and debt. By the form of the distance, none of them changes a net value by more than a rounding remainder, so none of them is what brings the holdings to the target. The remainder exists: a release burns pool tokens rounded up, so the USDC that the vault counts falls by it. An execute that opens or closes a short therefore pairs them with the swap that does, as the shapes of section 10.1 do: Collateral, Borrow, Swap to open; Swap, Repay, Release to close.
- Raising spot USDC ahead of a short, by selling reserve into USDC, does lower the distance when the target's USDC weight asks for it. Collateral can be funded that way over several executes before the short opens.

**No rule refuses a plan whose only legs are Collateral or Release.** Such a leg moves USDC between spot and collateral and changes no net position; the distance changes only by rounding (the pool converts the amount to its own units and the vault values them back, each rounded). `execute` needs the distance to fall. When the vault holds less USDC than its target asks, a rounding loss can only raise the distance and such a plan never passes. When it holds more, the plan passes or is refused with `Target` on one unit of rounding. No test, plan or procedure may rest on either outcome. A plan that passes this way still meets every position check of section 6.7. Leftover collateral is released with `unwind`, which accepts a Release alone (section 10.2).

### 6.7 Position checks on the state an execute leaves

**Decided** (Q23, confirmed by A163). All of these run once, after the last leg: `check_positions` (`execution.rs:533-594`), called by `execute` (`execution.rs:739-748`). They are checks on the state that the execute leaves, not on each leg. An execute opens a short with the legs Collateral, Borrow, Swap in that order, and when the Collateral leg runs there is no debt yet: checked leg by leg, that leg would be refused and no short could open in one execute.

| Check | Rule | Baseline |
| --- | --- | --- |
| Per-asset cap | The gross value (spot, supply and collateral) of each Risk and XLM asset is at most 40% of equity, with `borrowing` on or off | Applied only with `borrowing` off |
| Supply | Only USDC may be supplied | Same |
| Debt bound | Debt, on the vault's marks, is at most `max_debt_bps` of equity | Same |
| Health floor | While there is debt, health is at least `min_health_bps` | Same |
| Collateral needs debt (new) | If the plan holds a Collateral action, the pool position has debt | — |
| Health ceiling (new) | If the plan holds a Collateral action, health is at most `max_health_bps` | — |
| Yield cap | As section 6.4 | Same |

A breach of any of them reverts with `Limit`.

There is no gross cap: total exposure is bounded by the per-asset caps and the debt bound (Q23).

**Settled here (S11).** Health is the quotient that the floor check uses: risk-weighted collateral times 10,000, divided by risk-weighted debt, rounded down, on the pool's own oracle: `priced_health` (`blend.rs:159-171`); `check_positions` (`execution.rs:583-585`). The two new checks run when the plan holds at least one Collateral action. Collateral left without debt by an execute that adds none, for example between a Repay and a later Release, is not refused; the keeper releases it with `unwind`.

Health is read from the pool once in an execute, after the last leg, and the one value serves the floor and the ceiling: `check_positions` (`execution.rs:583-593`). The ceiling adds no pool read, and the open and close figures of section 10.1 include it. Health is the floored quotient, so a health below `max_health_bps + 1` passes the ceiling. "The pool position has debt" means risk-weighted debt above zero in that read. While debt is open, the pool oracle's prices must pass the age rule of section 5.2 (`Pricing`).

Checks run on each leg, because they concern the leg itself:

- **Decided** (Q23, P5 for the opening rule; A180 for the reducing legs). Every Blend leg names a pool asset. A leg that opens or adds names one asset: a Supply and a Collateral name USDC; a Borrow names the XLM asset. A leg that reduces may name any pool asset: a Withdraw, a Release and a Repay. (Release 1 accepted any pool asset on every leg but a Supply. Debt that it left in another asset can be repaid, and collateral that it left in another asset can be released by `execute`, or by an `unwind` that also reduces a debt or a supply or raises spot USDC: the release alone is not a reduction that `unwind` counts, section 10.2.) Anything else reverts with `Invalid`: `pool_action` (`execution.rs:308-320`).
- With `borrowing` off, a Collateral, a Release and a Borrow revert with `BorrowingDisabled`, and that check runs before the rule on the asset of an opening leg: `pool_action` (`execution.rs:311-313`).
- Unchanged: each leg is at most `max_leg_bps` of equity: `run` (`execution.rs:525-527`).

**A fact for the limits.** Every leg counts toward the turnover window at its full value, Blend legs included: `run` (`execution.rs:520-528`). Opening a short therefore uses turnover equal to the collateral posted, plus the amount borrowed, plus the amount sold. The turnover and leg limits of limits-v1 were derived from swap statistics; D7-31, D9-06 and D8-09 size them with this in view. Section 10.1 gives the measured turnover of one slice.

**Debt is not tied to the target.** The distance counts net positions, and a Borrow, a Repay, a Collateral or a Release changes none: borrowed XLM held as spot is debt and spot of the same asset. Such legs pass together with any swap that lowers the distance. The executor can therefore hold debt up to `max_debt_bps` of equity whatever the target's XLM weight; what bounds it is the debt bound, the health floor and ceiling, the 40% cap, `max_leg_bps` and the turnover window. The cost to the vault is the borrow interest. The monitor compares the pool debt with the short of the published target (A182).

The shapes these checks assume, and the one pool call for each Blend leg, are settled (section 10.1).

### 6.8 Wire encoding and hash

**Settled here (S5).** The target hash is the SHA-256 of the Soroban XDR of the tuple `(Symbol("target_v2"), Target)`: `hash_target` (`execution.rs:34-38`); the quant encoder mirrors it. Target v1 used the tag `target_v1`.

The encoding is that of `to_xdr` on the pinned SDK:

- The tuple is an `ScVal` vector of two elements: the tag as a symbol, then the target.
- The target is an `ScVal` map. Each key is the field name as a symbol. The entries are in ascending order of the key: `assets`, `dataset`, `epoch`, `equity`, `expiry`, `holdings`, `model`, `network`, `supply`, `vault`, `weights`, `yield_bps`.
- Every integer is big-endian. A vector or a map is its type tag, a presence flag of 1, the element count, then the elements.

| Field type | `ScVal` type and tag | Body |
| --- | --- | --- |
| `BytesN<32>` | Bytes, 13 | Length 32, then the 32 bytes |
| `Address` (contract) | Address, 18 | Address type 1, then the 32-byte contract id |
| `u64` | U64, 5 | 8 bytes |
| `u32` | U32, 3 | 4 bytes |
| `i32` (each weight) | I32, 4 | 4 bytes, two's complement |
| `i128` | I128, 10 | 16 bytes, two's complement, high half first |
| `Symbol` | Symbol, 15 | Length, the ASCII bytes, zero padding to a multiple of 4 |

The tagged value that is hashed, `(Symbol("target_v2"), Target)`, is 728 bytes for four assets. The only differences from v1 are the tag and the type of each weight (tag 4 in place of tag 3).

### 6.9 The shared fixture

The fixture is [`fixtures/d7-target-v2.json`](../fixtures/d7-target-v2.json). The contract's tests (`target_tests.rs`) and the mirror test of D9-02 both read it. It holds:

- `context`: four synthetic assets in canonical order (Risk, Settlement, Reserve, Xlm, so that the order of kinds is not the order of the rules), `borrowing` on, `max_debt_bps` 3,000, and a pool that lists USDC and XLM.
- `vectors`: seven accepted targets. Each has the target, its XDR in base64, its SHA-256, and the derived values of this section under `expect`: the residual, the yield share, the free USDC, the short notional, the yield limit and the desired value of each asset.
- `rejections`: eleven weight sets that the target check refuses. Each breaks exactly one rule of section 6.3, named in `rule`. No rejection names `W-REWARD`, because the context has no Reward asset, and no accepted vector has a single weight above 10,000. The contract's own suite tests both: `a_reward_weight_other_than_zero_is_refused` (`target_tests.rs:296-318`) and `only_xlm_can_be_short_and_each_weight_bound_holds_at_its_edge` (`target_tests.rs:356-362`); D9-02 tests them in its own suite.

| Accepted vector | What it shows |
| --- | --- |
| `long_floor_only` | Long only, USDC at its floor |
| `long_yield_at_cap` | The one USDC weight that v1 accepted for these weights |
| `long_with_buffer` | 500 bps of free USDC, with the same yield limit as the vector before |
| `flat_xlm` | XLM at its buffer |
| `short_against_buffer` | An XLM weight between 0 and 250 |
| `net_short` | A negative XLM weight with a yield supply |
| `short_at_debt_bound` | The lowest XLM weight that the context accepts |

**How it was checked.** Four encoders agree on every accepted vector: the primitives of the quant encoder, extended only by the signed weight and the new tag; the `stellar-sdk` XDR builders; the Stellar CLI, which decodes the bytes back to the same values; and the contract's own `to_xdr`. The contract's fixture test compares the bytes of each vector with its `xdr`, their length with 728, and the vault's `target_hash` with its `sha256`: `the_fixture_vectors_encode_byte_for_byte_and_hash_as_the_vault_hashes_them` (`target_tests.rs:199-228`). The quant encoder was first run on the v1 fixture and reproduced its hash.

The fixture binds a target's bytes and weight rules. The checks that depend on the vault's live state (equity and supply drift, the holdings hash, the expiry) are tested by D7-07 and D9-02 in their own suites, as they are for v1.

## 7. Upgrade, lock, migration and configuration call

D7-03 (vault and pricing), D7-28 (configuration call) and D7-11 (adapter) are built. The names and signatures below are those of release 2, for the vault, the pricing contract and the adapter.

### 7.1 `upgrade`

**Decided** (P2, T3-Q1).

- `upgrade(new_wasm_hash: BytesN<32>)` is the only place in the contract that changes the executable.
- It requires the admin's authorization. The admin is the address in `Config.admin`; no address is written in code. As built, the address is read by its field name, without decoding `Config` (section 4.2): `admin` (`storage.rs:32-39`).
- There is no delay and no second key.
- It reverts with `Locked` once the lock is set.
- It publishes the `upgrade` event.
- As built: it runs whatever the stored schema version is, so that a second upgrade can roll back a release whose migration fails or is never sent (`upgrade` (`upgrade.rs:70-81`); test `an_upgrade_without_its_migration_is_rolled_back_by_a_second_upgrade` (`upgrade_tests.rs:752`)).

The executable is replaced by `env.deployer().update_current_contract(ContractExecutable::Wasm(hash))`. The new WASM must already be uploaded, and the contract's address does not change (stellar-docs, "Upgrading Wasm bytecode for a deployed contract"). As built and tested on `soroban-sdk` 29.0.1: the call is the one above, instance and persistent storage are equal entry for entry before and after it, and the constructor does not run again (test `the_sdk_update_call_replaces_the_executable_keeps_storage_and_does_not_run_the_constructor_again` (`upgrade_tests.rs:203`)).

Every release before the lock keeps a working `upgrade` and `lock`. A release that lost them could not be fixed.

**A condition at deployment.** The same SDK call also accepts an executable that is an external reference in place of a WASM hash (protocol 28, CAP-85: stellar-docs, "Software Versions"; the source of `soroban-sdk` 29.0.1, src/deploy.rs, lines 301-325). A contract that runs from a reference runs whatever code the owner of the reference sets, without any call of the contract. `upgrade` only ever passes a WASM hash, and the built vault, pricing and adapter WASM do not import the host functions that a reference needs, so no call of any of the three contracts can move it onto a reference (one test of the same name in each contract: `the_only_executable_change_is_the_wasm_update_inside_upgrade` (`upgrade_tests.rs:1028`), `the_only_executable_change_is_the_wasm_update_inside_upgrade` (`pricing/tests.rs:965`), `the_only_executable_change_is_the_wasm_update_inside_upgrade` (`adapter/tests.rs:692`)). A contract cannot check how its own instance was created. What this section and section 7.3 say therefore holds for an instance created from a WASM hash, and the deployment runbook, the lock runbook and the monitor check that each instance's executable is a hash and not a reference (D7-26, D7-32, D9-07).

### 7.2 Migration

**Decided** (P2, T3-Q4).

- A migration is gated on the schema version and is idempotent: a second run is a no-op.
- It requires the admin's authorization and reverts with `Locked` once the lock is set.
- Between an upgrade and its migration, no other entry point runs on the old layout.
- It publishes the `migrate` event.

**As built:**

- **The schema gate.** Every entry point and view except `upgrade`, `migrate`, `locked`, `schema_version` and `authority` reverts with `Schema` while the stored schema version differs from the code's: `ready` (`storage.rs:70-75`). Section 7.5 says why `authority` can answer outside the gate. The other way to keep entry points off the old layout, an upgrade and its migration in one transaction, would need a helper contract, because a transaction carries one contract call. The gate needs none, and it also covers a migration that fails or is never sent.
- `migrate(config: Config)` takes a whole `Config`. The caller sends the stored configuration with listed values changed; a difference in any value outside the list is refused. `config()` is behind the gate, so the caller reads it before the upgrade.
- On storage of schema 1, `migrate` converts. It reads the stored `Config` as a map, adds `aqua_pools` and `max_health_bps` with the values of the argument, removes the stored target without decoding it, writes the converted `Config`, and then writes `config` under the same rules as `configure`. So the two new fields are set by the argument alone, and every other value may change only as the list below allows.
- It may change `assets`, `pool` and `pool_assets` in the same call, under the refusals below (A185).
- It sets the stored schema to 2 and publishes `configure`, then `migrate` with `(1, 2)` (section 5.1). `migrate` (`upgrade.rs:92-128`); tests `a_converting_migration_from_schema_1_may_change_assets_pool_or_pool_assets_where_no_holding_stands_in_the_way` (`upgrade_tests.rs:1066`) and `a_converting_migration_from_schema_1_refuses_a_change_of_assets_pool_or_pool_assets_that_a_holding_stands_in_the_way_of` (`upgrade_tests.rs:1138`).
- With the two versions equal, it does nothing and publishes nothing. It still requires the admin and still reverts after the lock.
- With the stored version ahead of the code's, it reverts with `Schema`. Only `upgrade` runs on such storage.

What a migration may write is a closed list.

| May write | May never write |
| --- | --- |
| The numeric limits: `max_price_age`, `max_slippage_bps`, `max_leg_bps`, `max_turnover_bps`, `max_loss_bps`, `cooldown` | `usdc` |
| The short switch and bounds: `borrowing`, `max_debt_bps`, `min_health_bps`, `max_health_bps` | Balances and allowances |
| `oracle`, `router`, `route_contracts`, `aqua_pools`, `pool`, `pool_assets` | Share supply |
| The asset list | Fee accounting: `high_water`, `last_fee`, the two dust values |
| | Roles and fee terms, which change only through the timelock |

Refusals, each with `Invalid`:

- A value outside the bounds of section 4.2. So an asset named by an `aqua_pools` entry cannot be removed unless the entry goes in the same call.
- Any difference in `usdc`, `admin`, `executor`, `guardian` or `fees`.
- The switch of `borrowing` from on to off while the vault's position in the pool holds collateral or debt (A177). With `borrowing` off a release and the health read are refused, so the switch would close exits (section 9.1).
- When `assets`, `pool` or `pool_assets` changes: the removal of an asset of which the vault holds any spot balance; a change of `pool`, or the removal of an asset from `pool_assets`, while the vault has supply, collateral or debt in it.

The checks are in `rewrite` (`upgrade.rs:13-64`), the one writer of `configure` and `migrate`. An unclaimed Blend reward is not a position, so it does not block a migration or a configuration call (test `a_pending_reward_does_not_block_configure_or_migrate` (`configure_tests.rs:525`)). Section 7.4 states a property of the refusal of a held spot balance.

A layout conversion is not a write of this list: re-encoding the same values in a new shape, adding a new field with its value, and removing the stored target (section 4.3) are how a shape change ships (P3). Two effects of a migration and of a configuration call are not writes of the list either: the removal of the stored target when one of the five values of section 4.3 changes (S6; `rewrite` (`upgrade.rs:46-53`)) and the raise of `State.version` (S7). Both follow from the write itself, because without them a target or a plan built for the old configuration would run against the new one. The tests `migrate_refuses_every_write_outside_the_list_and_the_removal_of_a_held_asset_or_an_open_pool` (`configure_tests.rs:764`), `migrate_writes_only_the_listed_values_and_a_second_migration_is_a_no_op` (`configure_tests.rs:718`) and `configure_writes_only_the_configuration_and_the_state_version` (`configure_tests.rs:568`) check the refusals and that every other stored value is equal before and after.

### 7.3 `lock`

**Decided** (P2, T3-Q2, DT-3).

- `lock()` requires the admin's authorization and takes effect at once.
- It sets a flag that no entry point clears. The lock is permanent.
- After it, `upgrade`, the migration and the configuration call revert with `Locked`.
- After it, the timelocked fee change, role change and Resume keep working. This needs no code: they do not pass through the locked paths (`announce` (`governance.rs:21-59`), `apply_change` (`governance.rs:71-116`)).
- It publishes the `lock` event, with the data `true`.
- As built: a second `lock` reverts with `Locked`, and `lock` reverts with `Schema` while a migration is pending, because a lock set in that window would leave the vault unusable for good (`lock` (`upgrade.rs:82-91`); test `lock_is_refused_while_a_migration_is_pending` (`configure_tests.rs:793`)).
- `lock` decodes the whole `Config` (it runs behind the schema gate) and changes no value: every value of `Config` stays as it is at that moment, for good. The admin reads and checks the whole `Config` before it locks.

The lock covers every change of executable, because the only call site is inside `upgrade`; section 7.1 gives the condition at deployment on which this rests.

**The vault's lock does not cover the pricing contract.** The vault does not read whether its pricing contract is locked, and its own `lock` does not check it. A locked vault whose pricing contract is not locked still has an NAV that the pricing authority can change by an upgrade (section 7.6). The lock runbook therefore locks both contracts in one step (D7-32); [operations](operations.md) states that the provider is locked by its own `lock`. A holder reads `locked()` on each of the two contracts.

### 7.4 Configuration call

**Decided** (T3-Q13). Built in D7-28.

- One direct call by the admin, with no delay.
- It writes values of the same list as a migration (section 7.2), within the same bounds, and with the same refusals.
- It reverts with `Locked` once the lock is set.
- It publishes the `configure` event.
- As built: `configure(config: Config)` takes a whole `Config`, as `migrate` does, and the two share one writer. It reverts with `Schema` while a migration is pending (`configure` (`upgrade.rs:129-136`)).
- It is the path of limits-v2 (D7-30) and of any revised limit before the lock.

The on-chain values are an outer envelope. The operating limits live in the keeper and stay changeable after the lock.

**Settled here (S7).** Every configuration call and every migration that writes raises `State.version`, as `apply_change` does (`rewrite` (`upgrade.rs:55-60`); `apply_change` (`governance.rs:105-110`)). A plan built under the old configuration then reverts with `Replay` (`execute` (`execution.rs:679-681`)) and the keeper rebuilds it. A change of one of the five values of section 4.3 also removes the stored target. Section 7.2 says why neither effect is a write of the list.

**A debt bound below the open debt.** `configure` accepts a `max_debt_bps` below the debt that is open, 0 included. From then on every exit is refused with `Liquidity` and `max_withdraw` returns 0 (section 9.2) until the executor has reduced the debt. A change of `max_debt_bps` removes the stored target (section 4.3), so `execute` reverts with `Target` until a new one is published, and then with `Limit` while the debt it leaves is above the bound; `unwind` and `repay` are not refused.

**A property of the held-asset refusal.** The removal of an asset is refused on any spot balance that is not zero (`rewrite` (`upgrade.rs:36`)). Anyone can send one unit of a listed token to the vault. From then on the configuration call, and a migration, refuse to remove that asset. Before the lock, the way around it is an upgrade to a release that handles that balance. After the lock the asset list cannot change in any case.

### 7.5 Views

**Decided** (P2). Three views, on the vault and on the pricing contract:

| View | Returns |
| --- | --- |
| `locked()` | Whether the lock is set |
| `schema_version()` | The stored schema version |
| `authority()` | The address that may upgrade: on the vault, `Config.admin`; on the pricing contract, its stored authority |

As built:

- `locked()`, `schema_version()` and `authority()` answer whatever the stored schema version is, on both contracts.
- The vault's `authority()` reads the admin by its field name (section 4.2): `authority` (`upgrade.rs:143-146`). The pricing contract's reads the authority's own key: `authority` (`pricing/lib.rs:203-205`).

The adapter reads the vault's `authority()` and `locked()` (section 12.4), so its `bind` and `upgrade` run while a vault migration is pending (test `the_adapter_works_across_a_vault_upgrade` (`adapter/tests.rs:758`)). The monitor and the Builder's status panel read all three (D9-07, D7-24).

### 7.6 Pricing contract

**Decided** (DT-11, T3-Q3, DT-28; confirmed by A163).

- The pricing contract stores the cold wallet's address, supplied at its construction, and its own lock flag. It holds no reference to the vault (`Key` (`pricing/types.rs:75-82`), `Config` (`pricing/types.rs:54-59`)).
- It has its own `upgrade`, `lock` and views, with the rules of sections 7.1, 7.3 and 7.5 under that stored address.
- Its lock is called in the same step as the vault's (D7-32), because whoever can replace the pricing code sets the vault's NAV.
- Its migration may write the source mappings and the stored authority address. It may never write `usdc`, and it refuses every other write. The test `migration_rewrites_the_source_mappings_and_refuses_usdc_and_every_other_write` (`pricing/tests.rs:865`) checks that the migration rewrites the source mappings and refuses a write to `usdc`.
- It has no configuration call.
- No function replaces the stored authority. A multisig is added to the same account, so the address stays (DT-13). A move to another wallet before the lock is made by a pricing upgrade whose migration writes the new address. The `migrate` of release 2 writes the configuration only, not the authority (`migrate` (`pricing/lib.rs:171-196`)).

A move of the vault's admin by the timelocked role change does not move the pricing authority: the old admin key keeps the pricing contract's `upgrade`, `migrate` and `lock`. [Operations](operations.md#11-role-rotation) states it.

**What the authority can do until the pricing lock.** The source mappings set the marks, and the marks set NAV. Until the pricing contract is locked, its authority can therefore change how every asset is priced, by an upgrade and its migration. DT-11 and T3-Q4 do not say what a pricing migration may write; the list above is confirmed by A163, and DT-28 added the authority address to it. The vault does not check that its pricing contract is locked (section 7.3).

**As built:**

- `__constructor(c, authority)` stores the address it is given and asks for no authorization (`__constructor` (`pricing/lib.rs:97-104`)). Only that address can upgrade, so a wrong address at construction cannot be corrected.
- `migrate(c: Config)` takes a whole configuration. After the lock it returns `Locked`. With the stored schema version behind the code's, it checks `c`: for a `c` that fails the constructor's checks it returns the error of those checks, `Config`, or `Invocation` or `Identity` from the check of a feed's base, decimals and resolution (`validate` (`pricing/lib.rs:48-84`), `identity` (`pricing/sources.rs:23-40`)), and for a change of `usdc` it returns `Config`; else it stores `c` and the version and publishes `migrate`. With the two versions equal it does nothing and does not check `c`; with the stored version ahead it returns `Schema` (`migrate` (`pricing/lib.rs:171-196`)).
- `config`, `config_hash`, `diagnose` and `mark` return `Schema` while a migration is pending, so the vault's priced calls revert in that window (`config` (`pricing/lib.rs:13-16`); test `between_an_upgrade_and_its_migration_every_priced_call_refuses` (`pricing/tests.rs:808`)). `upgrade`, `migrate` and the three views are outside the gate: `migrate` reads the stored version itself (`migrate` (`pricing/lib.rs:176-183`)).
- `lock` returns `Locked` if the lock is already set and `Schema` while a migration is pending (`lock` (`pricing/lib.rs:157-170`)).
- The interface is eleven functions, and none replaces the authority (test `no_function_replaces_the_authority` (`pricing/tests.rs:934`)).

### 7.7 Adapter

**Decided** (T3-Q3, adapter). The adapter has an `upgrade` and stores neither authority nor lock. Section 12.4 gives the rule.

## 8. Fees

**Decided** (DT-23, DT-30, DT-3; confirmed by A163). Built in D7-03.

| Item | Value |
| --- | --- |
| `MAX_MANAGEMENT_BPS` | 300 (`MAX_MANAGEMENT_BPS` (`types.rs:10`)), against 200 at the baseline |
| `MAX_PERFORMANCE_BPS` | 3,000 (`MAX_PERFORMANCE_BPS` (`types.rs:11`)), against 2,000 at the baseline |
| Launch values | 200 and 2,000 bps, entered in the mainnet manifest (D7-22) |

- The fee arithmetic is unchanged from the baseline (`management` (`fees.rs:20-46`), `performance` (`fees.rs:49-78`)). The management fee accrues with time on the whole NAV. The performance fee is taken on the gain above a per-share high-water mark, with no hurdle. Both are paid to the recipient in new shares.
- A fee change goes through the timelock below. It can lower the fees, keep them, or raise them up to the ceilings.
- This holds before and after the lock. Before the lock only an upgrade can change the ceilings; after it nothing can.
- A fee change above either ceiling reverts with `Invalid` (`validate` (`fees.rs:9-16`)).

**The timelock.** A fee change, a role change and Resume are announced by the admin and applied after 34,560 ledgers (`ROLE_DELAY` (`types.rs:12`)).

- One change can be pending at a time: `announce` reverts with `Timelock` while one is pending (`announce` (`governance.rs:24-26`)).
- Only the guardian removes a pending change without applying it (`cancel` (`governance.rs:60-70`)).
- `apply_change` needs the admin, after 34,560 ledgers, and for a role change also the new holder's authorization (`apply_change` (`governance.rs:71-116`)).
- A fee change and Resume apply only with usable marks and positive equity (`Pricing`, `Insolvent`); a fee change also settles the fees first, so it reverts with `CatchUp` when they are more than a year behind. A role change needs none of these.

It follows that a role change announced to an address that never signs can be removed only by the guardian. If the guardian cannot sign either, no fee change, role change or Resume can be made from then on. Withdrawals and `unwind` keep working, and so do deposits and `execute` unless the vault is paused. Before the lock an upgrade can repair such a block; after the lock nothing can. **Decided** (A188): the design is kept.

## 9. Exits and NAV availability

### 9.1 Withdraw while short

**Decided** (A117, Q18, P6, A164). Built in D7-08.

A withdraw or a redeem of `a` USDC runs in this order (`exit` (`lib.rs:174-226`)):

1. Fees are settled and the shares are computed: `enter_flow` (`lib.rs:123-132`).
2. If spot USDC is below `a`: if spot USDC plus USDC collateral is below `a`, the call reverts with `Liquidity`, before any pool call; else the vault releases the difference from its USDC collateral in one pool request (type 3). A refusal of that request by the pool, for any reason, is `Liquidity`: `pool_action` (`execution.rs:399-403`).
3. The shares are burned and `a` is paid to the receiver.
4. If debt was open at the start, the vault checks the state it leaves: equity must be positive, debt on the vault's marks at most `max_debt_bps` of equity, and health on the pool's own oracle at least `min_health_bps`; else `Liquidity`. The health is read by `health` (`blend.rs:110-113`). The stricter limit decides.

What a withdraw never does:

- It does not swap.
- It does not repay or close any part of the short.
- It does not bring back idle Blend supply. The keeper does that with `recover_supply`.

The bound applies to every withdraw while debt is open, including one paid from spot alone: the payout lowers equity, so the debt ratio rises (A164). It holds for health as for the debt ratio: while health is below `min_health_bps`, every withdraw reverts, one paid from spot alone included, until the keeper has deleveraged.

With debt open an exit needs both the vault's marks and a usable pool oracle (section 5.2). With the pool's oracle unusable it reverts with `Pricing` at the health read of step 4, or with `Liquidity` if the pool has already refused the release of step 2; `max_withdraw` returns 0 (section 9.2).

With a liquidation auction open on the vault, the pool refuses every submit, so an exit that needs a release reverts with `Liquidity`; an exit paid from spot passes if step 4 holds. An exit never carries request 9: a withdraw does not act on the pool beyond a release. The auction goes when the executor sends a Repay (section 10.3), when it is filled, or when it is 500 ledgers old and anyone deletes it at the pool.

**Settled here (S10).** A withdraw that cannot be paid from spot plus releasable collateral, or that would breach the bound, reverts with `Liquidity`. **One exception** (A217): with `borrowing` off and a pool position open, an exit reverts with `BorrowingDisabled` instead when it needs a release (a Release request is refused with `borrowing` off), and, while debt is open, on every exit (the health read is refused). An exit above spot USDC plus USDC collateral still reverts with `Liquidity`, before any pool call. Release 2 cannot reach that state by its own calls: it refuses to switch `borrowing` off while collateral or debt is open (section 7.2). Only storage written by release 1 could hold it. While debt is open in that state, `execute` and `unwind` revert with `BorrowingDisabled` too, at their health read. The state is left by the executor's `repay`, which reads no health and is not refused with `borrowing` off, or by a `configure` that switches `borrowing` back on. `pool_action` (`execution.rs:311-313`); `priced_health` (`blend.rs:139-141`).

**Settled here (S14).** A collateral release inside a withdraw is not a plan leg: it does not count toward the turnover window and is not bounded by `max_leg_bps`.

**Measured** on release 2, applied (section 5.3 gives the limits and the simulation's memory allowance).

- **A withdraw while short fits, with the bound checked on every payout.** Paid from spot: 23,920,508 instructions (5.98%) and 6,819,496 B of memory (16.3%). With a collateral release in one pool request: 33,483,314 instructions (8.37%) and 8,881,428 B of memory (21.2%). They use 27.3% and 39.3% of the simulation's memory allowance (harness rows `withdraw-spot` and `withdraw-release`).
- **The DeFindex withdraw through the adapter fits**, with the DeFindex vault's fee at 0 (section 12.5): 53.8% of the simulation's memory allowance from spot (70 contract calls) and 65.9% with a release (86). The DeFindex rescue fits when the strategy's balance is inside the bound: 66.2% (85). Section 12.5 says what a rescue does above the bound.

### 9.2 `max_withdraw` and `max_redeem`

**Decided** (P6, A164, A183, A186, A187). `max_withdraw(owner)` returns the smallest of:

- the owner's claim;
- spot USDC plus the collateral that can be released;
- while debt is open, `equity − ceil(debt × 10,000 / max_debt_bps) − unit`: the most that can leave under the debt bound of section 9.1, step 4.

`max_withdraw_of` (`lib.rs:249-297`).

The collateral that can be released, in one request, is the smallest of (`releasable` (`blend.rs:184-252`)):

- the USDC collateral;
- with debt open, the amount that keeps health at `min_health_bps` and keeps the vault's collateral, weighted and priced as the pool's health counts it, at the pool's `min_collateral`, computed in the pool's own token units with the burn rounded up;
- the pool's USDC balance;
- when the USDC reserve has liabilities, `supply − ceil(liabilities × 10^7 / 9,999,999) − unit`, with the reserve's total supply and liabilities, because the pool refuses a withdrawal that takes the reserve's utilisation to 100%.

`unit` is `ceil(b_rate / 10^12)` of the USDC reserve (0 when no USDC collateral counts): a release burns pool tokens rounded up, which can take that much more than the amount released. It is subtracted under the debt bound and under the utilisation limit; the health and `min_collateral` limit is computed exactly.

Rules:

- It returns 0: for the vault's own address; when the marks cannot be used or equity is not positive; with debt open, when `max_debt_bps` is 0 or `borrowing` is off, when health is below `min_health_bps`, or when the pool's oracle cannot be used (section 5.2) (A183).
- Collateral counts only with `borrowing` on. With debt open and an auction open on the vault, no release counts. The vault reads the auction only when debt is open, a release counts and the owner's claim is above spot USDC.
- It can still revert: when a read of the pool fails or shows what section 9.3 refuses (`Invalid`, `ExternalClaim`); more than a year after the last fee settlement (`CatchUp`); when the call to the pool's oracle itself fails. A reader of the view treats a revert as 0 (A187).
- A withdraw of the returned amount passes in the same ledger state. Debt accrues every ledger: measured with the health floor binding, the returned amount fell by 18 to 20 units a ledger, and a withdraw of it passed only in the ledger in which it was read (harness row `max-withdraw-exact`). A client leaves a margin or reads and withdraws in one ledger.
- `max_redeem` is `max_withdraw` converted to shares, rounded down, at most the owner's balance: `max_redeem` (`lib.rs:498-507`).

**The lowest XLM weight (A186).** With the target's XLM weight at `250 − max_debt_bps` and debt at the bound, `max_withdraw` is 0 and no exit passes, whatever USDC the vault holds, until the executor repays: `at_the_lowest_xlm_weight_with_debt_at_the_bound_no_exit_passes_until_an_exempt_unwind_repays` (`blend_exit_tests.rs:706-821`). Above the bound's floor the room is equity less `debt × 10,000 / max_debt_bps`. The contract's bound is a limit, not the operating point: the keeper's target keeps a margin under it.

The pinned pool holds `min_collateral` in its configuration, in its oracle's base; the vault reads it from the pool on each call (`PoolConfig` (`blend.rs:4-12`)).

**Measured.** `max_withdraw` simulates at 20,985,465 instructions (5.25%) and 6,074,719 B of memory (14.5%) while short (harness row `max-withdraw`).

Above the bound, the Builder shows the maximum and the holder reports the failed withdraw to Etesia's service. The report is signed by the holder's wallet, and the service checks the signature and the amounts on chain before the keeper acts (A207); the keeper unwinds as A121 allows, and the holder retries. The format of the report belongs to the service's own documentation. The contract has no request call for this (T3-Q30; D9-04, D7-24).

### 9.3 NAV availability

**Decided** (Q19, Q20). Built in D7-09.

| Condition | Priced calls, the adapter's `balance` included |
| --- | --- |
| A mark is stale, missing, dated in the future or not positive | Revert with `Pricing`: `price` (`pricing.rs:29-48`). `max_deposit` and `max_mint` return 0 in this case and in the next, and `max_withdraw` and `max_redeem` return 0 (section 9.2) |
| Equity is not positive | The flows, the conversions and the previews revert with `Insolvent`: `positive_equity_of` (`pricing.rs:155-162`). `execute` and `unwind` revert with `Invalid`. `total_assets` returns the value, and `collect_fees` does not revert on it |
| The pool reports a position on a reserve outside `pool_assets` | Revert with `ExternalClaim`: `holdings` (`pricing.rs:104-114`) |
| The pool reports a negative position on a configured reserve | Revert with `Invalid`: `holdings` (`pricing.rs:94-101`) |
| A configured pool reserve's asset, decimals or scalar differ from the configured asset, or the reserve is not accrued to the current ledger | Revert with `Invalid`: `holdings` (`pricing.rs:83-91`) |
| More than a year has passed since the last fee settlement | Revert with `CatchUp`, until the executor's `checkpoint_fees`: `management` (`fees.rs:18-28`) |
| A BLND reward is pending | No revert. The Tranche 2 code reverted with `Rewards` |

- Unclaimed BLND is valued at zero.
- There is no Reward asset at launch. If emissions start, a Reward asset is added with `configure` before the lock; after the lock it cannot be added.
- No substitute value is ever returned for NAV. A revert costs nobody; a wrong share price is a loss for someone.

A115 asks for a `balance()` that does not revert. Q19 reads that as met once the avoidable revert, the reward one, is removed.

`redeem_in_kind` works only when the vault has no Blend supply, collateral or debt; else it reverts with `ExternalClaim`: `transferable` (`pricing.rs:163-172`). So it works only once the backend has closed every Blend position, the yield supply included.

## 10. Short mechanics, kill switch and liquidation backstop

### 10.1 Blend requests

Each Blend leg is its own pool call with one request, or two when a Repay carries the auction deletion of section 10.3: `pool_action` (`execution.rs:386-406`). The request types are 0 supply, 1 withdraw, 2 collateral, 3 release, 4 borrow, 5 repay, and 9, the deletion of the vault's liquidation auction, which only a Repay carries.

The decided shapes are:

| Shape | Legs, in order |
| --- | --- |
| Open a short | Collateral, Borrow, Swap of XLM for USDC |
| Close a short | Swap of USDC for XLM, Repay, Release |

A larger short opens and closes in slices, one execute per slice (D9-03).

**Measured** on release 2, applied (section 5.3 gives the limits and the simulation's memory allowance). Both shapes were measured on each of the four accepted hop types.

- **One pool call for each Blend leg stands.** An open or a close on one hop uses between 46.8M and 56.9M instructions (11.7% to 14.2%), between 10.5 MB and 11.5 MB of memory (24.9% to 27.5%) and between 4,320 and 5,172 B of events (26.4% to 31.6%), and between 47.9% and 53.5% of the simulation's memory allowance. Events are the highest share of a mainnet limit on a Soroswap, Aquarius or Comet hop; memory on a SushiSwap V3 hop.
- **Batching was measured on the prototype before the build and is not needed.** With adjacent Blend legs of a plan in one pool call, an open or a close saved between 2.02M and 2.16M instructions and between 493 and 500 KB of memory: about 0.5% of the instruction limit and 1.2% of the memory limit. It did not change the event size. The one batching in the design is the auction-deletion request of section 10.3.
- **The collateral-staging execute was not needed** and was not built: no shape failed. The contingencies of T3-P3 and the fallback of A115 are not needed on resource grounds.
- **The turnover of a slice.** Blend legs count toward turnover at full value (section 6.7). Opening one slice of 50 bps of equity, with collateral posted at twice the debt, measured on the prototype before the build, moved the turnover window by 2,014.63 USDC on an equity of about 100,000 USDC: the collateral (1,007.31) plus the borrow and the swap at the mark (503.66 each). Such a slice uses about 200 bps of the turnover window to open and as much to close.
- **Routes.** A swap split over the four venues uses 49.7% of the event limit on the open and 50.4% on the close, and 58.5% and 60.4% of the simulation's memory allowance. Each further one-hop route adds between 1.4 and 4.0 MB to the simulation's memory use, depending on the venue. The leg's bound of 15 routes of 4 hops (section 11) stays as it is: the keeper bounds a plan's routes by simulation (D9-03).

Section 6.6 states what happens to a plan whose only legs are Collateral or Release.

### 10.2 The `unwind` exemption

**Decided** (A119, A121, A178, Q21). Built in D7-10. `unwind` (`execution.rs:757-814`), `run` (`execution.rs:466-531`).

- `unwind` requires the executor's authorization (D7-04). It works while the vault is paused. It checks the nonce (`Replay`) and the deadline (`Expired`). `max_leg_bps` bounds each leg, and each swap keeps its slippage bound.
- It reads the pool's health before its legs run: `unwind` (`execution.rs:773`). While debt is open and the pool's oracle cannot be used (section 5.2), every `unwind` reverts with `Pricing`, the kill switch's included. The executor's `repay` reads no health and still passes, with XLM that the vault already holds.
- A Supply, a Collateral or a Borrow leg reverts with `Paused`, whether the vault is paused or not.
- No debt, collateral or supply of any asset may be larger after the call (`Limit`). The call must reduce a debt or a supply, or raise spot USDC (`Limit`).
- A swap either sells into USDC or is a **buy-back**: a swap whose output is an asset in which the vault has debt. A swap with any other output reverts with `Invalid`.
- While debt is above the bound or health below the floor after the call, the call must have lowered debt, lowered debt relative to equity, and not lowered health (`Limit`): `check_recovery` (`execution.rs:599-630`).

**The buy-back's bound (A178).** Per swap: the amount received is at most the shortfall plus `floor(shortfall × max_slippage_bps / 10,000)`, where the shortfall is the debt less the amount of that asset already held, at the time of the swap: `run` (`execution.rs:482-504`). Per call: the total bought of an asset is at most `repaid + floor(repaid × max_slippage_bps / 10,000) + 1`, where `repaid` is the fall of that asset's debt in the call; a buy-back in a call that repays none of that asset reverts with `Limit`: `unwind` (`execution.rs:789-796`). So a buy-back must be followed by its Repay in the same call, and what it leaves as spot is at most the tolerance.

**The exemption (A119, Q21).** A call counts toward the window's turnover and loss unless every leg is a buy-back, a Repay or a Release: `unwind` (`execution.rs:803-809`). An exempt call adds nothing to the counters and is not checked against them: `limits` (`execution.rs:439-464`). It has no cooldown and no spot floor in any case. Every `unwind`, exempt or not, advances the nonce and sets the ledger from which the cooldown of the next `execute` runs.

The backend may call `unwind` for four purposes: a withdraw above the bound, the kill switch, a health deleverage, and the wind-down of T3-P10.

The kill switch is two calls by two keys: the guardian's `pause`, then the executor's `unwind`. The guardian alone cannot flatten.

**What the exemption costs.** Each buy-back may receive XLM worth, at the marks, as little as `1 − max_slippage_bps / 10,000` of the USDC it pays: a loss of up to `max_slippage_bps` of the USDC paid. Exempt calls are outside the loss window, so the contract does not cap the sum over calls; a key that closes and re-opens the short repeatedly is bounded by the turnover window on each re-open (`execute`) and by the vault's spot USDC. The monitor alerts on every `unwind` event (A183).

**Measured.** A full flatten in one `unwind` (buy-back, Repay of all debt, Release of all collateral) fits on each of the four hop types: at most 13.7% of instructions, 25.8% of memory, 32.2% of events and 54.7% of the simulation's memory allowance (section 5.3). With an auction open and request 9 carried, measured on Soroswap and SushiSwap V3, the figures are the same within 0.1 point.

### 10.3 Liquidation backstop

**Decided** (Q22). Built in D7-10.

- When a liquidation auction is open on the vault's position, the pool's auction-deletion request goes together with a Repay, in the same pool call.
- There is no guardian path that trades. A123 is unchanged.
- The health-factor margin policy lives in the risk daemon, above the contract's `min_health_bps` (D9-06).

**Settled here (S12).** The request rides on the Repay path itself, so every executor call that sends a Repay carries it: `execute`, `unwind` and `repay`. It cannot live in `repay` alone: a buy-back in `unwind` must be followed by its Repay in the same call (section 10.2).

**As built.** The vault detects the open auction itself. Before a Repay it asks the pool for the vault's liquidation auction (`get_auction(0, vault)`, through a call that may fail); when the read succeeds, the submit carries request 9 (`DeleteLiquidationAuction`, amount 0) before the Repay: `pool_action` (`execution.rs:368-393`). The executor passes no argument for it. The vault then publishes the two `position` events of section 5.1.

The Blend facts here are as read in the source of the pinned Blend v2 pool:

- The request exists as Q22 assumes: request type 9, `DeleteLiquidationAuction`. It deletes the liquidation auction of the address the submit is made for.
- It can share a submit with a Repay. The pool runs its checks once, after all requests of the submit, and the submit then fails unless the health factor is at least 1.0000100. The XLM for the Repay must therefore be in the vault before the submit.
- The pool refuses request 9 while its status is 2 or above. The vault's submits then stay blocked until the auction is filled, or until it is 500 ledgers old and anyone deletes it through the pool's `del_auction`.
- While its auction exists, every other submit of the vault fails: a supply, a withdraw, a borrow, and a Repay sent alone.

While an auction is open, collateral cannot be released, so the buy-back needs spot USDC.

Exits do not carry request 9 (section 9.1). `max_withdraw` counts no release while an auction is open (section 9.2). When an auction lingers with health above the floor, the keeper sends a Repay (A187).

**Measured.** Request 9 adds 660 B of events (4.0% of the event limit), about 6.4M instructions and 1.8 MB of memory to a Repay.

## 11. Swap venues

**Decided** (A113, T3-Q9, DT-26). Built in D7-06. `swap` (`execution.rs:178-302`), `Hop` (`types.rs:200-208`).

- The vault's `Hop` has five variants: Soroswap, Aqua, Sushi, Phoenix and Comet. Four venues are accepted: Soroswap, Aquarius, SushiSwap V3 and Comet. The Tranche 2 code accepted Soroswap hops only.
- A Soroswap, SushiSwap V3 or Comet hop names its pool by address, and the address must be in `route_contracts` (`Unauthorized`). One list serves the three venues.
- An Aquarius hop has one to four steps (`Invalid`). Each step's pair of token list and pool hash must be an entry of `aqua_pools` (`Unauthorized`; section 11.1).
- A Phoenix hop is refused with `Unauthorized`.
- A Curve hop is refused because it does not decode: the vault's `Hop` has no Curve variant, and the caller sees the host's error `Error(Context, InvalidAction)`. Nothing moves: `curve_hop_fails_to_decode_in_the_native_and_the_wasm_vault_and_moves_nothing` (`venue_tests.rs:531`). There is no Curve allowlist.
- The pool check of a hop runs before its asset checks. Every token that a hop names must be a configured asset (`Invalid`): its input, its outputs and, for an Aquarius hop, every address of each step's token list. Each of them that is neither the swap's input nor its output is an intermediate, and the vault's balance of it must be the same after the swap (`Slippage`).
- The leg is unchanged: 1 to 15 routes of 1 to 4 hops each. A plan split across venues is one leg with one route per part.
- The price-free route checks, the slippage bound against the marks, the exact input spent and the minimum received are unchanged.
- The aggregator is named by address, in `Config.router`, not by code hash. An upgrade of the aggregator by its own admin changes the code that the vault calls, without any call of the vault. The test fixtures pin its mainnet code by hash (`fixtures/wasm/SHA256SUMS`); nothing on chain does. The monitor watches the hash.
- What the vault leaves to the aggregator: the continuity of a route, and that the routes' amounts sum to the leg's amount.

**Measured.** A route with a SushiSwap V3 hop can pass simulation and fail when applied. The pool keeps one oracle entry for each minute, and the footprint of a simulation holds the entries from one minute before to two minutes after the minute it ran in; a transaction applied in a later minute needs one entry more and fails on a key outside its footprint. The failed transaction changes nothing. This is the keeper's to handle, by sending again or by adding the next entry to the footprint (D9-03). It is not a resource limit and needs no contract change.

### 11.1 The Aquarius allowlist

**As built.** An Aquarius hop names no pool address: it carries steps, each with a token list, a 32-byte pool hash and an output token (`AquaHop` (`types.rs:168-173`)). An entry of `aqua_pools` (`Config` (`types.rs:86-88`)) is the pair that a step carries: the pool's token list, sorted as the Aquarius router requires, and the 32-byte pool hash. A step is allowed when its pair equals an entry, both halves.

One hash serves several token sets, because it depends on the pool type and the fee only, and one token set has several pools. So neither half names a pool; the pair does, through the router's `get_pool(tokens, pool_index)`, which refuses a token list that is not sorted.

**An entry names a pool; it does not pin one.** The router's registry turns the pair into a pool address when the swap runs. The Aquarius router's admin can replace the pool behind a pair, and the aggregator's admin can replace the router. The vault makes no call to resolve the pair. Whatever pool a step reaches, the leg must return its minimum within `max_slippage_bps` of the marks, spend exactly its input and leave every intermediate balance unchanged: a replaced pool can cost a leg its slippage allowance and no more. The monitor resolves each entry and compares it with the recorded address. The admin removes an entry with `configure` before the lock.

The other binding, resolving the pair through the router on each swap and checking the returned address against `route_contracts`, was measured on the prototype before the build at about 1.5M instructions and 350 KB of memory more for each Aquarius swap. It was not taken.

## 12. DeFindex adapter

Built in D7-11. The strategy trait is unchanged: six methods (`DeFindexStrategyTrait` (`adapter/lib.rs:28-35`); Defindex, "Build a strategy").

**Error codes.** The adapter itself raises these `StrategyError` codes and no other (`StrategyError` (`adapter/lib.rs:4-27`)). An error of the vault inside `balance`, `deposit` or `harvest` is not turned into one of them: the call fails with the vault's error. Only `withdraw` answers the vault's errors with a code of its own (412).

| Code | Name | Raised when |
| --- | --- | --- |
| 401 | `NotInitialized` | `balance`, `deposit`, `withdraw`, `harvest` or `parent` before the binding |
| 411 | `InvalidArgument` | `harvest` with `data` present |
| 412 | `InsufficientBalance` | `withdraw`, when the vault's `withdraw` fails with a contract error, whichever it is (section 12.5) |
| 417 | `OnlyPositiveAmountAllowed` | `deposit` or `withdraw` with an amount of zero or less (checked first, before the binding) |
| 418 | `NotAuthorized` | a `from` that is not the parent (`balance`, `deposit`, `withdraw`) or not the vault's executor (`harvest`); a `deposit` or `withdraw` while the adapter's guard is set; a second `bind`; `upgrade` once the vault is locked; a `withdraw` whose `to` is the adapter or the vault |
| 422 | `ExternalError` | `withdraw`, when the receiver's balance did not rise by exactly the amount |

A failure of the vault's `withdraw` that is not a contract error (a trap) fails the adapter's call; it is not turned into a code.

### 12.1 Construction and parent binding

**Decided** (T3-Q24).

1. The adapter is deployed with its asset and its vault, and no parent.
2. The DeFindex vault is created through the factory, listing the adapter, without a deposit in the same call.
3. The vault admin calls `bind(parent)` once. The binding is permanent: a second call reverts.
4. The first deposit follows.

Before the binding, `deposit`, `withdraw`, `balance` and `harvest` revert with `NotInitialized` (401), and so does the view `parent()`; `asset()` and `vault()` answer. A `deposit` or `withdraw` with an amount of zero or less reverts with `OnlyPositiveAmountAllowed` (417) before anything else, the binding included. `bind` requires the authorization of the vault's `authority()` and publishes `bind`; a second `bind` reverts with `NotAuthorized` (418), whoever calls it. `bind` (`adapter/lib.rs:232-242`); tests `before_the_binding_every_strategy_call_refuses_and_asset_answers` (`adapter/tests.rs:350`), `bind_needs_the_vault_admin_and_binds_once_for_any_caller` (`adapter/tests.rs:375`).

Between steps 2 and 3 the DeFindex vault lists a strategy that refuses every call. Another DeFindex vault needs another adapter instance.

Section 4.1 gives the stored shape of the binding and what it asks of a later release.

### 12.2 `harvest`

**Decided** (T3-Q10).

- `harvest(from, data)` requires the authorization of the vault's executor: `from` must equal the vault's `executor()` and must authorize the call. Any other `from` returns `NotAuthorized` (418).
- It settles no fee and moves no funds. The keeper calls the vault's `collect_fees` in its own transaction, signed by the executor.
- It emits `HarvestEvent` with a real `price_per_share`.
- `data` must be absent (`None`), else `InvalidArgument` (411): `harvest` (`adapter/lib.rs:204-228`).
- It reverts while a mark is stale, because the price per share cannot be computed (section 9.3), and while a vault migration is pending, because the vault's `executor()` is behind the schema gate.

Test: `harvest_refuses_another_caller_a_missing_authorization_data_and_a_stale_mark` (`adapter/tests.rs:508`).

This departs from DeFindex's convention of a keeper address stored in the strategy (Defindex, "Build a strategy"): the adapter stores no keeper and has no rotation code. The executor's rotation in the vault moves it.

**Settled here (S8).** The adapter reads the executor through one address view on the vault, `executor()`. It does not decode `Config`: the adapter would then break at every change of `Config`'s shape, against P3. The adapter's view of the vault has eight functions: `query_asset`, `balance`, `convert_to_assets`, `deposit`, `withdraw`, `executor`, `authority`, `locked` (`VaultInterface` (`adapter/lib.rs:36-47`)). It has no `max_withdraw` (section 12.5) and no `collect_fees`.

### 12.3 Strategy events

**Decided** (D7-11; Defindex, "Build a strategy"). The adapter emits the three events of the DeFindex strategy core, with their struct shapes and topics as the pinned upstream source defines them (`vendor/defindex/strategies/core/src/event.rs`): topics `(strategy name, "deposit" | "withdraw" | "harvest")`, data the event struct.

| Event | Fields | Values |
| --- | --- | --- |
| `DepositEvent` | `amount`, `from` | The amount deposited; the parent |
| `WithdrawEvent` | `amount`, `from` | The amount withdrawn; the parent |
| `HarvestEvent` | `amount`, `from`, `price_per_share` | See below; the executor |

The adapter publishes two more events: `bind`, whose data is the parent's address, and `upgrade`, whose data is the new WASM hash. All five carry the topics `(String "Etesia", Symbol)`, the symbol being the event's name: `publish` (`adapter/lib.rs:97-101`).

**Settled here (S9).**

- `amount` is 0: `harvest` harvests nothing.
- `price_per_share` is the vault's `convert_to_assets` of 10^17 share units. That is the USDC value of one whole share, after pending fees, with 12 decimals: a share worth exactly 1 USDC reads 1,000,000,000,000. DeFindex computes the strategy's APY from the ratio of two such values (Defindex, "Build a strategy", Strategies APY), so only the ratio matters to it; 12 decimals keep the precision.

### 12.4 `upgrade`

**Decided** (T3-Q3, adapter).

- The adapter's `upgrade(new_wasm_hash)` requires the authorization of the vault's `authority()`.
- It returns `NotAuthorized` (418) once the vault's `locked()` reads true. The vault's lock closes the adapter; the adapter stores no lock. It publishes `upgrade`. `upgrade` (`adapter/lib.rs:243-253`); test `upgrade_needs_the_vault_admin_and_is_closed_by_the_vault_lock` (`adapter/tests.rs:600`).
- The vault's `authority()` and `locked()` are outside the vault's schema gate (section 7.5), so the adapter's `upgrade` runs while a vault migration is pending. `bind` reads `authority()` too and runs in that window as well.
- A DeFindex deposit and withdraw pass after an adapter upgrade and after a vault upgrade and its migration: `an_upgrade_by_the_vault_admin_replaces_the_code_and_keeps_the_binding` (`adapter/tests.rs:627`), `the_adapter_works_across_a_vault_upgrade` (`adapter/tests.rs:758`).

### 12.5 Balance, withdraw and rescue

- `balance(from)` returns the parent's USDC claim through the vault's `convert_to_assets`, never shares: `balance` (`adapter/lib.rs:115-118`).
- DeFindex calls the strategy's `balance` without a fallback (Q19), so a stale mark stops the DeFindex vault's deposit, withdraw, rebalance and rescue until the mark is fresh: `a_stale_mark_and_a_foreign_position_revert_the_five_defindex_calls_and_move_nothing` (`adapter/tests/nav.rs:141`). Section 5.3 gives how often one DeFindex call reaches the adapter and values the vault.

**`withdraw`. Decided** (A179). The adapter does not read the vault's `max_withdraw`. It calls the vault's `withdraw` as a call that may fail. Any contract error of that call is answered with `InsufficientBalance` (412), and nothing moves: `Liquidity`, `Pricing`, `Insolvent`, `InsufficientBalance`, `Schema` in a migration window, or an error of the pool or a token that the vault lets through. A failure that is not a contract error (a trap) fails the adapter's call. Then the receiver must have received exactly the amount (422). So the adapter pays whatever the vault pays. That can be one unit above `max_withdraw`, which is conservative by one unit under the debt bound (section 9.2). `withdraw` (`adapter/lib.rs:173-203`); tests `a_refusal_of_the_vault_s_withdraw_above_the_claim_on_a_stale_mark_or_above_spot_is_insufficient_balance_and_moves_nothing` (`adapter/tests.rs:1048`), `a_trap_in_the_vault_s_withdraw_fails_the_adapter_s_call_and_is_not_insufficient_balance` (`adapter/tests.rs:1016`), `above_what_the_vault_pays_a_defindex_withdraw_and_an_unwind_revert_and_an_unwind_of_the_most_it_pays_passes` (`adapter/tests/exits.rs:299`).

The adapter keeps its re-entry guard. The Soroban host already refuses a call into a contract that is on the call stack, so the guard is a second line and cannot be reached in a test.

**The rescue. Decided** (A171).

- A DeFindex rescue asks the strategy for its whole balance.
- If the vault can pay it, the rescue returns all of it.
- If not, the rescue reverts as a whole and returns nothing: the vault refuses (with `Liquidity` when the amount is above what it pays, with `Pricing` when debt is open and the pool's oracle cannot be used), the adapter answers `InsufficientBalance` (412), and the DeFindex vault reports `StrategyWithdrawError` (142): `unwind_from_strategy` (`vendor/defindex/vault/src/strategies.rs:128-140`). The adapter does not pay a part.
- The keeper frees USDC first, by `recover_supply` or `unwind`.

Tests: `a_rescue_inside_max_withdraw_returns_all_of_the_strategy_to_the_defindex_vault` (`adapter/tests/exits.rs:150`), `a_rescue_above_what_the_vault_pays_reverts_as_a_whole_until_the_executor_frees_usdc` (`adapter/tests/exits.rs:171`).

**The DeFindex vault's fee is 0. Decided** (A184, T3-Q25). With a fee above zero, DeFindex locks a fee whenever the strategy's balance has risen since its last report, and a rescue or a rebalance `Unwind` then makes a second adapter withdraw to distribute it. Measured at a fee of 2,000 bps, a rescue that distributes a locked fee needs 105.1% of the simulation's memory allowance: it cannot be built from an RPC simulation. At a fee of 0 no fee is locked, and the rescue is the 66.2% row of section 5.3. Etesia's own fees are charged inside the Etesia vault and are not affected. Test: `a_rescue_that_distributes_a_locked_fee_passes_with_one_more_adapter_withdraw_and_two_more_valuations_and_none_at_a_fee_of_0` (`adapter/tests/exits.rs:388`).

**Measured** on the pinned DeFindex vault code `ae3409a4…468b` (listed in `fixtures/wasm/SHA256SUMS`): a rescue inside what the vault pays returned the whole balance (harness row `dfx-rescue`); a rescue above it reverted with 142 (harness row `dfx-rescue-bound`).

## 13. PnL definition

Used by the dashboard and the monitor (D9-12) and recomputed in the end-to-end validation (D9-11). All inputs are on chain.

**Price per share.** `pps(L)` is the USDC value of one whole share at ledger `L`, after pending fees. It is read as the vault's `convert_to_assets` of 10^17 share units, which gives that value with 12 decimals. This is the read and the unit of `price_per_share` in the adapter's `HarvestEvent` (section 12.3), so the two are one number. The same call on 10^12 share units, one whole share, gives the value cut to the 7 decimals of USDC; it is not the read used here.

**PnL per share** over a range from `L0` to `L1` is `pps(L1) − pps(L0)`; the return is `pps(L1) / pps(L0) − 1`. Deposits and withdrawals issue and burn shares at NAV, so the per-share figure is already net of them.

**PnL of the vault in USDC** over the same range is:

`equity(L1) − equity(L0) − deposits + withdrawals`

- `equity` is `total_assets()`.
- Deposits and withdrawals are the `assets` of the `deposit` and `withdraw` events in the range.
- An in-kind redemption counts as a withdrawal at the mark value of its `basket` at its own ledger.
- Fee shares are dilution, not a flow: they appear in the per-share figure and not in this one.

**The short leg**, shown separately, in USDC:

| Line | Definition |
| --- | --- |
| Proceeds | USDC received from selling borrowed XLM |
| Buy-back cost | USDC spent buying XLM that is repaid |
| Borrow interest | Growth of the XLM debt that no Borrow or Repay explains: debt at `L1`, less debt at `L0`, less XLM borrowed, plus XLM repaid; valued at the mark of `L1` |
| Open short | XLM debt at `L1`, valued at the mark of `L1` |

**Settled here (S13).** Within one `execute` or `unwind`, XLM sold counts as proceeds up to the XLM borrowed in that call, and XLM bought counts as buy-back up to the XLM repaid in that call. The rest of a swap is a trade of the long book. The amounts come from the `position` events of the call and from the token transfers of its swaps.

Interest earned on the collateral and on the yield supply is Blend accrual and is shown with the yield, not in the short leg.

**A limit of this definition.** A filled liquidation auction lowers the vault's debt and its collateral, and the vault publishes no event for it. Over a range that holds a fill, the borrow-interest line counts the debt that the filler took as negative interest, and no line of the short leg shows the collateral given up. The per-share figure and the vault's PnL in USDC include the fill, because both come from equity. The short-leg lines of such a range are read together with the pool's own events.

## 14. Architecture items P2 to P9

One entry per item. Each points to the sections that specify it and names its tasks.

### P2 — Upgrade and lock

The admin is the Etesia cold wallet. It upgrades directly and locks directly. The lock is permanent, closes `upgrade`, the migration and the configuration call, and leaves the timelocked fee change, role change and Resume. The pricing contract has its own upgrade and lock under a stored address; the adapter's upgrade follows the vault's authority and lock. A schema gate stands between an upgrade and its migration. `upgrade` stays outside it so that a second upgrade can roll back, and `authority()` stays outside it so that the adapter's `bind` and `upgrade` run in that window. The vault's lock does not cover the pricing contract, and the lock runbook locks both. Sections 7 and 12.4. Tasks: D7-03, D7-28, D7-11; tests D7-12; rehearsal D7-18.

### P3 — Storage and interface across upgrades

The keys stay; a shape change ships with its migration and a decode test of the previous release's storage. The adapter's view of the vault and the event schema stay compatible, or their readers change in the same release. Every release keeps a field named `admin` in `Config`. `upgrade` and `migrate` read the admin by that field name, and `migrate` decodes the whole `Config` only once the stored schema is behind the code's (section 4.2). Sections 4, 5.1 and 12.2. Tasks: D7-03, D7-12.

### P4 — Access

Public, executor, admin and guardian, as section 3.2 lists them, in the vault and in the adapter. Tasks: D7-04; D7-11 for `harvest` and the binding.

### P5 — Signed target

Target v2, its weight rules, the yield limit, the position checks and the fixture. Section 6. Tasks: D7-07, D9-02; D8-08 sizes inside its bounds.

### P6 — Exits and NAV availability

A withdraw pays spot USDC, then releases collateral within the debt and health bound. The bound applies to every withdraw while debt is open, so any withdraw reverts while health is below the floor. `max_withdraw` returns the bound of section 9.2, and zero in the cases listed there. `redeem_in_kind` is unchanged. Priced calls still revert on a stale mark and on insolvency, and no longer on a pending reward. A DeFindex rescue returns the strategy's whole balance or reverts as a whole. The exits fit the transaction limits with the bound checked on every payout (section 5.3). Sections 9 and 12.5. Tasks: D7-08, D7-09; D9-04 and D7-24 for the failed-withdraw service.

### P7 — One keeper, one signer

The keeper is the only holder of the executor key. What the contract gives it:

- every executor-only function of section 3.3, and the adapter's `harvest`;
- free USDC in the target for its buffer (section 6.5). The buffer's level is an operating limit of the keeper, not a contract value;
- the yield limit and the A112 tolerance, unchanged (section 6.4). The keeper keeps its A110 reserve below the limit.

What the contract leaves to it: the contract's bounds admit plans that do not fit one transaction, so the keeper bounds every plan by simulating it (sections 5.3 and 10.1).

Tasks: D9-03, D9-04.

### P8 — D8 capture loop

The capture loop is off chain and read-only. It reads no new contract function. Its results reach the contract in one way: the limits-v2 values are written by the configuration call (section 7.4; D7-30), and its targets must pass the target v2 mirror (section 6; D8-08). Tasks: D8-01 to D8-09.

### P9 — Risk loop

The risk daemon reads the vault's views and the pool. It acts through the executor's `unwind`, with the exemption of section 10.2, and through the guardian's `pause`. The vault detects an open liquidation auction itself and carries the deletion request (request 9) with a Repay; exits never carry it (section 10.3). The daemon's levels are off chain. A full flatten in one `unwind` fits the transaction limits (section 10.2). Tasks: D7-10, D9-06, D9-07.

## 15. Decisions and their code tasks

Every A115–A123 change and every decided item of the revision, with the task that built it. A task in brackets uses the item without changing contract code. The decisions A177 to A192 and A217 were taken during the build.

| Decision | What it changes | Section | Task |
| --- | --- | --- | --- |
| A115 | One vault: signed target weights | 6 | D7-07, D9-02 |
| A115 | Withdraw while short | 9.1, 9.2 | D7-08 |
| A115 | A `balance()` without the avoidable revert | 9.3 | D7-09 |
| A115, A113 | Aquarius, SushiSwap V3 and Comet hops; the test fixtures pin the mainnet code of Aggregator v3 | 11 | D7-06 |
| A115 | Keeper-callable `harvest` | 12.2 | D7-11 |
| A115 | The fallback test with a short open | 9.1 | D7-01, D7-17 |
| A116 | Long/short from the first deployment: the short switch on, signed targets | 6, 4.2 | D7-07; (D7-22, D9-01, D9-09, D9-13) |
| A117 | Exit from spot USDC, then collateral, within the bound | 9.1, 9.2 | D7-08 |
| A164 | The exit bound applies to every withdraw while debt is open | 9.1, 9.2 | D7-08 |
| A118 | Collateral outside the yield cap, bounded by a health ceiling | 6.5, 6.7 | D7-07 |
| A119 | Closing a short exempt from the window limits | 10.2 | D7-10 |
| A120 | Testnet Blend pool | — | D7-15 (no contract change) |
| A121 | `unwind` executor-only | 3.3, 10.2 | D7-04; (D9-04) |
| A122 | `recover_supply` and `repay` executor-only | 3.3 | D7-04; (D9-04, D7-16) |
| A123 | Public surface: flows, share token, views; the rest executor or admin | 3.2, 3.3 | D7-04; (D7-16) |
| Q18 | Buffer, exit order, `max_withdraw`, `redeem_in_kind` kept | 6.5, 9 | D7-08; (D9-04, D7-24; DeFindex roles in D7-16, D7-25) |
| Q19 | Reverts kept on stale mark and insolvency; external-claim check kept | 9.3 | D7-09 |
| Q20 | Unclaimed BLND at zero; reward gate dropped | 9.3 | D7-09; (D9-07; D7-32) |
| Q21 | The exemption only inside a debt-reducing `unwind` | 10.2 | D7-10; (D9-06) |
| Q22 | Auction-deletion request with a Repay; no guardian trading path | 10.3 | D7-10; (D9-06) |
| Q23 | `max_health_bps`; collateral needs debt; 40% cap with borrowing on; signed XLM weight | 4.2, 6 | D7-07; (D9-02, D8-08; values in D7-22, D8-09) |
| T3-Q1 | The admin calls `upgrade` directly | 7.1 | D7-03; (D7-20, D7-22) |
| T3-Q2, DT-3 | `lock`: permanent; fee, role and Resume changes stay | 7.3 | D7-03 |
| T3-Q3 (pricing), DT-11 | Pricing `upgrade`, `lock`, views | 7.6 | D7-03; tests D7-12; (D7-32) |
| T3-Q3 (adapter) | Adapter `upgrade` through the vault's views | 12.4, 7.5 | D7-11; the views in D7-03 |
| T3-Q4 | The migration's written list and refusals | 7.2 | D7-03; tests D7-12 |
| T3-Q9 | Curve refused | 11 | D7-06 |
| T3-Q10 | `harvest` under the executor; `HarvestEvent`; no fee settled | 12.2, 12.3 | D7-11; (D9-04) |
| T3-Q13 | The configuration call | 7.4 | D7-28; (D7-30) |
| T3-Q24 | Adapter without a parent; one-time binding | 12.1 | D7-11; (D7-16, D7-25) |
| T3-Q30 | No request call; the Builder reports a failed withdraw | 9.2 | (D9-04, D7-24) |
| DT-23, DT-30 | Fee ceilings 300 and 3,000 bps | 8 | D7-03; (D7-22) |
| DT-28 | A pricing migration is allowed to write the authority, and no function replaces it; the `migrate` of release 2 writes the configuration only | 7.6 | D7-03; tests D7-12 |
| DT-26 | A split leg across venues | 11 | D7-06; (D9-03) |
| A113 | The valuation fix | 3.3, 3.4 | D7-05 |
| A110, A112 | Keeper reserve; yield-limit tolerance | 6.4 | Rule already in the baseline; (D9-03, D9-04) |
| P10 | Upgrade and lock events; the status views | 5.1, 7.5 | D7-03; (D9-07, D7-24) |
| D9-12 | The PnL definition | 13 | (D9-05, D9-07, D9-12) |
| A163 | The position checks on the state an execute leaves, the list a pricing migration may write and the fee ceilings stand as applied; the settled details S1 to S14 | 2, 6.7, 7.6, 8 | The tasks of the Q23, DT-11 and DT-30 rows |
| A171 | A rescue returns the strategy's whole balance or reverts; the adapter pays no part | 12.5 | No code task; (D7-11 for the tests, D7-27 for the notice) |
| A177 | `borrowing` is not switched off while collateral or debt is open | 7.2, 9.1 | D7-10 |
| A178 | A buy-back in `unwind` has a tolerance of `max_slippage_bps` above the shortfall and above the debt repaid | 10.2 | D7-10 |
| A179 | The adapter's `withdraw` does not read `max_withdraw` and answers 412 for every contract error of the vault's withdraw; its re-entry guard stays | 12.5 | D7-11 |
| A180 | A reducing leg (Withdraw, Release, Repay) may name any pool asset; the rule for a leg that opens is kept whole | 6.7 | D7-07 |
| A183 (the points that changed code) | The adapter's `bind` and `upgrade` events and its `vault` and `parent` views; `max_withdraw` and `max_redeem` return 0 while the pool's oracle cannot be used with debt open | 9.2, 12.1, 12.3 | D7-08, D7-11 |
| A185 | The converting migration from schema 1 may change `assets`, `pool` and `pool_assets` | 7.2 | D7-07; tests D7-12 |
| A192 | The sum of the last execution's ledger and the cooldown is checked: an overflow reverts with `Limit` | 5.2 | Built in release 2, after the scan of D7-14 |

Decided items that change no contract code. Each is listed so that none is missing from this table; the task in brackets carries it out.

| Decision | What it decides | Section | Task |
| --- | --- | --- | --- |
| T3-P2 (gate) | No signal-driven short until limits-v2 is applied and the D9-06 drill has passed. The gate is off chain | — | No code task; (D7-23, D9-09) |
| T3-P2 (on-chain values) | The vault is deployed with borrowing on and an interim `max_debt_bps`, which the limits-v2 call replaces | 4.2, 7.4 | No code task; (D7-22, D7-30) |
| T3-P6 | After the lock only fees, roles and Resume change; nothing is built for a change of dependency | 7.3 | No code task; (D7-27, D7-31, D7-32) |
| T3-P10 | One Blend pool; the wind-down is the keeper's, through `unwind` | 10.2 | No code task; (D7-27, D9-06) |
| T3-Q14 | What is sent to the scans, and what "clean" means | — | No code task; (D7-14) |
| T3-Q15 | The evidence for verified source code: the build attestation and the SEP-58 check | — | No code task; (D7-13, D7-22) |
| T3-Q16 | The backfill source of the capture | — | No code task; (D8-01, D8-03) |
| T3-Q25 | The DeFindex vault's roles, fee and notice | 12.1 | No code task; (D7-16, D7-20, D7-25, D7-27, D7-32) |
| T3-Q26 | The order of a fix release, from the pause to Resume | 3.3, 7.1 | No code task; (D7-26, D7-27, D7-33) |
| T3-Q28 | What counts as an external depositor | — | No code task; (D7-23, D9-10) |
| T3-Q29 | The reference of the parity note | — | No code task; (D9-01) |
| T3-Q33 | The Etesia team's review before the deployment | — | No code task; (D7-14, D7-31) |
| A181 | A plan whose only legs are Collateral or Release is not refused by a rule; the contract stays | 6.6 | No code task |
| A182 | Debt and collateral are not tied to the target; the monitor compares the pool debt with the short of the published target | 6.7 | No code task; (D9-07) |
| A183 (the point that changed none) | No cap on the loss of exempt unwinds; the monitor alerts on every `unwind` | 10.2 | No code task; (D9-07) |
| A184 | The DeFindex vault is created with a fee of 0 | 12.5 | No code task; (D7-24, D7-25) |
| A186 | No contract change at the lowest XLM weight: exits wait there for the keeper, whose target keeps a margin under the debt bound | 9.2 | No code task; (D9-03, D9-07, D7-27) |
| A187 | Three points of the design are kept: an exit carries no auction-deletion request, and the keeper sends a Repay when an auction lingers; a reader takes a revert of `max_withdraw` as 0; `cooldown` has no upper bound, and the whole `Config` is read before `lock` | 10.3, 9.2, 4.2, 7.3 | No code task; (D9-04, D9-07, D7-24, D7-32) |
| A188 | One change is pending at a time and only the guardian cancels it: the design is kept | 8 | No code task; (D7-27) |
| A217 | With `borrowing` off and a position open, an exit reverts with `BorrowingDisabled`, not with the `Liquidity` of S10; only storage written by release 1 could hold that state | 9.1 | No code task |

## 16. Points closed by the build

Earlier versions of this document listed in this section the names that were not yet final and the points that waited for the build. None is open.

### 16.1 Names

Every name is final. The names of release 2 are those of the sections that state them:

- the vault's functions `upgrade`, `migrate`, `lock` and `configure`, and its views `locked`, `schema_version`, `authority` and `executor` (sections 3.3 and 7);
- the adapter's functions `bind` and `upgrade`, its views `vault` and `parent`, and the strategy name `Etesia` in its event topics (section 12);
- the storage keys `Schema` and `Locked` of the vault, and `Authority`, `Locked` and `Schema` of the pricing contract (section 4.1);
- the errors `Locked` (21) and `Schema` (22) of the vault, and `Locked` (10) and `Schema` (11) of the pricing contract (section 5.2).

### 16.2 The sections that waited for the feasibility measurement

Checkpoint C1 passed, and the shapes it measured on the prototype were measured again on release 2 (section 5.3).

- Sections 9.1 and 9.2, the exit shape: a withdraw with a short open, and the DeFindex withdraw and rescue, fit the transaction limits with the bound checked on every payout.
- Section 10.1, the Blend requests: the open and the close of a short fit with one pool call for each Blend leg. Batching was measured on the prototype and is not needed, and no staging execute was built.

### 16.3 Points that were left to the build

| Point | Outcome | Section |
| --- | --- | --- |
| The binding of an Aquarius hop, and the bound on its steps | The list `aqua_pools` in `Config`, of (token list, pool hash) pairs; one to four steps | 11, 11.1, 4.2 |
| Whether refusing a Curve hop needs a sixth variant of the `Hop` mirror | It does not: a Curve hop fails to decode | 11, 5.2 |
| The contract's own `to_xdr` on the fixture | It agrees with the three other encoders on every accepted vector | 6.9 |
| The tests of `W-REWARD` and of an accepted weight above 10,000 | In the contract's own suite, because the fixture's context has no Reward asset | 6.3, 6.9 |
| What decides whether a Release-only execute passes the distance rule | One unit of rounding; no rule refuses it | 6.6 |
| The pool-cash rule of `max_withdraw` and the error on short pool cash | The pool's USDC balance and its utilisation limit bound the release; a refusal by the pool is `Liquidity` | 9.1, 9.2 |
| The measurement of a full flatten in one `unwind` and of the auction-deletion request | Both fit | 10.2, 10.3 |
| Whether the vault's `authority()` leaves the schema gate | It is outside the gate | 7.5 |
| How entry points are kept off the old layout between an upgrade and its migration | The schema gate | 7.2 |
