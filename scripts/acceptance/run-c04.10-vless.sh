#!/usr/bin/env bash
set -Eeuo pipefail

podman exec -i --env SSL_CERT_FILE=/run/chetor-secrets/tls.crt \
  chetor-c04.6-alpha20 bash -s <<'IN_CONTAINER'
set -u

source /run/chetor-secrets/credentials.env
base=/workspace/config/vless-client.json
prefix="/tmp/c04.10-vless-valid-$$"
config="$prefix.json"
client_log="$prefix.xray.log"
curl_log="$prefix.curl.log"
pid=''

cleanup() {
  if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
    comm="$(cat "/proc/$pid/comm" 2>/dev/null || true)"
    cmdline="$(tr '\000' ' ' <"/proc/$pid/cmdline" 2>/dev/null || true)"
    if [[ "$comm" == xray && "$cmdline" == *"$config"* ]]; then
      kill -TERM "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  fi
  rm -f "$config" "$client_log" "$curl_log"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

grep -Eq '"serverName"[[:space:]]*:[[:space:]]*"localhost"' "$base" \
  || { echo 'TLS check failed: client serverName is not localhost'; exit 1; }
grep -Eq '"allowInsecure"[[:space:]]*:[[:space:]]*false' "$base" \
  || { echo 'TLS check failed: certificate verification is not explicitly enabled'; exit 1; }
openssl x509 -in /run/chetor-secrets/tls.crt -noout -checkhost localhost \
  || { echo 'TLS check failed: acceptance certificate does not cover localhost'; exit 1; }

count="$(grep -o '"port"[[:space:]]*:[[:space:]]*11080' "$base" | wc -l)"
[[ "$count" -eq 1 ]] || { echo "config check failed: expected one temporary SOCKS listener, found $count"; exit 1; }

port=''
for _ in $(seq 1 200); do
  candidate=$((30000 + RANDOM % 20000))
  printf -v port_hex '%04X' "$candidate"
  if awk -v suffix=":$port_hex" 'substr($2, length($2) - length(suffix) + 1) == suffix { found=1 } END { exit found }' \
      /proc/net/tcp /proc/net/tcp6; then
    port="$candidate"
    break
  fi
done
[[ -n "$port" ]] || { echo 'listener setup failed: no unoccupied temporary port found'; exit 1; }

sed -E "s/(\"port\"[[:space:]]*:[[:space:]]*)11080/\\1$port/" "$base" >"$config"
chmod 600 "$config"
echo "temporary_port=$port; confirmed unoccupied before launch"

if ! /usr/local/bin/xray run -test -config "$config"; then
  echo 'client config validation failed'
  exit 1
fi

/usr/local/bin/xray run -config "$config" >"$client_log" 2>&1 &
pid=$!

inode=''
for _ in $(seq 1 60); do
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "listener setup failed: client exited; pid=$pid"
    sed -E "s/${VLESS_UUID}/[redacted UUID]/g" "$client_log"
    exit 1
  fi

  inode="$(awk -v local="0100007F:$port_hex" \
    '$2 == local && $4 == "0A" { print $10; exit }' /proc/net/tcp)"
  if [[ -n "$inode" ]]; then
    comm="$(cat "/proc/$pid/comm" 2>/dev/null || true)"
    cmdline="$(tr '\000' ' ' <"/proc/$pid/cmdline" 2>/dev/null || true)"
    owns_socket=0
    for fd in /proc/"$pid"/fd/*; do
      [[ "$(readlink "$fd" 2>/dev/null || true)" == "socket:[$inode]" ]] \
        && owns_socket=1 && break
    done
    if [[ "$comm" == xray && "$cmdline" == *"$config"* && "$owns_socket" -eq 1 ]]; then
      break
    fi
    inode=''
  fi
  sleep 1
done

[[ -n "$inode" ]] || {
  echo "listener setup failed: PID $pid did not own a listening socket on port $port"
  sed -E "s/${VLESS_UUID}/[redacted UUID]/g" "$client_log"
  exit 1
}
echo "listener_owner=verified pid=$pid port=$port socket_inode=$inode"

set +e
curl -q --noproxy "" --silent --show-error \
  --proxy "socks5h://127.0.0.1:$port" \
  --connect-timeout 120 --max-time 180 \
  --output /dev/null \
  --write-out $'\nHTTP_CODE=%{http_code} ELAPSED=%{time_total}s\n' \
  https://example.com/ >"$curl_log" 2>&1
curl_exit=$?
set -e

cat "$curl_log"
http_code="$(sed -n 's/^HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' "$curl_log" | tail -n1)"
echo "curl_exit=$curl_exit http_code=${http_code:-none} TLS_verification=enabled"

if (( curl_exit != 0 )); then
  echo 'Sanitized Xray client diagnostics:'
  sed -E "s/${VLESS_UUID}/[redacted UUID]/g" "$client_log" | tail -n 25
  exit "$curl_exit"
fi
[[ "$http_code" =~ ^[23][0-9][0-9]$ ]] || {
  echo "forwarding failed: expected HTTP 2xx/3xx, received ${http_code:-no status}"
  exit 22
}
echo 'VLESS TLS forwarding: PASS'
IN_CONTAINER
