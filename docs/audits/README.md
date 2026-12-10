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
