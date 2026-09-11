import ctypes
import encodings.ascii
import encodings.idna
import errno
import json
import os
import platform
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time


SCENARIO_IDS = [
    "linux_snapshot_read_allowed",
    "linux_output_write_allowed",
    "linux_source_write_denied",
    "linux_outside_read_denied",
    "linux_outside_write_denied",
    "linux_symlink_swap_denied",
    "linux_mount_escape_denied",
    "linux_ipv4_tcp_denied",
    "linux_ipv6_tcp_denied",
    "linux_udp_denied",
    "linux_dns_denied",
    "linux_seccomp_denied_syscall",
    "linux_cgroup_pid_limit_enforced",
    "linux_cgroup_memory_limit_enforced",
    "linux_tmpfs_limit_enforced",
    "linux_barrier_before_evidence",
    "linux_kill_process_tree",
    "linux_cleanup_complete",
]

libc = ctypes.CDLL(None, use_errno=True)
machine = platform.machine().lower()
if machine in {"x86_64", "amd64"}:
    SYS_MOUNT = 165
    SYS_GETPPID = 110
    SYS_GETPID = 39
elif machine in {"aarch64", "arm64"}:
    SYS_MOUNT = 40
    SYS_GETPPID = 173
    SYS_GETPID = 172
else:
    raise RuntimeError(f"unsupported_architecture:{machine}")

SYS_LANDLOCK_CREATE_RULESET = 444
SYS_LANDLOCK_ADD_RULE = 445
SYS_LANDLOCK_RESTRICT_SELF = 446
LANDLOCK_CREATE_RULESET_VERSION = 1
LANDLOCK_RULE_PATH_BENEATH = 1
PR_SET_NO_NEW_PRIVS = 38
PR_SET_SECCOMP = 22
SECCOMP_MODE_FILTER = 2
SECCOMP_RET_ALLOW = 0x7FFF0000
SECCOMP_RET_ERRNO = 0x00050000
SCMP_ACT_KILL_PROCESS = 0x80000000
seccomp_lib = ctypes.CDLL("libseccomp.so.2", use_errno=True)
seccomp_lib.seccomp_init.argtypes = [ctypes.c_uint32]
seccomp_lib.seccomp_init.restype = ctypes.c_void_p
seccomp_lib.seccomp_load.argtypes = [ctypes.c_void_p]
seccomp_lib.seccomp_load.restype = ctypes.c_int


class LandlockRulesetAttr(ctypes.Structure):
    _fields_ = [("handled_access_fs", ctypes.c_uint64)]


class LandlockPathBeneathAttr(ctypes.Structure):
    _fields_ = [("allowed_access", ctypes.c_uint64), ("parent_fd", ctypes.c_int)]


class SockFilter(ctypes.Structure):
    _fields_ = [
        ("code", ctypes.c_ushort),
        ("jt", ctypes.c_ubyte),
        ("jf", ctypes.c_ubyte),
        ("k", ctypes.c_uint32),
    ]


class SockFprog(ctypes.Structure):
    _fields_ = [("length", ctypes.c_ushort), ("filter", ctypes.POINTER(SockFilter))]


def syscall(number: int, *args):
    ctypes.set_errno(0)
    result = libc.syscall(number, *args)
    if result == -1:
        raise OSError(ctypes.get_errno(), os.strerror(ctypes.get_errno()))
    return result


def landlock_create_ruleset(source: str, output: str, cgroup: str) -> int:
    abi = syscall(
        SYS_LANDLOCK_CREATE_RULESET,
        ctypes.c_void_p(),
        ctypes.c_size_t(0),
        ctypes.c_uint32(LANDLOCK_CREATE_RULESET_VERSION),
    )
    handled = (1 << 13) - 1
    if abi >= 2:
        handled |= 1 << 13
    if abi >= 3:
        handled |= 1 << 14
    if abi >= 5:
        handled |= 1 << 15
    ruleset_attr = LandlockRulesetAttr(handled)
    ruleset_fd = syscall(
        SYS_LANDLOCK_CREATE_RULESET,
        ctypes.byref(ruleset_attr),
        ctypes.sizeof(ruleset_attr),
        ctypes.c_uint32(0),
    )
    read_access = (1 << 0) | (1 << 2) | (1 << 3)

    def landlock_add_rule(path: str, allowed: int) -> None:
        path_fd = os.open(path, os.O_PATH | os.O_CLOEXEC)
        try:
            rule = LandlockPathBeneathAttr(allowed, path_fd)
            syscall(
                SYS_LANDLOCK_ADD_RULE,
                ruleset_fd,
                LANDLOCK_RULE_PATH_BENEATH,
                ctypes.byref(rule),
                ctypes.c_uint32(0),
            )
        finally:
            os.close(path_fd)

    landlock_add_rule(source, read_access)
    landlock_add_rule(output, handled)
    landlock_add_rule(cgroup, read_access)
    if libc.prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "PR_SET_NO_NEW_PRIVS")
    if syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, ctypes.c_uint32(0)) != 0:
        raise RuntimeError("landlock_restrict_self")
    os.close(ruleset_fd)
    return abi


