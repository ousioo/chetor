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
  pull) printf 'Copying blob sha256:fixture 1.2 MiB / 4.0 MiB\n' >&2; [[ ${FAIL_PULL:-0} == 0 ]] || exit 1; printf '%s' "${@: -1}" > "$TEST_FIXTURE/pulled";;
  image)
    case ${2:-} in
      exists)
        printf 'podman image exists %s\n' "${3:-}" >> "$TEST_FIXTURE/calls"
        if [[ ${TEST_CACHED_REFERENCE:-} == ${3:-} && ${TEST_IMAGE_REPOTAGS:-[]} == null &&
              ${TEST_IMAGE_REPODIGESTS:-} == ${3:-} ]]; then exit 0; fi
        if [[ -f $TEST_FIXTURE/pulled && $(cat "$TEST_FIXTURE/pulled") == ${3:-} ]]; then exit 0; fi
        exit 1;;
      inspect)
        if [[ ${3:-} == --format && ${4:-} == *org.opencontainers.image.version* ]]; then printf '%s\n' "${TEST_IMAGE_VERSION:-0.1.0-alpha.26}"
        elif [[ ${3:-} == --format ]]; then
          if [[ -n ${TEST_CACHED_REFERENCE:-} ]]; then printf '["%s"]\n' "$TEST_CACHED_REFERENCE"
          elif [[ -f $TEST_FIXTURE/pulled ]]; then printf '["%s"]\n' "$(cat "$TEST_FIXTURE/pulled")"
          else printf '[]\n'; fi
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

