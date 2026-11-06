#!/usr/bin/env python3
"""Offline, owner-confirmed legacy history import. Preview is the default."""
import argparse
from contextlib import closing
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import sqlite3
import uuid


# Explicit reviewed runtime event vocabulary. New event kinds require review;
# unknown ingress evidence must never silently become local authority.
KNOWN_EVENTS = set('''SessionStarted UserPromptSubmitted
DraftFollowUpResumeCreated DraftFollowUpResumeBlocked
DraftFollowUpResumeApprovalEscalated PromptGuardVerdictRecorded
ModelRetryScheduled ProviderClientRebuilt ModelFallbackSelected
AssistantTurnInterrupted AssistantTurnFailed ModelCallStarted ModelCallCompleted
AssistantDelta AssistantThinkingDelta ProviderUsageRecorded
CalibrationObservationDegraded ProviderCostEstimated TaskStateChanged
ContextSignalEmitted MemoryRecallShadowCompared ContextFinalGuardEvaluated
KnowledgeRetrievalCompleted AssistantTurnCompleted TurnCancelled SessionInterrupted
SessionResumed SkillContextAttached SkillContextSkipped SkillRecommendationViewed
SkillPreviewed SkillAttachmentProposed SkillAttachmentConfirmed
SkillAttachmentRejected SkillAttachmentProposalExpired SkillAttachmentProposalStale
SessionSkillAttached SessionSkillDetached SkillPromptIndexMeasured
SessionSkillStateRestored PolicyDecisionRecorded SandboxProfileSelected
ToolCallRequested ToolCallStarted ToolCallFailed ToolCallCompleted BudgetCharged
ApprovalRequired ApprovalResolved ApprovalRememberedDecisionApplied
ApprovalRememberedDecisionRejected ProviderErrorClassified
ReactiveRetryAttemptRecorded BackgroundJobScheduled BackgroundJobStarted
BackgroundJobCompleted'''.split())
SOURCE_KEYS = {'source', 'origin', 'ingress', 'ingress_origin', 'ingress_source',
               'source_origin', 'source_kind', 'ingress_kind', 'transport',
               'ingress_context', 'ingress_metadata', 'origin_context'}
LOCAL_VALUES = {'local', 'cli', 'tui', 'local_interactive', 'local_control_plane',
                'local_capable'}
REMOTE_KEYS = {'channel', 'channel_id', 'channel_kind', 'channel_adapter_id',
               'external_thread_id', 'gateway', 'gateway_name', 'acp',
               'acp_session_id', 'scheduler', 'schedule_id', 'remote',
               'remote_peer', 'remote_address'}
NON_INGRESS_SOURCE_VALUES = {'USER_PROMPT', 'TOOL_OUTPUT', 'ASSISTANT_OUTPUT',
                             'static_builtin', 'runtime'}
LOCAL_BACKGROUND_JOBS = {'memory_evidence.summary', 'memory_evidence.rescore',
                         'memory_deposition.archivist', 'memory_deposition.threshold_check'}
SKILL_SOURCE_EVENTS = {'SkillContextAttached', 'SkillContextSkipped',
                       'SessionSkillAttached', 'SessionSkillDetached'}
SKILL_SOURCES = {'legacy_explicit', 'filesystem', 'session_confirmed', 'operator_cli'}
EXECUTION_ORIGIN_EVENTS = {'ModelCallStarted', 'ContextSignalEmitted',
                           'ContextFinalGuardEvaluated'}


def canonical(path):
    resolved = str(Path(path).resolve(strict=True))
    if os.name == 'nt':
        if resolved.startswith('\\\\?\\UNC\\'):
            resolved = '\\\\' + resolved[8:]
        elif resolved.startswith('\\\\?\\'):
            resolved = resolved[4:]
    return os.path.normcase(resolved)


def quote(name):
    return '"' + name.replace('"', '""') + '"'


def columns(db, table):
    return {row[1] for row in db.execute('PRAGMA table_info(' + quote(table) + ')')}


