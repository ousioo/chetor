#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
python3 "$repo/scripts/check-installer-bundle.py"
python3 "$repo/tests/github-actions-workflow.test.py"
python3 "$repo/tests/resolve-upstream-dependencies.test.py"
"$repo/scripts/package-glessen-source.sh" "$fixture/context-a.tar.gz" >/dev/null
cp "$fixture/context-a.tar.gz" "$fixture/first.tar.gz"
"$repo/scripts/package-glessen-source.sh" "$fixture/context-a.tar.gz" >/dev/null
cmp "$fixture/first.tar.gz" "$fixture/context-a.tar.gz"
(cd "$fixture" && sha256sum -c context-a.tar.gz.sha256 >/dev/null)
mkdir "$fixture/unpacked"
tar -xzf "$fixture/context-a.tar.gz" -C "$fixture/unpacked"
for path in Containerfile Cargo.toml Cargo.lock src/main.rs resources/default-workers/builtin.json resources/default-workers/LICENSE resources/default-workers/README.md web/index.html install.sh scripts/installer/operations.sh scripts/installer/tui.sh scripts/check-installer-bundle.py; do [[ -e "$fixture/unpacked/$path" ]]; done
python3 "$fixture/unpacked/scripts/check-installer-bundle.py"
for containerfile in "$repo"/Containerfile*; do ! grep -E -n -i '(^|[[:space:]])(ARG|ENV)[[:space:]]+(HTTP_PROXY|HTTPS_PROXY|ALL_PROXY|NO_PROXY|http_proxy|https_proxy|all_proxy|no_proxy)' "$containerfile"; done
grep -q 'cc950ebe9acb80188325c3a2cd8817def7dd7237d6fdcd861bb87b234a0cb2fd' "$repo/Containerfile"
grep -q 'b651f7e1d9966ee2c1b1ee1bf8b52c72771824d3065dce96bbc8bcc19ed95f82' "$repo/Containerfile"
for containerfile in "$repo"/Containerfile*; do ! grep -Eq 'apt-get|deb\.debian\.org|tor=[0-9]' "$containerfile"; done
grep -q 'grep -E "Tor( version)? \$TOR_VERSION"' "$repo/Containerfile"
grep -q 'cc950ebe9acb80188325c3a2cd8817def7dd7237d6fdcd861bb87b234a0cb2fd' "$repo/Containerfile.acceptance"
grep -q "grep -F 'Tor 0.4.9.15'" "$repo/Containerfile.acceptance"
grep -q 'COPY --from=dependencies /downloads/tor /opt/tor' "$repo/Containerfile"
grep -q 'COPY --from=dependencies /downloads/tor/tor /usr/bin/tor' "$repo/Containerfile"
grep -q 'LD_LIBRARY_PATH=/opt/tor' "$repo/Containerfile"
grep -q 'chmod -R a+rX /opt/tor' "$repo/Containerfile"
grep -q '^ARG CHETOR_VERSION=0.1.0-alpha.26$' "$repo/Containerfile"
grep -q 'org.opencontainers.image.version="$CHETOR_VERSION"' "$repo/Containerfile"
grep -q '^version = "0.1.0-alpha.26"$' "$repo/Cargo.toml"
grep -q 'version = "0.1.0-alpha.26"' "$repo/Cargo.lock"
grep -q "TUI_INSTALLER_VERSION='0.1.0-alpha.26'" "$repo/scripts/installer/tui.sh"
grep -q 'Image=localhost/chetor:0.1.0-alpha.26' "$repo/quadlet/chetor-production.container.example"
grep -q 'CHETOR `0.1.0-alpha.26`' "$repo/README.md"
grep -Fq 'wget -O install.sh https://raw.githubusercontent.com/ousioo/chetor/main/install.sh && bash install.sh' "$repo/README.md"
grep -q 'GitHub Actions builds CHETOR with bundled Tor' "$repo/README.md"
grep -q 'public `alpha` release manifest' "$repo/CONTAINER-PACKAGING.md"
grep -q 'tor-expert-bundle-linux-x86_64' "$repo/scripts/resolve-upstream-dependencies.py"
grep -q 'ghcr.io/ousioo/chetor' "$repo/.github/workflows/container.yml"
grep -q 'actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683' "$repo/.github/workflows/container.yml"
grep -q 'tor-expert-bundle-linux-x86_64-16.0.tar.gz' "$repo/Containerfile"
grep -q 'Xray-core/releases/download/v26.11.9/Xray-linux-64.zip' "$repo/Containerfile"
grep -q 'Lyrebird 0.9.0' "$repo/CONTAINER-PACKAGING.md"
grep -q 'Xray 26.11.9' "$repo/CONTAINER-PACKAGING.md"
! grep -Eiq 'apt-get|deb\.debian\.org|Debian Trixie.s signed APT|Debian package' "$repo/Containerfile" "$repo/scripts/installer/tui.sh" "$repo/CONTAINER-PACKAGING.md"
! grep -q 'deb.debian.org' "$repo/scripts/installer/tui.sh"
grep -q '691bae90012b4fea3b8992ba47152aee36871503' "$repo/resources/default-workers/README.md"
grep -q 'BSD 3-Clause License' "$repo/resources/default-workers/LICENSE"
grep -q 'default-workers/LICENSE /usr/share/doc/chetor/default-workers/LICENSE' "$repo/Containerfile"
grep -q 'rust-dependencies' "$repo/Containerfile"
grep -q '691bae90012b4fea3b8992ba47152aee36871503' "$repo/CONTAINER-PACKAGING.md"
if grep -R -E '127\.0\.0\.1:10808|host\.containers\.internal:10808' "$fixture/unpacked"; then exit 1; fi
printf 'container packaging checks passed\n'
