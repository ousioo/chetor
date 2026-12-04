#!/usr/bin/env bash
set -Eeuo pipefail

CONTAINER='chetor-c04.6-alpha20'
ACCEPT_ROOT='/mnt/storage/Projects/khomelab/chetor/dev/c04.6-alpha20-acceptance'
RUN_ID="$(date +%s)-${BASHPID}"
TMP_PREFIX="/tmp/chetor-c04.9-${RUN_ID}"
RESULT_FILE="$ACCEPT_ROOT/results/c04.9-${RUN_ID}.txt"
PASS_COUNT=0
FAIL_COUNT=0
INCONCLUSIVE_COUNT=0
SKIPPED_COUNT=0
SAFETY_OK=1
PROD_BEFORE=''
VALID_VLESS_PASSED=0
VALID_VLESS_PORT=0

umask 077
mkdir -p "$ACCEPT_ROOT/results"
touch "$RESULT_FILE"
chmod 600 "$RESULT_FILE"
exec > >(tee -a "$RESULT_FILE") 2>&1

report() {
  local result="$1" label="$2" detail="${3:-}"
  printf '%-13s %s' "$result" "$label"
  [[ -z "$detail" ]] || printf ' (%s)' "$detail"
  printf '\n'
  case "$result" in
    PASS) PASS_COUNT=$((PASS_COUNT + 1)) ;;
    FAIL) FAIL_COUNT=$((FAIL_COUNT + 1)) ;;
    INCONCLUSIVE) INCONCLUSIVE_COUNT=$((INCONCLUSIVE_COUNT + 1)) ;;
    SKIPPED) SKIPPED_COUNT=$((SKIPPED_COUNT + 1)) ;;
  esac
}

production_snapshot() {
  local unit state
  for unit in chetor.service khroxy.service; do
    state="$(systemctl --user is-active "$unit" 2>/dev/null || true)"
    printf '%s=%s\n' "$unit" "${state:-unknown}"
  done
}

container_cleanup() {
  podman exec "$CONTAINER" bash -s -- "$TMP_PREFIX" <<'INNER_CLEANUP' >/dev/null 2>&1 || return 1
set +e
prefix=$1
for pidfile in "$prefix"*.pid; do
  [ -f "$pidfile" ] || continue
  pid=$(cat "$pidfile" 2>/dev/null || true)
  case "$pid" in *[!0-9]*|'') rm -f "$pidfile"; continue ;; esac
  comm=$(cat "/proc/$pid/comm" 2>/dev/null || true)
  cmdline=$(tr '\000' ' ' <"/proc/$pid/cmdline" 2>/dev/null || true)
  case "$comm:$cmdline" in
    xray:*"$prefix"*.json*)
      kill -TERM "$pid" 2>/dev/null || true
      n=0
      while kill -0 "$pid" 2>/dev/null && [ "$n" -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
      ;;
  esac
  rm -f "$pidfile"
done
rm -f "$prefix"*.json "$prefix"*.log "$prefix"*.pid
INNER_CLEANUP
}