def safe_payload(value, event_kind=None):
    if isinstance(value, dict):
        for key, child in value.items():
            normalized = key.lower().replace('-', '_')
            if normalized in REMOTE_KEYS and child not in (None, '', False):
                return False
            if normalized in SOURCE_KEYS and child not in (None, ''):
                if (normalized == 'origin' and event_kind in EXECUTION_ORIGIN_EVENTS
                        and child == 'actual_execution'):
                    pass
                elif (normalized == 'source' and event_kind in SKILL_SOURCE_EVENTS
                        and isinstance(child, str) and child in SKILL_SOURCES):
                    pass
                elif isinstance(child, dict):
                    # Structured ingress metadata must supply reviewed fields.
                    if not child or any(k not in SOURCE_KEYS | {'kind', 'type'} for k in child):
                        return False
                    if any(not isinstance(v, str) or v not in LOCAL_VALUES for v in child.values()):
                        return False
                elif (normalized == 'source_kind' and isinstance(child, str)
                      and child in NON_INGRESS_SOURCE_VALUES):
                    pass
                elif not isinstance(child, str) or child not in LOCAL_VALUES:
                    return False
            if not safe_payload(child, event_kind):
                return False
    elif isinstance(value, list):
        return all(safe_payload(child, event_kind) for child in value)
    return True


