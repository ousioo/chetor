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
FROM docker.io/library/rust:1-trixie AS dependencies
ARG TOR_EXPERT_VERSION=16.0
ARG TOR_VERSION=0.4.9.15
ARG LYREBIRD_VERSION=0.9.0
ARG TOR_EXPERT_URL=https://archive.torproject.org/tor-package-archive/torbrowser/16.0/tor-expert-bundle-linux-x86_64-16.0.tar.gz
ARG TOR_EXPERT_SHA256=cc950ebe9acb80188325c3a2cd8817def7dd7237d6fdcd861bb87b234a0cb2fd
ARG XRAY_VERSION=26.11.9
ARG XRAY_URL=https://github.com/XTLS/Xray-core/releases/download/v26.11.9/Xray-linux-64.zip
ARG XRAY_SHA256=b651f7e1d9966ee2c1b1ee1bf8b52c72771824d3065dce96bbc8bcc19ed95f82
WORKDIR /downloads
RUN command -v curl && command -v tar && command -v sha256sum && command -v unzip
RUN curl --fail --location --retry 2 -o tor-expert.tar.gz "$TOR_EXPERT_URL" \
    && echo "$TOR_EXPERT_SHA256  tor-expert.tar.gz" | sha256sum -c - \
    && tar -xzf tor-expert.tar.gz \
    && test -x /downloads/tor/tor \
    && LD_LIBRARY_PATH=/downloads/tor /downloads/tor/tor --version | grep -E "Tor( version)? $TOR_VERSION" \
    && test -x /downloads/tor/pluggable_transports/lyrebird \
    && /downloads/tor/pluggable_transports/lyrebird --version 2>&1 | grep -F "$LYREBIRD_VERSION"
RUN curl --fail --location --retry 2 -o xray.zip "$XRAY_URL" \
    && echo "$XRAY_SHA256  xray.zip" | sha256sum -c - \
    && mkdir /downloads/xray-release \
    && unzip -q xray.zip -d /downloads/xray-release

FROM docker.io/library/debian:trixie-slim AS runtime
ARG CHETOR_VERSION=0.1.0-alpha.25
ARG CHETOR_REVISION=unknown
ARG TOR_EXPERT_VERSION=16.0
ARG TOR_VERSION=0.4.9.15
ARG LYREBIRD_VERSION=0.9.0
ARG XRAY_VERSION=26.11.9
LABEL org.opencontainers.image.title="CHETOR" \
      org.opencontainers.image.version="$CHETOR_VERSION" \
      org.opencontainers.image.revision="$CHETOR_REVISION" \
      org.opencontainers.image.source="https://github.com/ousioo/chetor" \
      org.opencontainers.image.description="CHETOR gateway with Tor $TOR_VERSION, Lyrebird $LYREBIRD_VERSION from Tor Expert Bundle $TOR_EXPERT_VERSION and Xray $XRAY_VERSION"
COPY --from=build /build/target/release/chetor /usr/local/bin/chetor
COPY --from=dependencies /downloads/tor /opt/tor
COPY --from=dependencies /downloads/tor/tor /usr/bin/tor
COPY --from=dependencies /downloads/tor/pluggable_transports/lyrebird /usr/bin/lyrebird
COPY --from=dependencies /downloads/xray-release/xray /usr/local/bin/xray
COPY --from=dependencies /downloads/docs /usr/share/doc/tor-expert-bundle
COPY --from=dependencies /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=dependencies /downloads/xray-release/LICENSE /usr/share/doc/xray/LICENSE
COPY --from=build /build/resources/default-workers/LICENSE /usr/share/doc/chetor/default-workers/LICENSE
COPY --from=build /build/third-party-licenses /usr/share/doc/chetor/rust-dependencies
RUN chmod -R a+rX /opt/tor \
    && chmod 755 /usr/bin/tor /usr/bin/lyrebird /usr/local/bin/xray /usr/local/bin/chetor \
    && LD_LIBRARY_PATH=/opt/tor ldd /usr/bin/tor /usr/bin/lyrebird /usr/local/bin/xray /usr/local/bin/chetor 2>&1 | tee /tmp/runtime-libraries \
    && ! grep -F 'not found' /tmp/runtime-libraries \
    && mkdir -p /workspace/config /workspace/data \
    && chown -R 1000:1000 /workspace \
    && chmod 700 /workspace/config /workspace/data
WORKDIR /workspace
USER 1000:1000
ENV CHETOR_HOME=/workspace CHETOR_LISTEN=0.0.0.0:28780
ENV LD_LIBRARY_PATH=/opt/tor
EXPOSE 28780 21443 21446
ENTRYPOINT ["/usr/local/bin/chetor"]
CMD ["serve-combined"]
