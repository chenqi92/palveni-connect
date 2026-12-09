"""Persistent local identity, session, and node-lock helper for Palveni Connect."""

from __future__ import annotations

import base64
import json
import os
import pathlib
import socket
import sys
from typing import Iterable, Optional

from .palveni_connect_ffi import (
    ConnectClient,
    ConnectLockKey,
    ConnectSession,
    generate_device_secret,
    generate_lock_key,
    lock_key_from_secret,
    sign_device_certificate,
)


def _default_keychain_path(service: str = "default") -> pathlib.Path:
    safe = "".join(c if (c.isalnum() or c in "._-") else "_" for c in service) or "default"
    if sys.platform == "darwin":
        base = pathlib.Path.home() / "Library" / "Application Support" / "palveni-connect"
    elif sys.platform == "win32":
        local = os.environ.get("LOCALAPPDATA") or os.environ.get("APPDATA")
        base = (pathlib.Path(local) if local else pathlib.Path.home()) / "palveni-connect"
    else:
        xdg = os.environ.get("XDG_CONFIG_HOME")
        base = (pathlib.Path(xdg) if xdg else (pathlib.Path.home() / ".config")) / "palveni-connect"
    return base / f"{safe}.json"


class FileKeychain:
    """Stores a Python client's device secret, session token, device id, and certificates."""

    def __init__(self, path: str | os.PathLike[str] | None = None, *, service: str = "default") -> None:
        self.path = pathlib.Path(path) if path is not None else _default_keychain_path(service)

    def _load(self) -> dict[str, object]:
        if not self.path.exists():
            return {}
        try:
            data = json.loads(self.path.read_text(encoding="utf-8"))
            return data if isinstance(data, dict) else {}
        except (OSError, ValueError):
            return {}

    def _save(self, payload: dict[str, object]) -> None:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        if sys.platform != "win32":
            try:
                os.chmod(self.path.parent, 0o700)
            except OSError:
                pass
        tmp = self.path.with_suffix(self.path.suffix + ".tmp")
        encoded = json.dumps(payload, indent=2, sort_keys=True).encode("utf-8")
        flags = os.O_WRONLY | os.O_CREAT | os.O_TRUNC
        fd = os.open(tmp, flags, 0o600)
        try:
            os.write(fd, encoded)
            os.fsync(fd)
        finally:
            os.close(fd)
        os.replace(tmp, self.path)

    def device_secret(self) -> bytes:
        state = self._load()
        raw = state.get("device_secret")
        if isinstance(raw, str):
            try:
                decoded = base64.b64decode(raw)
                if len(decoded) == 32:
                    return decoded
            except ValueError:
                pass
        secret = bytes(generate_device_secret())
        state["device_secret"] = base64.b64encode(secret).decode("ascii")
        self._save(state)
        return secret

    def session_token(self) -> Optional[str]:
        val = self._load().get("session_token")
        return val if isinstance(val, str) and val else None

    def set_session_token(self, token: Optional[str]) -> None:
        state = self._load()
        if token:
            state["session_token"] = token
        else:
            state.pop("session_token", None)
        self._save(state)

    def device_id(self) -> Optional[str]:
        val = self._load().get("device_id")
        return val if isinstance(val, str) and val else None

    def set_device_id(self, device_id: Optional[str]) -> None:
        state = self._load()
        if device_id:
            state["device_id"] = device_id
        else:
            state.pop("device_id", None)
        self._save(state)

    def lock_key(self) -> Optional[ConnectLockKey]:
        raw = self._load().get("lock_key_secret")
        if not isinstance(raw, str):
            return None
        return lock_key_from_secret(base64.b64decode(raw))

    def lock_key_creating_if_needed(self) -> ConnectLockKey:
        existing = self.lock_key()
        if existing is not None:
            return existing
        created = generate_lock_key()
        self.set_lock_key(bytes(created.secret))
        return created

    def set_lock_key(self, secret: Optional[bytes]) -> None:
        state = self._load()
        if secret is not None:
            state["lock_key_secret"] = base64.b64encode(bytes(secret)).decode("ascii")
        else:
            state.pop("lock_key_secret", None)
        self._save(state)

    def certificates(self) -> list[str]:
        raw = self._load().get("certificates")
        if not isinstance(raw, list):
            return []
        return [c for c in raw if isinstance(c, str) and c.strip()]

    def set_certificates(self, certs: Iterable[str]) -> None:
        cleaned = [c.strip() for c in certs if c and c.strip()]
        state = self._load()
        if cleaned:
            state["certificates"] = cleaned
        else:
            state.pop("certificates", None)
        self._save(state)


def restore_client(
    control_url: str,
    keychain: Optional[FileKeychain] = None,
    *,
    alternate_urls: Optional[list[str]] = None,
) -> ConnectClient:
    kc = keychain or FileKeychain()
    secret = kc.device_secret()
    if alternate_urls:
        client = ConnectClient.with_alternates(control_url, list(alternate_urls), secret)
    else:
        client = ConnectClient(control_url, secret)
    client.set_session(kc.session_token())
    client.set_device_id(kc.device_id())
    certs = kc.certificates()
    if certs:
        client.set_certificates(certs)
    return client


async def sign_in(
    client: ConnectClient,
    username: str,
    password: str,
    *,
    keychain: FileKeychain,
    device_name: Optional[str] = None,
    platform: Optional[str] = None,
) -> ConnectSession:
    session = await client.login(username, password)
    keychain.set_session_token(session.token)
    dev_name = device_name or (socket.gethostname() or "python-client")[:64]
    dev_platform = platform if platform is not None else f"python-{sys.platform}"
    device = await client.register_device(dev_name, dev_platform)
    keychain.set_device_id(device.id)
    return session


async def sign_up(
    client: ConnectClient,
    username: str,
    password: str,
    *,
    keychain: FileKeychain,
    invite_code: Optional[str] = None,
    device_name: Optional[str] = None,
    platform: Optional[str] = None,
) -> ConnectSession:
    session = await client.sign_up(username, password, invite_code)
    keychain.set_session_token(session.token)
    dev_name = device_name or (socket.gethostname() or "python-client")[:64]
    dev_platform = platform if platform is not None else f"python-{sys.platform}"
    device = await client.register_device(dev_name, dev_platform)
    keychain.set_device_id(device.id)
    return session


async def sign_out(client: ConnectClient, keychain: FileKeychain) -> None:
    try:
        await client.logout()
    except Exception:
        pass
    keychain.set_session_token(None)
    keychain.set_device_id(None)


def certify_this_device(
    client: ConnectClient,
    lock_key: ConnectLockKey,
    label: str,
    *,
    keychain: Optional[FileKeychain] = None,
) -> str:
    cert = sign_device_certificate(
        bytes(lock_key.secret),
        client.device_public_key(),
        label,
        [],
        [],
        None,
    )
    existing = keychain.certificates() if keychain is not None else []
    merged = list(dict.fromkeys([*existing, cert]))
    client.set_certificates(merged)
    if keychain is not None:
        keychain.set_certificates(merged)
    return cert
