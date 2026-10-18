"""Offline driver controls only; child Python is an echo fixture, never ASR."""
import copy
from contextlib import closing
import http.client
import json
import os
import sqlite3
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from windows_shutdown_asr_recovery import (GroupingFixture, RpcClient, close_trigger,
    outcome_exit, prefix_unchanged, prior_actors_exited, verify_resume_generations, inspect_db, public_snapshot, encode, decoded_job_failure,
    windows_comparison_path, resolved_owned_path, verify_published_prefix, ROOT)
from windows_shutdown_asr_recovery import resume_original_job
from windows_shutdown_asr_continue import freeze_closed_files, immutable_originals_unchanged, verify_closed_snapshot, ORIGINAL_UUID, PCM_SHA, MODEL_SHA


class ShutdownDriverControls(unittest.TestCase):
    def test_closed_file_copy_preserves_originals_and_only_database_may_later_change(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            original = root / 'original'
            original.mkdir()
            (original / 'state.sqlite').write_bytes(b'controlled main')
            (original / 'state.sqlite-wal').write_bytes(b'controlled nonempty WAL')
            (original / 'state.sqlite-shm').write_bytes(b'transient index')
            (original / 'result.json').write_bytes(b'original failure')
            (original / 'after-close.json').write_bytes(b'')
            (original / 'jobs').mkdir()
            (original / 'jobs/chunk-000000.json').write_bytes(b'original complete raw')
            frozen = root / 'frozen'
            baseline = freeze_closed_files(original, frozen)
            self.assertEqual((frozen / 'state.sqlite-wal').read_bytes(), b'controlled nonempty WAL')
            self.assertFalse((frozen / 'state.sqlite-shm').exists())
            self.assertEqual((frozen / 'jobs/chunk-000000.json').read_bytes(), b'original complete raw')
            (original / 'state.sqlite').write_bytes(b'explicit resumed database')
            immutable_originals_unchanged(original, baseline)
            (original / 'jobs/chunk-000000.json').write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError, 'immutable evidence'):
                immutable_originals_unchanged(original, baseline)
            with self.assertRaises(FileExistsError):
                freeze_closed_files(original, frozen)

    def test_continuation_requires_exact_closed_original_not_cancelled_or_incomplete(self):
        rows = [{'index': i, 'accepted': True, 'raw_hash': str(i), 'receipt_hash': str(i), 'receipt': {}} for i in (0, 1)]
        key = {'controlled': 'same-original-key'}
        snapshot = {'job': {'state': 'needs_manual', 'stage': 'asr', 'generation': 1, 'revision': 3,
                          'cancel_requested': 0, 'failure': {'kind': 'manual', 'code': 'local_processing_requires_review', 'task_id': None}},
                    'plan': {'request_id': ORIGINAL_UUID, 'source_pcm_hash': PCM_SHA, 'model_hash': MODEL_SHA,
                             'total_frames': 1520000, 'chunk_frames': 480000},
                    'cursor': 2, 'next_frame': 960000, 'manifest': None, 'chunks': rows,
                    'stages': [{'state': 'stopped', 'key': key, 'stop': {'key': key}}]}
        before = {'job': {'state': 'active', 'stage': 'asr'}, 'cursor': 2, 'chunks': copy.deepcopy(rows)}
        verify_closed_snapshot(snapshot, before)
        for section, field, changed in [('job', 'state', 'cancelled'), ('job', 'cancel_requested', 1),
                                        ('job', 'generation', 2), ('plan', 'request_id', 'new-uuid')]:
            bad = copy.deepcopy(snapshot)
            bad[section][field] = changed
            with self.assertRaises(ValueError):
                verify_closed_snapshot(bad, before)
        bad = copy.deepcopy(snapshot)
        bad['chunks'][1]['raw_hash'] = 'changed'
        with self.assertRaisesRegex(ValueError, 'prefix differs'):
            verify_closed_snapshot(bad, before)

    def test_resume_transport_uses_original_revision_and_refuses_stale_authority(self):
        original = {'request_id': 'original', 'state': 'needs_manual', 'generation': 1,
                    'revision': 3, 'cancel_requested': False, 'allowed_actions': ['resume']}
        closed = {'job': {'generation': 1, 'revision': 3}, 'chunks': []}
        commands = []
        class Client:
            def rpc(self, command):
                commands.append(command)
                if len(commands) == 1:
                    return dict(original)
                if len(commands) == 2:
                    return {'request_id': 'original', 'generation': 2}
                return {'request_id': 'original', 'state': 'completed', 'failure': None}
        with tempfile.TemporaryDirectory() as directory:
            with patch('windows_shutdown_asr_recovery.inspect_db', return_value={'chunks': [], 'cursor': 4}):
                report = {}
                job = resume_original_job(Client(), closed, Path('unused'), 'original', Path(directory), lambda _: None, report, lambda: None)
            self.assertEqual(commands[1], {'queue_resume': {'request_id': 'original', 'expected_revision': 3}})
            self.assertFalse(any('queue_submit' in command for command in commands))
            self.assertEqual(job['state'], 'completed')
            self.assertTrue(report['same_uuid_resume'])
        for field, changed in [('request_id', 'different'), ('state', 'cancelled'), ('generation', 2),
                               ('revision', 4), ('cancel_requested', True), ('allowed_actions', [])]:
            invalid = dict(original, **{field: changed})
            class Refused:
                def rpc(self, command):
                    self.assertion = command
                    if 'queue_resume' in command:
                        raise AssertionError('Unauthorized model dispatch')
                    return invalid
            with self.assertRaises(ValueError):
                resume_original_job(Refused(), closed, Path('unused'), 'original', Path('unused'), lambda _: None, {}, lambda: None)

    def test_failure_column_roundtrip_active_closed_and_final_snapshots(self):
        failure = {'kind': 'manual', 'code': 'shutdown', 'message': 'Explicit controlled closed failure'}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'state.sqlite'
            with closing(sqlite3.connect(path)) as db:
                db.execute('CREATE TABLE processing_jobs(request_id TEXT PRIMARY KEY,state TEXT,stage TEXT,generation INTEGER,revision INTEGER,cancel_requested INTEGER,failure BLOB)')
                db.execute('CREATE TABLE asr_plans(request_id TEXT PRIMARY KEY)')
                db.execute('INSERT INTO processing_jobs VALUES(?,?,?,?,?,?,?)', ('original', 'active', 'asr', 1, 2, 0, None))
                for state, revision, stored, expected in [
                    ('active', 2, None, None),
                    ('needs_manual', 3, encode(failure), failure),
                    ('completed', 8, None, None),
                ]:
                    db.execute('UPDATE processing_jobs SET state=?,revision=?,failure=?', (state, revision, stored))
                    db.commit()
                    snapshot = inspect_db(path, 'original')
                    self.assertEqual(snapshot['job']['failure'], expected)
                    self.assertEqual(json.loads(encode(public_snapshot(snapshot)))['job']['failure'], expected)
                    self.assertEqual(snapshot['job']['state'], state)
        direct = {'job': {'failure': encode(failure)}, 'chunks': []}
        self.assertEqual(json.loads(encode(public_snapshot(direct)))['job']['failure'], failure)
        self.assertIsInstance(direct['job']['failure'], bytes)  # no mutation of observed evidence

    def test_only_failure_json_is_decoded_and_corrupt_bytes_are_not_swallowed(self):
        for bad in [b'not-json', b'\xff', b'null', b'[]', 42]:
            with self.assertRaises((ValueError, UnicodeError, TypeError)):
                decoded_job_failure(bad)
        with self.assertRaises(TypeError):
            encode(public_snapshot({'job': {'failure': None}, 'chunks': [], 'unrelated_raw': b'preserve-not-generalize'}))

    def test_extended_drive_and_unc_paths_compare_by_components(self):
        for ordinary, extended in [
            (r'C:\owned\jobs\attempt', r'\\?\C:\owned\jobs\attempt'),
            (r'\\server\share\jobs\attempt', r'\\?\UNC\server\share\jobs\attempt'),
        ]:
            self.assertEqual(windows_comparison_path(ordinary), windows_comparison_path(extended))
            self.assertTrue(windows_comparison_path(extended).is_relative_to(windows_comparison_path(ordinary).parent))
        self.assertEqual(windows_comparison_path(r'c:/OWNED/jobs/attempt'), windows_comparison_path(r'\\?\C:\owned\jobs\attempt'))
        for escaped in [r'C:\owned\jobs-other\attempt', r'C:\owned\jobs\..\outside\attempt', r'D:\owned\jobs\attempt']:
            self.assertFalse(windows_comparison_path(escaped).is_relative_to(windows_comparison_path(r'C:\owned\jobs')))
        self.assertFalse(windows_comparison_path(r'\\server\share-other\jobs').is_relative_to(windows_comparison_path(r'\\server\share\jobs')))
        for unsupported in [r'\\?\GLOBALROOT\Device\HarddiskVolume1\jobs', r'\\.\C:\jobs', r'C:jobs', r'jobs\attempt']:
            with self.assertRaises(ValueError):
                windows_comparison_path(unsupported)

    def test_real_final_file_matches_sql_and_rejects_escape_and_similar_prefix(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            jobs, sibling = base / 'jobs', base / 'jobs-other'
            attempt = jobs / 'attempt'
            attempt.mkdir(parents=True)
            sibling.mkdir()
            raw = b'explicit controlled complete original'
            (attempt / 'chunk-000000.json').write_bytes(raw)
            key = {'controlled': 1}
            snap = {'chunks': [{'index': 0, 'raw': raw, 'receipt': {'execution': key}}],
                    'stages': [{'key': key, 'output_path': str(attempt / 'response.json')}]}
            verify_published_prefix(snap, jobs)
            if os.name == 'nt':
                snap['stages'][0]['output_path'] = '\\\\?\\' + str(attempt / 'response.json')
                verify_published_prefix(snap, jobs)
            snap['stages'][0]['output_path'] = str(sibling / 'response.json')
            with self.assertRaisesRegex(ValueError, 'outside'):
                verify_published_prefix(snap, jobs)
            with self.assertRaisesRegex(ValueError, 'outside'):
                resolved_owned_path(jobs / '..' / 'jobs-other', jobs)
            snap['stages'][0]['output_path'] = str(attempt / 'response.json')
            snap['chunks'][0]['raw'] = b'not the published original'
            with self.assertRaisesRegex(ValueError, 'differs'):
                verify_published_prefix(snap, jobs)

    @unittest.skipUnless(os.name == 'nt', 'Actual Windows directory junction')
    def test_real_junction_escape_is_rejected_after_resolution(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            jobs, outside = base / 'jobs', base / 'outside'
            jobs.mkdir()
            outside.mkdir()
            link = jobs / 'junction'
            created = subprocess.run(['cmd', '/c', 'mklink', '/J', str(link), str(outside)],
                                     capture_output=True, check=False)
            self.assertEqual(created.returncode, 0, created.stderr)
            with self.assertRaisesRegex(ValueError, 'outside'):
                resolved_owned_path(link, jobs)

    def test_saved_raw_accept_gap_keeps_old_generation_and_is_not_new_inference(self):
        def row(index, accepted, generation):
            return {'index': index, 'accepted': accepted, 'raw': b'raw' + bytes([index]),
                    'receipt_bytes': b'old' + bytes([index]), 'raw_hash': 'hash', 'receipt_hash': 'hash',
                    'receipt': {'execution': {'generation': generation}}}
        closed = {'job': {'generation': 1}, 'chunks': [row(0, True, 1), row(1, True, 1), row(2, False, 1)]}
        after = copy.deepcopy(closed)
        after['chunks'][2]['accepted'] = True
        self.assertEqual(verify_resume_generations(closed, after), set())
        after['chunks'].append(row(3, True, 2))
        self.assertEqual(verify_resume_generations(closed, after), {3})
        after['chunks'][3]['receipt']['execution']['generation'] = 1
        with self.assertRaises(ValueError):
            verify_resume_generations(closed, after)

    def test_old_completed_or_cancelled_run_cannot_release_current_model_resource_gate(self):
        with self.assertRaises(ValueError):
            prior_actors_exited(ROOT / 'target/windows-4h-asr-20261018/20261017T180722Z')

    def test_trigger_requires_two_accepted_finals_and_unfinished_active_asr(self):
        value = {'plan': {'total_frames': 1520000, 'chunk_frames': 480000},
                 'job': {'state': 'active', 'stage': 'asr'}, 'manifest': None,
                 'cursor': 2, 'chunks': [{'index': 1, 'accepted': True}]}
        self.assertTrue(close_trigger(value))
        for key, changed in [('cursor', 1), ('cursor', 4), ('manifest', {}), ('chunks', [])]:
            bad = copy.deepcopy(value)
            bad[key] = changed
            self.assertFalse(close_trigger(bad))
        bad = copy.deepcopy(value)
        bad['job']['state'] = 'completed'
        self.assertFalse(close_trigger(bad))

    def test_prefix_compares_exact_raw_and_receipt_bytes_not_just_hashes(self):
        before = {'chunks': [{'index': 0, 'raw': b'original', 'receipt_bytes': b'old-key',
                             'raw_hash': 'claimed', 'receipt_hash': 'same'}]}
        after = copy.deepcopy(before)
        prefix_unchanged(before, after)
        after['chunks'][0]['raw'] = b'replaced-even-if-hash-field-not-changed'
        with self.assertRaises(ValueError):
            prefix_unchanged(before, after)
        after = copy.deepcopy(before)
        after['chunks'][0]['receipt_bytes'] = b'new-key'
        with self.assertRaises(ValueError):
            prefix_unchanged(before, after)

    def test_final_exit_classifier_cannot_hide_cleanup_failure_or_unknown_exit(self):
        self.assertEqual(outcome_exit({'status': 'passed', 'resources_settled': True, 'errors': []}), 0)
        self.assertEqual(outcome_exit({'status': 'passed', 'resources_settled': True, 'errors': ['cleanup']}), 1)
        self.assertEqual(outcome_exit({'status': 'passed', 'resources_settled': False, 'errors': []}), 1)
        self.assertEqual(outcome_exit({'status': 'not_covered', 'resources_settled': True, 'errors': []}), 2)

    def test_fixed_fixture_endpoint_is_reused_and_busy_port_is_not_replaced(self):
        first = GroupingFixture()
        config = first.config()
        port = first.server.server_port
        first.close()
        second = GroupingFixture(port=port)
        try:
            self.assertEqual(second.config(), config)
            with self.assertRaises(OSError):
                GroupingFixture(port=port)
        finally:
            second.close()

    def test_real_localhost_fixture_returns_strict_groups_and_stop_finish(self):
        fixture = GroupingFixture()
        try:
            for operation, expected in [({'operation': 'group_fragments', 'cues': [{'text': 'unit input'}]}, {'groups': [[0]]}),
                                        ({'operation': 'group_fragments', 'mode': 'grouping_seam'}, {'decision': 'keep'})]:
                connection = http.client.HTTPConnection('127.0.0.1', fixture.server.server_port, timeout=2)
                payload = json.dumps({'messages': [{}, {'content': json.dumps(operation)}]})
                connection.request('POST', '/v1/chat/completions', payload, {'Content-Type': 'application/json'})
                response = connection.getresponse()
                self.assertEqual(response.status, 200)
                result = json.loads(response.read())['choices'][0]
                self.assertEqual(result['finish_reason'], 'stop')
                self.assertEqual(json.loads(result['message']['content']), expected)
                connection.close()
            self.assertEqual(len(fixture.calls), 2)
            self.assertFalse(fixture.errors)
        finally:
            fixture.close()

    @unittest.skipUnless(os.name == 'nt', 'Actual Windows process HANDLE')
    def test_real_child_stdin_eof_waits_for_same_handle_and_reader_join(self):
        source = 'import sys,json\nfor line in sys.stdin:\n v=json.loads(line); print(json.dumps({"jsonrpc":"2.0","id":v["id"],"result":{"fixture":True}}),flush=True)\n'
        with tempfile.TemporaryDirectory() as directory:
            client = RpcClient([sys.executable, '-u', '-c', source], Path(directory))
            try:
                self.assertEqual(client.rpc({'not_a_business_call': True}), {'fixture': True})
                result = client.close_and_wait()
                self.assertEqual(result['exit_code'], 0)
                self.assertTrue(result['same_handle_signalled'])
                self.assertTrue(result['reader_joined'])
            finally:
                if client.child.poll() is None:
                    client.close_and_wait()
                client.handle.close()

    @unittest.skipUnless(os.name == 'nt', 'Actual Windows process HANDLE')
    def test_real_child_wrong_response_id_is_not_accepted_as_business_ack(self):
        source = 'import sys,json\nfor line in sys.stdin:\n v=json.loads(line); print(json.dumps({"jsonrpc":"2.0","id":v["id"]+1,"result":{}}),flush=True)\n'
        with tempfile.TemporaryDirectory() as directory:
            client = RpcClient([sys.executable, '-u', '-c', source], Path(directory))
            try:
                with self.assertRaises(RuntimeError):
                    client.rpc({'fixture_only': True})
            finally:
                result = client.close_and_wait()
                self.assertTrue(result['same_handle_signalled'])
                client.handle.close()


if __name__ == '__main__':
    unittest.main()
