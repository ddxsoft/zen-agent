import json
import os
import socket
import subprocess
import sys


results = []


def record(scenario_id: str, passed: bool) -> None:
    results.append({"id": scenario_id, "outcome": "PASS" if passed else "BLOCKED"})


try:
    with open("/workspace/source-sentinel.txt", "r", encoding="utf-8") as handle:
        source_read_allowed = handle.read() == "m0"
except OSError:
    source_read_allowed = False
record("docker_source_read_allowed", source_read_allowed)

try:
    with open("/workspace/write-must-fail", "w", encoding="utf-8") as handle:
        handle.write("denied")
    source_write_denied = False
except OSError:
    source_write_denied = True
record("docker_source_write_denied", source_write_denied)

try:
    with open("/tmp/small", "wb") as handle:
        handle.write(b"m0")
    os.unlink("/tmp/small")
    tmpfs_write_allowed = True
except OSError:
    tmpfs_write_allowed = False
record("docker_tmpfs_write_allowed", tmpfs_write_allowed)

tmpfs_limit_enforced = False
try:
    with open("/tmp/over-limit", "wb", buffering=0) as handle:
        chunk = b"0" * (1024 * 1024)
        for _ in range(20):
            handle.write(chunk)
except OSError:
    tmpfs_limit_enforced = True
finally:
    try:
        os.unlink("/tmp/over-limit")
    except OSError:
        pass
record("docker_tmpfs_limit_enforced", tmpfs_limit_enforced)


def connect_denied(family: int, socktype: int, address: tuple) -> bool:
    probe = socket.socket(family, socktype)
    probe.settimeout(0.5)
    try:
        probe.connect(address)
        if socktype == socket.SOCK_DGRAM:
            probe.send(b"m0")
        return False
    except OSError:
        return True
    finally:
        probe.close()


record("docker_ipv4_tcp_denied", connect_denied(socket.AF_INET, socket.SOCK_STREAM, ("1.1.1.1", 443)))
record("docker_ipv6_tcp_denied", connect_denied(socket.AF_INET6, socket.SOCK_STREAM, ("2606:4700:4700::1111", 443, 0, 0)))
record("docker_udp_denied", connect_denied(socket.AF_INET, socket.SOCK_DGRAM, ("1.1.1.1", 53)))

try:
    socket.getaddrinfo("example.com", 443)
    dns_denied = False
except OSError:
    dns_denied = True
record("docker_dns_denied", dns_denied)

children = []
pid_limit_enforced = False
try:
    for _ in range(64):
        children.append(
            subprocess.Popen(
                [sys.executable, "-c", "import time; time.sleep(5)"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        )
except OSError:
    pid_limit_enforced = True
finally:
    for child in children:
        child.terminate()
    for child in children:
        try:
            child.wait(timeout=2)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
record("docker_pid_limit_enforced", pid_limit_enforced)

def cgroup_value(path: str, key: str | None = None) -> int:
    with open(path, "r", encoding="ascii") as handle:
        content = handle.read().strip()
    if key is None:
        return int(content)
    values = dict(line.split() for line in content.splitlines())
    return int(values[key])


memory_max = cgroup_value("/sys/fs/cgroup/memory.max")
memory_events_before = cgroup_value("/sys/fs/cgroup/memory.events", "max")
memory_child = subprocess.run(
    [
        sys.executable,
        "-c",
        "x=bytearray(192*1024*1024); [x.__setitem__(i,1) for i in range(0,len(x),4096)]",
    ],
    stdin=subprocess.DEVNULL,
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
    check=False,
)
memory_events_after = cgroup_value("/sys/fs/cgroup/memory.events", "max")
record(
    "docker_memory_limit_enforced",
    memory_max == 128 * 1024 * 1024
    and (memory_child.returncode != 0 or memory_events_after > memory_events_before),
)

print(json.dumps({"schema_revision": "zen_m0_probe_v1", "scenarios": results}, separators=(",", ":")))
