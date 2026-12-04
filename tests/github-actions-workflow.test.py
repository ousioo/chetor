#!/usr/bin/env python3
from pathlib import Path
import re

root = Path(__file__).resolve().parents[1]
path = root / ".github/workflows/container.yml"
source = path.read_text()
try:
    import yaml
except ImportError:
    yaml = None
if yaml is not None:
    workflow = yaml.load(source, Loader=yaml.BaseLoader)
    assert workflow["on"]["push"]["branches"] == ["main"]
    assert "workflow_dispatch" in workflow["on"]
    assert workflow["on"]["schedule"][0]["cron"]
    assert workflow["permissions"]["contents"] == "read"
    job = workflow["jobs"]["build-and-publish"]
    assert job["permissions"]["packages"] == "write"
    actions = [step["uses"] for step in job["steps"] if "uses" in step]
else:
    actions = re.findall(r"^\s+uses: (\S+)", source, re.M)
assert actions and all(re.fullmatch(r"[^@]+@[0-9a-f]{40}", action) for action in actions)
for required in (
    "scripts/resolve-upstream-dependencies.py",
    "gpg --batch --verify",
    "TOR_CHECKSUMS_SIGNATURE",
    "sha256sum -c -",
    "cargo test --locked",
    "tests/install-tui-pty.test.py",
    "--platform linux/amd64",
    "org.opencontainers.image.version",
    "docker history --no-trunc",
    "--network none",
    "ghcr.io/ousioo/chetor",
    '"$image:alpha"',
    '"$image:latest"',
    "actions/cache/restore@",
    "actions/cache/save@",
    "actions/upload-artifact@",
    'build_id=\"build-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT\"',
    '"$CHETOR_VERSION" == *alpha* || "$CHETOR_VERSION" == *beta*',
    'elif [[ "$CHETOR_VERSION" != *-* ]]',
    "github.ref == 'refs/heads/main'",
):
    assert required in source, required
assert "apt-get" not in source
print("GitHub Actions workflow validation passed")
