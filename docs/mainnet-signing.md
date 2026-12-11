# Cold wallet signing

This procedure applies to each mainnet transaction that the cold wallet signs: the deployment, `upgrade`, `migrate`, `configure`, `lock`, `announce` and `apply_change` on the vault, `upgrade`, `migrate` and `lock` on the pricing provider, `bind` and `upgrade` on the adapter, and each other contract call that this account authorizes.

Rules.

- The cold wallet is the source account of each of its transactions.
- Two machines are used. The build machine makes the unsigned transaction. The check machine holds a clean clone of this repository at the reviewed commit.
- The check machine receives one item from the build machine: the unsigned transaction.
- The signer approves on the device only a value that the check machine printed.
- If a value differs, reject on the device and stop.
- If the device shows neither the transaction hash nor the fields of the call, reject on the device and stop.

Steps.

1. Reference values, on the check machine. Take the contract address and each argument from the reviewed manifest in `deploy/mainnet/`. For `upgrade`, take the WASM hash from `deploy/releases/SHA256SUMS`. Verify the attestation of the release asset with `gh attestation verify`. Check that the code entry with this hash is on the network (`stellar ledger entry fetch contract-code`).
2. Rehearsal. Send the same call on testnet with the same tools and the same device. Record what the device shows.
3. Build, on the build machine. Make the unsigned transaction and export its XDR.
4. Check, on the check machine. Decode the XDR with `stellar tx decode`. Compare it with the reference values: the network, the source account, the contract address, the function, each argument, and one authorization entry for this call only; the deployment also carries the seed payer's entry when the seed payer is another account. Calculate the transaction hash with `stellar tx hash` and the mainnet passphrase.
5. Sign. Compare what the device shows with the output of step 4: the full transaction hash, or each field of the call. Then approve on the device.
6. Read back, on the check machine, after the transaction is in a ledger:
   - the deployment, `configure` and `migrate`: `config()` is equal to the manifest;
   - `upgrade`: the executable of the instance is equal to the listed hash;
   - `lock`: `locked()` is true;
   - the pricing provider: `authority()` and `locked()` are equal to the manifest.
7. Record the reference values, the decoded transaction, the transaction hash, the ledger and what the device showed. Archive them with the receipts.

Before lock. `lock` has no reverse. Read `config()` of the vault and compare each field with the manifest before step 3 ([revision specification](revision-specification.md), section 7.3).

Limit. The read back of step 6 finds a wrong upgrade only after the code is replaced. Step 5 is the only control before the signature.
