#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
export TEST_FIXTURE=$fixture
mkdir "$fixture/bin" "$fixture/context" "$fixture/tmp"
touch "$fixture/context/Containerfile"
export TMPDIR="$fixture/tmp"
cat > "$fixture/bin/curl" <<'MOCK'
#!/usr/bin/env bash
printf 'curl' >> "$TEST_FIXTURE/calls"
printf ' <%s>' "$@" >> "$TEST_FIXTURE/calls"
printf '\n' >> "$TEST_FIXTURE/calls"
[[ ${FAIL_CURL:-0} == 0 ]] || exit 1
authenticated=no
while (( $# )); do
  if [[ $1 == --config ]]; then
    [[ -f $2 ]] && grep -q 'proxy-user' "$2" && authenticated=yes
    shift
  fi
  shift
done
if [[ ${TEST_HTTP_STATUS:-200} == 407 && $authenticated == yes ]]; then printf '200'; else printf '%s' "${TEST_HTTP_STATUS:-200}"; fi
MOCK
cat > "$fixture/bin/podman" <<'MOCK'
#!/usr/bin/env bash
proxy_marker=none
if [[ ${HTTPS_PROXY:-} == *'@'* ]]; then proxy_marker=authenticated
elif [[ -n ${HTTPS_PROXY:-} ]]; then proxy_marker=$HTTPS_PROXY; fi
printf 'podman %s %s\n' "${1:-}" "$proxy_marker" >> "$TEST_FIXTURE/calls"
case ${1:-} in
  info) printf 'true\n';;
  pull) [[ ${FAIL_PULL:-0} == 0 ]] || exit 1;;
  image)
    case ${2:-} in
      inspect)
        if [[ ${3:-} == --format ]]; then printf '["%s"]\n' "$TEST_REFERENCE"
        elif [[ ${3:-} == localhost/* && ! -f $TEST_FIXTURE/tagged ]]; then exit 1; fi;;
      tag) touch "$TEST_FIXTURE/tagged";;
      rm) :;;
    esac;;
  load) :;;
  build)
    http_marker=none; https_marker=none
    [[ ${HTTP_PROXY:-} == *'@'* ]] && http_marker=authenticated
    [[ ${HTTPS_PROXY:-} == *'@'* ]] && https_marker=authenticated
    proxy_route=direct; [[ ${HTTPS_PROXY:-} == *host.containers.internal* ]] && proxy_route=host-loopback
    network=no; [[ " $* " == *"--network slirp4netns:allow_host_loopback=true"* ]] && network=slirp-loopback
    nocache=no; [[ " $* " == *"--no-cache"* ]] && nocache=yes
    printf 'build-env <%s> <%s> <%s> <%s> <%s>\n' "$http_marker" "$https_marker" "$proxy_route" "$network" "$nocache" >> "$TEST_FIXTURE/build-env"
    [[ ${FAIL_BUILD:-0} == 0 ]] || exit 1
    while (( $# )); do if [[ $1 == --iidfile ]]; then printf 'sha256:%064d\n' 0 > "$2"; break; fi; shift; done;;
  *) exit 1;;
esac
MOCK
chmod +x "$fixture/bin/curl" "$fixture/bin/podman"
export PATH="$fixture/bin:$PATH"
export TEST_REFERENCE="registry.example/chetor@sha256:$(printf '%064d' 0)"
expected="sha256:$(printf '%064d' 0)"
source "$repo/install.sh"
acquire_read_proxy_credentials() { ACQUIRE_PROXY_USER='proxy user'; ACQUIRE_PROXY_PASS='p@ss:word'; }

acquire_image registry podman-rootless direct "$TEST_REFERENCE" "$expected" >/dev/null
TEST_HTTP_STATUS=401 acquire_image registry podman-rootless direct "$TEST_REFERENCE" "$expected" >/dev/null
acquire_image registry podman-rootless http://proxy.example:8080 "$TEST_REFERENCE" "$expected" >/dev/null
acquire_image registry podman-rootless https://proxy.example:8443 "$TEST_REFERENCE" "$expected" >/dev/null
acquire_image registry podman-rootless socks5h://proxy.example:1080 "$TEST_REFERENCE" "$expected" >/dev/null
grep -q 'podman pull socks5://proxy.example:1080' "$fixture/calls"

TEST_HTTP_STATUS=407 acquire_image registry podman-rootless http://proxy.example:8080 "$TEST_REFERENCE" "$expected" >/dev/null
grep -q 'podman pull authenticated' "$fixture/calls"
acquire_image registry podman-rootless socks5h://proxy.example:1080 "$TEST_REFERENCE" "$expected" --proxy-auth >/dev/null
grep -q 'podman pull authenticated' "$fixture/calls"

if FAIL_CURL=1 acquire_image registry podman-rootless direct "$TEST_REFERENCE" "$expected" >/dev/null 2>&1; then exit 1; fi
if TEST_HTTP_STATUS=403 acquire_image registry podman-rootless direct "$TEST_REFERENCE" "$expected" >/dev/null 2>&1; then exit 1; fi
if acquire_image registry podman-rootless direct "$TEST_REFERENCE" "sha256:$(printf '%064d' 1)" >/dev/null 2>&1; then exit 1; fi
if acquire_image registry docker-rootless direct "$TEST_REFERENCE" "$expected" >/dev/null 2>&1; then exit 1; fi

printf 'synthetic archive' > "$fixture/image.tar"
hash=$(sha256sum "$fixture/image.tar"); hash=${hash%% *}
acquire_image archive podman-rootless offline "$fixture/image.tar" "$hash" >/dev/null
if acquire_image archive podman-rootless offline "$fixture/image.tar" "$(printf '%064d' 1)" >/dev/null 2>&1; then exit 1; fi

rm -f -- "$fixture/tagged"
acquire_image build podman-rootless direct "$fixture/context" localhost/chetor:direct >/dev/null
rm -f -- "$fixture/tagged"
acquire_image build podman-rootless http://proxy.example:8080 "$fixture/context" localhost/chetor:http --proxy-auth >/dev/null
rm -f -- "$fixture/tagged"
acquire_image build podman-rootless https://proxy.example:8443 "$fixture/context" localhost/chetor:https --proxy-auth >/dev/null
grep -q 'build-env <authenticated> <authenticated> <direct> <slirp-loopback> <no>' "$fixture/build-env"
rm -f -- "$fixture/tagged"
CHETOR_BUILD_NO_CACHE=1 acquire_image build podman-rootless http://127.0.0.1:10808 "$fixture/context" localhost/chetor:loopback --proxy-auth >/dev/null
grep -q 'build-env <authenticated> <authenticated> <host-loopback> <slirp-loopback> <yes>' "$fixture/build-env"
! grep -R -F 'p@ss:word' "$fixture" >/dev/null

rm -f -- "$fixture/tagged"
before=$(grep -c '^podman build ' "$fixture/calls" || true)
if FAIL_BUILD=1 acquire_image build podman-rootless http://proxy.example:8080 "$fixture/context" localhost/chetor:failed --proxy-auth >/dev/null 2>&1; then exit 1; fi
after=$(grep -c '^podman build ' "$fixture/calls" || true)
[[ $((after - before)) == 3 ]]
[[ -z $(find "$fixture/tmp" -mindepth 1 -print -quit) ]]

before=$(grep -c '^podman pull ' "$fixture/calls" || true)
if FAIL_PULL=1 acquire_image registry podman-rootless direct "$TEST_REFERENCE" "$expected" >/dev/null 2>&1; then exit 1; fi
after=$(grep -c '^podman pull ' "$fixture/calls" || true)
[[ $((after - before)) == 3 ]]
printf 'installer acquisition checks passed\n'
