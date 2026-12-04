#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
mkdir -p "$fixture/isolated" "$fixture/source/chetor-main"
cp "$repo/install.sh" "$fixture/isolated/install.sh"
printf 'version = "test"\n' > "$fixture/source/chetor-main/Cargo.toml"
printf 'source fixture\n' > "$fixture/source/chetor-main/Containerfile"
tar -czf "$fixture/source.tar.gz" -C "$fixture/source" chetor-main
hash=$(sha256sum "$fixture/source.tar.gz"); hash=${hash%% *}
"$fixture/isolated/install.sh" --help >/dev/null
printf '3\n' | env -u CHETOR_ENABLE_UNVERIFIED_INSTALL "$fixture/isolated/install.sh" > "$fixture/menu-output"
grep -q 'Welcome to CHETOR' "$fixture/menu-output"
grep -q 'Start' "$fixture/menu-output"
! grep -q 'Info' "$fixture/menu-output"
grep -q 'Exit' "$fixture/menu-output"
! grep -q 'Installation, update and uninstall are unavailable' "$fixture/menu-output"
[[ $(bash -c 'source "$1"; tui_container_root' _ "$fixture/isolated/install.sh") == "$fixture/isolated" ]]
"$fixture/isolated/install.sh" --source-archive "$fixture/source.tar.gz" "$hash" "$fixture/local" >/dev/null
[[ -f $fixture/local/Cargo.toml && -f $fixture/local/Containerfile ]]
if "$fixture/isolated/install.sh" --source-archive "$fixture/source.tar.gz" "$(printf '%064d' 0)" "$fixture/bad" >/dev/null 2>&1; then exit 1; fi
if "$fixture/isolated/install.sh" --source-archive "$fixture/source.tar.gz" '' "$fixture/no-metadata" >/dev/null 2>&1; then exit 1; fi
if "$fixture/isolated/install.sh" --source-archive "$fixture/source.tar.gz" "$hash" "$fixture/local" >/dev/null 2>&1; then exit 1; fi
cat > "$fixture/bin-curl" <<'MOCK'
#!/usr/bin/env bash
while (( $# )); do if [[ $1 == --output ]]; then cp "$TEST_ARCHIVE" "$2"; exit 0; fi; shift; done
exit 1
MOCK
chmod +x "$fixture/bin-curl"
mkdir "$fixture/bin"
mv "$fixture/bin-curl" "$fixture/bin/curl"
export TEST_ARCHIVE="$fixture/source.tar.gz"
PATH="$fixture/bin:$PATH" "$fixture/isolated/install.sh" --source-archive https://example.invalid/source.tar.gz "$hash" "$fixture/remote" >/dev/null
[[ -f $fixture/remote/Cargo.toml ]]
"$repo/install.sh" --help >/dev/null
printf 'installer bootstrap checks passed\n'
