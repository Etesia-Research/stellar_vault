# Etesia vault

[![Production line coverage](docs/coverage.svg)](#build-and-test)

This repository holds the Etesia vault contracts for Soroban. The vault takes USDC deposits and is also its own SEP-41 share token.
It executes keeper rebalance plans through Soroswap Aggregator v3 under onchain guardrails, supplies idle USDC to a Blend v2 pool and prices its holdings through Reflector.
For Tranche 3 (Mainnet) of the Application Build Award, it runs on Stellar mainnet; the testnet deployment of Tranche 2 (Testnet) stays below.

[App (mainnet)](https://portfolioatelier.etesiar.com/stellar_tf_vault/mainnet) · [Vault on Stellar Expert](https://stellar.expert/explorer/public/contract/CB2GDECXYRZGSMTVUEKDLWMP2PTPJK6HCM6EDR5Y5TNMD37KJQBE4ZG5) · [Portfolio Builder code](https://github.com/Etesia-Research/etesia-portfolio-builder)

Tranche 2 on testnet: [App (testnet)](https://portfolioatelier.etesiar.com/?network=testnet) · [Vault on Stellar Expert (testnet)](https://stellar.expert/explorer/testnet/contract/CD73M44EYNZOX7YWPSBMITVPERWNA6ZHDLAZ2XSM4RQM6V4XT7GYXFQH)

## Tranche 3: where to verify each measure

Each row quotes the award measure. Onchain links open Stellar Expert on mainnet, except Deliverable 7 measure 3, which the award places on testnet. The contracts are upgradable under an Etesia cold wallet until the lock that follows the external audit ([Mainnet deployment](#mainnet-deployment)).

### Deliverable 7: Mainnet Launch + DeFindex Strategy Interface

| Measure | Evidence | Onchain |
| --- | --- | --- |
| 1. Contracts deployed on Stellar mainnet with public addresses and verified source code | [Mainnet deployment](#mainnet-deployment)<br>[Deployment evidence](docs/evidence/t3-d7-22-mainnet-deployment.md) and [DeFindex evidence](docs/evidence/t3-d7-25-mainnet-defindex.md): code hashes read on chain, equal to the attested assets of [v0.2.0-rc.4](https://github.com/Etesia-Research/stellar_vault/releases/tag/v0.2.0-rc.4) | [ffe635f3](https://stellar.expert/explorer/public/tx/ffe635f3b2963c9fa5c833b9a26d788c145a1ceba19f8287924de3696387caa5) vault created<br>[4dfc020f](https://stellar.expert/explorer/public/tx/4dfc020fcac42f92326ea86e2e59853522a67ec2ce6fe0e7c9fcc1732f4f8c4a) pricing provider created<br>[faa57c44](https://stellar.expert/explorer/public/tx/faa57c448d15fb82171416538a8482b9f4e5eb8d80101bff06eef04610f39f0d) DeFindex adapter created |
| 2. Deposits, withdrawals and rebalances executed by real accounts from the live UI | [Vault page (mainnet)](https://portfolioatelier.etesiar.com/stellar_tf_vault/mainnet): deposit and withdrawal with a browser wallet; the keeper's rebalances listed with their transactions | [82d5b102](https://stellar.expert/explorer/public/tx/82d5b1024a4072f79abc79c90937317b7a026341725512dcd0668716204dde31) deposit of 1 USDC from the page, Etesia's operations account<br>[828eba15](https://stellar.expert/explorer/public/tx/828eba1577bcdcc101effc0541d5933052285f7ae4f00440594672611f81d954) withdrawal of 1 USDC from the page<br>[4932ba42](https://stellar.expert/explorer/public/tx/4932ba426d4b26b03287600cd940c82b238070b6b0083a3824fbee1f17cf44ce) rebalance by the keeper |
| 3. DeFindex Strategy interface callable and tested against a DeFindex vault on testnet | [Adapter code](contracts/adapter/src/lib.rs) and [tests](contracts/adapter/src/tests.rs)<br>[DeFindex vault on testnet](https://stellar.expert/explorer/testnet/contract/CD6UQVUB3HWKR6UHACDVXH2MNHIHEJJT7RUGI3A2ARZGYMNJG2P6UAJE) with the adapter as its strategy | Testnet: [29f55a78](https://stellar.expert/explorer/testnet/tx/29f55a788fb664c91993a54e2dfd3120f07a1ce873d7ec2fb4e91dcd2f379fe1) deposit with invest<br>[7f5f4f33](https://stellar.expert/explorer/testnet/tx/7f5f4f33f03689e3fcec049949efb3ebe593b6496486f9778de96adb5e9d972b) withdrawal paid by the adapter<br>[d62f3ba5](https://stellar.expert/explorer/testnet/tx/d62f3ba500074bf43a37472281c0d3b3727cd9931dea3792caed58977d7072bf) harvest<br>Mainnet: [b0c9a436](https://stellar.expert/explorer/public/tx/b0c9a43614e14d843746018be371b7cb070c6baaebab1ac7e2d3f1aff0fb5949) Invest |
| 4. Live vault metrics visible in the production dashboard | [Vault page (mainnet)](https://portfolioatelier.etesiar.com/stellar_tf_vault/mainnet): NAV, share price, holdings, Blend position, debt, health, return and rebalance history, each with its ledger or age | — |

### Deliverable 8: Market Data, Volatility & Volume Models

The venue is the synthetic-short path: a Blend v2 pool for the XLM borrow and Soroswap Aggregator v3 for the swaps.

| Measure | Evidence | Onchain |
| --- | --- | --- |
| 1. Venue market data captured and persisted continuously with automated gap detection | [Capture record and gap log](docs/evidence/t3-d8-capture-record.md): ledgers 65,910,977 to 65,948,528, 22 gaps detected, all backfilled; snapshot SHA-256 `d1dad104…7945` | — |
| 2. Volatility and volume model outputs validated against recorded venue data | [Models against the recorded data](docs/evidence/t3-d8-validation.md): fitted on ledgers 65,910,977 to 65,929,752, compared on 65,929,753 to 65,948,528, a verdict per model line; the vault's 12 mainnet swaps against the impact estimates | — |
| 3. Position sizing pipeline produces bounded target positions for the tradable universe | [Sizing pipeline](docs/evidence/t3-d8-sizing.md): 12 replay runs on the recorded data, no target outside its bounds, every target passing the contract's checks | — |

### Deliverable 9: Long-Short Trend-Following Vault Launch

The venue is the synthetic-short path: a Blend v2 pool for the XLM borrow and Soroswap Aggregator v3 for the swaps.

| Measure | Evidence | Onchain |
| --- | --- | --- |
| 1. Execution engine runs continuously against stellars.finance with verifiable order and fill history | [Vault page (mainnet)](https://portfolioatelier.etesiar.com/stellar_tf_vault/mainnet): targets and executions with their transactions | [a3005e74](https://stellar.expert/explorer/public/tx/a3005e74741ad5add46a71cce60bb1ed6abb66d9200ad82588f909d237b64518) first target<br>[72bd7c9b](https://stellar.expert/explorer/public/tx/72bd7c9b9aad9ce5c1c7c07a1aae4f4b2140ed2bf3839316ac6554e2a6271a34) first execution<br>[Keeper account](https://stellar.expert/explorer/public/account/GCUSBEZLNSZFIPX76VYFMXK7RWDCQS52ZWNSJPMOQFQVJOCBTVSF4PQ2) |
| 2. Vault open to external depositors and trading the long-short strategy on mainnet (or the most advanced public environment offered by the venue at that date) | [Vault page (mainnet)](https://portfolioatelier.etesiar.com/stellar_tf_vault/mainnet), deposits open<br>[Notice to depositors](docs/depositor-notice.md) | [290d499e](https://stellar.expert/explorer/public/tx/290d499ef4dcfd13c0befd1397762fc13b51073df7fc260d7209ca0757dd3771) target with an XLM short of 5% of equity, shorting enabled from ledger 65,948,693<br>[f516b43b](https://stellar.expert/explorer/public/tx/f516b43b9d24bb517ad56cc79a19b9bddb41d08bd5d87240d90d3c2139953a73) test short opened<br>[599c0a65](https://stellar.expert/explorer/public/tx/599c0a659a6581094ada0d016d0f0cbf694d845e2c69f7650ddde70bfe940fe4) test short closed, debt and collateral zero |
| 3. Live monitoring reports positions, PnL and risk in real time | [Vault page (mainnet)](https://portfolioatelier.etesiar.com/stellar_tf_vault/mainnet): positions, PnL, debt and Blend health with the ledger they were read at | — |

## Tranche 2: where to verify each measure

Each row quotes the award measure. Evidence links open this repository, the Portfolio Builder repository or the hosted app; onchain links open Stellar Expert (testnet).

### Deliverable 4: Soroswap Swap Execution + Blend v2 Yield on Testnet

| Measure | Evidence | Onchain |
| --- | --- | --- |
| 1. End-to-end rebalances executed on Stellar testnet through Soroswap and verifiable on-chain | [Reconciliation of 18 consecutive rebalances](docs/evidence/t2-index.md#t2-d4-10-reconciliation)<br>[Execution code](contracts/vault/src/execution.rs) | [fbea98ae](https://stellar.expert/explorer/testnet/tx/fbea98ae6856838d359b90bdaacc6f7e7c5542561a5ef8797ca45637aaa69ad7) target published<br>[9ca779f1](https://stellar.expert/explorer/testnet/tx/9ca779f1ea97dd6f0bbee629288a32f606eda76a1711c938d297a905ef893812) 17.21 USDC to 112.93 XLM |
| 2. Drift and signal triggers fire correctly under simulated market moves | [Decision record with the triggers that fired](docs/evidence/t2-d4-07-scheduled-decision-2026-11-12.json)<br>[Trigger rules](docs/tranche-2/tranche-2-quant-code-overview.md#4-triggers-d4-07) and [trigger tests](docs/tranche-2/tranche-2-quant-code-overview.md#12-test-suite) | [Keeper account](https://stellar.expert/explorer/testnet/account/GDGCL46KVU6FR2BU32PUGS7KBQCE6U4375JCR7NHU3PMX5K3O7VXJT7N) rebalance history |
| 3. Idle stablecoins deposited into a Blend v2 testnet pool; yield accrual reflected in vault NAV | [NAV read: Blend interest in total assets](docs/tranche-2/evidence/d4-08-nav-read-2026-11-14.md)<br>[Blend client](contracts/vault/src/blend.rs) | [aa8f8e19](https://stellar.expert/explorer/testnet/tx/aa8f8e1938be1311db3fc3004f9c6ace82f745f42beb1edd4780a777a739b4c8) supply 94.98 USDC<br>[8e6056c7](https://stellar.expert/explorer/testnet/tx/8e6056c7beb50e0659d9b04f71a2d8d3e4562ae5d291fc0c3fbdce6cbc255c7d) withdrawal on re-entry |
| 4. Plans violating vault guardrails are rejected on-chain | [13 rejected plans on the guard vault](docs/evidence/d4-09-guard-pre-2026-12-16-reset.jsonl) (the steps with `tx.status` `FAILED`)<br>[Guardrail checks](contracts/vault/src/execution.rs) | [2349d9b2](https://stellar.expert/explorer/testnet/tx/2349d9b2367466048636e5a07386e9ec25f04c6f6a94777cc60bf3ab3a1ae093) rejected for slippage<br>[Guard vault](https://stellar.expert/explorer/testnet/contract/CCUHQJ3FSGC26UOCLN3EK2DUO725ZLBVRUF5B7N36W6MB3DM4JEOC6VO) |

### Deliverable 5: Portfolio Builder Tool & Stellar Wallets Kit

| Measure | Evidence | Onchain |
| --- | --- | --- |
| 1. End-to-end testnet flow from Stellar Wallets Kit connection to allocation, deposit and withdrawal | [Portfolio Builder (testnet)](https://portfolioatelier.etesiar.com/?network=testnet)<br>[Portfolio Builder code](https://github.com/Etesia-Research/etesia-portfolio-builder) | [e48eeda4](https://stellar.expert/explorer/testnet/tx/e48eeda45a153b475f15f95c7d8787928e7aaa22dc43b6fc8ffd76cea43ee016) vault deposit<br>[c20b6c0b](https://stellar.expert/explorer/testnet/tx/c20b6c0bb3a2008d50882163b85959744f891a91f3b54a32200f50b6da159c3d) automatic trustline<br>[9af5108b](https://stellar.expert/explorer/testnet/tx/9af5108b89eead7a72f0b534da4795c91c334e8801745480bc4915f3beeb3d2a) withdrawal |
| 2. Indexed metrics displayed in the dashboard with sub-second retrieval for standard views | [Vault page](https://portfolioatelier.etesiar.com/stellar_tf_vault/testnet)<br>[Latency of the six standard views](docs/tranche-2/evidence/d5-05-latency-2026-11-12.md) | — |
| 3. Rebalance events and Blend yield reflected in the UI from indexed data | [Vault page](https://portfolioatelier.etesiar.com/stellar_tf_vault/testnet)<br>[Indexed events](https://portfolioatelier.etesiar.com/api/quant/vaults/flagship/events?limit=100) | — |

### Deliverable 6: Stress Testing, Monitoring & Mainnet Readiness

| Measure | Evidence | Onchain |
| --- | --- | --- |
| 1. Stress scenarios executed with documented results; invalid executions rejected on-chain | [Stress matrix](docs/tranche-2/d6-01-stress-matrix.md)<br>[13 rejected plans (Deliverable 4, measure 4)](docs/evidence/d4-09-guard-pre-2026-12-16-reset.jsonl) | [4c55ed60](https://stellar.expert/explorer/testnet/tx/4c55ed60dc50e7eaf29d6a0cd9bfe47d2aaf085e8eb641a236826103637c37bf) unfilled swap reverted<br>[05eb51e9](https://stellar.expert/explorer/testnet/tx/05eb51e981b1741e5eb35fc5d2fda004a9f18931c27a4dc1fa344c55857a507b) withdrawal, keeper and indexer stopped |
| 2. Monitoring and alerting operational for all testnet vaults | [Alerts with open and resolve times](docs/tranche-2/d6-03-alert-evidence.md) | — |
| 3. Mainnet deployment checklist completed and reviewed | [Mainnet readiness checklist](docs/tranche-2/d6-05-mainnet-readiness-checklist.md) | — |

The monitor posts each alert to a Telegram chat once when it opens and once when it resolves:

<img src="docs/tranche-2/telegram-monitor-alerts.png" alt="Telegram chat with the monitor's OPEN and RESOLVED alerts" width="480">

Also delivered: the [operations runbook](docs/operations.md), the [runbook drills](docs/tranche-2/d6-04-runbook-drills.md) and the [limits calibration](docs/tranche-2/d6-02-limits-v1.md) (rebalance thresholds, slippage caps and concentration limits).

## Transaction archive

Stellar testnet is reset periodically: no more resets are scheduled for 2026, and none has yet been announced for 2027 ([Stellar networks](https://developers.stellar.org/docs/networks#testnet-and-futurenet-data-reset)). Every transaction cited above is archived here with its envelope, result and meta XDR.

To read one:

1. Search [docs/evidence/t2-index.md](docs/evidence/t2-index.md) for the hash. The failed swap and the 13 guard rejections are in the files named under "Archived elsewhere".
2. Open the JSON file named in that section's heading and find the entry with that hash.
3. Decode a field with `stellar xdr decode --type TransactionEnvelope --output json-formatted <base64>` (`TransactionResult` and `TransactionMeta` for the others), or paste it into the [Stellar Lab XDR viewer](https://lab.stellar.org/xdr/view).

## Mainnet deployment

| Component | Id |
| --- | --- |
| Etesia vault, also the share token | [CB2GDECXYRZGSMTVUEKDLWMP2PTPJK6HCM6EDR5Y5TNMD37KJQBE4ZG5](https://stellar.expert/explorer/public/contract/CB2GDECXYRZGSMTVUEKDLWMP2PTPJK6HCM6EDR5Y5TNMD37KJQBE4ZG5) |
| Etesia pricing provider, reads Reflector | [CBVO4MAQ5S6K2OVQ3X66SZ2TIMUSGDWLNQENVR626HZDXKERMER5JDZ4](https://stellar.expert/explorer/public/contract/CBVO4MAQ5S6K2OVQ3X66SZ2TIMUSGDWLNQENVR626HZDXKERMER5JDZ4) |
| Etesia DeFindex adapter | [CBOB6WJI6TTMWBMTPIGSK5LW2AX3MWBEZB2AIWJ3ZALQSEESMJDHWNP7](https://stellar.expert/explorer/public/contract/CBOB6WJI6TTMWBMTPIGSK5LW2AX3MWBEZB2AIWJ3ZALQSEESMJDHWNP7) |
| DeFindex vault from the official factory, with the adapter as its strategy | [CAH4SJIEOTW4CSEECZ5OTPFAMQH2PT4JNGKZI6Z7RO3YSXIW6RACASHV](https://stellar.expert/explorer/public/contract/CAH4SJIEOTW4CSEECZ5OTPFAMQH2PT4JNGKZI6Z7RO3YSXIW6RACASHV) |

The external audit of the Etesia contracts is underway. The vault, its pricing contract and its DeFindex adapter are upgradable under an Etesia cold wallet; the lock is pending. The DeFindex vault's Manager can replace that vault's code. The [notice to depositors](docs/depositor-notice.md) is for everyone who holds shares of the Etesia vault, directly or through the DeFindex vault.

The Etesia contracts run release [v0.2.0-rc.4](https://github.com/Etesia-Research/stellar_vault/releases/tag/v0.2.0-rc.4). Their ids, roles, limits and code hashes are in the [deployment manifest](deploy/mainnet/manifest.json); the hashes read on chain are in the [deployment evidence](docs/evidence/t3-d7-22-mainnet-deployment.md) and the [DeFindex evidence](docs/evidence/t3-d7-25-mainnet-defindex.md).

## Testnet deployment

| Component | Id |
| --- | --- |
| Flagship vault (ETESIA-TF in the app), also the share token | [CD73M44EYNZOX7YWPSBMITVPERWNA6ZHDLAZ2XSM4RQM6V4XT7GYXFQH](https://stellar.expert/explorer/testnet/contract/CD73M44EYNZOX7YWPSBMITVPERWNA6ZHDLAZ2XSM4RQM6V4XT7GYXFQH) |
| Guard vault, tight limits for the guardrail tests | [CCUHQJ3FSGC26UOCLN3EK2DUO725ZLBVRUF5B7N36W6MB3DM4JEOC6VO](https://stellar.expert/explorer/testnet/contract/CCUHQJ3FSGC26UOCLN3EK2DUO725ZLBVRUF5B7N36W6MB3DM4JEOC6VO) |
| Keeper account (flagship executor) | [GDGCL46KVU6FR2BU32PUGS7KBQCE6U4375JCR7NHU3PMX5K3O7VXJT7N](https://stellar.expert/explorer/testnet/account/GDGCL46KVU6FR2BU32PUGS7KBQCE6U4375JCR7NHU3PMX5K3O7VXJT7N) |
| Etesia pricing provider, reads Reflector | [CC3ASLC6FIH76EVTMJIC2IAMVUS5Y5JYXI4WM4U5RPEUBPUGCWWSX5EB](https://stellar.expert/explorer/testnet/contract/CC3ASLC6FIH76EVTMJIC2IAMVUS5Y5JYXI4WM4U5RPEUBPUGCWWSX5EB) |
| Soroswap Aggregator v3, Etesia-deployed copy | [CBE32GUTQH657PTGU2ILOCY44QCOYTKKVMFW5TWFPTBZYSIMTZVUV5TH](https://stellar.expert/explorer/testnet/contract/CBE32GUTQH657PTGU2ILOCY44QCOYTKKVMFW5TWFPTBZYSIMTZVUV5TH) |
| Blend v2 pool | [CCEBVDYM32YNYCVNRXQKDFFPISJJCV557CDZEIRBEE4NCV4KHPQ44HGF](https://stellar.expert/explorer/testnet/contract/CCEBVDYM32YNYCVNRXQKDFFPISJJCV557CDZEIRBEE4NCV4KHPQ44HGF) |
| USDC (Blend testnet USDC) | [CAQCFVLOBK5GIULPNZRGATJJMIZL5BSP7X5YJVMGCPTUEPFM4AVSRCJU](https://stellar.expert/explorer/testnet/contract/CAQCFVLOBK5GIULPNZRGATJJMIZL5BSP7X5YJVMGCPTUEPFM4AVSRCJU) |
| tRESERVE, testnet stand-in for USTRY | [CCOF6WEYQQUFIMR4SEVELW4AGZAOYMGZCYCQVXN7AFGWZXXVEDPXQ5K7](https://stellar.expert/explorer/testnet/contract/CCOF6WEYQQUFIMR4SEVELW4AGZAOYMGZCYCQVXN7AFGWZXXVEDPXQ5K7) |

These are the Tranche 2 vaults. All their ids, roles, limits and code hashes are in the [deployment manifest](deploy/testnet/pre-2026-12-16-reset.json).
The upgradable revision is deployed on testnet as a separate vault, at release `v0.2.0-rc.2`, reached by upgrade of the `v0.2.0-rc.1` contracts at the same addresses; its manifest is [`deploy/testnet/t3-vault-r2.json`](deploy/testnet/t3-vault-r2.json).

### Deployed code

Both Tranche 2 vaults run WASM `ac188cbf790c3fa3a4112fb4f2abe0dfd587303936e2c132f2df9eb062d41b47`, and the pricing provider runs `3070b68c3ec31a8f200646c42a3305d92ff42ed83785d234572457c03733201c`.
Building commit [`5807b85`](https://github.com/Etesia-Research/stellar_vault/tree/5807b8535ed26224e7e6155ac65a6e4581d81752) with `stellar contract build --locked --optimize` (Stellar CLI 28.1.0, Rust 1.99.1) reproduces both byte for byte.

`master` adds after that commit the yield-limit tolerance ([`7e4934c`](https://github.com/Etesia-Research/stellar_vault/commit/7e4934c7dc8d2755a9c603247c4d3bbb08779e06), described in the [mainnet readiness checklist](docs/tranche-2/d6-05-mainnet-readiness-checklist.md#platform)), then the upgradable revision of the vault, pricing and adapter contracts.
Release [v0.2.0-rc.2](https://github.com/Etesia-Research/stellar_vault/releases/tag/v0.2.0-rc.2) is built from commit `7ad4226` of `master`.

## Asset universe

The strategy trades XLM, AQUA, ETH and BTC, with USTRY as the reserve and USDC for settlement.
The mainnet vault holds USDC, XLM, AQUA and USTRY.
The Tranche 2 testnet vaults hold XLM, USDC and tRESERVE, Etesia's testnet stand-in for USTRY.
They keep the strategy's XLM weight and split the rest between tRESERVE and USDC ([testnet mapping](docs/tranche-2/tranche-2-quant-code-overview.md#3-strategy-decision-and-target-builder-d1-d4-04)).

Mainnet routing and liquidity for each asset are measured in the [limits calibration](docs/tranche-2/d6-02-limits-v1.md#finding-2-mainnet-soroswap-liquidity-covers-only-xlm-and-ustry) and tracked in the [mainnet readiness checklist](docs/tranche-2/d6-05-mainnet-readiness-checklist.md#findings-from-d6-02).

## Related code

| Code | Where |
| --- | --- |
| Portfolio Builder: frontend and vault page | [Etesia-Research/etesia-portfolio-builder](https://github.com/Etesia-Research/etesia-portfolio-builder) |
| Keeper, indexer, metrics API and monitor | Private repository, open to reviewers on request. [Overview](docs/tranche-2/tranche-2-quant-code-overview.md) |

## Repository map

| Path | What it holds |
| --- | --- |
| [contracts/vault](contracts/vault) | The vault and share token: deposit and withdraw (`lib.rs`), plans and guardrails (`execution.rs`), Blend v2 (`blend.rs`), valuation (`pricing.rs`), pause and timelock (`governance.rs`), upgrade, lock and configuration (`upgrade.rs`), fees (`fees.rs`) |
| [contracts/pricing](contracts/pricing) | Pricing provider that reads Reflector feeds |
| [contracts/adapter](contracts/adapter) | DeFindex strategy adapter that mirrors the DeFindex strategy trait |
| [deploy/testnet](deploy/testnet) | Testnet deployment manifests |
| [docs/tranche-2/](docs/tranche-2/) | Tranche 2 records: stress matrix, limits calibration, alerts, runbook drills, mainnet checklist, NAV and latency evidence, quant code overview |
| [docs/audits/](docs/audits/) | Security reviews: each finding with its response, and the full reports |
| [docs/evidence/](docs/evidence/) | Transaction archive and its index, rebalance reconciliation, guard rejections, limits measurements, Tranche 1 records |
| [docs/](docs/) | [Revision specification](docs/revision-specification.md), [interfaces](docs/interfaces.md), [operations](docs/operations.md), [pricing](docs/pricing.md), Tranche 1 acceptance records ([vault](docs/acceptance.md), [pricing](docs/d3-acceptance.md)), [local network reproduction](docs/local-rpc.md) |
| [scripts/](scripts/) | Checks, WASM fetch, local node, testnet deployment and evidence recording |
| [tools/](tools/) | Local test fixtures, a read-only network probe and the resource measurement harness |
| [vendor/defindex](vendor/defindex) | Pinned DeFindex source, built as the parent vault for the adapter tests |

## Build and test

Pinned versions: Rust 1.99.1 ([rust-toolchain.toml](rust-toolchain.toml)), soroban-sdk and soroban-token-sdk 29.0.1 ([Cargo.toml](Cargo.toml)), Stellar CLI 28.1.0 and cargo-llvm-cov 0.9.1 ([docs/local-rpc.md](docs/local-rpc.md)).
Rust 1.84.1 with the `wasm32-unknown-unknown` target builds the vendored DeFindex vault for the adapter tests.

```sh
. scripts/env.sh   # optional: repository-local tools
rustup toolchain install 1.84.1 --profile minimal -t wasm32-unknown-unknown
cargo install cargo-llvm-cov --version 0.9.1 --locked
MAINNET_RPC_URL=<mainnet RPC URL> sh scripts/fetch-wasm.sh   # Soroswap WASMs used by the tests
sh scripts/check.sh
```

The check runs format, clippy, the tests and the optimized build, enforces a 90% minimum production line coverage and refreshes the badge.
At release `v0.2.0-rc.2` it passes 237 tests: 181 for the vault, 23 for the pricing provider and 33 for the adapter.
Production line coverage is 97.84% (2,496 of 2,551 lines).

To run the contracts on a local network, see [docs/local-rpc.md](docs/local-rpc.md).

## License

Copyright (c) 2026 Etesia Research Inc. Etesia-owned materials are available for inspection under the [Proprietary Source Inspection License](LICENSE).
Running, building, testing, modifying, distributing or deploying them requires prior written authorization and a separate signed agreement.
Vendored DeFindex code keeps its [GPL-3.0 license](vendor/defindex/LICENSE), and other dependencies keep their own licenses.
