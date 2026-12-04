#!/usr/bin/env python3
"""Prepare reversible CHETOR production bridge recovery; never starts services."""

from __future__ import annotations

import argparse
import copy
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import stat
import sys


ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "config/bridges.txt"
BRIDGE_TARGET = ROOT / "config/production-0.2.0/bridges.txt"
SCORE_TARGET = ROOT / "data/production-0.2.0/bridge-scores.json"
SETTINGS_TARGET = ROOT / "config/production-0.2.0/chetor.toml"
BACKUP_ROOT = Path.home() / ".local/share/chetor-backups"
TARGETS = {
    "bridges.txt": BRIDGE_TARGET,
    "bridge-scores.json": SCORE_TARGET,
    "chetor.toml": SETTINGS_TARGET,
}
REQUIRED_SCORE_FIELDS = {
    "id",
    "value",
    "successes",
    "connection_failures",
    "bootstrap_failures",
    "completed_tests",
    "tester_tests",
    "history",
    "rejected_at",
    "rejection_reason",
}


class RecoveryError(Exception):
    pass


def canonical_param(value: str) -> str:
    if not value.startswith("url="):
        return value
    url = value[4:]
    if "://" not in url:
        return value
    scheme, tail = url.split("://", 1)
    end = min((tail.find(c) for c in "/?#" if c in tail), default=len(tail))
    authority, suffix = tail[:end], tail[end:]
    if "@" in authority:
        user, host_port = authority.rsplit("@", 1)
        user = user + "@"
    else:
        user, host_port = "", authority
    if host_port.startswith("[") and "]" in host_port:
        close = host_port.index("]")
        host_port = host_port[1:close].lower() + host_port[close + 1 :]
        host_port = "[" + host_port
    elif ":" in host_port:
        host, port = host_port.rsplit(":", 1)
        host_port = f"{host.lower()}:{port}" if port.isdigit() else host_port.lower()
    else:
        host_port = host_port.lower()
    return f"url={scheme.lower()}://{user}{host_port}{suffix}"


def canonical_bridge(raw: str) -> str:
    line = raw.strip()
    if not line or line.startswith("#"):
        raise RecoveryError("blank or comment line is not a bridge")
    if line.startswith("Bridge ") or line.startswith("bridge "):
        line = line.split(None, 1)[1].strip()
    parts = line.split()
    if len(parts) < 3:
        raise RecoveryError("bridge line lacks required fields")
    transport, endpoint, *params = parts
    transport = transport.lower()
    if transport not in {"obfs4", "webtunnel"}:
        raise RecoveryError("unsupported bridge transport")
    if endpoint.startswith("["):
        match = re.fullmatch(r"\[([^]]+)\]:(\d+)", endpoint)
        if not match:
            raise RecoveryError("invalid IPv6 endpoint")
        host, port_text = match.groups()
    else:
        if ":" not in endpoint:
            raise RecoveryError("endpoint lacks port")
        host, port_text = endpoint.rsplit(":", 1)
    try:
        port = int(port_text)
    except ValueError as exc:
        raise RecoveryError("invalid endpoint port") from exc
    if not host or not 1 <= port <= 65535:
        raise RecoveryError("invalid endpoint")
    host = host.lower()
    formatted_host = f"[{host}]" if ":" in host else host
    params = [canonical_param(param) for param in params]
    if transport == "obfs4" and not any(param.startswith("cert=") for param in params):
        raise RecoveryError("obfs4 bridge missing cert")
    urls = [param[4:] for param in params if param.startswith("url=")]
    if transport == "webtunnel" and not urls:
        raise RecoveryError("WebTunnel bridge missing url")
    if urls:
        url = urls[0]
        if "://" not in url or not url.split("://", 1)[1].split("/", 1)[0].split("?", 1)[0].split("#", 1)[0]:
            raise RecoveryError("invalid WebTunnel URL")
    params.sort(key=lambda item: tuple(item.split("=", 1)) if "=" in item else (item, ""))
    return f"Bridge {transport} {formatted_host}:{port} {' '.join(params)}"


