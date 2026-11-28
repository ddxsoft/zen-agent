#!/usr/bin/env python3
"""Cross-platform release bundle builder for zen-personal (Linux / macOS / Windows)."""

from __future__ import annotations

import argparse
import hashlib
import json
import platform
import re
import shutil
import sys
import tarfile
import zipfile
from pathlib import Path

REQUIRED_BINARIES = ("zen-personal", "zen", "zen-agent-acp")
FORBIDDEN_BINARIES = ("zen-team",)
SAFE_SEGMENT_RE = re.compile(r"^[A-Za-z0-9._-]+$")


def validate_safe_segment(label: str, value: str) -> str:
    if not value or ".." in value or not SAFE_SEGMENT_RE.match(value):
        raise ValueError(
            f"invalid {label} `{value}`: must match ^[A-Za-z0-9._-]+$ and must not contain `..`"
        )
    return value


def normalize_os_name(raw_os: str | None = None) -> str:
    value = (raw_os if raw_os is not None else platform.system()).strip().lower()
    if value in ("windows", "win32", "win64") or value.startswith("windows"):
        return "windows"
    if value in ("darwin", "macos", "osx"):
        return "macos"
    if value == "linux":
        return "linux"
    raise ValueError(
        f"unsupported target OS `{raw_os or value}` (expected linux, macos/darwin, or windows)"
    )


def binary_filename(name: str, target_os: str) -> str:
    return f"{name}.exe" if target_os == "windows" else name


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def build_bundle(
    *,
    bin_dir: Path,
    out_dir: Path,
    version: str,
    target_os: str,
    arch: str,
    archive_format: str = "auto",
) -> Path:
    version = validate_safe_segment("version", version)
    arch = validate_safe_segment("arch", arch)
    resolved_os = normalize_os_name(target_os)
    resolved_format = archive_format
    if resolved_format == "auto":
        resolved_format = "zip" if resolved_os == "windows" else "tar.gz"
    if resolved_format not in ("tar.gz", "zip"):
        raise ValueError(f"unsupported archive format: {resolved_format}")

    bin_dir = bin_dir.resolve()
    out_dir = out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    collected: list[tuple[str, Path]] = []
    for base_name in REQUIRED_BINARIES:
        fname = binary_filename(base_name, resolved_os)
        src = bin_dir / fname
        if not src.is_file():
            raise FileNotFoundError(
                f"missing required zen-personal release binary: {src}"
            )
        collected.append((fname, src))

    bundle_name = f"zen-personal-{version}-{resolved_os}-{arch}"
    stage_dir = (out_dir / bundle_name).resolve()
    if stage_dir.parent != out_dir:
        raise ValueError(f"stage directory escapes output directory: {stage_dir}")
    if stage_dir.exists():
        shutil.rmtree(stage_dir)
    stage_bin_dir = stage_dir / "bin"
    stage_bin_dir.mkdir(parents=True)

    checksums: list[tuple[str, str]] = []
    for fname, src in collected:
        dst = stage_bin_dir / fname
        shutil.copy2(src, dst)
        checksums.append((f"bin/{fname}", sha256_file(dst)))

    packaging_dir = Path(__file__).resolve().parent
    init_script_src = packaging_dir / "init-personal-workspace.py"
    if init_script_src.is_file():
        dst = stage_dir / "init-personal-workspace.py"
        shutil.copy2(init_script_src, dst)
        checksums.append(("init-personal-workspace.py", sha256_file(dst)))

    readme_src = packaging_dir / "README.md"
    if readme_src.is_file():
        dst = stage_dir / "README.md"
        readme_text = readme_src.read_text(encoding="utf-8")
        # Rewrite repo-relative markdown links (e.g. `[label](../editions/...)`) to plain
        # inline code so the standalone release archive contains no broken relative links.
        readme_text = re.sub(
            r"\[([^\]]+)\]\(\.\./[^)]+\)",
            r"`\1`",
            readme_text,
        )
        dst.write_text(readme_text, encoding="utf-8")
        checksums.append(("README.md", sha256_file(dst)))

    manifest = {
        "edition": "zen-personal",
        "version": version,
        "target_os": resolved_os,
        "arch": arch,
        "binaries": [fname for fname, _ in collected],
        "files": [{"path": rel, "sha256": digest} for rel, digest in checksums],
    }
    manifest_path = stage_dir / "manifest.json"
    manifest_path.write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    checksums.append(("manifest.json", sha256_file(manifest_path)))

    sums_path = stage_dir / "SHA256SUMS.txt"
    sums_path.write_text(
        "".join(f"{digest}  {rel}\n" for rel, digest in checksums),
        encoding="utf-8",
    )

    forbidden_names = {
        binary_filename(name, resolved_os) for name in FORBIDDEN_BINARIES
    }
    if resolved_format == "zip":
        archive_path = out_dir / f"{bundle_name}.zip"
        with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            for item in sorted(stage_dir.rglob("*")):
                if item.is_file():
                    if item.name in forbidden_names:
                        raise RuntimeError(f"forbidden binary staged: {item.name}")
                    zf.write(item, item.relative_to(out_dir))
    else:
        archive_path = out_dir / f"{bundle_name}.tar.gz"

        def _normalize_tarinfo(info: tarfile.TarInfo) -> tarfile.TarInfo:
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            if info.isfile() and "/bin/" in f"/{info.name}":
                info.mode = 0o755
            return info

        with tarfile.open(archive_path, "w:gz") as tf:
            for item in sorted(stage_dir.rglob("*")):
                if item.is_file() and item.name in forbidden_names:
                    raise RuntimeError(f"forbidden binary staged: {item.name}")
            tf.add(stage_dir, arcname=bundle_name, filter=_normalize_tarinfo)

    shutil.rmtree(stage_dir)
    return archive_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Package zen-personal binaries and helper scripts into a versioned release archive."
    )
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--out-dir", type=Path, required=True)
    parser.add_argument("--version", default="0.25.0-alpha.1")
    parser.add_argument("--target-os", default=normalize_os_name())
    parser.add_argument("--arch", default=platform.machine().lower() or "x86_64")
    parser.add_argument(
        "--format",
        choices=("auto", "tar.gz", "zip"),
        default="auto",
    )
    args = parser.parse_args(argv)
    archive = build_bundle(
        bin_dir=args.bin_dir,
        out_dir=args.out_dir,
        version=args.version,
        target_os=args.target_os,
        arch=args.arch,
        archive_format=args.format,
    )
    print(f"created {archive} (sha256={sha256_file(archive)})")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as err:
        print(f"error: {err}", file=sys.stderr)
        raise SystemExit(1)
