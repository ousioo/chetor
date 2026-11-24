# CHETOR

CHETOR is a self-hosted Tor gateway and bridge management application written in Rust.

It manages multiple Tor workers, evaluates bridge reliability, and provides an authenticated web management interface.

## Features

- Multi-worker Tor connection management
- Independent bridge testing
- Bridge reliability scoring and ranking
- Automatic bridge recovery and rotation
- VLESS over TLS
- HTTPS CONNECT proxy
- Web-based management interface
- Persistent configuration and runtime state

## Installation

A portable installation wizard is under development.

The planned installer will support:

- Docker and Podman
- Rootless and rootful containers
- Selectable proxy services
- User-provided Tor bridges
- Configurable ports and network bindings
- TLS certificates and client configuration
- Persistent storage and service lifecycle management

Do not deploy the current source without reviewing its configuration and security requirements.

### Local development dashboard

Authentication remains required by default. The existing rootless container needs explicit token-free container mode:

```text
CHETOR_ENV=development
CHETOR_MANAGEMENT_AUTH_REQUIRED=false
CHETOR_DEV_CONTAINER_AUTHLESS=true
CHETOR_LISTEN=0.0.0.0:28780
```

Container mode requires exact `0.0.0.0:28780` bind. It does not prove network isolation. Operator must verify all deployment conditions before setting it:

- Rootless Podman uses `Network=slirp4netns:allow_host_loopback=false`.
- Only host publication is `127.0.0.1:28782:28780/tcp`; no other published address or port.
- Container has no shared Podman network with other containers and no direct reachable container-network peers.
- Host firewall and routing expose no alternate path to the listener.
- Local host users are trusted: localhost publication is reachable by other local users.

Unauthenticated requests also require a single expected Host (`127.0.0.1:28782` or `localhost:28782`). Any `Origin` must exactly match that Host. API reads/SSE require `Sec-Fetch-Site: same-origin`; state-changing requests additionally require exact same-origin `Origin`. Static root/assets allow normal top-level navigation (`Sec-Fetch-Site: none`) without `Origin`; foreign origins and duplicate headers are rejected. These checks mitigate browser cross-origin attacks; they do not authenticate arbitrary clients or prove network isolation. Treat the container-mode setting as an explicit operator opt-in, not evidence that the network has been verified. Never use this mode in production. Do not alter the installed Quadlet or activate this mode until isolation has been independently checked.

## Documentation


Additional installation, security, configuration, and troubleshooting documentation is being prepared.

## Project status

CHETOR is under active development. Portable installation and cross-platform deployment acceptance are not yet complete.
