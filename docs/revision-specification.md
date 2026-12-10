# Revision specification (Tranche 3, D7-02)

This document specifies the Tranche 3 revision of the three Etesia contracts: the vault, the pricing provider and the DeFindex adapter. The contract, quant and Builder work builds from it. It contains no code. The Tranche 2 contracts are described in [interfaces](interfaces.md), [operations](operations.md) and [pricing](pricing.md), which this document does not replace.

## 1. How to read it

**Baseline.** Every statement about today's code was read at vault commit `5d89acf`. A citation such as `execution.rs:127` is a path under `contracts/vault/src/`; `pricing/lib.rs:46` is under `contracts/pricing/src/`, and `adapter/lib.rs:92` under `contracts/adapter/src/`.

**As built.** Three tasks of the revision are built: the upgrade, the lock, the schema gate and the migration (D7-03), the access restrictions (D7-04) and the configuration call (D7-28). A statement about that code was read at vault commit `f9afa3f`, and its citation says so: `upgrade.rs:58` (as built).

**Sources of a rule.** Each rule carries one of five labels.

| Label | Meaning |
| --- | --- |
| **Decided** | Taken from a recorded decision. The identifier is given: `A115`–`A123`, `A163`, `A164`, `A171` and `Q18`–`Q23` are in the decision register (`doc/wiki/decisions.md` of the workspace); `DT-n`, `T3-Qn`, `T3-Pn`, `P1`–`P11` and the numbered readings are in the Tranche 3 development plan |
| **Settled here** | A detail that the plan leaves to this document. Section 2 lists all of them |
| **As built** | What the code at `f9afa3f` does, where this document had left a name or a choice to the task that builds it |
| **Measured** | A result of the feasibility measurement (D7-01, checkpoint C1) |
| **Provisional** | A name or signature chosen here that the task building it may replace. Section 16.1 lists all of them |

**The measurement.** Checkpoint C1 passed. Its figures come from the evidence document, `doc/evidence/d7-01-feasibility-measurement.md` of the workspace, and from the folder of raw outputs beside it. A figure is the one of the applied transaction unless it says "simulation", and a share is a share of the mainnet per-transaction limit. The contracts measured were prototypes of this document on a measurement branch that is not released; each task that builds a measured path runs the same harness on its own build. Section 5.3 gives the result as a whole.

**Code tasks.** Every change names the task that builds it (`D7-nn`, `D8-nn`, `D9-nn`). Section 15 gives the full table of decisions against tasks.

**External facts.** A Stellar or DeFindex fact cites the documentation server and page it was read from. No documentation server covers Blend. A Blend fact cites the source read of D7-15 (`doc/evidence/d7-15-recipe-and-source-read-2026-12-09.md` of the workspace), which quotes the pool source by file and line, or the mainnet fact sheet of D7-19 (`doc/evidence/d7-19-mainnet-fact-sheet-2026-12-09.md`). Where neither covers it, the fact cites the decision register and says that the Blend source was not re-read.

## 2. Settled details

The plan leaves these details to this document. Each is stated where it applies; this list is the index.

| # | Detail | Settled as | Section |
| --- | --- | --- | --- |
| S1 | Whether a USDC buffer above the 250 bps floor needs the yield supply as its own target field | No new field. The equality that ties the USDC weight to `yield_bps` becomes a lower bound | 6.5 |
| S2 | The range of the signed XLM weight | `250 − max_debt_bps` to 4,000 with borrowing on; 250 to 4,000 with it off. The weight keeps its 250 bps buffer | 6.3 |
| S3 | How the residual is computed | From the Reserve and Settlement weights, in the target check and in the yield limit alike | 6.4 |
| S4 | Rounding of a negative desired value | Toward zero | 6.6 |
| S5 | Hash tag and event versions | Tag `target_v2`. An event whose payload changes shape is published as version 2 | 6.8, 5.1 |
| S6 | The stored target across a format or asset-list change | It is removed, and the keeper publishes a new one | 4.3 |
| S7 | Plans across a configuration change | The configuration call and a migration raise `State.version` | 7.4 |
| S8 | How the adapter reads the vault's executor | One address view on the vault, not a decode of `Config` | 12.2 |
| S9 | The values of `HarvestEvent` | `amount` 0; `price_per_share` in 12 decimals | 12.3 |
| S10 | The error of a withdraw above the bound | `Liquidity` | 9.1 |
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
| Admin | The Etesia cold wallet | `announce`, `apply_change`, `upgrade`, the migration, `lock`, the configuration call (D7-03, D7-28); the adapter's parent binding and `upgrade` (D7-11) |
| Guardian | A separate Etesia account | `pause`, `cancel`. Nothing that trades |
| Pricing authority | The address stored in the pricing contract at its construction (DT-11): the Etesia cold wallet | The pricing contract's `upgrade`, `migrate` and `lock` (D7-03) |

A role change still also needs the new holder's authorization (`governance.rs:85-86`).

The pricing authority is not a role of the vault. It is the same account as the admin at deployment, and it is a second stored address: a change of the vault's admin does not move it (section 7.6).

### 3.3 Vault functions

The baseline has 54 entry points. "None" in the baseline column means that the function changes state today without any authorization. The rows of D7-03, D7-04 and D7-28 are as built: at `f9afa3f` the vault has 61 entry points, the 54 and the seven new ones of those tasks.

**Depositor flows and share token: public, unchanged authorization.**

| Function | Authorization (baseline and revision) | Change in the revision | Task |
| --- | --- | --- | --- |
| `deposit`, `deposit_bounded`, `mint`, `mint_bounded` | Operator, and the asset provider if different (`lib.rs:69-72`) | None | — |
| `withdraw`, `withdraw_bounded`, `redeem`, `redeem_bounded` | Operator; a delegated operator spends the owner's share allowance (`lib.rs:90-91`) | Pays from spot USDC, then releases collateral within the bound (section 9.1) | D7-08 |
| `redeem_in_kind` | Owner (`lib.rs:492`) | None. It still requires that no Blend position is open (`pricing.rs:204-212`) | — |
| `approve`, `transfer`, `burn` | Share owner (`lib.rs:241`, `:268`, `:282`) | None | — |
| `transfer_from`, `burn_from` | Spender (`lib.rs:274`, `:288`) | None | — |

**Views: public, no authorization.**

| Function | Change in the revision | Task |
| --- | --- | --- |
| `config`, `state`, `target`, `pending_change`, `query_asset`, `total_supply`, `balance`, `decimals`, `name`, `symbol`, `allowance`, `liquid_assets`, `holdings_hash`, `target_hash` | `config` returns the new `Config` (section 4.2); `target` and `target_hash` use target v2 (section 6) | D7-07 |
| `holdings`, `total_assets`, `convert_to_shares`, `convert_to_assets`, `preview_deposit`, `preview_mint`, `preview_withdraw`, `preview_redeem`, `max_deposit`, `max_mint` | A pending BLND reward no longer makes them revert (section 9.3) | D7-09 |
| `max_withdraw`, `max_redeem` | Return the bound of section 9.2 in place of zero while debt or collateral is open (`lib.rs:341-351`) | D7-08 |
| `locked`, `schema_version`, `authority` (new; as built) | Lock status, schema version and upgrade authority (section 7.5) | D7-03 |
| `executor` (new, **provisional** name) | The executor's address, for the adapter (section 12.2) | D7-11 |

**Executor only.**

| Function | Baseline authorization | Change in the revision | Task |
| --- | --- | --- | --- |
| `publish_target` | Executor (`execution.rs:549`) | Target v2 | D7-07 |
| `execute` | Executor (`execution.rs:569`) | Position checks of section 6.7; hop types of section 11; the valuation fix | D7-07, D7-06, D7-05 |
| `unwind` | None (`execution.rs:632`) | Executor. The exemption of section 10.2 | D7-04, D7-10 |
| `recover_supply` | None (`execution.rs:676`) | Executor | D7-04 |
| `repay` | None (`execution.rs:695`) | Executor. Carries the auction-deletion request (section 10.3) | D7-04, D7-10 |
| `claim_rewards` | None (`execution.rs:709`) | Executor. It still needs a Reward asset, and the launch list has none (Q20) | D7-04 |
| `collect_fees`, `checkpoint_fees` | None (`lib.rs:470`, `:477`) | Executor | D7-04 |
| `extend_ttl` | None (`lib.rs:543`) | Executor | D7-04 |

**Admin only.**

| Function | Baseline authorization | Change in the revision | Task |
| --- | --- | --- | --- |
| `__constructor` | Admin, and the seed payer if different (`lib.rs:119-122`) | Takes the new `Config`; bounds of section 4.2 | D7-03, D7-07 |
| `announce` | Admin (`governance.rs:23`) | None | — |
| `apply_change` | None, except the new holder for a role change (`governance.rs:71`, `:86`) | Admin, and still the new holder for a role change | D7-04 |
| `upgrade(new_wasm_hash)`, `migrate(config)`, `lock()` (new; as built) | — | Section 7 | D7-03 |
| `configure(config)` (new; as built) | — | Section 7.4 | D7-28 |

**Guardian only.**

| Function | Baseline authorization | Change in the revision |
| --- | --- | --- |
| `pause` | Guardian (`governance.rs:13`) | None |
| `cancel` | Guardian (`governance.rs:62`) | None |

**Pause.** The pause still refuses deposits and mints (`lib.rs:51-52`), `publish_target` (`execution.rs:550`) and `execute` (`execution.rs:575`). It still leaves withdrawals, `unwind`, `recover_supply` and `repay` open.

**Schema gate (as built).** Every entry point and every view, except `upgrade`, `migrate`, `locked` and `schema_version`, reverts with `Schema` while the stored schema version differs from the code's (`storage.rs:70-85`, as built). Section 7.2 gives the rule.

### 3.4 Pricing provider functions

| Function | Baseline | Change in the revision | Task |
| --- | --- | --- | --- |
| `__constructor(config)` | No authorization; writes the configuration once (`pricing/lib.rs:46-78`) | As built: `__constructor(c, authority)` also stores the authority address (DT-11) and the schema version, and still asks for no authorization (`pricing/lib.rs:91-98`, as built). D7-05 adds the check of each feed's base, decimals and resolution against the feed contract | D7-03, D7-05 |
| `config`, `config_hash`, `diagnose` | Views (`pricing/lib.rs:79-103`) | As built: return `Schema` while a migration is pending. Otherwise none | D7-03 |
| `mark(asset)` | View; the only function the vault calls (`pricing.rs:9-12`, `:28`) | As built: returns `Schema` while a migration is pending. No longer re-reads the feed's base, decimals and resolution on each call (`pricing/sources.rs:22-38` does today) | D7-03, D7-05 |
| `upgrade(new_wasm_hash)`, `migrate(c)`, `lock()` (new; as built) | — | Authority only. Section 7.6 | D7-03 |
| `locked`, `schema_version`, `authority` (new; as built) | — | Views. All three answer whatever the stored schema version | D7-03 |

