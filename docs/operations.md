# Mainnet operations runbook

**Scope.** The contract behaviour on this page is that of release `v0.2.0-rc.2` (commit `7ad4226`); release `v0.2.0-rc.3` has the same contract code (only test comments differ). Code citations are at `7ad4226`. Live identities and limits come from the deployment manifest in force. The [local RPC guide](local-rpc.md) reproduces the fixture deployment; never use its price feeds or known keys on another network.

**Rehearsal lines.** Each procedure ends with a **Rehearsal:** line: the testnet transaction hash and ledger of its rehearsal, or `none:` and the reason. Testnet contracts cited:

| Contract | Address |
| --- | --- |
| Flagship vault | `CCSQBTVMSEZBZQMFTH3KYBJQSTRUIJCAR2SK7RPNUGWVQ4M3ZVKK672L` |
| Flagship pricing contract | `CAENPTP3UQZKY7HZ73SQ43SCTQXZNUDHKRETOZ5N6ZNEOAYVKMCYO4RN` |
| Flagship adapter, DeFindex vault | `CDJM2WLEG2W25D6WKSCJSKR2CX6YTQFKHDC7RKTBD2ALVYUGWFYEOQDG`, `CD6UQVUB3HWKR6UHACDVXH2MNHIHEJJT7RUGI3A2ARZGYMNJG2P6UAJE` |
| Upgrade and lock rehearsal: vault, pricing contract | `CCYIGVD5WXBSSLCWFXT2BOZTWVLFWLHJGQ62HK4PA5BXWWW4Z4CNVNPY`, `CA2OTD77R4XJMZGMJBQMY46ENDUFKLOXEYPMBWBS46IBPJ26XQ7DUYOU` |
| Upgrade and lock rehearsal: adapter, DeFindex vault | `CB3SNCXHYFRESE4DC24KQ65WD4NT76TV5XWQULY7IMVZ4VGHNNVI775T`, `CC2H2TZFHJH5QYW5CV7GE6NFLAWBTINRDVAR7JCOHCKOCBXIXCODMKQN` |

A refused call has no transaction: its rehearsal is the RPC's simulation answer at the ledger named.

## 1. Rules for every procedure

1. Every mainnet transaction is approved by Etesia before it is sent.
2. Every transaction the cold wallet signs follows [Cold wallet signing](mainnet-signing.md). This page does not repeat it.
3. The cold wallet is the source account of its own calls.
4. A call signed by hand with the executor account is made only between two keeper cycles, never during one. The keeper signs from the same account; a hand call sent while a cycle is building its transaction takes the account sequence, and the keeper's transaction is then never included and expires. The keeper rebuilds at its next cycle with no operator step.
5. Read back after every transaction and archive the reads with the receipt.
6. Risk guards lift by themselves when their condition ends (section 14). The operator's only resume commands are `risk resume` for the drawdown stop, `keeper release` and `keeper clear` after a kill switch, and `keeper clear` after a halt on an indexer mismatch (section 22).

Rehearsal of rule 4: testnet, a hand `Invest` by the executor `e3de28c044bfd0483d2bac55c52d217757b1e0b99a23e81621d3189ef060375f`, ledger 6193419, was included while the keeper's execute `06d0bb385877e3fc9251d7f9b8a41c132bb4b3f24ec2c129221cfdd181f3091a` was journalled; that execute was never included, expired, and the next cycles ran with no operator step.

## 2. Roles and custody

`Config` holds three role addresses: `admin`, `executor` and `guardian` (`types.rs:91-93`). Fee shares go to `fees.recipient` (`types.rs:73`, `fees.rs:96`), which signs nothing in the vault.

| Role | Holder | Can call | Code |
| --- | --- | --- | --- |
| Admin | The Etesia cold wallet | Authorize the constructor; `announce(change)`, one pending change at a time; `apply_change(hash)` at or after `earliest`; `upgrade`, `migrate`, `configure` and `lock`, until the lock; the adapter's `bind` and `upgrade` | `lib.rs:302`; `governance.rs:21-26, 71-77`; `upgrade.rs:70-136`; `adapter/src/lib.rs:232-253` |
| Pricing contract's authority | The Etesia cold wallet, stored at construction | The pricing contract's `upgrade`, `migrate` and `lock` | `pricing/src/lib.rs:144-196` |
| Executor | The keeper service only | `publish_target` and `execute`, both refused while paused; `unwind`, `recover_supply`, `repay`, `claim_rewards`; `collect_fees`, `checkpoint_fees`, `extend_ttl` | `execution.rs:646-651, 665-678, 757-759, 815-817, 835-837, 850-852`; `lib.rs:638-648, 713-718` |
| Guardian | An account apart from the cold wallet and the keeper | `pause()`; `cancel(hash)` of the pending change | `governance.rs:11-13, 60-65` |
| New role holder | The address being appointed | Authorizes its own appointment inside `apply_change` | `governance.rs:86-90` |
| Holder or operator | Anyone with shares | Deposits, withdrawals and redemptions for its own shares | `lib.rs:144-147, 188-189, 662` |

On the DeFindex vault the cold wallet is the Manager and the Fee Receiver, the guardian is the Emergency Manager and the executor is the Rebalance Manager. The DeFindex vault's fee stays 0: with a fee above 0 a rescue no longer fits a simulation.

The guardian cannot unpause: `Resume` is an admin announcement that applies after the delay and only with positive equity (`governance.rs:97-102`). A fee change applies only with usable marks, positive equity and fees less than a year behind (`governance.rs:80-83`); a role change needs none of these. Pausing blocks issuance, `publish_target` and `execute`, not exits or recovery (`lib.rs:125-127`, `execution.rs:649-651, 676-678`). The executor chooses targets within the hard limits; the contract does not prove that it ran the quant model ([interfaces](interfaces.md)).

