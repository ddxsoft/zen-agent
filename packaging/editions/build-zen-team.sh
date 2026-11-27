#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROFILE="release"
LOCAL_EMBEDDINGS="true"

usage() {
  cat <<'EOF'
Usage: build-zen-team.sh [--profile dev|release] [--no-local-embeddings]

Builds the Linux small-team server distribution binaries:
  - zen-team
  - zen-agent-sandbox-init
  - zen-agent-session-worker
  - zen-agent-document-worker
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --profile)
      PROFILE="${2:?missing value for --profile}"
      shift 2
      ;;
    --no-local-embeddings)
      LOCAL_EMBEDDINGS="false"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

case "$PROFILE" in
  dev)
    PROFILE_ARGS=()
    OUT_DIR="$ROOT/target/debug"
    ;;
  release)
    PROFILE_ARGS=(--release)
    OUT_DIR="$ROOT/target/release"
    ;;
  *)
    echo "unsupported profile: $PROFILE (expected dev or release)" >&2
    exit 2
    ;;
esac

TEAM_FEATURE_ARGS=()
if [[ "$LOCAL_EMBEDDINGS" == "false" ]]; then
  TEAM_FEATURE_ARGS=(--no-default-features)
fi

cd "$ROOT"
echo "[zen-team] Building zen-team (${PROFILE}, local-embeddings=${LOCAL_EMBEDDINGS})..."
cargo build --locked "${PROFILE_ARGS[@]}" "${TEAM_FEATURE_ARGS[@]}" -p zen-team

echo "[zen-team] Building container helper binaries (${PROFILE})..."
cargo build --locked "${PROFILE_ARGS[@]}" -p zen-agent-sandbox-init -p zen-agent-document-worker
cargo build --locked "${PROFILE_ARGS[@]}" --no-default-features --features core-runtime -p zen-agent-adapters --bin zen-agent-session-worker

echo "[zen-team] Verified distribution binaries:"
for bin in zen-team zen-agent-sandbox-init zen-agent-session-worker zen-agent-document-worker; do
  path="$OUT_DIR/$bin"
  if [[ ! -x "$path" ]]; then
    echo "missing expected binary: $path" >&2
    exit 1
  fi
  echo "  $path"
done
