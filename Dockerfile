# syntax=docker/dockerfile:1

FROM rust:1.98-slim-bookworm AS builder
WORKDIR /src

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential \
    pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release --locked

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 aurora \
    && useradd --uid 10001 --gid 10001 --shell /usr/sbin/nologin --create-home aurora \
    && mkdir -p /var/lib/aurora /etc/aurora \
    && chown -R aurora:aurora /var/lib/aurora /etc/aurora \
    && chmod 700 /var/lib/aurora

COPY --from=builder /src/target/release/aurora-webhook /usr/local/bin/aurora-webhook

USER aurora:aurora
WORKDIR /var/lib/aurora

ENV PORT=8787
EXPOSE 8787

ENTRYPOINT ["/usr/local/bin/aurora-webhook"]
CMD ["--config", "/etc/aurora/config.json", "serve", "--apply-approved"]
