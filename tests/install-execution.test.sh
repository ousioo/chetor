#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
export TEST_FIXTURE=$fixture
mkdir -p "$fixture/bin" "$fixture/home/.config/containers/systemd"
cat > "$fixture/bin/podman" <<'MOCK'
#!/usr/bin/env bash
printf 'podman' >> "$TEST_FIXTURE/calls"
printf ' <%s>' "$@" >> "$TEST_FIXTURE/calls"
printf '\n' >> "$TEST_FIXTURE/calls"
case ${1:-} in
  info) printf 'true\n';;
  container) [[ ${EXISTING_CONTAINER:-0} != 0 ]];;
  inspect)
    case ${2:-} in
      --format)
        if [[ ${3:-} == *Mounts* ]]; then printf '%s/config\n' "$MOCK_STORAGE"
        elif [[ ${3:-} == *Image* ]]; then
          case $(cat "$TEST_FIXTURE/current-image") in
            localhost/chetor:test|sha256:$(printf '%064d' 0)) printf 'sha256:%064d\n' 0;;
            localhost/chetor:new|sha256:$(printf '%064d' 1)) printf 'sha256:%064d\n' 1;;
            *) cat "$TEST_FIXTURE/current-image";;
          esac
        else printf 'true\n'; fi
        ;;
      *) printf '[]\n';;
    esac
    ;;
  image) [[ ${2:-} == exists ]];;
  run)
    [[ ${FAIL_CREDS:-0} == 0 ]] || [[ " $* " != *' set-web-credentials '* ]] || exit 1
    [[ ${FAIL_UPDATE:-0} == 0 || ${*: -1} != localhost/chetor:new ]] || exit 1
    if [[ " $* " == *' --name '* ]]; then printf '%s\n' "${*: -1}" > "$TEST_FIXTURE/current-image"; fi
    ;;
  stop) [[ ${FAIL_STOP:-0} == 0 ]];;
  start|rm) :;;
  *) exit 1;;
esac
MOCK
cat > "$fixture/bin/systemctl" <<'MOCK'
#!/usr/bin/env bash
printf 'systemctl' >> "$TEST_FIXTURE/calls"
printf ' <%s>' "$@" >> "$TEST_FIXTURE/calls"
printf '\n' >> "$TEST_FIXTURE/calls"
[[ ${FAIL_ENABLE:-0} == 0 || " $* " != *' enable --now '* ]]
MOCK
cat > "$fixture/bin/ss" <<'MOCK'
#!/usr/bin/env bash
[[ ${PORT_OCCUPIED:-0} == 0 ]] || printf 'LISTEN 0 128 127.0.0.1:28780 0.0.0.0:*\n'
MOCK
cat > "$fixture/bin/curl" <<'MOCK'
#!/usr/bin/env bash
exit "${FAIL_HEALTH:-0}"
MOCK
chmod +x "$fixture/bin/"*
export PATH="$fixture/bin:$PATH" HOME="$fixture/home" XDG_CONFIG_HOME="$fixture/home/.config"
source "$repo/install.sh"
export CHETOR_ENABLE_UNVERIFIED_INSTALL=1 CHETOR_ENABLE_UNVERIFIED_OPERATIONS=1
installer_install_preflight podman-rootless chetor "$fixture/preflight-storage" 28780
if EXISTING_CONTAINER=1 installer_install_preflight podman-rootless chetor "$fixture/preflight-storage" 28780; then exit 1; fi
[[ $INSTALLER_PREFLIGHT_ERROR == *'Existing container'* ]]
if PORT_OCCUPIED=1 installer_install_preflight podman-rootless chetor "$fixture/preflight-storage" 28780; then exit 1; fi
[[ $INSTALLER_PREFLIGHT_ERROR == 'Management port 28780 is already in use.' ]]

printf 'secret-password\ny\nsecret-password\n' | "$repo/install.sh" --install localhost/chetor:test podman-rootless 28780 "$fixture/manual" owner now >/dev/null
grep -q -- '--userns=keep-id:uid=1000,gid=1000' "$fixture/calls"
grep -q -- '--pull=never' "$fixture/calls"
grep -q '<-p> <127.0.0.1:28780:28780>' "$fixture/calls"
[[ -d $fixture/manual/config && -d $fixture/manual/data ]]
printf 'y\nsecret-password\n' | install_container localhost/chetor:test podman-rootless 28789 "$fixture/fixed-defaults" admin secret-password now chetor >/dev/null
grep -q '^name=chetor$' "$fixture/fixed-defaults/.chetor-install"

