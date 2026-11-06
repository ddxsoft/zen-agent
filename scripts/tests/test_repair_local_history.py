from contextlib import closing
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / 'repair-local-history.py'


class RepairTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.profile = Path(self.temp.name)
        self.root = self.profile / 'workspace'
        self.root.mkdir()
        self.db = self.profile / 'state.sqlite3'
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.executescript('CREATE TABLE sessions(session_id TEXT PRIMARY KEY, workspace_id TEXT, authorization_root TEXT, ingress_authority_restriction TEXT); CREATE TABLE runtime_events(session_id TEXT, event_kind TEXT, payload_json TEXT);')
        self.add('local')

    def module(self):
        self.assertTrue(SCRIPT.exists(), 'offline repair utility must exist')
        spec = importlib.util.spec_from_file_location('repair', SCRIPT)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return mod

    def add(self, name, restriction='unclassified', root=None, workspace='default'):
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.execute('INSERT INTO sessions VALUES(?,?,?,?)', (name, workspace, str(root or self.root), restriction))

    def run_repair(self, **kwargs):
        return self.module().repair(self.profile, self.root, **kwargs)

    def states(self):
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            return dict(db.execute('SELECT session_id, ingress_authority_restriction FROM sessions'))

    def test_preview_does_not_mutate_or_create_artifacts(self):
        before = self.db.read_bytes()
        result = self.run_repair()
        self.assertEqual(result['eligible_session_ids'], ['local'])
        self.assertEqual(self.db.read_bytes(), before)
        self.assertEqual(list(self.profile.glob('legacy-history-*')), [])

    def test_apply_requires_explicit_owner_confirmation(self):
        with self.assertRaises(ValueError):
            self.run_repair(apply=True)
        self.assertEqual(self.states()['local'], 'unclassified')

    def test_scope_and_restrictions(self):
        self.add('other', root=self.profile)
        self.add('workspace', workspace='elsewhere')
        for state in ['restricted', 'remote_restricted', 'local_capable']:
            self.add(state, state)
        result = self.run_repair(apply=True, confirm_local_owner=True)
        self.assertEqual(result['eligible_session_ids'], ['local'])
        self.assertEqual(self.states()['other'], 'unclassified')
        self.assertEqual(self.states()['restricted'], 'restricted')

    @unittest.skipUnless(os.name == 'nt', 'Windows extended paths')
    def test_extended_windows_root_matches_canonical_root(self):
        self.add('extended', root='\\\\?\\' + str(self.root.resolve()))
        self.assertEqual(self.run_repair()['eligible_session_ids'], ['extended', 'local'])

    def test_remote_and_unsupported_evidence_excluded(self):
        evidence = [('channel', 'ChannelPromptEvidenceRecorded', {}), ('remote', 'UserPromptSubmitted', {'source': 'http'}), ('nested', 'SessionStarted', {'ingress': {'origin': 'acp'}}), ('unknown', 'NewIngressEvent', {}), ('bad', 'SessionStarted', 'bad json')]
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            for name, kind, payload in evidence:
                self.add(name)
                db.execute('INSERT INTO runtime_events VALUES(?,?,?)', (name, kind, payload if isinstance(payload, str) else json.dumps(payload)))
        self.assertEqual(self.run_repair()['eligible_session_ids'], ['local'])

    def test_related_bindings_excluded(self):
        self.add('bound')
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.executescript("CREATE TABLE channel_thread_bindings(session_id TEXT); INSERT INTO channel_thread_bindings VALUES('bound');")
        self.assertEqual(self.run_repair()['eligible_session_ids'], ['local'])

    def test_scheduler_acp_and_gateway_bindings_excluded(self):
        for name in ['scheduled', 'acp', 'gateway']:
            self.add(name)
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.executescript("CREATE TABLE background_jobs(session_id TEXT,job_type TEXT); INSERT INTO background_jobs VALUES('scheduled','scheduler.prompt'); CREATE TABLE acp_bindings(source_session_id TEXT); INSERT INTO acp_bindings VALUES('acp'); CREATE TABLE gateway_session_bindings(session_id TEXT); INSERT INTO gateway_session_bindings VALUES('gateway');")
        self.assertEqual(self.run_repair()['eligible_session_ids'], ['local'])

    def test_ordinary_background_jobs_and_prompt_guard_are_not_ingress(self):
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.executescript("CREATE TABLE background_jobs(session_id TEXT,job_type TEXT); INSERT INTO background_jobs VALUES('local','memory_evidence.summary'); INSERT INTO background_jobs VALUES('local','memory_evidence.rescore');")
            db.execute('INSERT INTO runtime_events VALUES(?,?,?)', ('local', 'PromptGuardVerdictRecorded', json.dumps({'source_kind': 'USER_PROMPT', 'tool_source': 'static_builtin'})))
            db.execute('INSERT INTO runtime_events VALUES(?,?,?)', ('local', 'SkillContextAttached', json.dumps({'source': 'legacy_explicit'})))
            db.execute('INSERT INTO runtime_events VALUES(?,?,?)', ('local', 'BackgroundJobStarted', json.dumps({'job_type': 'memory_evidence.summary'})))
        self.assertEqual(self.run_repair()['eligible_session_ids'], ['local'])

    def test_unsupported_binding_schema_fails_closed(self):
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.executescript("CREATE TABLE acp_bindings(opaque TEXT); INSERT INTO acp_bindings VALUES('unknown');")
        with self.assertRaises(ValueError):
            self.run_repair(apply=True, confirm_local_owner=True)
        self.assertEqual(self.states()['local'], 'unclassified')

    def test_populated_relevant_tables_with_unknown_association_fail_closed(self):
        for table in ['scheduler_tasks', 'follow_up_tasks', 'channel_future_events',
                      'gateway_future_events']:
            with self.subTest(table=table):
                with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
                    db.execute('CREATE TABLE ' + table + '(owner_session_id TEXT)')
                    db.execute('INSERT INTO ' + table + ' VALUES(?)', ('local',))
                try:
                    with self.assertRaises(ValueError):
                        self.run_repair(apply=True, confirm_local_owner=True)
                    self.assertEqual(self.states()['local'], 'unclassified')
                    self.assertEqual(list(self.profile.glob('legacy-history-*')), [])
                finally:
                    with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
                        db.execute('DROP TABLE ' + table)

    def test_structured_and_unknown_source_metadata(self):
        for name in ['local_event', 'unknown_ingress', 'unsupported_source']:
            self.add(name)
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            for sid, data in [('local_event', {'ingress': {'origin': 'local'}}), ('unknown_ingress', {'ingress_context': {'kind': 'future_transport'}}), ('unsupported_source', {'source': {'unexpected': 'local'}})]:
                db.execute('INSERT INTO runtime_events VALUES(?,?,?)', (sid, 'SessionStarted', json.dumps(data)))
        self.assertEqual(self.run_repair()['eligible_session_ids'], ['local', 'local_event'])

    def test_completed_job_resolves_verified_binding_and_execution_origin(self):
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.executescript("CREATE TABLE background_jobs(background_job_id TEXT,session_id TEXT,job_type TEXT); INSERT INTO background_jobs VALUES('j','local','memory_evidence.summary');")
            db.execute('INSERT INTO runtime_events VALUES(?,?,?)', ('local', 'BackgroundJobCompleted', json.dumps({'background_job_id': 'j'})))
            db.execute('INSERT INTO runtime_events VALUES(?,?,?)', ('local', 'ModelCallStarted', json.dumps({'origin': 'actual_execution'})))
        self.assertEqual(self.run_repair()['eligible_session_ids'], ['local'])

    def test_backup_audit_and_idempotence(self):
        result = self.run_repair(apply=True, confirm_local_owner=True)
        self.assertEqual(self.states()['local'], 'local_capable')
        with closing(sqlite3.connect(result['backup_path'])) as db:
            self.assertEqual(db.execute('SELECT ingress_authority_restriction FROM sessions').fetchone()[0], 'unclassified')
        audit = json.loads(Path(result['audit_path']).read_text())
        self.assertEqual(audit['original_sessions'], [{'session_id': 'local', 'restriction': 'unclassified'}])
        self.assertEqual(audit['updated_count'], 1)
        self.assertNotIn('payload', json.dumps(audit))
        self.assertEqual(self.run_repair(apply=True, confirm_local_owner=True)['updated_count'], 0)
        self.assertEqual(len(list(self.profile.glob('legacy-history-*.sqlite3'))), 1)

    def test_transaction_rolls_back_on_failure(self):
        self.add('second')
        with closing(sqlite3.connect(self.db, isolation_level=None)) as db:
            db.executescript("CREATE TRIGGER reject_second BEFORE UPDATE ON sessions WHEN OLD.session_id='second' BEGIN SELECT RAISE(ABORT,'test failure'); END;")
        with self.assertRaises(sqlite3.IntegrityError):
            self.run_repair(apply=True, confirm_local_owner=True)
        self.assertEqual(set(self.states().values()), {'unclassified'})


if __name__ == '__main__':
    unittest.main()
