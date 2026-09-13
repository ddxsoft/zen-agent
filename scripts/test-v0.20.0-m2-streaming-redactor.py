#!/usr/bin/env python3
import importlib.util
import io
import base64
import json
import os
import pathlib
import signal
import stat
import subprocess
import sys
import tempfile
import time
import unittest

sys.dont_write_bytecode = True

if len(sys.argv) >= 3 and sys.argv[1] == "--emit-fixture":
    mode = sys.argv[2]
    marker = pathlib.Path(sys.argv[3]) if len(sys.argv) > 3 else None
    if mode == "secret":
        payload = "前缀🙂 token=alpha password: bravo https://alice:hunter2@example.invalid/path 0123456789abcdef0123456789abcdef\n".encode("utf-8")
        for offset in range(0, len(payload), 3):
            sys.stdout.buffer.write(payload[offset : offset + 3])
            sys.stdout.buffer.flush()
        raise SystemExit(0)
    if mode == "overflow":
        try:
            while True:
                sys.stdout.buffer.write(b"x" * 8192)
                sys.stdout.buffer.flush()
                time.sleep(0.001)
        finally:
            if marker is not None:
                marker.write_text("completed", encoding="utf-8")
    if mode == "wait":
        sys.stdout.buffer.write(b"safe-prefix\n")
        sys.stdout.buffer.flush()
        time.sleep(300)
    raise SystemExit(64)


ROOT = pathlib.Path(__file__).resolve().parents[1]
MODULE_PATH = ROOT / "scripts" / "support" / "v0200_m2_streaming_redactor.py"
SPEC = importlib.util.spec_from_file_location("v0200_m2_streaming_redactor", MODULE_PATH)
REDACTOR = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(REDACTOR)

FIXTURE = "0123456789abcdef0123456789abcdef"


class FragmentedReader:
    def __init__(self, payload: bytes, fragment: int):
        self.payload = payload
        self.fragment = fragment
        self.offset = 0

    def read(self, requested: int) -> bytes:
        if self.offset == len(self.payload):
            return b""
        count = min(requested, self.fragment, len(self.payload) - self.offset)
        result = self.payload[self.offset : self.offset + count]
        self.offset += count
        return result