: > "$fixture/calls"
printf 'y\nsecret-password\n' | install_container localhost/chetor:test podman-rootless 28781 "$fixture/manual-only" owner secret-password manual >/dev/null
grep -q 'podman <stop> <chetor-manual-only>' "$fixture/calls"

if printf 'y\nsecret-password\n' | FAIL_STOP=1 install_container localhost/chetor:test podman-rootless 28787 "$fixture/manual-failure" owner secret-password manual >/dev/null 2>&1; then exit 1; fi
[[ ! -e $fixture/manual-failure ]]

: > "$fixture/calls"
printf 'y\nsecret-password\n' | install_container localhost/chetor:test podman-rootless 28782 "$fixture/boot" owner secret-password boot >/dev/null
grep -q '^UserNS=keep-id:uid=1000,gid=1000$' "$fixture/home/.config/containers/systemd/chetor.container"
grep -q '^Pull=never$' "$fixture/home/.config/containers/systemd/chetor.container"
grep -q 'systemctl <--user> <enable> <--now> <chetor.service>' "$fixture/calls"

rm -f -- "$fixture/home/.config/containers/systemd/chetor.container"
: > "$fixture/calls"
if printf 'y\nsecret-password\n' | FAIL_ENABLE=1 install_container localhost/chetor:test podman-rootless 28786 "$fixture/boot-failure" owner secret-password boot >/dev/null 2>&1; then exit 1; fi
[[ ! -e $fixture/boot-failure && ! -e $fixture/home/.config/containers/systemd/chetor.container ]]
grep -q 'podman <rm> <-f> <chetor-boot-failure>' "$fixture/calls"

if printf 'y\nsecret-password\n' | FAIL_CREDS=1 install_container localhost/chetor:test podman-rootless 28783 "$fixture/failure" owner secret-password now >/dev/null 2>&1; then exit 1; fi
[[ ! -e $fixture/failure ]]
! grep -q 'podman <rm> <-f> <chetor-failure>' "$fixture/calls"

if install_container localhost/chetor:test docker-rootless 28784 "$fixture/rejected" owner secret-password now >/dev/null 2>&1; then exit 1; fi
[[ ! -e $fixture/rejected ]]
if CHETOR_ENABLE_UNVERIFIED_INSTALL=0 install_container localhost/chetor:test podman-rootless 28785 "$fixture/disabled" owner secret-password now >/dev/null 2>&1; then exit 1; fi
[[ ! -e $fixture/disabled ]]

export MOCK_STORAGE="$fixture/manual"
if printf 'y\n' | FAIL_UPDATE=1 installer_update localhost/chetor:new podman-rootless chetor-manual >/dev/null 2>&1; then exit 1; fi
[[ -d $fixture/manual/config && -d $fixture/manual/data ]]
grep -q '^image=localhost/chetor:test$' "$fixture/manual/.chetor-install"
if printf 'y\n' | FAIL_HEALTH=1 installer_update localhost/chetor:new podman-rootless chetor-manual >/dev/null 2>&1; then exit 1; fi
grep -q '^image=localhost/chetor:test$' "$fixture/manual/.chetor-install"
printf 'y\n' | installer_update localhost/chetor:new podman-rootless chetor-manual >/dev/null
grep -q '^image=localhost/chetor:new$' "$fixture/manual/.chetor-install"
printf 'y\n' | installer_rollback podman-rootless chetor-manual "$fixture/manual" >/dev/null
grep -Eq '^image=sha256:[a-f0-9]{64}$' "$fixture/manual/.chetor-install"
grep -q "^previous_image=sha256:$(printf '%064d' 1)$" "$fixture/manual/.chetor-install"
if printf 'n\n' | installer_uninstall podman-rootless chetor-manual "$fixture/manual" '' >/dev/null 2>&1; then exit 1; fi
[[ -d $fixture/manual/config && -d $fixture/manual/data ]]
printf 'y\n' | installer_uninstall podman-rootless chetor-manual "$fixture/manual" '' >/dev/null
[[ -d $fixture/manual/config && -d $fixture/manual/data ]]
printf 'installer execution checks passed\n'
