# Container packaging

This package targets Linux x86_64. GitHub Actions resolves the current stable Tor Expert Bundle and Xray release, verifies Tor's detached archive signature and signed official SHA256 list using the pinned Tor Browser Developers fingerprint, verifies Xray's official SHA256 release asset, and records artifact URLs, hashes and exact executable versions. Tor and Lyrebird come together from the Expert Bundle. The complete bundle is preserved under `/opt/tor`; Tor's bundled shared libraries are exposed through `LD_LIBRARY_PATH`. Developer builds use the pinned defaults in `Containerfile`. Build and runtime use Debian-derived base images without contacting Debian repositories. The Rust base supplies compiler/build, curl, tar, `unzip`, checksum and certificate tools; runtime CA certificates are copied from that verified-HTTPS build environment. The image build checks runtime shared-library resolution. Tor Expert Bundle notices, Xray's MPL-2.0 license, the bridge snapshot BSD-3-Clause license and Cargo registry license/notice files are retained in the image. Base image tags remain mutable, so identical source contexts do not guarantee byte-for-byte identical images.

Lyrebird 0.9.0 is obtained from the Tor Project's Tor Expert Bundle 16.0. Its archive SHA256 is `cc950ebe9acb80188325c3a2cd8817def7dd7237d6fdcd861bb87b234a0cb2fd`, published in the [Tor Project checksum list](https://archive.torproject.org/tor-package-archive/torbrowser/16.0/sha256sums-signed-build.txt); the [release announcement](https://blog.torproject.org/new-release-tor-browser-160/) identifies the Lyrebird version. Bundle license notices are retained in the image.

