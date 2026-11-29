# CHETOR

CHETOR is a self-hosted Tor gateway and bridge management application written in Rust.

It manages multiple Tor workers, evaluates bridge reliability, and provides an authenticated web management interface.

Custom bridges that meet the configured automatic rejection criteria are quarantined, not deleted. Their original entries remain in `config/bridges.txt`; score history, quarantine timestamp, and reason persist in `data/bridge-scores.json`. Quarantined bridges are excluded from serving and tester selection. Owners can manually release a retained bridge from quarantine with the existing recovery operation (`POST /api/recover` using its bridge line). Release queues it for retesting; existing score and verification requirements still govern serving. No automatic quarantine recovery runs.

## Custom worker lifecycle

The custom bridge manager retains bridge selection, scores, quarantine, and worker runtime status. One `CustomWorkerSupervisor` owns process handles for the fixed six slots: four serving workers and two testers. Each slot starts, stops, restarts, and reaps independently; duplicate starts are ignored. Tor runs in an isolated process group so shutdown also terminates Lyrebird descendants. Existing worker IDs, ports, and data directories remain unchanged. This supervisor is separate from the autonomous default-worker manager.

## Features

- Multi-worker Tor connection management
- Independent bridge testing
- Bridge reliability scoring and ranking
- Automatic bridge recovery and rotation
- VLESS over TLS
- HTTPS CONNECT proxy
- Web-based management interface
- Persistent configuration and runtime state
- Autonomous default Tor workers with independent power settings and ranked Xray routing

## Autonomous default workers

Run `chetor serve-default-workers` for default-workers-only operation. It starts enabled, supported workers, monitors Tor bootstrap and proxied HTTPS health, persists ranking history, reconciles Xray routing, and handles worker restarts. It does not initialize the custom bridge manager, testers, scores, or rotation. Set `CHETOR_HOME` to the configuration and state root; otherwise CHETOR uses the current directory.

Five permanent worker modes have dedicated SOCKS ports `20000`–`20004`, control ports `20100`–`20104`, and directories under `data/default-workers/`. Power settings persist in `config/chetor.toml` as `default_worker_<mode>_enabled`; ranking history and generated Xray configuration live under `data/default-workers/`. Unsupported modes stay unavailable. The current service routes through one highest-ranked eligible worker and fails closed when none qualify.

### Acceptance status and limitations

- Built-in obfs4, Snowflake, and meek passed manual end-to-end Tor connectivity acceptance. Snowflake also has repeated successful automated health probes.
- Direct-mode connectivity was not established during acceptance.
- Automated meek health-probe reliability remains uncertain.
- Live verification of the automatic restart policy remains pending.
- Network-wide outage protection is deferred.
- Snowflake AMP parameters are unavailable; Snowflake AMP remains unsupported.
- Upstream redistribution licensing for bundled bridge configuration, and Lyrebird provenance, remain unresolved. Confirm both before publication or redistribution.
- Production HTTPS and VLESS integration have not been live-tested with the new default-worker implementation.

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
