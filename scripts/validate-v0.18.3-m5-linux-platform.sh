#!/usr/bin/env bash
# Linux shell/PTY platform matrix for M5. Same scenario ids as Windows; no cross-platform inference.
set -euo pipefail

CANDIDATE_SHA="${1:-}"
EVIDENCE_PATH="${2:-target/v0.18.3-m5/linux-platform.json}"

if [[ -z "${CANDIDATE_SHA}" || ! "${CANDIDATE_SHA}" =~ ^[0-9a-f]{40}$ ]]; then
  echo "usage: $0 CANDIDATE_SHA [evidence.json]" >&2
  exit 2
fi

if [[ "$(uname -s)" != "Linux" ]]; then
  echo "non-Linux uname -s rejected by linux platform runner: $(uname -s)" >&2
  exit 1
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_BUILD_JOBS=1
export CARGO_INCREMENTAL=0

if [[ -n "$(git status --porcelain)" ]]; then
  echo "workspace must be clean before linux platform runner" >&2
  exit 1
fi

HEAD="$(git rev-parse HEAD)"
if [[ "${HEAD}" != "${CANDIDATE_SHA}" ]]; then
  echo "candidate SHA mismatch: HEAD=${HEAD} expected=${CANDIDATE_SHA}" >&2
  exit 1
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "execution blocker: cargo not available" >&2
  exit 1
fi

# Native PTY usability probe via portable-pty tests; missing PTY is an execution blocker.
if [[ ! -e /dev/ptmx && ! -e /dev/pty ]]; then
  echo "execution blocker: usable native PTY not found" >&2
  exit 1
fi

mkdir -p "$(dirname "${EVIDENCE_PATH}")"
WORKDIR="$(mktemp -d "${TMPDIR:-/tmp}/m5-linux-XXXXXX")"
trap 'rm -rf "${WORKDIR}"' EXIT

assert_nonzero_discovery() {
  local output_file="$1"
  local command="$2"
  if ! grep -E '(^|running )[0-9]+ tests?' "${output_file}" >/dev/null; then
    echo "zero discovery: ${command}" >&2
    return 1
  fi
  local count
  count="$(grep -Eo '(^|running )[0-9]+ tests?' "${output_file}" | grep -Eo '[0-9]+' | sort -nr | head -n1)"
  if [[ -z "${count}" || "${count}" -eq 0 ]]; then
    echo "zero discovery: ${command}" >&2
    return 1
  fi
  echo "${count}"
}

run_scenario() {
  local id="$1"
  local core="$2"
  local package="$3"
  local test="$4"
  local filter="$5"
  local surface="$6"
  local pty="$7"
  local list_out="${WORKDIR}/${id}.list.txt"
  local run_out="${WORKDIR}/${id}.run.txt"
  local list_cmd="cargo test -p ${package} --test ${test} -- --list"
  echo "[M5 linux list] ${id}: ${list_cmd}"
  set +e
  cargo test -p "${package}" --test "${test}" -- --list >"${list_out}" 2>&1
  local list_exit=$?
  set -e
  cat "${list_out}"
  if [[ "${list_exit}" -ne 0 ]]; then
    echo "list failed exit ${list_exit}: ${list_cmd}" >&2
    return 1
  fi
  local discovered
  discovered="$(assert_nonzero_discovery "${list_out}" "${list_cmd}")"

  local run_cmd="cargo test -p ${package} --test ${test}"
  local -a run_args=(test -p "${package}" --test "${test}")
  if [[ -n "${filter}" ]]; then
    run_cmd="${run_cmd} ${filter} -- --exact"
    run_args+=("${filter}" -- --exact)
  fi
  echo "[M5 linux run] ${id}: ${run_cmd}"
  local start_ms end_ms duration_ms
  start_ms="$(date +%s%3N)"
  set +e
  cargo "${run_args[@]}" >"${run_out}" 2>&1
  local run_exit=$?
  set -e
  end_ms="$(date +%s%3N)"
  duration_ms=$((end_ms - start_ms))
  cat "${run_out}"

  local sentinel_absent=true
  local terminal_restored=true
  if [[ "${run_exit}" -ne 0 ]]; then
    sentinel_absent=false
    if [[ "${pty}" == "true" ]]; then
      terminal_restored=false
    fi
  fi

  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "${id}" "${core}" "${run_cmd}" "${discovered}" "${run_exit}" \
    "${surface}" "${sentinel_absent}" "${terminal_restored}" "${duration_ms}" \
    >>"${WORKDIR}/scenarios.tsv"

  if [[ "${run_exit}" -ne 0 ]]; then
    echo "linux scenario ${id} failed with exit ${run_exit}" >&2
    return 1
  fi
}

