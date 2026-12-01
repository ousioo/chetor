# CHETOR

CHETOR is a self-hosted Tor gateway and bridge management application written in Rust.

It manages multiple Tor workers, evaluates bridge reliability, and provides an authenticated web management interface.

Custom bridges that meet the configured automatic rejection criteria are quarantined, not deleted. Their original entries remain in `config/bridges.txt`; score history, active and historical quarantine details, recovery attempts, and next retest time persist in their network-specific file under `data/network-rankings/`. Quarantined bridges stay out of serving selection. When network health is `available`, existing tester workers retest due quarantined bridges oldest-first. Configure `quarantine_retest_interval_seconds` in `config/chetor.toml` (default `1800`, valid range `1..=86400`). Failed tests retain quarantine and use exponential delay `interval × 2^(failed attempts − 1)`, capped at 86400 seconds. A successful test releases quarantine only after score reaches 40 and latest local tester result succeeds. With zero tester workers, automatic recovery remains suspended. Owners can still manually release retained bridges through `POST /api/recover`; explicit owner removal remains separate. Automatic recovery never deletes inventory or transfers quarantine between network identities. Results crossing a network identity or health generation change are discarded.

## Custom worker lifecycle

The custom bridge manager retains bridge selection, scores, quarantine, and worker runtime status. One `CustomWorkerSupervisor` owns process handles for configured serving and tester slots. Each slot starts, stops, restarts, and reaps independently; duplicate starts are ignored. Tor runs in an isolated process group so shutdown also terminates Lyrebird descendants. Existing allocations remain unchanged at default counts. This supervisor is separate from the autonomous default-worker manager.

Custom pool size is configured with `custom_serving_workers` (default `4`, range `1..=10`) and `custom_tester_workers` (default `2`, range `0..=5`) in `config/chetor.toml`. Counts take effect after service restart. Serving workers receive IDs first; tester IDs follow, preserving IDs `1..=6` for the original `4+2` layout. SOCKS ports use `19060..=19074`, control ports use `19160..=19174`, and data directories use `data/instances/tor<ID>`. Unassigned serving slots remain idle when inventory is smaller than the configured serving count; zero eligible custom bridges and zero testers are supported.

Custom Xray runtime configuration is generated at `data/custom-workers/xray.json` from `config/xray.json`. The template remains unchanged. It must contain custom-worker routing rules that target numeric `tor-<ID>` outbounds or a `tor-pool` balancer, plus a `blocked` outbound using the `blackhole` protocol. Only healthy, assigned serving workers enter the generated custom balancer; testers and unallocated ports stay excluded. An empty eligible pool routes custom traffic to the `blocked` outbound. Generated configuration is checked before Xray starts.

### Restricted-network deadlines and worker health

`config/chetor.toml` supports `dns_query_timeout_seconds` (default `30`, range `1..=60`), `dns_resolution_timeout_seconds` (default `60`, range `1..=120` and no less than the per-query timeout), `tor_socks_connect_timeout_seconds` (default `30`, range `1..=120`), `tor_socks_handshake_timeout_seconds` (default `30`, range `1..=120`), and `worker_connectivity_probe_timeout_seconds` (default `90`, range `1..=180`). Values apply at service restart. These hard ceilings bound resource use while allowing slow Tor transports and DNS responses. DNS A and AAAA queries share the total resolution deadline. Adapter cancellation remains polled during DNS and SOCKS handshakes; established tunnels have no idle timeout and remain cancellable.

Worker connectivity probes use the configured worker deadline and Tor SOCKS connection deadline. One failed connectivity probe leaves a previously healthy worker eligible; the existing `failure_threshold` (default `3`) consecutive qualifying failures removes it from serving eligibility. A verified successful probe clears the failure streak and restores eligibility. Confirmed process exit and bootstrap timeout remain immediate failures. Probe loops do not overlap per worker. Successful latency remains a ranking measurement only; it never triggers a restart or worker exclusion.

Direct network-health probes measure ordinary network reachability only. Their failure does not disqualify an otherwise functioning Tor worker. Uncertain network health freezes negative ranking and quarantine decisions; actual Tor worker health and process liveness continue to be monitored. Direct probe results cannot prove general Internet availability on restricted networks.