Xray 26.11.9 is obtained from the [upstream release](https://github.com/XTLS/Xray-core/releases/tag/v26.11.9), with archive SHA256 `b651f7e1d9966ee2c1b1ee1bf8b52c72771824d3065dce96bbc8bcc19ed95f82` from the upstream release assets. Xray is licensed under MPL-2.0; its license is retained in the image. Archive hashes are checked during the build; the build does not independently verify OpenPGP signatures.

The bundled `builtin.json` snapshot is preserved verbatim from `tpo/anti-censorship/rdsys-admin`, revision `691bae90012b4fea3b8992ba47152aee36871503`; its SHA256 matches that upstream revision. The upstream BSD-3-Clause license, Copyright (c) 2020-2026, The Tor Project, Inc., is included at `/usr/share/doc/chetor/default-workers/LICENSE`. Preserve that notice and license terms in binary distributions. Rust dependency notices ship beside CHETOR; Tor Expert Bundle notices remain under `/usr/share/doc/tor-expert-bundle`.

Build with `podman build -t localhost/chetor:0.1.0-alpha.26 -f Containerfile .`. Verify image and runtime before production use. Copy `quadlet/chetor-production.container.example` into the user's Quadlet directory only after review. Create private host `config` and `data` directories and place the required CHETOR and Xray configuration in `config`; keep credentials and private keys outside the image. The example uses rootless keep-id mapping and publishes management only on host loopback. It does not publish proxy ports.

Set initial browser credentials interactively using the same persistent config directory:

```sh
read -r -s -p 'Web password: ' chetor_password; printf '\n'
printf '%s\n' "$chetor_password" | podman run --rm -i --userns=keep-id:uid=1000,gid=1000 -v "$HOME/.local/share/chetor/config:/workspace/config:Z" localhost/chetor:0.1.0-alpha.26 set-web-credentials USERNAME
unset chetor_password
```

Review ownership and permissions before starting. Use HTTPS or an SSH tunnel for browser access; do not expose the management listener directly to an untrusted network. The image must be verified before production use.

## GHCR release images

Run the public standalone installer from glessen:

```sh
wget -O install.sh https://raw.githubusercontent.com/ousioo/chetor/main/install.sh
bash install.sh
```

No arguments opens `Start / Exit`. `Start` presents `Direct / HTTP proxy`; proxy host and port default to `127.0.0.1` and `10808` when left empty. The installer checks the selected route against GHCR, reads the public `alpha` release manifest through GHCR's authenticated token and manifest endpoints, and obtains its trusted `Docker-Content-Digest`. Podman pulls that immutable digest; the installer checks the pulled repository digest and image version label before showing the installation review. Proxy settings are passed only for that selected route. No source repository, Tor, Xray, crates.io or Debian repository connectivity is required by normal installation.

Image acquisition works without an execution opt-in. Installation remains gated until live acceptance verifies the candidate image and safe gateway initialization. Installation still rejects an existing container, storage path or occupied port, uses rootless Podman and publishes management on `127.0.0.1` only. The `alpha` and version tags move only after all CI checks pass; every workflow run also publishes a unique `build-<run-id>-<attempt>` identifier and records its immutable registry digest with source and dependency metadata. Alpha builds never update `latest`.

```sh
RUN_ID=$(date -u +%Y%m%dT%H%M%SZ)
IMAGE=ghcr.io/ousioo/chetor@sha256:PASTE_64_HEX_DIGEST_FROM_INSTALLER
STORAGE="$HOME/.local/share/acceptance-$RUN_ID"
PORT=28789
test ! -e "$STORAGE"
! ss -H -ltn "sport = :$PORT" | grep -q .
CHETOR_ENABLE_UNVERIFIED_INSTALL=1 bash install.sh --install "$IMAGE" podman-rootless "$PORT" "$STORAGE" acceptance now
curl --noproxy '' --fail --max-time 5 "http://127.0.0.1:$PORT/"
podman stop "chetor-acceptance-$RUN_ID"
podman rm "chetor-acceptance-$RUN_ID"
rm -rf -- "$STORAGE"
```

Copy the reviewed immutable digest reference displayed by the installer into `IMAGE` before running the command. This opt-in applies to this shell command only. Do not select `boot` for isolated acceptance. Remove only the uniquely named acceptance container and storage after recording results.
The command prompts for the web password twice and asks for installation confirmation.

`install.sh --acquire MODE RUNTIME CONNECTIVITY SOURCE EXPECTED [--proxy-auth]` performs acquisition only; it does not install or start CHETOR. Runtime acquisition and installation are currently restricted to local rootless Podman. Registry acquisition requires an immutable SHA256 reference plus the same expected digest. Archive import remains offline. Developer source builds remain supported and retain their isolated rootless proxy routing behavior.

* Registry: `--acquire registry podman-rootless direct registry.example/chetor@sha256:... sha256:...`. Supply the full trusted digest twice; the pulled image's repository digest is checked. Replace `direct` with `http://host:port`, `https://host:port`, or `socks5h://host:port`. HTTP proxy credentials are prompted after HTTP 407. Add `--proxy-auth` to prompt before acquisition, including for SOCKS5 authentication. Credentials never appear in the configured proxy address, curl arguments, or installer logs; child Podman processes receive an authenticated proxy URL through their environment. Other runtimes remain disabled.
* Archive: `--acquire archive podman-rootless offline /path/image.tar ARCHIVE_SHA256`. Obtain the expected SHA256 through a trusted channel. This verifies archive bytes, not publisher identity. Import failure is reported without deleting other local images. Review the archive and use isolated image storage when existing tags must be preserved.
* Build: `--acquire build podman-rootless direct /path/to/checkout localhost/chetor:0.1.0-alpha.26`. The requested tag must not exist. Replace `direct` with a supported proxy URL to route both host connectivity checks and build-container downloads through it. Podman build receives proxy variables explicitly. For rootless builds, the installer selects a private `slirp4netns` network with `allow_host_loopback=true`; a `127.0.0.1`, `localhost` or `[::1]` HTTP proxy is rewritten inside the build to Podman's `host.containers.internal` gateway alias. This permits the build namespace to reach glessen's loopback proxy without host networking or persistent host changes. Other host services remain inaccessible through container loopback. Proxy variables use Podman's built-in `--http-proxy` handling and are not declared as Containerfile `ARG` or `ENV`. Image config/history inspection remains a required live acceptance check; fixtures cannot prove resulting image metadata. Builds use a unique temporary tag, validate the resulting image ID, tag the requested name only after validation, and remove temporary tags after failed attempts. This is not a reproducible-build attestation.

Installer installation is offline-only: the selected image must already exist locally. Podman `run` and Quadlet use `Pull=never`; no registry lookup or pull occurs during installation. A verified archive can therefore be imported before installation without network access.

Host connectivity is checked separately before online acquisition. It does not prove build-container or runtime connectivity. Pull and build operations are limited to three attempts of 600 seconds each; no resume support is provided. Runtime output is suppressed and failures are sanitized. These paths have mocked tests only; none has been live-verified.

### Prepare transfer and run isolated live acceptance on glessen

From the source checkout host, create a deterministic source context. It contains the Containerfile, build inputs, standalone installer and its source modules; private runtime configuration, Git metadata and local build output are excluded. The tarball has normalized owner, timestamp, ordering and gzip metadata. Its SHA256 sidecar verifies transfer bytes.

```sh
python3 scripts/check-installer-bundle.py
scripts/package-glessen-source.sh /tmp/chetor-glessen-context.tar.gz
scp /tmp/chetor-glessen-context.tar.gz /tmp/chetor-glessen-context.tar.gz.sha256 glessen:/tmp/
```

On glessen, verify and unpack the transfer, confirm local rootless Podman and free test port, then build through the verified HTTP proxy. `slirp4netns` keeps build networking namespaced while allowing the build to reach the proxy listening on host loopback. The command doesn't change host networking, DNS, firewall or proxy configuration.

```sh
ssh glessen
mkdir -m 700 -p "$HOME/chetor-glessen-acceptance"
cd /tmp
sha256sum -c chetor-glessen-context.tar.gz.sha256
mkdir -m 700 "$HOME/chetor-glessen-acceptance/source"
tar --no-same-owner --no-same-permissions -xzf /tmp/chetor-glessen-context.tar.gz -C "$HOME/chetor-glessen-acceptance/source"
cd "$HOME/chetor-glessen-acceptance/source"
podman info --format '{{.Host.Security.Rootless}}'
ss -H -ltn 'sport = :28789'
CHETOR_BUILD_NO_CACHE=1 ./install.sh --acquire build podman-rootless http://127.0.0.1:10808 "$PWD" localhost/chetor:glessen-acceptance
```

`ss` must print no listener. Acquisition may prompt for proxy credentials after HTTP 407. It performs route-specific connectivity checks, then downloads and checksum-verifies Tor Expert Bundle and Xray during the container build. No Debian APT repository access is used. Build failures leave no requested image tag. `CHETOR_BUILD_NO_CACHE=1` forces the acceptance build to rerun every Containerfile step and exercise proxy routing for downloads.

Before installation, inspect image metadata for proxy values. Proxy checks are fixture-tested; these image checks require glessen's live build:

```sh
if podman image inspect --format '{{json .Config.Env}}' localhost/chetor:glessen-acceptance | grep -Eiq 'proxy|10808'; then echo 'Proxy setting found in image environment' >&2; exit 1; fi
if podman history --no-trunc localhost/chetor:glessen-acceptance | grep -Eiq 'proxy|10808|host.containers.internal'; then echo 'Proxy setting found in image history' >&2; exit 1; fi
```

Confirm neither output contains `proxy`, `127.0.0.1:10808`, `host.containers.internal:10808`, or proxy credentials. Runtime config is still absent from the source archive and image.

For the isolated installation acceptance, use a unique storage directory and name, a free loopback port, and manual startup first. The installer asks for the web password twice. The explicit opt-in enables the currently unverified install path only for this isolated acceptance image; installer checks still reject existing containers or storage, and installation uses `Pull=never`.

```sh
RUN_ID=$(date -u +%Y%m%dT%H%M%SZ)
STORAGE="$HOME/.local/share/first-test-$RUN_ID"
PORT=28789
IMAGE=localhost/chetor:glessen-acceptance
CHETOR_ENABLE_UNVERIFIED_INSTALL=1 ./install.sh --install "$IMAGE" podman-rootless "$PORT" "$STORAGE" acceptance now
podman ps --filter "name=chetor-first-test-$RUN_ID"
curl --noproxy '' --fail --max-time 5 "http://127.0.0.1:$PORT/"
```

After recording acceptance results, remove only this test container and its uniquely named test storage:

```sh
podman stop "chetor-first-test-$RUN_ID"
podman rm "chetor-first-test-$RUN_ID"
rm -rf -- "$STORAGE"
```

Do not run these commands against Lenny. No live glessen build or installation has been performed from this workspace.
