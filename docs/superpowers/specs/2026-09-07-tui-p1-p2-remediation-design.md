# TUI P1/P2 Remediation Design

**Date:** 2026-09-07

**Status:** Approved for implementation planning

## 1. Objective

Close the reviewed P1 and P2 gaps in the canonical Chat-first TUI while preserving the existing typed-client boundary, service-owned truth, bounded runtime, and deterministic reducer model.

The remediation covers:

1. first-message session creation and explicit `/new`;
2. bounded watch recovery and manual `/reconnect`;
3. sequence-safe conversation projection reconciliation;
4. live session-title refresh with strict stale-result rejection;
5. selection-following list viewports;
6. cursor-following composer horizontal viewport;
7. constant-query session-list event projection;
8. focused module extraction required by the changed behavior.

This work does not redesign the visual theme, add session title persistence, replace gRPC, or rewrite the entire TUI application core.

## 2. Architectural Direction

Use incremental, test-driven boundary repair. Each behavior is delivered as an independently testable change. New lifecycle and viewport logic belongs in focused modules rather than extending the existing large reducer and executor without limit.

The TUI remains a thin projection and interaction client:

- the service creates sessions and computes session-list titles;
- typed actions describe user and service events;
- typed effects perform service interaction;
- reducer-owned state tracks local focus, pending input, recovery posture, and viewports;
- effect identity and scope decide whether asynchronous results may mutate state.

## 3. Session Lifecycle

### 3.1 First-message lazy creation

When the user submits a non-empty composer buffer without a selected session:

1. move the exact buffer and configured skills into `PendingFirstSubmit`;
2. clear the visible composer and issue `CreateSession`;
3. on creation success, select the returned session, advance session generation, and load its initial transcript;
4. start its watch from the loaded sequence;
5. when the watch is ready, submit the retained message through the existing typed submit path.

The user must not press Enter a second time. The executor may retain its existing submit-waits-for-watch-ready contract.

If creation or initial load fails, restore the exact original text and cursor-valid composer state. If pre-submit watch establishment fails, retain the message while the bounded recovery state machine runs; recovery success continues the submit automatically, while reconnect exhaustion restores the exact original text. A created session remains service-owned and may appear in the next list refresh; the client does not attempt destructive rollback.

### 3.2 Explicit new session

Register `/new` as a local TUI action. It creates and selects an empty session using the same lifecycle without a pending message.

If the current session has a pending submit, pending approval, interrupt, or operator mutation, `/new` must use the existing abandon-confirmation lifecycle. Repeated activation while creation is pending is a no-op with a typed invalid-action notice.

## 4. Watch Recovery

Watch establishment failure and failure while reading the next batch use the same recovery state machine:

1. mark the connection `Degraded`;
2. retire the failed watch identity;
3. issue reconnect attempt 1 using the existing deterministic exponential backoff;
4. on failure, issue the next attempt through attempt 5;
5. after attempt 5 fails, stop automatic effects, preserve the current safe projection, and emit one `ReconnectExhausted` notice.

On reconnect success, do not immediately restart watch. First issue an authoritative session resync. After the resync is applied, restart watch from the applied sequence.

Register `/reconnect` as a local action. It is valid only with a selected session. It resets the attempt counter and begins attempt 1. Repeated invocation while reconnect or resync is active is an exact no-op.

## 5. Conversation Projection

Remove message-count-based richness comparison.

`SessionResynced` is authoritative service truth. It replaces the service projection in full while preserving only a still-unconfirmed local pending-user block. The pending block is removed when the authoritative snapshot contains its confirmed user block or when its submit completes with a terminal failure.

`SubmitReconciled` merges by stable `BlockId`:

- a missing ID is appended in service order;
- the same ID with a newer revision replaces the older block;
- the same ID and revision is idempotent;
- an older revision cannot overwrite a newer live projection;
- Tool, Approval, Error, Reasoning, User, and Assistant blocks follow the same identity rule.

The applied sequence advances only in the same reducer transition that successfully applies the corresponding projection. A watch is never restarted from a sequence whose snapshot was rejected or only partially represented.

## 6. Session List Refresh and Effect Isolation

Track whether the selected transcript contained a confirmed User block before the current submit. When a submit changes that condition from false to true, issue `RefreshSessions` exactly once for that session during the current TUI run. This avoids parsing localized title text and does not require duplicating service title rules. Later prompts do not refresh solely for title purposes.

Connect and session-list effects use a root/global effect scope that is not invalidated by selecting a session. Global list requests have their own monotonically increasing generation or latest-effect identity. A completion may mutate summaries only when it matches the current global request identity. A mismatched scope, retired identity, or superseded list completion is an exact no-op and increments stale accounting.

The TUI must not duplicate title sanitization or truncation rules. It renders the title returned by the service.