Adapter diagnostics use fixed categories (`dns_timeout`, `invalid_dns_response`, `prohibited_address`, `empty_dns_response`, `upstream_socks_failure`, `worker_unavailable`, `cancellation`) and include only sanitized worker ID, failure stage, category, and elapsed milliseconds. They never include destination names, resolved addresses, bridge values, or credentials.

Network identity uses persistent `network_identity_id` in `config/chetor.toml` as the verified operator assertion, for example `network_identity_id = "home-fiber"`. `verified` means explicitly configured; it does not mean independently validated. Optional host metadata can be supplied through `CHETOR_NETWORK_IDENTITY_FILE`, pointing to a host-generated file mounted read-only with allowlisted `interface`, `connection_profile`, and `provider` fields. The host integration must supply accurate values; CHETOR does not infer the host's Internet-facing interface from container virtual interfaces. Metadata without an explicit ID is `incomplete`; no identity data is `unknown`.

Identity fingerprints use normalized metadata and deterministic FNV-1a. FNV-1a fingerprints are identifiers for grouping equivalent supplied identities, not authentication mechanisms. Host metadata must not contain credentials.

Custom bridge scores and quarantine state are isolated by network identity under `data/network-rankings/`: verified identities use `verified/<stable-id>.json`, incomplete identities use `incomplete/<stable-id>.json`, and unknown identity uses `unknown/<stable-id>.json`. Switching identity restores that namespace's rankings and quarantine state; measurements already running under the prior identity are discarded. The scoring algorithm remains unchanged. Legacy `data/bridge-scores.json` is preserved and imported only into the unknown identity namespace, never into verified or incomplete histories. Unknown identity cannot distinguish different networks, so its shared history is unverified and must not be treated as network-specific.

Network health uses independent direct TCP probes, outside Tor and Xray. Configure `network_probe_destinations` as 2–8 unique numeric `IP:port` values in `config/chetor.toml`; default set: `1.1.1.1:443,8.8.8.8:443,9.9.9.9:443`. Probes run concurrently with a 2-second connect timeout. Partial endpoint failure marks the network `degraded`; all targets failing for three consecutive rounds marks configured probe destinations `unavailable`; all targets succeeding for three consecutive rounds marks it `available`, with `recovering` during the threshold. Initial all-failure rounds remain `unknown`. In standalone mode, each subsystem assesses network health independently. In `serve-combined`, custom manager owns the probe loop and default workers share its assessment, avoiding duplicate probes. Every state except `available` freezes negative custom bridge score updates, quarantine decisions and automatic rotation, and freezes default-worker negative ranking updates. Actual Tor connectivity, bootstrap and process health continue to be monitored independently; a failed direct probe cannot disqualify a functioning Tor worker. Unexpected process exits remain recoverable, manually disabled workers stay disabled, and unhealthy workers remain out of Xray eligibility. Successful latency informs ranking only; it never triggers restart or exclusion. Default-worker restart cooldown and retry backoff use monotonic time; automatic recovery starts at most one worker per monitor cycle, with a 5-second stagger. `unavailable` means configured TCP targets could not be reached; it does not prove general Internet failure. Restricted networks may block these targets, so operators should configure reachable destinations.

The outage counter tracks every probe round, including consecutive rounds while state remains `degraded`; this allows the configured failure threshold to transition reliably to `unavailable`. State-transition generation changes invalidate in-flight measurements and stale connectivity eligibility. Recovery likewise requires three consecutive all-success rounds before normal negative ranking and bootstrap-failure restart decisions resume.

When ordering a new network's initial tester queue, CHETOR derives a separate inherited estimate from other verified network files only. Each valid source contributes its existing `rank_score()` weighted by its rolling history sample count (`n`, up to 32). Estimate formula: `(60 × 4 + Σ(rank_score × n)) / (4 + Σn)`. Four neutral score-60 prior samples keep sparse history near neutral. Queue ties prefer more samples, then bridge ID. Current-network measurements replace inherited priority for that bridge. Estimates never enter local scores or quarantine, and never establish serving eligibility. Missing or malformed source files are ignored; unknown, incomplete, and legacy histories are not sources.

