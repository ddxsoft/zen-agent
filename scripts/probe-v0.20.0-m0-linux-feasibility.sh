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
owner_token="$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
blocked=()
probe_json=''
control_cgroup="/sys/fs/cgroup/zen-m0-control-$owner_token"
probe_cgroup="/sys/fs/cgroup/zen-m0-probe-$owner_token"
cgroup_prepared=false
kill_tree_pass=false
outer_cleanup_pass=false

cleanup_cgroups_best_effort() {
  if [[ -d "$probe_cgroup" ]]; then
    [[ -f "$probe_cgroup/cgroup.kill" ]] && printf '1\n' > "$probe_cgroup/cgroup.kill" 2>/dev/null || true
    rmdir "$probe_cgroup" 2>/dev/null || true
  fi
  if [[ -d "$control_cgroup" ]]; then
    printf '%s\n' '-memory -pids' > /sys/fs/cgroup/cgroup.subtree_control 2>/dev/null || true
    while read -r process_id; do
      [[ -n "$process_id" ]] && printf '%s\n' "$process_id" > /sys/fs/cgroup/cgroup.procs 2>/dev/null || true
    done < "$control_cgroup/cgroup.procs"
    rmdir "$control_cgroup" 2>/dev/null || true
  fi
}
trap cleanup_cgroups_best_effort EXIT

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
actual_sha="$(git -c safe.directory="$repo" -C "$repo" rev-parse HEAD 2>/dev/null || true)"
[[ "$actual_sha" == "$candidate_sha" ]] || blocked+=("candidate_sha_mismatch:$actual_sha")
dirty="$(git -c safe.directory="$repo" -C "$repo" status --porcelain 2>/dev/null || true)"
[[ -z "$dirty" ]] || blocked+=(workspace_not_clean)
command -v python3 >/dev/null 2>&1 || blocked+=(python3_unavailable)
command -v unshare >/dev/null 2>&1 || blocked+=(unshare_unavailable)
command -v mount >/dev/null 2>&1 || blocked+=(mount_unavailable)
[[ -f /sys/fs/cgroup/cgroup.controllers ]] || blocked+=(cgroup_v2_unavailable)
[[ -w /sys/fs/cgroup/cgroup.subtree_control ]] || blocked+=(delegated_cgroup_unavailable)
grep -qw memory /sys/fs/cgroup/cgroup.controllers 2>/dev/null || blocked+=(memory_controller_unavailable)
grep -qw pids /sys/fs/cgroup/cgroup.controllers 2>/dev/null || blocked+=(pids_controller_unavailable)
unshare -Ur true >/dev/null 2>&1 || blocked+=(user_namespace_unavailable)
unshare --user --map-root-user true >/dev/null 2>&1 || blocked+=(mapped_user_namespace_unavailable)