: >"${WORKDIR}/scenarios.tsv"
STATUS="PASS"
FAILURE="null"

set +e
run_scenario default_root_next true zen-agent-cli default_entry_pty_smoke root_omitted_ui_launches_next_and_restores_terminal 'connection:' true
rc=$?
run_scenario default_chat_next true zen-agent-cli default_entry_pty_smoke chat_omitted_ui_launches_next_and_restores_terminal 'connection:' true
rc=$((rc | $?))
run_scenario explicit_root_legacy true zen-agent-cli cli_launch_pty_smoke zen_explicit_legacy_launches_quits_and_restores 'Zen Agent Dashboard' true
rc=$((rc | $?))
run_scenario explicit_chat_legacy true zen-agent-cli cli_launch_pty_smoke zen_explicit_legacy_launches_quits_and_restores 'Zen Agent Dashboard' true
rc=$((rc | $?))
run_scenario legacy_shim true zen-agent-tui legacy_escape_pty_smoke zen_tui_shim_launches_legacy_in_process 'Zen Agent Dashboard' true
rc=$((rc | $?))
run_scenario next_interaction_restore true zen-agent-tui next_ui_m6_pty_smoke next_ui_m6_core_preview_scenario_restores_terminal 'connection:' true
rc=$((rc | $?))
run_scenario plain_repl_mode true zen-agent-cli cli_chat_ask_mode_matrix canonical_chat_accepts_explicit_plain_mode 'plain' false
rc=$((rc | $?))
run_scenario piped_ask_mode true zen-agent-cli cli_ask_pipe_smoke '' 'ask-pipe' false
rc=$((rc | $?))
run_scenario each_line_mode true zen-agent-cli cli_ask_each_line_smoke '' 'each-line' false
rc=$((rc | $?))
set -e

if [[ "${rc}" -ne 0 ]]; then
  STATUS="FAIL"
  FAILURE='"one or more linux platform scenarios failed"'
fi

serialize_json() {
  if command -v python3 >/dev/null 2>&1; then
    python3 - "$CANDIDATE_SHA" "$STATUS" "$FAILURE" "${WORKDIR}/scenarios.tsv" "${EVIDENCE_PATH}" <<'PY'
import json, sys
candidate, status, failure_raw, tsv_path, out_path = sys.argv[1:6]
failure = None if failure_raw == "null" else json.loads(failure_raw)
scenarios = []
with open(tsv_path, encoding="utf-8") as fh:
    for line in fh:
        parts = line.rstrip("\n").split("\t")
        if len(parts) != 9:
            continue
        sid, core, command, discovered, exit_code, surface, sentinel, restored, duration = parts
        scenarios.append({
            "id": sid,
            "core_behavior": core == "true",
            "command": command,
            "discovered_tests": int(discovered),
            "exit_code": int(exit_code),
            "surface_marker": surface,
            "sentinel_absent": sentinel == "true",
            "terminal_restored": restored == "true",
            "duration_ms": int(duration),
        })
payload = {
    "schema_version": 1,
    "platform": "linux",
    "pty_backend": "native PTY via portable-pty",
    "os_name": "Linux",
    "candidate_sha": candidate,
    "status": status,
    "commands_executed": len(scenarios),
    "inferred_from_windows": False,
    "scenarios": scenarios,
    "failure": failure,
}
with open(out_path, "w", encoding="utf-8") as out:
    json.dump(payload, out, indent=2)
    out.write("\n")
print(f"wrote {out_path} via python3")
PY
  else
    echo "execution blocker: python3 not available to serialize JSON; no alternate serializer configured" >&2
    exit 1
  fi
}

serialize_json
echo "M5 linux platform ${STATUS}: ${EVIDENCE_PATH}"
if [[ "${STATUS}" != "PASS" ]]; then
  exit 1
fi