### 3.5 Adapter functions

| Function | Baseline | Change in the revision | Task |
| --- | --- | --- | --- |
| `__constructor(asset, init_args)` | `init_args` holds the vault and the parent (`adapter/lib.rs:92-109`) | `init_args` holds the vault only; no parent | D7-11 |
| `asset` | View (`adapter/lib.rs:110`) | None | — |
| `balance(from)` | Refuses any `from` but the parent (`adapter/lib.rs:113-119`) | Reverts before the binding | D7-11 |
| `deposit(amount, from)`, `withdraw(amount, from, to)` | Parent's authorization (`adapter/lib.rs:72-81`) | Revert before the binding; emit `DepositEvent` and `WithdrawEvent` | D7-11 |
| `harvest(from, data)` | Parent's authorization; calls the vault's `collect_fees` (`adapter/lib.rs:165-173`) | Executor's authorization; settles no fee; emits `HarvestEvent`. As built, the call to `collect_fees` is already removed (`adapter/lib.rs:164-171`, as built): it reverted once that function became executor-only | D7-11; the removal in D7-04 |
| `bind` (new, **provisional** name) | — | Vault admin's authorization; binds the parent once | D7-11 |
| `upgrade` (new, **provisional** name) | — | Vault admin's authorization; refused once the vault is locked | D7-11 |

Section 12 gives the rules.

## 4. Storage and versions

### 4.1 Keys (P3)

**Decided.** The vault's keys stay as they are (`storage.rs:8-16`), and two are added, appended to the `Key` enum (`storage.rs:18-19`, as built).

| Key | Class | Value | Change |
| --- | --- | --- | --- |
| `Config` | Instance | `Config` | New field (section 4.2) |
| `State` | Instance | `State` (`types.rs:95-109`) | None |
| `Guard` | Instance | `bool` | None |
| `Target` | Instance | `Target` | Target v2 (section 6) |
| `Pending` | Instance | `Pending` (`types.rs:261-265`) | None |
| `Balance(Address)` | Persistent | `i128` | None |
| `Allowance(Address, Address)` | Persistent | `Allowance` (`storage.rs:19-22`) | None |
| `Schema` (new; as built) | Instance | `u32` | The schema version, written by the constructor and by `migrate`. Section 4.3 |
| `Locked` (new; as built) | Instance | `bool` | The lock flag, absent until `lock` writes `true`. Section 7.3 |

The token metadata that the token SDK stores in the instance is unchanged (`lib.rs:196-200`). The time-to-live rules are unchanged: the instance is extended on every guarded call (`storage.rs:56`), and a balance or allowance on every write (`storage.rs:73-75`, `:104-106`).

The pricing contract keeps `Config { usdc, sources }` (`pricing/types.rs:52-55`) and adds the authority address, a schema version and a lock flag. As built, they are three instance keys appended to its `Key` enum: `Authority`, `Locked` and `Schema` (`pricing/types.rs:79-81`, as built). The authority has its own key, so `Config` and `config_hash` are unchanged, and the manifests and the monitor that pin that hash are not affected.

The adapter keeps its binding and its guard (`adapter/lib.rs:56-66`). The binding's parent becomes optional until `bind` sets it.

### 4.2 `Config`

**Decided** (Q23). `Config` gains one field, `max_health_bps: u32`. The other twenty fields are unchanged (`types.rs:68-91`).

A Soroban struct is stored as a map keyed by field name, so the position of the new field in the declaration does not matter on the wire.

**As built: every release keeps a field named `admin` in `Config`.** `upgrade` and `migrate` authorize the admin, and they find it by reading the stored `Config` as a map and taking the field `admin` (`storage.rs:32-38`; `upgrade.rs:58`, `:80`; all as built). `upgrade` decodes no other stored value whose shape a release may change. It therefore runs on the storage of an earlier and of a later release, and this is what lets a second upgrade roll back a release whose migration fails (section 7.2). `migrate` decodes the whole `Config` only once it knows that the stored schema is behind the code's, and its writer then decodes `State` (`upgrade.rs:87-90`, `:40`, as built). That is where a release converts a stored shape. The first build decoded the whole `Config` to find the admin, and a build with one more field could then not run `upgrade` over older storage; two tests on built WASM hold the rule in both directions (`upgrade_tests.rs`, `a_build_with_one_more_config_field_upgrades_over_schema_1_storage_and_rolls_back_with_no_migration` and `the_schema_1_build_runs_upgrade_over_storage_that_a_build_with_one_more_config_field_migrated`). The release that adds `max_health_bps` (D7-07) writes the conversion of the stored `Config` in its `migrate`.

Bounds, checked by the constructor, by the configuration call and by a migration alike. The first block is the baseline's (`lib.rs:124-136`); as built, one function holds every check for the three callers (`lib.rs:51-94`, as built).

| Value | Bound |
| --- | --- |
| `assets` | 1 to 8, strictly ascending by address, decimals at most 12 and equal to the token's own; the Settlement asset is `usdc` with 7 decimals (`lib.rs:140-159`) |
| `route_contracts` | At most 16 |
| `pool_assets` | At most 7, each one a configured asset; empty when there is no pool (`lib.rs:157-164`) |
| `max_price_age` | 1 to 3,600 seconds |
| `max_slippage_bps` | At most 100 |
| `max_leg_bps` | At most 2,000 |
| `max_turnover_bps` | At most 10,000 |
| `max_loss_bps` | At most 200 |
| `cooldown` | At least 1 ledger |
| `max_debt_bps` | At most 5,000 |
| `min_health_bps` | At least 12,500 |
| `max_health_bps` (new) | Above `min_health_bps` |
| Fees | At most the ceilings of section 8; the recipient is not the vault (`fees.rs:9-16`) |

The allowlist that D7-06 needs for Aquarius, SushiSwap V3 and Comet pools may change `Config` again; section 11 says what is open there.

### 4.3 Versions and layout changes

Two version numbers exist, and they mean different things.

| Number | Where | Raised by | Binds |
| --- | --- | --- | --- |
| `State.version` | `types.rs:102` | `apply_change` (`governance.rs:104-109`); in the revision also the configuration call and a migration (section 7.4) | The hash of an announced change (`governance.rs:38`) and every plan (`execution.rs:578`) |
| Schema version (new) | Its own instance key | A migration | The storage layout that the running code expects |

**Decided** (P2, P3). A release that changes the shape of a stored value ships with a migration and with a test that decodes storage written by the previous release (D7-12).

**As built.** The code holds a constant `SCHEMA`, which is 1 in the first release (`types.rs:14-20`, as built). The constructor stores it under the `Schema` key, and a migration sets the stored value to the code's. A release that changes a stored shape raises the constant. Section 7.2 gives the gate that compares the two.

**Settled here (S6).** The stored target is not converted. The migration of the release that introduces target v2 removes it, and so does any migration or configuration call that changes the asset list. Until the keeper publishes a new target, `execute` reverts with `Target` (`storage.rs:37-42`). Reasons: a stored target expires within 86,400 seconds (`execution.rs:67`); its hash is bound to the old tag, so no plan built on it could execute after the change; and a target whose vectors no longer match the asset list must not be read at all.

As built, the writer shared by the configuration call and the migration removes the stored target when the asset list changes (`upgrade.rs:35-38`, as built). No stored shape has changed yet, so the removal for target v2 is written with that release's migration (D7-07).

## 5. Events and errors

### 5.1 Vault events

The baseline publishes 19 events. Custom events carry the topics `[name, version]`, with version `1u32` today.

**Settled here (S5).** An event whose payload changes shape is published with version `2u32`; an unchanged event keeps version 1. The indexer, the keeper and the Builder change in the same release as the contract (P3).

| Event | Baseline site | Payload | Revision |
| --- | --- | --- | --- |
| `deposit` | `lib.rs:41-42` | Topics `[deposit, operator, from, receiver]`; data `{assets, shares}` | Unchanged |
| `withdraw` | `lib.rs:45-46` | Topics `[withdraw, operator, receiver, owner]`; data `{assets, shares}` | Unchanged. A withdraw that releases collateral also publishes `position` |
| `mint`, `transfer`, `burn`, `approve` | `token.rs:14`, `:45`, `:58`; `lib.rs:260` | Share token events | Unchanged |
| `init` | `lib.rs:202-203` | Config, seed assets, seed shares | Version 2: `Config` has a new field |
| `fees` | `fees.rs:99-102` | Management shares, performance shares, start, end, high-water mark, fee terms | Unchanged |
| `waiver`, `basket` | `lib.rs:530`, `:536` | In-kind redemption | Unchanged |
| `target` | `execution.rs:561-562` | Hash, target | Version 2: target v2 |
| `plan` | `execution.rs:626-629` | Nonce, target hash, equity before, equity after, turnover | Unchanged |
| `unwind` | `execution.rs:672-673` | Nonce, equity before, equity after | Unchanged |
| `position` | `execution.rs:362-365` | Request type, asset, amount, positions before, positions after | Unchanged in shape. Also published by a withdraw that releases collateral, and for the auction-deletion request (section 10.3) |
| `rewards` | `execution.rs:738-739` | Reward asset, amount | Unchanged |
| `pause`, `announce`, `cancel`, `config` | `governance.rs:18`, `:56`, `:68`, `:113` | Governance | Unchanged |
| `upgrade` (new; as built) | `upgrade.rs:62-64` (as built) | The new WASM hash, `BytesN<32>` | D7-03 |
| `migrate` (new; as built) | `upgrade.rs:105-107` (as built) | `(schema version before, schema version after)`, both `u32` | D7-03 |
| `lock` (new; as built) | `upgrade.rs:73-74` (as built) | `true` | D7-03 |
| `configure` (new; as built) | `upgrade.rs:46-48` (as built) | `(State.version after the call, Config)` | D7-28 |

As built, the four new events carry the topics `[name, 1u32]`, like the other custom events. Two points for a reader of the events:

- A migration goes through the writer of the configuration call, so it publishes `configure` and then `migrate`. A reader that counts `configure` events sees one for each migration.
- A `migrate` call that finds the stored schema version equal to the code's publishes nothing.

