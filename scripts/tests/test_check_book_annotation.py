import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "check-book-annotation.py"
SKILL = ROOT / "examples" / "skills" / "book-annotation"


def run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )


class ValidateSkillTests(unittest.TestCase):
    def test_valid_skill_package_passes(self) -> None:
        result = run("validate-skill", str(SKILL))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("skill ok", result.stdout)

    def test_missing_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            skill_md = copy / "SKILL.md"
            text = skill_md.read_text(encoding="utf-8")
            skill_md.write_text(text.replace("## Evidence", "## Sources"), encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing heading", result.stdout)

    def test_missing_frontmatter_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            (copy / "SKILL.md").write_text("# no frontmatter\n", encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("frontmatter", result.stdout)


if __name__ == "__main__":
    unittest.main()
