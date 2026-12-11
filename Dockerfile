# syntax=docker/dockerfile:1

ARG RUST_VERSION=1.100.1

FROM rust:${RUST_VERSION}-slim-trixie AS build
ARG DICT_TYPE=core
ARG DICT_VERSION
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl unzip \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --locked

# Ship the dictionary and resources as separate files so the CLI never downloads or writes at runtime.
RUN set -eux; \
    version="${DICT_VERSION:-$(cat sudachidict.version)}"; \
    case "$version" in [0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]) ;; *) echo "Invalid DICT_VERSION: $version" >&2; exit 1 ;; esac; \
    curl -fsSL "https://github.com/WorksApplications/SudachiDict/releases/download/v${version}/sudachi-dictionary-${version}-${DICT_TYPE}.zip" -o /tmp/dict.zip; \
    mkdir -p /out; \
    unzip -p /tmp/dict.zip "*system_${DICT_TYPE}.dic" > /out/system.dic; \
    test -s /out/system.dic; \
    cp resources/*.def /out/

FROM gcr.io/distroless/cc-debian13:nonroot
LABEL org.opencontainers.image.title="sudachi" \
      org.opencontainers.image.description="Sudachi Japanese tokenizer with a separate SudachiDict file" \
      org.opencontainers.image.source="https://github.com/5ym/sudachi"
COPY --from=build /src/target/release/sudachi /usr/local/bin/sudachi
COPY --from=build /out/ /usr/share/sudachi/
ENV SUDACHI_DICT_PATH=/usr/share/sudachi/system.dic
# 土台の :nonroot (65532) と同じ。Trivy は USER の行を見る
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/sudachi", "-p", "/usr/share/sudachi"]