def select_candidates(db, root, workspace_id):
    tables = {row[0] for row in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    required = {'session_id', 'workspace_id', 'authorization_root', 'ingress_authority_restriction'}
    if not required <= columns(db, 'sessions'):
        raise ValueError('Unsupported sessions schema; upgrade schema before offline import')
    if 'runtime_events' not in tables or not {'session_id', 'event_kind', 'payload_json'} <= columns(db, 'runtime_events'):
        raise ValueError('Unsupported runtime event evidence schema')
    excluded = set()
    background_jobs = {}
    # Bindings and persisted scheduled work are independent evidence of ingress.
    for table in tables:
        relevant = (table in {'gateway_session_bindings', 'channel_thread_bindings',
                              'background_jobs', 'follow_up_tasks'} or
                    table.startswith(('acp_', 'scheduler_', 'channel_', 'gateway_')))
        if not relevant:
            continue
        fields = columns(db, table)
        if table == 'background_jobs':
            if not {'session_id', 'job_type'} <= fields:
                raise ValueError('Unsupported background job evidence schema')
            for sid, job_type in db.execute('SELECT session_id,job_type FROM background_jobs'):
                if job_type not in LOCAL_BACKGROUND_JOBS:
                    excluded.add(sid)
            if 'background_job_id' in fields:
                background_jobs = {job_id: (sid, job_type) for job_id, sid, job_type in
                                   db.execute('SELECT background_job_id,session_id,job_type FROM background_jobs')}
            continue
        session_fields = fields & {'session_id', 'source_session_id', 'target_session_id', 'bound_session_id'}
        for field in session_fields:
            excluded.update(row[0] for row in db.execute('SELECT ' + quote(field) + ' FROM ' + quote(table)))
        # Every relevant populated source/work table needs a reviewed session
        # association. Table names alone cannot establish harmless metadata.
        if not session_fields:
            if db.execute('SELECT 1 FROM ' + quote(table) + ' LIMIT 1').fetchone():
                raise ValueError('Unsupported source/work association schema: ' + table)
    eligible, skipped = [], []
    for sid, recorded_root, restriction in db.execute(
            'SELECT session_id, authorization_root, ingress_authority_restriction FROM sessions WHERE workspace_id=? ORDER BY session_id', (workspace_id,)):
        reason = None
        if restriction != 'unclassified':
            reason = 'already_classified'
        else:
            try:
                if not recorded_root or canonical(recorded_root) != root:
                    reason = 'different_or_missing_root'
            except (OSError, ValueError):
                reason = 'unresolvable_root'
        if not reason and sid in excluded:
            reason = 'remote_or_scheduled_binding'
        if not reason:
            for kind, payload in db.execute('SELECT event_kind,payload_json FROM runtime_events WHERE session_id=?', (sid,)):
                if kind not in KNOWN_EVENTS:
                    reason = 'remote_or_unsupported_event'
                    break
                try:
                    parsed = json.loads(payload)
                    valid_job = True
                    if kind.startswith('BackgroundJob') and isinstance(parsed, dict):
                        if 'job_type' in parsed:
                            valid_job = parsed['job_type'] in LOCAL_BACKGROUND_JOBS
                        else:
                            binding = background_jobs.get(parsed.get('background_job_id'))
                            valid_job = bool(binding and binding[0] == sid
                                             and binding[1] in LOCAL_BACKGROUND_JOBS)
                    if (not isinstance(parsed, dict) or not safe_payload(parsed, kind)
                            or not valid_job):
                        reason = 'remote_or_unsupported_source'
                        break
                except (TypeError, ValueError):
                    reason = 'invalid_event_evidence'
                    break
        if reason:
            skipped.append({'session_id': sid, 'reason': reason})
        else:
            eligible.append(sid)
    return eligible, skipped


def write_audit(path, value):
    # Exclusive creation: every run owns its own immutable audit artifact.
    with path.open('x', encoding='utf-8') as handle:
        json.dump(value, handle, indent=2)
        handle.write('\n')
        handle.flush()
        os.fsync(handle.fileno())


def repair(profile_dir, workspace_root, workspace_id='default', *, apply=False,
           confirm_local_owner=False):
    if apply and not confirm_local_owner:
        raise ValueError('--apply requires --confirm-local-owner')
    profile = Path(profile_dir).resolve(strict=True)
    root = canonical(workspace_root)
    database = profile / 'state.sqlite3'
    if not database.is_file():
        raise ValueError('Profile state.sqlite3 does not exist')
    uri = database.resolve().as_uri() + ('?mode=rw' if apply else '?mode=ro')
    with closing(sqlite3.connect(uri, uri=True, isolation_level=None)) as db:
        # Application/service must be stopped. The write reservation prevents
        # another SQLite writer changing evidence between review and update.
        db.execute('BEGIN IMMEDIATE' if apply else 'BEGIN')
        try:
            eligible, skipped = select_candidates(db, root, workspace_id)
            result = {'mode': 'apply' if apply else 'preview', 'workspace_root': root,
                      'workspace_id': workspace_id, 'eligible_session_ids': eligible,
                      'eligible_count': len(eligible), 'skipped': skipped, 'updated_count': 0}
            if not apply or not eligible:
                db.rollback()
                return result
            stamp = datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ') + '-' + uuid.uuid4().hex
            backup = profile / ('legacy-history-' + stamp + '.sqlite3')
            audit_path = profile / ('legacy-history-' + stamp + '.json')
            # Backup through a separate read connection: backing up the writer
            # with an active transaction would deadlock. BEGIN IMMEDIATE keeps
            # the committed snapshot stable while the read backup runs.
            with backup.open('xb'):
                pass
            with closing(sqlite3.connect(database.resolve().as_uri() + '?mode=ro', uri=True)) as source:
                with closing(sqlite3.connect(backup)) as destination:
                    source.backup(destination)
            audit = {'operation': 'explicit_local_owner_legacy_import',
                     'workspace_id': workspace_id, 'workspace_root': root,
                     'backup_path': str(backup), 'owner_confirmed': True,
                     'original_sessions': [{'session_id': sid, 'restriction': 'unclassified'} for sid in eligible],
                     'planned_count': len(eligible), 'updated_count': 0, 'status': 'prepared'}
            write_audit(audit_path, audit)
            try:
                for sid in eligible:
                    cursor = db.execute("UPDATE sessions SET ingress_authority_restriction='local_capable' WHERE session_id=? AND workspace_id=? AND ingress_authority_restriction='unclassified'", (sid, workspace_id))
                    if cursor.rowcount != 1:
                        raise RuntimeError('Session changed during import')
                db.commit()
            except BaseException:
                db.rollback()
                write_audit(profile / ('legacy-history-' + stamp + '.rolled-back.json'),
                            {**audit, 'status': 'rolled_back'})
                raise
            # Keep the prepared record, and append a completion record. The
            # immutable prepared audit survives a crash around commit.
            completed = profile / ('legacy-history-' + stamp + '.completed.json')
            write_audit(completed, {**audit, 'status': 'committed', 'updated_count': len(eligible)})
            result.update(updated_count=len(eligible), backup_path=str(backup), audit_path=str(completed))
            return result
        finally:
            if db.in_transaction:
                db.rollback()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--profile-dir', required=True, type=Path)
    parser.add_argument('--workspace-root', required=True, type=Path)
    parser.add_argument('--workspace-id', default='default')
    parser.add_argument('--apply', action='store_true', help='Apply import with the application stopped')
    parser.add_argument('--confirm-local-owner', action='store_true', help='Confirm eligible conversations belong to you and may gain local authority')
    args = parser.parse_args()
    try:
        result = repair(args.profile_dir, args.workspace_root, args.workspace_id,
                        apply=args.apply, confirm_local_owner=args.confirm_local_owner)
    except (ValueError, OSError, sqlite3.Error, RuntimeError) as error:
        parser.exit(1, 'Import failed: ' + str(error) + '\n')
    print(json.dumps(result, indent=2))


if __name__ == '__main__':
    main()
