#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
mkdir -p "$fixture/home" "$fixture/context/src" "$fixture/context/resources/default-workers" "$fixture/context/web"
touch "$fixture/context/Containerfile"
printf '[package]\nname = "chetor"\n' > "$fixture/context/Cargo.toml"
touch "$fixture/context/Cargo.lock" "$fixture/context/src/main.rs" "$fixture/context/resources/default-workers/builtin.json" "$fixture/context/web/index.html"
export HOME="$fixture/home" CHETOR_ENABLE_UNVERIFIED_INSTALL=1 CHETOR_TUI_FORCE_PLAIN=1
# shellcheck source=../install.sh
source "$repo/install.sh"

TUI_CALLS=$fixture/calls
: > "$TUI_CALLS"
installer_detect_runtime() { INSTALLER_DETECTED_RUNTIME=podman-rootless; INSTALLER_DETECTED_PRIVILEGE=rootless; }
installer_test_connectivity() {
    printf 'connect <%s> <%s>\n' "$1" "$2" >> "$TUI_CALLS"
    if [[ ${FAIL_TUI_CONNECTIVITY:-0} == 1 || (${FAIL_TUI_CONNECTIVITY:-0} == first && ! -e $fixture/failed-once) ]]; then touch "$fixture/failed-once"; INSTALLER_CONNECTIVITY_ERROR='Connection timed out using the selected route.'; return 28; fi
    if [[ ${FAIL_TUI_CONNECTIVITY:-0} == 403 ]]; then INSTALLER_CONNECTIVITY_ERROR='Upstream returned HTTP 403.'; return 1; fi
    return 0
}
installer_acquire() {
    printf 'acquire <%s> <%s> <%s> <%s> <%s>\n' "$1" "$2" "$3" "$4" "$5" >> "$TUI_CALLS"
    if [[ ${FAIL_TUI_ACQUIRE:-0} == 1 ]]; then installer_event ERROR 'Fixture image pull failed.'; return 1; fi
}
acquire_registry_digest() { [[ $1 == direct || $1 == http://127.0.0.1:10808 ]]; [[ $2 == ghcr.io/ousioo/chetor:0.1.0-alpha.26 ]]; REPLY="sha256:$(printf '%064d' 0)"; }
installer_verify_release_image() { [[ $3 == 0.1.0-alpha.26 ]]; }
installer_install() {
    [[ $# == 8 && $6 == 'wizard-secret-123' && $7 == now && $8 == chetor ]] || return 1
    printf 'install <%s> <%s> <%s> <%s> <%s> <%s> <%s>\n' "$1" "$2" "$3" "$4" "$5" "$7" "$8" >> "$TUI_CALLS"
    if [[ ${FAIL_TUI_INSTALL:-0} == 1 ]]; then installer_event ERROR 'Fixture management health check failed.'; return 1; fi
}
installer_install_preflight() {
    printf 'preflight <%s> <%s> <%s> <%s>\n' "$1" "$2" "$3" "$4" >> "$TUI_CALLS"
    if [[ ${FAIL_TUI_PREFLIGHT:-0} == 1 ]]; then INSTALLER_PREFLIGHT_ERROR='Management port 28780 is already in use.'; return 4; fi
}
installer_update() { printf 'update <%s> <%s> <%s>\n' "$1" "$2" "$3" >> "$TUI_CALLS"; [[ ${FAIL_TUI_UPDATE:-0} == 0 ]]; }
installer_rollback() { printf 'rollback <%s> <%s> <%s>\n' "$1" "$2" "$3" >> "$TUI_CALLS"; }
installer_doctor() { printf 'fixture diagnostics\n'; printf 'doctor\n' >> "$TUI_CALLS"; }
installer_uninstall() { printf 'uninstall <%s> <%s> <%s> <%s>\n' "$1" "$2" "$3" "$4" >> "$TUI_CALLS"; }

cat > "$fixture/input" <<EOF
1
1
1
wizard-secret-123
wizard-secret-123
yes
2
EOF
main --wizard < "$fixture/input" > "$fixture/output" 2>&1
grep -q '1/3 Connectivity' "$fixture/output"
grep -q '3/3 Review and install' "$fixture/output"
grep -q 'Installation credentials' "$fixture/output"
grep -q '127.0.0.1:28780' "$fixture/output"
grep -q '^connect <direct> <https://ghcr.io/v2/>$' "$TUI_CALLS"
grep -q '^acquire <registry> <podman-rootless> <direct> <ghcr.io/ousioo/chetor@sha256:' "$TUI_CALLS"
grep -q '^preflight <podman-rootless> <chetor> <.*/.local/share/chetor> <28780>$' "$TUI_CALLS"
grep -q '^install <ghcr.io/ousioo/chetor@sha256:' "$TUI_CALLS"
! grep -F 'wizard-secret-123' "$fixture/output" >/dev/null
grep -q 'Installation complete' "$fixture/output"
grep -q 'Management URL: http://127.0.0.1:28780/' "$fixture/output"
grep -q 'Administrator: admin' "$fixture/output"

: > "$TUI_CALLS"
export FAIL_TUI_ACQUIRE=1
if CHETOR_ENABLE_UNVERIFIED_INSTALL=1 main --wizard < "$fixture/input" > "$fixture/acquisition-failure-output" 2>&1; then exit 1; else [[ $? == 1 ]]; fi
unset FAIL_TUI_ACQUIRE
grep -q 'Image acquisition failed' "$fixture/acquisition-failure-output"
grep -q 'Fixture image pull failed.' "$fixture/acquisition-failure-output"
! grep -q '^install ' "$TUI_CALLS"

: > "$TUI_CALLS"
export FAIL_TUI_INSTALL=1
if CHETOR_ENABLE_UNVERIFIED_INSTALL=1 main --wizard < "$fixture/input" > "$fixture/install-failure-output" 2>&1; then exit 1; else [[ $? == 1 ]]; fi
unset FAIL_TUI_INSTALL
grep -q 'Installation failed' "$fixture/install-failure-output"
grep -q 'Fixture management health check failed.' "$fixture/install-failure-output"


 : > "$TUI_CALLS"
export FAIL_TUI_CONNECTIVITY=first
printf '1\n2\n\n\n1\n1\n1\n2\n' > "$fixture/proxy-retry-input"
if CHETOR_ENABLE_UNVERIFIED_INSTALL=0 main --wizard < "$fixture/proxy-retry-input" > "$fixture/proxy-retry-output" 2>&1; then exit 1; else [[ $? == 4 ]]; fi
unset FAIL_TUI_CONNECTIVITY
grep -q 'Enter proxy host. Press Enter to use 127.0.0.1.' "$fixture/proxy-retry-output"
grep -q 'Enter proxy port. Press Enter to use 10808.' "$fixture/proxy-retry-output"
grep -q 'Source: https://ghcr.io/v2/' "$fixture/proxy-retry-output"
grep -q 'Connection timed out using the selected route.' "$fixture/proxy-retry-output"
[[ $(grep -c '^connect <http://127.0.0.1:10808> <https://ghcr.io/v2/>$' "$TUI_CALLS") == 2 ]]
grep -q '^acquire <registry> <podman-rootless> <http://127.0.0.1:10808> <ghcr.io/ousioo/chetor@sha256:' "$TUI_CALLS"

: > "$TUI_CALLS"
export FAIL_TUI_CONNECTIVITY=1
printf '1\n2\n127.0.0.1\n10808\n1\n2\n1\n2\n2\n' > "$fixture/proxy-back-input"
main --wizard < "$fixture/proxy-back-input" > "$fixture/proxy-back-output" 2>&1
unset FAIL_TUI_CONNECTIVITY
grep -q 'https://ghcr.io/v2/' "$fixture/proxy-back-output"
[[ $(grep -c '^connect ' "$TUI_CALLS") == 2 ]]
grep -q '^connect <direct> <https://ghcr.io/v2/>$' "$TUI_CALLS"
! grep -q '^acquire ' "$TUI_CALLS"

: > "$TUI_CALLS"
export FAIL_TUI_CONNECTIVITY=403
printf '1\n1\n2\n2\n' > "$fixture/http-403-input"
main --wizard < "$fixture/http-403-input" > "$fixture/http-403-output" 2>&1
unset FAIL_TUI_CONNECTIVITY
grep -q 'Source: https://ghcr.io/v2/' "$fixture/http-403-output"
grep -q 'Upstream returned HTTP 403.' "$fixture/http-403-output"
[[ $(grep -c '^connect ' "$TUI_CALLS") == 1 ]]
! grep -q '^acquire ' "$TUI_CALLS"

: > "$TUI_CALLS"
export FAIL_TUI_PREFLIGHT=1
printf '1\n1\n1\n3\n' > "$fixture/preflight-fail-input"
if main --wizard < "$fixture/preflight-fail-input" > "$fixture/preflight-fail-output" 2>&1; then exit 1; else [[ $? == 4 ]]; fi
unset FAIL_TUI_PREFLIGHT
grep -q 'Management port 28780 is already in use' "$fixture/preflight-fail-output"
grep -q '^preflight <podman-rootless> <chetor>' "$TUI_CALLS"
grep -q '^acquire <registry> <podman-rootless>' "$TUI_CALLS"
! grep -q '^install ' "$TUI_CALLS"
grep -q 'Installation refused' "$fixture/preflight-fail-output"

: > "$TUI_CALLS"
printf '1\n2\nftp://bad\n10808\n1\nb\n6\n' > "$fixture/proxy-invalid-input"
main --wizard < "$fixture/proxy-invalid-input" > "$fixture/proxy-invalid-output" 2>&1
grep -q 'Enter a valid address and port' "$fixture/proxy-invalid-output"
! grep -q '^connect ' "$TUI_CALLS"

: > "$TUI_CALLS"
printf '1\n1\n1\n3\n' > "$fixture/gated-input"
if CHETOR_ENABLE_UNVERIFIED_INSTALL=0 main --wizard < "$fixture/gated-input" > "$fixture/gated-output" 2>&1; then :; else [[ $? == 4 ]]; fi
grep -q 'Image ready; installation gated' "$fixture/gated-output"
grep -q 'Installation refused' "$fixture/gated-output"
grep -q '^acquire <registry> <podman-rootless>' "$TUI_CALLS"
! grep -q '^preflight ' "$TUI_CALLS"
! grep -q '^install ' "$TUI_CALLS"

(
    mkdir -p "$fixture/standalone" "$fixture/tmp"
    export TMPDIR="$fixture/tmp" CHETOR_ENABLE_UNVERIFIED_INSTALL=0
    TUI_VERSION=unknown
    tui_container_root() { printf '%s\n' "$fixture/standalone"; }
    : > "$TUI_CALLS"
    printf '1\n1\n1\n3\n' > "$fixture/public-source-input"
    if main --wizard < "$fixture/public-source-input" > "$fixture/public-source-output" 2>&1; then exit 1; else [[ $? == 4 ]]; fi
    grep -q '^acquire <registry> <podman-rootless> <direct> <ghcr.io/ousioo/chetor@sha256:' "$TUI_CALLS"
    ! grep -q '^git-source ' "$TUI_CALLS"
    grep -q 'Image ready; installation gated' "$fixture/public-source-output"
    ! grep -q '^preflight ' "$TUI_CALLS"
    ! grep -q '^install ' "$TUI_CALLS"
[[ -z $(find "$fixture/tmp" -mindepth 1 -print -quit) ]]
)

printf '1\nb\n2\n' | main --wizard > "$fixture/back-output" 2>&1
printf 'q\n' | main --wizard >/dev/null 2>&1

TUI_INTERACTIVE=no
expected_logo=('  ██████████  ' '████          ' '██    ██████  ' '██  ██  ██    ' '██    ██████  ' '████          ' '  ██████████  ')
for row in 0 1 2 3 4 5 6; do
    tui_logo_row "$row"
    [[ $TUI_LOGO_ROW == "${expected_logo[row]}" ]]
done

printf '\033[B\n' > "$fixture/keys"
exec 3<"$fixture/keys"
TUI_INTERACTIVE=yes CHETOR_TUI_KEY_FD=3 COLUMNS=18 TERM=dumb
tui_choose 'Keyboard fixture' 'First' 'Second' > "$fixture/keys-output"
[[ $TUI_SELECTED == 1 && $TUI_CHOICE == Second ]]
exec 3<&-
TUI_INTERACTIVE=yes TERM=xterm tui_color 141
[[ $TUI_COLOR_CODE == $'\033[38;5;141m' ]]

installer_valid_cpus 2
! installer_valid_cpus 0
installer_valid_memory 128m
! installer_valid_memory 64m
python3 "$repo/tests/install-tui-pty.test.py"
printf 'installer TUI fixture checks passed\n'
