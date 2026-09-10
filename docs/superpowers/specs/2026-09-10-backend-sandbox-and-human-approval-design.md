# Zen Agent Backend Sandbox and Human Approval Design

> Date: 2026-09-10  
> Status: Approved; amended after written-spec review
> Scope: backend sandbox execution, sandbox configuration, human approval policy, migration, and verification  
> Reference implementations inspected: `D:\hermes-agent`, `D:\openhuman`

## 1. Objective

Replace Zen Agent's capability-label sandbox with an enforceable, fail-closed execution boundary and make human approval policy explicit, configurable, and time-bounded. Each invocation is cryptographically bound to its exact execution plan, while reusable approvals are separately bound to a constrained capability envelope.

The target posture is:

- local interactive and ACP execution prefer a verified native Windows or Linux sandbox;
- channel, scheduler, untrusted skill/plugin, and MCP stdio execution require Docker;
- a missing or weaker-than-requested backend never silently falls back to host execution;
- host execution is a separate, interactive-only elevation path with one-shot approval;
- one-shot approvals authorize an immutable execution plan, not a tool name or a descriptive prompt;
- reusable approvals authorize only a separately hashed, policy-derived grant scope whose risk ceiling cannot expand;
- remembered permission is limited to once, session, or exact-rule-with-TTL scopes;
- install, destructive, credential, network-expansion, and host-elevation actions are never persistently remembered.

Docker, Windows, and Linux are the priority platforms. macOS is outside the first implementation scope but must remain representable by the backend interface.

## 2. Current-State Audit

### 2.1 What exists

Zen Agent already has useful policy and approval plumbing:

- `zen-agent-domain/src/sandbox.rs` defines named profiles and coarse capabilities.
- `SandboxProfileCatalogPort` separates profile lookup from application orchestration.
- `StaticPersonalPolicyEvaluator` maps registered tools to allow, approval, or deny outcomes.
- tool execution records policy and selected-profile events before invoking an executor.
- workspace file tools resolve paths against canonical authorization and working roots and reject common sensitive paths.
- approval records carry task/session/tool correlation, a safety context, optional expiry, and an approval pattern.
- approval resolution is transactional enough to reject conflicting decisions, and MCP mutation approvals have single-use binding digests.
- an approval-expiry supervisor reconciles expired pending requests and fails them closed.
- output size, execution timeout, secret-like environment filtering, and tool budgets already exist in several executors.

These are valuable foundations. The redesign retains their service-owned truth, typed ports, event journal, and thin-client surfaces.

### 2.2 Critical gaps

The current sandbox is a policy vocabulary, not an isolation boundary:

- `SandboxProfile` contains only a name and a list of capabilities. It has no backend, filesystem rules, network rules, resource limits, environment policy, lifecycle, or attestation.
- `native.shell.run` checks for the `Shell` capability and then starts `pwsh` or `/bin/sh` directly on the service host.
- local skill and plugin executors check `LocalProcess` and then start the declared executable directly on the host.
- the shell's working directory is constrained, but the child can still read or mutate other host paths, access the network, spawn descendants, and consume host resources.
- environment protection is denylist-based. Unknown credential variable names can pass through.
- a timeout kills the owned child, but the design does not establish a cross-platform process-tree containment guarantee.
- the selected profile is reported as “sandbox” evidence even when no OS or container enforcement occurred.

The approval system also has structural weaknesses:

- policy is hard-coded in `StaticPersonalPolicyEvaluator`; `.zen-agent/service.json` cannot select a preset, tune TTLs, route origins, or express risk rules.
- ordinary policy approvals have no expiry; only the ACP fail-closed source currently receives a 60-second expiry.
- `remember_for_profile` is a boolean and stored decisions have no expiry.
- approval pattern keys embed ad hoc command/path strings rather than binding a canonical execution plan and policy revision.
- the local approval profile id is the constant `local`, so persisted grants are not naturally scoped to a workspace/config identity.
- risk classification is partly presentation-oriented (`classify_shell_command`) and is not the authoritative policy input.
- approval authorizes execution but does not prove that the eventual backend, mounts, image, network access, and resource limits match what the operator reviewed.

