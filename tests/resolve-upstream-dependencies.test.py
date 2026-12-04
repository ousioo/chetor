#!/usr/bin/env python3
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
import sys

sys.dont_write_bytecode = True
root = Path(__file__).resolve().parents[1]
spec = spec_from_file_location("resolver", root / "scripts/resolve-upstream-dependencies.py")
resolver = module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(resolver)

tor_hash = "a3fae0d3c263b81ba09e3446bd2af92bc9f8f6edf5bd8f16ab666c6140dc29f7"
filename = "tor-expert-bundle-linux-x86_64-16.0.3.tar.gz"
assert resolver.tor_signed_sha256(f"{tor_hash}  {filename}\n", filename) == tor_hash
try:
    resolver.tor_signed_sha256(f"{tor_hash}  {filename}\n{tor_hash}  {filename}\n", filename)
except RuntimeError:
    pass
else:
    raise AssertionError("duplicate Tor checksum entries were accepted")

xray_hash = "b" * 64
assert resolver.xray_release_sha256(f"SHA256 (Xray-linux-64.zip) = {xray_hash}\n") == xray_hash
assert resolver.xray_release_sha256(f"SHA2-256: {xray_hash}\nSHA2-512: {'c' * 128}\n") == xray_hash
assert resolver.xray_release_sha256(f"{xray_hash}  Xray-linux-64.zip\n") == xray_hash
try:
    resolver.xray_release_sha256(f"SHA256 (Xray-linux-64.zip) = {'a' * 64}\nSHA256 (Xray-linux-64.zip) = {'c' * 64}\n")
except RuntimeError:
    pass
else:
    raise AssertionError("ambiguous Xray checksum entries were accepted")
print("upstream checksum parser fixture checks passed")
