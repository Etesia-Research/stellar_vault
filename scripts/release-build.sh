#!/bin/sh
set -eu
# Builds the release WASMs of the vault, pricing and adapter packages from the committed tree, inside the pinned
# official Stellar CLI image, and records the SEP-58 build fields in each.
# Run from the root of a clean checkout with the Stellar CLI and docker on PATH:
#   scripts/release-build.sh <release tag> <output directory outside the checkout>
# Writes <package>.wasm, the source archive and SHA256SUMS to the output directory.
# CLI 30.0.1, Rust 1.99.1, linux/amd64:
image=docker.io/stellar/stellar-cli@sha256:8ee6ea289e2e783776eefb10ebea97ce0401eb9eb7c601cceac385dddbf34962
repo=Etesia-Research/stellar_vault
tag=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
archive=stellar_vault-$tag-source.tar.gz
stellar contract build archive -o "$out/$archive"
sha=$(sha256sum "$out/$archive" | cut -d' ' -f1)
mkdir -p "$out/build/home"
tar -xzf "$out/$archive" -C "$out/build"
for package in etesia-vault etesia-pricing etesia-defindex-adapter; do
  # The verifier replays the recorded fields in this order; the image's /stellar holds cargo's cache.
  docker run --rm --user "$(id -u):$(id -g)" -v "$out/build/home:/stellar" -v "$out/build/source:/source" "$image" \
    contract build --locked "--package=$package" \
    --meta "bldimg=$image" \
    --meta "source_uri=https://github.com/$repo/releases/download/$tag/$archive" \
    --meta "source_sha256=$sha" \
    --meta "source_repo=github:$repo" \
    --meta bldopt=--locked --meta "bldopt=--package=$package"
  cp "$out/build/source/target/wasm32v1-none/release/$(echo "$package" | tr - _).wasm" "$out/$package.wasm"
done
cd "$out"
sha256sum ./*.wasm | sed "s|  \./|  $tag/|" > SHA256SUMS
cat SHA256SUMS
