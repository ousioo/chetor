FROM docker.io/library/rust:1-trixie AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY resources ./resources
RUN cargo build --release --locked

FROM docker.io/library/debian:trixie-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends tor ca-certificates curl musl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /build/target/release/chetor /usr/local/bin/chetor
COPY vendor/lyrebird /usr/bin/lyrebird
COPY vendor/xray /usr/local/bin/xray
RUN chmod 755 /usr/bin/lyrebird /usr/local/bin/xray /usr/local/bin/chetor \
    && mkdir -p /workspace/config /workspace/data \
    && chmod 700 /workspace/config /workspace/data
WORKDIR /workspace
USER 1000:1000
ENV CHETOR_HOME=/workspace CHETOR_LISTEN=0.0.0.0:28780
EXPOSE 28780 21443 21446
ENTRYPOINT ["/usr/local/bin/chetor", "serve"]
