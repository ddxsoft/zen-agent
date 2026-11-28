#!/usr/bin/env bash
# zen-agent v0.25.0 单机团队模式目录与配置初始化脚本（Linux，默认无飞书配对码模式）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

TEAM_DOMAIN="${TEAM_DOMAIN:-zen.internal.example}"
PROFILE_DIR="${PROFILE_DIR:-/var/lib/zen-agent/team}"
WORKSPACE_ROOT="${WORKSPACE_ROOT:-/var/lib/zen-agent/workspaces}"
TEAM_HTTP_PORT="${TEAM_HTTP_PORT:-8089}"
TEAM_GRPC_PORT="${TEAM_GRPC_PORT:-50051}"
FEISHU_WEBHOOK_PORT="${FEISHU_WEBHOOK_PORT:-8088}"
ENABLE_FEISHU="${ENABLE_FEISHU:-0}"
DOCKER_CLI_VERSION="${DOCKER_CLI_VERSION:-}"
GENERATE_SELF_SIGNED="${GENERATE_SELF_SIGNED:-0}"
PYTHON="${PYTHON:-python3}"

if [[ "${PROFILE_DIR}" == *'$'* ]]; then
  echo 'PROFILE_DIR must not contain $: Nginx interprets variables in certificate paths.' >&2
  exit 1
fi

if [[ -z "${DOCKER_CLI_VERSION}" ]] && command -v docker >/dev/null 2>&1; then
  DOCKER_CLI_VERSION="$(docker version --format '{{.Client.Version}}' 2>/dev/null | head -n 1 || true)"
fi

# Python 3.9+ standard library provides JSON encoding and literal template values.
"${PYTHON}" -c 'import sys; assert sys.version_info >= (3, 9), "Python 3.9+ is required"'
RENDER_ARGS=(
  --profile-dir "${PROFILE_DIR}" --workspace-root "${WORKSPACE_ROOT}"
  --domain "${TEAM_DOMAIN}" --http-port "${TEAM_HTTP_PORT}"
  --grpc-port "${TEAM_GRPC_PORT}" --webhook-port "${FEISHU_WEBHOOK_PORT}"
)
if [[ "${ENABLE_FEISHU}" == "1" ]]; then
  RENDER_ARGS+=(--enable-feishu)
fi
if [[ -n "${DOCKER_CLI_VERSION}" ]]; then
  RENDER_ARGS+=(--docker-cli-version "${DOCKER_CLI_VERSION}")
fi

echo "[1/5] Preparing profile and workspace directories..."
mkdir -p "${PROFILE_DIR}" "${PROFILE_DIR}/sandbox-runtime" "${WORKSPACE_ROOT}"
chmod 700 "${PROFILE_DIR}" "${PROFILE_DIR}/sandbox-runtime" "${WORKSPACE_ROOT}"

echo "[2/5] Installing team-risk-policy.toml..."
POLICY_DEST="${PROFILE_DIR}/risk-policy.toml"
if [[ ! -f "${POLICY_DEST}" ]]; then
  cp "${REPO_ROOT}/packaging/policies/team-risk-policy.toml" "${POLICY_DEST}"
  chmod 600 "${POLICY_DEST}"
else
  echo "  kept existing ${POLICY_DEST}"
fi

echo "[3/5] Rendering service.json template..."
SERVICE_DEST="${PROFILE_DIR}/service.json"
if [[ ! -f "${SERVICE_DEST}" ]]; then
  "${PYTHON}" "${SCRIPT_DIR}/render-team-config.py" service "${SERVICE_DEST}" "${RENDER_ARGS[@]}"
  chmod 600 "${SERVICE_DEST}"
else
  echo "  kept existing ${SERVICE_DEST}"
fi

echo "[4/5] Generating KEK, bridge secret env template, and Nginx config..."
KEK_DEST="${PROFILE_DIR}/secret.kek"
if [[ ! -f "${KEK_DEST}" ]]; then
  "${PYTHON}" -c 'import os, sys; sys.stdout.write(os.urandom(32).hex() + "\n")' > "${KEK_DEST}"
  chmod 600 "${KEK_DEST}"