### 2.3 Consequence

Today, an approval can control *whether* a host process starts, but `WORKSPACE_SHELL` does not ensure the process is restricted to the workspace. This is the main architectural defect: authorization and enforcement are conflated in naming while remaining disconnected in implementation.

## 3. Reference Comparison

### 3.1 Hermes Agent

Useful patterns:

- a common environment abstraction supports local, Docker, SSH, Singularity, Modal, and Daytona backends;
- Docker drops capabilities, sets `no-new-privileges`, limits PIDs, configures CPU/memory/disk, supports disabled networking, and bounds scratch mounts;
- mounting the launch directory into `/workspace` is explicit rather than automatic;
- forwarded environment variables use an allowlist;
- process lifecycle, timeout, interrupt, and persistent/ephemeral workspaces are first-class backend concerns;
- approval offers once, session, and persistent scopes and has channel-native interaction surfaces.

Patterns not to copy:

- local execution remains the default and is not a security boundary;
- container backends skip dangerous-command approval entirely;
- approval modes can be disabled or bypassed with YOLO-style switches;
- command safety is largely pattern detection over shell text;
- configurable arbitrary volume mounts and plaintext sudo credentials create a much broader threat surface than Zen Agent needs.

### 3.2 OpenHuman

Useful patterns:

- sandbox policy is distinct from backend execution and carries backend, workspace root, read-only mounts, network, environment, and Docker overrides;
- Docker execution uses argument-safe process construction, drops capabilities, sets `no-new-privileges`, supports read-only rootfs and resource limits, and validates dangerous mounts/network modes;
- the native jail facade has Linux Landlock, macOS Seatbelt, and Windows AppContainer implementations behind one interface;
- approval requests are persisted with TTL, redacted arguments, source context, asynchronous parking, cancellation cleanup, and terminal execution audit;
- approval choices distinguish once, tool-wide, and flow-scoped trust;
- channel/entrypoint permission levels limit which tools are model-visible.

Patterns not to copy:

- local sandbox detection can fall back to a `NoopBackend` while still reporting readiness;
- Windows AppContainer currently reports unavailable because its process handle cannot be bridged to a waitable child; the fallback then executes without OS isolation;
- some legacy/empty policy configurations preserve an unrestricted tool surface;
- a blanket `auto_approve_all` setting and tool-wide persistent approval are too broad;
- documentation and current origin-specific background approval behavior have diverged, illustrating why one policy resolver must own the truth.

### 3.3 Adopted synthesis

Zen Agent will adopt Hermes' pluggable execution-environment lifecycle and Docker hardening, plus OpenHuman's policy/backend separation, durable asynchronous approval, source context, redaction, and execution outcome audit. It will retain Zen Agent's stronger service-owned state, MCP binding digests, exact workspace path broker, and fail-closed approval expiry.

Zen Agent will not adopt any Noop fallback, container approval bypass, blanket YOLO/auto-approve switch, unbounded permanent grant, or arbitrary host mount surface.

## 4. Architecture

### 4.1 Separation of concerns

The backend execution path is divided into five units:

1. `ExecutionIntentNormalizer` converts a tool call into canonical paths, command/action identity, requested effects, network destinations, environment references, and execution origin.
2. `RiskClassifier` produces a structured `RiskAssessment` with a risk class and stable reason codes.
3. `SandboxPolicyResolver` combines intent, risk, tool metadata, origin, workspace policy, and service configuration into an immutable `SandboxExecutionPlan`.
4. `ApprovalPolicyEvaluator` decides `ALLOW`, `REQUIRE_APPROVAL`, or `DENY`, and lists the approval scopes legal for that plan.
5. `SandboxRuntimePort` probes, prepares, executes, and terminates a backend lease. It cannot grant approval or weaken the plan.

