#!/usr/bin/env bash
# Native Linux PTY platform matrix for v0.18.4 M3. Same scenario IDs as Windows; no inference.
# inferred_from_windows: false
set -euo pipefail

CANDIDATE_SHA="${1:-}"
EVIDENCE_PATH="${2:-target/v0.18.4-m3/linux-platform.json}"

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

# Override forced Windows target-dir from .cargo/config.toml for native Linux builds.
LINUX_TARGET="${CARGO_TARGET_DIR_LINUX:-${ROOT}/target-linux}"
mkdir -p "${LINUX_TARGET}"
# CLI --config accepts string env values only (not inline tables).
CARGO_CFG=(
  --config "build.target-dir=\"${LINUX_TARGET}\""
  --config "env.CARGO_TARGET_DIR=\"${LINUX_TARGET}\""
)
export CARGO_BUILD_JOBS=1
export CARGO_INCREMENTAL=0

if [[ -n "$(git status --porcelain)" ]]; then
  echo "workspace must be clean before linux platform runner" >&2
  git status --porcelain >&2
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

if [[ ! -e /dev/ptmx && ! -e /dev/pts ]]; then
  echo "execution blocker: usable native PTY not found" >&2
  exit 1
fi

if ! command -v python3 >/dev/null 2>&1; then
  echo "execution blocker: python3 not available to serialize JSON; no alternate serializer configured" >&2
  exit 1
fi

mkdir -p "$(dirname "${EVIDENCE_PATH}")"
WORKDIR="$(mktemp -d "${TMPDIR:-/tmp}/m3-linux-XXXXXX")"
trap 'rm -rf "${WORKDIR}"' EXIT

FORBIDDEN_SENTINELS=(
  'M3_RAW_TOOL_SECRET'
  'M3_UNKNOWN_PAYLOAD'
  'M3_SECRET_SENTINEL_DO_NOT_LOG'
  "explicit_root""_legacy"
  "explicit_chat""_legacy"
  "legacy""_shim"
  "--ui"" legacy"
  "zen-agent-tui"".exe"
)

assert_no_sentinel() {
  local output_file="$1"
  local scenario_id="$2"
  local token
  for token in "${FORBIDDEN_SENTINELS[@]}"; do
    if grep -F -- "${token}" "${output_file}" >/dev/null 2>&1; then
      echo "sentinel present in scenario ${scenario_id}: ${token}" >&2
      return 1
    fi
  done
}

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

run_cargo_part() {
  local package="$1"
  local test="$2"
  local filter="$3"
  local exact="$4"
  local features="$5"
  local list_out="$6"
  local run_out="$7"

  local -a list_args=(test -p "${package}" --test "${test}")
  local list_cmd="cargo ${CARGO_CFG[*]} test -p ${package} --test ${test}"
  if [[ -n "${features}" ]]; then
    list_args+=(--features "${features}")
    list_cmd="${list_cmd} --features ${features}"
  fi
  list_args+=(-- --list)
  list_cmd="${list_cmd} -- --list"

  echo "[M3 linux list] ${list_cmd}"
  set +e
  cargo "${CARGO_CFG[@]}" "${list_args[@]}" >"${list_out}" 2>&1
  local list_exit=$?
  set -e
  cat "${list_out}"
  if [[ "${list_exit}" -ne 0 ]]; then
    echo "list failed exit ${list_exit}: ${list_cmd}" >&2
    return 1
  fi
  local discovered
  discovered="$(assert_nonzero_discovery "${list_out}" "${list_cmd}")"

  local -a run_args=(test -p "${package}" --test "${test}")
  local run_cmd="cargo ${CARGO_CFG[*]} test -p ${package} --test ${test}"
  if [[ -n "${features}" ]]; then
    run_args+=(--features "${features}")
    run_cmd="${run_cmd} --features ${features}"
  fi
  if [[ -n "${filter}" ]]; then
    if [[ "${exact}" == "true" ]]; then
      run_args+=("${filter}" -- --exact)
      run_cmd="${run_cmd} ${filter} -- --exact"
    else
      run_args+=("${filter}")
      run_cmd="${run_cmd} ${filter}"
    fi
  fi

  echo "[M3 linux run] ${run_cmd}"
  local start_ms end_ms duration_ms
  start_ms="$(date +%s%3N)"
  set +e
  cargo "${CARGO_CFG[@]}" "${run_args[@]}" >"${run_out}" 2>&1
  local run_exit=$?
  set -e
  end_ms="$(date +%s%3N)"
  duration_ms=$((end_ms - start_ms))
  cat "${run_out}"

  printf '%s\n' "${discovered}" >"${WORKDIR}/.last_discovered"
  printf '%s\n' "${run_exit}" >"${WORKDIR}/.last_exit"
  printf '%s\n' "${duration_ms}" >"${WORKDIR}/.last_duration"
  printf '%s\n' "${run_cmd}" >"${WORKDIR}/.last_command"
}

