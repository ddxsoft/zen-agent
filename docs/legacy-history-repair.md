# Importing local legacy conversation history

Older sessions without recorded ingress authority remain `unclassified`. Missing
historical ingress is not evidence that a conversation is trusted. Normal schema
upgrades do not promote these sessions. A local owner can explicitly import their
own legacy conversations using `scripts/repair-local-history.py` (Python standard
library only).

The import changes eligible sessions to `local_capable`, which enables local
history access and local authority. Confirm ownership only for conversations you
intend to grant this authority.

## Preview

Use the actual profile directory containing `state.sqlite3`, the canonical
workspace directory, and optionally the workspace ID (default `default`):

```powershell
python scripts/repair-local-history.py --profile-dir .zen-agent --workspace-root .
```

Preview opens SQLite read-only and prints eligible session IDs and exclusion
reasons, without creating backups or modifying sessions. Paths must exist;
canonical path comparison resolves links and Windows extended path prefixes.
Different roots, different workspace IDs, and any already classified sessions
remain unchanged.

## Apply while offline

Stop Zen Agent, its service, and any other process using this profile first.
Review the preview, then run:

```powershell
python scripts/repair-local-history.py --profile-dir .zen-agent --workspace-root . --apply --confirm-local-owner
```

`--confirm-local-owner` explicitly attests that the eligible conversations belong
to the local owner and may receive local authority. `--apply` without that flag
fails. The flag alone leaves the command in preview mode.

Before changing any session, the utility creates a uniquely named
`legacy-history-<UTC timestamp>-<unique ID>.sqlite3` backup in the same profile
using SQLite's backup API. The backup contains the complete database, including
conversation contents and any other sensitive profile data, so retain the
profile's access protections. A write reservation keeps evidence stable during
backup and conditional updates. All session updates commit together or roll back
together; rerunning does not reclassify already imported sessions.

The companion immutable JSON audit records session IDs, original restrictions,
counts, workspace scope, and the explicit owner confirmation. It does not copy
conversation text, event bodies, credentials, or error messages. A prepared audit
is written before updates, followed by a separate `.completed.json` or
`.rolled-back.json` record. Existing artifacts are never overwritten. If the
process crashes between commit and the completion audit, inspect current session
restrictions against the prepared manifest before deciding how to recover. A
completed import with a failed completion audit may report an error; the prepared
manifest and backup remain available.

Restart Zen Agent after a successful import and repeat the history search.
Restoring the entire backup is an offline operator action; preserve the current
database and its WAL state first, and do not replace files while the service runs.

## Conservative evidence handling

Only `unclassified` sessions under the selected canonical authorization root and
workspace are eligible. Remote, restricted, channel, gateway, ACP, and scheduled
sessions are excluded using runtime event kinds, structured source/origin/ingress
metadata, and related persisted bindings/work records where present. Unknown
event kinds, malformed event JSON, unsupported source values, and every relevant
populated source/work table without a reviewed session association fail closed.
Empty unsupported association tables do not imply any session evidence.
New source evidence requires a reviewed
utility update; the tool does not search arbitrary conversation text for remote
keywords.

Ordinary memory summary, rescore, archivist, and threshold-check background jobs
do not represent scheduled conversation ingress. Their completion events must
carry a reviewed job type or resolve to the same session's persisted job. Reviewed
skill-source and prompt-guard metadata are distinguished from ingress metadata;
model/context `actual_execution` origin describes execution rather than ingress.

## Verification

```powershell
python -m unittest discover -s scripts/tests -p test_repair_local_history.py
```

Tests use disposable databases and cover read-only preview, explicit ownership,
workspace/root isolation, Windows canonical paths, classified and remote
exclusions, unknown evidence, normal memory jobs, backups and audits,
idempotence, and transaction rollback.
