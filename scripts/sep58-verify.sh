#!/bin/sh
set -eu
# SEP-58 check of the release WASMs listed in deploy/releases/SHA256SUMS, one "<sha256>  <release tag>/<asset>"
# per line. Downloads each asset, checks its SHA-256, then rebuilds it from the build image and the source
# archive that its metadata records and compares the bytes.
# Run from the repository root with the Stellar CLI, its stellar-contract-verify plugin and docker on PATH.
list=${1:-deploy/releases/SHA256SUMS}
releases=https://github.com/Etesia-Research/stellar_vault/releases/download
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
status=0
while read -r hash asset; do
  mkdir -p "$dir/$(dirname "$asset")"
  curl -fsSL -o "$dir/$asset" "$releases/$asset"
  (cd "$dir" && echo "$hash  $asset" | sha256sum -c -)
  # --trust accepts the recorded image and source archive without a prompt; the plugin still checks the
  # archive against the recorded source_sha256.
  stellar contract verify --wasm "$dir/$asset" --trust || status=1
done < "$list"
exit $status