append_scenario() {
  local id="$1"
  local core="$2"
  local command="$3"
  local discovered="$4"
  local exit_code="$5"
  local surface="$6"
  local sentinel_absent="$7"
  local terminal_restored="$8"
  local duration_ms="$9"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "${id}" "${core}" "${command}" "${discovered}" "${exit_code}" \
    "${surface}" "${sentinel_absent}" "${terminal_restored}" "${duration_ms}" \
    >>"${WORKDIR}/scenarios.tsv"
}

run_scenario_cargo() {
  local id="$1"
  local package="$2"
  local test="$3"
  local filter="$4"
  local exact="$5"
  local features="$6"
  local surface="$7"
  local pty="$8"
  local list_out="${WORKDIR}/${id}.list.txt"
  local run_out="${WORKDIR}/${id}.run.txt"

  run_cargo_part "${package}" "${test}" "${filter}" "${exact}" "${features}" "${list_out}" "${run_out}"
  local discovered run_exit duration_ms run_cmd
  discovered="$(cat "${WORKDIR}/.last_discovered")"
  run_exit="$(cat "${WORKDIR}/.last_exit")"
  duration_ms="$(cat "${WORKDIR}/.last_duration")"
  run_cmd="$(cat "${WORKDIR}/.last_command")"

  assert_no_sentinel "${run_out}" "${id}"

  local sentinel_absent=true
  local terminal_restored=true
  if [[ "${run_exit}" -ne 0 ]]; then
    sentinel_absent=false
    if [[ "${pty}" == "true" ]]; then
      terminal_restored=false
    fi
  fi

  append_scenario "${id}" true "${run_cmd}" "${discovered}" "${run_exit}" \
    "${surface}" "${sentinel_absent}" "${terminal_restored}" "${duration_ms}"

  if [[ "${run_exit}" -ne 0 ]]; then
    echo "linux scenario ${id} failed with exit ${run_exit}" >&2
    return 1
  fi
}

