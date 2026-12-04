#!/usr/bin/env bash
set -Eeuo pipefail

CONTAINER='chetor-c04.6-alpha20'
ACCEPT_ROOT='/mnt/storage/Projects/khomelab/chetor/dev/c04.6-alpha20-acceptance'
RUN_ID="$(date +%s)-${BASHPID}"
RESULT_FILE="$ACCEPT_ROOT/results/c04.11-auth-$RUN_ID.txt"

umask 077
mkdir -p "$ACCEPT_ROOT/results"
touch "$RESULT_FILE"
chmod 600 "$RESULT_FILE"
exec > >(tee -a "$RESULT_FILE") 2>&1

production_snapshot() {
  local unit state
  for unit in chetor.service khroxy.service; do
    state="$(systemctl --user is-active "$unit" 2>/dev/null || true)"
    printf '%s=%s\n' "$unit" "${state:-unknown}"
  done
}

before="$(production_snapshot)"
printf 'Production user units before tests:\n%s\n' "$before"
if ! grep -q '^chetor.service=active$' <<<"$before" \
  || ! grep -q '^khroxy.service=active$' <<<"$before"; then
  echo 'FAIL: expected active chetor.service and khroxy.service'
  exit 1
fi
[[ "$(podman info --format '{{.Host.Security.Rootless}}' 2>/dev/null || true)" == true ]] \
  || { echo 'FAIL: Podman rootless mode not confirmed'; exit 1; }
[[ "$(podman inspect --format '{{.State.Status}}' "$CONTAINER" 2>/dev/null || true)" == running ]] \
  || { echo 'FAIL: existing Alpha.20 container not running'; exit 1; }
[[ -z "$(podman port "$CONTAINER" 2>/dev/null || true)" ]] \
  || { echo 'FAIL: host-published container port detected'; exit 1; }

set +e
podman exec -i --env SSL_CERT_FILE=/run/chetor-secrets/tls.crt \
  "$CONTAINER" bash -s -- "/tmp/c04.11-auth-$RUN_ID" <<'IN_CONTAINER'
set -u
source /run/chetor-secrets/credentials.env
BASE=/workspace/config/vless-client.json
PREFIX=$1
VLESS_CONFIG="$PREFIX-vless-invalid.json"
VLESS_LOG="$PREFIX-vless-invalid.xray.log"
VLESS_TEST_LOG="$PREFIX-vless-invalid.test.log"
VLESS_CURL="$PREFIX-vless-invalid.curl.log"
HTTPS_HEADERS="$PREFIX-https.headers"
HTTPS_OUTPUT="$PREFIX-https.curl.log"
SOCKS_METHOD_REPLY='none'
SOCKS_AUTH_REPLY='none'
VLESS_PID=''
PASS_COUNT=0
FAIL_COUNT=0
INCONCLUSIVE_COUNT=0

sanitize_log() {
  local path="$1"
  [[ -f "$path" ]] || return 0
  sed -e "s|$VLESS_UUID|[redacted UUID]|g" \
      -e "s|$PROXY_USER|[redacted user]|g" \
      -e "s|$PROXY_PASSWORD|[redacted password]|g" "$path" | tail -n 25
}

cleanup() {
  if [[ -n "$VLESS_PID" ]] && kill -0 "$VLESS_PID" 2>/dev/null; then
    local comm cmdline
    comm="$(cat "/proc/$VLESS_PID/comm" 2>/dev/null || true)"
    cmdline="$(tr '\000' ' ' <"/proc/$VLESS_PID/cmdline" 2>/dev/null || true)"
    if [[ "$comm" == xray && "$cmdline" == *"$VLESS_CONFIG"* ]]; then
      kill -TERM "$VLESS_PID" 2>/dev/null || true
      wait "$VLESS_PID" 2>/dev/null || true
    fi
  fi
  rm -f "$VLESS_CONFIG" "$VLESS_LOG" "$VLESS_TEST_LOG" "$VLESS_CURL" "$HTTPS_HEADERS" "$HTTPS_OUTPUT"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

report() {
  local result="$1" label="$2" diagnostic="$3"
  printf '%-13s %s (%s)\n' "$result" "$label" "$diagnostic"
  case "$result" in
    PASS) PASS_COUNT=$((PASS_COUNT + 1)) ;;
    FAIL) FAIL_COUNT=$((FAIL_COUNT + 1)) ;;
    *) INCONCLUSIVE_COUNT=$((INCONCLUSIVE_COUNT + 1)) ;;
  esac
}

