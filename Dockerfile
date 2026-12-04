# syntax=docker/dockerfile:1

ARG RUST_VERSION=1.100.1
ARG SUDACHI_VERSION=0.6.11
# small (最小) / core (標準) / full (固有名詞まで全部)
ARG DICT_TYPE=core
ARG DICT_VERSION

# ---------- build the self-contained Sudachi CLI ----------
FROM rust:${RUST_VERSION}-slim AS build
ARG TARGETARCH
ARG SUDACHI_VERSION
ARG DICT_TYPE
ARG DICT_VERSION

RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl musl-tools python3 unzip \
    && rm -rf /var/lib/apt/lists/* \
    && touch /tmp/.keep

WORKDIR /src
COPY build-binary.sh sudachi.json sudachidict.version ./

# Build exactly the same dictionary/resource-embedded executable distributed
# outside Docker. The target-specific musl build makes it runnable on scratch.
RUN case "${TARGETARCH}" in \
      amd64) RUST_TARGET=x86_64-unknown-linux-musl ;; \
      arm64) RUST_TARGET=aarch64-unknown-linux-musl ;; \
      *) echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac && \
    rustup target add "$RUST_TARGET" && \
    RUST_TARGET="$RUST_TARGET" \
    RUSTFLAGS="-C linker=musl-gcc" \
    SUDACHI_VERSION="$SUDACHI_VERSION" \
    DICT_TYPE="$DICT_TYPE" \
    DICT_VERSION="$DICT_VERSION" \
    OUTPUT=/usr/local/bin/sudachi \
    bash ./build-binary.sh

# ---------- minimal runtime ----------
FROM scratch
ARG SUDACHI_VERSION
ARG DICT_VERSION
ARG DICT_TYPE

LABEL org.opencontainers.image.title="sudachi" \
      org.opencontainers.image.description="Self-contained Japanese tokenizer: sudachi.rs ${SUDACHI_VERSION} + SudachiDict ${DICT_VERSION}-${DICT_TYPE}" \
      org.opencontainers.image.source="https://github.com/5ym/sudachi" \
      org.opencontainers.image.licenses="Apache-2.0"

COPY --from=build /usr/local/bin/sudachi /usr/local/bin/sudachi
# The embedded dictionary is materialized into a private temporary directory
# at runtime by sudachi.rs. scratch needs the directory to exist.
COPY --from=build /tmp/.keep /tmp/.keep

ENTRYPOINT ["/usr/local/bin/sudachi"]