### B03 verification note

One full test run transiently failed in the existing synthetic descendant-process test with `Text file busy`. The test passed individually on retry, and the subsequent complete suite passed all 87 tests.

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

Run `chetor serve-combined` to supervise default and custom Tor workers in one daemon. Both subsystems keep separate managers, process ownership, health, rankings and recovery policies; either subsystem can operate while the other has no eligible workers. Combined mode suppresses both private Xray processes and runs one shared Xray gateway. Its immutable source template is `config/xray.json`; generated runtime config is `data/combined-workers/xray.json`. Only healthy, enabled, verified serving workers with a running paired DNS adapter enter the shared pool; custom testers and quarantined bridges stay excluded. Candidate ordering is stable: default modes first, then custom worker ID. Xray uses one `leastPing` balancer for multiple workers, and a direct outbound for one worker. Generated SOCKS outbounds target only loopback adapters, set `targetStrategy: AsIs`, and `routing.domainStrategy: AsIs`; adapters resolve names through that worker's Tor DNSPort, reject prohibited answers, and connect through the same worker's Tor SOCKS endpoint using a pinned numeric address. The `blocked` blackhole is the first outbound and the `leastPing` fallback. Subsystem ranking formulas are not compared. Empty pools route proxy inbounds to the `blocked` blackhole; invalid generation or Xray validation leaves Xray stopped. Routing reconciles every 2.5 seconds and unchanged worker sets do not restart Xray. Combined mode supports the management API and coordinated SIGTERM/SIGINT shutdown. Standalone modes retain their existing private Xray routing to native Tor SOCKS ports; the adapters run under worker supervision but standalone Xray does not use them, so standalone client DNS privacy and address-pinning guarantees do not apply.

Adapter ports are reserved independently from Tor SOCKS/control, Xray, and management ports. Default workers use Tor DNSPorts `23000`–`23004` and adapters `22000`–`22004`. Custom serving workers use Tor DNSPorts `23005`–`23014` and adapters `22005`–`22014`; tester slots receive neither. Tor DNSPort and adapter listeners bind to `127.0.0.1`. Each adapter pairs only with its worker's Tor DNSPort and SOCKS endpoint. Adapter failure removes that worker at the next shared routing reconciliation, within 2.5 seconds. During that interval, existing routes still target only the adapter; a closed adapter fails the request, and a multi-worker balancer falls back to `blocked`. Replacement and daemon shutdown cancel active and idle tunnels, release connection permits, and close adapter listeners before Tor cleanup.

### Combined management status

`GET /api/v2/status` returns the authenticated combined-service snapshot in `serve-combined`; the existing management authentication policy and development-only exception apply. Responses include `Cache-Control: no-store`. With the standalone management server, an authenticated request receives `404`; `serve-default-workers` does not start a management server. Existing `/api/status` and `/api/events` retain their custom-manager contracts. If the combined custom manager fails to initialize, the existing daemon does not start its management server.

The v2 response contains `gateway`, `default_workers`, `custom_workers`, `direct_network_health` and `resources`. Gateway eligibility is the last successful reconciler selection with its observation time: `null` means unknown, while an empty array means a confirmed empty selection. Worker eligibility uses that same selection; testers are always ineligible. Sections are copied independently (`snapshot_atomic: false`) and may reflect different instants. A process handle is not proof of liveness; configured listeners do not prove reachability; and pool membership does not identify Xray's current leastPing selection. Listener metadata is validated and cached at startup, with `null` when unavailable. No listener credentials, private bridge values or raw configuration are returned.

Direct network health describes configured direct probes, not Tor connectivity. CPU and memory scopes are reported separately: `cgroup` is the cgroup value, `process` is process RSS fallback for memory, and `null` indicates unavailable data. CPU uses a separate sampling baseline from legacy status and may be `null` on the first request. Default-worker measurement history has no per-sample timestamps; restart age is monotonic. Configured power can be `null` if its configuration owner is unavailable. Runtime verification of this endpoint remains pending.

