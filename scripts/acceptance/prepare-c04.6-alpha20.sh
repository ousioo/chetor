#!/usr/bin/env bash
set -euo pipefail
umask 077

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ACCEPT_ROOT="$REPO_ROOT/dev/c04.6-alpha20-acceptance"
IMAGE_CONTEXT="$ACCEPT_ROOT/image-context"
EXPECTED_VERSION="0.1.0-alpha.20"

if [[ -e "$ACCEPT_ROOT" ]]; then
    printf 'Refusing to overwrite existing acceptance directory: %s\n' "$ACCEPT_ROOT" >&2
    exit 1
fi

for artifact in target/release/chetor vendor/lyrebird vendor/xray; do
    if [[ ! -f "$REPO_ROOT/$artifact" ]]; then
        printf 'Required local artifact missing: %s\n' "$artifact" >&2
        exit 1
    fi
done

PACKAGE_VERSION="$(cd "$REPO_ROOT" && cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')"
if [[ "$PACKAGE_VERSION" != "$EXPECTED_VERSION" ]]; then
    printf 'Expected package %s, found %s\n' "$EXPECTED_VERSION" "$PACKAGE_VERSION" >&2
    exit 1
fi

install -d -m 700 \
    "$ACCEPT_ROOT/config" \
    "$ACCEPT_ROOT/data/default-workers" \
    "$ACCEPT_ROOT/data/custom-workers" \
    "$ACCEPT_ROOT/data/combined-workers" \
    "$ACCEPT_ROOT/data/instances" \
    "$ACCEPT_ROOT/secrets" \
    "$ACCEPT_ROOT/results" \
    "$IMAGE_CONTEXT"
touch "$ACCEPT_ROOT/.c04.6-alpha20-owned"
printf 'package_version=%s\n' "$PACKAGE_VERSION" >"$ACCEPT_ROOT/results/build-info.txt"

install -m 755 "$REPO_ROOT/target/release/chetor" "$IMAGE_CONTEXT/chetor"
install -m 755 "$REPO_ROOT/vendor/lyrebird" "$IMAGE_CONTEXT/lyrebird"
install -m 755 "$REPO_ROOT/vendor/xray" "$IMAGE_CONTEXT/xray"
sha256sum "$IMAGE_CONTEXT/chetor" "$IMAGE_CONTEXT/lyrebird" "$IMAGE_CONTEXT/xray" \
    >"$ACCEPT_ROOT/results/binary-sha256.txt"

cat >"$IMAGE_CONTEXT/Containerfile" <<'EOF'
FROM localhost/chetor-c04.3a:alpha.18
COPY chetor /usr/local/bin/chetor
COPY lyrebird /usr/bin/lyrebird
COPY xray /usr/local/bin/xray
USER 1000:1000
WORKDIR /workspace
ENV CHETOR_HOME=/workspace
ENTRYPOINT ["/usr/local/bin/chetor"]
CMD ["serve-combined"]
EOF

uuid_hex="$(openssl rand -hex 16)"
VLESS_UUID="${uuid_hex:0:8}-${uuid_hex:8:4}-${uuid_hex:12:4}-${uuid_hex:16:4}-${uuid_hex:20:12}"
PROXY_USER="acceptance"
PROXY_PASSWORD="$(openssl rand -hex 24)"

openssl req -x509 -newkey rsa:2048 -nodes -days 2 \
    -keyout "$ACCEPT_ROOT/secrets/tls.key" \
    -out "$ACCEPT_ROOT/secrets/tls.crt" \
    -subj '/CN=localhost' \
    -addext 'subjectAltName=DNS:localhost,IP:127.0.0.1' \
    >/dev/null 2>&1
chmod 600 "$ACCEPT_ROOT/secrets/tls.key"
chmod 644 "$ACCEPT_ROOT/secrets/tls.crt"
printf 'export VLESS_UUID=%q\nexport PROXY_USER=%q\nexport PROXY_PASSWORD=%q\n' \
    "$VLESS_UUID" "$PROXY_USER" "$PROXY_PASSWORD" \
    >"$ACCEPT_ROOT/secrets/credentials.env"
