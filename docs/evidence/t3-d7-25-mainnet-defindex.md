# Mainnet DeFindex adapter and vault (D7-25)

The Etesia DeFindex adapter and a DeFindex vault created by the official mainnet factory, which lists the adapter as its one strategy. Network: Stellar mainnet. Values are in units of 10^-7.

## Contracts

| Contract | Id | Code hash read on chain | Created by |
| --- | --- | --- | --- |
| Etesia DeFindex adapter | `CBOB6WJI6TTMWBMTPIGSK5LW2AX3MWBEZB2AIWJ3ZALQSEESMJDHWNP7` | `b16346818712c9048e584195f3b2e795fb61466e6d1b47d630e86acf38bcdfa4`, the release asset `etesia-defindex-adapter.wasm` of `v0.2.0-rc.4` | Upload `1520b23a501feee4bcf56dd3c968cfb0c6dd770dd3447acffbef291837174fc8` (ledger 65947851); creation `faa57c448d15fb82171416538a8482b9f4e5eb8d80101bff06eef04610f39f0d` (ledger 65947888) |
| DeFindex vault | `CAH4SJIEOTW4CSEECZ5OTPFAMQH2PT4JNGKZI6Z7RO3YSXIW6RACASHV` | `ae3409a4090bc087b86b4e9b444d2b8017ccd97b90b069d44d005ab9f8e1468b`, the vault code of the factory | `create_defindex_vault` on the factory `CDKFHFJIET3A73A2YN4KV7NSV32S6YGQMUFH3DNJXLBWL4SKEGVRNFKI`: `3b5874bbf6f81a9d5aeca69b22660d376a58ffb9c37594977dc9a02c4a399463` (ledger 65947927) |

The factory was read at ledger 65947769: code `b0fe36b2b294d0af86846ccc4036279418907b60f6f74dae752847ae9d3bca0e`, `vault_wasm_hash` `ae3409a4…468b`.

## Read back

| Read | Value | Ledger |
| --- | --- | --- |
| Adapter `asset()` | USDC `CCW67TSZV3SSS2HXMBQ5JFGCKJNXKZM7UQUWUZPUTHXSTZLEO7SJMI75` | 65947889 |
| Adapter `vault()` | The Etesia vault `CB2GDECXYRZGSMTVUEKDLWMP2PTPJK6HCM6EDR5Y5TNMD37KJQBE4ZG5` | 65947889 |
| DeFindex vault `get_assets()` | USDC with one strategy, the adapter, "Etesia vault", not paused | 65947929 |
| DeFindex vault roles | Manager and Fee Receiver `GANMYDV6HZP2PM47E6HC5FFN5MNGGWHWWME4IBRFRAWXGHGWUK2MMB64`; Emergency Manager `GBVPDT7H6MA65BGVZIEQ3HQYJG7KYGQXTMU2KWCYBTWGGOFD76GTR5MO`; Rebalance Manager `GCUSBEZLNSZFIPX76VYFMXK7RWDCQS52ZWNSJPMOQFQVJOCBTVSF4PQ2` | 65947929 |
| DeFindex vault `get_fees()` | `[0, 5000]` | 65947929 |
| Adapter `parent()` after `bind` `6c1765318815cc233a61f518b9bdd508a8211d891d49cbb39ac9172fbc141924` (ledger 65947958) | The DeFindex vault | 65947959 |

## Flows

| Flow | Transaction | Ledger | Read after |
| --- | --- | --- | --- |
| First deposit of 2 USDC by a plain wallet | `491b4bad7752d619b319c9f514bc03b5f386382cd4b67bc6a341c4e50f0e85a8` | 65947998 | Supply 20,000,000; idle 20,000,000; invested 0 |
| `Invest` of 2 USDC into the adapter, by the Rebalance Manager | `b0c9a43614e14d843746018be371b7cb070c6baaebab1ac7e2d3f1aff0fb5949` | 65948078 | Idle 0; invested 19,999,999; adapter `balance` 19,999,999; the adapter holds 2,006,803,059,021 shares of the Etesia vault |
| Deposit of 1 USDC by a plain wallet | `524bde4f87c0774260909885fd91f40d153e4cfe8a7fc19f517299fb10de5206` | 65948102 | Supply 30,000,001; idle 10,000,000 |
| Withdrawal of 10,000,000 shares by the same wallet | `773dce7b7e75fcc82df2bdd3a5639674cc8d80bd92ecf19adf5bdc4dd992f3bc` | 65948121 | The wallet received 9,999,998 USDC units; supply 20,000,001; idle 2; invested 19,999,996 |

## Notice

The [notice to depositors](../depositor-notice.md) covers holders through the DeFindex vault; the README's mainnet section links it beside the DeFindex vault's address.
