# v0.19.2 M6 Integrated Qualification And Release Closure Design

## Status

- Date: 2026-09-04 (Asia/Shanghai).
- Branch/execution constraint: sequential execution on `master`, without subagents.
- M5 closure commit: `94c562349fd985d5aa32857fc80f2b4ee2ecf298`.
- M5 live-evidence commit: `2a43abf1e7701c0d60bfdfdf02aa0b04f21dbaa2`.
- Entry state: `Implemented / Development-closed`,
  `technical_integrated_qualification=BLOCKED`,
  `serialized_workspace_regression=NOT_RECERTIFIED`, `release_ready=false`.

This design refines, but does not replace:

- `docs/architecture/v0.19/v0.19.2/2026-08-30-zen-agent-v0.19.2-retrieval-calibration-formal-qualification-design.md`;
- `docs/architecture/v0.19/v0.19.2/2026-08-30-zen-agent-v0.19.2-development-milestones.md`;
- the completed M1–M5 implementation evidence under `docs/plans/v0.19.2/`.

## Goal

Finalize the v0.19.2 qualification package, freeze one source candidate, execute
all deferred qualification gates read-only, and produce separate evidence and
release-decision commits whose source-to-evidence-to-decision linkage is
mechanically verifiable.

M6 establishes publication readiness only. It does not create a tag, sign an
artifact, upload a binary, publish a release, or change production data.

## Chosen Approach

Use a strict three-stage chain:

1. qualification package finalization and source-candidate freeze;
2. read-only gate execution followed by an allowlisted evidence commit;
3. an allowlisted release-decision commit bound to the actual evidence SHA.

A single combined commit is rejected because it cannot prove the required
source/evidence separation. A CI-only design is rejected because the repository
does not yet have the M6 controller and schema contracts that CI would consume.

## Global Invariants

- `runtime_events` and durable truth are immutable.
- Recall and calibration release defaults are on.
- Optional semantic fold release default is off.
- The final hard-limit guard is unconditional and cannot be disabled by any
  rollout or kill switch.
- Deterministic frontier/range/checkpoint/CAS authority is unchanged.
- M6 qualification never invokes a Provider unless a later source change makes
  the M5 canary inapplicable and the user gives a new explicit cost authorization.
- Any qualification-input change after candidate freeze invalidates the run and
  requires package re-finalization, a new candidate and a complete rerun.
- A failed or missing gate can never be transformed into `release_ready=true`.

## Stage 1: Qualification Package Finalization

Before candidate freeze, M6 completes and commits:

- production source and migrations;
- workspace/package/binary identity `0.19.2` and the resulting lockfile;
- focused, package, cross-feature, fault, concurrency, restart, migration,
  endurance and rollback test entry points;
- qualification runner, validators, generators and negative gates;
- canonical manifest schemas and qualification reason vocabulary;
- all policy, corpus, fixture, script and test inputs;
- operator guide, rollback boundary and immutable release-document templates;
- tests proving actual runtime defaults.

Historical protocol/schema identifiers that happen to contain `v0.19.0` are not
artifact versions and must not be mechanically renamed. Version changes are
limited to current workspace/package/binary identity surfaces and tests that
assert those surfaces.

The package-finalization commit must have a clean worktree. Source-candidate
freeze is forbidden before this point.

## Stage 2: Candidate Freeze And Read-only Execution

The freeze tool creates a run id and writes raw data only below ignored
`target/v0.19.2-m6/<run-id>/`. The candidate manifest binds:

- `candidate_source_sha` and Git tree id/digest;
- clean-worktree attestation;
- workspace, package and binary identity `0.19.2`;
- Cargo.lock digest;
- scoring, evidence, estimator and semantic-policy revisions;
- actual runtime defaults;
- all corpus, policy, fixture, test, script and template digests;
- target triple, release/debug profile where applicable, Rust/Cargo/OS/CPU
  fingerprint;
- canonical command inventory, gate-schema revision, run id and timestamps;
- the M5 evidence commit and the semantic-runtime-path continuity proof.

All gates execute against that frozen identity. The runner stops scheduling new
gates after an infrastructure-integrity failure but still records every unrun
gate as `NOT_RUN`. It never deletes or overwrites the first observed failure.

### Gate Order

#### G0 — Candidate identity and defaults

Validate clean source, SHA/tree/version/lockfile/input digests and exact runtime
defaults: recall/calibration on, semantic fold off and final guard unconditional.

#### G1 — Focused and cross-feature qualification

Rerun the M1–M5 focused matrix and one no-Provider integration target covering:
recall selection, calibrated estimation, Evidence V2, deterministic or semantic
fallback, frontier/CAS and final guard. Re-certify v0.19.0 final-guard/estimator
and v0.19.1 bounded replay/frontier/CAS behavior. Truth mutation, normalized
context overflow, orphan checkpoint and frontier/range drift counts must be zero.

