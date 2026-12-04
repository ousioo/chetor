#!/usr/bin/env bash
set -Eeuo pipefail

CONTAINER='chetor-c04.6-alpha20'
ACCEPT_ROOT='/mnt/storage/Projects/khomelab/chetor/dev/c04.6-alpha20-acceptance'
RUNTIME_XRAY="$ACCEPT_ROOT/data/combined-workers/xray.json"
TEMPLATE_XRAY="$ACCEPT_ROOT/config/xray.json"
RUN_ID="$(date +%s)-${BASHPID}"
RUN_SUFFIX="c04.7-${RUN_ID}"

PASS_COUNT=0
FAIL_COUNT=0
INCONCLUSIVE_COUNT=0
SKIPPED_COUNT=0
SAFETY_OK=0
ELIGIBLE_ROWS=''
PROD_BEFORE=''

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

classify_forward_failure() {
  local label="$1" output="$2" code
  if grep -Eiq 'curl: \((35|60)\)|certificate verify failed|SSL certificate problem|certificate subject name|TLS handshake' <<<"$output"; then
    report FAIL "$label" 'TLS certificate verification failed'
  elif grep -Eiq 'HTTP_CODE=407' <<<"$output"; then
    report FAIL "$label" 'valid-credential request received proxy-auth rejection'
  elif grep -Eiq 'curl: \(28\)|timed out|timeout was reached' <<<"$output"; then
    report INCONCLUSIVE "$label" 'request deadline reached; latency alone is not failure'
  elif grep -Eiq 'curl: \((5|6|7|52|55|56)\)|Could not resolve|Failed to connect|Connection refused|Network is unreachable|Connection reset' <<<"$output"; then
    report INCONCLUSIVE "$label" 'upstream connectivity or resolution failure'
  else
    code="$(sed -n 's/.*HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' <<<"$output" | tail -n 1)"
    if [[ "$code" =~ ^[45][0-9][0-9]$ ]]; then
      report INCONCLUSIVE "$label" "upstream returned HTTP $code"
    else
      report INCONCLUSIVE "$label" 'failure cause not established'
    fi
  fi
}

