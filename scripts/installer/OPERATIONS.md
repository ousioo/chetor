# Installer operations interface v1

Source `scripts/installer/operations.sh` after the TUI or CLI defines `installer_event LEVEL MESSAGE`. All values are positional arguments; no secret belongs in an argument. Runtime functions return `0` success, `1` operational failure, `2` invalid arguments/configuration, `3` cancelled, `4` unavailable/unsafe environment. Events use `INFO`, `WARN`, `ERROR`, `RUNNING`, `COMPLETE`, `FAILED`, and `UNAVAILABLE`; messages must be sanitized.

* `installer_doctor [runtime-selection] [management-port] [proxy-url]`: read-only checks.
* `installer_acquire MODE RUNTIME PROXY SOURCE EXPECTED [PROXY_AUTH]`: `MODE=registry|archive|build`; `RUNTIME=podman-rootless` supported; `PROXY=direct|offline|http(s)://host:port|socks5h://host:port`; registry requires immutable digest, archive requires SHA256, build requires context path and output tag. Optional `PROXY_AUTH=fd:N` reads `username\npassword\n` from FD N. No credentials in URL/argv.
* `installer_install IMAGE RUNTIME PORT STORAGE USERNAME PASSWORD_FD STARTUP BIND_MODE`: reads password twice from FD; `STARTUP=manual|now|boot`; `BIND_MODE=localhost` supported; other modes return 4 until verified.
* `installer_update IMAGE podman-rootless NAME`: confirmation, local image, installer ownership label, and rollback image ID required. Updates preserve storage and startup policy; active installations require a successful management health check. Set `CHETOR_ENABLE_UNVERIFIED_OPERATIONS=1` to enable this gated path.
* `installer_rollback podman-rootless NAME STORAGE`: confirmation required; restores recorded image ID through the update path and retains the displaced image ID for another rollback.
* `installer_uninstall podman-rootless NAME STORAGE UNIT`: confirmation required; removes only the installer-owned container and Quadlet, preserves storage and images.

Update, rollback, and uninstall return `4` unless explicitly enabled with `CHETOR_ENABLE_UNVERIFIED_OPERATIONS=1`, rootless local Podman is active, and ownership checks pass. These paths have fixture coverage; live Podman behavior remains unverified.

Functions never call `exit`. Ordinary install remains disabled until live acceptance. Runtime changes must be owner-scoped; no prune commands.
