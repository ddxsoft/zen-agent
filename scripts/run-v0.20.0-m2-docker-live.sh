#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
candidate_sha='' docker_cli_path='' cli_trust_root='' allowed_cli_owner='' allowed_cli_write_principal=''
endpoint='' allowed_endpoint_owner='' service_root=''
allowed_service_root_principal='' image_digest='' image_identity_manifest='' output_path=''
runner_identity='unprotected-local-runner'
projected_log_max_bytes=1048576
fixture_mode='' fixture_output='' fixture_marker=''

while (($#)); do
  case "$1" in
    --candidate-sha) candidate_sha="${2-}"; shift 2 ;;
    --docker-cli-path) docker_cli_path="${2-}"; shift 2 ;;
    --cli-trust-root) cli_trust_root="${2-}"; shift 2 ;;
    --allowed-cli-owner) allowed_cli_owner="${2-}"; shift 2 ;;
    --allowed-cli-write-principal) allowed_cli_write_principal="${2-}"; shift 2 ;;
    --endpoint) endpoint="${2-}"; shift 2 ;;
    --allowed-endpoint-owner) allowed_endpoint_owner="${2-}"; shift 2 ;;
    --service-root) service_root="${2-}"; shift 2 ;;
    --allowed-service-root-principal) allowed_service_root_principal="${2-}"; shift 2 ;;
    --image-digest) image_digest="${2-}"; shift 2 ;;
    --image-identity-manifest) image_identity_manifest="${2-}"; shift 2 ;;
    --output-path) output_path="${2-}"; shift 2 ;;
    --runner-identity) runner_identity="${2-}"; shift 2 ;;
    --fixture-mode) fixture_mode="${2-}"; shift 2 ;;
    --fixture-output) fixture_output="${2-}"; shift 2 ;;
    --fixture-marker) fixture_marker="${2-}"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 64 ;;
  esac
done

scenario_registry=(
docker_production_runtime_probe
docker_cli_identity_allowed docker_hostile_environment_rejected docker_local_endpoint_identity_allowed docker_remote_endpoint_rejected
docker_image_prepulled_by_digest docker_image_missing_rejected docker_image_stale_rejected docker_image_removal_never_pulls
docker_image_healthcheck_rejected docker_image_volume_rejected docker_create_stopped_before_evidence docker_prepared_record_bytes_digest_independent
docker_inspect_all_controls docker_service_root_acl_enforced docker_source_read_allowed docker_source_write_denied
docker_snapshot_swap_rejected docker_workspace_never_rw_mounted docker_implicit_writable_mount_rejected docker_tmpfs_bytes_limit_enforced
docker_tmpfs_inode_limit_enforced docker_readonly_layer_zero_write_enforced docker_shm_disabled docker_output_limit_enforced
docker_output_export_before_remove docker_ipv4_tcp_denied docker_ipv6_tcp_denied docker_udp_denied docker_dns_denied
docker_fork_bomb_contained docker_memory_limit_enforced docker_memory_swap_disabled docker_wall_clock_timeout_cleanup
docker_cancel_cleanup docker_child_process_cleanup docker_process_session_single_start docker_session_exchange_correlation
docker_oneshot_ready_before_exit docker_static_bundle_executes docker_script_interpreter_bundle_executes docker_plugin_bundle_executes
docker_mcp_session_bundle_executes docker_windows_native_bundle_rejected docker_create_then_service_crash_reconcile_only
docker_start_ambiguity_no_retry docker_daemon_identity_change_rejected docker_cli_identity_change_rejected
docker_orphan_identity_mismatch_preserved docker_cleanup_complete
)

blocked=()
add_blocked() { blocked+=("$(printf '%s' "$1" | tr '\r\n' '__' | cut -c1-160)"); }
sha_file() { [[ -f "$1" ]] && sha256sum "$1" | awk '{print $1}' || printf '%064d' 0; }

