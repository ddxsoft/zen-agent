"""Exercise the Linux sign-off runner without starting Docker or Cargo builds."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "packaging/team/verify-live.sh"
BASH = shutil.which("bash")
if os.name == "nt":
    BASH = str(Path(os.environ.get("ProgramFiles", "C:/Program Files")) / "Git/bin/bash.exe")

APP_TESTS = (
    "linux::agent_tools_use_session_container",
    "repository_live::https_clones_keep_private_commits_separate",
    "repository_publish_live::fixed_publish_conflict_and_reconcile",
)
HTTP_TEST = "workspace_http_is_authenticated_owned_and_versioned"


def shell_path(path):
    value = path.as_posix()
    return "/" + value[0].lower() + value[2:] if os.name == "nt" else value


class VerifyLiveTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="zen-live-runner-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        self.bin_dir = bin_dir
        uname = bin_dir / "uname"
        uname.write_text('#!/usr/bin/env bash\nprintf "%s\\n" "${TEST_OS:-Linux}"\n', encoding="utf-8")
        uname.chmod(0o755)
        identity = bin_dir / "id"
        identity.write_text(
            '#!/usr/bin/env bash\nprintf "%s\\n" "${TEST_GROUPS:-1000 65532}"\n',
            encoding="utf-8",
        )
        identity.chmod(0o755)
        cargo = bin_dir / "cargo"
        cargo.write_text(
            "#!/usr/bin/env bash\n"
            "set -eu\n"
            'printf "%s|%s|%s|%s\\n" "$*" "$ZEN_AGENT_SESSION_DOCKER_PROFILE" '
            '"$ZEN_AGENT_SESSION_LIVE_PROFILE" "$ZEN_AGENT_REPOSITORY_LIVE_CA" >> "$CARGO_RECORD"\n'
            'name=""\n'
            'for arg in "$@"; do\n'
            '  case "$arg" in\n'
            '    linux::*|repository_live::*|repository_publish_live::*|workspace_http_*) name="$arg";;\n'
            '  esac\n'
            'done\n'
            'if [[ " $* " == *" --list "* ]]; then\n'
            '  if [[ "${MISSING_TEST:-}" != "$name" ]]; then printf "%s: test\\n" "$name"; fi\n'
            'elif [[ "${FAIL_TEST:-}" == "$name" ]]; then\n'
            '  exit 7\n'
            'fi\n',
            encoding="utf-8",
        )
        cargo.chmod(0o755)
        self.record = self.root / "cargo-record"
        self.env = os.environ.copy()
        self.env["PATH"] = str(bin_dir) + os.pathsep + self.env["PATH"]
        self.env["CARGO_RECORD"] = self.record.as_posix()
        for key in ("ZEN_AGENT_SESSION_DOCKER_PROFILE", "ZEN_AGENT_SESSION_LIVE_PROFILE", "ZEN_AGENT_REPOSITORY_LIVE_CA"):
            path = self.root / key.lower()
            path.write_text("fixture", encoding="utf-8")
            self.env[key] = shell_path(path)
        for key in ("ZEN_AGENT_SESSION_LIVE_SCOPE", "ZEN_AGENT_REPOSITORY_LIVE_SCOPE", "ZEN_AGENT_REPOSITORY_PUBLISH_RESUME"):
            self.env.pop(key, None)

    def run_script(self):
        # Git Bash prepends its own tools during startup. Prepend our test tools
        # afterwards so uname and Cargo are controlled on Windows as on Linux.
        return subprocess.run(
            [BASH, "--noprofile", "--norc", "-c", 'export PATH="$1:$PATH"; source "$2"',
             "verify-live-test", shell_path(self.bin_dir), SCRIPT.as_posix()],
            env=self.env, text=True, capture_output=True,
        )

    def calls(self):
        return self.record.read_text(encoding="utf-8").splitlines() if self.record.exists() else []

    def test_runs_discovered_live_tests_with_required_profiles(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertEqual(len(calls), 8)
        for name in APP_TESTS:
            matching = [line for line in calls if name in line]
            self.assertEqual(len(matching), 2)
            self.assertTrue(all("--test session_container_live" in line and "--ignored" in line and "--exact" in line for line in matching))
        http = [line for line in calls if HTTP_TEST in line]
        self.assertEqual(len(http), 2)
        self.assertTrue(
            all(
                "--no-default-features --features edition-team --test workspace_files" in line
                and "--ignored" not in line
                for line in http
            )
        )
        self.assertTrue(all("team_repository_live" not in line for line in calls))
        for line in calls:
            self.assertEqual(line.split("|")[1:], [self.env[key] for key in ("ZEN_AGENT_SESSION_DOCKER_PROFILE", "ZEN_AGENT_SESSION_LIVE_PROFILE", "ZEN_AGENT_REPOSITORY_LIVE_CA")])

    def test_missing_profile_stops_before_cargo(self):
        self.env.pop("ZEN_AGENT_SESSION_LIVE_PROFILE")
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("ZEN_AGENT_SESSION_LIVE_PROFILE", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_missing_container_gid_stops_before_cargo(self):
        self.env["TEST_GROUPS"] = "1000 165532"
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("GID 65532", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_unreadable_fixture_stops_before_cargo(self):
        self.env["ZEN_AGENT_REPOSITORY_LIVE_CA"] += "-missing"
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("ZEN_AGENT_REPOSITORY_LIVE_CA", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_non_linux_host_stops_before_cargo(self):
        self.env["TEST_OS"] = "Darwin"
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Linux", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_undiscovered_test_cannot_pass_signoff(self):
        self.env["MISSING_TEST"] = APP_TESTS[0]
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(APP_TESTS[0], result.stderr)
        self.assertEqual(len(self.calls()), 1)

    def test_live_failure_stops_later_checks(self):
        self.env["FAIL_TEST"] = APP_TESTS[0]
        result = self.run_script()
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(len(self.calls()), 2)

    def test_partial_scope_is_rejected(self):
        self.env["ZEN_AGENT_REPOSITORY_LIVE_SCOPE"] = "failures"
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("ZEN_AGENT_REPOSITORY_LIVE_SCOPE", result.stderr)
        self.assertEqual(self.calls(), [])


if __name__ == "__main__":
    unittest.main()
