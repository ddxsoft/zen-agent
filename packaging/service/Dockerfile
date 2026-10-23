# Base references must be supplied as repository@sha256 from the deployment lock.
ARG RUST_IMAGE
ARG RUNTIME_IMAGE
FROM ${RUST_IMAGE} AS builder
RUN apt-get update && apt-get install -y --no-install-recommends python3 pkg-config && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
ENV CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --locked -p zen-agent-service && \
    mkdir -p /out && cp target/debug/zen-agent-service /out/zen-agent-service && strip /out/zen-agent-service
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo test --locked -p zen-agent-adapters --test mcp_external_contract --no-run --message-format=json > /tmp/probe-artifacts.jsonl && \
    python3 -c 'import json,shutil; rows=(json.loads(line) for line in open("/tmp/probe-artifacts.jsonl")); paths=[r["executable"] for r in rows if r.get("reason")=="compiler-artifact" and r["target"]["name"]=="mcp_external_contract" and r.get("executable")]; assert len(paths)==1; shutil.copyfile(paths[0],"/out/zen-mcp-contract-probe")' && \
    chmod 0755 /out/zen-mcp-contract-probe && strip /out/zen-mcp-contract-probe
FROM ${RUNTIME_IMAGE} AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libgcc-s1 && rm -rf /var/lib/apt/lists/* && \
    groupadd -g 10001 zen && useradd -u 10001 -g 10001 -M -d /data/zen zen && mkdir -p /data/zen
COPY --from=builder /out/zen-agent-service /usr/local/bin/zen-agent-service
USER 10001:10001
WORKDIR /data/zen
ENTRYPOINT ["/usr/local/bin/zen-agent-service"]
FROM runtime AS interop
COPY --from=builder /out/zen-mcp-contract-probe /usr/local/libexec/zen-mcp-contract-probe
