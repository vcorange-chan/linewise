"""Offline driver controls only; child Python is an echo fixture, never ASR."""
import copy
import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from windows_shutdown_asr_recovery import (GroupingFixture, RpcClient, close_trigger,
    outcome_exit, prefix_unchanged, prior_actors_exited, verify_resume_generations,
    windows_comparison_path, resolved_owned_path, verify_published_prefix, ROOT)


class ShutdownDriverControls(unittest.TestCase):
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