A refresh failure leaves the last good list and active chat untouched and emits a typed `ListSessionsFailed` notice.

## 7. List Viewports

Each selectable collection owns a viewport start index separate from its selected index. This applies to Sessions, Tasks, Skills, MCP, Channels, and Diagnostics where selection is supported.

A shared pure helper computes a saturated viewport from:

- item count;
- selected index;
- current viewport start;
- visible row capacity.

After selection movement, data refresh, filtering, route activation, or terminal resize, the selected row must be visible whenever the collection and viewport are non-empty. Empty collections reset selection and viewport to `None`/zero. Renderers materialize only the visible slice and preserve any fixed heading or detail rows outside the slice.

## 8. Composer Horizontal Viewport

Composer rendering uses terminal display columns, not bytes or Unicode scalar counts.

For the logical line containing the cursor, compute a horizontal display-column offset that keeps the cursor visible with a small context margin when width permits. Rendering slices the sanitized logical line at display-column boundaries. Cursor placement is computed from the same slice, so the displayed glyphs and terminal cursor cannot disagree.

The offset saturates safely for an empty buffer, zero-sized terminal, narrow widths, combining characters, CJK text, and emoji. Vertical multiline behavior remains unchanged.

## 9. Constant-query Session List Projection

Extend the runtime event store port with batch operations for:

1. summaries for a set of session IDs;
2. the first event of one requested kind for each session ID.

The SQLite adapter implements both operations with set-based queries. The first-event query uses a grouped minimum sequence or window function and materializes only one matching event per session.

For a non-empty session list, service execution performs exactly:

1. one session-store list query;
2. one runtime-summary batch query;
3. one first-user-prompt batch query.

The number of database queries is constant with respect to the number of returned sessions. Empty input issues no runtime-event batch query. Existing behavior for corrupt payloads, blank prompts, sanitization, 40-character truncation, and session-ID suffixes remains unchanged.

## 10. Error and Notice Semantics

- `CreateSessionFailed`: restore the retained first message and leave selection unchanged.
- `LoadSessionFailed` during lazy creation: restore the retained message; retain the created service session.
- pre-submit `WatchFailed`: retain the message through attempts 1-5; restore it only on `ReconnectExhausted`.
- `WatchFailed`: enter degraded recovery instead of remaining connected.
- `ReconnectFailed`: schedule the next bounded attempt or emit `ReconnectExhausted` after attempt 5.
- `RefreshSessionsFailed`: retain the last good list and active conversation.
- invalid `/new` and `/reconnect` transitions: typed invalid-action notice, no partial mutation.

Notices contain safe typed codes only. Repeated failures must not create unbounded duplicate notifications.

## 11. Test Strategy and Acceptance Criteria

Every behavior change follows RED, GREEN, and focused regression before the next change.

### 11.1 Session lifecycle

- submitting without a session issues `CreateSession` rather than `InvalidAction`;
- creation success selects the new session and ultimately submits the original message;
- creation and load failure restore the original message;
- pre-submit watch failure retains the message through recovery and restores it only after attempt 5 fails;
- `/new` creates an empty selected session;
- unsafe abandonment requires confirmation.

### 11.2 Recovery

- establishment and mid-stream watch failures enter degraded recovery;
- reconnect attempts are exactly 1 through 5;
- attempt 5 failure emits no further automatic effect;
- `/reconnect` restarts at attempt 1;
- successful reconnect resyncs before restarting watch.

### 11.3 Projection

- equal User/Assistant counts cannot cause Tool, Approval, Error, or Reasoning loss;
- newer revisions replace older revisions for the same block ID;
- older revisions are ignored;
- unapplied snapshots cannot advance sequence;
- authoritative resync preserves only valid unconfirmed local input.

### 11.4 Titles and stale isolation

- the first confirmed User block transition triggers one list refresh;
- later prompts do not trigger title-only refreshes;
- superseded completions cannot overwrite a newer list;
- the visible title updates without restarting the TUI.

### 11.5 Viewports

- a selected row stays visible with 50 items in a short viewport;
- refresh, filtering, and resize clamp selection and viewport;
- long ASCII, CJK, and emoji composer input renders the cursor neighborhood;
- cursor movement, deletion, and resize remain panic-free.

### 11.6 Query behavior

- fake ports observe one batch-summary and one batch-first-event call for multiple sessions;
- SQLite integration tests return the correct first prompt for multiple sessions;
- dense prompt history materializes only the first matching event per session;
- existing title formatting tests remain green.

## 12. Delivery Order

Implementation proceeds in this dependency order:

1. strict global effect identity and session-list refresh;
2. session creation and first-message continuation;
3. bounded watch recovery;
4. projection reconciliation;
5. selectable-list viewports;
6. composer horizontal viewport;
7. batch session-list event projection;
8. full focused and workspace regression verification.

Each step must leave the relevant crate tests passing and should be committed independently.