finish() {
  local status=$? after
  trap - EXIT INT TERM HUP
  set +e
  if [[ "$(podman inspect --format '{{.State.Status}}' "$CONTAINER" 2>/dev/null || true)" == running ]]; then
    if container_cleanup; then
      report PASS 'owned temporary client cleanup' 'test-owned Xray PIDs and prefixed temporary files only'
    else
      report INCONCLUSIVE 'owned temporary client cleanup' 'could not confirm cleanup in acceptance container'
    fi
  else
    report INCONCLUSIVE 'owned temporary client cleanup' 'acceptance container unavailable for cleanup check'
  fi
  after="$(production_snapshot 2>/dev/null || true)"
  printf 'Production user units after tests:\n%s\n' "${after:-unavailable}"
  if [[ -n "$PROD_BEFORE" && "$after" == "$PROD_BEFORE" ]]; then
    report PASS 'production service state' 'chetor.service and khroxy.service unchanged'
  else
    report FAIL 'production service state' 'exact user-unit states changed or could not be verified'
  fi
  printf '\nRESULT SUMMARY: PASS=%d FAIL=%d INCONCLUSIVE=%d SKIPPED=%d\n' \
    "$PASS_COUNT" "$FAIL_COUNT" "$INCONCLUSIVE_COUNT" "$SKIPPED_COUNT"
  if (( status != 0 || FAIL_COUNT > 0 )); then exit 1; fi
  if (( INCONCLUSIVE_COUNT > 0 || SKIPPED_COUNT > 0 )); then exit 2; fi
  exit 0
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

PROD_BEFORE="$(production_snapshot 2>/dev/null || true)"
printf 'Production user units before tests:\n%s\n' "${PROD_BEFORE:-unavailable}"
if grep -q '^chetor.service=active$' <<<"$PROD_BEFORE" \
  && grep -q '^khroxy.service=active$' <<<"$PROD_BEFORE"; then
  report PASS 'production service state before' 'both exact user units active'
else
  report FAIL 'production service state before' 'expected active chetor.service and khroxy.service'
  SAFETY_OK=0
fi

if [[ "$(podman info --format '{{.Host.Security.Rootless}}' 2>/dev/null || true)" == true ]]; then
  report PASS 'rootless Podman' 'rootless mode confirmed'
else
  report FAIL 'rootless Podman' 'rootless mode not confirmed'
  SAFETY_OK=0
fi
if [[ "$(podman inspect --format '{{.State.Status}}' "$CONTAINER" 2>/dev/null || true)" == running ]]; then
  report PASS 'container readiness' 'existing Alpha.20 container running'
else
  report FAIL 'container readiness' 'existing Alpha.20 container not running'
  SAFETY_OK=0
fi

if inspect_json="$(podman inspect "$CONTAINER" 2>/dev/null)" \
  && kernel_status="$(podman exec "$CONTAINER" cat /proc/1/status 2>/dev/null)" \
  && INSPECT_JSON="$inspect_json" KERNEL_STATUS="$kernel_status" \
     python3 - "$ACCEPT_ROOT" <<'PY'
import json, os, pathlib, sys
items = json.loads(os.environ["INSPECT_JSON"])
root = pathlib.Path(sys.argv[1]).resolve()
def require(ok, message):
    if not ok:
        raise SystemExit(message)
require(len(items) == 1, "inspection must return exactly one container")
host, config = items[0]["HostConfig"], items[0]["Config"]
require(int(host.get("Memory") or 0) == 1073741824, "memory limit must be 1 GiB")
require(int(host.get("PidsLimit") or 0) == 256, "PID limit must be 256")
nano = int(host.get("NanoCpus") or 0)
if not nano:
    quota, period = int(host.get("CpuQuota") or 0), int(host.get("CpuPeriod") or 0)
    nano = int(quota * 1_000_000_000 / period) if quota > 0 and period > 0 else 0
require(nano == 2_000_000_000, "CPU limit must be 2 CPUs")
require(not host.get("PortBindings"), "container must publish no host ports")
mode = str(host.get("NetworkMode", "")).lower()
require("host" not in mode, "host networking is forbidden")
require("slirp4netns" in mode, "rootless slirp networking is required")
require(str(config.get("User", "")).startswith("1000"), "runtime user must remain UID/GID 1000")
require(host.get("ReadonlyRootfs") is True, "container root filesystem must remain read-only")
require(any("no-new-privileges" in str(x).lower() for x in host.get("SecurityOpt", [])), "no-new-privileges must remain enabled")
status = {}
for line in os.environ["KERNEL_STATUS"].splitlines():
    key, sep, value = line.partition(":")
    if sep:
        status[key] = value.strip()
for key in ("CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"):
    value = status.get(key, "")
    require(bool(value) and int(value, 16) == 0, f"kernel {key} must be zero")
require(status.get("NoNewPrivs") == "1", "kernel NoNewPrivs must equal 1")
expected = {
    "/workspace/config": root / "config",
    "/workspace/data": root / "data",
    "/run/chetor-secrets": root / "secrets",
}
found = {}
for mount in items[0].get("Mounts", []):
    if mount.get("Type") != "bind":
        continue
    dest = mount.get("Destination")
    if dest in ("/etc/hosts", "/etc/hostname", "/etc/resolv.conf"):
        continue
    require(dest in expected, f"unexpected bind mount destination: {dest}")
    require(pathlib.Path(mount["Source"]).resolve() == expected[dest], f"mount source mismatch: {dest}")
    if dest == "/run/chetor-secrets":
        require(mount.get("RW") is False, "synthetic secrets mount must be read-only")
    else:
        require(mount.get("RW") is True, f"disposable mount must be writable: {dest}")
    found[dest] = True
require(set(found) == set(expected), "all three exact disposable mounts must exist")
PY
then
  report PASS 'container isolation' 'rootless; 1 GiB; 2 CPUs; 256 PIDs; no ports; zero kernel capabilities; exact disposable mounts'
else
  report FAIL 'container isolation' 'resource, kernel privilege, runtime user, network, or mount assertion failed'
  SAFETY_OK=0
fi
if [[ -z "$(podman port "$CONTAINER" 2>/dev/null || true)" ]]; then
  report PASS 'published ports' 'none'
else
  report FAIL 'published ports' 'host port mapping detected'
  SAFETY_OK=0
fi

if (( SAFETY_OK == 0 )); then
  report SKIPPED 'VLESS TLS forwarding' 'isolation preflight failed'
  report SKIPPED 'VLESS invalid UUID' 'isolation preflight failed'
  report SKIPPED 'HTTPS CONNECT missing credentials' 'isolation preflight failed'
  report SKIPPED 'HTTPS CONNECT invalid credentials' 'isolation preflight failed'
  report SKIPPED 'SOCKS5 invalid credentials' 'isolation preflight failed'
  exit 0
fi

container_file_check() {
  local file="$1"
  podman exec "$CONTAINER" test -r "$file"
}
if ! container_file_check /workspace/config/vless-client.json \
  || ! container_file_check /run/chetor-secrets/credentials.env \
  || ! container_file_check /run/chetor-secrets/tls.crt; then
  report FAIL 'acceptance inputs' 'VLESS config, synthetic credentials, or TLS certificate unreadable'
  exit 0
fi

run_vless() {
  local mode="$1" output rc state code detail
  output="$(podman exec --env SSL_CERT_FILE=/run/chetor-secrets/tls.crt \
    "$CONTAINER" bash -s -- "$TMP_PREFIX" "$mode" "$VALID_VLESS_PORT" <<'INNER_VLESS' 2>&1
set -u
prefix=$1
mode=$2
reserved_port=$3
base=/workspace/config/vless-client.json
source /run/chetor-secrets/credentials.env
if [ "$mode" = invalid ]; then
  bad_uuid=00000000-0000-0000-0000-000000000000
  [ "$VLESS_UUID" != "$bad_uuid" ] || { echo 'setup=inconclusive reason=invalid-id-collides'; exit 0; }
fi
candidate() {
  local p hex
  for _ in $(seq 1 200); do
    p=$((30000 + RANDOM % 20000))
    printf -v hex '%04X' "$p"
    if [ "$p" != "$reserved_port" ] \
      && ! awk -v suffix=":$hex" '$2 ~ suffix "$" { found=1 } END { exit found }' /proc/net/tcp /proc/net/tcp6; then
      printf '%s\n' "$p"
      return 0
    fi
  done
  return 1
}
port=$(candidate) || { echo 'setup=inconclusive reason=no-free-temporary-port'; exit 0; }
echo "temporary_client_port=$port availability=verified"
config="$prefix-vless-$mode.json"
log="$prefix-vless-$mode.log"
pidfile="$prefix-vless-$mode.pid"
port_count=$(grep -o '"port"[[:space:]]*:[[:space:]]*11080' "$base" | wc -l)
[ "$port_count" -eq 1 ] || { echo 'setup=inconclusive reason=expected-one-client-listener-port'; exit 0; }
sed -E "s/(\"port\"[[:space:]]*:[[:space:]]*)11080/\\1$port/" "$base" >"$config"
if [ "$mode" = invalid ]; then
  id_count=$(grep -oF "$VLESS_UUID" "$config" | wc -l)
  [ "$id_count" -eq 1 ] || { echo 'setup=inconclusive reason=authorized-uuid-occurrence-not-one'; rm -f "$config"; exit 0; }
  sed -i "s/$VLESS_UUID/$bad_uuid/" "$config"
  grep -Fq "$bad_uuid" "$config" && ! grep -Fq "$VLESS_UUID" "$config" \
    || { echo 'setup=inconclusive reason=uuid-substitution-verification-failed'; rm -f "$config"; exit 0; }
  echo 'uuid_substitution=verified authorized_value=redacted replacement=nonmatching'
fi
if ! /usr/local/bin/xray run -test -config "$config" >/dev/null 2>&1; then
  echo 'setup=fail category=client-config-invalid'
  rm -f "$config"
  exit 0
fi
cleanup() {
  kill -TERM "$client" 2>/dev/null || true
  wait "$client" 2>/dev/null || true
  rm -f "$pidfile" "$config" "$log"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
/usr/local/bin/xray run -config "$config" >"$log" 2>&1 &
client=$!
printf '%s\n' "$client" >"$pidfile"
ready=0
for _ in $(seq 1 60); do
  if ! kill -0 "$client" 2>/dev/null; then
    echo 'listener=fail category=client-process-exited'
    exit 0
  fi
  printf -v phex '%04X' "$port"
  inode=$(awk -v local="0100007F:$phex" '$2 == local && $4 == "0A" {print $10; exit}' /proc/net/tcp)
  if [ -n "$inode" ]; then
    cmdline=$(tr '\000' ' ' <"/proc/$client/cmdline" 2>/dev/null || true)
    comm=$(cat "/proc/$client/comm" 2>/dev/null || true)
    owns=0
    for fd in /proc/"$client"/fd/*; do
      target=$(readlink "$fd" 2>/dev/null || true)
      [ "$target" = "socket:[$inode]" ] && owns=1 && break
    done
    if [ "$comm" = xray ] && [[ "$cmdline" == *"$config"* ]] && [ "$owns" -eq 1 ]; then
      ready=1
      break
    fi
  fi
  sleep 1
done
if [ "$ready" -ne 1 ]; then
  echo 'listener=fail category=pid-does-not-own-listening-socket'
  exit 0
fi
echo "listener=pass pid=$client port=$port socket_inode=$inode process_config=verified"
set +e
result=$(curl -q --noproxy '' --silent --show-error \
  --proxy "socks5h://127.0.0.1:$port" \
  --connect-timeout 120 --max-time 180 \
  --output /dev/null --write-out 'HTTP_CODE=%{http_code} ELAPSED=%{time_total}' \
  https://example.com/ 2>&1)
curl_rc=$?
set -e
code=$(sed -n 's/.*HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' <<<"$result" | tail -n 1)
elapsed=$(sed -n 's/.*ELAPSED=\([^[:space:]]*\).*/\1/p' <<<"$result" | tail -n 1)
if [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then
  state=success
  category=none
elif grep -Eiq 'curl: \(28\)|timed out|timeout was reached' <<<"$result"; then
  state=failure
  category=timeout
elif grep -Eiq 'curl: \((35|60)\)|certificate verify failed|SSL certificate problem|TLS handshake' <<<"$result"; then
  state=failure
  category=tls
elif grep -Eiq 'curl: \((5|6|7|52|55|56|97)\)|Could not resolve|Failed to connect|Connection refused|Network is unreachable|Connection reset|SOCKS5' <<<"$result"; then
  state=failure
  category=proxy-or-upstream-connectivity
else
  state=failure
  category=unclassified
fi
echo "curl_exit=$curl_rc protocol_response=${code:-none} elapsed=${elapsed:-unknown}s category=$category"
INNER_VLESS
  )" || rc=$?
  rc=${rc:-0}
  if [[ "$mode" == valid ]]; then
    VALID_VLESS_PORT="$(sed -n 's/^temporary_client_port=\([0-9][0-9]*\).*/\1/p' <<<"$output" | tail -n1)"
    [[ "$VALID_VLESS_PORT" =~ ^[0-9]+$ ]] || VALID_VLESS_PORT=0
  fi
  if grep -q '^setup=fail ' <<<"$output"; then
    report FAIL "VLESS $mode client config" "$output"
  elif grep -q '^setup=inconclusive ' <<<"$output"; then
    report INCONCLUSIVE "VLESS $mode setup" "$(grep '^setup=' <<<"$output" | tail -n1)"
  elif grep -q 'listener=fail' <<<"$output"; then
    report INCONCLUSIVE "VLESS $mode listener" "$(grep '^listener=' <<<"$output" | tail -n1)"
  elif grep -q '^curl_exit=' <<<"$output"; then
    detail="$(grep -E '^(temporary_client_port=|listener=|curl_exit=|uuid_substitution=)' <<<"$output" | tr '\n' ';' | sed 's/;$//')"
    state="$(sed -n 's/.*category=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n1)"
    code="$(sed -n 's/.*protocol_response=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n1)"
    if [[ "$mode" == valid ]]; then
      if grep -q 'category=none' <<<"$output" && [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then
        VALID_VLESS_PASSED=1
        report PASS 'VLESS TLS forwarding' "$detail"
      elif [[ "$state" == timeout || "$state" == proxy-or-upstream-connectivity ]]; then
        report INCONCLUSIVE 'VLESS TLS forwarding' "$detail"
      elif [[ "$state" == tls ]]; then
        report FAIL 'VLESS TLS forwarding' "$detail"
      else
        report INCONCLUSIVE 'VLESS TLS forwarding' "$detail"
      fi
    else
      if [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then
        report FAIL 'VLESS invalid UUID' "$detail; invalid UUID obtained successful HTTP response"
      elif (( VALID_VLESS_PASSED == 0 )); then
        report INCONCLUSIVE 'VLESS invalid UUID' "$detail; valid VLESS baseline not established"
      else
        report INCONCLUSIVE 'VLESS invalid UUID' "$detail; no server-side auth/fallback telemetry, failure alone is not proof"
      fi
    fi
  else
    report INCONCLUSIVE "VLESS $mode" 'sanitized client result unavailable'
  fi
}

run_http_auth() {
  local label="$1" auth_mode="$2" output code rc category
  output="$(podman exec "$CONTAINER" bash -s -- "$auth_mode" <<'INNER_HTTP' 2>&1
set -u
mode=$1
source /run/chetor-secrets/credentials.env
args=()
if [ "$mode" = invalid ]; then
  badpass="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
  args=(--proxy-user "$PROXY_USER:$badpass")
fi
set +e
result=$(curl -q --noproxy '' --silent --show-error \
  --proxy https://localhost:21443 \
  --proxy-cacert /run/chetor-secrets/tls.crt \
  "${args[@]}" --connect-timeout 120 --max-time 180 \
  --output /dev/null --write-out 'HTTP_CODE=%{http_code} ELAPSED=%{time_total}' \
  https://example.com/ 2>&1)
curl_rc=$?
set -e
code=$(sed -n 's/.*HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' <<<"$result" | tail -n 1)
elapsed=$(sed -n 's/.*ELAPSED=\([^[:space:]]*\).*/\1/p' <<<"$result" | tail -n 1)
if [[ "$code" == 407 ]]; then category=http-proxy-auth-rejected
elif grep -Eiq 'curl: \(28\)|timed out|timeout was reached' <<<"$result"; then category=timeout
elif grep -Eiq 'curl: \((35|60)\)|certificate verify failed|SSL certificate problem|TLS handshake' <<<"$result"; then category=tls
elif grep -Eiq 'curl: \((5|6|7|52|55|56)\)|Failed to connect|Connection refused|Network is unreachable|Connection reset' <<<"$result"; then category=proxy-or-upstream-connectivity
elif [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then category=unexpected-success
else category=unclassified
fi
echo "curl_exit=$curl_rc protocol_response=${code:-none} elapsed=${elapsed:-unknown}s category=$category"
INNER_HTTP
  )" || rc=$?
  rc=${rc:-0}
  code="$(sed -n 's/.*protocol_response=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n1)"
  category="$(sed -n 's/.*category=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n1)"
  if [[ "$category" == http-proxy-auth-rejected && "$code" == 407 ]]; then
    report PASS "$label" "$output"
  elif [[ "$category" == unexpected-success ]]; then
    report FAIL "$label" "$output"
  elif [[ "$category" == tls || "$category" == timeout || "$category" == proxy-or-upstream-connectivity ]]; then
    report INCONCLUSIVE "$label" "$output"
  else
    report INCONCLUSIVE "$label" "exit=${rc:-0} ${output:-no diagnostic}"
  fi
}

run_socks_invalid_auth() {
  local output rc category response
  output="$(podman exec "$CONTAINER" bash -s <<'INNER_SOCKS' 2>&1
set -u
bad_user="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
bad_pass="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
exec {fd}<>/dev/tcp/127.0.0.1/21080 || { echo 'client_exit=0 stage=connect protocol_response=none category=connection-failure'; exit 0; }
printf '\005\001\002' >&"$fd"
if ! IFS= read -r -t 120 -N 2 method_reply <&"$fd"; then
  echo 'client_exit=0 stage=method-negotiation protocol_response=none category=connection-closed'
  exit 0
fi
printf -v method_hex '%02x%02x' "'${method_reply:0:1}" "'${method_reply:1:1}"
if [[ "$method_hex" != 0502 ]]; then
  if [[ "$method_hex" == 0500 ]]; then
    echo "client_exit=0 stage=method-negotiation protocol_response=$method_hex category=unauthenticated-method-selected"
  else
    echo "client_exit=0 stage=method-negotiation protocol_response=$method_hex category=password-method-not-selected"
  fi
  exit 0
fi
printf '\001%b%s%b%s' \
  "\\x$(printf '%02x' "${#bad_user}")" "$bad_user" \
  "\\x$(printf '%02x' "${#bad_pass}")" "$bad_pass" >&"$fd"
if ! IFS= read -r -t 120 -N 2 auth_reply <&"$fd"; then
  echo 'client_exit=0 stage=rfc1929-auth protocol_response=connection-closed category=no-status-byte'
  exit 0
fi
printf -v auth_hex '%02x%02x' "'${auth_reply:0:1}" "'${auth_reply:1:1}"
if [[ "$auth_hex" =~ ^01([0-9a-f]{2})$ ]] && [[ "${BASH_REMATCH[1]}" != 00 ]]; then
  echo "client_exit=0 stage=rfc1929-auth protocol_response=$auth_hex category=explicit-credential-rejection"
else
  echo "client_exit=0 stage=rfc1929-auth protocol_response=$auth_hex category=unexpected-status"
fi
INNER_SOCKS
  )" || rc=$?
  rc=${rc:-0}
  response="$(sed -n 's/.*protocol_response=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n1)"
  category="$(sed -n 's/.*category=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n1)"
  if [[ "$category" == explicit-credential-rejection && "$response" =~ ^01[0-9a-f]{2}$ ]]; then
    report PASS 'SOCKS5 invalid credentials' "exit=$rc $output"
  elif [[ "$category" == unauthenticated-method-selected || "$category" == unexpected-status && "$response" == 0100 ]]; then
    report FAIL 'SOCKS5 invalid credentials' "exit=$rc $output"
  elif [[ "$category" == unexpected-status ]]; then
    report FAIL 'SOCKS5 invalid credentials' "exit=$rc $output"
  else
    report INCONCLUSIVE 'SOCKS5 invalid credentials' "exit=$rc ${output:-no RFC 1929 response}"
  fi
}

run_vless valid
run_vless invalid
run_http_auth 'HTTPS CONNECT missing credentials' missing
run_http_auth 'HTTPS CONNECT invalid credentials' invalid
run_socks_invalid_auth