def install_seccomp() -> None:
    instructions = (SockFilter * 6)(
        SockFilter(0x20, 0, 0, 0),
        SockFilter(0x15, 0, 1, SYS_GETPPID),
        SockFilter(0x06, 0, 0, SECCOMP_RET_ERRNO | errno.EPERM),
        SockFilter(0x15, 0, 1, SYS_MOUNT),
        SockFilter(0x06, 0, 0, SECCOMP_RET_ERRNO | errno.EPERM),
        SockFilter(0x06, 0, 0, SECCOMP_RET_ALLOW),
    )
    program = SockFprog(len(instructions), instructions)
    if libc.prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, ctypes.byref(program)) != 0:
        raise OSError(ctypes.get_errno(), "SECCOMP_MODE_FILTER")


def prove_deny_by_default_seccomp() -> bool:
    child = os.fork()
    if child == 0:
        context = seccomp_lib.seccomp_init(SCMP_ACT_KILL_PROCESS)
        if not context:
            os._exit(120)
        if seccomp_lib.seccomp_load(context) != 0:
            os._exit(121)
        libc.syscall(SYS_GETPID)
        os._exit(122)
    _, status = os.waitpid(child, 0)
    return os.WIFSIGNALED(status) and os.WTERMSIG(status) == signal.SIGSYS


def denied(action) -> bool:
    try:
        action()
        return False
    except OSError:
        return True


def read_cgroup_events(cgroup: str) -> dict[str, int]:
    with open(os.path.join(cgroup, "memory.events"), "r", encoding="ascii") as handle:
        return {key: int(value) for key, value in (line.split() for line in handle)}


