#!/usr/bin/env python3
"""Render deployment configuration without interpreting operator values as code."""

import argparse
import json
from pathlib import Path
import re


TEAM = Path(__file__).resolve().parent


def render_service(args):
    config = json.loads((TEAM / "service.team.example.json").read_text(encoding="utf-8"))
    config["database_url"] = f"sqlite://{args.profile_dir}/runtime-v0200.sqlite3"
    config["workspace_root"] = args.workspace_root
    config["bind_address"] = f"127.0.0.1:{args.grpc_port}"
    config["auth"]["listen_address"] = f"127.0.0.1:{args.http_port}"
    config["auth"]["public_origin"] = f"https://{args.domain}"
    if args.enable_feishu:
        config["feishu"] = {
            "app_id": "cli_replace_with_feishu_app_id",
            "tenant_key": "tenant_replace_with_feishu_tenant_key",
            "app_secret_ref": "env:ZEN_AGENT_FEISHU_APP_SECRET",
            "verification_token_ref": "env:ZEN_AGENT_FEISHU_VERIFICATION_TOKEN",
            "callback_public_url": f"https://{args.domain}/webhook/feishu",
            "webhook_listen_addr": f"127.0.0.1:{args.webhook_port}",
            "login": {
                "redirect_uri": f"https://{args.domain}/auth/feishu/callback",
            },
        }
    else:
        config.pop("feishu", None)
    if args.docker_cli_version:
        config["sandbox"]["docker"]["control"]["allowed_cli_versions"] = [args.docker_cli_version]
    metadata = config["sandbox"]["docker"]["image_identity"]["metadata_path"]
    config["sandbox"]["docker"]["image_identity"]["metadata_path"] = (
        args.profile_dir + metadata.removeprefix("/var/lib/zen-agent/team")
    )
    return json.dumps(config, ensure_ascii=False, indent=2) + "\n"


def nginx_path(value):
    if "$" in value:
        raise ValueError("Nginx certificate paths must not contain $")
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'


def render_nginx(args):
    values = {
        "TEAM_DOMAIN": args.domain,
        "TEAM_HTTP_PORT": args.http_port,
        "TEAM_GRPC_PORT": args.grpc_port,
        "FEISHU_WEBHOOK_PORT": args.webhook_port,
        "TLS_CERT_FILE": nginx_path(f"{args.profile_dir}/tls/server.crt"),
        "TLS_KEY_FILE": nginx_path(f"{args.profile_dir}/tls/server.key"),
    }
    template = (TEAM / "nginx-team.conf.template").read_text(encoding="utf-8")
    # A single substitution pass cannot reinterpret values as another placeholder.
    return re.sub(r"\$\{(" + "|".join(values) + r")\}", lambda m: values[m[1]], template)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("service", "nginx"))
    parser.add_argument("destination", type=Path)
    parser.add_argument("--profile-dir", required=True)
    parser.add_argument("--workspace-root", required=True)
    parser.add_argument("--domain", required=True)
    parser.add_argument("--http-port", required=True)
    parser.add_argument("--grpc-port", required=True)
    parser.add_argument("--webhook-port", required=True)
    parser.add_argument("--enable-feishu", action="store_true")
    parser.add_argument("--docker-cli-version", default="")
    args = parser.parse_args()
    content = render_service(args) if args.kind == "service" else render_nginx(args)
    args.destination.write_text(content, encoding="utf-8")


if __name__ == "__main__":
    main()
