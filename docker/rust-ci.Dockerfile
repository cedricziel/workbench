# Test-job image: stable Rust with the linters baked in, so CI never has to
# reach static.rust-lang.org. Push it as
# code.58lab.org/workbench/rust-ci:stable after changing the toolchain.
FROM rust:slim-bookworm

RUN rustup component add rustfmt clippy \
    && apt-get update \
    && apt-get install -y --no-install-recommends git ca-certificates \
    && rm -rf /var/lib/apt/lists/*
