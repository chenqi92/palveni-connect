#!/usr/bin/env python3
"""Packages Gradle's staging-deploy Maven directory into a Sonatype Central Portal bundle
and optionally uploads it via the Central Portal Publisher API."""

from __future__ import annotations

import base64
import hashlib
import os
import pathlib
import sys
import urllib.error
import urllib.request
import uuid
import zipfile

HASH_EXTS = {".md5", ".sha1", ".sha256", ".sha512", ".asc"}


def ensure_checksums(staging_dir: pathlib.Path) -> None:
    for path in sorted(staging_dir.rglob("*")):
        if not path.is_file():
            continue
        if path.name.startswith("maven-metadata.xml"):
            continue
        if path.suffix in HASH_EXTS:
            continue
        data = path.read_bytes()
        for algo in ("md5", "sha1", "sha256", "sha512"):
            chk_path = path.with_name(f"{path.name}.{algo}")
            if not chk_path.exists():
                digest = hashlib.new(algo, data).hexdigest()
                chk_path.write_text(digest, encoding="ascii")


def create_bundle_zip(staging_dir: pathlib.Path, bundle_zip: pathlib.Path) -> None:
    ensure_checksums(staging_dir)
    bundle_zip.parent.mkdir(parents=True, exist_ok=True)
    if bundle_zip.exists():
        bundle_zip.unlink()

    with zipfile.ZipFile(bundle_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for path in sorted(staging_dir.rglob("*")):
            if not path.is_file():
                continue
            if path.name.startswith("maven-metadata.xml"):
                continue
            rel = path.relative_to(staging_dir).as_posix()
            zf.write(path, rel)


def upload_to_central_portal(bundle_zip: pathlib.Path, name: str) -> None:
    username = os.environ.get("MAVEN_USERNAME", "").strip()
    password = os.environ.get("MAVEN_PASSWORD", "").strip()
    if not username or not password:
        raise RuntimeError("MAVEN_USERNAME and MAVEN_PASSWORD are required for Central Portal upload")

    token = base64.b64encode(f"{username}:{password}".encode("utf-8")).decode("ascii")
    boundary = f"----PalveniCentralBoundary{uuid.uuid4().hex}"
    file_bytes = bundle_zip.read_bytes()

    body = bytearray()
    body.extend(f"--{boundary}\r\n".encode("ascii"))
    body.extend(
        f'Content-Disposition: form-data; name="bundle"; filename="{bundle_zip.name}"\r\n'.encode("utf-8")
    )
    body.extend(b"Content-Type: application/octet-stream\r\n\r\n")
    body.extend(file_bytes)
    body.extend(f"\r\n--{boundary}--\r\n".encode("ascii"))

    url = f"https://central.sonatype.com/api/v1/publisher/upload?name={name}&publishingType=AUTOMATIC"
    req = urllib.request.Request(
        url,
        data=bytes(body),
        method="POST",
        headers={
            "Authorization": f"Bearer {token}",
            "Content-Type": f"multipart/form-data; boundary={boundary}",
            "User-Agent": "palveni-connect-publisher/1.0",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=120) as resp:
            deployment_id = resp.read().decode("utf-8", errors="replace").strip()
            print(f"Uploaded to Sonatype Central Portal (deploymentId={deployment_id})")
    except urllib.error.HTTPError as err:
        detail = err.read().decode("utf-8", errors="replace")
        if err.code == 409 or "already exists" in detail.lower():
            print(f"Version already exists on Maven Central, skipping ({detail})")
            return
        raise RuntimeError(f"Central Portal upload failed (HTTP {err.code}): {detail}") from err


def main() -> int:
    if len(sys.argv) < 3:
        print(
            "usage: make-central-bundle.py <staging-dir> <out-bundle.zip> [--upload <deployment-name>]",
            file=sys.stderr,
        )
        return 1
    staging = pathlib.Path(sys.argv[1])
    out_zip = pathlib.Path(sys.argv[2])
    create_bundle_zip(staging, out_zip)
    print(f"Built Central Portal bundle: {out_zip} ({out_zip.stat().st_size} bytes)")

    if len(sys.argv) >= 5 and sys.argv[3] == "--upload":
        upload_to_central_portal(out_zip, sys.argv[4])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
