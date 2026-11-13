# BASE_IMAGE must contain the verified Python/document dependencies (and Git for M2b).
# Deployment pins the resulting image identity through the existing Docker profile.
ARG BASE_IMAGE
FROM ${BASE_IMAGE}
COPY --chmod=0755 zen-agent-session-worker /opt/zen-agent/session-worker
COPY --chmod=0755 zen-agent-document-worker /opt/document/worker
COPY --chmod=0555 git-transfer-worker.py /opt/zen-agent/git-transfer-worker.py
USER 65532:65532
WORKDIR /workspace
ENTRYPOINT ["/usr/local/bin/python3"]
