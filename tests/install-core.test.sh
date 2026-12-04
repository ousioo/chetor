#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
# shellcheck source=../install.sh
source "$repo/install.sh"
for port in 1 28780 65535; do valid_port "$port"; done
for port in 0 65536 -1 123456 abc ''; do if valid_port "$port"; then exit 1; fi; done
for runtime in podman-rootless podman-rootful docker-rootless docker-rootful; do valid_runtime "$runtime"; done
if valid_runtime invalid; then exit 1; fi
for proxy in http://localhost:8080 https://proxy.example:443 socks5h://127.0.0.1:1080 'socks5h://[::1]:1080'; do valid_proxy "$proxy"; done
for proxy in socks5://host:1080 http://user:secret@host:80 http://host:0 http://host:80/path http://host:80?x; do if valid_proxy "$proxy"; then exit 1; fi; done
valid_username owner
if valid_username 'user name'; then exit 1; fi
"$repo/install.sh" --help >/dev/null
"$repo/install.sh" --dry-run >/dev/null
if "$repo/install.sh" --update >/dev/null 2>&1; then exit 1; fi
if "$repo/install.sh" --uninstall >/dev/null 2>&1; then exit 1; fi
printf 'installer core checks passed\n'
