"""Run the real initializer without installing services or requiring Docker.

Run: python3 -m unittest discover -s packaging/team/tests -p test_init_team_node.py -v
"""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


TEAM = Path(__file__).resolve().parents[1]
REPO = TEAM.parents[1]


class TeamInitializerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.bash = (
            "C:/Program Files/Git/bin/bash.exe"
            if os.name == "nt"
            else shutil.which("bash")
        )
        if not cls.bash or not Path(cls.bash).is_file():
            raise RuntimeError("Bash is required to exercise the deployment initializer")

    def setUp(self):
        scratch = REPO / ".dsh-tmp"
        scratch.mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(prefix="s3-init-test-", dir=scratch)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def initialize(self, profile_name="profile", workspace_name="workspaces", **overrides):
        profile = self.root / profile_name
        workspace = self.root / workspace_name
        env = {
            **os.environ,
            "PROFILE_DIR": profile.as_posix(),
            "WORKSPACE_ROOT": workspace.as_posix(),
            "TEAM_DOMAIN": "review.internal.example",
            "TEAM_HTTP_PORT": "8089",
            "TEAM_GRPC_PORT": "50051",
            "FEISHU_WEBHOOK_PORT": "8088",
            "GENERATE_SELF_SIGNED": "0",
            "PYTHON": Path(sys.executable).as_posix(),
            **overrides,
        }
        result = subprocess.run(
            [self.bash, "--noprofile", "--norc", (TEAM / "init-team-node.sh").as_posix()],
            cwd=REPO,
            env=env,
            capture_output=True,
            text=True,
            encoding="utf-8",
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        config = json.loads((profile / "service.json").read_text(encoding="utf-8"))
        nginx = (profile / "nginx-team.conf").read_text(encoding="utf-8")
        return profile, workspace, config, nginx

    def test_metadata_is_inside_service_runtime_root(self):
        profile, _, config, _ = self.initialize()
        self.assertEqual(
            config["sandbox"]["docker"]["image_identity"]["metadata_path"],
            (profile / "sandbox-runtime/session-image.json").as_posix(),
        )

    def test_default_socket_uses_canonical_run_directory(self):
        _, _, config, _ = self.initialize()
        self.assertEqual(config["sandbox"]["docker"]["control"]["endpoint"], "unix:///run/docker.sock")

    def test_default_is_no_feishu_with_public_origin_kek_and_no_windows_fields(self):
        profile, _, config, _ = self.initialize(DOCKER_CLI_VERSION="28.1.0")
        self.assertEqual(config["auth"]["public_origin"], "https://review.internal.example")
        self.assertNotIn("feishu", config)
        self.assertEqual(
            config["database_url"],
            f"sqlite://{profile.as_posix()}/runtime-v0200.sqlite3",
        )
        control = config["sandbox"]["docker"]["control"]
        self.assertNotIn("windows_pipe_servers", control)
        self.assertEqual(control["allowed_cli_versions"], ["28.1.0"])
        kek = profile / "secret.kek"
        self.assertTrue(kek.is_file())
        if os.name != "nt":
            self.assertEqual(kek.stat().st_mode & 0o777, 0o600)

    def test_port_permutations_keep_distinct_listeners_and_matching_upstreams(self):
        for index, ports in enumerate(((50051, 50052, 8088), (8088, 8089, 50051), (50051, 8088, 8089))):
            with self.subTest(ports=ports):
                http, grpc, webhook = ports
                _, _, config, nginx = self.initialize(
                    profile_name=f"ports-{index}",
                    TEAM_HTTP_PORT=str(http),
                    TEAM_GRPC_PORT=str(grpc),
                    FEISHU_WEBHOOK_PORT=str(webhook),
                    ENABLE_FEISHU="1",
                )
                self.assertEqual(config["auth"]["listen_address"], f"127.0.0.1:{http}")
                self.assertEqual(config["auth"]["public_origin"], "https://review.internal.example")
                self.assertEqual(config["bind_address"], f"127.0.0.1:{grpc}")
                self.assertEqual(config["feishu"]["webhook_listen_addr"], f"127.0.0.1:{webhook}")
                for directive, port in (("proxy_pass http", http), ("grpc_pass grpc", grpc), ("proxy_pass http", webhook)):
                    self.assertIn(f"{directive}://127.0.0.1:{port};", nginx)

    def test_custom_paths_round_trip_in_json_and_nginx(self):
        # Quotes are valid Linux filenames but not Windows filenames.
        names = ["R&D space"] if os.name == "nt" else ['R&D space | "quote" \\slash']
        for name in names:
            with self.subTest(name=name):
                profile, workspace, config, nginx = self.initialize(name, "inputs & outputs")
                self.assertEqual(config["database_url"], f"sqlite://{profile.as_posix()}/runtime-v0200.sqlite3")
                self.assertEqual(config["workspace_root"], workspace.as_posix())
                quoted = (profile / "tls/server.crt").as_posix().replace("\\", "\\\\").replace('"', '\\"')
                self.assertIn(f'ssl_certificate     "{quoted}";', nginx)
                self.assertIn("proxy_set_header Host $http_host;", nginx)
                self.assertIn("https://$host$request_uri;", nginx)

    def test_dollar_in_profile_path_is_rejected_before_writing_files(self):
        profile = self.root / "profile-$literal"
        env = {
            **os.environ,
            "PROFILE_DIR": profile.as_posix(),
            "WORKSPACE_ROOT": (self.root / "workspaces").as_posix(),
            "GENERATE_SELF_SIGNED": "0",
            "PYTHON": Path(sys.executable).as_posix(),
        }
        result = subprocess.run(
            [self.bash, "--noprofile", "--norc", (TEAM / "init-team-node.sh").as_posix()],
            cwd=REPO, env=env, capture_output=True, text=True, encoding="utf-8",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Nginx", result.stderr)
        self.assertFalse(profile.exists())

    def test_rerun_preserves_operator_service_configuration(self):
        profile, _, _, _ = self.initialize()
        saved = '{"operator_configuration":true}\n'
        (profile / "service.json").write_text(saved, encoding="utf-8")
        self.initialize()
        self.assertEqual((profile / "service.json").read_text(encoding="utf-8"), saved)

    def test_hardened_nginx_and_caddy_templates_protect_health_and_rate_limit(self):
        _, _, _, nginx = self.initialize()
        self.assertIn("http2 on;", nginx)
        self.assertNotIn("listen 443 ssl http2;", nginx)
        self.assertIn("limit_req_zone $binary_remote_addr zone=zen_auth:10m rate=30r/m;", nginx)
        self.assertIn("limit_req_zone $binary_remote_addr zone=zen_prompt:10m rate=60r/m;", nginx)
        self.assertIn("location ^~ /health/", nginx)
        self.assertIn("allow 127.0.0.1;", nginx)
        self.assertIn("deny all;", nginx)
        caddy = (TEAM / "Caddyfile.template").read_text(encoding="utf-8")
        self.assertIn("Strict-Transport-Security", caddy)
        self.assertIn("path /health/*", caddy)
        self.assertIn("respond @public_health 403", caddy)


if __name__ == "__main__":
    unittest.main()