class StreamingRedactorTests(unittest.TestCase):
    @staticmethod
    def encoded_arguments(*arguments):
        return base64.b64encode(json.dumps(arguments).encode("utf-8")).decode("ascii")

    def project(self, payload: bytes, fragment: int, max_bytes: int = 1024 * 1024):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        output = pathlib.Path(temporary.name) / "projected.log"
        REDACTOR.project_stream(FragmentedReader(payload, fragment), output, max_bytes)
        return output, output.read_bytes()

    def test_redacts_fragmented_utf8_and_secrets_at_every_small_boundary(self):
        payload = (
            "前缀🙂 token=alpha password: bravo "
            "https://alice:hunter2@example.invalid/path "
            f"opaque={FIXTURE} 尾部\n"
        ).encode("utf-8")
        for fragment in range(1, 8):
            with self.subTest(fragment=fragment):
                output, projected = self.project(payload, fragment)
                text = projected.decode("utf-8")
                self.assertGreaterEqual(text.count("[REDACTED]"), 4)
                for secret in ["alpha", "bravo", "alice", "hunter2", FIXTURE]:
                    self.assertNotIn(secret, text)
                self.assertLessEqual(len(projected), 1024 * 1024)
                if os.name != "nt":
                    self.assertEqual(stat.S_IMODE(output.stat().st_mode), 0o600)

    def test_invalid_utf8_fails_and_removes_partial_projection(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = pathlib.Path(temporary) / "projected.log"
            with self.assertRaises(REDACTOR.ProjectionError):
                REDACTOR.project_stream(FragmentedReader(b"safe\xffsecret", 3), output, 1024)
            self.assertFalse(output.exists())

    def test_input_over_limit_fails_and_removes_partial_projection(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = pathlib.Path(temporary) / "projected.log"
            with self.assertRaises(REDACTOR.ProjectionError):
                REDACTOR.project_stream(
                    FragmentedReader(b"x" * (1024 * 1024 + 1), 8192),
                    output,
                    1024 * 1024,
                )
            self.assertFalse(output.exists())

    def test_redacted_output_over_limit_fails_instead_of_truncating(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = pathlib.Path(temporary) / "projected.log"
            with self.assertRaises(REDACTOR.ProjectionError):
                REDACTOR.project_stream(io.BytesIO(b"token=x"), output, 8)
            self.assertFalse(output.exists())

    def test_exclusive_creation_never_overwrites_an_existing_projection(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = pathlib.Path(temporary) / "projected.log"
            output.write_bytes(b"existing")
            with self.assertRaises(REDACTOR.ProjectionError):
                REDACTOR.project_stream(io.BytesIO(b"replacement"), output, 1024)
            self.assertEqual(output.read_bytes(), b"existing")

    @unittest.skipUnless(os.name == "nt", "Windows runner fixture")
    def test_windows_runner_streams_redacted_output_and_kills_overflow_child(self):
        runner = ROOT / "scripts" / "run-v0.20.0-m2-docker-live.ps1"
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            projected = root / "secret.log"
            secret = subprocess.run(
                [
                    "pwsh", "-NoProfile", "-File", str(runner),
                    "-FixtureExecutable", sys.executable,
                    "-FixtureProjectedPath", str(projected),
                    "-FixtureMaxBytes", "1048576",
                    "-FixtureArgumentsBase64", self.encoded_arguments(str(pathlib.Path(__file__).resolve()), "--emit-fixture", "secret"),
                ],
                timeout=20,
                check=False,
            )
            self.assertEqual(secret.returncode, 0)
            text = projected.read_text(encoding="utf-8")
            self.assertIn("[REDACTED]", text)
            self.assertNotIn("hunter2", text)
            self.assertNotIn(FIXTURE, text)

            overflow = root / "overflow.log"
            marker = root / "completed.marker"
            failed = subprocess.run(
                [
                    "pwsh", "-NoProfile", "-File", str(runner),
                    "-FixtureExecutable", sys.executable,
                    "-FixtureProjectedPath", str(overflow),
                    "-FixtureMaxBytes", "65536",
                    "-FixtureArgumentsBase64", self.encoded_arguments(str(pathlib.Path(__file__).resolve()), "--emit-fixture", "overflow", str(marker)),
                ],
                timeout=20,
                check=False,
            )
            self.assertEqual(failed.returncode, 2)
            self.assertFalse(overflow.exists())
            self.assertFalse(marker.exists())

            missing = root / "missing.log"
            not_started = subprocess.run(
                [
                    "pwsh", "-NoProfile", "-File", str(runner),
                    "-FixtureExecutable", str(root / "does-not-exist.exe"),
                    "-FixtureProjectedPath", str(missing),
                    "-FixtureMaxBytes", "1048576",
                    "-FixtureArgumentsBase64", self.encoded_arguments(),
                ],
                timeout=20,
                check=False,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
            self.assertEqual(not_started.returncode, 2)
            self.assertFalse(missing.exists())
            self.assertNotIn("Kill", not_started.stderr)

            interrupted = root / "interrupted.log"
            cancel = root / "cancel"
            waiting = subprocess.Popen(
                [
                    "pwsh", "-NoProfile", "-File", str(runner),
                    "-FixtureExecutable", sys.executable,
                    "-FixtureProjectedPath", str(interrupted),
                    "-FixtureMaxBytes", "1048576",
                    "-FixtureCancelPath", str(cancel),
                    "-FixtureArgumentsBase64", self.encoded_arguments(str(pathlib.Path(__file__).resolve()), "--emit-fixture", "wait"),
                ],
            )
            try:
                for _ in range(200):
                    if interrupted.exists():
                        break
                    time.sleep(0.01)
                self.assertTrue(interrupted.exists())
                cancel.write_text("cancel", encoding="utf-8")
                waiting.wait(timeout=10)
                self.assertNotEqual(waiting.returncode, 0)
                self.assertFalse(interrupted.exists())
            finally:
                if waiting.poll() is None:
                    waiting.kill()

    @unittest.skipUnless(os.name == "posix", "Linux runner fixture")
    def test_linux_runner_streams_redacted_output_and_blocks_overflow(self):
        runner = ROOT / "scripts" / "run-v0.20.0-m2-docker-live.sh"
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            projected = root / "secret.log"
            secret = subprocess.run(
                ["bash", str(runner), "--fixture-mode", "secret", "--fixture-output", str(projected)],
                timeout=20,
                check=False,
            )
            self.assertEqual(secret.returncode, 0)
            text = projected.read_text(encoding="utf-8")
            self.assertIn("[REDACTED]", text)
            self.assertNotIn("hunter2", text)
            self.assertNotIn(FIXTURE, text)

            overflow = root / "overflow.log"
            failed = subprocess.run(
                ["bash", str(runner), "--fixture-mode", "overflow", "--fixture-output", str(overflow)],
                timeout=20,
                check=False,
            )
            self.assertEqual(failed.returncode, 2)
            self.assertFalse(overflow.exists())

            interrupted = root / "interrupted.log"
            waiting = subprocess.Popen(
                ["bash", str(runner), "--fixture-mode", "wait", "--fixture-output", str(interrupted)],
                start_new_session=True,
            )
            for _ in range(100):
                if interrupted.exists():
                    break
                time.sleep(0.01)
            self.assertTrue(interrupted.exists())
            os.killpg(waiting.pid, signal.SIGINT)
            waiting.wait(timeout=10)
            self.assertNotEqual(waiting.returncode, 0)
            self.assertFalse(interrupted.exists())


if __name__ == "__main__":
    unittest.main()
