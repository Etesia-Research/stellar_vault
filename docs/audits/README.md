# Security reviews

This page lists every security review of the contracts in this repository, with each finding and our response to it. Each review's full report is kept in this folder, unedited.

Statuses:

- **Fixed**: the code was changed. The commit is linked.
- **Acknowledged**: the observation is accurate. The behaviour is kept for the stated reason.
- **Not applicable**: the failure described cannot happen in this code or on Stellar.

## Register

| # | Date | Reviewer | Type | Scope | Findings | Report |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 2026-12-10 | Almanax | Automated AI security scan | `contracts/vault`, `contracts/adapter`, `contracts/pricing` at `master` [`dba7b70`](https://github.com/Etesia-Research/stellar_vault/commit/dba7b70) | 2 critical, 5 medium, 5 low | [2026-12-10-almanax-1.txt](2026-12-10-almanax-1.txt) |
| 2 | 2026-12-10 | Almanax | Automated AI security scan | `contracts/vault`, `contracts/adapter`, `contracts/pricing` at `master` [`7ad4226`](https://github.com/Etesia-Research/stellar_vault/commit/7ad4226) | 3 high, 3 medium, 1 low, 1 informational | [2026-12-10-almanax-2.txt](2026-12-10-almanax-2.txt) |
| 3 | 2026-12-10 | Scout 0.3.17 (CoinFabrik) | Automated static analysis | `contracts/vault`, `contracts/adapter`, `contracts/pricing`, `tools/local-fixture`, `tools/pricing-fixture` at `master` [`dba7b70`](https://github.com/Etesia-Research/stellar_vault/commit/dba7b70) | 43 critical, 58 medium, 1 minor, 18 enhancement | [2026-12-10-scout-1.md](2026-12-10-scout-1.md), [2026-12-10-scout-1.json](2026-12-10-scout-1.json) |
| 4 | 2026-12-10 | Scout 0.3.17 (CoinFabrik) | Automated static analysis | `contracts/vault`, `contracts/adapter`, `contracts/pricing`, `tools/local-fixture`, `tools/pricing-fixture` at `master` [`7ad4226`](https://github.com/Etesia-Research/stellar_vault/commit/7ad4226) | 46 critical, 60 medium, 1 minor, 19 enhancement | [2026-12-10-scout-2.md](2026-12-10-scout-2.md), [2026-12-10-scout-2.json](2026-12-10-scout-2.json) |

## Threat model

The [STRIDE threat model](2026-12-11-stride-threat-model.md) of the vault, the pricing provider and the adapter follows the [Stellar STRIDE template](https://developers.stellar.org/docs/build/security-docs/threat-modeling/STRIDE-template). It describes the contracts at `master` [`c7bd9bc`](https://github.com/Etesia-Research/stellar_vault/commit/c7bd9bc), with the statuses brought up to date on 2026-12-11. Unlike the reports above, it is our own document and we keep it current.

It holds 83 issues: 20 Mitigated, 46 Intended design, 7 Acknowledged and 10 Open. No Open issue is rated High: six are Medium and four are Low. Each issue gives its severity, its status and its remediations.

## Review 1: Almanax, 2026-12-10

All twelve findings were checked against the code. None of them allows funds to be taken or roles to be seized. Two settings decide several of the findings:

- **Constructors run once.** On Stellar, a contract's `__constructor` runs only when the contract is created, and it can only be called by the host ([CAP-58](https://github.com/stellar/stellar-protocol/blob/master/core/cap-0058.md): "may only be called by the Soroban host environment"; "if and only if the contract is being created"). It cannot be called again after deployment.
- **Arithmetic overflow stops the call.** The release profile sets `overflow-checks = true` ([Cargo.toml](../../Cargo.toml)). An integer overflow or underflow makes the transaction fail. It never wraps silently, and the failed transaction leaves state unchanged.

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A1-01 | Critical | Adapter constructor can be called again to replace its parent | Not applicable |
| A1-02 | Critical | Vault constructor can be called again to replace its admin | Not applicable |
| A1-03 | Medium | Share balances and allowances can expire | Acknowledged |
| A1-04 | Medium | Health check uses the Blend pool's own oracle | Acknowledged |
| A1-05 | Medium | Reward index product can overflow | Not applicable |
| A1-06 | Medium | User flows stop after a year without fee settlement | Acknowledged |
| A1-07 | Medium | Yield-cap subtraction can underflow | Acknowledged |
| A1-08 | Low | Adapter `balance` checks the caller without authentication | Acknowledged |
| A1-09 | Low | `fraction` casts between signed and unsigned integers | Acknowledged |
| A1-10 | Low | Pricing contract state can expire | Acknowledged |
| A1-11 | Low | Emission ID arithmetic can wrap | Not applicable |
| A1-12 | Low | `burn` can underflow total supply | Not applicable |

### A1-01 and A1-02: constructor called again (critical)

**Report.** `__constructor` in the adapter (`contracts/adapter/src/lib.rs:91`) and in the vault (`contracts/vault/src/lib.rs:200`) has no guard against a second call. The report says an attacker could call it again to install their own parent address or admin and then drain the contract.

**Response.** Not applicable. The host runs the constructor once, when the contract is created, and refuses any later call to it (CAP-58, protocol 22). The vault's constructor also requires the admin's signature, and the vault and adapter are created with their constructor arguments in the same transaction, so no one can initialise them first.

### A1-03: share balances and allowances can expire (medium)

**Report.** `Balance` and `Allowance` entries have their TTL extended to about 30 days when written, and reading them does not extend it. The report says an inactive holder's balance would expire and read as zero.

**Response.** Acknowledged. When a persistent entry expires on Stellar, it is archived, not deleted. It is never read as zero. Since protocol 23, a transaction that uses an archived entry restores the entry itself when simulation lists it; a transaction built without that list fails. Anyone can also restore an entry with a `RestoreFootprint` operation. Anyone can also extend an entry's TTL at the network level. The report also says the contract offers no function to extend a TTL. That is not so: the vault provides `extend_ttl(owners, spenders)` for the executor (`contracts/vault/src/lib.rs:592`). The restore procedure, with the key formats of `Balance` and `Allowance` entries, is in the [operations runbook](../operations.md).

### A1-04: health check uses the Blend pool's own oracle (medium)

**Report.** `blend::health` reads the oracle from the pool's configuration (`contracts/vault/src/blend.rs:137`) instead of an oracle stored in the vault. If the pool's oracle changed, the health floor would follow it.

**Response.** Acknowledged, by design. The vault is bound to one pool, fixed in its configuration. It measures health with that pool's oracle because the pool liquidates positions using that oracle ([revision specification, S11](../revision-specification.md)). Debt has a second, independent limit: it may not exceed `max_debt_bps` of equity, valued with the vault's own Reflector prices. Both limits are checked, and the stricter one decides.

### A1-05: reward index product can overflow (medium)

**Report.** `pending_reward` multiplies the elapsed time by the pool's `eps` in `i128` (`contracts/vault/src/pricing.rs:83`). The report says a pool returning very large values could make the product wrap.

**Response.** Not applicable. No value of `eps` can overflow the product: `eps` is a 64-bit number and the other factor is a count of seconds no larger than the ledger's timestamp, so the product stays far below the `i128` limit. Even so, an overflow would make the call fail because of `overflow-checks`; it would not produce a wrong value.

### A1-06: user flows stop after a year without fee settlement (medium)

**Report.** `fees::management` refuses to account for more than one year at a time unless it runs from the executor-only `checkpoint_fees` (`contracts/vault/src/fees.rs:26`).

**Response.** Acknowledged, by design. Every deposit and withdrawal settles fees, so the limit is reached only after a full year with no activity at all. The executor then calls `checkpoint_fees`, which accounts for one year per call. The test `long_dormancy_requires_executor_checkpoints` covers this (`contracts/vault/src/tests.rs:116`).

### A1-07: yield-cap subtraction can underflow (medium)

**Report.** `yield_limit` computes `9_500 - trend_bps` and `w - 250` without checks (`contracts/vault/src/execution.rs:135-153`). The report says a target with very large risk weights could make the subtraction wrap and lift the yield cap.

**Response.** Acknowledged. The subtraction cannot wrap: `overflow-checks` makes the call fail, so the cap is never lifted. With an XLM asset in the asset list, as in both deployments, the rules of `validate_target` (`contracts/vault/src/execution.rs:62-133`) keep `trend_bps` at or below 9,500 and the line cannot fail. In a list without one, a target with risk weights above 9,500 would make `execute` fail until another target is published. The next release computes the limit from the reserve and settlement weights, which cannot go negative ([revision specification, S3](../revision-specification.md)).

### A1-08: adapter `balance` checks the caller without authentication (low)

**Report.** `balance(from)` compares `from` with the stored parent but does not call `require_auth` (`contracts/adapter/src/lib.rs:112`).

**Response.** Acknowledged. `balance` only reads and changes no state. The figure it returns can already be read from the vault's public share balance of the adapter. Every function that moves funds (`deposit`, `withdraw`) requires the parent's authorisation.

### A1-09: `fraction` casts between signed and unsigned integers (low)

**Report.** `fraction` converts `i128` to `u128` and back with `as` casts and does not check signs or a zero divisor (`contracts/vault/src/math.rs:47`).

**Response.** Acknowledged. The only caller is `fees::management` (`contracts/vault/src/fees.rs:34`). It passes the share supply, a non-negative rate-time product and a positive denominator.

### A1-10: pricing contract state can expire (low)

**Report.** The pricing contract extends its instance TTL in `config()` only, and reads `Schema` and `Authority` with `unwrap()` (`contracts/pricing/src/lib.rs:85-92`). The report says expiry would make the contract permanently unusable.

**Response.** Acknowledged. An expired contract instance is archived, not deleted. Anyone can restore it with `stellar contract restore --id <contract>`, the same command the [operations runbook](../operations.md) uses for the vault. Both keys are set by the constructor and are never removed.

### A1-11: emission ID arithmetic can wrap (low)

**Report.** Blend emission IDs are computed as `i * 2` and `i * 2 + 1` from the pool's reserve index (`contracts/vault/src/pricing.rs:144-148`).

**Response.** Not applicable. Because of `overflow-checks`, a reserve index large enough to overflow makes the call fail instead of reading the wrong emission IDs. Blend reserve indices are small.

### A1-12: `burn` can underflow total supply (low)

**Report.** `token::burn` uses `s.supply -= amount` (`contracts/vault/src/token.rs:54`).

**Response.** Not applicable. `debit` first requires the holder to own `amount`, and supply is never less than the sum of balances. The supply is a signed number, so subtracting one non-negative value from another could not wrap even without that check. Even so, an underflow would make the call fail because of `overflow-checks`.

## Review 2: Almanax, 2026-12-10

All eight findings were checked against the code at `7ad4226`. None of them allows funds to be taken or roles to be seized, and none led to a code change. Four repeat findings of review 1 (A2-01, A2-04, A2-07 and A2-08); four are new. The two settings described under review 1 apply here as well, with a third:

- **A failed call changes nothing.** When a contract function returns an error, everything the call did is rolled back, including what it wrote to storage ([Stellar documentation, Errors](https://developers.stellar.org/docs/build/smart-contracts/example-contracts/errors): "If an error is returned from a function anything the function has done is rolled back").

This scan does not repeat A1-01 to A1-05, A1-07, A1-10 and A1-11. The subtraction of A1-07 is no longer in the code: the yield limit is computed from the reserve and settlement weights (`contracts/vault/src/execution.rs:128-146`) ([`9f34f69`](https://github.com/Etesia-Research/stellar_vault/commit/9f34f69)). The reward read that A1-05 and A1-11 named is removed ([`53e81fd`](https://github.com/Etesia-Research/stellar_vault/commit/53e81fd)).

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| A2-01 | High | User flows stop after a year without fee settlement | Acknowledged |
| A2-02 | High | A failed adapter withdrawal leaves the adapter's guard set | Not applicable |
| A2-03 | High | Withdrawal fails when the payout exceeds `window_equity` | Not applicable |
| A2-04 | Medium | `burn` can underflow total supply | Not applicable |
| A2-05 | Medium | A pending change can block governance | Acknowledged |
| A2-06 | Medium | Another account can block in-kind redemption through a pool position | Not applicable |
| A2-07 | Low | Adapter `balance` checks the caller without authentication | Acknowledged |
| A2-08 | Informational | `fraction` casts between signed and unsigned integers | Acknowledged |

### A2-01: user flows stop after a year without fee settlement (high)

**Report.** `fees::management` fails with `CatchUp` when more than one year has passed since the last fee settlement, unless it runs from the executor-only `checkpoint_fees` (`contracts/vault/src/fees.rs:26-28`). The report says that users could not deposit or withdraw if the executor were unavailable.

**Response.** Acknowledged, by design. This is finding A1-06 of review 1, on code that has not changed since. Every deposit, withdrawal, `execute`, `unwind` and fee collection settles fees, so the limit is reached only after a full year with none of them. The executor then calls `checkpoint_fees` (`contracts/vault/src/lib.rs:646-652`), which accounts for one year per call. If the executor's key is lost, the admin appoints a new executor through the timelock ([operations runbook](../operations.md)). The test `long_dormancy_requires_executor_checkpoints` covers this (`contracts/vault/src/tests.rs:116`).

### A2-02: a failed adapter withdrawal leaves the adapter's guard set (high)

**Report.** The adapter's `deposit` and `withdraw` set a guard when they start and clear it when they end (`contracts/adapter/src/lib.rs:102-114`). The report says that a `withdraw` which returns an error after the guard is set would leave it set, and that every later call would then be refused.

**Response.** Not applicable. A call that returns an error is rolled back, and the write that set the guard is rolled back with it. The guard is therefore clear at the start of the next call. The test `withdraw_refuses_to_pay_the_etesia_vault_or_the_adapter` makes two refused withdrawals and then a withdrawal that passes (`contracts/adapter/src/tests.rs:886`).

### A2-03: withdrawal fails when the payout exceeds `window_equity` (high)

**Report.** A withdrawal computes `(s.window_equity - assets).max(0)` (`contracts/vault/src/lib.rs:205`). The report says that a payout larger than `window_equity` makes the subtraction underflow, so that the withdrawal fails.

**Response.** Not applicable. Both values are signed 128-bit numbers and neither is negative. When the payout is the larger one, the difference is a negative number, which is a valid value and not an overflow, and `.max(0)` then sets it to zero. The withdrawal goes through.

### A2-04: `burn` can underflow total supply (medium)

**Report.** `token::burn` uses `s.supply -= amount` (`contracts/vault/src/token.rs:54`). The report says the subtraction can wrap.

**Response.** Not applicable. This is finding A1-12 of review 1, on code that has not changed since. `debit` first requires the holder to own `amount` (`contracts/vault/src/token.rs:25-34`), and a balance is never larger than the supply. The supply is a signed number, and `overflow-checks` makes an overflow fail the call instead of wrapping.

### A2-05: a pending change can block governance (medium)

**Report.** While a change is pending, `announce` refuses another one (`contracts/vault/src/governance.rs:24-26`). Only the guardian can cancel a pending change (`:62`), and a role change needs the new holder's authorisation when it is applied (`:87`). The report says that a role change announced for an address that never signs would block governance for good if the guardian did not cancel it.

**Response.** Acknowledged, by design. The description is accurate. One pending change at a time, which only the guardian can cancel, is the specified design ([revision specification](../revision-specification.md)): the guardian's `cancel` is the control over what the admin announces, so the admin cannot remove it. A permanent block needs two faults at once: the admin announces a change that can never be applied, and the guardian cannot sign. Such a block would stop fee changes, role changes and resuming after a pause. It would not stop deposits, withdrawals, `execute` or `unwind`. Two operating rules keep both faults from arising: a new role holder signs a test transaction before its appointment is announced, and a lost guardian key is replaced before any other change is announced.

### A2-06: another account can block in-kind redemption through a pool position (medium)

**Report.** `redeem_in_kind` requires that the vault has no supply, collateral or debt in the Blend pool (`contracts/vault/src/pricing.rs:164-172`). The report says that another account could open a small position in the vault's name and so block in-kind redemption.

**Response.** Not applicable. The Blend pool changes an account's positions only with that account's authorisation: its `submit` function requires the authorisation of `from`, the address whose positions the requests change. The vault authorises only the pool calls it makes itself, so no other account can open a position for it. The requirement itself is specified: in-kind redemption works once every Blend position of the vault is closed ([revision specification, section 9](../revision-specification.md)).

### A2-07: adapter `balance` checks the caller without authentication (low)

**Report.** `balance(from)` compares `from` with the stored parent but does not call `require_auth` (`contracts/adapter/src/lib.rs:142-148`).

**Response.** Acknowledged. This is finding A1-08 of review 1. `balance` only reads and changes no state, and the figure it returns can be read from the vault's public share balance of the adapter. Its signature is set by the DeFindex strategy interface. Since review 1 the function also returns `NotInitialized` until the adapter is bound to its parent; nothing else in it changed.

### A2-08: `fraction` casts between signed and unsigned integers (informational)

**Report.** `fraction` converts `i128` to `u128` and back with `as` casts and does not check signs (`contracts/vault/src/math.rs:47`).

**Response.** Acknowledged. This is finding A1-09 of review 1, on code that has not changed since. The only caller is `fees::management` (`contracts/vault/src/fees.rs:34`), which passes values that are never negative and a positive denominator.

## Review 3: Scout, 2026-12-10

All 120 findings were checked against the code at `dba7b70`. We judged 118 of them not a defect; the other two, findings 46 and 68, are accurate, cannot lose funds, and were changed in the next release. None of them allows funds to be taken or roles to be seized. Two of them led to a code change in the next release: findings 46 and 68, both under S1-01. The others led to none. The settings described under reviews 1 and 2 decide most of the findings: an arithmetic overflow makes the call fail, and a failed call changes nothing. Sixteen findings are in the two test fixtures under `tools/` (S1-13). The response to each finding, by the `id` the report gives it, is in [2026-12-10-scout-1-responses.md](2026-12-10-scout-1-responses.md).

| ID | Detector | Findings | Status | Finding |
| --- | --- | --- | --- | --- |
| S1-01 | `integer_overflow_or_underflow` | 42 | Not applicable (40), Acknowledged (2) | Integer arithmetic can overflow or underflow |
| S1-02 | `unsafe_unwrap` | 30 | Acknowledged | `unwrap` can panic |
| S1-03 | `unsafe_map_get` | 10 | Acknowledged | `Map::get` can panic |
| S1-04 | `dos_unexpected_revert_with_storage` | 8 | Not applicable | A stored list or map grows without access control |
| S1-05 | `avoid_vec_map_input` | 3 | Acknowledged | `Vec` parameters are used without validating their contents |
| S1-06 | `divide_before_multiply` | 1 | Not applicable | Division before multiplication loses precision |
| S1-07 | `front_running` | 1 | Not applicable | A transfer has no minimum amount |
| S1-08 | `assert_violation` | 2 | Acknowledged | `assert!` panics instead of returning an error |
| S1-09 | `unused_return_enum` | 1 | Acknowledged | A function returns a `Result` that is never an error |
| S1-10 | `storage_change_events` | 1 | Not applicable | Storage changes without an event |
| S1-11 | `token_interface_inference` | 1 | Acknowledged | The share token does not implement the SDK's token interface trait |
| S1-12 | `soroban_version` | 4 | Acknowledged | The contracts do not use the latest Soroban SDK |
| S1-13 | six of the above | 16 | Acknowledged | Findings in the two test fixtures |

### S1-01: integer overflow or underflow (critical, 42 findings)

**Report.** Scout flags 42 additions, subtractions, multiplications and powers in the three contracts as possible overflow or underflow, and advises checked, wrapping or saturating arithmetic.

**Response.** Not applicable, for 40 of the 42. At each of them the operands are bounded before the line, by a configuration limit, by a check earlier in the call, or because both are balances or results that are never negative, so the result stays in range. The response file gives the bound for each. In any case, `overflow-checks` makes an overflow fail the call instead of producing a wrong number.

Finding 46 (`contracts/vault/src/execution.rs:149`): Acknowledged. This is the subtraction of A1-07. With no Xlm asset and at least three Risk assets, a target whose Risk weights sum above 9,500 passes `validate_target`, and `execute` then fails at this line instead of returning `Error::Target`. With an Xlm asset the sum is at most 9,500, and the planned asset lists hold XLM. If it were reached, `execute` would fail until another target is published; exits, views and `unwind` do not read this line. The next release replaces the line: the yield limit is computed from the Reserve and Settlement weights ([`9f34f69`](https://github.com/Etesia-Research/stellar_vault/commit/9f34f69)).

Finding 68 (`contracts/vault/src/execution.rs:618`): Acknowledged. `last_execution + cooldown` overflows only when the admin sets a cooldown above 2^32 - 1 - `last_execution`. A cooldown that large refuses `execute` in any case: just below the overflow it fails with `Error::Limit`, above it the overflow fails the call. `unwind`, exits and views are not gated by the cooldown, and the admin clears it with `configure`. The next release computes the sum with `checked_add` and fails with `Error::Limit` on overflow ([`e186627`](https://github.com/Etesia-Research/stellar_vault/commit/e186627)).

### S1-02: `unwrap` can panic (medium, 30 findings)

**Report.** Scout flags 30 calls to `unwrap`, which panics on a missing value or an error.

**Response.** Acknowledged. Each `unwrap` is on a value whose presence is established before the line: storage written by the constructor and never removed, an entry of a list whose length was checked earlier in the call, an entry of a list built from the same asset list in the same call, or a conversion whose result is known to fit. In the adapter's constructor, an argument that is not an address makes the deployment fail, which is the intent: the constructor's signature is fixed by the DeFindex strategy interface and returns no error.

### S1-03: `Map::get` can panic (medium, 10 findings)

**Report.** Scout flags 10 calls to `Map::get`, which can panic.

**Response.** Acknowledged. `Map::get` panics only on a value of another type than the map declares (soroban-sdk 29.0.1, `map.rs:353-362`). Three of the maps are built in memory in the same call, with values this code put there. One read uses the value type `Val`, which accepts any value. Six read the position maps that the configured Blend pool returns, declared as index to amount: a pool that returned another type would make the call fail, which is the safe outcome for a pool that does not behave as Blend's code does.

### S1-04: a stored list or map grows without access control (medium, 8 findings)

**Report.** Scout flags 8 `push_back` or `set` calls on a list or map with no access control before them, which could let anyone grow stored data until calls fail.

**Response.** Not applicable. None of the eight lists or maps is in storage. Each is built in memory during one call and is small: seven hold at most eight entries, and one is a single index set in a copy of the vault's own positions. Nothing of them is stored.

### S1-05: `Vec` parameters are used without validating their contents (medium, 3 findings)

**Report.** Scout flags the `minima` parameter of `redeem_in_kind` (`contracts/vault/src/lib.rs:537`) and the `owners` and `spenders` parameters of `extend_ttl` (`:592`).

**Response.** Acknowledged. `minima` must have the length of the holdings, and each entry is checked as it is read; a malformed entry fails only the owner's own redemption. `owners` and `spenders` are accepted from the executor only, at most 16 each, and used only as keys to extend the lifetime of entries that exist. Nothing of either is stored.

### S1-06: division before multiplication (medium, 1 finding)

**Report.** `10i128.pow(a.decimals) * (PRICE_SCALE / 10_000_000)` divides before it multiplies (`contracts/vault/src/pricing.rs:55`).

**Response.** Not applicable. The division is of two constants, 10^12 by 10^7, and gives exactly 100,000. No precision is lost.

### S1-07: a transfer has no minimum amount (medium, 1 finding)

**Report.** Scout flags the transfer in `redeem_in_kind` (`contracts/vault/src/lib.rs:569`) as open to front-running without a minimum amount.

**Response.** Not applicable. `redeem_in_kind` already takes what the detector asks for: a minimum per asset (lines 563-567) and a deadline (line 542).

### S1-08: `assert!` panics instead of returning an error (enhancement, 2 findings)

**Report.** Two `assert!` calls in the adapter's constructor (`contracts/adapter/src/lib.rs:92`, `:95`).

**Response.** Acknowledged. The constructor's signature is fixed by the DeFindex strategy interface and returns no error. A failed assertion fails the deployment.

### S1-09: a `Result` that is never an error (minor, 1 finding)

**Report.** The adapter's `asset` returns a `Result` whose error variant is never used (`contracts/adapter/src/lib.rs:110`).

**Response.** Acknowledged. `asset` returns a `Result` because the DeFindex strategy interface declares it so. It has no failing path.

### S1-10: storage changes without an event (enhancement, 1 finding)

**Report.** `extend_ttl` (`contracts/vault/src/lib.rs:592`) emits no event.

**Response.** Not applicable. `extend_ttl` leaves every stored value as it was; its guard is set and cleared within the call. It only extends the lifetime of entries.

### S1-11: the share token does not implement the SDK's token interface trait (enhancement, 1 finding)

**Report.** The vault looks like a token, and Scout advises implementing the SDK's token interface trait for SEP-41 compliance (`contracts/vault/src/lib.rs:272`).

**Response.** Acknowledged. The share token's functions carry the SEP-41 names and argument types without the SDK trait. Adopting the trait of soroban-sdk 29.0.1 would change the public `transfer`, whose `to` would become a `MuxedAddress`: a change of interface, not a fix.

### S1-12: the contracts do not use the latest Soroban SDK (enhancement, 4 findings)

**Report.** Scout advises the latest version of the Soroban SDK.

**Response.** Acknowledged. The workspace pins `soroban-sdk = "=29.0.1"`, `Cargo.lock` agrees, and the tests and checks of this commit ran on it. A move to another SDK version is a separate decision about the contracts.

### S1-13: findings in the two test fixtures (16 findings)

**Report.** Scout flags `tools/local-fixture` (11 findings) and `tools/pricing-fixture` (5 findings): 5 `unsafe_unwrap`, 3 `assert_violation`, 3 `soroban_version`, 3 `storage_change_events`, 1 `integer_overflow_or_underflow` and 1 `token_interface_inference`.

**Response.** Acknowledged. The two crates are a test token and a test price feed for the local node and the tests. The release job builds only the three contract packages (`scripts/release-build.sh`), and no deployment uses them.

## Review 4: Scout, 2026-12-10

All 126 findings were checked against the code at `7ad4226`. We judged all 126 not a defect. None of them allows funds to be taken or roles to be seized, and none led to a code change. S2-01 to S2-13 repeat the detectors of S1-01 to S1-13; S2-14 is new. Of the 126 findings, 63 are in functions unchanged since review 3 and keep its response, 45 are in functions that changed and were read again, and 18 are new. The two settings described under reviews 1 and 2 apply here as well. The response to each finding is in [2026-12-10-scout-2-responses.md](2026-12-10-scout-2-responses.md).

This scan no longer reports twelve findings of review 3, among them findings 46 and 68: their lines were changed ([`9f34f69`](https://github.com/Etesia-Research/stellar_vault/commit/9f34f69), [`e186627`](https://github.com/Etesia-Research/stellar_vault/commit/e186627)). The twelve are listed at the end of the response file.

| ID | Detector | Findings | Status | Finding |
| --- | --- | --- | --- | --- |
| S2-01 | `integer_overflow_or_underflow` | 45 | Not applicable | Integer arithmetic can overflow or underflow |
| S2-02 | `unsafe_unwrap` | 32 | Acknowledged | `unwrap` can panic |
| S2-03 | `unsafe_map_get` | 10 | Acknowledged | `Map::get` can panic |
| S2-04 | `dos_unexpected_revert_with_storage` | 8 | Not applicable | A stored list or map grows without access control |
| S2-05 | `avoid_vec_map_input` | 3 | Acknowledged | `Vec` parameters are used without validating their contents |
| S2-06 | `divide_before_multiply` | 1 | Not applicable | Division before multiplication loses precision |
| S2-07 | `front_running` | 1 | Not applicable | A transfer has no minimum amount |
| S2-08 | `assert_violation` | 2 | Acknowledged | `assert!` panics instead of returning an error |
| S2-09 | `unused_return_enum` | 1 | Acknowledged | A function returns a `Result` that is never an error |
| S2-10 | `storage_change_events` | 1 | Not applicable | Storage changes without an event |
| S2-11 | `token_interface_inference` | 1 | Acknowledged | The share token does not implement the SDK's token interface trait |
| S2-12 | `soroban_version` | 4 | Acknowledged | The contracts do not use the latest Soroban SDK |
| S2-13 | six of the above | 16 | Acknowledged | Findings in the two test fixtures |
| S2-14 | `avoid_panic_error` | 1 | Acknowledged | `panic!` in a function that returns a `Result` |

### S2-01: integer overflow or underflow (critical, 45 findings)

**Report.** As S1-01, on 45 expressions in the three contracts.

**Response.** Not applicable. As S1-01: at each site the operands are bounded before the line, and the response file gives the bound for each. Eleven sites are new in this release, among them the yield limit that replaces the subtraction of finding 46 (`contracts/vault/src/execution.rs:142`): a 64-bit value times a 32-bit value in 128 bits.

### S2-02: `unwrap` can panic (medium, 32 findings)

**Report.** As S1-02, on 32 calls to `unwrap`.

**Response.** Acknowledged. As S1-02. Four calls are new. Two find the USDC entry in the holdings, which every accepted configuration holds exactly once (`contracts/vault/src/lib.rs:196`, `:266`). One reads the pool address, which is set whenever the vault holds a Blend position, in views only (`contracts/vault/src/blend.rs:235`). One reads the stored configuration during `migrate` (`contracts/vault/src/upgrade.rs:107`). A vault of `dba7b70` can now be upgraded to this code, and its stored configuration has the earlier shape: every entry point that reaches the read of it (`contracts/vault/src/storage.rs:30`) first checks the schema version, and fails with `Schema` until `migrate` has rewritten it (`contracts/vault/src/storage.rs:71-75`).

### S2-03: `Map::get` can panic (medium, 10 findings)

**Report.** As S1-03.

**Response.** Acknowledged. As S1-03; the reasons hold at this commit.

### S2-04: a stored list or map grows without access control (medium, 8 findings)

**Report.** As S1-04.

**Response.** Not applicable. As S1-04. The one new site (`contracts/vault/src/execution.rs:394`) is a list in memory of one or two pool requests, built for one `submit`; nothing is stored.

### S2-05: `Vec` parameters are used without validating their contents (medium, 3 findings)

**Report.** As S1-05.

**Response.** Acknowledged. As S1-05; the functions are unchanged.

### S2-06: division before multiplication (medium, 1 finding)

**Report.** As S1-06.

**Response.** Not applicable. As S1-06; the function is unchanged.

### S2-07: a transfer has no minimum amount (medium, 1 finding)

**Report.** As S1-07.

**Response.** Not applicable. As S1-07; the function is unchanged.

### S2-08: `assert!` panics instead of returning an error (enhancement, 2 findings)

**Report.** As S1-08 (`contracts/adapter/src/lib.rs:123`, `:125`).

**Response.** Acknowledged. As S1-08. The constructor now takes one argument, the vault; the parent is set later by `bind`.

### S2-09: a `Result` that is never an error (minor, 1 finding)

**Report.** As S1-09.

**Response.** Acknowledged. As S1-09; the function is unchanged.

### S2-10: storage changes without an event (enhancement, 1 finding)

**Report.** As S1-10.

**Response.** Not applicable. As S1-10; the function is unchanged.

### S2-11: the share token does not implement the SDK's token interface trait (enhancement, 1 finding)

**Report.** As S1-11.

**Response.** Acknowledged. As S1-11; the function is unchanged.

### S2-12: the contracts do not use the latest Soroban SDK (enhancement, 4 findings)

**Report.** As S1-12.

**Response.** Acknowledged. As S1-12; the pin is unchanged.

### S2-13: findings in the two test fixtures (16 findings)

**Report.** As S1-13.

**Response.** Acknowledged. As S1-13; the fixtures are unchanged.

### S2-14: `panic!` in a function that returns a `Result` (enhancement, 1 finding)

**Report.** The adapter's `withdraw` uses `panic!` although it returns a `Result` (`contracts/adapter/src/lib.rs:190`).

**Response.** Acknowledged. The panic is the last arm of the match on the vault's `try_withdraw`. It is reached only when the vault's `withdraw` fails with something that is not a contract error (a trap, a missing authorisation) or returns a value that is not a number. The adapter's call then fails as a whole, and everything is rolled back, the vault's part included. A refusal by the vault, which is a contract error, is answered two lines above with `InsufficientBalance`. An error value in place of the panic would change nothing for the caller: the DeFindex vault answers every failure of a strategy withdraw with its error 142. The test `a_trap_in_the_vault_s_withdraw_fails_the_adapter_s_call_and_is_not_insufficient_balance` covers this (`contracts/adapter/src/tests.rs:1016`).
