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
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing heading", result.stdout)

    def test_demoted_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            skill_md = copy / "SKILL.md"
            text = skill_md.read_text(encoding="utf-8")
            skill_md.write_text(text.replace("## Evidence", "### Evidence"), encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing heading ## Evidence", result.stdout)

    def test_heading_only_inside_fence_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            skill_md = copy / "SKILL.md"
            text = skill_md.read_text(encoding="utf-8")
            text = text.replace("## Batch\n", "")
            text += "\n```text\n## Batch\n```\n"
            skill_md.write_text(text, encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing heading ## Batch", result.stdout)

    def test_four_space_sources_block_does_not_crash(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            skill_md = copy / "SKILL.md"
            text = skill_md.read_text(encoding="utf-8")
            tags_block = "tags:\n  - annotation\n  - book\n  - citations\n"
            sources_block = (
                "sources:\n"
                "    - source_id: S001\n"
                "      locator: p.1\n"
                '      quote: "示例"\n'
                "      mode: direct\n"
            )
            self.assertIn(tags_block, text)
            skill_md.write_text(text.replace(tags_block, sources_block), encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotIn("Traceback", result.stderr)
            self.assertIn(result.returncode, (0, 1), result.stdout + result.stderr)

    def test_sources_entry_before_list_items_does_not_crash(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            skill_md = copy / "SKILL.md"
            text = skill_md.read_text(encoding="utf-8")
            tags_block = "tags:\n  - annotation\n  - book\n  - citations\n"
            sources_block = 'sources:\n    quote: "示例"\n'
            self.assertIn(tags_block, text)
            skill_md.write_text(text.replace(tags_block, sources_block), encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotIn("Traceback", result.stderr)
            self.assertIn(result.returncode, (0, 1), result.stdout + result.stderr)

    def test_missing_frontmatter_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            (copy / "SKILL.md").write_text("# no frontmatter\n", encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("frontmatter", result.stdout)

    def test_missing_reference_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            reference = copy / "references" / "note-types.md"
            self.assertTrue(reference.is_file())
            reference.unlink()
            result = run("validate-skill", str(copy))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing reference", result.stdout)

    def test_missing_reference_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            path = copy / "references" / "note-types.md"
            text = path.read_text(encoding="utf-8").replace("## 考据", "## 考证")
            path.write_text(text, encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing reference heading", result.stdout)

    def test_demoted_reference_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            path = copy / "references" / "note-types.md"
            text = path.read_text(encoding="utf-8").replace("## 考据", "### 考据")
            path.write_text(text, encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing reference heading", result.stdout)

    def test_fenced_reference_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            path = copy / "references" / "note-types.md"
            text = path.read_text(encoding="utf-8").replace("## 互文\n", "")
            text += "\n```text\n## 互文\n```\n"
            path.write_text(text, encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing reference heading", result.stdout)

    def test_style_template_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            path = copy / "references" / "style-template.md"
            text = path.read_text(encoding="utf-8").replace("## 句式禁令", "## 禁用")
            path.write_text(text, encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing reference heading", result.stdout)


FIXTURE = ROOT / "tests" / "fixtures" / "book-annotation"


class CheckBookTests(unittest.TestCase):
    def copy_fixture(self, tmp: str) -> Path:
        target = Path(tmp) / "book"
        shutil.copytree(FIXTURE, target)
        return target

    def test_valid_fixture_passes(self) -> None:
        result = run("check-book", str(FIXTURE))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("book ok", result.stdout)

    def test_missing_note_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            (book / "40_notes" / "ch01-002.md").unlink()
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing note", result.stdout)

    def test_orphan_note_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            source = (book / "40_notes" / "ch01-001.md").read_text(encoding="utf-8")
            (book / "40_notes" / "ch01-099.md").write_text(
                source.replace("ch01-001", "ch01-099"), encoding="utf-8"
            )
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("orphan note", result.stdout)

    def test_direct_quote_mismatch_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            path = book / "40_notes" / "ch01-001.md"
            text = path.read_text(encoding="utf-8").replace(
                '    quote: "理性化在这里还不是一个完成的概念"',
                '    quote: "不存在的引文"',
            )
            path.write_text(text, encoding="utf-8")
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("direct quote not found", result.stdout)

    def test_too_long_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            path = book / "40_notes" / "ch01-001.md"
            path.write_text(
                path.read_text(encoding="utf-8") + "延伸" * 80,
                encoding="utf-8",
            )
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("length", result.stdout)

    def test_duplicate_id_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            source = (book / "40_notes" / "ch01-001.md").read_text(encoding="utf-8")
            (book / "40_notes" / "ch01-001-copy.md").write_text(source, encoding="utf-8")
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("duplicate id", result.stdout)

    def test_missing_book_root_fails(self) -> None:
        result = run("check-book", str(ROOT / "tests" / "fixtures" / "no-such-book"))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("missing book root", result.stdout)

    def test_empty_book_root_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            result = run("check-book", tmp)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("missing notes directory", result.stdout)
            self.assertIn("missing draft directory", result.stdout)

    def test_unknown_source_mode_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            path = book / "40_notes" / "ch01-001.md"
            text = path.read_text(encoding="utf-8").replace(
                "    mode: direct", "    mode: Direkt"
            )
            path.write_text(text, encoding="utf-8")
            result = run("check-book", str(book))
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("unknown source mode", result.stdout)


if __name__ == "__main__":
    unittest.main()