The application service is the sole orchestrator. Executors may implement tool semantics, but arbitrary-code executors must not create host processes directly.

### 4.2 Execution planes

Brokered in-process operations:

- bounded native filesystem read/list/glob/grep;
- bounded write/edit/patch after policy and approval;
- read-only Git operations implemented without a general user-provided shell command.

These operations continue to use the canonical path broker, symlink-escape checks, sensitive-path policy, byte/count limits, and audit events. Their evidence must say `brokered_in_process`, not imply OS sandboxing.

Sandboxed process operations:

- `native.shell.run`;
- local skill and plugin executables;
- MCP stdio servers and stdio tool execution;
- any future code interpreter, package installer, compiler, or user-provided executable.

Remote operations:

- HTTP/SSE MCP and external service calls are not described as locally sandboxed;
- they use a separate egress authorization plan with exact server identity, destination allowlist, credential references, request/response limits, and mutation approval binding.

### 4.3 Backend selection

`docker` is mandatory for channel, scheduler, untrusted executable, and MCP stdio origins. It is also the safe fallback for `native_preferred` when the native backend cannot fully attest the required policy.

`windows_native` uses a restricted token, a Job Object with process/memory/time limits and kill-on-close semantics, an allowlisted environment, a controlled working directory, and explicit filesystem/network enforcement. A Job Object alone is not considered a filesystem sandbox. Until restricted-token and filesystem/network enforcement are verified together, Windows native reports insufficient capability and routing falls back to Docker.

`linux_native` uses Landlock for filesystem access, a private network namespace when network is denied, `no_new_privs`, process groups, and rlimit/cgroup resource controls. Missing required kernel features make the backend unavailable; execution does not degrade to path checks alone.

`host_elevated` is a separate audited escape hatch, not a fallback backend. It is interactive-only, always one-shot, and limited to explicitly allowlisted operation types. It cannot be reached by channel, scheduler, untrusted skill/plugin, or MCP execution.

### 4.4 Backend interface

The port exposes behavior equivalent to:

```rust
trait SandboxRuntimePort {
    async fn probe(&self, request: SandboxProbeRequest) -> Result<SandboxAttestation>;
    async fn prepare(&self, plan: SandboxExecutionPlan) -> Result<SandboxLease>;
    async fn execute(
        &self,
        lease: &SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<SandboxExecResult>;
    async fn terminate(&self, lease: SandboxLease) -> Result<SandboxTermination>;
}
```

`SandboxAttestation` records the backend kind/version, supported controls, image digest where relevant, and an attestation digest. `prepare` rejects any plan whose required controls are not attested. `SandboxLease` is short-lived, non-serializable as authority, scoped to one execution, and destroyed on every terminal path.

### 4.5 Exact execution identity and reusable grant identity

`SandboxExecutionPlan` includes:

- schema and policy revision;
- workspace and origin identities;
- tool name and descriptor digest;
- backend kind and attestation digest;
- canonical authorization root and working directory;
- read-only/read-write mount rules;
- network mode and destination rules;
- environment variable names and secret references, never secret values;
- CPU, memory, PID, disk/tmpfs, wall-clock, and output limits;
- process creation policy;
- normalized action digest and risk assessment;
- approval requirement and legal approval scopes.

Two independent SHA-256 digests are derived with deterministic canonical serialization and explicit domain-separation prefixes:

- `execution_plan_digest` identifies exactly one invocation. It covers every field above, including normalized arguments or content digest, exact paths, backend attestation, mounts, network policy, environment names, resource limits, action risk, and approval requirement. Any material input or plan change produces a new digest. The service recomputes it after approval and immediately before lease creation; a mismatch makes the request stale.
- `grant_scope_digest` identifies only the reusable capability envelope that policy is willing to remember. It covers schema and policy revision, scope kind, session and workspace identity where applicable, allowed tool or closed server-defined tool-family identity, risk ceiling, backend class, authorization root, mount modes, network ceiling, environment-name ceiling, and resource ceilings. Expiry and revocation state are checked independently so otherwise identical grants remain discoverable. The digest is an index and integrity check; authorization also compares the canonical structured scope fields.