**Custody.** Each role is a Stellar account address. A contract authorization by a Stellar account is checked against its classic signers and medium threshold ([Stellar authorization](https://developers.stellar.org/docs/learn/fundamentals/contract-development/authorization#stellar-account)), so a role can become an m-of-n account later without changing its address (section 12). The cold wallet's key is held on a hardware device, used through Varial. The executor's key lives only in the keeper service, which has no public endpoint. Every mainnet role key is new; no testnet key is used on mainnet. A procedure for a lost key exists in the private custody record; it is not published here.

Rehearsal: on testnet the cold wallet's device signed a contract authorization and a contract creation, each with the cold wallet as source; the receipts are in the private custody record.

## 3. Monitoring that the procedures rely on

The monitor runs against the mainnet contracts from the deployment. The alerts named on this page:

| Alert | Opens when |
| --- | --- |
| A2 | No readable target, a target older than its limit, or a target epoch ahead of the clock |
| A4 | The vault is paused |
| A5 | A vault view (`state`, `config`, `total_assets`, `holdings`) fails; the message names the contract that raised the error |
| A6, A34 | A vault mark, or the Blend pool oracle's price, is older than its level |
| A7 | A pinned contract's code hash differs from the manifest |
| A8 | The aggregator's `config()` differs from the manifest |
| A10 | A contract's instance or code lives fewer ledgers than its level |
| A13 | A keeper journal alert; a halt stays open until it is cleared |
| A16 to A20, A23 to A25, A31 | Health, debt, exits, utilisation, borrow rate, pool status and settings, open auction, debt above the published short |
| A26 | `pending_change()` is not null |
| A27 | `locked()` of the vault or its pricing contract differs from the manifest |
| A28 | The vault, its pricing contract or its adapter has no code hash in the manifest |
| A29 | A Reflector feed the vault or the pool reads expires within its level |
| A30 | The reserve asset's issuer flags differ from their pin, or the vault is not authorized on it |
| A32 | Each `unwind`, `configure`, vault or pricing `upgrade`, `lock` or `migrate`, adapter `bind` or `upgrade`, and `executable_update` |
| A33 | Equity lost by `unwind` calls within one window above its level: the message asks for the guardian's pause |
| A36 | An account exits within 3,600 seconds of its deposit |
| A37 | The vault's configuration differs from the manifest in force |

An alert opens once and sends one message. During every timelock delay the guardian reads `pending_change()` itself (section 9).

## 4. Deployment

1. **Assets.** Take the WASM files of the vault, the pricing contract and the adapter from the attested release, never from a local build. For each: SHA-256 equal to `deploy/releases/SHA256SUMS` and to the release notes; `gh attestation verify <file> --repo Etesia-Research/stellar_vault --source-ref refs/tags/<tag> --source-digest <commit> --signer-workflow <the release workflow>` exits 0. Record the network's current resource limits.
2. **Manifest.** The reviewed manifest in `deploy/mainnet/` gives every constructor value. Check against it, before building anything:
   - each listed asset has a usable mark: the pricing contract's source for it answers a fresh price, and its Reflector expiration is not near (section 13). An asset without a usable mark is not listed;
   - `pool` is the Blend pool the manifest names: neither the constructor nor `configure` checks that the address is a pool;
   - borrowing, `max_debt_bps` and `pool_assets` (USDC and XLM) hold the approved test-short values, so the test short needs no `configure` (section 5).
3. **Upload** each code by hash if `stellar ledger entry fetch contract-code` finds no entry; the instance is then created from that hash, never from another reference.
4. **Pricing contract.** Deploy with its configuration and the cold wallet as authority. Read `config()`, `config_hash()`, `authority()`, `locked()` false, `schema_version()`, and each mark.
5. **Vault.** The constructor `__constructor(config, seed_from)` needs the admin's authorization, and the seed payer's when it differs (`lib.rs:301-305`). It rejects invalid fee terms (`fees.rs:9-16`) and out-of-range limits (`lib.rs:52-122`; section 4.2 of the [revision specification](revision-specification.md)). Each asset's decimals are read from its token contract, and exactly one Settlement asset must be the 7-decimal USDC. The constructor transfers the 1 USDC seed (`types.rs:7`; 1,000 USDC in releases 1 and 2) from `seed_from` and credits the seed shares to the vault itself; deposits to the vault's own address fail `SeedLocked`.
6. **Read back** before any deposit: the executable of each instance equals its release hash; `config()` equals the manifest field by field; `locked()` false; `authority()` the cold wallet; `total_supply` the seed shares; `total_assets` 1 USDC.
7. **Monitor.** Write the manifest with the code hashes, pin its SHA-256 where the services read it, and see A7, A27, A28 and A37 closed.

The DeFindex part follows the test short (section 5) and comes before the public offer through DeFindex:

1. Deploy the adapter with USDC and the vault, no parent. Read `asset()` USDC, `vault()` this vault, `parent()` refused with 401. The constructor accepts any vault address, so this read is what shows the adapter is this vault's.
2. Create the DeFindex vault through the official factory, upgradable, with the adapter as its only strategy, no deposit in the same call, fee 0, and the roles of section 2.
3. **Check before `bind`:** the DeFindex vault's code hash is the pinned one; its strategy list reads this adapter; its roles and its fee (`get_fees`) are as set in step 2. Then the cold wallet calls the adapter's `bind(parent)` once. The binding is permanent: a second call reverts with 418. `bind` has no lock check: it needs only the vault's upgrade authority and an adapter not yet bound, so it is made and read back before the lock.
4. Read `parent()` the DeFindex vault. Make one DeFindex deposit and one `Invest` (Rebalance Manager), read the adapter's `balance`, and add the adapter and the DeFindex vault's code to the manifest.

Rehearsal: testnet, release `v0.2.0-rc.1`: pricing deploy `935bc3b23efa5db408260579f9384ff7b53c8b1801a5ef3290ed142f31c3fe4c`, ledger 6175033; vault deploy with the seed `2c937ffd22dcfd64e80beb96aa1c57cc8107827c477d8ea9592ec80bb71f1a78`, ledger 6175043. DeFindex part: adapter deploy `e41340c556d3eec0235889ee9dbadac94ebb1db6c09419996cfefe1b7035ae73`, ledger 6191368; DeFindex vault creation `955abb3c1052b47a7342b06344c2dfcce7ff1076342ff4b22a3fecc3e0c05fb4`, ledger 6191370; `bind` `b4346c2071d018f2e99092e41ba617f043bc298af9a2ef374b9d36e38f5d2a12`, ledger 6191372; on the rehearsal instance, `bind` `c6e450d93cef313c0788dd3f5c2f9904376e2c5ded369b3411328539099eba66`, ledger 6192238. The testnet transactions were signed by a software key.

## 5. The test short

One test short, opened and closed whatever the signal says, on the seed and Etesia's own deposits, right after the deployment and before the public offer in the Builder and through DeFindex. Its size, Etesia's deposit and `max_debt_bps` are the three values approved together in the manifest. Every item is labelled as a test in the evidence.

1. Etesia's deposit: `deposit_bounded` signed by an Etesia account, a direct contract call.
2. Compare the share supply with the balances of the vault (the seed) and of Etesia's accounts. If any other account holds shares, stop and wait for Etesia's decision. Repeat the comparison after each execute and at the close; a later third-party deposit is recorded and reported.
3. Set `ETESIA_TEST_SHORT_BPS` to the approved size on the keeper service and redeploy it. The keeper publishes a labelled test target and opens the short: Collateral, Borrow and the swap of the borrowed XLM, in slices one `cooldown` apart.
4. The swap of the borrowed XLM passes only while the venue's price is within the keeper's all-in budget against the marks (90 bps). Outside it the keeper keeps the XLM in spot and tries again at its next cycle; the vault is then not yet net short.
5. After each execute: the keeper's reconciliation of holdings, debt and collateral equals the vault's and the pool's reads; record the risk daemon's readings and the level file in force.
6. A withdrawal while short by an Etesia account, above spot USDC and inside `max_withdraw`: it is paid from spot and a collateral release in one call, with health inside its bounds.
7. The close: set `ETESIA_TEST_SHORT_BPS` to 0 and redeploy. The risk daemon then reads the debt as open outside an approved test short and files `cap_short` 0 and a `flatten`: the close is made by that flatten. The keeper buys back, repays and releases.
8. The pool refuses a release that leaves debt with collateral under its minimum (`MinCollateralNotMet`, error 1224). The close ends when debt and collateral both read zero; record that ledger.
9. Unset `ETESIA_TEST_SHORT_BPS`. Keep `max_debt_bps` as it is (section 6, step 3).

Rehearsal: testnet, flagship. Short allowed by `configure` (testnet only; mainnet is deployed with these values) `dd7077fe0ca55642fe9b3e5c7ac693f48ff27d251dc6b0bf244344b0853b0239`, ledger 6193340. Open: test target `c3473f8e73e81093716c2592649002777665fa5af278a4bdfc9767d98c478cd1` and first execute without its swap (step 4) `4d5ad07a09754357a0c56b6278092a58240ea3f783cfac206c18765b7f651e6a`, ledger 6193360; slices `5ea5103619242a7dad836cf78c79539df01fad000c66ba36cb617875656130e4` (6193660), `9abfa7133cd640f373edeedbd2be3e3c1bf84bf00ed28f3d8493d72768e857a5` (6193677), `55c60ddb4c0166c4b17054f1ab4b633fd9a29a15808422ee9e3f98b35bf4bc31` (6193720). Withdrawal with a release `7cc5c13ae2540e4d895f8ec38f74620bd8d48f862d762604738889394c52cc8d`, ledger 6193751. Close by the daemon's flatten: repays `efb5e8a510ec660d02509bb03a425cdc06f511694a31c4af5dafd7679b828090` (6194031) to `268e4451401076f1a0274c9b98eb1a1bd7271cbd4b2deb9b61acf5c4a2e7695e` (6194082), then the release refused with error 1224 while dust debt stood; the dust (0.0001387 XLM) was repaid only after 1 XLM was sent to the vault by hand (`429a7a5635b43585d38426e519a071e4873f073abb2f4e084554b54b0645ff28`, ledger 6194327): `repay` `b2066d86e9e82afa249f0f57e8888357410e8ff7b937424488aaae3cb7ab6fb2` (6194332), `unwind` `9531da3b8501c8416b9b3e1e81fd77435595815f473c576f106eb0f4837a7a2e` (6194340), debt and collateral at zero at ledger 6194341. Run again on the corrected keeper: `repay` `e13cf971ab0daa6566487d526dd8cdbf7e5b034bf14cfbb05ac363c4b570f754` and `unwind` `d82d6eb14c1137242982d68886159f073c680c50be4ab6390e798fde04ae907c`, no debt and no collateral at ledger 6195716 in one keeper cycle, with nothing sent by hand. Second open after the daemon lifted its cap and flatten by itself: execute `548498403612ba61269408722aa28996d04705d4949aada7c0ac35c6cde719cd`. Configuration set back: `230167ef011c94ea9cf713712168a0e69931006b9452126ffb13700bad641645`, ledger 6195405.

## 6. The configuration call

`configure(config)` is the admin's, takes effect at once, and is refused once the vault is locked (error 21). It checks the constructor's bounds and refuses a change of `usdc`, the roles or the fee terms (`upgrade.rs:14-23`). It refuses to switch `borrowing` off while collateral or debt is open, and to remove an asset, the pool or a pool asset while the vault holds a balance or a position in it (`upgrade.rs:25-41`). A change of the assets, `borrowing`, `max_debt_bps`, `pool` or `pool_assets` removes the stored target, so the keeper publishes again. Every call raises `State.version`.

1. Read the whole `config()` and `holdings()`.
2. Build the new `Config` from the reviewed manifest; change only the fields meant to change.
3. Lower `max_debt_bps` only after the short is reduced under the new bound: `configure` accepts a bound below the open debt, 0 included, and every exit then waits for the keeper.
4. Add an asset only with a usable mark (section 4, step 2).
5. Simulate, send, read `config()` back whole, write the manifest, pin it, see A37 closed.

Rehearsal: testnet, flagship: `configure` for the test short `dd7077fe0ca55642fe9b3e5c7ac693f48ff27d251dc6b0bf244344b0853b0239`, ledger 6193340 (stored target removed); `max_price_age` 60 `1b969cb8f8c563e7fc542806b65687053117cf9992c522d914187b19844fdf84`, ledger 6193947, and back to 3,600 `6d2e3bd17dac3a0a8dd254f9897b9549e52630a8b7d1544cb2c85b077b563edd`, ledger 6193970 (A37 opened and resolved). Refusal after the lock: simulation on the locked rehearsal vault, error 21, ledgers 6192605 to 6192607.

## 7. Upgrade

Every call below is the upgrade authority's (`authority()`).

**Before any upgrade.**

1. Assets as in section 4, step 1.
2. Reads: `locked()` false, `authority()` the signer, `schema_version()`, no pending change, the installed code hash equal to the manifest's.
3. Save the state at a named ledger: `config()`, `state()`, `total_supply`, the target, the shares of each known holder, the allowances in use, the vault's balance of each asset, its Blend pool positions, the adapter's `balance` and the DeFindex vault's managed funds; `total_assets` and the marks with their feed timestamps.

**A release that changes the stored schema.**

1. Deploy the keeper for the new release first: it idles on the schema mismatch until the vault is migrated. The old keeper would halt and cannot encode the new target.
2. Make the upgrade with no short open: no debt and no collateral in the pool.
3. Simulate the `migrate` before sending the `upgrade`, and have it ready.

**Upgrading the vault.**

1. Upload the code if no entry exists for the hash (`--optimize=false`, so the hash stays the asset's).
2. `upgrade(new_wasm_hash)`.
3. When the release changes the schema, `migrate(config)` right after, in the next transaction. Between the two, `config()` refuses with error 22 (`Schema`) and the vault cannot serve. `migrate` removes the stored target when it migrates from schema 1, or when the new configuration changes the assets, `borrowing`, `max_debt_bps`, `pool` or `pool_assets`; A2 then shows until the keeper publishes again.
4. When the release keeps the schema, there is no `migrate`.
5. Compare with the saved state: equal balances, shares, supply, allowances, pool positions, pending change, `locked`, `authority` and every `State` field but `version`; `State.version` and `schema_version()` one higher and `Config` equal to the old one plus the additions, only when `migrate` ran; the code hash the asset's. `total_assets` is recorded, not compared as equal: it follows the feed rounds and the pool's interest.
6. Monitor: A7 opens with both hashes, and A32 for `executable_update`, `upgrade` and `migrate`. Write the manifest for the new release, pin it, see A7 closed. The A32 events close by themselves.

The pricing contract is upgraded the same way (`upgrade`, then `migrate` only when its schema rises); its marks are compared on the same feed round and its `config_hash` read.

Rehearsal: testnet, flagship, release 1 to release 2 with the new keeper deployed first and idle on the schema mismatch, no debt and no collateral: pricing `upgrade` `f1be6ecef0bbd8faa4c7a44e7e944d8f9b58b4202741bda0f3d66600cd345c38` (6191181); vault upload `483162c43f4510f9f9fb9f21e6a80f87939cfcdcfdf555aa5cde1fb3a0b88e61` (6191193), `upgrade` `8dc1423eba4234594e4c302983d959bfc453c78ff9dab118537b4d65a0f959d8` (6191197), `migrate` `6891023b90db8f4d8638089310792186050fcb31cf6f7717ce7f9a527bc5188d` (6191200). Rehearsal instance with an open position: `upgrade` `50bcb2d86f6660379be15ca44da8915e7982deb3a5eebd5ceffbee84f58f3f22` (6192222), `migrate` `657f8d4a1989699e80853d5dd114d91469ed4b03eb3e479718b05a743ae6736f` (6192224), state compared row by row.

## 8. A fix release

1. A new tag on the fixed commit; the release workflow publishes the three assets and the source archive; the hashes are appended to `deploy/releases/SHA256SUMS`. A new tag gives new hashes even with unchanged contract code, because the build records the tag and the source archive.
   Two rules are active on the vault repository: one refuses a force push or a deletion of `master`, one refuses a move or a deletion of a `v*` tag. A wrong release tag therefore needs a new tag name.
2. **A fix that puts no funds at risk:** tag, scan, rehearse on testnet, upgrade.
3. **A fix that puts funds at risk**, in this order: the guardian pauses (section 10); the fix commit is pushed to the public repository; both scans run on it; tag; attested release; testnet rehearsal; Etesia's approval; mainnet upgrade; read-back; `Resume` through the timelock. Trading stops for the whole of it; exits stay open.
4. Verify as in section 4, step 1; upload; `upgrade`; no `migrate` when the schema is the same; compare as in section 7; pin the manifest again.
5. **The adapter** is upgraded by its own `upgrade`, by the vault's upgrade authority. Read `asset`, `vault`, `parent` and `balance` equal before and after, then make one DeFindex deposit and one withdrawal the adapter pays.
6. A fix is possible only before `lock`. After it, a fix means a new vault and a migration of the depositors (section 19).

Rehearsal: testnet, rehearsal instance, release `v0.2.0-rc.3`: adapter upload `ead1f55bf6571bda136e866a855335814216e6bcc3118956282bce38396addf6` (6192382), adapter `upgrade` `53e93131f85785069e5781c8d408ab84ed80717c961f82889d7240fe2602db10` (6192384), DeFindex deposit `0f51bef2986d3d97e7465c6f4b3c2009181d8c74c7ab882c7caa27750e93e452` (6192391) and withdrawal paid by the adapter `c36840f213c6aca44da89ec45ce4bfbc7cc03deed79c72338dccb8a787a17d59` (6192395); vault upload `afb1c7602c780114f6a33ba09e1b4f7d3a95372223f9030f968f0fd3b57ce508` (6192398), vault `upgrade` with no `migrate` `79378e801674b852695955eb486e6978eeb803f89d3e87e91b6a4eba827e4b4c` (6192402). The pause and `Resume` of step 3: none, see section 10.

## 9. Timelocked changes

`announce(change)` stores one pending change whose hash binds the network id, the vault, the current `version` and the change (`governance.rs:31-43`). It applies no earlier than `ROLE_DELAY` = 34,560 ledgers later (`types.rs:12`). `apply_change(hash)` needs the admin's authorization, checks the hash and the ledger, and raises `version`; it compares the stored hash and does not recompute it, so a raise of `version` by `configure` or `migrate` does not cancel a pending change. While a change is pending, `announce` fails `Timelock` (#18): one pending change blocks every other, a pending `Resume` included, until it is applied or cancelled. Only the guardian cancels.

The changes: `Fees(fees)`, `Role(role, address)` and `Resume`. They work the same before and after the lock.

1. Read `config()`, `state()` and `pending_change()`; the last must be empty.
2. Admin: `announce`; record the returned hash and `earliest` from the `announce` event.

```sh
stellar contract invoke --id "$VAULT" --source "$COLD_WALLET_ADDRESS" --network mainnet --build-only -- \
  announce --change '{"Role":["Executor","'"$NEW_ADDRESS"'"]}'
```

3. During the delay the guardian reads `pending_change()` against the reviewed request and cancels anything else with `cancel --hash "$HASH"`.
4. At or after `earliest`, the admin applies with `apply_change --hash "$HASH"`, the cold wallet as source.
5. Once `earliest` has passed, a pending change is either applied or cancelled by the guardian. A change that is no longer wanted is never left pending: `apply_change` has no upper bound, so it could still be applied later.
6. Read back `config()` and `state()`: the new value, `version` + 1, no pending change. A26 closes.

Rehearsal: testnet, locked rehearsal vault: `announce` of a fee change `4eae8856706798b06c8863f827c14ea7cfaba87fc37402ebc23879e35dd6cb62`, ledger 6192610, `earliest` 6227170. Its `apply_change` cannot be sent before that ledger and was not sent; it stands on a labelled local test on the released commit: `cargo test --locked -p etesia-vault --lib -- after_lock`, 4 passed, among them `after_lock_a_timelocked_fee_change_a_role_change_and_resume_still_apply` (lock, announce, 34,560 ledgers, apply, `config().fees` read with `locked()` true). `cancel`: none, no change was cancelled on testnet in this release.

## 10. Pause and resume

1. **Pause:** the guardian calls `pause()`. It stops issuance, `publish_target` and `execute`. Exits, `unwind`, `recover_supply`, `repay`, `claim_rewards`, `collect_fees`, `checkpoint_fees` and `extend_ttl` stay callable. A4 opens.
2. On the DeFindex vault the guardian, as Emergency Manager, can pause the strategy and rescue it (section 15).
3. **Resume:** the admin announces `Resume` (section 9), and applies it at or after `earliest`, with usable marks and positive equity. A pending `Resume` blocks every other announcement until it is applied or cancelled.
4. Read `state().paused` false; A4 closes.

Rehearsal: none on testnet: the drills kept the flagship unpaused so that it stayed usable. `Resume` after the lock is in the local test of section 9.

## 11. Role rotation

1. Read `config()`, `state()` and `pending_change()`; the last must be empty.
2. **A lost guardian key is replaced before anything else is announced**: no one else can cancel, and one pending change blocks the others.
3. **The new holder signs a test transaction from the new address before the change is announced.** Record its hash.
4. Announce `Role` (section 9, step 2).
5. During the delay the guardian checks the pending change (section 9, step 3).
6. At or after `earliest`, the cold wallet sends `apply_change` as source, and the new holder signs its authorization entry for that call. The call refuses the vault's own address. If the new address cannot sign, `apply_change` fails: the guardian cancels the change.
7. Read back (section 9, step 6). After an executor change, read `target().epoch` (section 18).
8. **Executor:** switch the keeper's executor key at the apply ledger; until then its `execute` fails authorization. Set the DeFindex Rebalance Manager to the new address. Move the old account's remaining XLM.
9. **Guardian:** set the DeFindex Emergency Manager to the new address.

**A move of the admin to a different wallet, vault and pricing contract in one sequence.** The pricing contract has no role change and no call that replaces its stored authority; release `v0.2.0-rc.2`'s pricing `migrate` does not rewrite it. Before the pricing lock:

1. Publish a pricing release whose `migrate` writes the new authority address (section 8). The pricing `migrate` writes only when the release raises the pricing schema: the release raises it.
2. Announce `Role(Admin, new)` on the vault; at `earliest`, `apply_change` with the outgoing and the new wallet.
3. In the same window, the outgoing wallet sends the pricing `upgrade` and the `migrate` that writes the same new address. Read `authority()` of both contracts equal to the new wallet.
4. The fee recipient changes by a `Fees` change, announced after the role change is applied. The DeFindex Manager and Fee Receiver are moved by the Manager through the DeFindex vault's role calls.
5. After both locks the pricing authority authorizes nothing; an admin move is then the vault's role change alone.

Rehearsal: none for a role change or for the new holder's test transaction: a role change applies no earlier than 34,560 ledgers after its announcement, a delay the testnet rehearsal did not span, and no new holder was appointed. The timelock path is rehearsed by the fee change of section 9, and the local test of section 9 applies a role change on a locked vault. The pricing release that rewrites the authority does not exist yet.

## 12. Adding the multisig signers

After the external audit, signers and thresholds are added to the cold wallet's and the guardian's accounts with `set-options`. The accounts keep their addresses, so no role change is needed and the pricing contract's stored authority stays valid.

1. On each account, no single signer's weight, the master key's included, reaches the medium threshold; the high threshold, which governs later signer changes, is no lower than the medium.
2. The weights and thresholds leave the account usable when one signer is lost.
3. A master weight of 0 with too few other signers locks the account: check the sum of the remaining weights against each threshold before sending.
4. Rehearse the same `set-options` on a test account first; then on mainnet, read the account's signers and thresholds back and sign one test transaction under the new thresholds.
5. A guardian pause then needs more than one signer.

Rehearsal: none: the signers are added after the external audit, and the testnet role accounts are single-key accounts that the drills kept as they were; the rehearsal on a test account is step 4.

## 13. Extending a Reflector expiration date

Each asset on a version 7 Reflector feed carries an expiration date; an asset whose date has passed has no price, which stops every priced call of the vault. Etesia extends the dates itself.

1. A29 opens when a feed the vault's marks or the Blend pool's oracle read expires within its level. Read `expires` for each asset of the feed the pricing contract reads, and for the XLM and USDC entries of the feed the pool's oracle reads.
2. Read the feed's `fee_config()`: the XRF token and the daily fee.
3. An Etesia account holding XRF calls `extend_asset_ttl(sponsor, asset, amount)` on the feed, as sponsor; it burns XRF from the sponsor and returns the new date.
4. Read `expires` back; A29 closes.

Rehearsal: none: no extension was sent on testnet; the testnet feeds' dates were not near. The call is read from Reflector's public source.

## 14. Risk guards

The risk daemon runs in the keeper service (`python -m etesia_quant.risk loop --data-dir /data`). A guard is in force while its condition is open, and the daemon lifts it when the condition ends, after the condition has read clear for 1,800 s: the strategy trades again with no operator step. To stop a guard from acting, Etesia changes its level in the level file.

| Condition | What the daemon files | Ends |
| --- | --- | --- |
| Health under the deleverage level | `deleverage` to its target | By itself |
| Debt open outside an approved test short | `cap_short` 0, `flatten` | By itself |
| Debt above 1.25 times the test short | `deleverage` to the test short | By itself |
| Pool status, XLM utilisation or borrow rate at its close level, free USDC under its multiple (wind-down) | `cap_short` 0, `flatten` | By itself |
| XLM utilisation at its no-new-short level; pool settings changed | `hold_short` | By itself; pool settings once the pins hold the settings Etesia accepts |
| Health cannot be priced with debt open; a condition unread three cycles running | `hold_short` | By itself |
| Liquidation auction open | `cap_short` 0, `flatten` | By itself |
| Drawdown stop | `cap_short` 0, `flatten`, `halt` | `risk resume` |
| Kill switch | `flatten`, `halt` | `keeper release` and `keeper clear` |

With debt open and the pool's oracle unusable, `unwind` reverts with `Pricing`; `repay` from XLM held and `recover_supply` pass, since neither reads a mark.

**The wind-down.** When the Blend pool leaves the status or capacity the levels require, the daemon's flatten closes the short and the vault continues long-only. The cap lifts by itself once the condition has ended; in the long-only stage the keeper's short cap is 0 outside an approved test short, so no short opens again until Etesia approves one.

**The drawdown stop.** It holds at every cycle once open. After Etesia's decision:

```sh
python -m etesia_quant.risk resume --data-dir /data --by NAME --reason "..."
```

It ends the stop and clears the stop's own halt; the daemon releases the stop's cap and done flatten at its next cycle.

**The kill switch** is the daemon's flatten through the executor's `unwind` plus the guardian's pause.

1. In the keeper service: `python -m etesia_quant.risk kill --data-dir /data --reason "..."`. It files a `flatten` of cause `kill-switch` and a `halt`. The keeper unwinds (buy-back, Repay, Release) until debt and collateral read zero, and publishes no target.
2. The guardian's `pause` is Etesia's act, signed from the guardian's account (section 10).
3. To undo it, once its cause is resolved: release the flatten and clear the halt.

```sh
python -m etesia_quant.keeper release --data-dir /data --request <flatten id> --by NAME
python -m etesia_quant.keeper clear --data-dir /data --alert <halt alert id>
```

4. If the vault was paused, `Resume` follows through the timelock (section 10).

Rehearsal: testnet, flagship. Deleverage: the keeper's `repay` calls `38159f67c4158f99dfee66a6d1023cd7c6c0494875bb7275f5ee2e34d272eb96` to `a32ff4496d17260fd0ccf918c36d61829469d965261e4e1e428f8be6d6fea1c4`, ledgers 6193782 to 6193821, health 16,000 at the end. Hold: XLM utilisation raised to about 4,500 bps by `508695d94e143a6b22fd6650140d521a724c9ef6ecdc28fb1a9796b242d26fe4` (6193977) and `524d22bac2337fcf37f04b6abc50e353c8490e0eb792a14230ee2ed9120a9fc6` (6193980), lowered by `96aa905539deffb5c2e5513dfb4111fdeb198f7a331e19fc18c69ffc2da95a2e` (6194010) and `053107a9a50b2f1654a123a18c235c436d83504e51b1e32563a354928803d964` (6194012); the lift: the daemon released its `hold_short` by itself, journal row "risk daemon: lifted hold_short request 3: no open condition asks it" (no transaction). Debt outside an approved test short: section 5, close. Wind-down: the pool's free USDC put under twice the collateral by `6145571901584c5e30283a60969c1fe2251ec4b3d1817de04a0f98f01bb129e4` (6194702); the daemon filed the cap and the flatten and the keeper repaid the debt; the keeper's release then failed on its declared write bytes and the keeper halted, and the collateral was released by a hand `unwind` of the executor `63e7d0aa9e2307281c39b3f3e2ce62d801a069c7f5f866203b5e7a32d7710ad5` (6194938); its lift: by the daemon itself after the pool's free USDC was restored by `b7d8cda159eaf8c49d8896ef26a496472c71aaf482c61c29ac65be7261402317` (6194923); a hand `keeper release` during the quiet time was filed again by the daemon at once. Kill switch: `risk kill` filed the flatten and the halt, and the keeper's `unwind` `d35e41cba232513e84710daa5956826e6549b800f96038ba0d01e428b0ba0ec7` left no debt and no collateral at ledger 6195352; undone by `keeper release` and `keeper clear` (no transaction). The guardian's pause was not sent. Drawdown stop: tripped with its levels set at 1 bps in a drill level file, the daemon filed the cap and the halt (no transaction); `risk resume` ended it and cleared its halt (no transaction). Open auction: none on testnet, nobody can move a price on the deployed oracle path; labelled local tests on the pinned pool code, `cargo test --lib -- auction`, 7 passed, among them `an_open_auction_is_deleted_by_an_unwind_that_buys_back_from_spot_repays_and_then_releases`.

**Cases the operator reads in the journal.**

- **A flatten under a halt.** A flatten that ends at dust keeps the dust and the collateral until the halt clears; the position is released when the halt is cleared.
- **Repeated `host:resources`.** A call that exceeds a declared resource is sent again from a fresh simulation, three sends a call, and never halts the keeper. The operator who reads it repeating in the journal files the halt.
- **A refused `risk resume`.** A resume that fails while clearing has already ended the stop: read the halts and clear the stop's own with `keeper clear`.
- **A lift that does not come.** One needed read failing for good blocks every lift, and the short stays held as `reading-incomplete`: check the failing read first.
- **A33 covers the `unwind` only.** A deleverage or a flatten goes out as many small `repay` calls that A33 does not read; the drawdown checks and the daemon's stop read the equity.

A keeper restart with a short open needs no operator step: the next cycle resolves its attempts. Rehearsal: four redeploys of the testnet keeper service with debt open, each followed by cycles with no operator step (no transaction).

## 15. Failed-withdraw service

A holder whose withdrawal is refused because the vault holds too little spot USDC reports it from the Builder, signed by the holder's wallet (`POST /v1/vaults/{name}/withdraw-reports`, answered 202 with a report id). The keeper serves reports first come, first served: `recover_supply` first, then an exempt `unwind` while debt holds the exit back, then the amount held in its next targets. The report reads `served` when the holder can withdraw, and the Builder offers the retry.

1. Read the report: `GET /v1/vaults/{name}/withdraw-reports/{id}` gives `status`, `serving_up_to` and a fresh `max_withdraw`.
2. A report that stays `open` with `serving_up_to` 0 waits for older reports: the keeper serves reports up to 2,000 bps of equity over 17,280 ledgers.
3. A DeFindex rescue above the bound returns nothing until the strategy's whole balance is inside the vault's `max_withdraw` of the adapter, and then all of it. Read the adapter's `balance` for the DeFindex vault against `max_withdraw` of the adapter; the Emergency Manager sends the rescue, simulated first, once the second covers the first.

Rehearsal: testnet, flagship, through the Builder's client: report id 1 answered 202 at ledger 6193755 (no transaction); the keeper's `recover_supply` `679566e6d7bba017df518f1c13f1aff0ad65e45008b39f08106c6ed8018a1e71`, ledger 6193757; the retry `5f94b3550be0892a11cb8deaa87ae147e7247cfbb9acac2d7b586a335a7d49f7`, ledger 6193921. The rescue: none on testnet; the rescue rule is measured locally on the pinned DeFindex code.

## 16. Direct exits and liquidity recovery

**Direct USDC exit.** A holder's own exits (`withdraw`, `redeem`, their bounded forms, `redeem_in_kind`) need no keeper while fees are less than a year behind.

1. Read `config`, `state`, `holdings`, `max_withdraw(owner)` and `preview_redeem(shares)`. Share units are 12 decimals; USDC units are 7.
2. If fees are more than one year behind, the executor calls `checkpoint_fees()` until `last_fee` is within one year of ledger time; each call keeps the elapsed entitlement.
3. Sign a bounded exit:

```sh
stellar contract invoke --id "$VAULT" --source "$OWNER" --network mainnet -- \
  redeem_bounded --shares "$SHARES" --receiver "$OWNER_ADDRESS" \
  --owner "$OWNER_ADDRESS" --operator "$OWNER_ADDRESS" \
  --min-assets "$MIN_USDC_ATOMS" --deadline "$DEADLINE"
```

A failed call leaves ownership and custody unchanged. Signing as a delegated operator needs an unexpired share allowance. Never infer settlement from a simulation. A USDC exit with debt open pays from spot USDC, then from released USDC collateral, and must leave debt within `max_debt_bps` of equity and health at or above `min_health_bps`; `max_withdraw` returns that bound, and 0 while the pool's oracle cannot be used with debt open.

**In-kind redemption.** `redeem_in_kind(shares, owner, receiver, minima, deadline)` works only when every holding is spot: no Blend supply, collateral or debt. Read the asset order from `config` to build `minima`. It pays every asset with a non-zero amount to the receiver, and one failed transfer reverts the whole call: **the receiver must be able to hold every asset paid** (a trustline for each classic asset, and an authorized one for the reserve asset). A receiver that cannot hold one of them stops its own redemption; a freeze of the vault's reserve-asset balance by its issuer stops every in-kind redemption while it lasts (A30). The DeFindex adapter always uses USDC and cannot take this exit.

**Liquidity recovery, executor only.**

- `unwind(actions, nonce, deadline)` with a reviewed quote translated to Aggregator v3 `routes` of `Hop::Soroswap`, `Hop::Aqua`, `Hop::Sushi` or `Hop::Comet` through configured pools (`route_contracts`, and `aqua_pools` for Aquarius); a `Hop::Phoenix` is refused. Read the current nonce first. Only withdrawals, repayments, collateral release and swaps toward USDC or an owed asset are allowed. A buy of the debt asset cannot exceed the debt less spot by more than `max_slippage_bps` of that shortfall, and must be repaid in the same call. Proceeds stay in the vault. Per-leg and slippage limits apply; the window's turnover and loss limits apply unless the call's legs are only buy-backs, repayments and releases. `unwind` has no spot floor and no cooldown. No new borrowing can finance an exit. Re-simulate after every leg and use the new nonce.
- `recover_supply(asset, amount)` withdraws unencumbered supply; `repay(asset, amount)` repays from spot. Both are price-independent and callable while paused; they cannot trade, release collateral or increase debt.
- `claim_rewards()` needs a Reward asset in the configured list. A pending reward does not make priced calls revert.
- Frozen protocols or a pool short of liquidity can block recovery; keep the shares and retry after the condition changes.

Rehearsal: testnet, flagship: withdrawal from spot through the Builder's client `3993a88187177630714fe1b551f8455054ab970505e15dd403b48df718e76e2d` (6192549); full exit from the Builder page with a browser wallet `7b0164737f53db44d61538e7b1a90eff3f918d6ec9dd7f32f9ab5245f2ec8962` (6192580); `checkpoint_fees` by the executor between two keeper cycles `b455030d243ba1a37a28f28b5c9bccf04548df10559ad4da0df11b41d5ca7a98` (6193990); `recover_supply` (section 15); `repay` `5cc1e4aa39572e9e2f1b581a2c9fe347f54a35857009559f67ee678fa4a652a7` (6193928); `unwind` (a Release, by hand) `63e7d0aa9e2307281c39b3f3e2ce62d801a069c7f5f866203b5e7a32d7710ad5` (6194938). In-kind redemption: none on testnet: the flagship held a Blend supply throughout.

## 17. Price outage

**A stale mark.** While a mark is older than `max_price_age`, every priced call refuses with `Pricing` (#7): `total_assets`, deposits, withdrawals, and every DeFindex operation on the strategy; `max_withdraw` reads 0. The daemon holds the short; A5 opens. Everything resumes when a fresh mark lands, with no operator step. Oracle restoration alone does not restore pool liquidity.

**A feed that ends while collateral is in the pool.** Prevention is section 13. If a feed the vault or the pool reads stops publishing:

1. The guardian pauses (section 10): deposits stop.
2. The executor repays debt from XLM already held (`repay`), and frees supply (`recover_supply`); neither reads a mark.
3. A collateral release, a buy-back and a USDC exit all read the marks, and `redeem_in_kind` refuses while collateral is open: the collateral stays in the pool until a mark returns.
4. Before the locks: a pricing upgrade whose migration points the source at a working feed, or a vault `configure` of `oracle` (sections 6 and 7), restores the marks. After both locks this is a dependency change (section 19).

Rehearsal: testnet, flagship, the stale mark with debt and collateral open, induced by `max_price_age` 60: `1b969cb8f8c563e7fc542806b65687053117cf9992c522d914187b19844fdf84` (6193947), set back `6d2e3bd17dac3a0a8dd254f9897b9549e52630a8b7d1544cb2c85b077b563edd` (6193970); the withdraw and the DeFindex deposit, withdraw and `Invest` refused with #7 by simulation. The exit after a feed has ended: none: a feed cannot be ended on testnet.

**The stale-mark risk decision.** [Pricing](pricing.md#economic-risk-decision) records the accepted risk of entries and exits at a lagging mark. The team reads it again in three cases: the external audit report arrives; the monitor reports an exit within 3,600 seconds of its deposit, with a gain (A36); the team prepares the lock (section 20).

## 18. Compromise responses

**A suspected executor compromise, before the lock.**

1. The admin sends `configure` with `max_leg_bps` 0 (section 6): every leg of `execute` and `unwind` is refused at once, with no timelock. The keeper's own unwinds stop too.
2. The guardian pauses (section 10).
3. The admin announces the executor's replacement (section 11); it applies no earlier than 34,560 ledgers later.
4. Read `target().epoch` against the ledger close time. An epoch ahead of the clock blocks every later target. Before the lock, clear it with a `configure` that removes the stored target: `max_debt_bps` raised or lowered by 1 (a bound already at 5,000 cannot be raised), then set back.
5. After the new executor is in place, `configure` restores `max_leg_bps`, and `Resume` follows through the timelock.

After the lock there is no `configure`: pause, then rotate. Until the rotation applies the key can still `unwind`, bounded by each window's turnover and `max_loss_bps`, and by `max_slippage_bps` on buy-backs up to the debt. A33 asks for the pause when unwind losses in a window pass their level.

**A compromised guardian.** A stolen guardian key can pause and cancel every announcement, its own replacement included; exits and recovery stay open. `configure` and `migrate` refuse a role change. Before the lock, the cold wallet's `upgrade` to a release whose migration writes a new guardian is the way past it. After the lock, the multisig of section 12 guards against it.

**A compromised upgrade authority.** Until the lock, the cold wallet's key can upgrade the vault and the adapter and change the vault's configuration at once, with no timelock and no `cancel`; until the pricing lock it can replace the pricing contract's code, and with it every mark. There is no on-chain stop against it before the lock.

1. Alerts: A7, A27, A28, A32 and A37 report each change.
2. The guardian pauses: deposits stop.
3. Do not lock. While Etesia still holds the key, upgrade each changed contract back to its attested release (section 7) and move the admin to a new wallet (section 11).
4. After both locks the key can only announce and apply, and `bind` an adapter that is not yet bound; the guardian's `cancel` within the delay is the control.

**Lost keys.** A lost guardian key is replaced before anything else is announced (section 11). The procedure for a lost cold wallet key is in the private custody record.

Rehearsal: none: a compromise is not staged. Its calls are rehearsed in their own sections: `configure` (section 6), role change (section 11), `upgrade` (section 7).

## 19. Dependency changes

**Before the lock.** For an aggregator pause, upgrade or deprecation, or a pool or feed that changes: the guardian pauses if trading must stop, then the cold wallet re-pins the router and the hop and pool allowlists, the pool or the oracle by `configure` (section 6), or ships a release (section 8).

**After the lock** a dependency cannot be re-pinned. The response:

1. The guardian pauses: deposits and trading stop; exits stay open while the dependency allows.
2. A new deployment of the current release with the new dependency (section 4), its test short and its lock in turn.
3. Holders move: they exit the old vault through its own exits and deposit in the new one. DeFindex users move to a DeFindex vault bound to the new adapter.

While the aggregator is paused every swap is refused; withdrawals inside `max_withdraw` still pass. A8 opens.

Rehearsal: testnet, the aggregator copy paused `aa97abf3906b489a4fc6080c52167179eb772783c8e3c3826330b4986b9bce07` (6193995) and unpaused `dfbf43fc1e509d659cfda8a3b7a4a132ff111b55b798ce8430402e4118b52792` (6194282); while paused a withdrawal inside `max_withdraw` simulated and passed and the keeper's execute was refused with error 1, `Paused` in the aggregator's error table. A new deployment and holder migration after a lock: none: no locked vault was replaced on testnet; the deployment of section 4 is its rehearsed part.

## 20. The lock

The lock follows the external audit and the multisig. Before it:

- Etesia decides whether the swap router and the hop and pool allowlists need a timelocked replacement path; if so, it is built and applied by upgrade before the lock;
- the stale-mark risk decision is read again (section 17): a contract control by upgrade, or the decision written again for the locked contract;
- the DeFindex vault's upgradability is ended one of two ways: if DeFindex vault code without an upgrade path is confirmed, the Manager upgrades the DeFindex vault to it and nobody moves; otherwise a second DeFindex vault is created not upgradable, with a further adapter instance bound to it, its users are asked to move, and the first stays open for withdrawals.

**Read before `lock`, at one ledger, and keep the reads:**

- the whole `config()`, field by field against the intended configuration; `max_leg_bps` and `max_turnover_bps` above 0;
- `pending_change()` none, or one meant to be applied after the lock;
- `target().epoch` not ahead of the ledger close time; an epoch ahead of the clock is cleared first (section 18, step 4), because after the lock no `configure` can remove it;
- `schema_version()` the release's; the code hash of the vault, the pricing contract and the adapter equal to the release assets meant to stay;
- the roles (`admin`, executor, guardian, fee recipient) and `authority()`;
- the adapter: `vault()` this vault, `parent()` the DeFindex vault, and one deposit and one withdrawal passed on that code;
- the pricing contract: its marks, its `config_hash`, `locked()` false, and the vault's `config().oracle` naming it.

**Then, in this order:**

1. Pricing contract `lock`. Read `locked()` true. The vault does not check that its pricing contract is locked: both are locked, the pricing contract first, so that a locked vault never reads an upgradable price source.
2. Vault `lock`. Read `locked()` true.
3. Simulate, and keep the answers: vault `upgrade`, `migrate`, `configure` (each error 21), adapter `upgrade` (error 418), pricing contract `upgrade` (error 10).
4. Monitor: A27 opens for each contract and A32 for each `lock`. Write the manifest with both `locked` true, pin it, see A27 closed.
5. The Builder's status panel reads "Locked" for both; the "audit underway" warning goes with those two reads, in the Builder, in the README and in the notice to DeFindex users.

**After the lock.** Still possible: `announce` then `apply_change` after 34,560 ledgers for fees, roles and `Resume` (section 9); the guardian's pause; deposits, withdrawals, targets and `execute`. Cannot be undone: the lock of each contract; with them the code of the vault, the pricing contract and the adapter, every `Config` field outside the timelocked changes, the adapter's `vault` and `parent`, and the pricing contract's configuration. `authority()` still reads an address and has no power left over the code; the one call it keeps is `bind` on an adapter that is not yet bound.

Rehearsal: testnet, rehearsal instance (vault locked first there; either order passed): vault `lock` `28c323953a3e63f47330ee6a199f1838282559ad9470dc36901484429e3218d2` (6192605); pricing `upgrade` `ee42cbb0504646fd445fdeee7d76c8c75516f33e36d9dea9b507f65272cc2016` (6192639) and `lock` `56e10eb56aaa122cfbf03e01a35510c7976bc6c7c36ee8796e78695e9e4488f1` (6192642); refusals by simulation at ledgers 6192605 to 6192607 (vault 21, adapter 418) and 6192642 to 6192643 (pricing 10); the timelocked change after the lock: section 9.

## 21. TTL and restoration

Instance state holds config, supply, high-water mark, dust and time, nonce and version, guard, target, pending change, schema and lock. Balances and allowances use persistent storage. Mutations extend the instance and touched entries at a 172,800-ledger threshold to 518,400 ledgers; a read extends nothing. `extend_ttl(owners, spenders)` is executor-only and touches up to 16 owners and 16 spenders; it extends nothing above the threshold. Code TTL is maintained with Stellar's code-extension transaction. Blend positions belong to the pool and use its own restoration.

Before expiry, use `stellar contract extend` for code and instance and `extend_ttl` for balances and allowances. After archival, restore the original entries:

```sh
stellar contract restore --wasm-hash "$WASM_HASH" --source "$PAYER" --network mainnet
stellar contract restore --id "$VAULT" --source "$PAYER" --network mainnet
stellar contract restore --id "$VAULT" --key-xdr "$BALANCE_KEY_XDR" \
  --durability persistent --source "$PAYER" --network mainnet
```

Persistent keys are XDR ScVal vectors `[Symbol("Balance"), Address(owner)]` and `[Symbol("Allowance"), Address(owner), Address(spender)]`; encode them with `stellar xdr encode --type ScVal`. These are network restore operations, never constructor calls or data reinitialization. Since protocol 23 a simulated invocation lists archived footprint entries and the sending transaction restores them itself. Compare supply, high-water mark, nonce and version, balances and pending change with the pre-archive snapshot before resuming. A10 alerts when a contract's instance or code lives fewer than its level.

Rehearsal: testnet, flagship: `extend_ttl` by the executor between two keeper cycles `73d3cda6980c2c7b49bc3fd4fad4bade5c1353389e7fcf688e39f92be44b1b80` (6193992), a receipt of the call: the entries were above the threshold. Archival and restore: a local drill on an isolated protocol-30 node with `min_persistent_ttl` lowered to 16 ledgers archived the vault code, a token instance, code and persistent balance; the three `stellar contract restore` forms above restored them, and the balance read back unchanged.

## 22. Reconciliation check

The indexer's completeness check compares the indexed history with the chain over a ledger range:

```sh
python -m etesia_quant.indexer check --data-dir /data --start <ledger> --end <ledger>
```

Exit 0 passed, 1 failed, 2 not checkable (outside retention, past the cursor, over a gap, or a read failed). A mismatch files a `halt` for the vault and the keeper stops trading; report it to Etesia with the check's report. Once the mismatch is explained and Etesia has decided, the operator ends the halt:

```sh
python -m etesia_quant.keeper clear --data-dir /data --alert <halt alert id>
```

Rehearsal: testnet, flagship, ledgers 6191600 to 6194320 (no transaction): passed, 288 indexed rows against 288 chain events, 97 vault transactions, 0 mismatches.