run_scenario_multi() {
  local id="$1"
  local surface="$2"
  local pty="$3"
  shift 3
  # remaining args are quadruples: package test filter exact features (features may be empty token '-')
  local discovered_total=0
  local duration_total=0
  local commands=()
  local combined_out="${WORKDIR}/${id}.combined.txt"
  : >"${combined_out}"
  local exit_code=0

  while [[ "$#" -ge 5 ]]; do
    local package="$1" test="$2" filter="$3" exact="$4" features="$5"
    shift 5
    [[ "${features}" == "-" ]] && features=""
    local part_list="${WORKDIR}/${id}.${package}.${test}.list.txt"
    local part_run="${WORKDIR}/${id}.${package}.${test}.run.txt"
    if ! run_cargo_part "${package}" "${test}" "${filter}" "${exact}" "${features}" "${part_list}" "${part_run}"; then
      exit_code=1
      cat "${part_run}" >>"${combined_out}" || true
      break
    fi
    discovered_total=$((discovered_total + $(cat "${WORKDIR}/.last_discovered")))
    duration_total=$((duration_total + $(cat "${WORKDIR}/.last_duration")))
    commands+=("$(cat "${WORKDIR}/.last_command")")
    cat "${part_run}" >>"${combined_out}"
    local part_exit
    part_exit="$(cat "${WORKDIR}/.last_exit")"
    if [[ "${part_exit}" -ne 0 ]]; then
      exit_code="${part_exit}"
      break
    fi
  done

  assert_no_sentinel "${combined_out}" "${id}" || exit_code=1

  local sentinel_absent=true
  local terminal_restored=true
  if [[ "${exit_code}" -ne 0 ]]; then
    sentinel_absent=false
    if [[ "${pty}" == "true" ]]; then
      terminal_restored=false
    fi
  fi

  local IFS=' && '
  local command_joined="${commands[*]-}"
  unset IFS
  append_scenario "${id}" true "${command_joined}" "${discovered_total}" "${exit_code}" \
    "${surface}" "${sentinel_absent}" "${terminal_restored}" "${duration_total}"

  if [[ "${exit_code}" -ne 0 ]]; then
    echo "linux scenario ${id} failed with exit ${exit_code}" >&2
    return 1
  fi
}

run_scenario_artifact() {
  local id='artifact_identity_and_sentinel'
  local out="${WORKDIR}/${id}.run.txt"
  local start_ms end_ms duration_ms
  start_ms="$(date +%s%3N)"
  set +e
  cargo "${CARGO_CFG[@]}" metadata --no-deps --format-version 1 >"${out}" 2>&1
  local meta_exit=$?
  set -e
  end_ms="$(date +%s%3N)"
  duration_ms=$((end_ms - start_ms))
  cat "${out}"

  local exit_code=0
  if [[ "${meta_exit}" -ne 0 ]]; then
    exit_code=1
  fi
  if ! python3 - "${out}" <<'PY'
import json, sys
raw = open(sys.argv[1], encoding="utf-8").read()
# cargo may print progress lines before JSON; take the last object-looking chunk
start = raw.find("{")
if start < 0:
    raise SystemExit("cargo metadata JSON missing")
meta = json.loads(raw[start:])
versions = {pkg.get("version") for pkg in meta.get("packages", [])}
if "0.18.4" not in versions:
    raise SystemExit("artifact version 0.18.4 missing")
cli = next((p for p in meta["packages"] if p.get("name") == "zen-agent-cli"), None)
tui = next((p for p in meta["packages"] if p.get("name") == "zen-agent-tui"), None)
if cli is None or tui is None:
    raise SystemExit("required package metadata missing")
cli_bins = [t for t in cli.get("targets", []) if "bin" in t.get("kind", [])]
tui_bins = [t for t in tui.get("targets", []) if "bin" in t.get("kind", [])]
forbidden = [t["name"] for t in cli_bins + tui_bins if t.get("name") in {"zen-agent-cli", "zen-agent-tui", "zen-m3-next-rehearsal"}]
if forbidden:
    raise SystemExit(f"forbidden binary target: {','.join(forbidden)}")
if [t["name"] for t in cli_bins] != ["zen"]:
    raise SystemExit("CLI release binary set mismatch")
probe = next((t for t in tui_bins if t.get("name") == "zen-agent-tui-terminal-restore-probe"), None)
if probe is None:
    raise SystemExit("terminal restore probe target missing")
if "test-helpers" not in (probe.get("required-features") or []):
    raise SystemExit("terminal restore probe is not gated by test-helpers")
tui_release = [t for t in tui_bins if "test-helpers" not in (t.get("required-features") or [])]
if tui_release:
    raise SystemExit("TUI release binary target remains")
print("M2_ARTIFACT_CONTRACT_PASS release_terminal_client=zen probe=test-helpers")
PY
  then
    exit_code=1
  fi

  assert_no_sentinel "${out}" "${id}" || exit_code=1

  local sentinel_absent=true
  if [[ "${exit_code}" -ne 0 ]]; then
    sentinel_absent=false
  fi
  append_scenario "${id}" true 'cargo metadata --no-deps --format-version 1 + artifact contract' \
    1 "${exit_code}" 'artifact-0.18.4' "${sentinel_absent}" true "${duration_ms}"
  if [[ "${exit_code}" -ne 0 ]]; then
    echo "linux scenario ${id} failed with exit ${exit_code}" >&2
    return 1
  fi
}