The reusable envelope deliberately excludes variable action data only where the policy permits variation:

- a `workspace_write` session grant may vary target paths and edit content, but every path must still normalize beneath the same workspace root, pass sensitive-path checks, use an allowed brokered filesystem tool, and remain within the original mount and risk envelope;
- a `process_execute` session grant may vary command arguments only inside the same verified sandbox with the same workspace/mount/network/environment ceilings. Every invocation is reclassified. A command classified as network, install, destructive, credential access, or host elevation cannot match this grant;
- an `exact_rule` grant includes the canonical action identity and therefore matches only the same normalized command or operation rule, even though each invocation still receives its own `execution_plan_digest`;
- a `once` decision is bound only to `execution_plan_digest`, is consumed atomically, and never creates reusable authority.

The service, not the client, constructs both canonical forms. A client-supplied digest is never treated as authority.

## 5. Configuration

Add `sandbox` and `approval` to `ServiceProfileConfig`. Both substructures use `#[serde(deny_unknown_fields)]`. Invalid security configuration prevents service startup.

Recommended configuration:

```json
{
  "sandbox": {
    "enabled": true,
    "fallback": "deny",
    "routing": {
      "local_interactive": "native_preferred",
      "acp": "native_preferred",
      "channel": "docker_required",
      "scheduler": "docker_required",
      "local_executable": "docker_required",
      "mcp_stdio": "docker_required"
    },
    "docker": {
      "enabled": true,
      "image": "ghcr.io/taiyi-soft/zen-agent-sandbox@sha256:<release-digest>",
      "workspace_mount": "policy",
      "read_only_rootfs": true,
      "network": "none",
      "memory_mb": 2048,
      "cpu_cores": 2.0,
      "pids_limit": 128,
      "tmpfs_mb": 512,
      "timeout_seconds": 120,
      "max_output_bytes": 65536,
      "cap_drop_all": true,
      "no_new_privileges": true
    },
    "windows_native": {
      "enabled": true,
      "restricted_token": true,
      "job_object": true,
      "kill_process_tree": true,
      "network": "deny",
      "timeout_seconds": 120,
      "max_output_bytes": 65536
    },
    "linux_native": {
      "enabled": true,
      "landlock_required": true,
      "network_namespace": true,
      "resource_limits": true,
      "timeout_seconds": 120,
      "max_output_bytes": 65536
    },
    "host_elevation": {
      "enabled": true,
      "interactive_only": true,
      "approval_scope": "once"
    }
  },
  "approval": {
    "enabled": true,
    "preset": "supervised",
    "request_ttl_seconds": 600,
    "default_decision_on_timeout": "deny",
    "allowed_scopes": ["once", "session", "exact_rule"],
    "session_grant_ttl_seconds": 28800,
    "exact_rule_grant_ttl_seconds": 86400,
    "require_execution_audit": true,
    "background_without_operator": "deny",
    "risk_rules": {
      "read": "allow",
      "workspace_write": "approve",
      "process_execute": "approve",
      "network": "approve_once",
      "install": "approve_once",
      "destructive": "approve_once",
      "credential_access": "deny",
      "host_elevation": "approve_once"
    }
  }
}
```

Binding to both `execution_plan_digest` and `grant_scope_digest` is a non-configurable security invariant, so the configuration exposes no switch that can disable either binding.

The literal `<release-digest>` is documentation notation. Generated runtime configuration must contain a real OCI image digest supplied by release packaging; the configuration validator rejects this placeholder and rejects mutable tags outside an explicitly marked development build.

### 5.1 Configuration semantics

