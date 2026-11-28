#!/usr/bin/env python3
"""Cross-platform workspace initializer and validator for zen-personal."""

from __future__ import annotations

import argparse
import ipaddress
import json
import os
from pathlib import Path
import sys
from urllib.parse import urlsplit

DEFAULT_BIND_ADDRESS = "127.0.0.1:50051"
DEFAULT_SERVICE_ENDPOINT = f"http://{DEFAULT_BIND_ADDRESS}"


def default_service_config(workspace_root: Path) -> dict:
    return {
        "bind_address": DEFAULT_BIND_ADDRESS,
        "workspace_root": str(workspace_root.resolve()),
        "auth": {
            "mode": "local_dev_single_user",
        },
        "sandbox": {
            "enabled": True,
            "security_schema_revision": "v0.20.0-m2",
            "fallback": "deny",
            "routing": {
                "local_interactive": "native_preferred",
                "acp": "native_preferred",
                "channel": "docker_required",
                "scheduler": "docker_required",
                "untrusted_extension": "docker_required",
                "local_executable": "docker_required",
                "mcp_stdio": "docker_required",
            },
            "max_global_sessions": 16,
            "docker": None,
            "windows_native": {
                "enabled": True,
                "restricted_token": True,
                "job_object": True,
                "kill_process_tree": True,
                "network": "deny",
                "timeout_seconds": 120,
                "max_input_bytes": 1048576,
                "max_output_bytes": 1048576,
            },
            "linux_native": {
                "enabled": True,
                "landlock_required": True,
                "network_namespace": True,
                "resource_limits": True,
                "timeout_seconds": 120,
                "max_input_bytes": 1048576,
                "max_output_bytes": 1048576,
            },
            "host_elevation": None,
        },
        "approval": {
            "enabled": True,
            "preset": "supervised",
            "request_ttl_seconds": 300,
            "default_decision_on_timeout": "deny",
            "allowed_scopes": ["once", "session", "exact_rule"],
            "session_grant_ttl_seconds": 3600,
            "exact_rule_grant_ttl_seconds": 3600,
            "require_execution_audit": True,
            "background_without_operator": "deny",
            "risk_rules": {
                "read": "allow",
                "workspace_write": "approve",
                "process_execute": "approve_once",
                "network": "approve_once",
                "install": "approve_once",
                "destructive": "approve_once",
                "credential_access": "deny",
                "host_elevation": "deny",
            },
        },
        "chat_model": {
            "provider": "stub",
        },
    }


def default_client_config() -> dict:
    return {
        "service_endpoint": DEFAULT_SERVICE_ENDPOINT,
    }


def _validate_loopback_bind_address(bind_address: str) -> None:
    parsed = urlsplit(f"//{bind_address.strip()}")
    host = parsed.hostname
    try:
        port = parsed.port
    except ValueError as err:
        raise ValueError(
            f"service.json has invalid bind_address `{bind_address}`: {err}"
        ) from err
    if (
        not host
        or port is None
        or port == 0
        or parsed.username is not None
        or parsed.password is not None
        or parsed.path
        or parsed.query
        or parsed.fragment
    ):
        raise ValueError(
            f"service.json has invalid bind_address `{bind_address}` (expected loopback ip:port with non-zero port)"
        )
    try:
        ip = ipaddress.ip_address(host)
    except ValueError as err:
        raise ValueError(
            f"zen-personal requires a literal loopback IP bind_address such as 127.0.0.1:50051 or [::1]:50051 (got `{bind_address}`)"
        ) from err
    if not ip.is_loopback:
        raise ValueError(
            f"zen-personal requires loopback bind_address (got `{bind_address}`)"
        )


def validate_personal_service_config(data: dict) -> None:
    if not isinstance(data, dict):
        raise ValueError("service.json must be a JSON object")
    auth = data.get("auth")
    if not isinstance(auth, dict):
        raise ValueError(
            "zen-personal requires explicit auth.mode = local_dev_single_user in service.json"
        )
    mode = auth.get("mode")
    if mode == "team_enforced":
        raise ValueError(
            "zen-personal refuses team_enforced profile; use zen-team instead"
        )
    if mode != "local_dev_single_user":
        raise ValueError(
            f"zen-personal requires auth.mode = local_dev_single_user (got `{mode}`)"
        )
    if data.get("feishu") is not None:
        raise ValueError(
            "zen-personal does not support Feishu team channel configuration; use zen-team instead"
        )
    bind_address = data.get("bind_address")
    if not isinstance(bind_address, str) or not bind_address.strip():
        raise ValueError("service.json must define a non-empty bind_address")
    _validate_loopback_bind_address(bind_address)
    chat_model = data.get("chat_model")
    if not isinstance(chat_model, dict) or not chat_model.get("provider"):
        raise ValueError("service.json must define chat_model.provider")


def _harden_posix_permissions(path: Path, mode: int) -> None:
    if os.name != "nt":
        os.chmod(path, mode)


def init_workspace(root_dir: Path) -> Path:
    root = root_dir.resolve()
    profile_dir = root / ".zen-agent"
    profile_dir.mkdir(parents=True, exist_ok=True)
    _harden_posix_permissions(profile_dir, 0o700)

    service_path = profile_dir / "service.json"
    if service_path.exists():
        existing = json.loads(service_path.read_text(encoding="utf-8"))
        validate_personal_service_config(existing)
    else:
        payload = default_service_config(root)
        validate_personal_service_config(payload)
        service_path.write_text(
            json.dumps(payload, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
    _harden_posix_permissions(service_path, 0o600)

    client_path = profile_dir / "client.json"
    if not client_path.exists():
        client_path.write_text(
            json.dumps(default_client_config(), indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
    _harden_posix_permissions(client_path, 0o600)

    return profile_dir


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Initialize and validate a zen-personal workspace (.zen-agent/)."
    )
    parser.add_argument(
        "--root-dir",
        type=Path,
        default=Path("."),
        help="Workspace root directory where .zen-agent/ will be initialized.",
    )
    args = parser.parse_args(argv)
    profile_dir = init_workspace(args.root_dir)
    print(f"zen-personal profile ready: {profile_dir}")
    print(f"Next: zen-personal serve --profile-dir {profile_dir}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except ValueError as err:
        print(f"error: {err}", file=sys.stderr)
        raise SystemExit(1)