#### G2 — State and fault qualification

Run property, fault, concurrency, restart, old-DB migration, endurance,
kill-switch, rollback and old-consumer compatibility gates. Every gate records
its first outcome, attempt count and final outcome.

#### G3 — Complete static and package qualification

Run workspace format, all 16 workspace package/binary test suites and strict
workspace Clippy. Any failure requires a source fix before freeze; a failure
observed after freeze blocks that candidate.

#### G4 — Final serialized workspace regression

Run the workspace-wide test suite with one job as the final test gate. It is not
inferred from package or filtered passes. Only its observed exit-zero result can
set `serialized_workspace_regression=PASS`.

#### G5 — Artifact, documentation and policy consistency

Build the approved version-bound artifacts, produce checksums, validate document
links/defaults/claims, verify the M5 evidence continuity proof, and classify the
v0.19.0 owner exception. The exception is `resolved` only if the current M6
candidate independently passes the complete technical and serialized gates.

## Provider Boundary

M6 consumes the sanitized M5 evidence at `2a43abf1...` as a frozen constituent.
It does not automatically repeat the paid DeepSeek canary. The package records
and validates:

- the M5 canary source `7ba6c3d4...` and evidence SHA;
- the exact semantic runtime, policy, runner, validator, fixture and safety-corpus
  paths bound by that evidence;
- a digest/path continuity proof that no semantic runtime or canary qualification
  input changed before the M6 candidate.

If any bound path changed, the M6 candidate is `BLOCKED`; a new paid canary needs
a separate design decision and explicit Provider-cost authorization.

## Evidence Model

Machine-readable gate status is one of `PASS`, `BLOCKED` or `NOT_RUN`.
Each gate result includes:

```text
gate_id
command
started_at
finished_at
exit_code
first_outcome
attempt_count
final_outcome
failure_class
artifact_digest
```

`attempt_count > 1` preserves the first outcome. A later PASS cannot erase a
first failure; release policy must explicitly classify that history. Unknown
fields, duplicate gate ids, missing required gates, noncanonical ordering,
invalid timestamps, unsafe free text or digest mismatches are `BLOCKED`.

All committed JSON uses canonical key order and UTF-8/no-BOM/LF. Committed
evidence contains no credential, environment secret, provider response, prompt,
raw tool payload, database content or arbitrary exception string.

## Commit Protocol

### Source candidate

Contains every qualification input and no generated qualification result. It is
clean before freeze.

### Evidence commit

May add only:

- `manifests/<run-id>/candidate-manifest.v1.json`;
- `manifests/<run-id>/gate-results.v1.json`;
- `manifests/<run-id>/artifact-checksums.v1.txt`;
- the dated M6 qualification evidence document.

It records the source candidate SHA, but not its own SHA.

### Release-decision commit

Reads the actual evidence commit SHA and may add/update only:

- `manifests/<run-id>/evidence-index.v1.json`;
- release validation notes and known-limitations result;
- v0.19.2 development/release closure;
- coverage-matrix and M6-plan completion projections.

The actual decision commit SHA remains an external Git/CI attestation and is not
self-recorded. The validator rejects any production, migration, test, script,
fixture, corpus, policy or immutable-template change in either generated commit.

## Failure Semantics

- Every failed command is retained with its exit code and bounded failure class.
- A retry is never automatic and never overwrites the first result.
- If a retry is explicitly approved, `attempt_count`, first outcome and all
  attempt summaries remain visible; a flaky result is not called stable PASS.
- Infrastructure failure leaves remaining gates `NOT_RUN`.
- Failed artifacts may remain isolated under `target/` as `non-publishable`.
- A BLOCKED closure names the failing gate, exact reproduction command and the
  package-finalization restart point.
- No BLOCKED candidate may be tagged, signed, uploaded or published.

## Deliverables

1. M6 baseline and executable implementation plan.
2. Version `0.19.2` identity and runtime-default tests.
3. No-Provider cross-feature technical qualification target.
4. Qualification manifest contracts, runner, validators, generators and
   negative gates.
5. Operator guide, rollback boundary and immutable decision templates.
6. Frozen candidate manifest and complete raw gate record.
7. Allowlisted evidence commit containing manifests/checksums/evidence.
8. Allowlisted release-decision commit containing index and closures.

## Terminal Decisions

Only a complete passing chain may state:

```text
v0.19.2 = Implemented / Qualification-closed
technical_integrated_qualification = PASS
serialized_workspace_regression = PASS
release_ready = true
```

Otherwise the highest claim is:

```text
v0.19.2 = Implemented / Development-closed
technical_integrated_qualification = BLOCKED
serialized_workspace_regression = BLOCKED or NOT_RECERTIFIED
release_ready = false
```

Even `release_ready=true` is only publication readiness. Publication remains a
separate explicitly authorized operator action.