The host also emits a system event on every change of executable, with the topics `executable_update`, the old executable and the new one, and no data (stellar-docs, "Upgrading Wasm bytecode for a deployed contract"; "Events"). The monitor reads that event as well as the contract's own `upgrade` event (P10; D9-07).

The pricing contract publishes no event today. As built, it publishes `upgrade`, `migrate` and `lock` with the topics and the data of the vault's (`pricing/lib.rs:146-148`, `:161-162`, `:186-188`, as built). It has no `configure` event, because it has no configuration call.

The adapter publishes no event today. Section 12.3 gives its three DeFindex strategy events.

### 5.2 Vault errors

The 20 baseline codes keep their numbers (`types.rs:17-38`). Two codes are added; their names and numbers are as built (`types.rs:46-47`, as built).

| Error | Code | Change in what raises it |
| --- | --- | --- |
| `Invalid` | 1 | Also: a Collateral or Release whose asset is not USDC, and a Borrow or Repay whose asset is not the XLM asset (section 6.7). As built: every refusal of the configuration call and of a migration (sections 7.2 and 7.4) |
| `Unauthorized` | 3 | A hop of a type that is not accepted, or a pool outside its allowlist (section 11). Whether a Curve hop reaches this code or already fails when the plan is decoded is left to D7-06 (section 11, point 2) |
| `Liquidity` | 9 | A withdraw above spot USDC plus the collateral that can be released, or one that would leave the debt or health bound breached, which includes any withdraw while health is below the floor (section 9.1) |
| `ExternalClaim` | 10 | No longer raised by a withdraw because debt or collateral is open (`lib.rs:100-105`). Still raised for a pool position outside `pool_assets` (`pricing.rs:148-158`) and by `redeem_in_kind` while a Blend position is open (`pricing.rs:204-212`) |
| `Target` | 15 | The weight rules of section 6.3 |
| `Limit` | 17 | Also: the health ceiling, collateral without debt, and the 40% cap with borrowing on (section 6.7) |
| `Rewards` | 20 | No longer raised when a reward is pending (`pricing.rs:128-140`). Still raised by `claim_rewards` without a Reward asset (`execution.rs:716`). As built, the configuration call and a migration already read the holdings without this gate (section 7.2) |
| `Locked` (new; as built) | 21 | `upgrade`, `migrate`, `configure` or a second `lock`, after `lock` |
| `Schema` (new; as built) | 22 | Every entry point and view except `upgrade`, `migrate`, `locked` and `schema_version`, while the stored schema version differs from the code's; `migrate`, while the stored version is ahead of the code's (section 7.2) |
| The other thirteen | — | Unchanged |

The `Liquidity`, `ExternalClaim` and `Limit` rows rest on sections 9.1, 9.2 and 6.7, which are settled (section 16.2).

Pricing errors keep codes 1 to 9 (`pricing/types.rs:9-19`); `Identity` moves from each read to construction and migration (D7-05). Two codes are added, as built: `Locked` (10) for a call after the lock and `Schema` (11) for the schema gate (`pricing/types.rs:21-22`, as built). An unauthorized call has no contract code, in the pricing contract as in the vault: it fails in the host's authorization check. This document had reserved a code for it, and none is needed. The adapter keeps the DeFindex `StrategyError` codes (`adapter/lib.rs:7-27`); section 12 says which it returns.

### 5.3 Events and the transaction limits

**Measured** (D7-01, checkpoint C1).

The mainnet limits of one transaction, read at ledger 65,910,352, are 400,000,000 instructions, 41,943,040 B of memory, 16,384 B of contract events, 400 footprint entries, 200 write entries, 132,096 B written and a transaction size of 132,096 B (evidence document, section 2). The event limit counts the events that a transaction emits and the return value of its top-level call (stellar-docs, "Fees, Resource Limits, and Metering").

The result (evidence document, sections 1, 3 and 4):

- Every shape that D7-01 names fits in one transaction, in simulation and when applied, with the launch list held: the open and the close of a short on each of the four hop types, a withdraw while short, and the DeFindex deposit, withdraw, rebalance and rescue with the short open.
- Among those shapes, the largest use of a limit is 43.4% of memory, by a DeFindex withdraw with a collateral release (row `dfx-withdraw-release`).
- **Events bind an open and a close.** On one hop the binding resource leaves between 68.4% and 73.0% of its limit free. It is the event size on a Soroswap, Aquarius or Comet hop, and memory on a SushiSwap V3 hop. A swap split over the four venues uses 50.4% of the event limit on a close and 49.7% on an open (rows `close-split-four` and `open-split-four`).
- **Memory binds a withdraw and every DeFindex call.** A withdraw while short leaves 83.8% of the memory limit free from spot and 78.9% with a collateral release. A DeFindex call asks the adapter for its balance up to five times, and each answer values the vault.
- **Not every shape that the contract allows fits.** A plan holds up to 8 actions (`execution.rs:395`) and a swap up to 15 routes of 4 hops (section 11). A plan of many legs with many routes exceeds the event limit; section 10.1 gives the route count at which one swap reaches it. The contract's bounds stay as they are, and the keeper bounds every plan by simulating it (D9-03).
- `unwind` was not among the measured shapes. D7-10 measures it (section 10.2).

Two facts about the figures (evidence document, section 6):

- Memory is between 2.2% and 6.9% higher when a transaction is applied than in its simulation. A shape near the memory limit can pass simulation and fail when applied.
- The event figure of a simulation leaves out the return value, which the limit counts: this is the difference of 4 to 320 B between the two columns of the evidence. The applied figure is the one to cite for events.

**The rule for a new event.** An event added to an `execute`, an `unwind`, a withdraw, a deposit or a call of the adapter is measured with the harness of D7-01 (`tools/d7-01-harness/`, which enters the repository with D7-05) on the build that adds it, and its figure is reported beside the one of C1. The measurement reports every resource, because the one that binds differs by path. On the measured rows the event size binds an `execute` on a Soroswap, Aquarius or Comet hop, and memory binds an `execute` on a SushiSwap V3 hop, a withdraw and every DeFindex call. No row measured `unwind`. The one direct deposit into the vault is a setup step on an empty vault, and the deposits measured with the short open go through DeFindex. Today this concerns the `position` events of a withdraw and of the auction-deletion request (D7-08, D7-10), the adapter's three events (D7-11) and whatever D7-06 and D7-07 change in what an `execute` emits.

## 6. Target v2

Built in D7-07 (contract) and D9-02 (quant mirror). Both run the fixture of section 6.9.

### 6.1 Fields

**Decided** (Q23, P5): one target format, a signed XLM weight, no collateral field.

Target v2 has the twelve fields of target v1 (`types.rs:130-143`). One type changes.

| Field | Type | Meaning |
| --- | --- | --- |
| `network` | `BytesN<32>` | Network id |
| `vault` | `Address` | The vault |
| `epoch` | `u64` | Strictly increasing per published target (`execution.rs:555`) |
| `expiry` | `u64` | Between now and now plus 86,400 seconds (`execution.rs:66-67`) |
| `model`, `dataset` | `BytesN<32>` | Hashes of the model and of its data |
| `holdings` | `BytesN<32>` | Hash of the vault's raw balances and pool positions at publication (`execution.rs:40-50`) |
| `assets` | `Vec<Address>` | The configured assets, in the configured order |
| `weights` | `Vec<i32>` (was `Vec<u32>`) | One net weight per asset, in basis points of equity |
| `yield_bps` | `u32` | Share of the residual to supply to Blend for yield, at most 1,000 |
| `equity`, `supply` | `i128` | Equity and fee-adjusted share supply at publication |

### 6.2 What a weight means

A weight is the asset's net position as a share of equity: spot plus Blend supply plus Blend collateral, less Blend debt, valued at the vault's marks. This is what the distance already measures (`execution.rs:158-159`); the baseline comment "spot plus supply" (`types.rs:139`) is narrower than the code.

The XLM weight keeps its 250 bps buffer, as in target v1. With an XLM weight `x`:

- `x − 250` is the trend exposure when `x` is at least 250.
- `250 − x` is the short notional when `x` is below 250. With the 250 bps buffer held in spot, the vault owes that notional as XLM debt.

The spot floors do not change: an execute may not lower the spot value of USDC or of XLM below the smaller of its value before and 2.5% of equity (`execution.rs:608-616`).

### 6.3 Weight rules

The checks that bind a target to the vault, the network, the time, the equity, the supply and the holdings are unchanged (`execution.rs:64-90`). The weight rules are these. A breach reverts with `Target`. The identifiers are those of the fixture.

| Rule | Asset kind | Rule in v2 | In v1 |
| --- | --- | --- | --- |
| `W-XLM` | Xlm | With `borrowing` on: `250 − max_debt_bps ≤ x ≤ 4,000`. With it off: `250 ≤ x ≤ 4,000` | `250 ≤ x ≤ 4,000` (`execution.rs:109-113`) |
| `W-RISK` | Risk | `0 ≤ w ≤ 4,000` | `w ≤ 4,000`, unsigned (`:114-118`) |
| `W-RESERVE` | Reserve | `w ≥ 0` | Unsigned (`:119`) |
| `W-REWARD` | Reward | `w = 0` | Same (`:120-124`) |
| `W-SUM` | All | The weights sum to 10,000 | Same (`:127`) |
| `W-USDC` | Settlement | `w ≥ 250`, and `w − 250 ≥ floor(R × yield_bps / 10,000)`, with `R` as in section 6.4 | `w ≥ 250` and `w − 250 = floor(R × yield_bps / 10,000)` (`:103-108`, `:127`) |
| `W-YIELD-CAP` | — | `yield_bps ≤ 1,000` | Same (`:70`) |
| `W-YIELD-POOL` | — | `yield_bps > 0` needs a pool that lists USDC | Same (`:130-132`) |
| No rule | All | A single weight may exceed 10,000 | Any weight above 10,000 is refused (`:96`) |

**Decided** (A115, Q23): only XLM can be short. `W-RISK` and `W-RESERVE` refuse a negative weight for any other asset.

**Settled here (S2).** The lower bound of `W-XLM` is the lowest weight whose short notional fits under the debt bound while the vault holds its XLM buffer. A lower weight could never be reached, because the position check refuses debt above `max_debt_bps` of equity (`execution.rs:495-497`).

**The floor of the USDC weight is its own check.** `W-USDC` states `w ≥ 250`, as v1 did. The second part of the rule does not give it: with `R` negative and `yield_bps` above zero, the floor of the negative product is below zero, and a USDC weight of 249 with no Reserve weight would pass. With the floor stated, `R` is never negative, because no Reserve weight is negative (`W-RESERVE`). The text and an implementation then cannot differ on how a negative product is rounded. The prototype of D7-01 checks both parts.