- `native_preferred`: use native only when it attests every required control; otherwise use Docker. If Docker is unavailable, deny.
- `docker_required`: never degrade to native or host execution.
- when more than one routing key matches, the most specific and most restrictive route wins: executable-kind requirements override session-origin preferences, and `docker_required` overrides `native_preferred`.
- `sandbox.enabled=false`: enter `deny_process_execution`; it does not mean unsandboxed execution.
- `approval.enabled=false`: enter `deny_effectful_execution`; it does not auto-approve.
- security options have no environment-variable weakening override. Environment variables may only force Docker, disable network, reduce resource limits, or disable execution.
- Docker workspace mounts are generated from the plan. Arbitrary user-supplied volume strings are not accepted.
- the root filesystem is read-only; writable workspace and bounded tmpfs mounts are explicit.
- network defaults to none. Later destination-scoped egress support must use a proxy or equivalent enforceable broker, not a coarse allow-all switch.
- the child environment starts empty. A fixed safe baseline and explicitly declared variable/secret references are added by the broker.
- release images are pinned by digest and pre-pulled by an operator-managed setup path. Tool execution does not implicitly pull an image.

## 6. Human Approval Design

### 6.1 Risk classes

The authoritative classifier emits one or more stable classes:

- `read`;
- `workspace_write`;
- `process_execute`;
- `network`;
- `install`;
- `destructive`;
- `credential_access`;
- `host_elevation`.

Rules compose toward the most restrictive outcome: `DENY` wins over approval, and `approve_once` wins over a reusable approval scope. Unknown tools, effects, origins, or classification failures are denied.

### 6.2 Approval scopes

- `once`: bound to one `execution_plan_digest` and consumed atomically before execution.
- `session`: bound by `grant_scope_digest` to session, workspace, allowed tool family, risk ceiling, and the permitted plan subset; maximum TTL eight hours.
- `exact_rule`: bound by `grant_scope_digest` to canonical action identity, workspace identity, backend, mounts, network rules, environment names, tool descriptor, and policy revision; maximum TTL 24 hours.

Install, destructive, credential, network-expansion, and host-elevation plans allow only `once`. Credential access is denied by default and needs a separately designed credential broker before it can become approvable.

There is no permanent, tool-wide, profile-wide, or approve-all scope.

### 6.3 Approval envelope

Persist and project:

- request, session, task, turn, and tool-call ids;
- execution origin and operator/routing identity;
- tool name and descriptor digest;
- risk class and reason codes;
- normalized safe action summary and redacted argument shape;
- backend, mounts, network, resources, and environment-name summary;
- `execution_plan_digest`, `grant_scope_digest`, canonical grant-scope fields, and policy revision;
- legal approval scopes and expiry;
- state, decision scope, decision actor, note, and timestamps;
- execution id and final execution outcome.

Raw secret values, raw credentials, bearer-derived ids, and unrestricted command output are never persisted in the approval envelope.

### 6.4 State machine

```text
PENDING
  ├─ approve + valid execution digest/TTL/scope ─> APPROVED ─> CONSUMED ─> EXECUTED
  │                                                    ├─ SUCCEEDED
  │                                                    ├─ FAILED
  │                                                    └─ ABORTED
  ├─ deny ─> DENIED
  ├─ TTL ─> EXPIRED_DENIED
  ├─ changed plan/policy/workspace ─> STALE
  └─ restart without live continuation ─> ORPHANED_DENIED
```

Approval and single-use consumption use compare-and-swap transitions. Only the process holding the live supervised continuation can consume and execute a request. A persisted orphan may be viewed and closed but never used to trigger a side effect after restart.

### 6.5 Compatibility

The existing `remember_for_profile: bool` field remains temporarily accepted:

- `false` maps to `once`;
- `true` requests `exact_rule`, but the server downgrades it to `once` when policy forbids reuse;
- every created reusable grant has a TTL, structured scope, `grant_scope_digest`, and policy binding;
- new protocol surfaces use an explicit `approval_scope` enum;
- clients display the effective scope returned by the service rather than assuming the requested scope was granted.