if [[ -n "$fixture_mode" ]]; then
  [[ -n "$fixture_output" && ! -e "$fixture_output" ]] || exit 64
  fixture_complete=0
  trap 'if ((fixture_complete == 0)); then rm -f -- "$fixture_output"; fi' EXIT INT TERM
  set +e
  python3 "$repo/scripts/test-v0.20.0-m2-streaming-redactor.py" --emit-fixture "$fixture_mode" "$fixture_marker" 2>/dev/null |
    python3 "$repo/scripts/support/v0200_m2_streaming_redactor.py" --output "$fixture_output" --max-bytes "$projected_log_max_bytes"
  fixture_status=("${PIPESTATUS[0]}" "${PIPESTATUS[1]}")
  set -e
  if ((fixture_status[0] != 0 || fixture_status[1] != 0)); then
    rm -f -- "$fixture_output"
    exit 2
  fi
  fixture_complete=1
  exit 0
fi

[[ "$candidate_sha" =~ ^[0-9a-f]{40}$ ]] || add_blocked candidate_sha_malformed
[[ "$image_digest" =~ ^[^@[:space:]]+@sha256:[0-9a-f]{64}$ ]] || add_blocked mutable_image
[[ -n "$output_path" ]] || { echo 'output path is required' >&2; exit 64; }
actual_sha="$(git -C "$repo" rev-parse HEAD 2>/dev/null || true)"
[[ "$actual_sha" == "$candidate_sha" ]] || add_blocked "candidate_sha_mismatch:$actual_sha"
tree="$(git -C "$repo" rev-parse "${candidate_sha}^{tree}" 2>/dev/null || true)"
[[ "$tree" =~ ^[0-9a-f]{40}$ ]] || tree="$(printf '%040d' 0)"
mapfile -t dirty_paths < <(git -C "$repo" status --porcelain | cut -c4- | tr '\\' '/')
((${#dirty_paths[@]} == 0)) || add_blocked dirty_tree
[[ "$docker_cli_path" == /* && -x "$docker_cli_path" ]] || add_blocked docker_cli_invalid
[[ "$cli_trust_root" == /* && -d "$cli_trust_root" ]] || add_blocked cli_trust_root_invalid
[[ -n "$allowed_cli_owner" ]] || add_blocked cli_owner_missing
[[ -n "$allowed_cli_write_principal" ]] || add_blocked cli_write_principal_missing
if [[ -d "$cli_trust_root" && -e "$docker_cli_path" ]]; then
  canonical_cli="$(readlink -f -- "$docker_cli_path" 2>/dev/null || true)"
  canonical_cli_root="$(readlink -f -- "$cli_trust_root" 2>/dev/null || true)"
  [[ -n "$canonical_cli" && "$canonical_cli" == "$canonical_cli_root/"* ]] || add_blocked docker_cli_outside_trust_root
fi
[[ "$endpoint" == unix:///* && "$endpoint" != *tcp://* && "$endpoint" != *ssh://* ]] || add_blocked remote_or_unknown_endpoint
[[ -n "$allowed_endpoint_owner" ]] || add_blocked endpoint_owner_missing
[[ "$service_root" == /* && -d "$service_root" ]] || add_blocked service_root_invalid
[[ -n "$allowed_service_root_principal" ]] || add_blocked service_root_principal_missing
[[ -f "$image_identity_manifest" ]] || add_blocked identity_manifest_missing
kernel="$(uname -sr 2>/dev/null || true)"
[[ "${kernel,,}" != *microsoft* ]] || add_blocked windows_vm_not_linux_host

test_source="$repo/crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs"
test_source_hash="$(sha_file "$test_source")"
identity_hash="$(sha_file "$image_identity_manifest")"
cli_hash="$(sha_file "$docker_cli_path")"
command_text='cargo test -j 1 -p zen-agent-adapters --test v0200_m2_docker_live docker_live_matrix --features full -- --ignored --exact --nocapture'
command_hash="$(printf '%s' "$command_text" | sha256sum | awk '{print $1}')"
started_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
result_path="$(mktemp "${TMPDIR:-/tmp}/zen-m2-live.XXXXXXXX.json")"
projection_dir="$(mktemp -d "${TMPDIR:-/tmp}/zen-m2-live.XXXXXXXX")"
chmod 700 -- "$projection_dir"
projected_log_path="$projection_dir/projected.log"
probe_path="$repo/target/v0200-m2-live/zen-agent-live-probe"
mkdir -p -- "$(dirname "$probe_path")"
if ! rustc --edition 2021 -C target-feature=+crt-static -C opt-level=2 -C strip=symbols "$repo/packaging/sandbox/v0.20.0/live-probe.rs" -o "$probe_path"; then
  add_blocked live_probe_build_failed
fi
trap 'rm -f -- "$result_path" "$projected_log_path"; rmdir -- "$projection_dir" 2>/dev/null || true' EXIT

if ((${#blocked[@]} == 0)); then
  export ZEN_AGENT_M2_DOCKER_LIVE=1 ZEN_AGENT_M2_LIVE_RESULT="$result_path"
  export ZEN_AGENT_M2_DOCKER_CLI="$docker_cli_path" ZEN_AGENT_M2_ENDPOINT="$endpoint"
  export ZEN_AGENT_M2_CLI_TRUST_ROOT="$cli_trust_root" ZEN_AGENT_M2_CLI_OWNER="$allowed_cli_owner"
  export ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL="$allowed_cli_write_principal"
  export ZEN_AGENT_M2_IMAGE_DIGEST="$image_digest" ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST="$image_identity_manifest"
  export ZEN_AGENT_M2_SERVICE_ROOT="$service_root" ZEN_AGENT_M2_ENDPOINT_OWNER="$allowed_endpoint_owner"
  export ZEN_AGENT_M2_SERVICE_OWNER="$allowed_service_root_principal"
  export ZEN_AGENT_M2_LIVE_PROBE="$probe_path"
  hostile_environment=(
    DOCKER_HOST DOCKER_CONTEXT DOCKER_CONFIG DOCKER_CERT_PATH DOCKER_TLS_VERIFY
    DOCKER_API_VERSION DOCKER_CLI_PLUGIN_EXTRA_DIRS DOCKER_AUTH_CONFIG
    DOCKER_CONTENT_TRUST DOCKER_CONTENT_TRUST_SERVER DOCKER_CUSTOM_HEADERS
    DOCKER_DEFAULT_PLATFORM HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY
    http_proxy https_proxy all_proxy no_proxy
  )
  clean_environment=(env)
  for name in "${hostile_environment[@]}"; do
    clean_environment+=( -u "$name" )
  done
  set +e
  "${clean_environment[@]}" cargo test -j 1 -p zen-agent-adapters --test v0200_m2_docker_live docker_live_matrix --features full -- --ignored --exact --nocapture 2>&1 |
    python3 "$repo/scripts/support/v0200_m2_streaming_redactor.py" --output "$projected_log_path" --max-bytes 1048576
  pipeline_status=("${PIPESTATUS[0]}" "${PIPESTATUS[1]}")
  cargo_status=${pipeline_status[0]}
  redactor_status=${pipeline_status[1]}
  set -e
  if ((cargo_status != 0 || redactor_status != 0)); then
    add_blocked live_test_failed
  fi
fi
[[ -f "$projected_log_path" ]] || add_blocked projected_log_missing
if [[ -f "$projected_log_path" ]] && (( $(wc -c < "$projected_log_path") > projected_log_max_bytes )); then
  add_blocked projected_log_too_large
fi
run_log_hash="$(sha_file "$projected_log_path")"
if grep -Eiq '(token|secret|password|owner[_-]?token)[[:space:]]*[=:][[:space:]]*[^[]|[a-z][a-z0-9+.-]*://[^/[:space:]:@]+:[^/[:space:]@]+@|(^|[^0-9a-fA-F])[0-9a-fA-F]{32}([^0-9a-fA-F]|$)' "$projected_log_path"; then
  add_blocked raw_log_secret_pattern
fi

scenario_json="$result_path"
if [[ ! -s "$scenario_json" ]]; then
  SCENARIOS="$(IFS=,; echo "${scenario_registry[*]}")" python3 - "$scenario_json" <<'PY'
import json, os, sys
items=[{"id":x,"outcome":"BLOCKED","positive_control":"BLOCKED","duration_ms":0,"raw_log_sha256":"0"*64} for x in os.environ["SCENARIOS"].split(",")]
json.dump({"scenarios":items},open(sys.argv[1],"w",encoding="utf-8"),separators=(",",":"))
PY
fi

mkdir -p -- "$(dirname "$output_path")"
SCENARIOS="$(IFS=,; echo "${scenario_registry[*]}")" BLOCKED="$(IFS=';'; echo "${blocked[*]}")" \
CANDIDATE_SHA="$candidate_sha" TREE="$tree" DIRTY="$(printf '%s\n' "${dirty_paths[@]-}")" RUNNER_IDENTITY="$runner_identity" \
DOCKER_CLI="$docker_cli_path" CLI_TRUST_ROOT="$cli_trust_root" CLI_HASH="$cli_hash" ENDPOINT="$endpoint" \
SERVICE_ROOT="$service_root" IMAGE_DIGEST="$image_digest" IDENTITY_HASH="$identity_hash" \
TEST_SOURCE_HASH="$test_source_hash" COMMAND_HASH="$command_hash" RUN_LOG_HASH="$run_log_hash" STARTED_AT="$started_at" OUTPUT_PATH="$output_path" \
python3 - "$scenario_json" <<'PY'
import datetime, hashlib, json, os, platform, sys
live=json.load(open(sys.argv[1],encoding="utf-8"))
required=os.environ["SCENARIOS"].split(",")
scenarios=live.get("scenarios",[])
ids=[x.get("id") for x in scenarios]
blocked=[x for x in os.environ.get("BLOCKED","").split(";") if x]
if sorted(ids)!=sorted(required) or len(ids)!=len(set(ids)): blocked.append("scenario_registry_mismatch")
if any(x.get("outcome")!="PASS" or x.get("positive_control")!="PASS" for x in scenarios): blocked.append("scenario_failure")
remaining=live.get("remaining_artifacts",[])
passed=not blocked and all(x.get("outcome")=="PASS" and x.get("positive_control")=="PASS" for x in scenarios) and not remaining
doc={
 "schema_revision":"v0.20.0-m2-docker-live-v1","host_kind":"linux_host","status":"PASS" if passed else "BLOCKED",
 "candidate":{"sha":os.environ["CANDIDATE_SHA"],"tree":os.environ["TREE"],"dirty_paths":[x for x in os.environ.get("DIRTY","").splitlines() if x]},
 "runner":{"identity":os.environ["RUNNER_IDENTITY"],"os":"Linux","os_build_or_kernel":platform.release(),"architecture":platform.machine()},
 "docker":{"cli_path":os.environ["DOCKER_CLI"],"cli_trust_root":os.environ["CLI_TRUST_ROOT"],"cli_sha256":os.environ["CLI_HASH"],"cli_policy_digest":live.get("cli_policy_digest","0"*64),"cli_authority_digest":live.get("cli_authority_digest","0"*64),"cli_version":live.get("cli_version",""),"endpoint":os.environ["ENDPOINT"],"endpoint_authority_digest":live.get("endpoint_authority_digest","0"*64),"daemon_version":live.get("daemon_version",""),"api_version":live.get("api_version",""),"os":live.get("daemon_os",""),"architecture":live.get("daemon_arch",""),"storage_driver":live.get("storage_driver","")},
 "service_root":{"path":os.environ["SERVICE_ROOT"],"authority_digest":live.get("service_root_authority_digest","0"*64),"control_root_authority_digest":live.get("control_root_authority_digest","0"*64)},
 "image":{"repo_digest":os.environ["IMAGE_DIGEST"],"id":live.get("image_id","sha256:"+"0"*64),"manifest_digest":live.get("manifest_digest","sha256:"+"0"*64),"config_digest":live.get("config_digest","sha256:"+"0"*64),"identity_manifest_sha256":os.environ["IDENTITY_HASH"]},
 "test":{"source_sha256":os.environ["TEST_SOURCE_HASH"],"command_sha256":os.environ["COMMAND_HASH"],"executable_sha256":live.get("test_binary_hash","0"*64),"raw_log_sha256":os.environ["RUN_LOG_HASH"]},
 "scenarios":scenarios,"cleanup":{"status":"PASS" if not remaining else "BLOCKED","remaining_artifacts":remaining},
 "blocked_reason":None if passed else ";".join(dict.fromkeys(blocked))[:512],"started_at":os.environ["STARTED_AT"],"finished_at":datetime.datetime.now(datetime.timezone.utc).isoformat()
}
open(os.environ["OUTPUT_PATH"],"w",encoding="utf-8").write(json.dumps(doc,separators=(",",":")))
print(f'v0.20.0 M2 Docker live status={doc["status"]} host=linux_host output={os.environ["OUTPUT_PATH"]}')
sys.exit(0 if passed else 2)
PY
