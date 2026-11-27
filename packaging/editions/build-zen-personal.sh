#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROFILE="release"
LOCAL_EMBEDDINGS="true"

usage() {
  cat <<'EOF'
Usage: build-zen-personal.sh [--profile dev|release] [--no-local-embeddings]

Builds the single-user personal local distribution binaries:
  - zen-personal (local daemon & profile CLI)
  - zen          (interactive CLI + embedded TUI)
  - zen-agent-acp (IDE ACP bridge)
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

PERSONAL_FEATURE_ARGS=()
if [[ "$LOCAL_EMBEDDINGS" == "false" ]]; then
  PERSONAL_FEATURE_ARGS=(--no-default-features)
fi

cd "$ROOT"
echo "[zen-personal] Building zen-personal daemon (${PROFILE}, local-embeddings=${LOCAL_EMBEDDINGS})..."
cargo build --locked "${PROFILE_ARGS[@]}" "${PERSONAL_FEATURE_ARGS[@]}" -p zen-personal

echo "[zen-personal] Building lightweight personal clients (${PROFILE})..."
cargo build --locked "${PROFILE_ARGS[@]}" -p zen-agent-cli -p zen-agent-acp

BIN_EXT=""
case "$(uname -s 2>/dev/null || echo unknown)" in
  MINGW*|MSYS*|CYGWIN*)
    BIN_EXT=".exe"
    ;;
esac

echo "[zen-personal] Verified distribution binaries:"
for bin in zen-personal zen zen-agent-acp; do
  path="$OUT_DIR/${bin}${BIN_EXT}"
  if [[ -z "$BIN_EXT" && -f "${path}.exe" && ! -x "$path" ]]; then
    path="${path}.exe"
  fi
  if [[ ! -x "$path" && ! -f "$path" ]]; then
    echo "missing expected binary: $path" >&2
    exit 1
  fi
  echo "  $path"
done