`GET /api/v2/settings` returns combined settings; `POST /api/v2/settings` accepts validated newline-separated `key=value` changes. Management authentication is required. Each setting reports string-valued `configured`, `effective_custom`, `effective_default`, and `restart_required` fields; `null` means not applicable or not reliably observed. Worker power uses its separate endpoint. Startup-bound worker counts, adapter deadlines, default-worker failure threshold, probe timeout and restart cooldown require restart when changed. Network identity and standalone Xray strategy report unknown effective values and restart requirements in combined mode. Settings responses are not globally atomic. A 503 indicates the update could not be completed; its application status is unknown.

`POST /api/v2/default-workers/{id}/power` accepts a plain `true` or `false` body for an individual default worker. It requires management authentication and returns 404 outside combined mode. A 503 response with `preference_saved: true` means persistence succeeded but runtime application failed; inspect worker status for details. Changes reconcile through the existing gateway loop.

`GET /api/v2/diagnostics` returns up to 256 recent, in-memory combined-service events in chronological order. Events contain an optional Unix timestamp and allowlisted source, worker, category and detail fields. Adapter failures report sanitized categories; lifecycle, recovery, network-health, adapter-readiness and gateway reconciliation changes are included when observed. Management authentication applies; standalone mode returns 404. History resets on daemon restart. DNS failure events do not independently trigger SSE notifications. Events do not contain destinations, bridge values or credentials.

`GET /api/v2/events` provides authenticated combined status via SSE. It sends a fresh `sync` snapshot on each connection, then `state` snapshots after revision notifications; no event history is replayed. Event IDs contain the daemon stream ID and the revision observed before collecting the snapshot, which is not globally atomic. Updates are coalesced for 250 ms, and idle connections receive a comment keepalive every 15 seconds. The combined endpoint permits at most 16 concurrent subscriptions, uses a 5-second socket write timeout, and retains no per-client event queue. Resource readings are shared and cached for five seconds across combined status and event requests; no sampling occurs solely for idle keepalives. Outside combined mode, authenticated requests return 404. The existing `/api/events` remains unchanged.

Combined Xray generation rejects templates containing a top-level `dns` section, missing or duplicate inbound tags, missing listener addresses, unsupported inbound types, unauthenticated client-facing HTTP/SOCKS/mixed/VLESS listeners, and non-loopback protocol fallback targets. Every accepted proxy inbound routes only to the eligible shared adapter pool; generated private, loopback, and link-local IP blocks route to the `blocked` blackhole before worker routes. `routing.domainStrategy` and worker `targetStrategy` are both `AsIs`, so Xray does not resolve proxy destinations through its ordinary resolver. The adapter performs Tor DNSPort resolution, validates all returned A/AAAA addresses, rejects the full answer if any address is prohibited, and connects by numeric address through that same worker's Tor SOCKS port. Empty pools use the `blocked` blackhole. The generated config puts that blackhole first and uses it as the `leastPing` fallback, so unmatched routes and unavailable observed workers fail closed. Observatory outbounds use the same adapter worker tags and therefore use paired Tor DNSPort resolution. Set `CHETOR_XRAY_ALLOW_WILDCARD_BIND=true` only when Xray must bind a container wildcard; this does not authorize host-side port publication or replace host firewall controls. Unauthenticated loopback test inbounds require both `CHETOR_ENV=development` and `CHETOR_XRAY_DEV_ALLOW_UNAUTHENTICATED_LOOPBACK=true`; non-loopback listeners still require authentication.

### Unified VLESS TLS, HTTPS CONNECT, and mixed proxy listeners

Combined mode accepts a VLESS TCP+TLS inbound with an ALPN `http/1.1` fallback to a separately declared, authenticated HTTP inbound bound only to `127.0.0.1`. Xray then serves VLESS and HTTPS CONNECT on the VLESS TLS socket. A distinct Xray `mixed` inbound accepts authenticated HTTP proxy and SOCKS5 on one listener; set `udp` to `false`. Example template fragment (synthetic credentials and certificate paths only):

