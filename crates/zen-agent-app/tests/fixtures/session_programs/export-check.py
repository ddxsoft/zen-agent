"""Batch the required export boundaries in one container exec."""
import json
import os
from pathlib import Path
import subprocess

worker = "/opt/zen-agent/session-worker"
Path("outputs/report/report.pdf").write_bytes(b"changed")
Path("files/input.txt").write_bytes(b"saved")
Path("outputs/plain").write_bytes(b"plain")
if not Path("outputs/link").is_symlink():
    os.symlink("/etc/passwd", "outputs/link")
if not Path("outputs/hard").exists():
    os.link("outputs/plain", "outputs/hard")
if not Path("outputs/pipe").exists():
    os.mkfifo("outputs/pipe")
with open("outputs/large", "wb") as file:
    file.truncate(100 * 1024 * 1024 + 1)
for path in ["../escape", "/etc/passwd", "outputs/link", "outputs/plain",
             "outputs/hard", "outputs/pipe", "outputs/large"]:
    result = subprocess.run([worker, "--export-info", path], capture_output=True)
    assert result.returncode != 0, f"unsafe export accepted: {path}"
Path("outputs/race").write_bytes(b"before")
info = json.loads(subprocess.check_output([worker, "--export-info", "outputs/race"]))
Path("outputs/replacement").write_bytes(b"after")
os.replace("outputs/replacement", "outputs/race")
result = subprocess.run([worker, "--export", "outputs/race", info["fingerprint"]], capture_output=True)
assert result.returncode != 0, "replacement race accepted"
print("M2_EXPORT_GUARDS_PASS")