Existing remembered approvals are migrated to `legacy_inactive` audit entries. They never authorize execution after upgrade.

## 7. End-to-End Flow

1. Resolve the registered tool and immutable descriptor.
2. Normalize input and authorization/working roots.
3. Classify effects and risk.
4. Resolve the sandbox plan from origin and configuration.
5. Probe the chosen backend and attach attested capabilities.
6. Reject capability mismatch or compute `execution_plan_digest` plus the policy-legal candidate `grant_scope_digest` values.
7. Look up an unexpired reusable grant by digest, then compare its canonical structured fields and re-run risk classification; a digest alone never authorizes execution.
8. Persist the policy decision and pre-execution audit record.
9. If no valid grant covers the action, create an approval envelope showing the exact action and each legal scope, then suspend the supervised continuation.
10. Resolve approval through a correlated request carrying the selected scope. A reusable decision creates a server-derived structured grant and `grant_scope_digest`; a one-shot decision records only the exact execution binding.
11. Re-normalize, reclassify, and recompute both digests immediately before execution.
12. Atomically consume the one-shot request or validate the unexpired reusable grant and its risk ceiling.
13. Prepare the sandbox lease and record its opaque execution identity.
14. Execute with bounded input, output, time, memory, CPU, PIDs, disk, mounts, network, and environment.
15. Terminate the lease and process tree on success, error, cancellation, or timeout.
16. Persist terminal execution evidence and resume the task with a bounded, redacted tool outcome.

## 8. Failure and Recovery

- backend unavailable: deny with `sandbox.backend_unavailable`;
- requested control not attested: deny with `sandbox.capability_mismatch`;
- image not present or digest mismatch: deny with `sandbox.image_unavailable` or `sandbox.image_stale`;
- invalid mount or symlink escape: deny with `sandbox.filesystem_escape`;
- requested network outside policy: deny with `sandbox.network_denied`;
- exact execution plan changed after approval: close the request as `STALE` and require a new approval;
- reusable grant scope mismatch: do not auto-authorize; retain the old grant until expiry or revocation and evaluate the new action normally;
- policy, tool descriptor, workspace identity, or backend trust revision changed: invalidate affected reusable grants and require a new approval;
- approval timeout/disconnect/cancellation: deny and tear down waiter, routing, and lease state;
- execution timeout: terminate the complete container/process tree and record `ABORTED`;
- pre-execution audit failure: do not execute;
- terminal-audit failure after a side effect: open a security circuit breaker that blocks new external effects, retry the terminal write, and report degraded readiness;
- service restart: reconcile live backend artifacts by service-owned labels, terminate leftovers, and mark their execution records aborted;
- Docker or native cleanup failure: report degraded readiness and prevent reuse of that backend until reconciliation succeeds.

## 9. Implementation Phases

### P0: Contract, Docker, and configurable approval

- introduce domain types, domain-separated canonical serialization, `execution_plan_digest`, and `grant_scope_digest`;
- extend service profile parsing and validation;
- add `SandboxRuntimePort` and Docker CLI adapter;
- route shell, local skill/plugin, and MCP stdio execution through the port;
- implement Docker preflight, hardened argv, labels, cleanup supervisor, and output bounds;
- add risk rules, approval scopes, TTL grants, CAS consumption, stale/orphan handling, and terminal audit;
- migrate legacy remembered approvals to inactive audit evidence;
- project new fields through proto, client, CLI, TUI, and ACP while retaining boolean compatibility;
- default `native_preferred` to verified Docker fallback until native backends ship.

### P1: Windows and Linux native isolation

- implement Windows restricted token + Job Object + filesystem/network controls;
- implement Linux Landlock + network namespace + `no_new_privs` + resource/process controls;
- add platform capability attestations and CI;
- enable native selection only after the complete capability matrix passes;
- add the one-shot interactive host-elevation path.

### P2: Scoped egress and performance