else
  echo "  kept existing ${KEK_DEST}"
fi
ENV_DEST="${PROFILE_DIR}/team.env.example"
if [[ ! -f "${ENV_DEST}" ]]; then
  BRIDGE_SECRET="$("${PYTHON}" -c 'import secrets; print(secrets.token_urlsafe(36))')"
  cat > "${ENV_DEST}" <<EOF
# Populate real secrets and chmod 600 before loading into systemd/shell:
ZEN_LOG_FORMAT=json
ZEN_AGENT_CHANNEL_BRIDGE_SECRET=${BRIDGE_SECRET}
OPENAI_API_KEY=replace_with_model_api_key
# Optional Feishu integration (only required if ENABLE_FEISHU=1):
# ZEN_AGENT_FEISHU_APP_SECRET=replace_with_feishu_app_secret
# ZEN_AGENT_FEISHU_VERIFICATION_TOKEN=replace_with_feishu_verification_token
EOF
  chmod 600 "${ENV_DEST}"
fi

TLS_DIR="${PROFILE_DIR}/tls"
mkdir -p "${TLS_DIR}" && chmod 700 "${TLS_DIR}"
TLS_CERT_FILE="${TLS_DIR}/server.crt"
TLS_KEY_FILE="${TLS_DIR}/server.key"
if [[ "${GENERATE_SELF_SIGNED}" == "1" && ! -f "${TLS_CERT_FILE}" ]]; then
  openssl req -x509 -nodes -newkey rsa:2048 -days 365 \
    -keyout "${TLS_KEY_FILE}" -out "${TLS_CERT_FILE}" \
    -subj "/CN=${TEAM_DOMAIN}" \
    -addext "subjectAltName=DNS:${TEAM_DOMAIN}"
  chmod 600 "${TLS_KEY_FILE}"
fi

NGINX_DEST="${PROFILE_DIR}/nginx-team.conf"
"${PYTHON}" "${SCRIPT_DIR}/render-team-config.py" nginx "${NGINX_DEST}" "${RENDER_ARGS[@]}"

echo "[5/5] Initialization complete. Next steps on this host:"
cat <<EOF
  1. Edit ${SERVICE_DEST}:
     - Verify auth.public_origin (https://${TEAM_DOMAIN})
     - Fill real Docker session image digest & docker.control allowlists (see packaging/session/v0.23/README.md)
     - Fill chat_model provider / base_url / model
  2. Verify ${KEK_DEST} (chmod 600, owned by service account) or configure systemd LoadCredentialEncrypted=zen-secret-kek.
  3. Fill ${ENV_DEST} (save as ${PROFILE_DIR}/team.env with chmod 600) and export env vars.
  4. Install ${NGINX_DEST} into Nginx (/etc/nginx/conf.d/zen-team.conf), ensure valid TLS cert/key, then:
       nginx -t && systemctl reload nginx
  5. Initialize DB, first Admin, and one-time pairing code (no Feishu required):
       DB_URL="sqlite://${PROFILE_DIR}/runtime-v0200.sqlite3"
       zen-team check-team-open-gate --database-url "\${DB_URL}" || true
       zen-team team-admin --database-url "\${DB_URL}" create-user --display-name "管理员" --org-role admin
       zen-team team-admin --database-url "\${DB_URL}" issue-pairing-code --user-id <ADMIN_UUID> --device-kind web --label "管理员浏览器"
  6. Verify preflight & start team service:
       zen-team check-team-deployment --profile-dir "${PROFILE_DIR}"
       zen-team check-team-open-gate --database-url "\${DB_URL}"
       zen-team serve --profile-dir "${PROFILE_DIR}"
  7. Open https://${TEAM_DOMAIN}/ (redirects to /team/) and verify readiness on loopback (Nginx denies external /health/*):
       curl -fsS -H "Host: ${TEAM_DOMAIN}" http://127.0.0.1:${TEAM_HTTP_PORT}/health/ready
     Expected: {"ready":true,"data_ready":true}
EOF