```json
{
  "inbounds": [
    {
      "tag": "vless-tls",
      "listen": "127.0.0.1",
      "port": 443,
      "protocol": "vless",
      "settings": {
        "clients": [{"id": "00000000-0000-4000-8000-000000000001"}],
        "decryption": "none",
        "fallbacks": [{"alpn": "http/1.1", "dest": "127.0.0.1:18080"}]
      },
      "streamSettings": {
        "network": "tcp",
        "security": "tls",
        "tlsSettings": {
          "alpn": ["http/1.1"],
          "certificates": [{"certificateFile": "/run/chetor-secrets/tls.crt", "keyFile": "/run/chetor-secrets/tls.key"}]
        }
      }
    },
    {
      "tag": "https-connect-fallback",
      "listen": "127.0.0.1",
      "port": 18080,
      "protocol": "http",
      "settings": {"accounts": [{"user": "synthetic-user", "pass": "synthetic-password"}]}
    },
    {
      "tag": "mixed-proxy",
      "listen": "127.0.0.1",
      "port": 21080,
      "protocol": "mixed",
      "settings": {
        "auth": "password",
        "accounts": [{"user": "synthetic-user", "pass": "synthetic-password"}],
        "udp": false
      }
    }
  ],
  "outbounds": [{"tag": "blocked", "protocol": "blackhole"}],
  "routing": {"rules": []}
}
```

Replace synthetic UUID/passwords and certificate paths outside tracked files. Keep fallback listener loopback-only. VLESS clients need UUID and TLS server-name validation. HTTPS proxy clients need HTTP Basic credentials and must trust the TLS certificate; HTTP proxy software that cannot speak TLS to its proxy cannot use this shared TLS endpoint. Mixed clients use ordinary authenticated HTTP proxy or SOCKS5. SOCKS5-over-TLS is not provided. Do not publish the internal fallback port. Xray resolves domain destinations for private-range routing through its configured/system resolver; DNS query privacy depends on that resolver setup.

Local C03.3 acceptance used the bundled Xray 26.9.9 binary. Its configuration validator accepted the synthetic VLESS TLS fallback and mixed listener structure. Runtime checks forwarded VLESS, HTTPS CONNECT on the same TLS listener, mixed HTTP, and mixed SOCKS5 through an allowlist-only mock SOCKS upstream to local HTTP/TLS fixtures. Missing or incorrect credentials and untrusted proxy certificates were rejected; loopback, `localhost`, RFC1918, and link-local destinations and empty-pool traffic were blocked. Xray exited cleanly on SIGTERM. Tests used temporary certificates, synthetic credentials, loopback listeners, and a TEST-NET destination mapped only to local fixtures. No Tor worker or external destination was used. This verifies Xray protocol behavior and mock forwarding, not live Tor connectivity.

### Acceptance status and limitations

- Built-in obfs4, Snowflake, and meek passed manual end-to-end Tor connectivity acceptance. Snowflake also has repeated successful automated health probes.
- Direct-mode connectivity was not established during acceptance.
- Automated meek health-probe reliability remains uncertain.
- Live verification of the automatic restart policy remains pending.
- Network outage protection is implemented using configured direct TCP destinations; those probes cannot conclusively establish general Internet availability on restricted networks.
- Snowflake AMP parameters are unavailable; Snowflake AMP remains unsupported.
- Upstream redistribution licensing for bundled bridge configuration, and Lyrebird provenance, remain unresolved. Confirm both before publication or redistribution.
- Production HTTPS and VLESS integration have not been live-tested with the new default-worker implementation.
- The integrated pinned-address adapters have synthetic fixture coverage only; no live Tor DNSPort acceptance has been performed. Standalone modes still use native Tor SOCKS without adapters in Xray routing, so their DNS privacy and destination pinning remain unresolved. DNS availability and censorship behavior depend on each Tor worker.

### C04.2 routing security findings

