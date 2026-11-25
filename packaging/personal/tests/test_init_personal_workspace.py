import importlib.util
import json
from pathlib import Path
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


if __name__ == "__main__":
    unittest.main()
