# Multi-stage build for VelaChat Headless Daemon (7x24h OneBot v11 host + P2P sync anchor)
FROM rust:1.91-slim-bookworm AS builder

WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release -p vela-headless

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
RUN useradd -m -u 10001 vela

COPY --from=builder /src/target/release/vela-headless /usr/local/bin/vela-headless
COPY crates/vela-headless/config.example.toml /etc/velachat/config.toml

USER vela
WORKDIR /data
VOLUME ["/data"]

ENTRYPOINT ["/usr/local/bin/vela-headless"]
CMD ["/etc/velachat/config.toml"]