run_vless_invalid_uuid() {
  local count port='' port_hex bad_uuid config_count listener_inode='' comm cmdline owns_socket
  local curl_rc http_code='' status detail
  if ! grep -Eq '"serverName"[[:space:]]*:[[:space:]]*"localhost"' "$BASE" \
    || ! grep -Eq '"allowInsecure"[[:space:]]*:[[:space:]]*false' "$BASE"; then
    report INCONCLUSIVE 'VLESS invalid UUID' 'client TLS serverName or verification setting not confirmed'
    return
  fi
  if ! openssl x509 -in /run/chetor-secrets/tls.crt -noout -checkhost localhost; then
    report INCONCLUSIVE 'VLESS invalid UUID' 'acceptance certificate hostname validation failed'
    return
  fi
  count="$(grep -o '"port"[[:space:]]*:[[:space:]]*11080' "$BASE" | wc -l)"
  if [[ "$count" -ne 1 ]]; then
    report INCONCLUSIVE 'VLESS invalid UUID' 'expected exactly one source SOCKS listener port'
    return
  fi

  for _ in $(seq 1 200); do
    local candidate
    candidate=$((30000 + RANDOM % 20000))
    printf -v port_hex '%04X' "$candidate"
    if awk -v suffix=":$port_hex" \
      'substr($2, length($2) - length(suffix) + 1) == suffix { found=1 } END { exit found }' \
      /proc/net/tcp /proc/net/tcp6; then
      port="$candidate"
      break
    fi
  done
  if [[ -z "$port" ]]; then
    report INCONCLUSIVE 'VLESS invalid UUID' 'no unoccupied temporary SOCKS port found'
    return
  fi

  bad_uuid=00000000-0000-0000-0000-000000000000
  if [[ "$VLESS_UUID" == "$bad_uuid" ]]; then
    report INCONCLUSIVE 'VLESS invalid UUID' 'replacement UUID equals configured UUID'
    return
  fi
  config_count="$(grep -oF "$VLESS_UUID" "$BASE" | wc -l)"
  if [[ "$config_count" -ne 1 ]]; then
    report INCONCLUSIVE 'VLESS invalid UUID' 'authorized UUID occurrence count was not one'
    return
  fi
  sed -E "s/(\"port\"[[:space:]]*:[[:space:]]*)11080/\\1$port/" "$BASE" >"$VLESS_CONFIG"
  sed -i "s/$VLESS_UUID/$bad_uuid/" "$VLESS_CONFIG"
  if ! grep -Fq "$bad_uuid" "$VLESS_CONFIG" || grep -Fq "$VLESS_UUID" "$VLESS_CONFIG"; then
    report INCONCLUSIVE 'VLESS invalid UUID' 'UUID replacement verification failed; values redacted'
    return
  fi
  chmod 600 "$VLESS_CONFIG"
  echo "VLESS UUID substitution verified; configured values redacted; temp_port=$port unoccupied_before_launch"

  if ! /usr/local/bin/xray run -test -config "$VLESS_CONFIG" >"$VLESS_TEST_LOG" 2>&1; then
    report FAIL 'VLESS invalid UUID client config' "temporary client configuration validation failed; diagnostic=$(sanitize_log "$VLESS_TEST_LOG" | tr '\n' ' ')"
    return
  fi
  /usr/local/bin/xray run -config "$VLESS_CONFIG" >"$VLESS_LOG" 2>&1 &
  VLESS_PID=$!
  for _ in $(seq 1 60); do
    if ! kill -0 "$VLESS_PID" 2>/dev/null; then
      report INCONCLUSIVE 'VLESS invalid UUID' "client_exit=process-exited pid=$VLESS_PID; diagnostic=$(sanitize_log "$VLESS_LOG" | tr '\n' ' ')"
      wait "$VLESS_PID" 2>/dev/null || true
      VLESS_PID=''
      return
    fi
    listener_inode="$(awk -v local="0100007F:$port_hex" \
      '$2 == local && $4 == "0A" { print $10; exit }' /proc/net/tcp)"
    if [[ -n "$listener_inode" ]]; then
      comm="$(cat "/proc/$VLESS_PID/comm" 2>/dev/null || true)"
      cmdline="$(tr '\000' ' ' <"/proc/$VLESS_PID/cmdline" 2>/dev/null || true)"
      owns_socket=0
      for fd in /proc/"$VLESS_PID"/fd/*; do
        [[ "$(readlink "$fd" 2>/dev/null || true)" == "socket:[$listener_inode]" ]] \
          && owns_socket=1 && break
      done
      if [[ "$comm" == xray && "$cmdline" == *"$VLESS_CONFIG"* && "$owns_socket" -eq 1 ]]; then
        break
      fi
      listener_inode=''
    fi
    sleep 1
  done
  if [[ -z "$listener_inode" ]]; then
    report INCONCLUSIVE 'VLESS invalid UUID' "client_exit=running listener_owner=unverified pid=$VLESS_PID port=$port; diagnostic=$(sanitize_log "$VLESS_LOG" | tr '\n' ' ')"
    return
  fi
  echo "VLESS listener owner verified pid=$VLESS_PID port=$port socket_inode=$listener_inode"

  set +e
  curl -q --noproxy "" --silent --show-error \
    --proxy "socks5h://127.0.0.1:$port" \
    --connect-timeout 120 --max-time 180 \
    --output /dev/null --write-out $'\nHTTP_CODE=%{http_code} ELAPSED=%{time_total}s\n' \
    https://example.com/ >"$VLESS_CURL" 2>&1
  curl_rc=$?
  set -e
  cat "$VLESS_CURL"
  http_code="$(sed -n 's/^HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' "$VLESS_CURL" | tail -n1)"
  detail="curl_exit=$curl_rc http_code=${http_code:-none} category=client-result-only; server-side VLESS rejection telemetry unavailable"
  if [[ "$http_code" =~ ^[23][0-9][0-9]$ ]]; then
    report FAIL 'VLESS invalid UUID' "$detail; successful forwarding with invalid UUID"
  else
    report INCONCLUSIVE 'VLESS invalid UUID' "$detail; transport failure is not authentication proof"
  fi
  echo 'Sanitized Xray client diagnostics:'
  sanitize_log "$VLESS_LOG"
  kill -TERM "$VLESS_PID" 2>/dev/null || true
  wait "$VLESS_PID" 2>/dev/null || true
  VLESS_PID=''
}

run_https_auth() {
  local label="$1" mode="$2" bad_pass='' curl_rc http_code='' challenge category
  local -a auth_args=()
  if [[ "$mode" == invalid ]]; then
    bad_pass="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
    auth_args=(--proxy-user "$PROXY_USER:$bad_pass")
  fi
  set +e
  curl -q --noproxy "" --silent --show-error \
    --proxy https://localhost:21443 \
    --proxy-cacert /run/chetor-secrets/tls.crt \
    "${auth_args[@]}" --connect-timeout 120 --max-time 180 \
    --dump-header "$HTTPS_HEADERS" --output /dev/null \
    --write-out $'\nHTTP_CODE=%{http_code} ELAPSED=%{time_total}s\n' \
    https://example.com/ >"$HTTPS_OUTPUT" 2>&1
  curl_rc=$?
  set -e
  cat "$HTTPS_OUTPUT"
  http_code="$(sed -n 's/^HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' "$HTTPS_OUTPUT" | tail -n1)"
  challenge=no
  grep -Eiq '^Proxy-Authenticate:[[:space:]]*Basic([[:space:]]|$)' "$HTTPS_HEADERS" 2>/dev/null && challenge=yes
  if [[ "$http_code" == 407 && "$challenge" == yes ]]; then
    report PASS "$label" "curl_exit=$curl_rc HTTP=$http_code Basic-challenge=present category=explicit-proxy-auth-rejection"
  elif [[ "$http_code" =~ ^[23][0-9][0-9]$ ]]; then
    report FAIL "$label" "curl_exit=$curl_rc HTTP=$http_code category=proxy-accepted-request"
  elif grep -Eiq 'curl: \(28\)|timed out|timeout was reached' "$HTTPS_OUTPUT"; then
    report INCONCLUSIVE "$label" "curl_exit=$curl_rc HTTP=${http_code:-none} category=timeout"
  elif grep -Eiq 'curl: \((35|60)\)|certificate verify failed|SSL certificate problem|TLS handshake' "$HTTPS_OUTPUT"; then
    report INCONCLUSIVE "$label" "curl_exit=$curl_rc HTTP=${http_code:-none} category=TLS-failure-before-auth-response"
  else
    category=non-auth-or-connectivity-response
    report INCONCLUSIVE "$label" "curl_exit=$curl_rc HTTP=${http_code:-none} Basic-challenge=$challenge category=$category"
  fi
}

run_socks_invalid_auth() {
  local bad_user bad_pass method_reply auth_reply method_hex auth_hex
  bad_user="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
  bad_pass="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
  if ! exec {fd}<>/dev/tcp/127.0.0.1/21080; then
    report INCONCLUSIVE 'SOCKS5 invalid credentials' 'client_exit=connect-failed protocol_response=none category=upstream-unavailable'
    return
  fi
  printf '\005\001\002' >&"$fd"
  if ! IFS= read -r -t 120 -N 2 method_reply <&"$fd"; then
    report INCONCLUSIVE 'SOCKS5 invalid credentials' 'client_exit=0 protocol_response=none category=method-negotiation-timeout-or-close'
    exec {fd}>&-
    return
  fi
  printf -v method_hex '%02x%02x' "'${method_reply:0:1}" "'${method_reply:1:1}"
  if [[ "$method_hex" != 0502 ]]; then
    report INCONCLUSIVE 'SOCKS5 invalid credentials' "client_exit=0 method_response=$method_hex category=password-method-not-negotiated"
    exec {fd}>&-
    return
  fi
  printf '\001%b%s%b%s' \
    "\\x$(printf '%02x' "${#bad_user}")" "$bad_user" \
    "\\x$(printf '%02x' "${#bad_pass}")" "$bad_pass" >&"$fd"
  if ! IFS= read -r -t 120 -N 2 auth_reply <&"$fd"; then
    report INCONCLUSIVE 'SOCKS5 invalid credentials' 'client_exit=0 method_response=0502 RFC1929_status=none category=connection-closed-before-status'
    exec {fd}>&-
    return
  fi
  printf -v auth_hex '%02x%02x' "'${auth_reply:0:1}" "'${auth_reply:1:1}"
  exec {fd}>&-
  if [[ "$auth_hex" =~ ^01([0-9a-f]{2})$ ]] && [[ "${BASH_REMATCH[1]}" != 00 ]]; then
    report PASS 'SOCKS5 invalid credentials' "client_exit=0 method_response=0502 RFC1929_status=$auth_hex category=explicit-credential-rejection"
  elif [[ "$auth_hex" == 0100 ]]; then
    report FAIL 'SOCKS5 invalid credentials' "client_exit=0 method_response=0502 RFC1929_status=$auth_hex category=invalid-credentials-accepted"
  else
    report INCONCLUSIVE 'SOCKS5 invalid credentials' "client_exit=0 method_response=0502 RFC1929_status=$auth_hex category=invalid-protocol-response"
  fi
}

run_vless_invalid_uuid
run_https_auth 'HTTPS CONNECT missing credentials' missing
run_https_auth 'HTTPS CONNECT invalid credentials' invalid
run_socks_invalid_auth

printf '\nSUMMARY PASS=%d FAIL=%d INCONCLUSIVE=%d\n' "$PASS_COUNT" "$FAIL_COUNT" "$INCONCLUSIVE_COUNT"
(( FAIL_COUNT == 0 && INCONCLUSIVE_COUNT == 0 ))
IN_CONTAINER
test_rc=$?
set -e

after="$(production_snapshot)"
printf 'Production user units after tests:\n%s\n' "$after"
if [[ "$after" != "$before" ]]; then
  echo 'FAIL: production user-unit state changed during test'
  exit 1
fi
exit "$test_rc"
