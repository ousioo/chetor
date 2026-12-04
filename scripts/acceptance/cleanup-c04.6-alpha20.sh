#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ACCEPT_ROOT="$REPO_ROOT/dev/c04.6-alpha20-acceptance"
CONTAINER="chetor-c04.6-alpha20"
IMAGE="localhost/chetor-c04.6:alpha.20"

if [[ "$ACCEPT_ROOT" != "$REPO_ROOT/dev/c04.6-alpha20-acceptance" || ! -f "$ACCEPT_ROOT/.c04.6-alpha20-owned" ]]; then
    printf 'Refusing cleanup: Alpha.20 acceptance ownership marker/path check failed.\n' >&2
    exit 1
fi

if podman container exists "$CONTAINER"; then
    podman stop --time 15 "$CONTAINER" >/dev/null || true
    podman rm "$CONTAINER"
fi
if podman image exists "$IMAGE"; then
    podman rmi "$IMAGE"
fi

rm -rf -- "$ACCEPT_ROOT"
printf 'Removed only %s, %s, and %s.\n' "$CONTAINER" "$IMAGE" "$ACCEPT_ROOT"