def bridge_id(canonical: str) -> str:
    transport = canonical.split(None, 2)[1]
    value = 0xCBF29CE484222325
    for byte in canonical.encode("utf-8"):
        value = ((value ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{transport}:{value:016x}"


def read_inventory(path: Path) -> tuple[bytes, set[str]]:
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        raise RecoveryError(f"cannot read inventory source: {path}") from exc
    canonical: list[str] = []
    seen: set[str] = set()
    invalid = 0
    duplicates = 0
    for raw in text.splitlines():
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        try:
            line = canonical_bridge(raw)
        except RecoveryError:
            invalid += 1
            continue
        identifier = bridge_id(line)
        if identifier in seen:
            duplicates += 1
            continue
        canonical.append(line)
        seen.add(identifier)
    if invalid or duplicates:
        raise RecoveryError(
            f"source inventory has {invalid} invalid and {duplicates} duplicate entries; no changes made"
        )
    if len(canonical) < 4:
        raise RecoveryError("at least four unique valid bridges required; no changes made")
    return path.read_bytes(), seen


def load_scores(path: Path) -> dict:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise RecoveryError("production score file unreadable or invalid JSON") from exc
    if not isinstance(data, dict) or not isinstance(data.get("entries"), list):
        raise RecoveryError("unexpected production score file shape")
    ids: set[str] = set()
    for entry in data["entries"]:
        if not isinstance(entry, dict) or not REQUIRED_SCORE_FIELDS.issubset(entry):
            raise RecoveryError("score record lacks expected persisted fields")
        identifier = entry["id"]
        if not isinstance(identifier, str) or identifier in ids:
            raise RecoveryError("score record IDs invalid or duplicated")
        if entry["rejected_at"] is not None and not isinstance(entry["rejected_at"], int):
            raise RecoveryError("rejected_at must be an integer epoch or null")
        if entry["rejection_reason"] is not None and not isinstance(entry["rejection_reason"], str):
            raise RecoveryError("rejection_reason must be a string or null")
        ids.add(identifier)
    return data


def update_scores(data: dict, restored_ids: set[str]) -> tuple[dict, int]:
    updated = copy.deepcopy(data)
    by_id = {entry["id"]: entry for entry in updated["entries"]}
    missing = restored_ids - by_id.keys()
    if missing:
        raise RecoveryError(
            f"{len(missing)} restored bridge IDs have no historical score; no changes made"
        )
    cleared = 0
    for identifier in restored_ids:
        entry = by_id[identifier]
        if entry["rejected_at"] is not None or entry["rejection_reason"] is not None:
            cleared += 1
            entry["rejected_at"] = None
            entry["rejection_reason"] = None
    for before, after in zip(data["entries"], updated["entries"], strict=True):
        before_copy = copy.deepcopy(before)
        before_copy["rejected_at"] = after["rejected_at"]
        before_copy["rejection_reason"] = after["rejection_reason"]
        if before_copy != after:
            raise RecoveryError("internal check: non-rejection score data would change")
    return updated, cleared


def settings_with_recovery_values(path: Path) -> bytes:
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        raise RecoveryError("production settings file unreadable") from exc
    effective = {"automatic_rotation": "true"}
    retained: list[str] = []
    for line in text.splitlines():
        match = re.match(r"\s*(auto_remove_low_score|automatic_rotation)\s*=", line)
        if match:
            key = match.group(1)
            value = line.split("=", 1)[1].split("#", 1)[0].strip().lower()
            effective[key] = value
            continue
        retained.append(line)
    if effective.get("automatic_rotation", "true") != "true":
        raise RecoveryError("automatic rotation is currently disabled; refusing to alter other behavior")
    retained.append("auto_remove_low_score = false")
    retained.append("automatic_rotation = true")
    return ("\n".join(retained).rstrip() + "\n").encode("utf-8")


def ensure_private_regular_file(path: Path) -> bytes:
    if path.is_symlink() or not path.is_file():
        raise RecoveryError(f"required regular file missing or symlinked: {path.name}")
    metadata = path.stat()
    if metadata.st_uid != os.geteuid():
        raise RecoveryError(f"run as the owner of production files: {path.name}")
    mode = stat.S_IMODE(metadata.st_mode)
    if mode & 0o077:
        raise RecoveryError(f"private file permissions too broad: {path.name}; require mode 0600")
    return path.read_bytes()


def atomic_write(path: Path, contents: bytes) -> None:
    if path.is_symlink() or not path.is_file():
        raise RecoveryError(f"refusing non-regular target: {path.name}")
    temp = path.with_name(f".{path.name}.recovery-{os.getpid()}-{secrets.token_hex(4)}")
    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(contents)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temp, path)
        directory_fd = os.open(path.parent, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
        try:
            os.fsync(directory_fd)
        finally:
            os.close(directory_fd)
    finally:
        try:
            temp.unlink()
        except FileNotFoundError:
            pass


def backup_files(destination: Path, contents: dict[str, bytes]) -> None:
    destination.mkdir(mode=0o700, parents=True, exist_ok=False)
    os.chmod(destination, 0o700)
    for name, payload in contents.items():
        path = destination / name
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "wb") as stream:
            stream.write(payload)
            stream.flush()
            os.fsync(stream.fileno())
    manifest = {
        "project_root": str(ROOT),
        "created_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "files": {name: hashlib.sha256(payload).hexdigest() for name, payload in contents.items()},
    }
    fd = os.open(destination / "manifest.json", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as stream:
        json.dump(manifest, stream, sort_keys=True)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())
    directory_fd = os.open(destination, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
    try:
        os.fsync(directory_fd)
    finally:
        os.close(directory_fd)


def compact_score_json(data: dict) -> bytes:
    rows = [json.dumps(entry, separators=(",", ":"), ensure_ascii=False) for entry in data["entries"]]
    return ("{\"entries\":[\n" + ",\n".join(rows) + "\n]}\n").encode("utf-8")


def prepare() -> tuple[dict[str, bytes], dict[str, str], str, int, int]:
    source_bytes = ensure_private_regular_file(SOURCE)
    _, restored_ids = read_inventory(SOURCE)
    original = {name: ensure_private_regular_file(path) for name, path in TARGETS.items()}
    expected = {name: hashlib.sha256(payload).hexdigest() for name, payload in original.items()}
    source_hash = hashlib.sha256(SOURCE.read_bytes()).hexdigest()
    scores = load_scores(SCORE_TARGET)
    updated_scores, cleared = update_scores(scores, restored_ids)
    settings = settings_with_recovery_values(SETTINGS_TARGET)
    bridge_bytes = source_bytes
    config_data = json.loads(compact_score_json(updated_scores))
    by_id = {entry["id"]: entry for entry in config_data["entries"]}
    eligible = sum(by_id[identifier]["rejected_at"] is None for identifier in restored_ids)
    if eligible != len(restored_ids) or eligible < 4:
        raise RecoveryError("post-recovery eligibility validation failed")
    if b"auto_remove_low_score = false" not in settings or b"automatic_rotation = true" not in settings:
        raise RecoveryError("post-recovery settings validation failed")
    planned = {
        "bridges.txt": bridge_bytes,
        "bridge-scores.json": compact_score_json(updated_scores),
        "chetor.toml": settings,
    }
    return planned, expected, source_hash, len(restored_ids), cleared


def ensure_private_backup_root() -> None:
    if BACKUP_ROOT.is_symlink():
        raise RecoveryError("backup root is a symlink")
    if not BACKUP_ROOT.exists():
        BACKUP_ROOT.mkdir(mode=0o700, parents=True)
        os.chmod(BACKUP_ROOT, 0o700)
    if not BACKUP_ROOT.is_dir():
        raise RecoveryError("backup root must be a private directory (mode 0700)")
    metadata = BACKUP_ROOT.stat()
    if metadata.st_uid != os.geteuid() or stat.S_IMODE(metadata.st_mode) & 0o077:
        raise RecoveryError("backup root must be a private directory (mode 0700)")


def apply(planned: dict[str, bytes], expected: dict[str, str], source_hash: str) -> Path:
    ensure_private_backup_root()
    stamp = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    backup = BACKUP_ROOT / f"production-recovery-{stamp}"
    originals = {name: ensure_private_regular_file(path) for name, path in TARGETS.items()}
    if any(hashlib.sha256(originals[name]).hexdigest() != expected[name] for name in TARGETS):
        raise RecoveryError("production files changed after validation; rerun dry-run")
    if hashlib.sha256(SOURCE.read_bytes()).hexdigest() != source_hash:
        raise RecoveryError("inventory source changed after validation; rerun dry-run")
    backup_files(backup, originals)
    try:
        for name, path in TARGETS.items():
            atomic_write(path, planned[name])
    except Exception as failure:
        rollback_errors = []
        for name in reversed(tuple(TARGETS)):
            try:
                atomic_write(TARGETS[name], originals[name])
            except Exception as rollback_failure:
                rollback_errors.append(f"{name}: {rollback_failure}")
        if rollback_errors:
            raise RecoveryError(
                f"write failed; automatic restoration incomplete; backup retained at {backup}; "
                + "; ".join(rollback_errors)
            ) from failure
        raise
    return backup


def rollback(backup: Path) -> Path:
    if backup.is_symlink() or not backup.is_dir():
        raise RecoveryError("rollback backup directory missing or symlinked")
    try:
        manifest_path = backup / "manifest.json"
        manifest = json.loads(ensure_private_regular_file(manifest_path).decode("utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError, RecoveryError) as exc:
        raise RecoveryError("rollback manifest unreadable") from exc
    if manifest.get("project_root") != str(ROOT) or set(manifest.get("files", {})) != set(TARGETS):
        raise RecoveryError("rollback manifest does not match this project")
    saved: dict[str, bytes] = {}
    for name in TARGETS:
        source = backup / name
        payload = ensure_private_regular_file(source)
        if hashlib.sha256(payload).hexdigest() != manifest["files"][name]:
            raise RecoveryError(f"rollback backup integrity check failed: {name}")
        saved[name] = payload
    current = {name: ensure_private_regular_file(path) for name, path in TARGETS.items()}
    ensure_private_backup_root()
    safety = BACKUP_ROOT / f"pre-rollback-{dt.datetime.now(dt.timezone.utc).strftime('%Y%m%dT%H%M%SZ')}"
    backup_files(safety, current)
    try:
        for name, path in TARGETS.items():
            atomic_write(path, saved[name])
    except Exception as failure:
        rollback_errors = []
        for name in reversed(tuple(TARGETS)):
            try:
                atomic_write(TARGETS[name], current[name])
            except Exception as rollback_failure:
                rollback_errors.append(f"{name}: {rollback_failure}")
        if rollback_errors:
            raise RecoveryError(
                "rollback failed; pre-rollback safety copy retained at "
                + str(safety)
                + "; "
                + "; ".join(rollback_errors)
            ) from failure
        raise
    return safety


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--apply", action="store_true", help="write recovery files; requires confirmations")
    mode.add_argument("--rollback", type=Path, metavar="BACKUP_DIR", help="restore exact pre-recovery files")
    parser.add_argument("--confirm-image-support", action="store_true", help="attest installed image honors auto_remove_low_score")
    parser.add_argument("--confirm-inventory-source", action="store_true", help="attest config/bridges.txt is approved production inventory")
    parser.add_argument("--confirm-rollback", action="store_true", help="confirm exact backup restoration")
    args = parser.parse_args()
    try:
        if args.rollback:
            if not args.confirm_rollback:
                raise RecoveryError("rollback requires --confirm-rollback")
            safety = rollback(args.rollback)
            print(f"Rollback complete. Pre-rollback safety backup: {safety}")
            return 0
        planned, expected, source_hash, restored, cleared = prepare()
        if not args.apply:
            print(f"Dry run valid. Bridges: {restored}; rejection records cleared: {cleared}; eligible after recovery: {restored}.")
            print("No files changed. Apply requires image-support and inventory-source confirmations.")
            return 0
        if not args.confirm_image_support or not args.confirm_inventory_source:
            raise RecoveryError("apply requires --confirm-image-support and --confirm-inventory-source")
        backup = apply(planned, expected, source_hash)
        print(f"Recovery files written. Bridges restored: {restored}; rejection records cleared: {cleared}; eligible: {restored}.")
        print(f"Restricted rollback backup: {backup}")
        return 0
    except RecoveryError as exc:
        print(f"Recovery refused: {exc}", file=sys.stderr)
        return 2
    except OSError as exc:
        print(f"Recovery I/O failed: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
