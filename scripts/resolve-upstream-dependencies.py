#!/usr/bin/env python3
"""Resolve and verify current official Tor Expert Bundle and Xray release metadata."""

from __future__ import annotations

import hashlib
import html
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urljoin
from urllib.request import Request, urlopen

TOR_INDEX = "https://download.torproject.org/tor/"
XRAY_API = "https://api.github.com/repos/XTLS/Xray-core/releases/latest"
TOR_DOMAIN = "https://dist.torproject.org/"
XRAY_DOMAIN = "https://github.com/XTLS/Xray-core/releases/download/"


class Links(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.hrefs: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "a":
            href = dict(attrs).get("href")
            if href:
                self.hrefs.append(html.unescape(href))


def get(url: str, accept: str = "*/*") -> bytes:
    headers = {"User-Agent": "CHETOR dependency resolver", "Accept": accept}
    token = os.environ.get("GITHUB_TOKEN", "")
    if url.startswith("https://api.github.com/") and token:
        headers["Authorization"] = f"Bearer {token}"
    request = Request(url, headers=headers)
    with urlopen(request, timeout=60) as response:
        return response.read()


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def tor_signed_sha256(checksum_list: str, filename: str) -> str:
    matches = re.findall(rf"(?m)^([a-f0-9]{{64}})\s+{re.escape(filename)}\s*$", checksum_list)
    if len(matches) != 1:
        raise RuntimeError(f"Official Tor checksum list lacks one SHA256 entry for {filename}")
    return matches[0]


def xray_release_sha256(checksum_text: str, filename: str = "Xray-linux-64.zip") -> str:
    escaped = re.escape(filename)
    patterns = [
        rf"(?im)^\s*SHA2-256\s*=\s*([a-f0-9]{{64}})\s*$",
        rf"(?im)^\s*SHA2-256\s*:\s*([a-f0-9]{{64}})\s*$",
        rf"(?im)^\s*SHA256\s*\(\s*{escaped}\s*\)\s*=\s*([a-f0-9]{{64}})\s*$",
        rf"(?im)^\s*([a-f0-9]{{64}})\s+\*?{escaped}\s*$",
    ]
    matches = [m.group(1) for pattern in patterns for m in re.finditer(pattern, checksum_text)]
    if len(set(matches)) != 1:
        raise RuntimeError("Official Xray checksum asset lacks one unambiguous SHA256 entry")
    return matches[0]


def resolve_tor(output: Path) -> dict[str, str]:
    page = get(TOR_INDEX).decode("utf-8", "replace")
    text = re.sub(r"<[^>]*>", " ", page)
    text = html.unescape(text).replace("\u200f", " ").replace("\u200e", " ")
    stable = re.search(r"\b(\d+\.\d+\.\d+)\s*\(\s*tor\s+(\d+\.\d+\.\d+(?:\.\d+)?)\s*\)\s*Stable", text, re.I)
    if not stable:
        raise RuntimeError("Official Tor download page did not expose a stable Expert Bundle version")
    bundle_version, tor_version = stable.groups()
    filename = f"tor-expert-bundle-linux-x86_64-{bundle_version}.tar.gz"
    parser = Links()
    parser.feed(page)
    matches = [urljoin(TOR_INDEX, link) for link in parser.hrefs if link.endswith(filename)]
    matches = [url for url in matches if url.startswith(TOR_DOMAIN)]
    if len(set(matches)) != 1:
        raise RuntimeError(f"Expected one official Tor archive link for {bundle_version}")
    url = matches[0]
    archive = get(url)
    archive_path = output / filename
    archive_path.write_bytes(archive)
    signature_url = url + ".asc"
    (output / (filename + ".asc")).write_bytes(get(signature_url))
    checksum_url = urljoin(url, "sha256sums-signed-build.txt")
    checksum_signature_url = checksum_url + ".asc"
    checksum_list = get(checksum_url).decode("utf-8", "replace")
    (output / "tor-sha256sums-signed-build.txt").write_text(checksum_list)
    (output / "tor-sha256sums-signed-build.txt.asc").write_bytes(get(checksum_signature_url))
    expected_hash = tor_signed_sha256(checksum_list, filename)
    archive_hash = sha256(archive)
    if expected_hash != archive_hash:
        raise RuntimeError("Official Tor signed checksum list does not match the Expert Bundle archive")
    lyrebird_version = ""
    with tempfile.TemporaryDirectory(prefix="chetor-tor-release-") as temp:
        subprocess.run(["tar", "-xzf", str(archive_path), "-C", temp], check=True)
        tor = Path(temp) / "tor/tor"
        lyrebird = Path(temp) / "tor/pluggable_transports/lyrebird"
        if not tor.is_file() or not lyrebird.is_file():
            raise RuntimeError("Tor Expert Bundle lacks expected Tor or Lyrebird executables")
        env = dict(os.environ, LD_LIBRARY_PATH=str(tor.parent))
        tor_process = subprocess.run([str(tor), "--version"], env=env, check=True, text=True, capture_output=True)
        tor_output = tor_process.stdout + tor_process.stderr
        if not re.search(rf"Tor(?: version)?\s+{re.escape(tor_version)}\b", tor_output):
            raise RuntimeError(
                f"Tor Expert Bundle reports {tor_output.strip()!r}; official download page reports Tor {tor_version}"
            )
        process = subprocess.run([str(lyrebird), "-version"], check=True, text=True, capture_output=True)
        lyrebird_output = process.stdout + process.stderr
        match = re.search(r"(?i)lyrebird[^0-9]*([0-9]+\.[0-9]+\.[0-9]+)", lyrebird_output)
        if not match:
            raise RuntimeError("Lyrebird executable did not report a parseable version")
        lyrebird_version = match.group(1)
    return {
        "tor_expert_version": bundle_version,
        "tor_version": tor_version,
        "lyrebird_version": lyrebird_version,
        "tor_expert_url": url,
        "tor_expert_sha256": archive_hash,
        "tor_signature_url": signature_url,
        "tor_checksum_url": checksum_url,
        "tor_checksum_signature_url": checksum_signature_url,
    }


def resolve_xray() -> dict[str, str]:
    release = json.loads(get(XRAY_API, "application/vnd.github+json"))
    tag = release.get("tag_name", "")
    if release.get("prerelease") or release.get("draft") or not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise RuntimeError("GitHub latest Xray release is not a stable semantic version")
    version = tag[1:]
    url = f"{XRAY_DOMAIN}{tag}/Xray-linux-64.zip"
    if not any(asset.get("name") == "Xray-linux-64.zip" for asset in release.get("assets", [])):
        raise RuntimeError("Official Xray release lacks the linux amd64 archive")
    digest_text = get(url + ".dgst").decode("utf-8", "replace")
    return {"xray_version": version, "xray_url": url, "xray_sha256": xray_release_sha256(digest_text)}


def main() -> int:
    output = Path(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="chetor-deps-"))
    output.mkdir(parents=True, exist_ok=True)
    metadata = {**resolve_tor(output), **resolve_xray()}
    metadata["source_revision"] = os.environ.get("GITHUB_SHA", "local")
    with open("Cargo.toml", "rb") as cargo_file:
        metadata["chetor_version"] = tomllib.load(cargo_file)["package"]["version"]
    (output / "resolved-dependencies.json").write_text(json.dumps(metadata, indent=2, sort_keys=True) + "\n")
    github_output = os.environ.get("GITHUB_OUTPUT")
    if github_output:
        with open(github_output, "a", encoding="utf-8") as handle:
            for key, value in metadata.items():
                if "\n" in value or "\r" in value:
                    raise RuntimeError(f"unsafe output value for {key}")
                handle.write(f"{key}={value}\n")
    for key, value in metadata.items():
        print(f"{key}={value}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"dependency resolution failed: {error}", file=sys.stderr)
        raise SystemExit(1)