**The baseline refusal of a weight above 10,000 is removed.** With a short the weights still sum to 10,000 while the XLM weight is negative, so the USDC weight or a Reserve weight can be above 10,000: an XLM weight of −2,750 with no Risk weight leaves 12,750 for USDC and the reserve. The baseline line that refuses any single weight above 10,000 (`execution.rs:96`) would refuse targets that the rules above accept, and D7-07 removes it. Every weight stays bounded: from below by its own rule, and from above by the sum rule and the lower bound of `W-XLM`, at 14,750 for the largest `max_debt_bps` that section 4.2 allows.

### 6.4 Residual and yield limit

**Decided** (A42, A118; D7-07): the yield cap stays, and USTRY stays the residual reserve.

The residual `R` is what is neither trend exposure nor a 250 bps floor:

`R = (sum of Reserve weights) + (USDC weight) − 250`

By the sum rule and with one XLM asset, this equals `9,500 − (sum of Risk weights) − (x − 250)`, the expression that the yield limit uses today (`execution.rs:137-149`). With a short, `x − 250` is negative and the residual grows by the short notional: the proceeds of the short sale are cash.

**Settled here (S3).** The target check and the yield limit both compute `R` from the Reserve and Settlement weights. The values are equal for the launch list. The baseline expression assumes exactly one XLM asset, which the constructor does not require, and its unsigned subtraction cannot hold a negative trend.

The yield limit is unchanged in value:

`yield_limit = floor(equity × R × yield_bps / 100,000,000)`

It is the largest USDC supply to Blend that the target allows. The rule of A112 is unchanged (`execution.rs:480-492`): an execute with a Supply may not end above the limit, and one without may end at most `max_slippage_bps` of the limit above it, unless it only withdraws.

### 6.5 The USDC weight, and why no new field is needed

This is the detail that Q18 leaves to this document.

**The problem.** In target v1 the USDC weight is fully determined: 250 bps plus the yield share, by the equality at `execution.rs:127`. Spot USDC is therefore always targeted at exactly 250 bps. The revision needs more USDC than that, for three uses:

1. the keeper's buffer of spot USDC for exits (Q18);
2. the collateral of a short, which is USDC in Blend (Q23);
3. the proceeds of the short sale, which stay as spot USDC (A117).

The second and third are not optional. Under the equality, the sale of borrowed XLM for USDC would close the XLM gap and open an equal USDC gap, so the distance would not fall and the execute would revert (`execution.rs:605`). The collateral could come only out of the 250 bps of spot USDC, which the spot floor refuses (`execution.rs:608-616`). No short can be opened while the equality stands.

**Settled here (S1).** Target v2 adds no field. The equality becomes a lower bound, rule `W-USDC`: the USDC weight must cover the floor and the yield share, and may exceed them. The excess is free USDC. It is held as spot (buffer, proceeds) or as Blend collateral; the Reserve weight is lower by the same amount.

**Why this is enough.** The yield supply already has its own field, `yield_bps`. The yield limit is computed from it and from the residual, and never from how the residual is split between USTRY and USDC (`execution.rs:135-153`). The only place that tied the USDC weight to `yield_bps` was the equality. Loosening it frees the buffer and leaves the yield cap exactly where A42 set it: for the same Risk and XLM weights, the limit is the same number as in v1.

**What free USDC can do.** It adds no new path for funds. It can sit as spot; it can go to Blend supply only up to the yield limit; it can go to Blend collateral only while there is debt and only up to the health ceiling (section 6.7).

**Rejected: a separate yield-supply field.** A field such as a supply weight, with the USDC weight left free, would also work. It was rejected because it would state the supply twice (once as a share of equity, once through `yield_bps` and the residual), would need a new check to restate the 10% cap, and would change the wire layout for no gain.

**Rejected: keep the equality and let the keeper under-supply.** The buffer would be capped at 10% of the residual, every unit of buffer would be a unit not supplied, and a permanent distance would remain. It also cannot carry collateral or proceeds, for the reason given above.

### 6.6 Distance

Unchanged in form (`execution.rs:155-173`): the sum over the assets of the absolute difference between net value and desired value, plus the absolute difference between the USDC supply and the yield limit. An execute must lower it (`execution.rs:605`).

**Settled here (S4).** The desired value of a negative weight is `−floor(equity × |w| / 10,000)`: the magnitude is rounded down, so the value is rounded toward zero. The baseline helper refuses a negative operand (`math.rs:30-32`), so the sign is handled outside it. The fixture holds the desired values of each vector.

Two consequences, both from the form of the distance:

