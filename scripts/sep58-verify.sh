#!/bin/sh
set -eu
# SEP-58 check of the release WASMs listed in deploy/releases/SHA256SUMS, one "<sha256>  <release tag>/<asset>"
# per line. For each: downloads the asset and checks its SHA-256; checks that the source archive it records is the
# one the Stellar CLI makes from the tag; then rebuilds it from the build image and the source archive that its
# metadata records and compares the bytes.
# Run from the repository root with the Stellar CLI, its stellar-contract-verify plugin, git and docker on PATH.
# scripts/sep58-verifier/run.sh provides them on a host that has only docker.
list=${1:-deploy/releases/SHA256SUMS}
repo=https://github.com/Etesia-Research/stellar_vault
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
status=0
while read -r hash asset; do
  tag=${asset%%/*}
  mkdir -p "$dir/$tag"
  curl -fsSL -o "$dir/$asset" "$repo/releases/download/$asset"
  (cd "$dir" && echo "$hash  $asset" | sha256sum -c -)
  if [ ! -d "$dir/$tag/checkout" ]; then
    git -c advice.detachedHead=false clone -q --depth 1 --branch "$tag" "$repo" "$dir/$tag/checkout"
  fi
  tagged=$(cd "$dir/$tag/checkout" && stellar contract build archive --dry-run 2>&1 |
    sed -n 's/.*source_sha256 \([0-9a-f]\{64\}\).*/\1/p')
  recorded=$(stellar contract info meta --wasm "$dir/$asset" 2>/dev/null |
    sed -n 's/.*source_sha256: \([0-9a-f]\{64\}\).*/\1/p')
  if [ -n "$tagged" ] && [ "$tagged" = "$recorded" ]; then
    echo "$asset: records the source archive of tag $tag: OK"
  else
    echo "$asset: recorded source_sha256 '$recorded' is not the archive of tag $tag ($tagged)"
    status=1
  fi
  # --trust accepts the recorded image and source archive without a prompt; the plugin still checks the
  # archive against the recorded source_sha256.
  stellar contract verify --wasm "$dir/$asset" --trust || status=1
done < "$list"
exit $status