acquire_output() {
    local proxy=$1; shift
    [[ $proxy == direct || $proxy == http://proxy.example:8080 ]]
    if [[ "$*" == *'https://ghcr.io/token'* ]]; then
        printf '{"token":"fixturetoken123"}\n200'
    elif [[ "$*" == *'/manifests/0.1.0-alpha.26'* ]]; then
        local config_file=''
        while (( $# )); do if [[ $1 == --config ]]; then config_file=$2; shift; fi; shift; done
        [[ -f $config_file ]] && grep -q 'Bearer fixturetoken123' "$config_file"
        printf 'HTTP/2 200\r\nDocker-Content-Digest: sha256:%064d\r\n\r\n%s' 0 "${TEST_MANIFEST_STATUS:-200}"
    else return 1; fi
}
acquire_registry_digest direct ghcr.io/ousioo/chetor:0.1.0-alpha.26
[[ $REPLY == "sha256:$(printf '%064d' 0)" ]]
[[ -z $(find "$fixture/tmp" -name 'chetor-ghcr-auth.*' -print -quit) ]]
if acquire_registry_digest direct ghcr.io/ousioo/chetor:alpha >/dev/null 2>&1; then exit 1; fi
if TEST_MANIFEST_STATUS=403 acquire_registry_digest direct ghcr.io/ousioo/chetor:0.1.0-alpha.26 >/dev/null 2>&1; then exit 1; fi
[[ $INSTALLER_CONNECTIVITY_ERROR == 'Cannot verify the public GHCR 0.1.0-alpha.26 manifest digest (HTTP 403).' ]]
unset -f acquire_output
cached_source="ghcr.io/ousioo/chetor@sha256:$(printf '%064d' 0)"
TEST_CACHED_REFERENCE=$cached_source TEST_IMAGE_REPOTAGS=null TEST_IMAGE_REPODIGESTS=$cached_source \
  installer_verify_release_image podman "$cached_source" 0.1.0-alpha.26
if TEST_CACHED_REFERENCE=$cached_source TEST_IMAGE_REPOTAGS=null TEST_IMAGE_REPODIGESTS=$cached_source \
  TEST_IMAGE_VERSION=0.1.0-alpha.24 installer_verify_release_image podman "$cached_source" 0.1.0-alpha.26; then exit 1; fi

cached_source="ghcr.io/ousioo/chetor@$expected"
before=$(grep -c '^podman pull ' "$fixture/calls" || true)
# Match Podman's digest-only inspect shape: RepoTags=null, RepoDigests has the
# immutable repository reference, and the version label is checked separately.
TEST_CACHED_REFERENCE=$cached_source TEST_IMAGE_REPOTAGS=null TEST_IMAGE_REPODIGESTS=$cached_source \
  acquire_image registry podman-rootless direct "$cached_source" "$expected" >"$fixture/cache-output"
after=$(grep -c '^podman pull ' "$fixture/calls" || true)
[[ $after == "$before" ]]
grep -q 'Reusing locally cached image with matching digest and version.' "$fixture/cache-output"
if TEST_CACHED_REFERENCE=$cached_source TEST_IMAGE_REPOTAGS=null TEST_IMAGE_REPODIGESTS=$cached_source \
  TEST_IMAGE_VERSION=0.1.0-alpha.24 acquire_image registry podman-rootless direct "$cached_source" "$expected" >/dev/null 2>&1; then exit 1; fi
after_mismatch=$(grep -c '^podman pull ' "$fixture/calls" || true)
[[ $after_mismatch == "$before" ]]
other_digest="ghcr.io/ousioo/chetor@sha256:$(printf '%064d' 2)"
TEST_CACHED_REFERENCE=$other_digest TEST_IMAGE_REPOTAGS=null TEST_IMAGE_REPODIGESTS=$other_digest \
  acquire_image registry podman-rootless direct "$cached_source" "$expected" >/dev/null
after_wrong_digest=$(grep -c '^podman pull ' "$fixture/calls" || true)
[[ $after_wrong_digest == $((before + 1)) ]]
if TEST_CACHED_REFERENCE=$cached_source installer_release_image_cached podman "$cached_source" "sha256:$(printf '%064d' 1)" 0.1.0-alpha.26; then exit 1; fi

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

mkdir -p "$fixture/git-source/src" "$fixture/git-source/web" "$fixture/git-source/scripts"
git -C "$fixture/git-source" init -q --initial-branch=main
git -C "$fixture/git-source" config user.name Fixture
git -C "$fixture/git-source" config user.email fixture@example.invalid
printf 'FROM scratch\n' > "$fixture/git-source/Containerfile"
printf '[package]\nname="fixture"\n' > "$fixture/git-source/Cargo.lock"
printf 'fn main() {}\n' > "$fixture/git-source/src/main.rs"
printf '<html></html>\n' > "$fixture/git-source/web/index.html"
printf '#!/usr/bin/env python3\nraise SystemExit(0)\n' > "$fixture/git-source/scripts/check-installer-bundle.py"
printf '#!/usr/bin/env bash\n' > "$fixture/git-source/install.sh"
git -C "$fixture/git-source" add .
git -C "$fixture/git-source" commit -qm fixture
fixture_commit=$(git -C "$fixture/git-source" rev-parse HEAD)
acquire_output() {
    [[ $1 == http://proxy.example:8080 ]]
    [[ ${GIT_CONFIG_NOSYSTEM:-} == 1 && ${GIT_CONFIG_GLOBAL:-} == /dev/null && ${GIT_TERMINAL_PROMPT:-} == 0 ]]
    printf '%s\trefs/heads/main\n' "$fixture_commit"
}
acquire_command() {
    [[ $1 == http://proxy.example:8080 ]]
    [[ ${GIT_CONFIG_NOSYSTEM:-} == 1 && ${GIT_CONFIG_GLOBAL:-} == /dev/null && ${GIT_TERMINAL_PROMPT:-} == 0 ]]
    shift
    local destination=${*: -1}
    git clone --quiet --depth 1 "$fixture/git-source" "$destination" >/dev/null 2>&1
    git -C "$destination" remote set-url origin https://github.com/ousioo/chetor.git
}
acquire_git_source http://proxy.example:8080 "$fixture/source-verified"
[[ $INSTALLER_SOURCE_COMMIT == "$fixture_commit" && -f $fixture/source-verified/Containerfile ]]
acquire_output() { printf '%040d\trefs/heads/main\n' 0; }
if acquire_git_source direct "$fixture/source-tampered" >/dev/null 2>&1; then exit 1; fi
[[ ! -e $fixture/source-tampered ]]
unset -f acquire_output acquire_command
printf 'installer acquisition checks passed\n'
