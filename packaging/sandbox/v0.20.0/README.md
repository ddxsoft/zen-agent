# Zen Agent v0.20.0 Docker sandbox image

This directory freezes the development image contract for the Linux OCI sandbox backend. It is not a publishing workflow and is not release qualification evidence.

## Linux OCI workload-bundle ABI

The final image is `scratch` plus one statically linked `/usr/local/bin/zen-agent-sandbox-init`. It runs as numeric identity `65532:65532`, accepts only `--protocol v1`, and expects an immutable read-only workload bundle at `/.zen-bundle`, an isolated read-only source projection under `/workspace`, a writable bounded `/scratch`, and a writable bounded `/output`. Workloads must be either a statically linked Linux ELF entry or a script whose exact shebang names a statically linked interpreter inside the same approved bundle. The v1 `dependencies` array is reserved and must be empty: dynamic ELF loading is rejected before container creation, so loader or library resolution cannot escape the bundle. Windows-native executables, host interpreters, unsupported architectures, and malformed ELF files are rejected. The image contains no shell, package manager, Docker client/daemon, network client, healthcheck, declared volume, or writable root filesystem content.

The supported development matrix is a local Docker Engine/API admitted by the runtime canary, using Linux containers on either a Windows host or a Linux host. A Windows Docker Desktop Linux VM remains `windows_host` evidence and does not substitute for a Linux host. Network, tmpfs inode enforcement, process containment, memory/no-swap behavior, read-only-layer behavior, output export, and cleanup must pass live canaries for the exact engine/storage-driver pair before readiness.

## Reproducible inputs and promotion boundary

Build only from a clean, exact Git commit using a clean archive/context that contains `Cargo.toml`, `Cargo.lock`, the workspace manifests, and locked Rust sources. The builder base is pinned by digest. The adapter identity manifest contains only the RepoDigest/platform/index/manifest/config fields accepted by its deny-unknown-fields parser. Record the Dockerfile, source-tree, schema, command, and test-input digests separately in build provenance and live evidence so those values cannot silently widen the runtime wire contract.

An operator or trusted build pipeline performs build, pre-pull, naming, signing, scanning, promotion, and identity manifest generation. Runtime code never builds, pulls, logs in, tags, or publishes an image. Runtime accepts only an already-present immutable RepoDigest whose local inspection matches the hash-pinned identity manifest.

The live runners contact no public network. They consume a pre-pulled image, a local endpoint, an absolute verified Docker CLI, a verified service root, and an identity manifest supplied by the operator. Evidence produced here is development-only (`DEV_PASS` or `BLOCKED`) and carries no protected-runner or qualification claim.