classify_auth_failure() {
  local label="$1" mode="$2" output="$3" code
  if [[ "$mode" == http ]]; then
    if grep -Eq 'HTTP_CODE=407([[:space:]]|$)' <<<"$output"; then
      report PASS "$label" 'explicit HTTP 407 proxy-auth rejection'
      return
    fi
    if grep -Eiq 'curl: \(28\)|timed out|timeout was reached' <<<"$output"; then
      report INCONCLUSIVE "$label" 'timeout; no explicit auth decision'
      return
    fi
    if grep -Eiq 'curl: \(60\)|certificate verify failed|SSL certificate problem|TLS' <<<"$output"; then
      report INCONCLUSIVE "$label" 'TLS failure before auth decision'
      return
    fi
    code="$(sed -n 's/.*HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' <<<"$output" | tail -n 1)"
    if [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then
      report FAIL "$label" "request reached service without accepted proxy auth (HTTP $code)"
    elif [[ "$code" =~ ^[45][0-9][0-9]$ ]]; then
      report INCONCLUSIVE "$label" "HTTP $code, not explicit proxy-auth rejection"
    else
      report INCONCLUSIVE "$label" 'no explicit proxy-auth response'
    fi
    return
  fi

  if grep -Eiq 'User was rejected by SOCKS5 server|No authentication method was acceptable|SOCKS5.*(auth|reject)' <<<"$output"; then
    report PASS "$label" 'explicit SOCKS5 authentication rejection'
  elif grep -Eiq 'curl: \(28\)|timed out|timeout was reached' <<<"$output"; then
    report INCONCLUSIVE "$label" 'timeout; no explicit auth decision'
  elif grep -Eiq 'curl: \(60\)|certificate verify failed|SSL certificate problem|TLS' <<<"$output"; then
    report INCONCLUSIVE "$label" 'TLS failure before auth decision'
  elif grep -Eiq 'Could not resolve|Failed to connect|Connection refused|Network is unreachable|curl: \((5|6|7|52|55|56)\)' <<<"$output"; then
    report INCONCLUSIVE "$label" 'upstream connectivity failure; no explicit auth decision'
  else
    code="$(sed -n 's/.*HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' <<<"$output" | tail -n 1)"
    if [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then
      report FAIL "$label" "request reached service without accepted SOCKS5 auth (HTTP $code)"
    else
      report INCONCLUSIVE "$label" 'no explicit SOCKS5 authentication rejection'
    fi
  fi
}

run_forward() {
  local label="$1" output rc code elapsed
  shift
  if output="$(podman exec "$CONTAINER" /bin/sh -ec "$1" 2>&1)"; then
    code="$(sed -n 's/.*HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' <<<"$output" | tail -n 1)"
    elapsed="$(sed -n 's/.*ELAPSED=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n 1)"
    if [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then
      report PASS "$label" "HTTP $code; elapsed ${elapsed:-unknown}s"
    else
      classify_forward_failure "$label" "$output"
    fi
  else
    rc=$?
    classify_forward_failure "$label" "exit=$rc $output"
  fi
}

run_http_auth_check() {
  local label="$1" command="$2" output rc
  if output="$(podman exec "$CONTAINER" /bin/sh -ec "$command" 2>&1)"; then
    classify_auth_failure "$label" http "$output"
  else
    rc=$?
    classify_auth_failure "$label" http "exit=$rc $output"
  fi
}

run_socks_auth_check() {
  local label="$1" command="$2" output rc
  if output="$(podman exec "$CONTAINER" /bin/sh -ec "$command" 2>&1)"; then
    classify_auth_failure "$label" socks "$output"
  else
    rc=$?
    classify_auth_failure "$label" socks "exit=$rc $output"
  fi
}

cleanup_temporary_clients() {
  [[ "$(podman inspect --format '{{.State.Status}}' "$CONTAINER" 2>/dev/null || true)" == running ]] || return 1
  podman exec "$CONTAINER" /bin/sh -ec '
    suffix=$1
    for pidfile in /tmp/${suffix}-*.pid; do
      [ -f "$pidfile" ] || continue
      pid=$(cat "$pidfile" 2>/dev/null || true)
      case "$pid" in *[!0-9]*|"") rm -f "$pidfile"; continue ;; esac
      if [ -r "/proc/$pid/comm" ] && [ -r "/proc/$pid/cmdline" ]; then
        IFS= read -r comm < "/proc/$pid/comm" || comm=""
        cmdline=$(tr "\000" " " < "/proc/$pid/cmdline" 2>/dev/null || true)
        case "$cmdline" in
          *"/workspace/config/vless-client.json"*|*"/tmp/${suffix}-bad.json"*)
            if [ "$comm" = xray ]; then
              kill -TERM "$pid" 2>/dev/null || true
              n=0
              while kill -0 "$pid" 2>/dev/null && [ "$n" -lt 30 ]; do sleep 0.1; n=$((n + 1)); done
            fi
            ;;
        esac
      fi
      rm -f "$pidfile" /tmp/${suffix}-*.log /tmp/${suffix}-bad.json
    done
  ' sh "$RUN_SUFFIX" >/dev/null 2>&1
}

finalize() {
  local original_status="$1" stats prod_after
  trap - EXIT
  set +e

  if cleanup_temporary_clients; then
    report PASS 'temporary VLESS client cleanup' 'owned process IDs only; temporary files removed'
  else
    report INCONCLUSIVE 'temporary VLESS client cleanup' 'container unavailable or cleanup could not be confirmed'
  fi

  if stats="$(podman stats --no-stream "$CONTAINER" 2>&1)"; then
    printf 'Resource sample:\n%s\n' "$stats"
    report PASS 'resource measurement' 'Podman stats sampled'
  else
    report INCONCLUSIVE 'resource measurement' 'Podman stats unavailable'
  fi

  if prod_after="$(production_snapshot)"; then
    printf 'Production services after checks:\n%s\n' "$prod_after"
    if [[ "$prod_after" == "$PROD_BEFORE" ]]; then
      report PASS 'production service state' 'chetor.service and khroxy.service remain active and unchanged'
    else
      report FAIL 'production service state' 'unit state changed during acceptance checks'
    fi
  else
    report FAIL 'production service state' 'could not query systemd --user units'
  fi

  printf '\nRESULT SUMMARY: PASS=%d FAIL=%d INCONCLUSIVE=%d SKIPPED=%d\n' \
    "$PASS_COUNT" "$FAIL_COUNT" "$INCONCLUSIVE_COUNT" "$SKIPPED_COUNT"
  if (( original_status != 0 || FAIL_COUNT > 0 )); then exit 1; fi
  if (( INCONCLUSIVE_COUNT > 0 || SKIPPED_COUNT > 0 )); then exit 2; fi
  exit 0
}

on_exit() {
  local status=$?
  finalize "$status"
}
trap on_exit EXIT

printf 'Production services before checks:\n'
PROD_BEFORE="$(production_snapshot 2>/dev/null || true)"
if [[ -n "$PROD_BEFORE" ]]; then
  printf '%s\n' "$PROD_BEFORE"
  if grep -q '^chetor.service=active$' <<<"$PROD_BEFORE" \
    && grep -q '^khroxy.service=active$' <<<"$PROD_BEFORE"; then
    report PASS 'production service state before' 'both exact user units active'
  else
    report FAIL 'production service state before' 'expected active user units chetor.service and khroxy.service'
  fi
else
  report FAIL 'production service state before' 'systemctl --user query failed'
fi

SAFETY_OK=1
if [[ "$(podman info --format '{{.Host.Security.Rootless}}' 2>/dev/null || true)" != true ]]; then
  report FAIL 'container isolation' 'Podman is not confirmed rootless'
  SAFETY_OK=0
fi

if [[ "$(podman inspect --format '{{.State.Status}}' "$CONTAINER" 2>/dev/null || true)" != running ]]; then
  report FAIL 'container readiness' 'Alpha.20 container is not running'
  SAFETY_OK=0
fi

KERNEL_STATUS="$(podman exec "$CONTAINER" cat /proc/1/status 2>/dev/null || true)"
if inspect_json="$(podman inspect "$CONTAINER" 2>/dev/null)" \
  && INSPECT_JSON="$inspect_json" KERNEL_STATUS="$KERNEL_STATUS" python3 - "$ACCEPT_ROOT" <<'PY'
import json, os, pathlib, sys
root = pathlib.Path(sys.argv[1]).resolve()
items = json.loads(os.environ["INSPECT_JSON"])
assert len(items) == 1, "container inspection must return exactly one container"
item = items[0]
host = item["HostConfig"]
config = item["Config"]
assert int(host.get("Memory") or 0) == 1073741824, "memory limit must remain 1 GiB"
assert int(host.get("PidsLimit") or 0) == 256, "PID limit must remain 256"
nano = int(host.get("NanoCpus") or 0)
if not nano:
    quota, period = int(host.get("CpuQuota") or 0), int(host.get("CpuPeriod") or 0)
    nano = int(quota * 1_000_000_000 / period) if quota > 0 and period > 0 else 0
assert nano == 2_000_000_000, "CPU limit must remain 2 CPUs"
assert not host.get("PortBindings"), "container must publish no host ports"
assert "host" not in str(host.get("NetworkMode", "")).lower(), "host networking is forbidden"
assert "slirp4netns" in str(host.get("NetworkMode", "")).lower(), "rootless slirp networking is required"
assert str(config.get("User", "")).startswith("1000"), "runtime user must remain UID/GID 1000"
assert host.get("ReadonlyRootfs") is True, "container root filesystem must remain read-only"
assert any("no-new-privileges" in str(x).lower() for x in host.get("SecurityOpt", [])), "no-new-privileges must remain enabled"
status = dict(line.split(":", 1) for line in os.environ["KERNEL_STATUS"].splitlines() if ":" in line)
for key in ("CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"):
    value = status.get(key, "").strip()
    assert value and int(value, 16) == 0, f"kernel capability check failed: {key}={value!r}; expected all-zero mask"
assert status.get("NoNewPrivs", "").strip() == "1", "kernel NoNewPrivs must equal 1"
expected = {
    "/workspace/config": (root / "config").resolve(),
    "/workspace/data": (root / "data").resolve(),
    "/run/chetor-secrets": (root / "secrets").resolve(),
}
found = {}
system_mounts = {"/etc/hosts", "/etc/hostname", "/etc/resolv.conf"}
for mount in item.get("Mounts", []):
    if mount.get("Type") != "bind":
        continue
    dest = mount.get("Destination")
    if dest in system_mounts:
        continue
    assert dest in expected, f"unexpected writable/bind mount destination: {dest}"
    assert pathlib.Path(mount["Source"]).resolve() == expected[dest], f"mount source mismatch for {dest}"
    if dest == "/run/chetor-secrets":
        assert mount.get("RW") is False, "acceptance secrets mount must be read-only"
    else:
        assert mount.get("RW") is True, f"disposable acceptance mount must be writable: {dest}"
    found[dest] = True
assert set(found) == set(expected), "required isolated config, data, and secret mounts must all exist"
PY
then
  report PASS 'container isolation' 'rootless; 1 GiB, 2 CPUs, 256 PIDs; no published ports; disposable mounts'
else
  report FAIL 'container isolation' 'limits, mount set, or security settings differ from approved configuration'
  SAFETY_OK=0
fi

if [[ -n "$(podman port "$CONTAINER" 2>/dev/null || true)" ]]; then
  report FAIL 'host port exposure' 'Podman reports published ports'
  SAFETY_OK=0
else
  report PASS 'host port exposure' 'no published ports'
fi

if (( SAFETY_OK == 0 )); then
  report SKIPPED 'worker and protocol probes' 'isolation preflight failed'
  report SKIPPED 'HTTPS CONNECT' 'isolation preflight failed'
  report SKIPPED 'HTTP proxy' 'isolation preflight failed'
  report SKIPPED 'SOCKS5 proxy' 'isolation preflight failed'
  report SKIPPED 'VLESS TLS' 'isolation preflight failed'
  report SKIPPED 'authentication rejection checks' 'isolation preflight failed'
else
  if ELIGIBLE_ROWS="$(python3 - "$TEMPLATE_XRAY" "$RUNTIME_XRAY" <<'PY'
import json, pathlib, sys
template_path, runtime_path = map(pathlib.Path, sys.argv[1:])
template, runtime = json.loads(template_path.read_text()), json.loads(runtime_path.read_text())
expected_url = "https://example.com/"
assert template.get("observatory", {}).get("probeUrl") == expected_url, "template observatory URL must be https://example.com/"
assert runtime.get("observatory", {}).get("probeUrl") == expected_url, "runtime observatory URL must be https://example.com/"
outbounds = runtime.get("outbounds", [])
by_tag = {o.get("tag"): o for o in outbounds}
assert by_tag.get("blocked", {}).get("protocol") == "blackhole", "blocked outbound must use blackhole protocol"
pool = next((b for b in runtime.get("routing", {}).get("balancers", [])
             if b.get("tag") == "tor-shared-pool"), None)
assert pool and pool.get("fallbackTag") == "blocked", "shared Tor pool must fail closed to blocked outbound"
assert pool.get("strategy", {}).get("type") == "leastPing", "shared Tor pool must use leastPing strategy"
assert any(r.get("balancerTag") == "tor-shared-pool"
           for r in runtime.get("routing", {}).get("rules", [])), "routing rules must direct proxy traffic to shared Tor pool"
workers = [o for o in outbounds if str(o.get("tag", "")).startswith(
    ("tor-shared-default-", "tor-shared-custom-"))]
assert workers, "runtime configuration must contain at least one eligible Tor worker outbound"
selectors = pool.get("selector", [])
rows = []
for outbound in workers:
    tag = outbound.get("tag", "")
    assert tag in selectors, f"worker outbound {tag!r} must be selected by shared pool"
    assert outbound.get("protocol") == "socks", f"worker outbound {tag!r} must use SOCKS"
    assert outbound.get("targetStrategy") == "AsIs", f"worker outbound {tag!r} must preserve numeric target strategy AsIs"
    servers = outbound.get("settings", {}).get("servers", [])
    assert servers, f"worker outbound {tag!r} must define an adapter server"
    for server in servers:
        port = int(server.get("port", 0))
        assert server.get("address") == "127.0.0.1", f"worker outbound {tag!r} adapter must bind to loopback"
        assert 22000 <= port <= 22014, f"worker outbound {tag!r} adapter port must be within 22000-22014"
        rows.append((tag, port))
assert all(o.get("protocol") in ("socks", "blackhole") for o in outbounds), "runtime outbounds must exclude direct or other bypass protocols"
print("observatory_url=https://example.com/")
for tag, port in sorted(set(rows)):
    print(f"{tag}\t{port}")
PY
  )"; then
    report PASS 'worker eligibility and shared Xray config' 'eligible adapter outbounds, leastPing pool, AsIs, blackhole fallback'
    printf 'Runtime selection:\n%s\n' "$ELIGIBLE_ROWS"
  else
    report FAIL 'worker eligibility and shared Xray config' 'runtime config missing or violates fail-closed selection checks'
    ELIGIBLE_ROWS=''
  fi

  if podman exec "$CONTAINER" /bin/sh -ec '
    for f in /proc/[0-9]*/comm; do
      [ -r "$f" ] || continue
      IFS= read -r name < "$f" || continue
      [ "$name" = xray ] && exit 0
    done
    exit 1
  ' >/dev/null 2>&1; then
    report PASS 'shared Xray process' 'running'
  else
    report FAIL 'shared Xray process' 'not found in container PID namespace'
  fi

  if [[ -n "$ELIGIBLE_ROWS" ]]; then
    while IFS=$'\t' read -r tag port; do
      [[ "$port" =~ ^[0-9]+$ ]] || continue
      label="worker $tag adapter $port"
      run_forward "$label" \
        "exec curl -q --noproxy \"\" -fsS --proxy socks5h://127.0.0.1:$port --connect-timeout 120 --max-time 180 https://example.com/ -o /dev/null -w 'HTTP_CODE=%{http_code} ELAPSED=%{time_total}s\\n'"
    done <<<"$(printf '%s\n' "$ELIGIBLE_ROWS" | awk -F '\t' 'NF == 2 {print $0}')"
  else
    report SKIPPED 'individual worker connectivity' 'no validated eligible adapter list'
  fi

  run_forward 'HTTPS CONNECT' '
    . /run/chetor-secrets/credentials.env
    exec curl -q --noproxy "" -fsS --proxy https://localhost:21443 \
      --proxy-cacert /run/chetor-secrets/tls.crt \
      --proxy-user "$PROXY_USER:$PROXY_PASSWORD" \
      --connect-timeout 120 --max-time 180 https://example.com/ \
      -o /dev/null -w "HTTP_CODE=%{http_code} ELAPSED=%{time_total}s"
  '

  run_forward 'HTTP proxy' '
    . /run/chetor-secrets/credentials.env
    exec curl -q --noproxy "" -fsS --proxy http://127.0.0.1:21080 \
      --proxy-user "$PROXY_USER:$PROXY_PASSWORD" \
      --connect-timeout 120 --max-time 180 http://example.com/ \
      -o /dev/null -w "HTTP_CODE=%{http_code} ELAPSED=%{time_total}s"
  '

  run_forward 'SOCKS5 proxy' '
    . /run/chetor-secrets/credentials.env
    exec curl -q --noproxy "" -fsS --proxy socks5h://127.0.0.1:21080 \
      --proxy-user "$PROXY_USER:$PROXY_PASSWORD" \
      --connect-timeout 120 --max-time 180 https://example.com/ \
      -o /dev/null -w "HTTP_CODE=%{http_code} ELAPSED=%{time_total}s"
  '

  run_vless_client() {
    local mode="$1" output rc label
    if [[ "$mode" == valid ]]; then
      label='VLESS TLS'
      if output="$(podman exec --env SSL_CERT_FILE=/run/chetor-secrets/tls.crt "$CONTAINER" /bin/sh -ec '
        suffix=$1
        /usr/local/bin/xray run -config /workspace/config/vless-client.json \
          >"/tmp/${suffix}-valid.log" 2>&1 &
        client=$!
        pidfile="/tmp/${suffix}-valid.pid"
        printf "%s\\n" "$client" >"$pidfile"
        cleanup() {
          kill -TERM "$client" 2>/dev/null || true
          wait "$client" 2>/dev/null || true
          rm -f "$pidfile" "/tmp/${suffix}-valid.log"
        }
        trap cleanup EXIT
        trap 'exit 129' HUP
        trap 'exit 130' INT
        trap 'exit 143' TERM
        ready=0
        n=0
        while [ "$n" -lt 30 ]; do
          if grep -qi "0100007F:2B48 .* 0A" /proc/net/tcp; then ready=1; break; fi
          sleep 1
          n=$((n + 1))
        done
        [ "$ready" -eq 1 ] || { echo VLESS_LISTENER_NOT_READY; exit 75; }
        curl -q --noproxy "" -fsS --proxy socks5h://127.0.0.1:11080 \
          --connect-timeout 120 --max-time 180 https://example.com/ \
          -o /dev/null -w "HTTP_CODE=%{http_code} ELAPSED=%{time_total}s"
      ' sh "$RUN_SUFFIX" 2>&1)"; then
        code="$(sed -n 's/.*HTTP_CODE=\([0-9][0-9][0-9]\).*/\1/p' <<<"$output" | tail -n 1)"
        elapsed="$(sed -n 's/.*ELAPSED=\([^[:space:]]*\).*/\1/p' <<<"$output" | tail -n 1)"
        if [[ "$output" == *VLESS_LISTENER_NOT_READY* ]]; then
          report INCONCLUSIVE "$label" 'temporary SOCKS listener did not bind port 11080'
        elif [[ "$code" =~ ^[23][0-9][0-9]$ ]]; then
          report PASS "$label" "listener 127.0.0.1:11080; HTTP $code; elapsed ${elapsed:-unknown}s"
        else
          classify_forward_failure "$label" "$output"
        fi
      else
        rc=$?
        classify_forward_failure "$label" "exit=$rc $output"
      fi
    else
      label='VLESS invalid UUID rejection'
      if output="$(podman exec --env SSL_CERT_FILE=/run/chetor-secrets/tls.crt "$CONTAINER" /bin/sh -ec '
        suffix=$1
        . /run/chetor-secrets/credentials.env
        bad="/tmp/${suffix}-bad.json"
        sed "s/$VLESS_UUID/00000000-0000-0000-0000-000000000000/" \
          /workspace/config/vless-client.json >"$bad"
        /usr/local/bin/xray run -config "$bad" >"/tmp/${suffix}-bad.log" 2>&1 &
        client=$!
        pidfile="/tmp/${suffix}-bad.pid"
        printf "%s\\n" "$client" >"$pidfile"
        cleanup() {
          kill -TERM "$client" 2>/dev/null || true
          wait "$client" 2>/dev/null || true
          rm -f "$pidfile" "$bad" "/tmp/${suffix}-bad.log"
        }
        trap cleanup EXIT
        trap 'exit 129' HUP
        trap 'exit 130' INT
        trap 'exit 143' TERM
        ready=0
        n=0
        while [ "$n" -lt 30 ]; do
          if grep -qi "0100007F:2B48 .* 0A" /proc/net/tcp; then ready=1; break; fi
          sleep 1
          n=$((n + 1))
        done
        [ "$ready" -eq 1 ] || { echo VLESS_LISTENER_NOT_READY; exit 75; }
        curl -q --noproxy "" -fsS --proxy socks5h://127.0.0.1:11080 \
          --connect-timeout 30 --max-time 60 https://example.com/ -o /dev/null 2>&1
      ' sh "$RUN_SUFFIX" 2>&1)"; then
        report FAIL "$label" 'request succeeded with invalid UUID'
      else
        rc=$?
        if [[ "$output" == *VLESS_LISTENER_NOT_READY* ]]; then
          report INCONCLUSIVE "$label" 'temporary SOCKS listener did not bind port 11080'
        elif grep -Eiq 'invalid user|invalid uuid|authentication rejected|invalid.*credential' <<<"$output"; then
          report PASS "$label" 'explicit VLESS authentication rejection observed'
        elif grep -Eiq 'curl: \(28\)|timed out|timeout was reached' <<<"$output"; then
          report INCONCLUSIVE "$label" 'timeout; no explicit authentication rejection'
        elif grep -Eiq 'curl: \(60\)|certificate verify failed|SSL certificate problem|TLS' <<<"$output"; then
          report INCONCLUSIVE "$label" 'TLS failure before authentication decision'
        else
          report INCONCLUSIVE "$label" "connection failed (curl/exec status $rc); no explicit VLESS auth diagnostic"
        fi
      fi
    fi
  }

  run_vless_client valid

  auth_http_check() {
    local label="$1" proxy="$2" caarg="$3" userarg="$4" url="$5" output rc
    if output="$(podman exec "$CONTAINER" /bin/sh -ec \
      "curl -q --noproxy \"\" --silent --show-error --proxy '$proxy' $caarg $userarg -o /dev/null --connect-timeout 60 --max-time 120 -w 'HTTP_CODE=%{http_code}' '$url'" 2>&1)"; then
      classify_auth_failure "$label" http "$output"
    else
      rc=$?
      classify_auth_failure "$label" http "exit=$rc $output"
    fi
  }

  auth_socks_check() {
    local label="$1" userarg="$2" output rc
    if output="$(podman exec "$CONTAINER" /bin/sh -ec \
      "curl -q --noproxy \"\" --silent --show-error --proxy socks5h://127.0.0.1:21080 $userarg -o /dev/null --connect-timeout 60 --max-time 120 -w 'HTTP_CODE=%{http_code}' 'https://example.com/'" 2>&1)"; then
      classify_auth_failure "$label" socks "$output"
    else
      rc=$?
      classify_auth_failure "$label" socks "exit=$rc $output"
    fi
  }

  auth_http_check 'HTTP missing credentials' 'http://127.0.0.1:21080' '' '' 'http://example.com/'
  auth_http_check 'HTTP invalid credentials' 'http://127.0.0.1:21080' '' '--proxy-user acceptance:invalid-password' 'http://example.com/'
  auth_socks_check 'SOCKS5 missing credentials' ''
  auth_socks_check 'SOCKS5 invalid credentials' '--proxy-user acceptance:invalid-password'
  auth_http_check 'HTTPS CONNECT missing credentials' 'https://localhost:21443' '--proxy-cacert /run/chetor-secrets/tls.crt' '' 'https://example.com/'
  auth_http_check 'HTTPS CONNECT invalid credentials' 'https://localhost:21443' '--proxy-cacert /run/chetor-secrets/tls.crt' '--proxy-user acceptance:invalid-password' 'https://example.com/'

  run_vless_client invalid
fi

if (( SAFETY_OK == 0 )); then
  report SKIPPED 'individual eligible-worker adapter probes' 'isolation checks failed'
  report SKIPPED 'authentication rejection probes' 'isolation checks failed'
fi

exit 0