- Shared runtime generation now explicitly keeps `targetStrategy: AsIs` on worker SOCKS outbounds, puts `blocked` first, and sets `fallbackTag: blocked` on the `leastPing` pool. Synthetic local Xray tests confirmed private IPv4, IPv6 loopback, ULA, link-local, and mapped IPv4 loopback requests did not reach the mock SOCKS; a public TEST-NET IPv4 did. Observatory requests were observed reaching only the Tor-tagged mock SOCKS with the synthetic hostname intact.
- IPv4-mapped IPv6 verification remains incomplete. The bundled Xray rejects an explicit `::ffff:0:0/96` CIDR rule; mapped loopback was blocked through the IPv4 loopback range, but other mapped private ranges were not independently verified.
- The tracked template's TLS certificate and key are absent from `/run/chetor-secrets`, so the bundled Xray could not validate that exact template in this workspace. Synthetic Xray configs validated successfully. DNS packet attribution and DNS-rebinding resistance remain unverified and unresolved.

### C04.2c internal pinned-address adapter

- Added an isolated Rust SOCKS5 CONNECT adapter. Each instance accepts only on loopback and pairs one Tor `DNSPort` with that same Tor worker's SOCKS endpoint. Hostnames resolve only through the paired Tor DNSPort; the adapter validates results, then asks the paired Tor SOCKS listener to connect to a numeric address. No system resolver, original-hostname retry, or direct Internet path exists in the adapter.
- DNS replies require a matching randomized transaction ID, source socket, question name, query type and class. Parser rejects malformed, truncated, oversized, mismatched, or excessive responses. A and AAAA answers, including records in other sections, are checked; any prohibited address rejects the complete response.
- Address policy normalizes IPv4-mapped IPv6 before rejecting non-public ranges, including private, loopback, link-local, unspecified, multicast, reserved, documentation, shared, translation and protocol-assignment ranges. Literal IP requests use the same policy. V3 `.onion` names use Tor SOCKS directly after base32, version and checksum validation; no DNS request is made.
- Limits: adapter configuration permits up to 64 clients, serving workers use 32 each, and a daemon-wide atomic budget caps all adapters at 128 concurrent clients. DNS replies cap at 4096 bytes, records at 256, and address candidates at 16. Defaults are 30 seconds per A/AAAA query, 60 seconds total resolution, and 30 seconds each for Tor SOCKS connect and handshake. Hard ceilings are 60, 120, 120, and 120 seconds respectively. Established tunnels use short polling intervals only to detect cancellation and have no idle deadline. Shutdown cancels active relays and joins adapter-owned threads; in-flight handshake, DNS, and connect operations end within their bounded deadlines. Destination names and addresses are not logged.
- Hostnames must be ASCII (IDNA/punycode form accepted); Unicode hostnames are rejected. Synthetic tests cover DNS/SOCKS fixtures, address pinning, private/mapped-address rejection, onion handling, DNS timeout, upstream failure, TLS-byte transparency, concurrency and shutdown.
- C04.2d integrates adapters into both worker supervisors and combined Xray generation. Synthetic DNS, SOCKS, worker, and Xray fixtures exercise routing through adapter ports, readiness exclusion, DNS pinning, and shutdown. This is not live Tor/DNSPort acceptance. Standalone execution still routes its private Xray directly to Tor SOCKS, so adapter protections apply only to `serve-combined`.

### C04.1 reliability corrections

- Combined mode shares one network health assessment across custom and default workers. Standalone default-worker mode keeps its own assessment. Default workers remain monitored during outages; negative ranking updates and bootstrap-failure restart decisions pause until health recovers. Successful latency no longer triggers restart. Unexpected process exits remain recoverable. Restart cooldown/backoff use monotonic timing, and automatic restarts are staggered by 5 seconds.
- Fixed the outage counter to retain consecutive probe failures when state remains `degraded`, allowing the failure threshold to reach `unavailable`.
- Fixed the recurring synthetic `ExecutableFileBusy` test race by writing mock executable scripts to unique temporary paths, closing them, then atomically renaming into place. Tests no longer expose a partially written executable to process startup.

### Combined SSE acceptance limitations

Shutdown while a subscriber is under active SSE-only backpressure remains unverified. Temporary fixture cleanup after failed tests remains unverified. These limitations apply to source-level development acceptance; live deployment acceptance is pending.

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
