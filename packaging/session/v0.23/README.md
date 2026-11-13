# Session image

Build both Linux binaries with the repository lockfile: `zen-agent-session-worker`
from `zen-agent-adapters` (feature `full`) and `zen-agent-document-worker`. Put the
binaries beside this Dockerfile. Supply `BASE_IMAGE` with the verified Python,
Typst, Poppler and font assets from `packaging/document/v0.22.2`; M2b additionally
needs Git. Build without network or pulls, then register the resulting immutable
image identity with the existing Docker profile. Session mode uses
`ZEN_AGENT_SESSION_CONTAINERS=1` during the M2 transition.

Local extensions must already be in the read-only image under
`/opt/zen-agent/extensions/<normalized-tool-name>/`, with their registered
`manifest.json` and relative executable/script. Python uses
`/usr/local/bin/python3`; Node uses `/usr/local/bin/node`. Required secrets/config
injection and installation during execution are unavailable in this first mode;
missing dependencies fail explicitly. Host extension directories are never mounted.

An approved stdio MCP server must be an image bundle under
`/opt/zen-agent/mcp/<server-id>/`, using the existing workload bundle manifest and
file hashes. Configure its relative executable, exact allowed read-only tool names,
and an enabled local-process trust policy. Connecting requires Once approval;
changing the image, catalog or operator/trust configuration requires approval again.

The document worker runs as `/opt/document/worker --session files/report.json
outputs/report`. It accepts the existing validated document-engine input and creates
a new output directory. The legacy one-shot document endpoint is blocked in Session
mode. File delivery and authenticated downloads are provided by the M2-T6 flow.
