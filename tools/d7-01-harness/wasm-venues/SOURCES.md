# Aquarius auxiliary code fetched from mainnet (D7-01 harness, `venues.py`)

Code the Aquarius router or a pool needs locally, beyond the Aquarius router and pool code. The files are kept in
`fixtures/wasm/` and listed in `fixtures/wasm/SHA256SUMS`, so `scripts/fetch-wasm.sh` fetches them by hash. Each file is the WASM of the
mainnet contract named here, fetched read-only with
`stellar contract fetch --id <contract> --rpc-url https://soroban-rpc.mainnet.stellar.gateway.fm --network-passphrase 'Public Global Stellar Network ; September 2015'`
on 2026-12-09 (mainnet ledger 65,911,556 at the fetch; the contract instances were read again at ledger 65,911,644 and
still named these code hashes). The contracts are the ones the mainnet router `CBQDHNBFBZYE4MKPWBSJOPIYLW4SFSXAXUTSXJN76GNKYVYPCKWC6QUK`
(code `b369fb31…`) stores in its instance (`07-pools-direct.json`, `venue.aqua_router.instance`). Refetch by hash:
`stellar contract fetch --wasm-hash <hash> ...` with the same RPC and passphrase.

| File | Mainnet contract | Router storage key | Role | Touched by a swap? |
| --- | --- | --- | --- | --- |
| `aqua_lp_token_72eb5d52.wasm` | `CAVKLYY4RWFQBRA2YI5GTGGXKUKJQI3JLAHDGXMS7L5RDH6X6A47NMOZ` (share token of the XLM/USDC pool `CA6PUJLB…CJBE`) | `TokenHash` | LP share token, deployed by the pool at creation, minted on deposit | no |
| `aqua_plane_bca81fb6.wasm` | `CCABO2IQYDWRGGQ4DYQ73CV3ZFDBRZTEQNDDJMFT7JZO54CLS4RYJROY` | `PoolPlane` | pool plane; the pool calls `update` on deposit | no (not on the mainnet swap footprint, not called locally) |
| `aqua_config_storage_497976cf.wasm` | `CAUJNVN5DWOBCKLV5KPR3KRQBKRI7L2X7VOUAWF5FDISVSQNXCEYITPJ` | `ConfigStorage` | global config storage | no |
| `aqua_liquidity_calculator_357cead0.wasm` | `CCUKQWLMXZRSIRM7EV5LSQ32KTAKKZDQT4K724Z2OBCZVPC3RRXEO6G4` | `LiquidityCalculator` | liquidity calculator (rewards voting) | no |
| `aqua_boost_feed_3f605ed5.wasm` | `CBKCROE56TU2FTT3C5CVN676PYVLTOQUQDHHH57GLWDY5VOKSCZPGOFN` | `RewardBoostFeed` | reward boost feed; the pool calls `total_supply` on deposit | no |

Not fetched: the reward boost token `CARCKZ66…BRU3W` is the Stellar Asset Contract of ICE (no WASM; a local ICE SAC
stands in), the reward token is the AQUA SAC, and the rewards gauge code `c3bf2eb3…` (`GaugeFutureWASM`) is not needed
to create, fund or swap a pool (`set_rewards_gauge_hash` is not called).
