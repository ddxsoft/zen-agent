#!/usr/bin/env python3
"""Check Docker's context against the repository inputs recorded by cargo check."""

import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[2]
DOCKERFILE = ROOT / "packaging/service/Dockerfile"


def compiler_inputs(messages):
    """Use rustc dep-info so includes in test-only code are skipped."""
    inputs = set()
    for line in messages:
        artifact = json.loads(line)
        if artifact.get("reason") != "compiler-artifact":
            continue
        manifest = Path(artifact["manifest_path"])
        if not manifest.is_relative_to(ROOT):
            continue
        for filename in map(Path, artifact["filenames"]):
            if filename.name == "build-script-build":
                build_hash = filename.parent.name.rsplit("-", 1)[1]
                dep_info = filename.with_name(f"build_script_build-{build_hash}.d")
            elif filename.suffix in (".rmeta", ".so"):
                dep_info = filename.with_name(filename.stem.removeprefix("lib") + ".d")
            else:
                continue
            for rule in dep_info.read_text().splitlines():
                # rustc emits a phony target for each file it read.
                if not rule.endswith(":") or rule.startswith("#"):
                    continue
                path = (ROOT / shlex.split(rule[:-1])[0]).resolve()
                if path.is_relative_to(ROOT) and not path.is_relative_to(filename.parents[2]):
                    inputs.add(path.relative_to(ROOT).as_posix())
    if not inputs:
        raise ValueError("cargo check did not report any workspace compiler inputs")
    return sorted(inputs)


def main():
    with Path(sys.argv[1]).open() as messages:
        inputs = compiler_inputs(messages)
    with tempfile.TemporaryDirectory() as directory:
        probe = Path(directory) / "Dockerfile"
        probe.write_text("FROM scratch\nCOPY " + json.dumps([*inputs, "/src/"]) + "\n")
        override = DOCKERFILE.with_suffix(".dockerignore")
        if override.exists():
            probe.with_suffix(".dockerignore").write_bytes(override.read_bytes())
        subprocess.run(
            ["docker", "buildx", "build", "--file", str(probe), "--output",
             "type=cacheonly", "--progress", "quiet", "."],
            cwd=ROOT,
            check=True,
        )
    print(f"Docker context contains {len(inputs)} workspace compiler inputs")


if __name__ == "__main__":
    main()
