import importlib.util
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
import zipfile

SCRIPT = Path(__file__).resolve().parents[1] / "build-release-bundle.py"
SPEC = importlib.util.spec_from_file_location("build_release_bundle", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(MODULE)


class PersonalReleaseBundleTests(unittest.TestCase):
    def test_builds_linux_tar_gz_bundle_with_manifest_and_checksums(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            out_dir = root / "dist"
            bin_dir.mkdir()
            for name in ("zen-personal", "zen", "zen-agent-acp"):
                (bin_dir / name).write_bytes(f"binary:{name}".encode("utf-8"))
            # Even if zen-team exists in target dir, personal bundle must never include it
            (bin_dir / "zen-team").write_bytes(b"forbidden-team-binary")

            archive = MODULE.build_bundle(
                bin_dir=bin_dir,
                out_dir=out_dir,
                version="0.25.0-test",
                target_os="linux",
                arch="x86_64",
            )
            self.assertEqual(archive.name, "zen-personal-0.25.0-test-linux-x86_64.tar.gz")
            self.assertTrue(archive.is_file())

            with tarfile.open(archive, "r:gz") as tf:
                names = set(tf.getnames())
                prefix = "zen-personal-0.25.0-test-linux-x86_64"
                for expected in (
                    f"{prefix}/bin/zen-personal",
                    f"{prefix}/bin/zen",
                    f"{prefix}/bin/zen-agent-acp",
                    f"{prefix}/manifest.json",
                    f"{prefix}/SHA256SUMS.txt",
                    f"{prefix}/init-personal-workspace.py",
                ):
                    self.assertIn(expected, names)
                self.assertNotIn(f"{prefix}/bin/zen-team", names)
                manifest = json.loads(
                    tf.extractfile(f"{prefix}/manifest.json").read().decode("utf-8")
                )
                self.assertEqual(manifest["edition"], "zen-personal")
                self.assertEqual(manifest["target_os"], "linux")
                readme = tf.extractfile(f"{prefix}/README.md").read().decode("utf-8")
                self.assertNotIn("](../", readme)
                bin_info = tf.getmember(f"{prefix}/bin/zen-personal")
                self.assertEqual(bin_info.uid, 0)
                self.assertEqual(bin_info.gid, 0)
                self.assertEqual(bin_info.mode & 0o777, 0o755)

    def test_builds_windows_zip_bundle_and_fails_on_missing_binary(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            out_dir = root / "dist"
            bin_dir.mkdir()
            for name in ("zen-personal.exe", "zen.exe"):
                (bin_dir / name).write_bytes(b"pe-binary")

            with self.assertRaises(FileNotFoundError):
                MODULE.build_bundle(
                    bin_dir=bin_dir,
                    out_dir=out_dir,
                    version="0.25.0-test",
                    target_os="windows",
                    arch="x86_64",
                )

            (bin_dir / "zen-agent-acp.exe").write_bytes(b"pe-binary")
            archive = MODULE.build_bundle(
                bin_dir=bin_dir,
                out_dir=out_dir,
                version="0.25.0-test",
                target_os="windows",
                arch="x86_64",
            )
            self.assertEqual(archive.name, "zen-personal-0.25.0-test-windows-x86_64.zip")
            with zipfile.ZipFile(archive, "r") as zf:
                names = set(zf.namelist())
                prefix = "zen-personal-0.25.0-test-windows-x86_64"
                self.assertIn(f"{prefix}/bin/zen-personal.exe", names)
                self.assertIn(f"{prefix}/bin/zen.exe", names)
                self.assertIn(f"{prefix}/bin/zen-agent-acp.exe", names)
                self.assertIn(f"{prefix}/SHA256SUMS.txt", names)

    def test_rejects_path_traversal_in_version_and_arch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            out_dir = root / "dist"
            sentinel = root / "sentinel"
            bin_dir.mkdir()
            sentinel.mkdir()
            (sentinel / "keep.txt").write_text("safe", encoding="utf-8")
            for name in ("zen-personal", "zen", "zen-agent-acp"):
                (bin_dir / name).write_bytes(b"bin")

            for bad_version, bad_arch in (
                ("../sentinel", "x86_64"),
                ("0.25.0", "../../sentinel"),
                ("0.25.0/evil", "x86_64"),
                ("0.25.0", "x86_64\\evil"),
            ):
                with self.assertRaises(ValueError):
                    MODULE.build_bundle(
                        bin_dir=bin_dir,
                        out_dir=out_dir,
                        version=bad_version,
                        target_os="linux",
                        arch=bad_arch,
                    )
            self.assertTrue((sentinel / "keep.txt").is_file())

    def test_normalize_os_name_rejects_unknown_targets(self):
        self.assertEqual(MODULE.normalize_os_name("Linux"), "linux")
        self.assertEqual(MODULE.normalize_os_name("Darwin"), "macos")
        self.assertEqual(MODULE.normalize_os_name("Windows"), "windows")
        for unknown in ("freebsd", "solaris", ""):
            with self.assertRaises(ValueError):
                MODULE.normalize_os_name(unknown)


if __name__ == "__main__":
    unittest.main()
