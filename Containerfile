FROM docker.io/library/rust:1-trixie AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY resources ./resources
COPY web ./web
RUN cargo build --release --locked
RUN set -eu; mkdir -p /build/third-party-licenses; \
    for source in /usr/local/cargo/registry/src/*/*; do \
        [ -d "$source" ] || continue; \
        package=${source##*/}; \
        destination="/build/third-party-licenses/$package"; \
        mkdir -p "$destination"; \
        find "$source" -maxdepth 1 -type f \( -iname 'license*' -o -iname 'copying*' -o -iname 'notice*' \) -exec cp '{}' "$destination/" \;; \
        rmdir "$destination" 2>/dev/null || true; \
    done

# Pinned upstream release artifacts; checksums are from the upstream release pages.
FROM docker.io/library/debian:trixie-slim AS dependencies
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl unzip \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /downloads
RUN curl --fail --location --retry 2 -o tor-expert.tar.gz https://archive.torproject.org/tor-package-archive/torbrowser/16.0/tor-expert-bundle-linux-x86_64-16.0.tar.gz \
    && echo 'cc950ebe9acb80188325c3a2cd8817def7dd7237d6fdcd861bb87b234a0cb2fd  tor-expert.tar.gz' | sha256sum -c - \
    && tar -xzf tor-expert.tar.gz
RUN curl --fail --location --retry 2 -o xray.zip https://github.com/XTLS/Xray-core/releases/download/v26.11.9/Xray-linux-64.zip \
    && echo 'b651f7e1d9966ee2c1b1ee1bf8b52c72771824d3065dce96bbc8bcc19ed95f82  xray.zip' | sha256sum -c - \
    && mkdir /downloads/xray-release \
    && unzip -q xray.zip -d /downloads/xray-release

FROM docker.io/library/debian:trixie-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends tor=0.4.9.15-0+deb13u1 ca-certificates curl musl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /build/target/release/chetor /usr/local/bin/chetor
COPY --from=dependencies /downloads/tor/pluggable_transports/lyrebird /usr/bin/lyrebird
COPY --from=dependencies /downloads/xray-release/xray /usr/local/bin/xray
COPY --from=dependencies /downloads/docs /usr/share/doc/tor-expert-bundle
COPY --from=dependencies /downloads/xray-release/LICENSE /usr/share/doc/xray/LICENSE
COPY --from=build /build/resources/default-workers/LICENSE /usr/share/doc/chetor/default-workers/LICENSE
COPY --from=build /build/third-party-licenses /usr/share/doc/chetor/rust-dependencies
RUN chmod 755 /usr/bin/lyrebird /usr/local/bin/xray /usr/local/bin/chetor \
    && mkdir -p /workspace/config /workspace/data \
    && chown -R 1000:1000 /workspace \
    && chmod 700 /workspace/config /workspace/data
WORKDIR /workspace
USER 1000:1000
ENV CHETOR_HOME=/workspace CHETOR_LISTEN=0.0.0.0:28780
EXPOSE 28780 21443 21446
ENTRYPOINT ["/usr/local/bin/chetor"]
CMD ["serve-combined"]
