# CHETOR

CHETOR is a self-hosted Tor gateway and bridge manager with an authenticated web interface.
It manages Tor workers, monitors bridge connectivity, and routes proxy traffic through healthy workers.

## Features

- Web UI V2 with username and password authentication.
- Custom bridge testing, ranking, outage protection, and quarantine recovery.
- Destination checks that distinguish HTTP 403 from bridge failures.
- Default Tor workers and combined worker management.
- VLESS over TLS configuration and authenticated HTTP/SOCKS proxy listeners.
- Rootless Podman acquisition of verified, prebuilt GHCR container images.

## Requirements

- Linux x86_64 for the current container image.
- Local rootless Podman for image acquisition and container operation.
- Direct Internet access or an HTTP proxy for GHCR image acquisition.

## Installation

Download and start the public standalone installer:

```sh
wget -O install.sh https://raw.githubusercontent.com/ousioo/chetor/main/install.sh && bash install.sh
```

Choose **Start**, then **Direct** or **HTTP proxy**. GitHub Actions builds CHETOR with bundled Tor,
Lyrebird and Xray. The installer verifies GHCR release metadata and the immutable image digest;
installation execution remains gated pending live acceptance. Source builds and offline image
acquisition remain available through installer CLI commands. See
[CONTAINER-PACKAGING.md](CONTAINER-PACKAGING.md) for isolated acceptance steps.

## Web UI

After a verified container installation, open `http://127.0.0.1:28780/` from the host.
Use the configured username and password. Keep the management listener on host loopback unless
an independently reviewed secure access path is in place.

## Project status

CHETOR `0.1.0-alpha.25` is alpha software under active testing. Live image and installation acceptance
remain incomplete. Do not treat the current image as production-ready.
