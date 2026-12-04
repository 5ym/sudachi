# syntax=docker/dockerfile:1

ARG RUST_VERSION=1.100.1
ARG DICT_TYPE=core
ARG DICT_VERSION

FROM rust:${RUST_VERSION}-slim AS build
ARG DICT_TYPE
ARG DICT_VERSION
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl unzip \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release

# Keep the executable and dictionary as separate files in the runtime image.
RUN set -eux; \
    version="${DICT_VERSION:-$(cat sudachidict.version)}"; \
    case "$version" in [0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]) ;; *) echo "Invalid DICT_VERSION: $version" >&2; exit 1 ;; esac; \
    curl -fsSL "https://github.com/WorksApplications/SudachiDict/releases/download/v${version}/sudachi-dictionary-${version}-${DICT_TYPE}.zip" -o /tmp/dict.zip; \
    entry="$(unzip -Z1 /tmp/dict.zip | awk -v name="system_${DICT_TYPE}.dic" '$0 == name || substr($0, length($0) - length(name)) == "/" name { print; exit }')"; \
    test -n "$entry"; \
    unzip -p /tmp/dict.zip "$entry" > /tmp/system.dic; \
    test -s /tmp/system.dic; \
    mkdir -p /out/usr/share/sudachi; \
    cp /tmp/system.dic /out/usr/share/sudachi/system.dic

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends libssl3 libgcc-s1 \
    && rm -rf /var/lib/apt/lists/*
ARG DICT_VERSION
ARG DICT_TYPE=core
LABEL org.opencontainers.image.title="sudachi" \
      org.opencontainers.image.description="Sudachi Japanese tokenizer with a separate SudachiDict file" \
      org.opencontainers.image.source="https://github.com/5ym/sudachi"
COPY --from=build /src/target/release/sudachi /usr/local/bin/sudachi
COPY --from=build /out/usr/share/sudachi/system.dic /usr/share/sudachi/system.dic
ENV SUDACHI_DICT_PATH=/usr/share/sudachi/system.dic
ENTRYPOINT ["/usr/local/bin/sudachi"]
