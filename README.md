# CHETOR

CHETOR is a self-hosted Tor gateway and bridge manager with an authenticated web interface.
It manages Tor workers, monitors bridge connectivity, and routes proxy traffic through healthy workers.

## Features

- Web UI V2 with username and password authentication.
- Custom bridge testing, ranking, outage protection, and quarantine recovery.
- Optional destination checks that distinguish HTTP 403 from bridge failures.
- Default Tor workers and combined worker management.
- VLESS over TLS configuration and authenticated HTTP/SOCKS proxy listeners.
- Rootless Podman image acquisition with direct or proxy-assisted builds.

## Requirements

- Linux x86_64 for the current container image.
- Local rootless Podman for installer acquisition and container operation.
- `curl`, `timeout`, `sha256sum`, and `tar` for installer and source-transfer tasks.
- Direct Internet access or a supported HTTP, HTTPS, or SOCKS5 proxy for online acquisition.

## Installation

The installer currently supports prerequisite diagnostics and image acquisition. Container installation,
updates, rollback, and uninstall remain gated pending live acceptance. Do not treat the current image
as production-ready.

```sh
./install.sh --help
./install.sh --doctor
```

For image acquisition, proxy use, source transfer, and current acceptance limits, see
[CONTAINER-PACKAGING.md](CONTAINER-PACKAGING.md). Installer operation details are in
[scripts/installer/OPERATIONS.md](scripts/installer/OPERATIONS.md).

## Web UI

After a verified container installation, open `http://127.0.0.1:28780/` from the host.
Use the configured username and password. Keep the management listener on host loopback unless
an independently reviewed secure access path is in place.

## Project status

CHETOR is alpha software under active development. Production installation and several live
network paths have not completed acceptance. Review the existing packaging and acceptance records
before deploying or redistributing the project.
