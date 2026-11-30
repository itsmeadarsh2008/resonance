# Resonance — `resonance` server (Solo profile: SQLite, no external deps)
FROM rust:1.96-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p resonance

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /build/target/release/resonance /usr/local/bin/resonance
VOLUME /data
ENV RESONANCE_DB=/data/resonance.sqlite
EXPOSE 4040
ENTRYPOINT ["resonance", "all-in-one", "--listen", "0.0.0.0:4040", "--db", "/data/resonance.sqlite"]