if [[ ${#blocked[@]} -eq 0 ]]; then
  raw_error="$(mktemp -t zen-agent-m0-linux-error.XXXXXX)"
  if mkdir "$control_cgroup"; then
    while read -r process_id; do
      [[ -n "$process_id" ]] && printf '%s\n' "$process_id" > "$control_cgroup/cgroup.procs" 2>/dev/null || true
    done < /sys/fs/cgroup/cgroup.procs
    if printf '+memory +pids\n' > /sys/fs/cgroup/cgroup.subtree_control && mkdir "$probe_cgroup"; then
      printf '12\n' > "$probe_cgroup/pids.max"
      printf '%s\n' "$((128 * 1024 * 1024))" > "$probe_cgroup/memory.max"
      cgroup_prepared=true
    else
      blocked+=(cgroup_delegation_failed)
    fi
  else
    blocked+=(cgroup_control_create_failed)
  fi
fi

if [[ ${#blocked[@]} -eq 0 && "$cgroup_prepared" == true ]]; then
  raw_output="$(mktemp -t zen-agent-m0-linux-output.XXXXXX)"
  set +e
  (
    kill -STOP "$BASHPID"
    exec env M0_OWNER_TOKEN="$owner_token" M0_PROBE_CGROUP="$probe_cgroup" \
      unshare --user --map-root-user --mount --net --pid --fork --mount-proc \
      bash -c 'mount --make-rprivate / && exec python3 "$1"' bash \
      "$repo/scripts/probe-v0.20.0-m0-linux-payload.py"
  ) >"$raw_output" 2>"$raw_error" &
  launcher_pid=$!
  set -e
  launcher_stopped=false
  for _ in $(seq 1 100); do
    if [[ -r "/proc/$launcher_pid/status" ]] && grep -q '^State:[[:space:]]*T' "/proc/$launcher_pid/status"; then
      launcher_stopped=true
      break
    fi
    sleep 0.02
  done
  if [[ "$launcher_stopped" == true ]] && printf '%s\n' "$launcher_pid" > "$probe_cgroup/cgroup.procs"; then
    kill -CONT "$launcher_pid"
    set +e
    wait "$launcher_pid"
    probe_exit=$?
    set -e
  else
    probe_exit=1
    blocked+=(linux_launcher_cgroup_assignment_failed)
    kill -KILL "$launcher_pid" 2>/dev/null || true
    wait "$launcher_pid" 2>/dev/null || true
  fi
  probe_json="$(cat "$raw_output")"
  if [[ $probe_exit -ne 0 || -z "$probe_json" ]]; then
    error_digest="$(sha256sum "$raw_error" | cut -d' ' -f1)"
    blocked+=("linux_payload_failed:$error_digest")
    probe_json=''
  fi
  rm -f -- "$raw_output" "$raw_error"
fi

if [[ ${#blocked[@]} -eq 0 && -d "$probe_cgroup" ]]; then
  set +e
  (
    kill -STOP "$BASHPID"
    sleep 30 &
    wait
  ) &
  tree_pid=$!
  set -e
  tree_stopped=false
  for _ in $(seq 1 100); do
    if [[ -r "/proc/$tree_pid/status" ]] && grep -q '^State:[[:space:]]*T' "/proc/$tree_pid/status"; then
      tree_stopped=true
      break
    fi
    sleep 0.02
  done
  if [[ "$tree_stopped" == true ]] && printf '%s\n' "$tree_pid" > "$probe_cgroup/cgroup.procs"; then
    kill -CONT "$tree_pid"
    tree_populated=false
    for _ in $(seq 1 100); do
      if [[ "$(wc -l < "$probe_cgroup/cgroup.procs")" -ge 2 ]]; then
        tree_populated=true
        break
      fi
      sleep 0.02
    done
    if [[ "$tree_populated" == true ]] && printf '1\n' > "$probe_cgroup/cgroup.kill"; then
      wait "$tree_pid" 2>/dev/null || true
      if [[ "$(awk '$1 == "populated" { print $2 }' "$probe_cgroup/cgroup.events")" == 0 ]]; then
        kill_tree_pass=true
      fi
    fi
  fi
  if [[ "$kill_tree_pass" != true ]]; then
    blocked+=(linux_kill_process_tree_failed)
    kill -KILL "$tree_pid" 2>/dev/null || true
    wait "$tree_pid" 2>/dev/null || true
  fi
fi

if [[ -d "$probe_cgroup" ]]; then
  [[ -f "$probe_cgroup/cgroup.kill" ]] && printf '1\n' > "$probe_cgroup/cgroup.kill" 2>/dev/null || true
  rmdir "$probe_cgroup" 2>/dev/null || blocked+=(probe_cgroup_cleanup_failed)
fi
if [[ -d "$control_cgroup" ]]; then
  printf '%s\n' '-memory -pids' > /sys/fs/cgroup/cgroup.subtree_control 2>/dev/null || blocked+=(controller_cleanup_failed)
  while read -r process_id; do
    [[ -n "$process_id" ]] && printf '%s\n' "$process_id" > /sys/fs/cgroup/cgroup.procs 2>/dev/null || blocked+=(control_cgroup_escape_failed)
  done < "$control_cgroup/cgroup.procs"
  rmdir "$control_cgroup" 2>/dev/null || blocked+=(control_cgroup_cleanup_failed)
fi
if [[ ! -e "$probe_cgroup" && ! -e "$control_cgroup" ]]; then
  outer_cleanup_pass=true
fi

reason="$(IFS=';'; printf '%s' "${blocked[*]}")"
dirty_json='[]'
if [[ -n "$dirty" ]]; then
  dirty_json="$(printf '%s\n' "$dirty" | python3 -c 'import json,sys; print(json.dumps([line[3:].replace("\\", "/") for line in sys.stdin.read().splitlines() if line]))')"
fi

M0_SCENARIOS="$(IFS=,; printf '%s' "${scenario_ids[*]}")" \
M0_PROBE_JSON="$probe_json" M0_REASON="$reason" M0_DIRTY_JSON="$dirty_json" \
M0_STARTED="$started_at" M0_SHA="$candidate_sha" M0_OUTPUT="$output_path" \
M0_KILL_TREE_PASS="$kill_tree_pass" M0_OUTER_CLEANUP_PASS="$outer_cleanup_pass" \
M0_RUNNER_ID="${CI_RUNNER_ID:-unprotected-local-runner}" python3 - <<'PY'
import datetime
import hashlib
import json
import os
import platform

ids = os.environ["M0_SCENARIOS"].split(",")
reason = os.environ["M0_REASON"]
probe_raw = os.environ["M0_PROBE_JSON"]
probe = None
if probe_raw:
    try:
        probe = json.loads(probe_raw)
    except json.JSONDecodeError:
        reason = "linux_payload_invalid_json"
outcomes = {}
if probe:
    outcomes = {entry["id"]: entry["outcome"] for entry in probe.get("scenarios", [])}
    if probe.get("blocked_reason"):
        reason = probe["blocked_reason"]
outcomes["linux_kill_process_tree"] = "PASS" if os.environ["M0_KILL_TREE_PASS"] == "true" else "BLOCKED"
payload_cleanup = bool(probe and probe.get("payload_cleanup") == "PASS")
outer_cleanup = os.environ["M0_OUTER_CLEANUP_PASS"] == "true"
outcomes["linux_cleanup_complete"] = "PASS" if payload_cleanup and outer_cleanup else "BLOCKED"
now = datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z")
scenarios = []
for scenario_id in ids:
    outcome = outcomes.get(scenario_id, "BLOCKED")
    raw = hashlib.sha256(f"{scenario_id}\n{probe_raw or reason}".encode()).hexdigest()
    scenarios.append({
        "id": scenario_id,
        "outcome": outcome,
        "exit_code": 0 if outcome == "PASS" else 1,
        "started_at": os.environ["M0_STARTED"],
        "finished_at": now,
        "raw_output_sha256": raw,
    })
cleanup = "PASS" if payload_cleanup and outer_cleanup else "BLOCKED"
status = "PASS" if cleanup == "PASS" and all(item["outcome"] == "PASS" for item in scenarios) else "BLOCKED"
if status == "BLOCKED" and not reason:
    reason = "required_scenario_missing"
doc = {
    "schema_revision": "v0.20.0-m0-feasibility-v1",
    "platform": "linux_native",
    "status": status,
    "candidate_sha": os.environ["M0_SHA"],
    "dirty_paths": json.loads(os.environ["M0_DIRTY_JSON"]),
    "runner": {
        "os": platform.platform(),
        "os_build_or_kernel": platform.release(),
        "architecture": platform.machine(),
        "identity": os.environ["M0_RUNNER_ID"],
        "toolchain": f"python={platform.python_version()} unshare=util-linux",
    },
    "mechanism": {
        "filesystem": "mount_namespace_readonly_bind_landlock",
        "network": "network_namespace",
        "process": "pid_namespace_no_new_privs_seccomp_barrier",
        "resources": "delegated_cgroup_v2_tmpfs",
    },
    "scenarios": scenarios,
    "cleanup": {"status": cleanup, "remaining_artifacts": [] if cleanup == "PASS" else ["linux_payload_cleanup_unproven"]},
    "blocked_reason": None if status == "PASS" else reason[:512],
}
with open(os.environ["M0_OUTPUT"], "w", encoding="utf-8", newline="\n") as handle:
    json.dump(doc, handle, ensure_ascii=False, separators=(",", ":"))
    handle.write("\n")
print(status)
PY

status="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["status"])' "$output_path")"
if [[ "$status" != PASS ]]; then
  printf 'v0.20.0 M0 Linux native feasibility BLOCKED: %s\n' "$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["blocked_reason"])' "$output_path")" >&2
  exit 1
fi
printf 'v0.20.0 M0 Linux native feasibility PASS evidence=%s\n' "$output_path"
