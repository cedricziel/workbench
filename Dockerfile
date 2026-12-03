# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM node:22-bookworm AS ui
WORKDIR /src

RUN corepack enable && corepack prepare pnpm@12.25.1 --activate

COPY ui/package.json ui/pnpm-lock.yaml ui/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile

COPY ui ./
RUN mkdir -p /crates/workbench-server/static && pnpm build

FROM --platform=$TARGETPLATFORM rust:slim-bookworm AS build
WORKDIR /src

RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential git \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY --from=ui /crates/workbench-server/static ./crates/workbench-server/static
# The binary compiles its identity in from these; `unknown` keeps a plain
# `docker build .` working.
ARG GIT_SHA=unknown
ARG BUILD_TIME=unknown
RUN GIT_SHA="$GIT_SHA" BUILD_TIME="$BUILD_TIME" \
    cargo build --release -p workbench-server --bin workbench

# The runtime keeps the Rust toolchain: code-workspace checks run `cargo`
# inside the factory and must not depend on the host having one.
FROM rust:slim-bookworm AS runtime

# Read only by the labels below; the binary carries its own identity.
ARG GIT_SHA=unknown
ARG VERSION=unknown
LABEL org.opencontainers.image.revision="$GIT_SHA" \
      org.opencontainers.image.version="$VERSION"

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git \
    && rm -rf /var/lib/apt/lists/* \
    && rustup component add rustfmt clippy \
    && useradd --system --uid 10001 --create-home workbench \
    && mkdir -p /data \
    && chown -R workbench:workbench /data /usr/local/cargo /usr/local/rustup

COPY --from=build /src/target/release/workbench /usr/local/bin/workbench

USER workbench
ENV WORKBENCH_ADDR=0.0.0.0:8787 \
    WORKBENCH_DATA_DIR=/data \
    CARGO_HOME=/usr/local/cargo \
    RUSTUP_HOME=/usr/local/rustup \
    RUST_LOG=info

VOLUME ["/data"]
EXPOSE 8787

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8787/api/health || exit 1

ENTRYPOINT ["/usr/local/bin/workbench"]
CMD ["serve"]
