#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  printf 'usage: %s CANDIDATE_SHA OUTPUT_PATH\n' "$0" >&2
  exit 64
fi

candidate_sha="$1"
output_path="$2"
repo="$(cd "$(dirname "$0")/.." && pwd -P)"
mkdir -p "$(dirname "$output_path")"
started_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
blocked=()

scenario_ids=(
  linux_snapshot_read_allowed linux_output_write_allowed linux_source_write_denied
  linux_outside_read_denied linux_outside_write_denied linux_symlink_swap_denied
  linux_mount_escape_denied linux_ipv4_tcp_denied linux_ipv6_tcp_denied linux_udp_denied
  linux_dns_denied linux_seccomp_denied_syscall linux_cgroup_pid_limit_enforced
  linux_cgroup_memory_limit_enforced linux_tmpfs_limit_enforced linux_barrier_before_evidence
  linux_kill_process_tree linux_cleanup_complete
)

[[ "$candidate_sha" =~ ^[0-9a-f]{40}$ ]] || blocked+=(candidate_sha_malformed)
[[ "$(uname -s)" == Linux ]] || blocked+=(not_linux)
actual_sha="$(git -C "$repo" rev-parse HEAD 2>/dev/null || true)"
[[ "$actual_sha" == "$candidate_sha" ]] || blocked+=("candidate_sha_mismatch:$actual_sha")
dirty="$(git -C "$repo" status --porcelain 2>/dev/null || true)"
[[ -z "$dirty" ]] || blocked+=(workspace_not_clean)
[[ -n "${CI_RUNNER_ID:-}" ]] || blocked+=(protected_runner_identity_missing)
command -v python3 >/dev/null 2>&1 || blocked+=(python3_missing)
command -v unshare >/dev/null 2>&1 || blocked+=(unshare_missing)
command -v mount >/dev/null 2>&1 || blocked+=(mount_missing)
[[ -f /sys/fs/cgroup/cgroup.controllers ]] || blocked+=(cgroup_v2_missing)
[[ -r /proc/self/status ]] || blocked+=(proc_status_missing)

if command -v unshare >/dev/null 2>&1; then
  unshare -Ur true >/dev/null 2>&1 || blocked+=(user_namespace_unavailable)
  unshare -m true >/dev/null 2>&1 || blocked+=(mount_namespace_unavailable)
  unshare -n true >/dev/null 2>&1 || blocked+=(network_namespace_unavailable)
  unshare -p -f true >/dev/null 2>&1 || blocked+=(pid_namespace_unavailable)
fi

landlock_abi="unavailable"
if [[ -e /sys/kernel/security/landlock ]]; then
  landlock_abi="kernel_securityfs_present"
else
  blocked+=(landlock_abi_unverified)
fi
grep -q '^NoNewPrivs:' /proc/self/status 2>/dev/null || blocked+=(no_new_privs_unverified)
grep -q '^Seccomp:' /proc/self/status 2>/dev/null || blocked+=(seccomp_unverified)
[[ -w /sys/fs/cgroup ]] || blocked+=(delegated_cgroup_unavailable)

# Capability presence is not enforcement evidence. This feasibility result stays
# blocked until a protected Linux runner executes the fixed-operation child
# behind the pre-exec barrier and proves every negative and positive control.
blocked+=(namespace_landlock_seccomp_cgroup_execution_harness_not_qualified)

reason="$(IFS=';'; printf '%s' "${blocked[*]}")"
dirty_json='[]'
if [[ -n "$dirty" ]] && command -v python3 >/dev/null 2>&1; then
  dirty_json="$(printf '%s\n' "$dirty" | python3 -c 'import json,sys; print(json.dumps([line[3:].replace("\\", "/") for line in sys.stdin.read().splitlines() if line]))')"
fi

if command -v python3 >/dev/null 2>&1; then
  M0_SCENARIOS="$(IFS=,; printf '%s' "${scenario_ids[*]}")" \
  M0_REASON="$reason" M0_DIRTY_JSON="$dirty_json" M0_STARTED="$started_at" \
  M0_SHA="$candidate_sha" M0_LANDLOCK="$landlock_abi" M0_OUTPUT="$output_path" \
  M0_RUNNER_ID="${CI_RUNNER_ID:-unprotected-local-runner}" python3 - <<'PY'
import datetime, hashlib, json, os, platform
ids = os.environ["M0_SCENARIOS"].split(",")
reason = os.environ["M0_REASON"]
started = os.environ["M0_STARTED"]
now = datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z")
scenarios = []
for scenario_id in ids:
    raw = hashlib.sha256(f"{scenario_id}\n{reason}".encode()).hexdigest()
    scenarios.append({"id": scenario_id, "outcome": "BLOCKED", "exit_code": 1,
                      "started_at": started, "finished_at": now,
                      "raw_output_sha256": raw})
doc = {
    "schema_revision": "v0.20.0-m0-feasibility-v1",
    "platform": "linux_native", "status": "BLOCKED",
    "candidate_sha": os.environ["M0_SHA"],
    "dirty_paths": json.loads(os.environ["M0_DIRTY_JSON"]),
    "runner": {"os": platform.platform(), "os_build_or_kernel": platform.release(),
               "architecture": platform.machine(), "identity": os.environ["M0_RUNNER_ID"],
               "toolchain": f"python={platform.python_version()}"},
    "mechanism": {"filesystem": f"mount_namespace_landlock_candidate:{os.environ['M0_LANDLOCK']}",
                  "network": "network_namespace_candidate",
                  "process": "pid_namespace_no_new_privs_seccomp_barrier_candidate",
                  "resources": "cgroup_v2_tmpfs_candidate"},
    "scenarios": scenarios,
    "cleanup": {"status": "PASS", "remaining_artifacts": []},
    "blocked_reason": reason,
}
with open(os.environ["M0_OUTPUT"], "w", encoding="utf-8", newline="\n") as handle:
    json.dump(doc, handle, ensure_ascii=False, separators=(",", ":"))
    handle.write("\n")
PY
else
  printf 'v0.20.0 M0 Linux native feasibility BLOCKED: %s\n' "$reason" >&2
  exit 1
fi

printf 'v0.20.0 M0 Linux native feasibility BLOCKED: %s\n' "$reason" >&2
exit 1
