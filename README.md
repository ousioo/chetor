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

## Documentation


Additional installation, security, configuration, and troubleshooting documentation is being prepared.

## Project status

CHETOR is under active development. Portable installation and cross-platform deployment acceptance are not yet complete.
