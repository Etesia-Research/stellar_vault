# Mainnet deployment (D7-22)

Network: Stellar mainnet (`Public Global Stellar Network ; September 2015`). The values deployed are those of the [deployment manifest](../../deploy/mainnet/manifest.json).

| Contract | Id | Code hash read on chain at ledger 65944280 | Transactions |
| --- | --- | --- | --- |
| Etesia vault | [CB2GDECXYRZGSMTVUEKDLWMP2PTPJK6HCM6EDR5Y5TNMD37KJQBE4ZG5](https://stellar.expert/explorer/public/contract/CB2GDECXYRZGSMTVUEKDLWMP2PTPJK6HCM6EDR5Y5TNMD37KJQBE4ZG5) | `f50af345eb7117b236bc3e0e9efb4bfd80d55b7f584423657e4d3692c1538cd0` (`etesia-vault.wasm`) | Upload [d078af05](https://stellar.expert/explorer/public/tx/d078af05974dc2df94388a3969567ec6b5735c107ca4bd3b9c8a15c6b254af81), ledger 65944038<br>Creation [ffe635f3](https://stellar.expert/explorer/public/tx/ffe635f3b2963c9fa5c833b9a26d788c145a1ceba19f8287924de3696387caa5), ledger 65944274 |
| Etesia pricing provider | [CBVO4MAQ5S6K2OVQ3X66SZ2TIMUSGDWLNQENVR626HZDXKERMER5JDZ4](https://stellar.expert/explorer/public/contract/CBVO4MAQ5S6K2OVQ3X66SZ2TIMUSGDWLNQENVR626HZDXKERMER5JDZ4) | `1a6a54f0bf5114ae0a816cfecd2039bcf889ac74e8b4958f80bd6c0bef91ae23` (`etesia-pricing.wasm`) | Upload [d7a72319](https://stellar.expert/explorer/public/tx/d7a72319b9488a263b9e1da596687d27d9573bdd6b18b7586104f70e9639e3d6), ledger 65943870<br>Creation [4dfc020f](https://stellar.expert/explorer/public/tx/4dfc020fcac42f92326ea86e2e59853522a67ec2ce6fe0e7c9fcc1732f4f8c4a), ledger 65944218 |

## Release

| Item | Value |
| --- | --- |
| Tag | [v0.2.0-rc.4](https://github.com/Etesia-Research/stellar_vault/releases/tag/v0.2.0-rc.4) |
| Commit | [`41244fbcdcc7407e650e7c3e84f99d130f504e34`](https://github.com/Etesia-Research/stellar_vault/commit/41244fbcdcc7407e650e7c3e84f99d130f504e34) |
| Tracked hashes | [`deploy/releases/SHA256SUMS`](../../deploy/releases/SHA256SUMS): equal to the release assets and to the hashes read on chain |
| Build attestation | Verified for both WASM: workflow `.github/workflows/release.yml` at the tag, [run 48820829047](https://github.com/Etesia-Research/stellar_vault/actions/runs/48820829047) |
| SEP-58 verification | Passed for both WASM: each was rebuilt from the release's source archive to the same hash |
| Scan reports | [Scout](../audits/2026-12-10-scout-2.md) with [responses](../audits/2026-12-10-scout-2-responses.md); [Almanax](../audits/2026-12-10-almanax-2.txt) |
| Team review | The Etesia team's review of the release was signed before the deployment |

## Read back after the deployment

Read at ledger 65944280 with `scripts/mainnet-deploy.py readback`: every field matches the manifest.

- Each contract's executable is its release hash.
- The vault's `config()` equals the manifest field by field; `locked()` is false; `authority()` is the cold wallet; `schema_version()` is 2.
- The provider's `config()` equals the manifest; `authority()` is the cold wallet; `locked()` is false; `schema_version()` is 1; `mark` answers for XLM, AQUA and USTRY.
- The vault's `total_supply` is the seed's shares (1,000,000,000,000) and its `total_assets` is 1 USDC (10,000,000).