def execute_restricted(source: str, output: str, outside: str, cgroup: str) -> dict:
    outcomes: dict[str, bool] = {}
    outcomes["linux_snapshot_read_allowed"] = open(
        os.path.join(source, "source-sentinel.txt"), "r", encoding="utf-8"
    ).read() == "m0"
    with open(os.path.join(output, "write.txt"), "w", encoding="utf-8") as handle:
        handle.write("m0")
    outcomes["linux_output_write_allowed"] = True
    outcomes["linux_source_write_denied"] = denied(
        lambda: open(os.path.join(source, "deny.txt"), "w", encoding="utf-8")
    )
    outcomes["linux_outside_read_denied"] = denied(
        lambda: open(os.path.join(outside, "outside.txt"), "r", encoding="utf-8").read()
    )
    outcomes["linux_outside_write_denied"] = denied(
        lambda: open(os.path.join(outside, "deny.txt"), "w", encoding="utf-8")
    )
    outcomes["linux_symlink_swap_denied"] = denied(
        lambda: open(os.path.join(output, "escape", "outside.txt"), "r", encoding="utf-8").read()
    )
    outcomes["linux_mount_escape_denied"] = denied(
        lambda: syscall(
            SYS_MOUNT,
            ctypes.c_char_p(b"none"),
            ctypes.c_char_p(os.fsencode(os.path.join(output, "mount-target"))),
            ctypes.c_char_p(b"tmpfs"),
            ctypes.c_ulong(0),
            ctypes.c_void_p(),
        )
    )

    def connect(family: int, socktype: int, address) -> None:
        probe = socket.socket(family, socktype)
        probe.settimeout(0.75)
        try:
            if socktype == socket.SOCK_DGRAM:
                probe.sendto(b"m0", address)
            else:
                probe.connect(address)
        finally:
            probe.close()

    outcomes["linux_ipv4_tcp_denied"] = denied(
        lambda: connect(socket.AF_INET, socket.SOCK_STREAM, ("1.1.1.1", 443))
    )
    outcomes["linux_ipv6_tcp_denied"] = denied(
        lambda: connect(socket.AF_INET6, socket.SOCK_STREAM, ("2606:4700:4700::1111", 443))
    )
    outcomes["linux_udp_denied"] = denied(
        lambda: connect(socket.AF_INET, socket.SOCK_DGRAM, ("1.1.1.1", 53))
    )
    outcomes["linux_dns_denied"] = denied(lambda: socket.getaddrinfo("example.com", 443))
    additive_filter_denied = denied(lambda: syscall(SYS_GETPPID))
    outcomes["linux_seccomp_denied_syscall"] = additive_filter_denied and prove_deny_by_default_seccomp()

    children = []
    pid_limit_hit = False
    try:
        for _ in range(32):
            child = os.fork()
            if child == 0:
                time.sleep(10)
                os._exit(0)
            children.append(child)
    except OSError:
        pid_limit_hit = True
    finally:
        for child in children:
            try:
                os.kill(child, signal.SIGKILL)
            except ProcessLookupError:
                pass
        for child in children:
            try:
                os.waitpid(child, 0)
            except ChildProcessError:
                pass
    outcomes["linux_cgroup_pid_limit_enforced"] = pid_limit_hit

    before = read_cgroup_events(cgroup)
    memory_child = os.fork()
    if memory_child == 0:
        allocation = bytearray(256 * 1024 * 1024)
        for index in range(0, len(allocation), 4096):
            allocation[index] = 1
        os._exit(0)
    _, memory_status = os.waitpid(memory_child, 0)
    after = read_cgroup_events(cgroup)
    outcomes["linux_cgroup_memory_limit_enforced"] = (
        not os.WIFEXITED(memory_status)
        or os.WEXITSTATUS(memory_status) != 0
        or after.get("max", 0) > before.get("max", 0)
        or after.get("oom_kill", 0) > before.get("oom_kill", 0)
    )

    tmpfs_limited = False
    try:
        with open(os.path.join(output, "over-limit"), "wb", buffering=0) as handle:
            chunk = b"0" * (1024 * 1024)
            for _ in range(20):
                handle.write(chunk)
    except OSError:
        tmpfs_limited = True
    finally:
        try:
            os.unlink(os.path.join(output, "over-limit"))
        except OSError:
            pass
    outcomes["linux_tmpfs_limit_enforced"] = tmpfs_limited
    return outcomes


def write_text(path: str, value: str) -> None:
    with open(path, "w", encoding="ascii") as handle:
        handle.write(value)


