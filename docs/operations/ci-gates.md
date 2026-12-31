# Rust CI and manual release gates

The [Rust CI workflow](../../.github/workflows/ci.yml) runs workspace checks on Ubuntu 24.04 and personal-edition smoke tests on Ubuntu, macOS and Windows for branch pushes and pull requests. It fetches the public `ddxsoft/taiyi-llm` dependency with `cargo fetch --locked`. The checked-in lockfile pins all five crates at [v0.4.8](https://github.com/ddxsoft/taiyi-llm/tree/e2dc2fe9a1cc940daf63c18f47c189347b5a6ab0). Branch and pull request checks need no Taiyi secret. The separate version-tag [Service image workflow](../../.github/workflows/service-image.yml) still requires `TAIYI_LLM_READ_TOKEN` for its Docker build.

The personal matrix checks SQLite migration and recovery, stream ordering and byte limits, and the native sandbox. Migration tests pause the final SQLite connection while it returns to the pool, check the committed data with an immutable reader, and ensure that a nonempty WAL or shared-memory file still blocks publication. The integration suite also covers fresh profiles, restarts, rollback and refusal of unowned team sessions. The Docker workspace output broker only supports Linux and Windows filesystem identities. On macOS, broker construction returns `BackendUnavailable` before the service root is touched. This leaves personal mode available and prevents Docker output from being applied through an unverified path. The macOS job covers the personal edition only. The Docker output-candidate and sealed document integration suites that require a working output broker need a Linux or Windows host.

The CLI tests exercise managed daemon startup and shutdown on Unix. PID records belong to the original profile directory, so copying a profile does not transfer control of its daemon. A legacy record with a relative directory is ignored. On macOS the CLI also checks the process owner, start time and launch arguments before recording or stopping a daemon. An old macOS record without a verifiable start time cannot authorize a signal. Stop any such older daemon manually after verifying its identity.

The formatting step checks added, copied, modified, and renamed Rust files under `bins/` and `crates/`. It compares against the pull request base or previous push tip. When that commit is unavailable, it uses the default branch merge base when applicable, or the empty tree for an independent history. The initial workspace-wide scan with Rust 1.99.1 found formatting drift in 171 files, so the gate applies incrementally. To scan the full workspace locally on Windows, use `scripts/check-workspace-format.ps1` if `cargo fmt --all -- --check` exceeds the native command-line limit.

The workspace compilation and Clippy steps cover default-feature libraries and binaries. Clippy reports warnings and fails on errors. The test steps run selected domain policy and lifecycle, application approval recovery, context retention and channel ingress, and adapter SQLite persistence and scheduler claiming. The workflow contains the commands and exact test target names.

Run these release checks manually on a provisioned host or pilot deployment.

| Gate | Runbook and required evidence |
| --- | --- |
| Docker sandbox | Use the [Linux Docker-live runner](../../scripts/run-v0.20.0-m2-docker-live.sh) or the [Windows Docker-live runner](../../scripts/run-v0.20.0-m2-docker-live.ps1) with an approved local Docker endpoint, trusted CLI and service root, and an immutable test image identity. Record the runner's scenario results, including containment and cleanup. |
| Linux channel and Team deployment | Follow the [Linux process validation commands](../plans/v0.24.0/evidence/2026-11-22-linux-follow-up.md) and the [Team live verification runbook](../../packaging/team/README.md). Record native shutdown, authenticated ingress and restart behavior, and the results from the configured Team sandbox and real channel pilot. |
| Linux thread stacks | Use the debug and release `v024_stack_launch` and `stack-probe` commands in the [Linux follow-up](../plans/v0.24.0/evidence/2026-11-22-linux-follow-up.md). Record architecture, candidate stack sizes, and launch and shutdown outcomes. |
| Frontier live QA | Follow the [pinned model and runtime setup](../plans/v0.24.0/evidence/m1/14-frontier-live-qa.md), then run the command below. Record the full 24-case matrix and six scored model answers. |

For Frontier QA, serve the pinned `Qwen3-4B-Instruct-2507-Q4_K_M.gguf` at a loopback OpenAI-compatible endpoint with 32,768 context tokens. Verify the model revision and SHA-256 from the evidence record. Set `ZEN_V024_QA_BASE_URL` to the endpoint including `/v1`, `ZEN_V024_QA_MODEL` to the configured alias, `ZEN_V024_QA_BINDING` to the runtime-binding JSON path, and `ZEN_V024_QA_OUTPUT` to a fresh artifact directory. Leave `ZEN_V024_QA_CASES` unset for the full matrix.

```sh
cargo test --locked -j1 -p zen-agent-service --test v024_frontier_live_qa \
  v024_t12_real_model_pressure_semantic_restart_matrix \
  -- --ignored --exact --nocapture --test-threads=1
```

Record the candidate commit, host and toolchain, command, exit code, and evidence location for each manual run. Report unavailable prerequisites, skipped tests, and zero-test runs as blocked or unverified. The workflow status covers the automated checks above. Release readiness requires the corresponding field evidence.

The Rust CI job also uses the compiler's dependency files to verify that the Docker build context contains every repository file read by the production workspace targets. A scratch-stage Docker build exercises the real ignore rules without pulling base images or rebuilding Rust. The [Service image workflow](../../.github/workflows/service-image.yml) runs only on version tags. It builds the locked Release runtime image, starts it with an isolated temporary profile, and checks graceful shutdown. Its result gates the Service image.
