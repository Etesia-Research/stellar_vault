#!/bin/sh
set -eu
# Run from the repository root with the pinned Rust and Stellar CLI on PATH.
for wasm in soroswap_aggregator_v3 soroswap_router soroswap_factory soroswap_pair; do
  if [ ! -f "fixtures/wasm/$wasm.wasm" ]; then
    echo "Missing fixtures/wasm/$wasm.wasm: run scripts/fetch-wasm.sh." >&2
    exit 1
  fi
done
(cd fixtures/wasm && sha256sum --quiet -c SHA256SUMS)
cargo fmt --check
python3 scripts/d3-vectors.py
python3 scripts/testnet-deploy-checks.py
RUSTUP_TOOLCHAIN=1.84.1 cargo build --manifest-path vendor/defindex/Cargo.toml -p defindex-vault --locked --release --target wasm32-unknown-unknown
stellar contract optimize --wasm vendor/defindex/target/wasm32-unknown-unknown/release/defindex_vault.wasm
# The schema 1 release this one upgrades from, built from its source; moves to that release's tag once it is tagged.
PREVIOUS=53b730e3ed8deb4ffd35e622009a32958f9bf6ad
rm -rf target/previous
mkdir -p target/previous
git archive "$PREVIOUS" Cargo.toml Cargo.lock rust-toolchain.toml .cargo contracts tools | tar -x -C target/previous
out="$(pwd)/target/upgrade/vault-1"
(cd target/previous && stellar contract build --locked --optimize --package etesia-vault --out-dir "$out")
# The same code at later schema versions, for the upgrade tests only. The release builds come last and are what target/ keeps.
for n in 3 4; do
  stellar contract build --locked --optimize --package etesia-vault --features "schema-$n" --out-dir "target/upgrade/vault-$n"
done
stellar contract build --locked --optimize --package etesia-pricing --features schema-2 --out-dir target/upgrade/pricing-2
stellar contract build --locked --optimize
# contract_max_size_bytes on testnet and mainnet.
size=$(wc -c < target/wasm32v1-none/release/etesia_vault.wasm)
echo "Optimized vault WASM: $size bytes"
test "$size" -lt 131072
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
mkdir -p coverage
cargo llvm-cov --workspace --locked --ignore-filename-regex '(/vendor/|/testutils.rs|/tests.rs|_tests.rs|/types.rs|/tools/)' --json --output-path coverage/coverage.json
cargo llvm-cov report --ignore-filename-regex '(/vendor/|/testutils.rs|/tests.rs|_tests.rs|/types.rs|/tools/)' --summary-only
python3 - <<'PY'
import json
from pathlib import Path
report = json.load(open('coverage/coverage.json'))
lines = report['data'][0]['totals']['lines']
print('Production line coverage:', lines)
assert lines['percent'] >= 90, lines
percent = f"{lines['percent']:.2f}%"
Path('docs/coverage.svg').write_text(f'''<svg xmlns="http://www.w3.org/2000/svg" width="162" height="20" role="img" aria-label="Production line coverage: {percent}">
  <title>Production line coverage: {percent}</title>
  <rect width="104" height="20" fill="#555"/>
  <rect x="104" width="58" height="20" fill="#4c1"/>
  <g fill="#fff" text-anchor="middle" font-family="Verdana, sans-serif" font-size="11">
    <text x="52" y="14">line coverage</text>
    <text x="133" y="14">{percent}</text>
  </g>
</svg>
''')
PY