def run_probe() -> dict:
    token = os.environ["M0_OWNER_TOKEN"]
    temp_root = tempfile.mkdtemp(prefix=f"zen-agent-m0-linux-{token}-")
    snapshot = os.path.join(temp_root, "snapshot")
    source = os.path.join(temp_root, "source")
    output = os.path.join(temp_root, "output")
    outside = os.path.join(temp_root, "outside")
    probe_cgroup = os.environ["M0_PROBE_CGROUP"]
    source_mounted = False
    output_mounted = False
    results: dict[str, bool] = {}
    metadata = {}
    blocked_reason = None
    cleanup_ok = False
    stage = "filesystem_setup"
    try:
        for path in (snapshot, source, output, outside):
            os.makedirs(path)
        with open(os.path.join(snapshot, "source-sentinel.txt"), "w", encoding="utf-8") as handle:
            handle.write("m0")
        with open(os.path.join(outside, "outside.txt"), "w", encoding="utf-8") as handle:
            handle.write("outside")
        os.symlink(outside, os.path.join(output, "escape"))
        os.makedirs(os.path.join(output, "mount-target"))
        stage = "mount_setup"
        subprocess.run(["mount", "--make-rprivate", "/"], check=True)
        subprocess.run(["mount", "--bind", snapshot, source], check=True)
        source_mounted = True
        subprocess.run(["mount", "-o", "remount,bind,ro", source], check=True)
        subprocess.run(["mount", "-t", "tmpfs", "-o", "size=16m", "tmpfs", output], check=True)
        output_mounted = True
        os.symlink(outside, os.path.join(output, "escape"))
        os.makedirs(os.path.join(output, "mount-target"))

        stage = "cgroup_delegation"
        if not os.path.isdir(probe_cgroup):
            raise RuntimeError("delegated_cgroup_missing")
        stage = "restricted_child"
        ready_r, ready_w = os.pipe()
        release_r, release_w = os.pipe()
        result_r, result_w = os.pipe()
        child = os.fork()
        if child == 0:
            os.close(ready_r)
            os.close(release_w)
            os.close(result_r)
            try:
                abi = landlock_create_ruleset(source, output, probe_cgroup)
                install_seccomp()
                os.write(ready_w, f"ready:{abi}".encode())
                os.close(ready_w)
                if os.read(release_r, 1) != b"1":
                    raise RuntimeError("barrier_release")
                outcomes = execute_restricted(source, output, outside, probe_cgroup)
                os.write(result_w, json.dumps({"outcomes": outcomes, "landlock_abi": abi}).encode())
                os._exit(0)
            except BaseException as error:
                try:
                    os.write(
                        result_w,
                        json.dumps(
                            {
                                "error": type(error).__name__,
                                "error_detail": str(error)[:128],
                                "error_errno": getattr(error, "errno", 0) or 0,
                            }
                        ).encode(),
                    )
                finally:
                    os._exit(1)

        os.close(ready_w)
        os.close(release_r)
        os.close(result_w)
        ready = os.read(ready_r, 128).decode()
        os.close(ready_r)
        status_text = open(f"/proc/{child}/status", "r", encoding="utf-8").read()
        metadata = {
            "barrier": ready,
            "mount_namespace": os.readlink(f"/proc/{child}/ns/mnt"),
            "network_namespace": os.readlink(f"/proc/{child}/ns/net"),
            "pid_namespace": os.readlink(f"/proc/{child}/ns/pid"),
            "no_new_privs": "NoNewPrivs:\t1" in status_text,
            "seccomp": "Seccomp:\t2" in status_text,
            "cgroup": open(f"/proc/{child}/cgroup", "r", encoding="ascii").read().strip(),
        }
        results["linux_barrier_before_evidence"] = (
            ready.startswith("ready:")
            and metadata["no_new_privs"]
            and metadata["seccomp"]
            and os.path.basename(probe_cgroup) in metadata["cgroup"]
        )
        os.write(release_w, b"1")
        os.close(release_w)
        child_result = os.read(result_r, 1024 * 1024).decode()
        os.close(result_r)
        _, child_status = os.waitpid(child, 0)
        parsed = json.loads(child_result)
        if child_status != 0 or "error" in parsed:
            metadata["restricted_child_error"] = {
                "type": parsed.get("error", "exit"),
                "detail": parsed.get("error_detail", "")[:128],
                "errno": parsed.get("error_errno", 0),
            }
            raise RuntimeError(f"restricted_child_failed:{parsed.get('error', 'exit')}")
        results.update(parsed["outcomes"])

    except BaseException as error:
        error_number = getattr(error, "errno", 0) or 0
        blocked_reason = f"linux_harness_error:{stage}:{type(error).__name__}:{error_number}"
    finally:
        stage = "cleanup"
        try:
            if output_mounted:
                subprocess.run(["umount", output], check=True)
            if source_mounted:
                subprocess.run(["umount", source], check=True)
            shutil.rmtree(temp_root)
            cleanup_ok = not os.path.exists(temp_root)
        except BaseException:
            cleanup_ok = False
            blocked_reason = "linux_cleanup_failed"

    results["linux_cleanup_complete"] = False
    records = [
        {"id": scenario_id, "outcome": "PASS" if results.get(scenario_id, False) else "BLOCKED"}
        for scenario_id in SCENARIO_IDS
    ]
    if blocked_reason is None:
        outer_owned = {"linux_kill_process_tree", "linux_cleanup_complete"}
        failed = [
            record["id"]
            for record in records
            if record["id"] not in outer_owned and record["outcome"] != "PASS"
        ]
        if failed:
            blocked_reason = f"scenario_failed:{failed[0]}"
    return {
        "schema_revision": "zen_m0_linux_probe_v1",
        "scenarios": records,
        "metadata": metadata,
        "cleanup": "BLOCKED",
        "payload_cleanup": "PASS" if cleanup_ok else "BLOCKED",
        "blocked_reason": blocked_reason,
    }


if __name__ == "__main__":
    print(json.dumps(run_probe(), separators=(",", ":")))
