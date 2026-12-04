#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ACCEPT_ROOT="$REPO_ROOT/dev/c04.3a-acceptance"
CONTAINER="chetor-c04.3a"
IMAGE="localhost/chetor-c04.3a:alpha.18"

if [[ "$ACCEPT_ROOT" != "$REPO_ROOT/dev/c04.3a-acceptance" || ! -f "$ACCEPT_ROOT/.c04.3a-owned" ]]; then
    printf 'Refusing cleanup: acceptance ownership marker/path check failed.\n' >&2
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
