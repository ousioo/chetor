#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
output=${1:-/tmp/chetor-glessen-context.tar.gz}
output=$(realpath -m -- "$output")
[[ $output == /* && $output != / ]] || { printf 'Invalid output path.\n' >&2; exit 2; }
mkdir -p -- "$(dirname -- "$output")"
temporary=$(mktemp "${output}.tmp.XXXXXXXX")
trap 'rm -f -- "$temporary"' EXIT
(
    cd -- "$repo"
    tar --sort=name --mtime='@0' --owner=0 --group=0 --numeric-owner -cf - \
        Containerfile Cargo.toml Cargo.lock src resources web install.sh scripts/installer scripts/check-installer-bundle.py
) | gzip -n > "$temporary"
mv -f -- "$temporary" "$output"
(
    cd -- "$(dirname -- "$output")"
    sha256sum -- "${output##*/}" > "${output##*/}.sha256"
)
printf 'Source context: %s\nChecksum: %s.sha256\n' "$output" "$output"