chmod 600 "$ACCEPT_ROOT/secrets/credentials.env"

cat >"$ACCEPT_ROOT/config/chetor.toml" <<'EOF'
default_worker_direct_enabled = true
default_worker_obfs4_enabled = true
default_worker_snowflake_enabled = true
default_worker_snowflake_amp_enabled = true
default_worker_meek_enabled = true
failure_threshold = 3
dns_query_timeout_seconds = 30
dns_resolution_timeout_seconds = 60
tor_socks_connect_timeout_seconds = 30
tor_socks_handshake_timeout_seconds = 30
worker_connectivity_probe_timeout_seconds = 90
custom_serving_workers = 4
custom_tester_workers = 2
network_probe_destinations = "1.1.1.1:443,8.8.8.8:443,9.9.9.9:443"
EOF
: >"$ACCEPT_ROOT/config/bridges.txt"

cat >"$ACCEPT_ROOT/config/xray.json" <<EOF
{
  "log": {"loglevel": "warning"},
  "inbounds": [
    {
      "tag": "vless-tls",
      "listen": "127.0.0.1",
      "port": 21443,
      "protocol": "vless",
      "settings": {
        "clients": [{"id": "$VLESS_UUID"}],
        "decryption": "none",
        "fallbacks": [{"alpn": "http/1.1", "dest": "127.0.0.1:18080"}]
      },
      "streamSettings": {
        "network": "tcp",
        "security": "tls",
        "tlsSettings": {
          "alpn": ["http/1.1"],
          "certificates": [{
            "certificateFile": "/run/chetor-secrets/tls.crt",
            "keyFile": "/run/chetor-secrets/tls.key"
          }]
        }
      }
    },
    {
      "tag": "https-connect-fallback",
      "listen": "127.0.0.1",
      "port": 18080,
      "protocol": "http",
      "settings": {"accounts": [{"user": "$PROXY_USER", "pass": "$PROXY_PASSWORD"}]}
    },
    {
      "tag": "mixed-proxy",
      "listen": "127.0.0.1",
      "port": 21080,
      "protocol": "mixed",
      "settings": {
        "auth": "password",
        "accounts": [{"user": "$PROXY_USER", "pass": "$PROXY_PASSWORD"}],
        "udp": false
      }
    }
  ],
  "outbounds": [{"tag": "blocked", "protocol": "blackhole"}],
  "routing": {"rules": []},
  "observatory": {
    "subjectSelector": ["tor-"],
    "probeUrl": "https://acceptance.invalid/healthz",
    "probeInterval": "30s"
  }
}
EOF

cat >"$ACCEPT_ROOT/config/vless-client.json" <<EOF
{
  "log": {"loglevel": "warning"},
  "inbounds": [{
    "tag": "acceptance-socks-client",
    "listen": "127.0.0.1",
    "port": 11080,
    "protocol": "socks",
    "settings": {"auth": "noauth", "udp": false}
  }],
  "outbounds": [{
    "tag": "vless-gateway",
    "protocol": "vless",
    "settings": {
      "vnext": [{
        "address": "127.0.0.1",
        "port": 21443,
        "users": [{"id": "$VLESS_UUID", "encryption": "none"}]
      }]
    },
    "streamSettings": {
      "network": "tcp",
      "security": "tls",
      "tlsSettings": {"serverName": "localhost", "allowInsecure": false}
    }
  }]
}
EOF

chmod 600 "$ACCEPT_ROOT/config/chetor.toml" "$ACCEPT_ROOT/config/bridges.txt" \
    "$ACCEPT_ROOT/config/xray.json" "$ACCEPT_ROOT/config/vless-client.json"
install -m 644 "$REPO_ROOT/scripts/acceptance/C04.6-alpha20.md" "$ACCEPT_ROOT/ACCEPTANCE.md"

printf 'Prepared Alpha.20 acceptance files at %s\n' "$ACCEPT_ROOT"
printf 'No image built. No container or service started. Credentials omitted.\n'