- Collateral and Release move USDC between spot and collateral, and Borrow and Repay move XLM between spot and debt. By the form of the distance, none of them changes a net value by more than a rounding remainder, so none of them is what brings the holdings to the target. The remainder exists: a release burns pool tokens rounded up, so the USDC that the vault counts falls by it (evidence document, section 8, which infers it from the prototype's code). An execute that opens or closes a short therefore pairs them with the swap that does, as the shapes of section 10.1 do: Collateral, Borrow, Swap to open; Swap, Repay, Release to close.
- Raising spot USDC ahead of a short, by selling reserve into USDC, does lower the distance when the target's USDC weight asks for it. Collateral can be funded that way over several executes before the short opens.

**Measured.** An execute whose one leg is a Collateral is refused with `Target` at the distance rule; the measurement and its re-run both show it (evidence document, section 8, row `rule-collateral-only`). An execute whose one leg is a Release was refused in the measurement (row `rule-release-only`) and passed simulation in the re-run, on another state (evidence document, section 8). Whether a Release-only execute is refused therefore depends on state: with the remainder above, the distance falls when USDC is above its target and rises when it is below, and the rule refuses only a distance that does not fall. It is not a rule of this document, and no test or plan may rest on it. D7-07 and D7-08 report what decides it (section 16.3). Leftover collateral is released with `unwind`, which accepts a Release alone (section 10.2).

### 6.7 Position checks on the state an execute leaves

**Decided** (Q23; reading 14, confirmed by A163). All of these run once, after the last leg, where `check_positions` runs today (`execution.rs:618-623`). They are checks on the state that the execute leaves, not on each leg. An execute opens a short with the legs Collateral, Borrow, Swap in that order, and when the Collateral leg runs there is no debt yet: checked leg by leg, that leg would be refused and no short could open in one execute.

| Check | Rule | Baseline |
| --- | --- | --- |
| Per-asset cap | The gross value (spot, supply and collateral) of each Risk and XLM asset is at most 40% of equity, with `borrowing` on or off | Applied only with `borrowing` off (`execution.rs:471-476`) |
| Debt bound | Debt, on the vault's marks, is at most `max_debt_bps` of equity | Same (`:495-497`) |
| Health floor | While there is debt, health is at least `min_health_bps` | Same (`blend.rs:174-182`) |
| Collateral needs debt (new) | If the plan holds a Collateral action, the pool position has debt | — |
| Health ceiling (new) | If the plan holds a Collateral action, health is at most `max_health_bps` | — |
| Yield cap | As section 6.4 | Same (`:477-493`) |

There is no gross cap: total exposure is bounded by the per-asset caps and the debt bound (Q23).

**Settled here (S11).** Health is the quotient that the floor check uses: risk-weighted collateral times 10,000, divided by risk-weighted debt, rounded down, on the pool's own oracle (`blend.rs:118-172`, `:177`). The two new checks run when the plan holds at least one Collateral action. A breach reverts with `Limit`. Collateral left without debt by an execute that adds none, for example between a Repay and a later Release, is not refused; the keeper releases it with `unwind`.

Health is read from the pool once in an execute, and the one value serves the floor and the ceiling. The ceiling adds no pool read. The prototype of D7-01 is built so (its `blend.rs`, `healthy`; the evidence document names the prototype's branch and commit under "Where things are"), and the open and close figures of section 10.1 include it.

Two checks run on each leg, because they concern the leg itself:

- **Decided** (Q23, P5): a Collateral or Release names USDC, and a Borrow or Repay names the XLM asset. Anything else reverts with `Invalid`. The baseline accepts any pool asset (`execution.rs:266-274`).
- Unchanged: with `borrowing` off, Collateral, Release and Borrow revert with `BorrowingDisabled` (`execution.rs:269-271`); each leg is at most `max_leg_bps` of equity (`:444-446`).

**A fact for the limits.** Every leg counts toward the turnover window at its full value, Blend legs included (`execution.rs:439-447`). Opening a short therefore uses turnover equal to the collateral posted, plus the amount borrowed, plus the amount sold. The turnover and leg limits of limits-v1 were derived from swap statistics; D7-31, D9-06 and D8-09 size them with this in view. Section 10.1 gives the measured turnover of one slice.

The shapes these checks assume, and the one pool call for each Blend leg, are settled (section 10.1).

### 6.8 Wire encoding and hash

**Settled here (S5).** The target hash is the SHA-256 of the Soroban XDR of the tuple `(Symbol("target_v2"), Target)`. The baseline uses the tag `target_v1` (`execution.rs:34-38`); the quant encoder mirrors it (`etesia-quant/src/etesia_quant/vault_contract.py:50-91`).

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

A target for four assets is 728 bytes. The only differences from v1 are the tag and the type of each weight (tag 4 in place of tag 3).

### 6.9 The shared fixture

The fixture is [`fixtures/d7-target-v2.json`](../fixtures/d7-target-v2.json). The contract test of D7-07 and the mirror test of D9-02 both read it. It holds:

- `context`: four synthetic assets in canonical order (Risk, Settlement, Reserve, Xlm, so that the order of kinds is not the order of the rules), `borrowing` on, `max_debt_bps` 3,000, and a pool that lists USDC and XLM.
- `vectors`: seven accepted targets. Each has the target, its XDR in base64, its SHA-256, and the derived values of this section under `expect`: the residual, the yield share, the free USDC, the short notional, the yield limit and the desired value of each asset.
- `rejections`: eleven weight sets that the target check refuses. Each breaks exactly one rule of section 6.3, named in `rule`. No rejection names `W-REWARD`: the context has no Reward asset, so D7-07 and D9-02 test that rule in their own suites (section 16.3). The same holds for an accepted target with a single weight above 10,000.

| Accepted vector | What it shows |
| --- | --- |
| `long_floor_only` | Long only, USDC at its floor |
| `long_yield_at_cap` | The one USDC weight that v1 accepted for these weights |
| `long_with_buffer` | 500 bps of free USDC, with the same yield limit as the vector before |
| `flat_xlm` | XLM at its buffer |
| `short_against_buffer` | An XLM weight between 0 and 250 |
| `net_short` | A negative XLM weight with a yield supply |
| `short_at_debt_bound` | The lowest XLM weight that the context accepts |

**How it was checked.** Three encoders agree on every accepted vector: the primitives of the quant encoder, extended only by the signed weight and the new tag; the `stellar-sdk` XDR builders; and the Stellar CLI, which decodes the bytes back to the same values. The quant encoder was first run on the v1 fixture and reproduced its hash. The contract's own `to_xdr` was not run here; D7-07 closes that when the fixture passes in the contract.

The fixture binds a target's bytes and weight rules. The checks that depend on the vault's live state (equity and supply drift, the holdings hash, the expiry) are tested by D7-07 and D9-02 in their own suites, as they are for v1.

## 7. Upgrade, lock, migration and configuration call

D7-03 (vault and pricing) and D7-28 (configuration call) are built. Their names and signatures below are final, as built at `f9afa3f`. The adapter's part (D7-11) is not built, and its names stay provisional (section 16.1).

### 7.1 `upgrade`

**Decided** (P2, T3-Q1).

- `upgrade(new_wasm_hash: BytesN<32>)` is the only place in the contract that changes the executable.
- It requires the admin's authorization. The admin is the address in `Config.admin`; no address is written in code. As built, the address is read by its field name, without decoding `Config` (section 4.2).
- There is no delay and no second key.
- It reverts with `Locked` once the lock is set.
- It publishes the `upgrade` event.
- As built: it runs whatever the stored schema version is, so that a second upgrade can roll back a release whose migration fails or is never sent (`upgrade.rs:53-66`, as built; `upgrade_tests.rs`, `an_upgrade_without_its_migration_is_rolled_back_by_a_second_upgrade`).

The executable is replaced by `env.deployer().update_current_contract(ContractExecutable::Wasm(hash))`. The new WASM must already be uploaded, and the contract's address does not change (stellar-docs, "Upgrading Wasm bytecode for a deployed contract"). As built and tested on `soroban-sdk` 29.0.1: the call is the one above, instance and persistent storage are equal entry for entry before and after it, and the constructor does not run again (`upgrade_tests.rs`, `the_sdk_update_call_replaces_the_executable_keeps_storage_and_does_not_run_the_constructor_again`).

Every release before the lock keeps a working `upgrade` and `lock`. A release that lost them could not be fixed.

**A condition at deployment.** The same SDK call also accepts an executable that is an external reference in place of a WASM hash (protocol 28, CAP-85: stellar-docs, "Software Versions"; `soroban-sdk` 29.0.1, `src/deploy.rs:301-325`). A contract that runs from a reference runs whatever code the owner of the reference sets, without any call of the contract. `upgrade` only ever passes a WASM hash, and the built vault and pricing WASM do not import the host functions that a reference needs, so no call of either contract can move it onto a reference (the test `the_only_executable_change_is_the_wasm_update_inside_upgrade`, in `upgrade_tests.rs` for the vault and in `pricing/tests.rs` for the pricing contract). A contract cannot check how its own instance was created. What this section and section 7.3 say therefore holds for an instance created from a WASM hash, and the deployment runbook, the lock runbook and the monitor check that each instance's executable is a hash and not a reference (D7-26, D7-32, D9-07).

### 7.2 Migration

**Decided** (P2, T3-Q4).

- A migration is gated on the schema version and is idempotent: a second run is a no-op.
- It requires the admin's authorization and reverts with `Locked` once the lock is set.
- Between an upgrade and its migration, no other entry point runs on the old layout.
- It publishes the `migrate` event.

**As built** (`upgrade.rs:77-110`; `storage.rs:70-85`; both as built):

- **The schema gate.** Every entry point and view except `upgrade`, `migrate`, `locked` and `schema_version` reverts with `Schema` while the stored schema version differs from the code's. The other way to keep entry points off the old layout, an upgrade and its migration in one transaction, would need a helper contract, because a transaction carries one contract call. The gate needs none, and it also covers a migration that fails or is never sent.
- `migrate(config: Config)` takes a whole `Config`. The caller reads `config()`, changes listed values and sends it back; a difference in any value outside the list is refused.
- With the stored schema version behind the code's, `migrate` writes `config` under the rules below, sets the stored version to the code's and publishes `configure`, then `migrate` (section 5.1).
- With the two versions equal, it does nothing and publishes nothing. It still requires the admin and still reverts after the lock.
- With the stored version ahead of the code's, it reverts with `Schema`. Only `upgrade` runs on such storage.

What a migration may write is a closed list.

| May write | May never write |
| --- | --- |
| The numeric limits: `max_price_age`, `max_slippage_bps`, `max_leg_bps`, `max_turnover_bps`, `max_loss_bps`, `cooldown` | `usdc` |
| The short switch and bounds: `borrowing`, `max_debt_bps`, `min_health_bps`, `max_health_bps` | Balances and allowances |
| `oracle`, `router`, `route_contracts`, `pool`, `pool_assets` | Share supply |
| The asset list | Fee accounting: `high_water`, `last_fee`, the two dust values |
| | Roles and fee terms, which change only through the timelock |

Refusals:

- A value outside the bounds of section 4.2.
- The removal of an asset while the vault holds any of it: spot, supply, collateral or debt.
- A change of `pool`, or the removal of an asset from `pool_assets`, while the vault has a position there.

As built, each refusal reverts with `Invalid`, and so does any difference in `usdc`, in a role or in the fee terms (`upgrade.rs:12-33`, as built). The holdings are read without the reward gate, so an unclaimed Blend reward does not block a migration or a configuration call (`upgrade.rs:23-24`, as built; `configure_tests.rs`, `a_pending_reward_does_not_block_configure_or_migrate`). Section 7.4 states a property of the first refusal.

A layout conversion is not a write of this list: re-encoding the same values in a new shape, adding a new field with its value, and removing the stored target (section 4.3) are how a shape change ships (P3). Two effects of a migration and of a configuration call are not writes of the list either: the removal of the stored target when the asset list changes (S6) and the raise of `State.version` (S7). Both follow from the write itself, because without them a target or a plan built for the old configuration would run against the new one. D7-12 tests the refusals and that every other stored value is equal before and after.

### 7.3 `lock`

**Decided** (P2, T3-Q2, DT-3).

- `lock()` requires the admin's authorization and takes effect at once.
- It sets a flag that no entry point clears. The lock is permanent.
- After it, `upgrade`, the migration and the configuration call revert with `Locked`.
- After it, the timelocked fee change, role change and Resume keep working. This needs no code: they do not pass through the locked paths (`governance.rs:21-29`, `:79-101`).
- It publishes the `lock` event, with the data `true`.
- As built: a second `lock` reverts with `Locked`, and `lock` reverts with `Schema` while a migration is pending, because a lock set in that window would leave the vault unusable for good (`upgrade.rs:67-76`, as built; `configure_tests.rs`, `lock_is_refused_while_a_migration_is_pending`).

The lock covers every change of executable, because the only call site is inside `upgrade`; section 7.1 gives the condition at deployment on which this rests.

**The vault's lock does not cover the pricing contract.** The vault does not read whether its pricing contract is locked, and its own `lock` does not check it. A locked vault whose pricing contract is not locked still has an NAV that the pricing authority can change by an upgrade (section 7.6). The lock runbook therefore locks both contracts in one step (D7-32), and the operations runbook says so (D7-27). A holder reads `locked()` on each of the two contracts.

### 7.4 Configuration call

**Decided** (T3-Q13). Built in D7-28.

- One direct call by the admin, with no delay.
- It writes values of the same list as a migration (section 7.2), within the same bounds, and with the same refusals.
- It reverts with `Locked` once the lock is set.
- It publishes the `configure` event.
- As built: `configure(config: Config)` takes a whole `Config`, as `migrate` does, and the two share one writer. It reverts with `Schema` while a migration is pending (`upgrade.rs:111-118`, as built).
- It is the path of limits-v2 (D7-30) and of any revised limit before the lock.

The on-chain values are an outer envelope. The operating limits live in the keeper and stay changeable after the lock.

**Settled here (S7).** The configuration call and a migration raise `State.version`, as `apply_change` does (`governance.rs:104-109`). A plan built under the old configuration then reverts with `Replay` (`execution.rs:578-580`) and the keeper rebuilds it. A change of the asset list also removes the stored target (section 4.3). Section 7.2 says why neither effect is a write of the list.

**A property of the held-asset refusal.** The removal of an asset is refused on any spot balance that is not zero (`upgrade.rs:27`, as built). Anyone can send one unit of a listed token to the vault. From then on the configuration call, and a migration, refuse to remove that asset. Before the lock, the way around it is an upgrade to a release that handles that balance. After the lock the asset list cannot change in any case.

### 7.5 Views

**Decided** (P2). Three views, on the vault and on the pricing contract:

| View | Returns |
| --- | --- |
| `locked()` | Whether the lock is set |
| `schema_version()` | The stored schema version |
| `authority()` | The address that may upgrade: on the vault, `Config.admin`; on the pricing contract, its stored authority |

As built:

- `locked()` and `schema_version()` answer whatever the stored schema version is, on both contracts. The pricing contract's `authority()` does too, because the authority has its own key.
- The vault's `authority()` is behind the schema gate: it reverts with `Schema` while a migration is pending (`upgrade.rs:125-128`, as built). It could leave the gate, since the admin can be read by its field name (section 4.2). Whether it does is left to D7-11, whose `upgrade` reads it (section 16.3).

The adapter reads the vault's `authority()` and `locked()` (section 12.4), so as built its `upgrade` cannot run while a vault migration is pending. The monitor and the Builder's status panel read all three (D9-07, D7-24).

### 7.6 Pricing contract

**Decided** (DT-11, T3-Q3, DT-28; reading 15, confirmed by A163).

- The pricing contract stores the cold wallet's address, supplied at its construction, and its own lock flag. It holds no reference to the vault (`pricing/types.rs:52-55`).
- It has its own `upgrade`, `lock` and views, with the rules of sections 7.1, 7.3 and 7.5 under that stored address.
- Its lock is called in the same step as the vault's (D7-32), because whoever can replace the pricing code sets the vault's NAV.
- Its migration may write the source mappings and the stored authority address. It may never write `usdc`, and it refuses every other write. D7-03 builds the migration, and D7-12 tests that it refuses a write to `usdc` and to anything outside the two listed items.
- It has no configuration call.
- No function replaces the stored authority. A multisig is added to the same account, so the address stays (DT-13). A move to another wallet before the lock is made by a pricing upgrade whose migration writes the new address. No such migration is built now.

A move of the vault's admin by the timelocked role change does not move the pricing authority. The runbook pairs the two (D7-27).

**What the authority can do until the pricing lock.** The source mappings set the marks, and the marks set NAV. Until the pricing contract is locked, its authority can therefore change how every asset is priced, by an upgrade and its migration. DT-11 and T3-Q4 do not say what a pricing migration may write; the list above is reading 15 of the plan, to which DT-28 added the authority address. The vault does not check that its pricing contract is locked (section 7.3).

**As built** (`pricing/lib.rs:91-98`, `:138-199`, as built):

- `__constructor(c, authority)` stores the address it is given and asks for no authorization. Only that address can upgrade, so a wrong address at construction cannot be corrected.
- `migrate(c: Config)` takes a whole configuration. It returns the error `Config` for a `c` that fails the constructor's checks or changes `usdc`. With the stored schema version behind the code's it stores `c` and the version and publishes `migrate`; with the two equal it does nothing; with the stored version ahead it returns `Schema`.
- `config`, `config_hash`, `diagnose` and `mark` return `Schema` while a migration is pending, so the vault's priced calls revert in that window (`pricing/tests.rs`, `between_an_upgrade_and_its_migration_every_priced_call_refuses`). `upgrade`, `migrate` and the three views are outside the gate: `migrate` reads the stored version itself (`pricing/lib.rs:165-190`, as built).
- `lock` returns `Locked` if the lock is already set and `Schema` while a migration is pending.
- The interface is eleven functions, and none replaces the authority (`pricing/tests.rs`, `no_function_replaces_the_authority`).

### 7.7 Adapter

**Decided** (T3-Q3, adapter). The adapter has an `upgrade` and stores neither authority nor lock. Section 12.4 gives the rule.

## 8. Fees

**Decided** (DT-23, DT-30, DT-3; reading 26, confirmed by A163). Built in D7-03 (`types.rs:10-11`, as built).

| Item | Value |
| --- | --- |
| `MAX_MANAGEMENT_BPS` | 300, against 200 at the baseline (`types.rs:10`) |
| `MAX_PERFORMANCE_BPS` | 3,000, against 2,000 at the baseline (`types.rs:11`) |
| Launch values | 200 and 2,000 bps, entered in the mainnet manifest (D7-22) |

- The fee arithmetic is unchanged (`fees.rs:20-78`). The management fee accrues with time on the whole NAV. The performance fee is taken on the gain above a per-share high-water mark, with no hurdle. Both are paid to the recipient in new shares.
- A fee change is announced by the admin, waits 34,560 ledgers, can be cancelled by the guardian, and is applied by the admin (`types.rs:12`; `governance.rs:21-29`, `:60-70`, `:79-84`). It can lower the fees, keep them, or raise them up to the ceilings.
- This holds before and after the lock. Before the lock only an upgrade can change the ceilings; after it nothing can.
- A fee change above either ceiling reverts with `Invalid` (`fees.rs:9-16`).

## 9. Exits and NAV availability

### 9.1 Withdraw while short

**Decided** (A117, Q18, P6, A164). Built in D7-08.

A withdraw or a redeem of `a` USDC runs in this order:

1. Fees are settled and the shares to burn are computed, as today (`lib.rs:433-438`).
2. If spot USDC is below `a`, the vault releases the difference from its Blend collateral, in one pool request.
3. The vault pays `a` to the receiver.
4. The vault checks the bound on the state it leaves: debt, on the vault's marks, is at most `max_debt_bps` of the remaining equity (the lines of `execution.rs:495-497`), and health, on the pool's own oracle, is at least `min_health_bps` (`blend::check_health`). The stricter of the two decides.

What a withdraw never does:

- It does not swap.
- It does not repay or close any part of the short.
- It does not bring back idle Blend supply. The keeper does that with `recover_supply`.

The bound applies to every withdraw while debt is open, including one paid from spot alone: the payout lowers equity, so the debt ratio rises (A164). It holds for health as for the debt ratio: while health is below `min_health_bps`, every withdraw reverts, one paid from spot alone included, until the keeper has deleveraged.

**Settled here (S10).** A withdraw that cannot be paid from spot plus releasable collateral, or that would breach the bound, reverts with `Liquidity`. The baseline's refusal of any withdraw while debt or collateral is open is removed (`lib.rs:99-105`). The error also covers a release that the pool cannot pay because its cash is short. The prototype of D7-01 does not test the pool's cash before the release of step 2, so there the pool's own error would surface; D7-08 builds the test, on the rule of section 9.2, and tests a withdraw with pool cash short.

**Settled here (S14).** A collateral release inside a withdraw is not a plan leg: it does not count toward the turnover window and is not bounded by `max_leg_bps`.

**Measured** (evidence document, sections 3 to 5). The state of these rows: equity of about 100,000 USDC, collateral 7,050.92 USDC, debt 28,203.70 XLM, health 14,250 bps against a floor of 12,500.

- **A withdraw while short fits, with the bound checked on every payout.** Paid from spot: 23,555,298 instructions (5.9%) and 6,779,007 B of memory (16.2%). With a collateral release in one pool request: 33,106,658 instructions (8.3%) and 8,840,475 B of memory (21.1%). Memory binds, with 83.8% and 78.9% of its limit free (rows `withdraw-spot` and `withdraw-release`).
- **The DeFindex withdraw through the adapter fits.** From spot: 63,140,551 instructions and 16,104,506 B of memory (38.4%). With a collateral release: 72,572,035 instructions and 18,185,663 B (43.4%) (rows `dfx-withdraw-spot` and `dfx-withdraw-release`). The DeFindex rescue fits when the strategy's balance is inside the bound: 72,967,506 instructions and 18,085,894 B (43.1%) (row `dfx-rescue`). Section 12.5 says what a rescue does above the bound.
- **What the bound costs.** The same withdraw of 1,000 USDC from spot simulates at 11,077,426 instructions and 3,107,169 B of memory on a vault with no debt, against 23,816,735 instructions and 6,529,623 B while short. The check adds 3.2% of the instruction limit and 8.2% of the memory limit (simulation; evidence document, section 5, and `withdraw-without-debt.json` in its folder).

### 9.2 `max_withdraw` and `max_redeem`

**Decided** (P6, A164). `max_withdraw(owner)` returns the smaller of the owner's claim and spot USDC plus the collateral that can be released.

The collateral that can be released is the largest amount that keeps the bound of section 9.1, step 4, after the payout. It is limited by four things:

- the health floor, on the pool's oracle;
- the debt bound on the remaining equity, which also limits the payout as a whole;
- the USDC that the pool can pay out;
- the pool's minimum collateral. The pinned pool holds a `min_collateral` in its configuration (50000000 in its oracle's base on the mainnet pool; D7-19 fact sheet, "Blend pool", ledger 65,910,374). The measurement found that the pool refuses a position with debt whose collateral falls below it, and its prototype counts it (the prototype's `blend.rs`, `releasable`; the evidence document names the prototype's branch and commit under "Where things are"); without it the returned amount could fail. The pool source was not re-read for this rule, and D7-08 cites it when it builds the limit.

Rules:

- It is rounded down. A withdraw of the returned amount must succeed in the same ledger state.
- A release burns pool tokens rounded up, so the amount under the debt bound and the health floor is lowered by one unit of the pool's rate.
- It returns 0 for the vault's own address and when equity is not positive, as today (`lib.rs:342-343`).
- It returns 0 while health is below `min_health_bps`. This follows from the bound on every payout (section 9.1).
- `max_redeem` follows from it as today (`lib.rs:352-359`).

**Measured** (evidence document, sections 3 and 5). With the rounding margin, a withdraw of exactly the returned amount passes simulation on the same state (row `max-withdraw-exact`): `max_withdraw(owner)` returned 46,886.96 USDC, which is spot of 46,021.05 plus a release of 865.90. The read itself simulates at 19,851,832 instructions (5.0%) and 5,933,180 B of memory (14.1%) while short (row `max-withdraw`).

**The pool-cash rule is left to D7-08.** The prototype takes the pool's USDC balance as the third limit. A withdrawal of supplied or collateral USDC above the pool's free balance fails (D7-19 fact sheet, "Blend pool": free USDC was 21,584 at ledger 65,910,374). Whether the pinned pool also bounds a collateral withdrawal by its utilisation was not read: the source read of D7-15 does not cover it. D7-08 reads the rule at the pool source, builds it, and tests a withdraw with pool cash short (section 16.3).

Above the bound, the Builder shows the maximum and reports the owner and the amount to the backend. The backend checks them on chain and unwinds as A121 allows, and the user retries (T3-Q30; D9-04, D7-24). The contract has no request call for this.

### 9.3 NAV availability

**Decided** (Q19, Q20). Built in D7-09.

| Condition | Priced calls, the adapter's `balance` included |
| --- | --- |
| A mark is stale, missing or not positive | Revert with `Pricing`, as today (`pricing.rs:23-37`) |
| Equity is not positive | Revert with `Insolvent`, as today (`pricing.rs:196-202`) |
| The pool reports a position outside `pool_assets`, or a negative one | Revert with `ExternalClaim`, as today (`pricing.rs:148-158`) |
| A BLND reward is pending | No longer revert. The baseline reverts with `Rewards` (`pricing.rs:128-140`) |

- Unclaimed BLND is valued at zero.
- There is no Reward asset at launch. If emissions start, a Reward asset is added by upgrade before the lock; after the lock it cannot be added.
- No substitute value is ever returned for NAV. A revert costs nobody; a wrong share price is a loss for someone.

A115 asks for a `balance()` that does not revert. Q19 reads that as met once the avoidable revert, the reward one, is removed.

`redeem_in_kind` is unchanged. It works only when the vault has no Blend supply, collateral or debt (`pricing.rs:204-212`), so only once the backend has closed every Blend position, the yield supply included.

## 10. Short mechanics, kill switch and liquidation backstop

### 10.1 Blend requests

Each Blend leg is its own pool call with one request, as today (`execution.rs:336-348`). The request types are unchanged: 0 supply, 1 withdraw, 2 collateral, 3 release, 4 borrow, 5 repay.

The decided shapes are:

| Shape | Legs, in order |
| --- | --- |
| Open a short | Collateral, Borrow, Swap of XLM for USDC |
| Close a short | Swap of USDC for XLM, Repay, Release |

A larger short opens and closes in slices, one execute per slice (D9-03).

**Measured** (evidence document, sections 3, 5 and 8). Both shapes were measured on each of the four accepted hop types.

- **One pool call for each Blend leg stands.** An open on one hop uses between 46.4M and 56.3M instructions (11.6% to 14.1%), between 10.41 MB and 11.35 MB of memory (24.8% to 27.1%) and between 4,320 and 5,116 B of events (26.4% to 31.2%). A close of part of a short uses between 46.4M and 55.9M instructions, between 10.43 MB and 11.34 MB of memory and between 4,376 and 5,172 B of events. The binding resource leaves between 68.4% and 73.0% of its limit free.
- **Batching was measured and is not needed.** With adjacent Blend legs of a plan in one pool call, an open or a close saves between 2.02M and 2.16M instructions and between 493 and 500 KB of memory: about 0.5% of the instruction limit and 1.2% of the memory limit. It does not change the event size, which is the binding resource (`runs/r2/batch-minus-default.md` in the evidence folder). The one batching in the design is the auction-deletion request of section 10.3.
- **The collateral-staging execute was not needed** and was not built: no shape failed. The contingencies of T3-P3 and the fallback of A115 are not needed on resource grounds.
- **The turnover of a slice.** Blend legs count toward turnover at full value (section 6.7). Opening one slice of 50 bps of equity, with collateral posted at twice the debt, moved the turnover window by 2,014.63 USDC on an equity of about 100,000 USDC: the collateral (1,007.31) plus the borrow and the swap at the mark (503.66 each). Such a slice uses about 200 bps of the turnover window to open and as much to close.
- **Routes and the event limit.** A swap split over two routes, Aquarius and SushiSwap V3, leaves 63.8% of the event limit free on the open and 63.5% on the close. Split over the four venues it leaves 50.3% and 49.6%. Each further one-hop route adds between 808 and 1,108 B of events, about 0.76 MB of memory and about 5.7M instructions. By inference from these differences, from the four-route close at 8,252 B, the event limit is reached at about eleven to fourteen one-hop routes in an open or a close. That is below the leg's bound of 15 routes of 4 hops (section 11), which stays as it is: the keeper bounds a plan's routes by simulation (D9-03).

Section 6.6 gives what was measured for a plan whose one leg is a Collateral or a Release.

### 10.2 The `unwind` exemption

**Decided** (A119, A121, Q21). Built in D7-10.

- `unwind` requires the executor's authorization (D7-04).
- An `unwind` is exempt when every one of its legs is a buy-back swap, a Repay or a Release. An exempt `unwind` adds nothing to the turnover and loss counters of the window and is not checked against them.
- A buy-back swap is a swap whose output is the debt asset. It is already capped at the debt shortfall, which is the debt less the amount of that asset already held (`execution.rs:403-423`).
- Any other leg makes the whole call count in full, as today (`execution.rs:368-391`).
- Everything else about `unwind` is unchanged: the nonce, the per-leg limit `max_leg_bps`, the slippage bound of each swap, and the rule that the call must reduce debt, supply or raise spot USDC (`execution.rs:632-675`).

The backend may call `unwind` for four purposes: a withdraw above the bound, the kill switch, a health deleverage, and the wind-down of T3-P10.

The kill switch is two calls by two keys: the guardian's `pause`, then the executor's `unwind`. The guardian alone cannot flatten.

**What the exemption costs.** A stolen executor key can spend up to `max_slippage_bps` of the debt bought back each time it closes the short, outside the loss window. D7-10 tests that bound.

**Not measured at C1.** A full flatten in one `unwind` (buy-back, Repay, Release) was not among the shapes of D7-01. D7-10 measures it with the harness, on each hop type it can use and at the size of a full flatten, and reports it as section 5.3 reports the other shapes (section 16.3). Batching is not needed (section 10.1); if it were ever taken, its grouping would apply inside `unwind` as well.

### 10.3 Liquidation backstop

**Decided** (Q22). Built in D7-10.

- When a liquidation auction is open on the vault's position, the executor sends the pool's auction-deletion request together with a Repay, in the same pool call.
- There is no guardian path that trades. A123 is unchanged.
- The health-factor margin policy lives in the risk daemon, above the contract's `min_health_bps` (D9-06).

**Settled here (S12).** The request rides on the Repay path itself, so every executor call that sends a Repay can carry it: `unwind`, `execute` and `repay`. It cannot live in `repay` alone: a buy-back in `unwind` must be followed by its Repay in the same call (`execution.rs:659-663`).

**Provisional.** Whether the vault detects the open auction itself or the executor says so by an argument is fixed by D7-10.

The Blend facts here were read at the pool source by D7-15 (its record, "Source read: the auction-deletion request (Q22)", which cites each by file and line):

- The request exists as Q22 assumes: request type 9, `DeleteLiquidationAuction`. It deletes the liquidation auction of the address the submit is made for.
- It can share a submit with a Repay. The pool runs its checks once, after all requests of the submit, and the submit then fails unless the health factor is at least 1.0000100. The XLM for the Repay must therefore be in the vault before the submit.
- The pool refuses request 9 while its status is 2 or above. The vault's submits then stay blocked until the auction is filled, or until it is 500 ledgers old and anyone deletes it through the pool's `del_auction`.
- While its auction exists, every other submit of the vault fails: a supply, a withdraw, a borrow, and a Repay sent alone.

While an auction is open, collateral cannot be released, so the buy-back needs spot USDC.

The prototype of D7-01 did not build the request. No row measured it. By estimate it adds about 750 B of events to a close, which is about 4.6% of the event limit. The basis is one more `position` event, of 532 B as each Blend leg of a measured close emits it, and one more event of the pool, taken a little above the 200 B and 212 B of the pool's `repay` and `withdraw_collateral` events (evidence folder, `runs/r2/default/49-close-part-aqua.json`). D7-10 measures it (section 5.3).

## 11. Swap venues

**Decided** (A113, T3-Q9, DT-26). Built in D7-06.

- A hop may be a Soroswap, Aquarius, SushiSwap V3 or Comet hop, each against a pool allowlist. The baseline accepts Soroswap hops only (`execution.rs:195-197`).
- A Curve hop is refused, and there is no Curve allowlist.
- The leg is unchanged: 1 to 15 routes of 1 to 4 hops each (`execution.rs:180`, `:190`). A plan split across venues is one leg with one route per part.
- The price-free route checks, the slippage bound against the marks and the balance checks after the swap are unchanged (`execution.rs:187-259`).
- Aggregator v3 is re-pinned to the mainnet code hash that D7-19 reads.

- For an Aquarius hop, every address in a step's token list counts as a token that the route names. Each is checked as the input and the output of a hop are checked today (`execution.rs:198-203`).

**Measured** (evidence document, section 6). A route with a SushiSwap V3 hop can pass simulation and fail when applied. The pool keeps one oracle entry for each minute, and the footprint of a simulation holds the entries from one minute before to two minutes after the minute it ran in; a transaction applied in a later minute needs one entry more and fails on a key outside its footprint. The failed transaction changes nothing. This is the keeper's to handle, by sending again or by adding the next entry to the footprint (D9-03). It is not a resource limit and needs no contract change.

Two points are left to D7-06, which reports them when it closes:

1. **The binding of an Aquarius hop.** Section 11.1 gives what was measured and the two bindings between which D7-06 chooses.
2. **The Curve variant.** D7-06 tests whether refusing a Curve hop needs the sixth variant in the vault's `Hop` mirror, or whether an unlisted variant already fails to decode. The error that a Curve hop raises follows from the result (section 5.2).

### 11.1 The binding of an Aquarius hop

A Soroswap, SushiSwap V3 or Comet hop names its pool by address (`types.rs:148-152`, `:163-168`, `:180-184`), and that address is checked against `route_contracts`. An Aquarius hop names no pool address: it carries steps, each with a token list, a 32-byte pool index and an output token (`types.rs:156-159`).

**Measured** (evidence document, section 5; `venues-check.json` in its folder, entry `aqua_identifier`). The Aquarius router's `get_pool(tokens, pool_index)` refuses a token list that is not sorted. A pool index depends on the pool type and the fee only, so the same index exists under several token sets; under one token set it names one pool. An Aquarius step is therefore bound by its sorted token set together with its pool index, and never by the index alone.

Two bindings were measured. Both fit.

| | A hash list in `Config` | Resolving through the router |
| --- | --- | --- |
| What the vault holds | A list of 32-byte entries, each the SHA-256 of the XDR of the pair (sorted token list, pool index) | No new list |
| The check of a step | Its hash is in the list. No call is made | The vault reads the Aquarius router from the aggregator's `config()`, calls `get_pool(tokens, pool_index)` and accepts the step when the returned address is in `route_contracts` |
| Cost for each Aquarius swap | Nothing measurable | Between 1.54M and 1.58M more instructions and between 348 and 349 KB more memory. Events, footprint entries and write entries are unchanged |
| What it depends on | `Config` changes shape: the list joins the migration and configuration lists of section 7.2, under the rules that `route_contracts` has there | Two more calls, to contracts that the aggregator's admin and the router's admin can change |

The choice is D7-06's, and the point stays open until it reports (section 16.3). D7-06 also sets the bound on the number of steps of an Aquarius hop, which this document does not give; the prototype of D7-01 used the leg's hop bound.

## 12. DeFindex adapter

Built in D7-11. The strategy trait is unchanged: six methods (`adapter/lib.rs:28-35`; Defindex, "Build a strategy").

### 12.1 Construction and parent binding

**Decided** (T3-Q24).

1. The adapter is deployed with its asset and its vault, and no parent.
2. The DeFindex vault is created through the factory, listing the adapter, without a deposit in the same call.
3. The vault admin calls `bind(parent)` once. The binding is permanent: a second call reverts.
4. The first deposit follows.

Before the binding, `deposit`, `withdraw`, `balance` and `harvest` revert with `NotInitialized` (401). `bind` requires the authorization of the vault's `authority()`.

Between steps 2 and 3 the DeFindex vault lists a strategy that refuses every call. Another DeFindex vault needs another adapter instance.

### 12.2 `harvest`

**Decided** (T3-Q10).

- `harvest(from, data)` requires the authorization of the vault's executor: `from` must be that address and must authorize the call. Any other `from` returns `NotAuthorized` (418).
- It settles no fee and moves no funds. The keeper keeps calling the vault's `collect_fees` in its own transaction, signed by the executor since D7-04.
- It emits `HarvestEvent` with a real `price_per_share`.
- `data` must be empty, as today (`adapter/lib.rs:166-168`).
- It reverts while a mark is stale, because the price per share cannot be computed (section 9.3).

This departs from DeFindex's convention of a keeper address stored in the strategy (Defindex, "Build a strategy"): the adapter stores no keeper and has no rotation code. The executor's rotation in the vault moves it.

**Settled here (S8).** The adapter reads the executor through one address view on the vault, `executor()`. It does not decode `Config`: the adapter would then break at every change of `Config`'s shape, against P3. The adapter's view of the vault becomes: `query_asset`, `balance`, `convert_to_assets`, `deposit`, `withdraw`, `max_withdraw`, `executor`, `authority`, `locked`. `collect_fees` leaves it (`adapter/lib.rs:36-46`); as built, it has already left (`adapter/lib.rs:37-45`, as built).

### 12.3 Strategy events

**Decided** (D7-11; Defindex, "Build a strategy"). The adapter emits the three events of the DeFindex strategy core, with their struct shapes and topics as the pinned upstream source defines them (`vendor/defindex/strategies/core/src/event.rs`): topics `(strategy name, "deposit" | "withdraw" | "harvest")`, data the event struct.

| Event | Fields | Values |
| --- | --- | --- |
| `DepositEvent` | `amount`, `from` | The amount deposited; the parent |
| `WithdrawEvent` | `amount`, `from` | The amount withdrawn; the parent |
| `HarvestEvent` | `amount`, `from`, `price_per_share` | See below; the executor |

**Settled here (S9).**

- `amount` is 0: `harvest` harvests nothing.
- `price_per_share` is the vault's `convert_to_assets` of 10^17 share units. That is the USDC value of one whole share, after pending fees, with 12 decimals: a share worth exactly 1 USDC reads 1,000,000,000,000. DeFindex computes the strategy's APY from the ratio of two such values (Defindex, "Build a strategy", Strategies APY), so only the ratio matters to it; 12 decimals keep the precision.
- The strategy name in the topics is **provisional**.

### 12.4 `upgrade`

**Decided** (T3-Q3, adapter).

- The adapter's `upgrade(new_wasm_hash)` requires the authorization of the vault's `authority()`.
- It is refused once the vault's `locked()` reads true. The vault's lock closes the adapter; the adapter stores no lock.
- As built, the vault's `authority()` reverts while a vault migration is pending, so the adapter's `upgrade` cannot run in that window. Section 7.5 says what is left to D7-11 there.
- A DeFindex deposit and withdraw must still pass after an adapter upgrade and after a vault upgrade (D7-12, D7-18).

### 12.5 Unchanged behaviour

- `balance(from)` returns the parent's USDC claim through the vault's `convert_to_assets`, never shares (`adapter/lib.rs:85-88`).
- `withdraw` returns `InsufficientBalance` (412) above the vault's `max_withdraw` (`adapter/lib.rs:153-155`). With section 9.2, which is settled, that bound is no longer zero while short.
- DeFindex calls the strategy's `balance` without a fallback (Q19), so a stale mark stops the DeFindex vault's deposit, withdraw, rebalance and rescue until the mark is fresh. One DeFindex call asks for that balance up to five times (section 5.3).

**The rescue. Decided** (A171, on the result of C1): the adapter stays as specified, and the rescue is described as it behaves.

- A DeFindex rescue asks the strategy for its whole balance.
- Once that balance is inside the vault's `max_withdraw`, the rescue returns all of it.
- Before that, the rescue reverts as a whole and returns nothing: the adapter refuses with `InsufficientBalance` (412), and the DeFindex vault reports `StrategyWithdrawError` (142). The adapter does not pay a part.
- The keeper frees USDC first, by `recover_supply` or `unwind`.

**Measured** on the pinned DeFindex vault code `ae3409a4…468b` (evidence document, section 4). With a strategy balance of 1,200.00 USDC inside the bound, the rescue returned all of it (row `dfx-rescue`). With a balance of 1,420.00 USDC against a `max_withdraw` of 685.90 USDC, it reverted (row `dfx-rescue-bound`).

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

## 14. Architecture items P2 to P9

One entry per item. Each points to the sections that specify it and names its tasks.

### P2 — Upgrade and lock

The admin is the Etesia cold wallet. It upgrades directly and locks directly. The lock is permanent, closes `upgrade`, the migration and the configuration call, and leaves the timelocked fee change, role change and Resume. The pricing contract has its own upgrade and lock under a stored address; the adapter's upgrade follows the vault's authority and lock. As built, a schema gate stands between an upgrade and its migration, and `upgrade` stays outside it so that a second upgrade can roll back. The vault's lock does not cover the pricing contract, and the lock runbook locks both. Sections 7 and 12.4. Tasks: D7-03, D7-28, D7-11; tests D7-12; rehearsal D7-18.

### P3 — Storage and interface across upgrades

The keys stay; a shape change ships with its migration and a decode test of the previous release's storage. The adapter's view of the vault and the event schema stay compatible, or their readers change in the same release. Every release keeps a field named `admin` in `Config`. `upgrade` and `migrate` read the admin by that field name, and `migrate` decodes the whole `Config` only once the stored schema is behind the code's (section 4.2). Sections 4, 5.1 and 12.2. Tasks: D7-03, D7-12.

### P4 — Access

Public, executor, admin and guardian, as section 3.2 lists them; the vault's part is built. Tasks: D7-04; D7-11 for `harvest` and the binding.

### P5 — Signed target

Target v2, its weight rules, the yield limit, the position checks and the fixture. Section 6. Tasks: D7-07, D9-02; D8-08 sizes inside its bounds.

### P6 — Exits and NAV availability

A withdraw pays spot USDC, then releases collateral within the debt and health bound. The bound applies to every withdraw while debt is open, so any withdraw reverts while health is below the floor. `max_withdraw` returns that bound, and zero below the floor. `redeem_in_kind` is unchanged. Priced calls still revert on a stale mark and on insolvency, and no longer on a pending reward. A DeFindex rescue returns the strategy's whole balance or reverts as a whole. The exits are settled: they fit the transaction limits with the bound checked on every payout. Sections 9 and 12.5. Tasks: D7-08, D7-09; D9-04 and D7-24 for the failed-withdraw service.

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

The risk daemon reads the vault's views and the pool. It acts through the executor's `unwind`, with the exemption of section 10.2, and through the guardian's `pause`. The auction-deletion request rides with a Repay (section 10.3). The daemon's levels are off chain. A full flatten in one `unwind` is measured by D7-10 (section 10.2). Tasks: D7-10, D9-06, D9-07.

## 15. Decisions and their code tasks

Every A115–A123 change and every decided item of the revision, with the task that builds it. A task in brackets uses the item without changing contract code.

| Decision | What it changes | Section | Task |
| --- | --- | --- | --- |
| A115 | One vault: signed target weights | 6 | D7-07, D9-02 |
| A115 | Withdraw while short | 9.1, 9.2 | D7-08 |
| A115 | A `balance()` without the avoidable revert | 9.3 | D7-09 |
| A115, A113 | Aquarius, SushiSwap V3 and Comet hops; Aggregator v3 re-pinned | 11 | D7-06 |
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
| DT-28 | Pricing migration may write the authority; no replacement function | 7.6 | D7-03; tests D7-12 |
| DT-26 | A split leg across venues | 11 | D7-06; (D9-03) |
| A113 | The valuation fix | 3.3, 3.4 | D7-05 |
| A110, A112 | Keeper reserve; yield-limit tolerance | 6.4 | Rule already in the baseline; (D9-03, D9-04) |
| P10 | Upgrade and lock events; the status views | 5.1, 7.5 | D7-03; (D9-07, D7-24) |
| D9-12 | The PnL definition | 13 | (D9-05, D9-07, D9-12) |
| A163 | Readings 14, 15 and 26 stand as applied; the settled details S1 to S13 | 2, 6.7, 7.6, 8 | The tasks of the Q23, DT-11 and DT-30 rows |
| A171 | A rescue returns the strategy's whole balance or reverts; the adapter stays as specified | 12.5 | No code task; (D7-11 for the tests, D7-27 for the notice) |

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

## 16. Open points and provisional names

### 16.1 Names

The names of D7-03 and D7-28 are final, as built at `f9afa3f`:

- the functions `upgrade`, `migrate`, `lock` and `configure`, with their arguments, and the views `locked`, `schema_version` and `authority`;
- the storage keys `Schema` and `Locked` of the vault, and `Authority`, `Locked` and `Schema` of the pricing contract;
- the errors `Locked` (21) and `Schema` (22) of the vault, and `Locked` (10) and `Schema` (11) of the pricing contract;
- the payloads of the `upgrade`, `migrate`, `lock` and `configure` events.

None differs from the name this document had chosen, with one exception. For the pricing contract this document had reserved its two new error codes for an unauthorized call and for a call after the lock. No code is needed for an unauthorized call, and the second code built is `Schema` (11), for the schema gate (section 5.2).

A name below is provisional: it stands until the task that builds it reports its own. The rules attached to each name are not provisional.

| Name | Where | Built in |
| --- | --- | --- |
| `executor` | Vault view | D7-11 |
| `bind`, the adapter's `upgrade`, the strategy name in the event topics | Adapter | D7-11 |
| How the Repay path learns of an open auction | Vault | D7-10 |

### 16.2 The sections that waited for C1

None is open: checkpoint C1 passed (section 5.3).

- Sections 9.1 and 9.2, the exit shape: a withdraw with a short open, and the DeFindex withdraw and rescue, fit the transaction limits with the bound checked on every payout. The sections stand as decided; 9.2 gained the fourth limit, the zero below the health floor and the rounding margin.
- Section 10.1, the Blend requests: the open and the close of a short fit with one pool call for each Blend leg. Batching was measured and is not needed, and the staging execute was not built.

### 16.3 Points left to a named task

| Point | Task |
| --- | --- |
| The binding of an Aquarius hop, the change of `Config` that it brings, if any, and the bound on the steps of an Aquarius hop (section 11.1) | D7-06 |
| Whether refusing a Curve hop needs the sixth variant of the `Hop` mirror, and the error a Curve hop raises (sections 5.2 and 11) | D7-06 |
| The contract's own `to_xdr` on the fixture (section 6.9) | D7-07 |
| The tests of `W-REWARD` and of an accepted weight above 10,000, which the fixture does not hold (sections 6.3 and 6.9) | D7-07, D9-02 |
| What decides whether a Release-only execute passes the distance rule (section 6.6) | D7-07, D7-08 |
| The pool-cash rule of `max_withdraw`, read at the pool source, and the `Liquidity` error on short pool cash (sections 9.1 and 9.2) | D7-08 |
| The measurement of a full flatten in one `unwind` and of the auction-deletion request (sections 10.2 and 10.3) | D7-10 |
| Whether the vault's `authority()` leaves the schema gate (section 7.5) | D7-11 |

The point on an upgrade and its migration is settled as built: the schema gate (section 7.2).
