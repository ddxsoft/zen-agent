#!/usr/bin/env python3
"""Cross-platform workspace initializer and validator for zen-personal."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

DEFAULT_BIND_ADDRESS = "127.0.0.1:50051"
DEFAULT_SERVICE_ENDPOINT = f"http://{DEFAULT_BIND_ADDRESS}"


def default_service_config(workspace_root: Path) -> dict:
    return {
        "bind_address": DEFAULT_BIND_ADDRESS,
        "workspace_root": str(workspace_root.resolve()),
        "auth": {
            "mode": "local_dev_single_user",
        },
        "chat_model": {
            "provider": "stub",
        },
    }


def default_client_config() -> dict:
    return {
        "service_endpoint": DEFAULT_SERVICE_ENDPOINT,
    }


def validate_personal_service_config(data: dict) -> None:
    if not isinstance(data, dict):
        raise ValueError("service.json must be a JSON object")
    auth = data.get("auth")
    if isinstance(auth, dict) and auth.get("mode") == "team_enforced":
        raise ValueError(
            "zen-personal refuses team_enforced profile; use zen-team instead"
        )
    if data.get("feishu") is not None:
        raise ValueError(
            "zen-personal does not support Feishu team channel configuration; use zen-team instead"
        )
    bind_address = data.get("bind_address")
    if not isinstance(bind_address, str) or not bind_address.strip():
        raise ValueError("service.json must define a non-empty bind_address")
    chat_model = data.get("chat_model")
    if not isinstance(chat_model, dict) or not chat_model.get("provider"):
        raise ValueError("service.json must define chat_model.provider")


def init_workspace(root_dir: Path) -> Path:
    root = root_dir.resolve()
    profile_dir = root / ".zen-agent"
    profile_dir.mkdir(parents=True, exist_ok=True)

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

    client_path = profile_dir / "client.json"
    if not client_path.exists():
        client_path.write_text(
            json.dumps(default_client_config(), indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )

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
