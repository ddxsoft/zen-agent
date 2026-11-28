# Base references must be supplied as repository@sha256 from the deployment lock.
ARG RUST_IMAGE=rust:1.98.0-bookworm@sha256:82150a52ec202c1b14d7817e14516c392bb7f5cfebd88f1ed531cb37ebd39922
ARG CARGO_SOURCE=online
ARG RUNTIME_IMAGE=debian:bookworm-slim@sha256:7ff6ba31527b9e336162fa061746c366c4b2032f4d2cff2078bea43f78efe3f8
FROM ${RUST_IMAGE} AS build-base
RUN apt-get update && apt-get install -y --no-install-recommends python3 pkg-config && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
ENV CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_NET_GIT_FETCH_WITH_CLI=true
FROM build-base AS deps-online
FROM build-base AS deps-vendored
COPY --from=cargo-vendor / /opt/cargo-vendor/
RUN cat /opt/cargo-vendor/.cargo-config.toml >> /src/.cargo/config.toml
ENV CARGO_NET_OFFLINE=true
FROM deps-${CARGO_SOURCE} AS builder
ARG ENABLE_LOCAL_EMBEDDINGS=true
RUN --mount=type=secret,id=taiyi_git_config \
    --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    rustc --version && cargo --version && \
    if [ "${ENABLE_LOCAL_EMBEDDINGS}" = "true" ]; then \
      GIT_CONFIG_GLOBAL=/run/secrets/taiyi_git_config cargo build --locked --release -p zen-team; \
    else \
      GIT_CONFIG_GLOBAL=/run/secrets/taiyi_git_config cargo build --locked --release -p zen-team --no-default-features; \
    fi && \
    mkdir -p /out && cp target/release/zen-team /out/zen-team && strip /out/zen-team
FROM builder AS probe-builder
RUN --mount=type=secret,id=taiyi_git_config \
    --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    GIT_CONFIG_GLOBAL=/run/secrets/taiyi_git_config cargo test --locked -p zen-agent-adapters --test mcp_external_contract --no-run --message-format=json > /tmp/probe-artifacts.jsonl && \
    python3 -c 'import json,shutil; rows=(json.loads(line) for line in open("/tmp/probe-artifacts.jsonl")); paths=[r["executable"] for r in rows if r.get("reason")=="compiler-artifact" and r["target"]["name"]=="mcp_external_contract" and r.get("executable")]; assert len(paths)==1; shutil.copyfile(paths[0],"/out/zen-mcp-contract-probe")' && \
    chmod 0755 /out/zen-mcp-contract-probe && strip /out/zen-mcp-contract-probe
FROM ${RUNTIME_IMAGE} AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libgcc-s1 && rm -rf /var/lib/apt/lists/* && \
    groupadd -g 10001 zen && useradd -u 10001 -g 10001 -M -d /data/zen zen && \
    mkdir -p /data/zen && chown 10001:10001 /data/zen
COPY --from=builder /out/zen-team /usr/local/bin/zen-team
RUN ln -s /usr/local/bin/zen-team /usr/local/bin/zen-agent-service
# Container runs unprivileged as UID/GID 10001:10001 for /data/zen.
# Isolated Docker session workspaces require supplementary group GID 65532
# (configured via systemd SupplementaryGroups=65532 on bare metal, or
# `--group-add 65532` when running this container against a host workspace volume).
USER 10001:10001
WORKDIR /data/zen
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["/usr/local/bin/zen-team", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/zen-team"]
FROM runtime AS interop
COPY --from=probe-builder /out/zen-mcp-contract-probe /usr/local/libexec/zen-mcp-contract-probe