: >"${WORKDIR}/scenarios.tsv"
STATUS="PASS"
FAILURE="null"

set +e
run_scenario_cargo canonical_root_tui zen-agent-cli default_entry_pty_smoke root_omitted_ui_launches_next_and_restores_terminal true '' 'connection:' true
rc=$?
run_scenario_cargo canonical_chat_tui zen-agent-cli default_entry_pty_smoke chat_omitted_ui_launches_next_and_restores_terminal true '' 'connection:' true
rc=$((rc | $?))
run_scenario_cargo canonical_launch_restore zen-agent-cli cli_launch_pty_smoke '' true '' 'connection:' true
rc=$((rc | $?))
run_scenario_cargo terminal_restore_normal_error_panic zen-agent-tui preview_pty_smoke '' true test-helpers 'restore' true
rc=$((rc | $?))
run_scenario_cargo composer_input_paste_submit zen-agent-tui-app composer_interaction_smoke '' true '' 'composer' false
rc=$((rc | $?))
run_scenario_multi resize_scroll_layout 'layout' false \
  zen-agent-tui-app layout_property_smoke '' true - \
  zen-agent-tui-app reducer_smoke resync_snapshot_preserves_upscrolled_viewport_and_terminal_resize_reflows true -
rc=$((rc | $?))
run_scenario_cargo operator_navigation zen-agent-tui-app operator_navigation_smoke '' true '' 'operator' false
rc=$((rc | $?))
run_scenario_cargo plain_repl_mode zen-agent-cli cli_chat_ask_mode_matrix canonical_chat_accepts_explicit_plain_mode true '' 'plain' false
rc=$((rc | $?))
run_scenario_cargo piped_ask_mode zen-agent-cli cli_ask_pipe_smoke '' true '' 'ask-pipe' false
rc=$((rc | $?))
run_scenario_cargo each_line_mode zen-agent-cli cli_ask_each_line_smoke '' true '' 'each-line' false
rc=$((rc | $?))
run_scenario_multi ctrl_c_ctrl_q 'chords' false \
  zen-agent-tui-app action_registry_smoke required_chords_resolve_to_the_frozen_commands true - \
  zen-agent-tui-app reducer_smoke ctrl_c false -
rc=$((rc | $?))
run_scenario_artifact
rc=$((rc | $?))
set -e

if [[ "${rc}" -ne 0 ]]; then
  STATUS="FAIL"
  FAILURE='"one or more linux platform scenarios failed"'
fi

python3 - "$CANDIDATE_SHA" "$STATUS" "$FAILURE" "${WORKDIR}/scenarios.tsv" "${EVIDENCE_PATH}" <<'PY'
import json, platform, sys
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
    "milestone": "v0.18.4-m3-linux-platform",
    "platform": "linux",
    "pty_backend": "native PTY via portable-pty",
    "os_name": "Linux",
    "os_version": platform.release(),
    "architecture": platform.machine(),
    "candidate_sha": candidate,
    "artifact_version": "0.18.4",
    "serialized_workspace_final_gate": "NOT RUN",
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

echo "M3 linux platform ${STATUS}: ${EVIDENCE_PATH}"
if [[ "${STATUS}" != "PASS" ]]; then
  exit 1
fi
