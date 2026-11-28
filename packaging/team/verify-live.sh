#!/usr/bin/env bash
# Run only on the isolated Linux pilot fixture, never on a production Git remote.
set -euo pipefail

fail() {
  echo "BLOCKED: $*" >&2
  exit 1
}

[[ "$(uname -s)" == "Linux" ]] || fail "Linux host required for Docker live sign-off"
for name in ZEN_AGENT_SESSION_DOCKER_PROFILE ZEN_AGENT_SESSION_LIVE_PROFILE ZEN_AGENT_REPOSITORY_LIVE_CA; do
  value="${!name:-}"
  [[ "$value" == /* && -f "$value" && -r "$value" ]] || fail "$name must name a readable absolute fixture file"
  export "$name"
done
for name in ZEN_AGENT_SESSION_LIVE_SCOPE ZEN_AGENT_REPOSITORY_LIVE_SCOPE; do
  [[ "${!name:-all}" == "all" ]] || fail "$name must be all for full sign-off"
  export "$name=all"
done
[[ -z "${ZEN_AGENT_REPOSITORY_PUBLISH_RESUME:-}" ]] || fail "ZEN_AGENT_REPOSITORY_PUBLISH_RESUME must be unset for a fresh sign-off"
# Check the identity of this process, including supplementary groups.
[[ " $(id -G) " == *" 65532 "* ]] || fail "run as the Team service account with effective membership in GID 65532"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

run_exact() {
  local package="$1" target="$2" name="$3"
  shift 3
  local feature_args=(--no-default-features)
  if [[ "$package" == "zen-agent-service" ]]; then
    feature_args+=(--features edition-team)
  fi
  local listing
  # --list with the identical filter and ignore mode prevents a renamed or
  # cfg-disabled test from silently passing with zero tests executed.
  listing="$(cargo test -p "$package" "${feature_args[@]}" --test "$target" -j1 --locked -- "$name" --exact "$@" --list)"
  grep -Fxq "${name}: test" <<< "$listing" || fail "required live test not discovered: $name"
  cargo test -p "$package" "${feature_args[@]}" --test "$target" -j1 --locked -- "$name" --exact "$@" --test-threads=1 --nocapture
}

run_exact zen-agent-app session_container_live linux::agent_tools_use_session_container --ignored
run_exact zen-agent-app session_container_live repository_live::https_clones_keep_private_commits_separate --ignored
run_exact zen-agent-app session_container_live repository_publish_live::fixed_publish_conflict_and_reconcile --ignored
# SESSION_DOCKER_PROFILE remains exported here; absence would select FakeContainer.
run_exact zen-agent-service workspace_files workspace_http_is_authenticated_owned_and_versioned

echo "Docker live tests passed (Session tools, repository isolation, publish, HTTP Workspace)."
echo "Nginx, Feishu, browser workflows and revocation drills still require separate sign-off."
