# D3 pricing provider

The A48 qualification scope excludes SHX: XLM/AQUA/ETH/BTC and USTRY require sources, with USDC as settlement; A148 narrows the mainnet vault to USDC, XLM, AQUA and USTRY, without ETH and BTC. The generic constructor capacity below is not an approved asset list. Mainnet routing and liquidity for each asset are measured in the [limits calibration](tranche-2/d6-02-limits-v1.md#finding-2-mainnet-soroswap-liquidity-covers-only-xlm-and-ustry); see also [acceptance](d3-acceptance.md).

Implemented locally **2026-09-18**, on vault baseline `8aa9290`. See [acceptance](d3-acceptance.md) and the
[network/source manifest](evidence/d3-network-manifest.json).
The provider was later simplified to Reflector only, removing the Soroswap TWAP
circuit breaker; recorded D3 evidence predates that change. The Tranche 2 build of the provider is
deployed on Stellar testnet ([manifest](../deploy/testnet/pre-2026-12-16-reset.json),
`provider`), and the release `v0.2.0-rc.1` build with the vault of
[`t3-vault.json`](../deploy/testnet/t3-vault.json); the mainnet items are in the
[mainnet readiness checklist](tranche-2/d6-05-mainnet-readiness-checklist.md).

## Contract and units

[`contracts/pricing`](../contracts/pricing/src/lib.rs) builds `etesia_pricing`
with soroban-sdk 29.0.1. Its constructor takes a configuration (the USDC contract
and one to seven non-USDC source mappings) and the address of its authority.
There is no price setter, configuration call or source-switching method. The
authority can replace the code with `upgrade`, store a new configuration with the
`migrate` that follows an upgrade, and end both with `lock`; section 7.6 of the
[revision specification](revision-specification.md) states the rules of the three.
The deployment caller must verify the source manifest and provider configuration
hash before funding the vault; neither the constructor nor `migrate` proves
issuer/wrapper parity.

| Entrypoint | Behavior |
| --- | --- |
| `__constructor(c, authority)` | Checks `c` (below), stores it, the authority and the code's schema version (1) |
| `config()` / `config_hash()` | Stored configuration and SHA-256 of its canonical Soroban XDR |
| `mark(asset)` | Vault `Mark { price, timestamp }`; errors on unavailable input, with no last-good fallback |
| `diagnose(asset)` | Configured source, valid feed legs read so far, mark and error code; the mark stays zero unless evaluation fully succeeds |
| `upgrade(new_wasm_hash)` | Replaces the contract's code; publishes `upgrade` |
| `migrate(c)` | With the stored schema version behind the code's, checks `c` as the constructor does, stores it and the code's version; publishes `migrate` |
| `lock()` | Sets the lock flag, after which `upgrade` and `migrate` refuse; publishes `lock` |
| `locked()` / `schema_version()` / `authority()` | The lock flag, the stored schema version and the authority's address |

`config`, `config_hash`, `diagnose` and `mark` return `Schema` while the stored
schema version differs from the code's, between an upgrade and its migration;
the vault's priced calls then revert. `locked`, `schema_version` and `authority`
answer whatever the stored version is.

Pricing is **Reflector only**. The provider keeps no price state: it stores its
configuration, its authority's address, its schema version and, once set, its
lock flag, and reads no pool, history or second source. `mark.price` is
Reflector USDC per whole asset at `10^12`; `timestamp` is the oldest feed leg.
USDC/USDC is one at ledger time. Unknown assets fail. The vault rejects an oracle
call failure, a nonpositive price, a future timestamp or age above `max_price_age`.

At construction and at a migration, the provider reads each feed's `base`,
`decimals` and public `resolution()` in seconds and compares them with the
configuration: `identity` (`pricing/sources.rs:22-41`),
called from `validate` (`pricing/lib.rs:76-81`). A price read does not repeat
that check; it calls `lastprice` with the exact configured key. All legs must be present, positive,
nonfuture and within their own `max_age` (1 to 3,600 seconds). A direct feed must
have base `Stellar(USDC)` and needs no denominator. A conversion has one same-base
USDC leg, keyed by exact `Stellar(USDC)` or the explicit `Other("USDC")` reference.
The latter's settlement-token basis remains a manifest approval requirement.
Never assume USDC/USD is one. The wire structs use a zero-or-one-element vector
for the optional leg. The constructor, and `migrate` when it stores, reject with
`Config` an empty source list or more than seven sources, multiple conversion
legs, duplicate or USDC source assets, feed decimals above 18, a `max_age`
outside 1 to 3,600 seconds, zero resolution and a base or conversion key other
than above; a failed `base`, `decimals` or `resolution` call returns
`Invocation` and a value that differs returns `Identity`. Section 7.6 of the
revision specification gives `migrate`'s other refusals.

Normalization uses `floor((n/10^nd)/(d/10^dd)*10^12)` with U256 intermediates,
up to 18 decimals, and one final rounding. Overflow or a zero normalized result
fails closed.

## Failure and restoration

These values are in instance storage; TTL is extended to 120,960 ledgers when
below 60,480 on every read of the configuration (`config`, `config_hash`,
`diagnose`, `mark`). This storage lifetime is independent of economic
freshness. After feed restoration, old timestamps still fail age checks. Keep
provider code, instance and upstream feed entries alive using normal network TTL
operations; the provider cannot restore an archived code/instance or feed.

Errors: `1 Config`, `2 Unknown`, `3 Invocation`, `4 Identity`, `5 Missing`,
`6 Invalid`, `7 Future`, `8 Stale`, `9 Overflow`, `10 Locked`, `11 Schema`.
`Identity` is raised at construction and migration only. `Locked` is the
refusal of `upgrade`, `migrate` and `lock` after the lock. `Schema` is the reads' and
`lock`'s answer while a migration is pending, and `migrate`'s when the stored version is
ahead of the code's; `upgrade` never returns it (section 7.6). Diagnostics use zero for success.
A failed priced action rolls back; automatic refusal does not set/clear the
vault guardian pause bit. Pricing recovers permissionlessly once every feed leg is
valid again. D2 qualified basket exits and price-independent position recovery
retain their existing requirements.

## Running and reproducing

Use the pinned Rust/CLI tools in [local RPC instructions](local-rpc.md):

```sh
sh scripts/check.sh
# In tools/source-probe:
corepack pnpm install --frozen-lockfile
# The D3 mainnet probe and quotes ran from commit b318771 (SDK 13.3.0); check it out to reproduce them:
node tools/source-probe/probe.cjs docs/evidence/new-probe.json
python3 tools/source-probe/quotes.py docs/evidence/new-probe.json docs/evidence/new-quotes.json
# probe.cjs now takes a mode: the D4-02 testnet reads and tx, and one mainnet read (activation).
# The D3 local smoke below also ran from b318771; it does not deploy the released contracts.
# Start scripts/local-node.py with a fresh ignored directory in another terminal.
python3 scripts/d3-local-smoke.py
python3 scripts/d3-local-smoke.py --conversion
node tools/source-probe/local-resources.cjs artifacts/local/d3/manifest.json docs/evidence/new-local-resources.json
python3 scripts/d3-record-evidence.py
```

The mainnet probe derives SAC identities from issuer/code, records ledger and
WASM hashes, and downloads the checked upstream pair WASM under ignored local
artifacts. Its pool reads are liquidity research only; they do not feed pricing.
It only invokes read methods through unsigned
simulation; it has no signing/submission path. Primitive return-value decoding
avoids SDK 13 parsing of newer protocol-28 transaction metadata. The CLI 22
pinned at that commit cannot decode the current Reflector v6 specification; local RPC uses an
explicit controlled Reflector ABI fixture.
No claim of running deployed Reflector v6 on the protocol-22 node is made.
`local-resources.cjs` runs on SDK 17.3.0 since D4-02. On protocol 23 and later it records
`disk_read_bytes` (the protocol-22 `read_bytes` in `d3-local-resources.json` is not comparable).

## Activation procedure still required

Freeze the exact network, full source/asset mapping, quote paths and measured
limits; bind a fresh vault to the provider. The compiled 3,600-second age
ceilings are implementation limits, not approved production parameters. Check
that provider limits are no looser than the vault's reviewed limits.

Fixed addresses do not freeze upstream upgrades. Before activation, establish
monitoring for code hashes, metadata, admin changes and feed age; have the
guardian pause on an unexpected code identity and require
review plus D2's timelocked resume. This operational control is specified but not
implemented as a D4 service. Direct priced exits remain subject to D2 pause
semantics; monitoring is not an atomic onchain code-hash lock in soroban-sdk 29.0.1.

Reflector is the single price source. There is no second-source or TWAP check:
a stale-but-within-age or wrong Reflector price flows straight into vault
accounting, bounded only by per-leg `max_age` and the vault's `max_price_age`.
The measured stale-mark entry/exit profit in [acceptance](d3-acceptance.md) needs
an approved mitigation or economic risk decision before activation: the decision
is the [economic risk decision](#economic-risk-decision) below. No emergency
stale-price override is added.

## Economic risk decision

Risk. The vault prices a deposit and an exit at the Reflector mark. Reflector publishes a price each 300 seconds, so the mark can be behind the market. An account that deposits before a mark rises, and exits after it, takes a part of the gain of the other holders. A holder that exits before a mark falls leaves a part of the loss to the holders that stay. The test `feed_update_timing_exposes_residual_stale_mark_arbitrage` shows the gain.

Size. One mark update changes the equity E by dE. An account that deposited D before this update gains D * dE / (E + D), before fees. This gain is always below dE. The account cannot take more than the equity change of the mark updates between its deposit and its exit.

Decision. The team accepts this risk with no contract change until the lock. Before lock, the team adds a contract control by upgrade, or writes this decision again for the locked contract.

Reasons.

1. One event is limited to the equity change of one mark update.
2. The vault is upgradable until the lock. An entry and exit fee, a settlement delay or a deposit limit can be added by upgrade.
3. Each of these controls has a cost for every depositor. The choice between them uses the result of the external audit.

Controls.

- In place: the vault refuses a mark that is older than `max_price_age`, and the provider refuses a feed price that is older than `max_age`.
- In place: `redeem_in_kind` fails while the vault has a Blend position.
- In place: a USDC exit pays from spot USDC and from releasable collateral only.
- In place: the guardian pause stops deposits.
- At deployment: `max_price_age` and each `max_age` have the smallest value that the measured feed ages permit.
- At deployment: the monitor reports each account that exits less than 3,600 seconds after its deposit.

Review. The team reads this decision again in three cases: the external audit report arrives, the monitor reports an exit of this type with a gain, or the team prepares lock.