- introduce destination-scoped network proxying;
- add safe sandbox pooling without sharing authority or stale state between sessions;
- add release-managed image/cache lifecycle and performance telemetry;
- evaluate macOS native support under the same attestation contract.

## 10. Verification

### 10.1 Domain and configuration

- deterministic, domain-separated execution-plan and grant-scope serialization/digest tests;
- risk-composition and unknown-input fail-closed tests;
- approval-scope and TTL boundary tests;
- deny-unknown-field, invalid-range, mutable-image, and weakening-override tests;
- compatibility mapping and legacy-grant inactivation tests.

### 10.2 Backend security

- workspace read/write mount matrix;
- parent traversal, junction, reparse-point, and symlink escape attempts;
- sensitive path and host root exposure checks;
- environment allowlist and unknown-secret-name non-leakage;
- Docker network-none proof and dangerous mount rejection;
- CPU, memory, PID, tmpfs/disk, wall-clock, and output limits;
- child/grandchild cleanup on normal completion, cancellation, and timeout;
- exact image digest and no implicit pull;
- backend-unavailable and incomplete-attestation fail-closed behavior.

### 10.3 Approval and orchestration

- approve/deny/expire/stale/orphan state transitions;
- concurrent decision and single-use consume races;
- session and exact-rule grant expiry and revocation;
- session-grant reuse across ordinary workspace edits and no-network sandboxed build/test commands;
- grant rejection when a varied action crosses its path, tool-family, backend, mount, network, environment, resource, or risk ceiling;
- high-risk once-only enforcement;
- plan mutation between preview and execute;
- restart with pending approval cannot execute an old action;
- audit failure circuit breaker and recovery;
- source routing for CLI, TUI, ACP, channel, and scheduler;
- no approval or autonomy path bypasses sandbox resolution.

### 10.4 Platform qualification

- hermetic Docker integration suite on Windows and Linux;
- Windows native tests on real Windows runners;
- Linux native tests across supported Landlock ABI levels;
- release test proving a host with no Docker and no verified native backend refuses process execution;
- manual security review of defaults, all degradation paths, mounts, networking, secret injection, process-tree cleanup, approval-plan parity, and removal of permanent allow paths.

## 11. Acceptance Criteria

The redesign is complete only when all of the following are true:

1. No arbitrary-code executor directly starts a host process outside `SandboxRuntimePort` or the explicitly named host-elevation adapter.
2. `WORKSPACE_SHELL` and `LOCAL_PROCESS` compatibility names no longer imply enforcement by themselves.
3. Docker-required origins cannot run when Docker is absent or misconfigured.
4. Native backends cannot report ready unless every control required by the plan is active and attested.
5. Approval UI/API shows the same backend, mounts, network, resource, action, and policy identity used at execution.
6. Every reusable grant expires and is scoped to a session or exact rule; high-risk actions remain once-only.
7. Old remembered approvals cannot authorize a post-upgrade action.
8. Cancellation and timeout terminate the full process tree or container.
9. Pre-execution audit failure prevents execution; terminal-audit failure blocks subsequent external effects until repaired.
10. Tests demonstrate fail-closed behavior on Windows, Linux, and Docker paths.
11. With the operator selecting `session`, a representative routine-coding sequence of arbitrary reads, multiple brokered workspace edits, and multiple no-network/non-install/non-destructive sandboxed build or test commands requires at most one workspace-write approval and one process-execute approval for that session; any network, install, destructive, credential, or host-elevation action is excluded from those grants.

## 12. Explicit Non-Goals

- arbitrary user-defined Docker volume mounts;
- blanket host access, YOLO mode, permanent approval, or auto-approve-all;
- credential access without a separate credential broker design;
- treating HTTP/SSE remote calls as locally sandboxed;
- a Docker daemon implementation embedded into Zen Agent in P0;
- macOS native implementation in P0 or P1;
- unrelated refactoring of the existing tool, scheduler, channel, or memory domains.
