# Runtime Event Safe-Line Typed Boundary Design

## Goal

Restore the v0.18.0 presentation dependency boundary while preserving the
shared CLI/TUI safe-line behavior for `AssistantDelta` runtime events.

## Context

`zen-agent-presentation` currently classifies runtime events for shared CLI/TUI
line rendering. A remediation change made that classifier parse
`RuntimeEventSnapshot.payload_json` directly. The presentation boundary test
forbids raw transport payload access in presentation code, so the v0.18.1 E0
gate fails before M1 can start.

## Decision

Raw runtime-event payload parsing remains owned by `zen-agent-client`.
`RuntimeEventSnapshot` will expose a typed AssistantDelta interpretation that
distinguishes:

- a valid delta with a stream identifier and accumulated text;
- malformed JSON;
- a payload missing `delta_text`.

The presentation classifier will consume only this typed result. It will not
name or read `payload_json`, and the existing dependency-boundary assertion
will remain unchanged.

The typed parser defaults a missing `stream_id` to `turn-default`, preserving
the behavior already exercised by CLI/TUI parity tests. It does not expose
arbitrary JSON values or add presentation dependencies to the client crate.

## Components And Data Flow

1. `zen-agent-client` maps the transport reply into `RuntimeEventSnapshot` as
   before and owns parsing of the raw AssistantDelta payload.
2. The snapshot exposes a typed parsing result for AssistantDelta fields.
3. `zen-agent-presentation` maps that result into `ChatEventPayload`.
4. CLI and TUI continue calling the shared presentation classifier and receive
   identical safe-line output.

## Error Handling

- Invalid JSON maps to `ChatEventPayload::Malformed`.
- Missing or non-string `delta_text` maps to
  `ChatEventPayload::MissingField { field: "delta_text" }`.
- Missing or non-string `stream_id` uses `turn-default`.
- Non-AssistantDelta classification behavior is unchanged.

No raw payload content is rendered or copied into presentation warnings.

## Testing

Implementation follows RED-GREEN-REFACTOR:

1. Add client tests for valid, malformed, missing-field, and default-stream
   typed parsing.
2. Run the client test and observe failure because the typed interface is
   absent.
3. Implement the smallest client typed parser.
4. Replace the presentation raw parse with typed-result mapping.
5. Verify client tests, presentation chat projection, CLI/TUI parity, and the
   presentation dependency boundary.
6. Resume the complete v0.18.1 E0.2 gate only after the focused repair tests
   pass.

## Scope Boundaries

- No Diagnostics behavior changes.
- No relaxation of presentation dependency rules.
- No protocol schema change.
- No change to Legacy operator event summaries.
- No v0.18.1 M1 implementation is included in this repair.
