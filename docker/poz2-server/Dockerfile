# Headless dedicated server & matchmaker for Platoon of Zeroes 2 (POZ2).
#
# Local build from source:
#   docker build -f docker/poz2-server/Dockerfile -t poz2-server .
#
# Fast CI build from precompiled static musl binary:
#   docker build -f docker/poz2-server/Dockerfile --target prebuilt -t poz2-server .

FROM alpine:3.21 AS base

LABEL org.opencontainers.image.title="poz2-server"
LABEL org.opencontainers.image.description="Headless dedicated lockstep server and matchmaker for Platoon of Zeroes 2 (POZ2)"
LABEL org.opencontainers.image.url="https://poz2.org"
LABEL org.opencontainers.image.source="https://github.com/platoon-of-zeroes/poz2"
LABEL org.opencontainers.image.documentation="https://github.com/platoon-of-zeroes/poz2/blob/main/docs/hosting-a-server.md"
LABEL org.opencontainers.image.licenses="GPL-3.0-or-later"

RUN adduser -D -H -u 10001 poz2 \
    && mkdir -p /var/lib/poz2 \
    && chown poz2:poz2 /var/lib/poz2

VOLUME ["/var/lib/poz2"]

# 7477: main custom lobby / session port
# 7478: matchmaker, room directory, automatch, friends & ladder (bind + 1)
# 7800-7819: dedicated automatch session ports
EXPOSE 7477/tcp 7478/tcp 7800-7819/tcp

USER poz2
WORKDIR /var/lib/poz2

ENTRYPOINT ["/usr/local/bin/poz2-server"]
CMD ["--bind", "0.0.0.0:7477", "--data-dir", "/var/lib/poz2", "--mode", "4v4", "--session-ports", "7800-7819", "--save-replays"]

# Fast target used by GitHub Actions after building the cached static musl binary.
FROM base AS prebuilt
COPY --chmod=755 target/x86_64-unknown-linux-musl/release/poz2-server /usr/local/bin/poz2-server

# Default standalone target for anyone building directly from a git checkout.
FROM rust:1-slim AS builder
RUN apt-get update \
    && apt-get install -y --no-install-recommends git \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-unknown-linux-musl
WORKDIR /src
COPY . .
ARG POZ2_GIT_SHA=""
ENV POZ2_GIT_SHA=${POZ2_GIT_SHA}
RUN cargo build --release --locked --target x86_64-unknown-linux-musl -p poz2-net --bin poz2-server

FROM base AS runtime
COPY --from=builder --chmod=755 /src/target/x86_64-unknown-linux-musl/release/poz2-server /usr/local/bin/poz2-server
