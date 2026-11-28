import importlib.util
import json
import os
from pathlib import Path
import stat
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "init-personal-workspace.py"
SPEC = importlib.util.spec_from_file_location("init_personal_workspace", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(MODULE)


class PersonalWorkspaceInitTests(unittest.TestCase):
    def test_init_creates_local_dev_service_and_client_configs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profile_dir = MODULE.init_workspace(root)
            self.assertEqual(profile_dir, root.resolve() / ".zen-agent")

            service = json.loads((profile_dir / "service.json").read_text(encoding="utf-8"))
            self.assertEqual(service["auth"]["mode"], "local_dev_single_user")
            self.assertEqual(service["bind_address"], "127.0.0.1:50051")
            self.assertEqual(service["chat_model"]["provider"], "stub")
            self.assertTrue(service["sandbox"]["enabled"])
            self.assertIsNone(service["sandbox"]["docker"])
            self.assertTrue(service["sandbox"]["linux_native"]["enabled"])
            self.assertTrue(service["sandbox"]["windows_native"]["enabled"])
            self.assertTrue(service["approval"]["enabled"])

            client = json.loads((profile_dir / "client.json").read_text(encoding="utf-8"))
            self.assertEqual(client["service_endpoint"], "http://127.0.0.1:50051")

    def test_rerun_preserves_custom_personal_model_config(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profile_dir = MODULE.init_workspace(root)
            service_path = profile_dir / "service.json"
            custom = json.loads(service_path.read_text(encoding="utf-8"))
            custom["chat_model"] = {"provider": "openai", "model": "gpt-4.1"}
            service_path.write_text(json.dumps(custom), encoding="utf-8")

            MODULE.init_workspace(root)
            reloaded = json.loads(service_path.read_text(encoding="utf-8"))
            self.assertEqual(reloaded["chat_model"]["provider"], "openai")
            self.assertEqual(reloaded["chat_model"]["model"], "gpt-4.1")

    def test_fails_closed_on_team_enforced_or_feishu_config(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profile_dir = root / ".zen-agent"
            profile_dir.mkdir(parents=True)
            (profile_dir / "service.json").write_text(
                json.dumps(
                    {
                        "bind_address": "127.0.0.1:50051",
                        "auth": {"mode": "team_enforced"},
                        "chat_model": {"provider": "stub"},
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError) as ctx:
                MODULE.init_workspace(root)
            self.assertIn("team_enforced", str(ctx.exception))

            (profile_dir / "service.json").write_text(
                json.dumps(
                    {
                        "bind_address": "127.0.0.1:50051",
                        "auth": {"mode": "local_dev_single_user"},
                        "feishu": {"app_id": "cli_x"},
                        "chat_model": {"provider": "stub"},
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError) as ctx:
                MODULE.init_workspace(root)
            self.assertIn("Feishu", str(ctx.exception))

    def test_fails_closed_on_missing_auth_or_non_loopback_bind_address(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profile_dir = root / ".zen-agent"
            profile_dir.mkdir(parents=True)

            # Missing auth block must fail closed.
            (profile_dir / "service.json").write_text(
                json.dumps(
                    {
                        "bind_address": "127.0.0.1:50051",
                        "chat_model": {"provider": "stub"},
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError) as ctx:
                MODULE.init_workspace(root)
            self.assertIn("local_dev_single_user", str(ctx.exception))

            # Non-loopback bind_address must fail closed.
            (profile_dir / "service.json").write_text(
                json.dumps(
                    {
                        "bind_address": "0.0.0.0:50051",
                        "auth": {"mode": "local_dev_single_user"},
                        "chat_model": {"provider": "stub"},
                    }
                ),
                encoding="utf-8",
            )
            with self.assertRaises(ValueError) as ctx:
                MODULE.init_workspace(root)
            self.assertIn("loopback", str(ctx.exception))

            # Non-literal hostname or port 0 must fail closed to match Rust SocketAddr parsing.
            for bad_bind in ("localhost:50051", "127.0.0.1:0", "user@127.0.0.1:50051"):
                (profile_dir / "service.json").write_text(
                    json.dumps(
                        {
                            "bind_address": bad_bind,
                            "auth": {"mode": "local_dev_single_user"},
                            "chat_model": {"provider": "stub"},
                        }
                    ),
                    encoding="utf-8",
                )
                with self.assertRaises(ValueError):
                    MODULE.init_workspace(root)

            # IPv6 loopback is accepted.
            (profile_dir / "service.json").write_text(
                json.dumps(
                    {
                        "bind_address": "[::1]:50051",
                        "auth": {"mode": "local_dev_single_user"},
                        "chat_model": {"provider": "stub"},
                    }
                ),
                encoding="utf-8",
            )
            MODULE.init_workspace(root)

    @unittest.skipIf(os.name == "nt", "POSIX mode bits are not enforced on Windows")
    def test_hardens_posix_permissions_on_profile_dir_and_config_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profile_dir = MODULE.init_workspace(root)
            self.assertEqual(stat.S_IMODE(profile_dir.stat().st_mode), 0o700)
            self.assertEqual(
                stat.S_IMODE((profile_dir / "service.json").stat().st_mode), 0o600
            )
            self.assertEqual(
                stat.S_IMODE((profile_dir / "client.json").stat().st_mode), 0o600
            )


if __name__ == "__main__":
    unittest.main()
