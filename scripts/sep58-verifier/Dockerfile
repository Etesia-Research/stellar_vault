# Environment for scripts/sep58-verify.sh: the official Stellar CLI image that builds the releases, plus git, curl,
# a docker client and the SEP-58 plugin at a pinned commit. Started by run.sh beside this file.
FROM docker.io/stellar/stellar-cli@sha256:8ee6ea289e2e783776eefb10ebea97ce0401eb9eb7c601cceac385dddbf34962
USER root
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential cmake curl docker-cli git \
    && rm -rf /var/lib/apt/lists/*
# Optimisation is off because the plugin only starts docker and its optimised build needs more than 8 GB of memory;
# this build needs about 7 GB.
RUN CARGO_PROFILE_RELEASE_OPT_LEVEL=0 CARGO_HOME=/tmp/cargo cargo install --locked --root /usr/local \
        --git https://github.com/stellar-experimental/stellar-contract-verify-plugin \
        --rev 798ca7cf3c7af1cee2c523a9999557517d864db8 \
    && rm -rf /tmp/cargo
USER stellar
ENTRYPOINT []
