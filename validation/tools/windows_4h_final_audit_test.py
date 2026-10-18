"""Offline controls, including the real terminated424 archive; never live DB."""
import hashlib
import json
from contextlib import closing
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch

import windows_4h_final_audit as auditor

from windows_4h_final_audit import (ROOT, audit_database, encode,
                                  original_response, terminal_evidence, RUN,
                                  validate_domain, compare_startup_domains,
                                  verify_outer_artifact)

ARCHIVE = ROOT / 'target/windows-4h-asr-20261018/20261017T180722Z/observer-publication-failure-01/snapshot.sqlite'
OLD_RUN = ARCHIVE.parent.parent
OLD_UUID = '01a14b0c-091c-7e0c-9f42-3bcc9664f779'


class ExactResponseControls(unittest.TestCase):
    def test_response_sha_uses_original_whitespace_and_number_tokens(self):
        response = b'{ "language" : "en", "x":1e-3, "segments": [] }'
        metadata = {'version': 2, 'plan_id': 'p', 'execution': {}, 'window': {},
                    'complete': True, 'response_sha256': hashlib.sha256(response).hexdigest()}
        raw = encode(metadata)[:-1] + b',"response":' + response + b'}'
        _, found = original_response(raw)
        self.assertEqual(found, response)
        reencoded = encode(json.loads(response))
        self.assertNotEqual(hashlib.sha256(reencoded).hexdigest(), metadata['response_sha256'])
        changed = raw.replace(b'1e-3', b'0.001')
        with self.assertRaisesRegex(ValueError, 'checksum'):
            original_response(changed)

    def test_duplicate_metadata_or_response_keys_fail_closed(self):
        with self.assertRaisesRegex(ValueError, 'Duplicate'):
            original_response(b'{"version":2,"version":2}')
        with self.assertRaisesRegex(ValueError, 'Duplicate'):
            original_response(b'{"response":{"x":1,"x":2}}')

    def test_live_database_name_is_rejected_before_open(self):
        with self.assertRaisesRegex(ValueError, 'Live database'):
            audit_database(RUN / 'state.sqlite', 'irrelevant', RUN)

    def test_terminal_protocol_rejects_false_exit_and_wrong_original_token(self):
        # Synthetic metadata control only; no SQLite, raw or real480 success.
        actors = [{'role': role, 'pid': pid, 'start_token': token, 'cpu_seconds': 1}
                  for role, pid, token in sorted(auditor.ACTORS)]
        opened = [{'kind': 'process_handle_opened', **a} for a in actors]
        tail = [{'kind': 'sample', 'cursor': {'next_index': 480, 'plan_id': auditor.PLAN_ID}, 'memory': actors},
                {'kind': 'headless_graceful_exit', 'pid': 17988, 'exit_code': 0,
                 'reader_joined': True, 'same_handle_exit_confirmed': True},
                {'kind': 'final_bound_runner_exit', 'pid': 15808,
                 'start_token': 'filetime:01dd5e800fa72c08', 'exited': True, 'cpu_seconds': 2},
                {'kind': 'monitor_end', 'status': 'finished'}]
        with tempfile.TemporaryDirectory(prefix='terminal-metadata-control-') as folder:
            root = Path(folder)
            (root / 'status.json').write_text(json.dumps({'request_id': auditor.REQUEST,
                'status': 'finished', 'all_asr_chunks_accepted': True, 'accepted_chunks': 480}))
            def rejects(change, message):
                events = json.loads(json.dumps(opened + tail))
                change(events)
                (root / 'observations.jsonl').write_text(''.join(json.dumps(e) + '\n' for e in events))
                with patch.object(auditor, 'RUN', root):
                    with self.assertRaisesRegex(ValueError, message):
                        terminal_evidence(root)
            rejects(lambda e: e[-3].update(reader_joined=False), 'reader join')
            rejects(lambda e: e[-2].update(exited=False), 'HANDLE exit')
            rejects(lambda e: e[0].update(start_token='reused-pid'), 'identities')
            rejects(lambda e: e[-2].update(cpu_seconds=0), 'CPU')
            rejects(lambda e: e.insert(-1, e.pop(0)), 'Sample actor')
            rejects(lambda e: e.insert(-1, e.pop(2)), 'Final actual monitor sample')
            rejects(lambda e: e.insert(-1, {'kind': 'monitor_end', 'status': 'finished'}), 'finally finished')
            rejects(lambda e: e[2]['cursor'].update(plan_id='wrong-plan'), 'Sample plan')
            # Real producer samples with no plan before admission are legal.
            events = opened + [{'kind': 'sample', 'cursor': None, 'memory': actors[:1]}] + tail
            (root / 'observations.jsonl').write_text(''.join(json.dumps(e) + '\n' for e in events))
            with patch.object(auditor, 'RUN', root):
                self.assertEqual(terminal_evidence(root)['monitor_end']['status'], 'finished')

    def test_outer_artifact_requires_actual_file_sql_bytes_and_parent_bytes(self):
        # Only a small IO fixture; never a fake complete ASR database.
        with tempfile.TemporaryDirectory(prefix='outer-artifact-control-') as folder:
            path = Path(folder).resolve() / 'response.json'
            raw = b'{"format":"linewise-asr-chunks-v1","manifest":{}}'
            path.write_bytes(raw)
            digest = hashlib.sha256(raw).hexdigest()
            record = {'output_path': str(path), 'artifact': {'file': {
                'path': str(path), 'sha256': digest, 'byte_len': len(raw)}}}
            self.assertEqual(verify_outer_artifact(record, raw, digest, raw), raw)
            with self.assertRaisesRegex(ValueError, 'byte identity'):
                verify_outer_artifact(record, raw + b' ', digest)
            with self.assertRaisesRegex(ValueError, 'parent manifest'):
                verify_outer_artifact(record, raw, digest, raw + b' ')
            path.unlink()
            with self.assertRaisesRegex(ValueError, 'missing or changed'):
                verify_outer_artifact(record, raw, digest, raw)


@unittest.skipUnless(ARCHIVE.is_file(), 'Historical terminated424 archive required')
class HistoricalPrefixControls(unittest.TestCase):
    def test_real424_prefix_bytes_chain_original_final_and_stops(self):
        before = hashlib.sha256(ARCHIVE.read_bytes()).hexdigest()
        value = audit_database(ARCHIVE, OLD_UUID, OLD_RUN, complete=False)
        self.assertTrue(value['prefix_verified'])
        self.assertFalse(value['complete480_verified'])
        self.assertEqual(value['accepted'], 424)
        self.assertEqual(value['next_frame'], 203520000)
        self.assertEqual(value['chain_hash'], '4425d96dd5ea885b8e77f722063256b7bbf6980db0a276832164eae7c7673c02')
        self.assertEqual(hashlib.sha256(ARCHIVE.read_bytes()).hexdigest(), before)

    def test_real424_is_not_full480_positive_evidence(self):
        with self.assertRaisesRegex(ValueError, 'Full480'):
            audit_database(ARCHIVE, OLD_UUID, OLD_RUN)

    def alter_copy_and_reject(self, mutation, expected, bind_original_domain=False):
        with tempfile.TemporaryDirectory(prefix='four-hour-audit-control-') as folder:
            copy = Path(folder) / 'snapshot.sqlite'
            with closing(sqlite3.connect(ARCHIVE.as_uri() + '?mode=ro&immutable=1', uri=True)) as source:
                domains = [json.loads(row[0]) for row in source.execute('SELECT binding FROM native_execution_processes')]
                with closing(sqlite3.connect(copy)) as target:
                    source.backup(target)
            with closing(sqlite3.connect(copy)) as target:
                target.execute('PRAGMA journal_mode=DELETE')
                target.execute('DROP TRIGGER asr_chunk_immutable')
                target.execute('DROP TRIGGER native_process_binding_immutable')
                mutation(target)
                target.commit()
            with self.assertRaisesRegex(ValueError, expected):
                audit_database(copy, OLD_UUID, OLD_RUN, complete=False,
                               expected_domains=domains if bind_original_domain else None)

    def test_modified_raw_byte_rejected_on_disposable_copy(self):
        self.alter_copy_and_reject(lambda db: db.execute(
            "UPDATE asr_chunks SET raw=CAST(raw||x'20' AS BLOB) WHERE chunk_index=0"), 'byte hash')

    def test_modified_receipt_chain_with_rehashed_receipt_rejected(self):
        def mutate(db):
            row = db.execute('SELECT receipt FROM asr_chunks WHERE chunk_index=0').fetchone()
            value = json.loads(row[0]); value['chain_hash'] = '0' * 64
            raw = encode(value)
            db.execute('UPDATE asr_chunks SET receipt=?,receipt_hash=? WHERE chunk_index=0',
                       (raw, hashlib.sha256(raw).hexdigest()))
        self.alter_copy_and_reject(mutate, 'Receipt chain')

    def test_forged_complete_manifest_cannot_promote424(self):
        def mutate(db):
            row = db.execute('SELECT plan_id,chain_hash FROM asr_plans').fetchone()
            raw = encode({'version': 1, 'plan_id': row[0], 'chunk_count': 480,
                          'total_frames': 230398396, 'chain_hash': row[1]})
            db.execute('UPDATE asr_plans SET manifest=?,manifest_hash=?',
                       (raw, hashlib.sha256(raw).hexdigest()))
        self.alter_copy_and_reject(mutate, 'Invalid complete manifest')

    def test_rehashed_process_domain_changes_rejected_on_copy(self):
        for variation in ('runner_boot', 'both_boot', 'platform'):
            with self.subTest(variation=variation):
                def mutate(db):
                    row = db.execute('SELECT rowid,binding FROM native_execution_processes LIMIT 1').fetchone()
                    value = json.loads(row[1])
                    if variation == 'platform':
                        value['runner']['platform'] = value['coordinator']['platform'] = 'android'
                    else:
                        value['runner']['boot_identity'] = 'other-boot'
                        if variation == 'both_boot':
                            value['coordinator']['boot_identity'] = 'other-boot'
                            validate_domain(value)  # Valid new domain still cannot replace original.
                    raw = encode(value)
                    db.execute('UPDATE native_execution_processes SET binding=?,binding_hash=? WHERE rowid=?',
                               (raw, hashlib.sha256(raw).hexdigest(), row[0]))
                self.alter_copy_and_reject(mutate, 'domain', bind_original_domain=True)

    def test_rehashed_native_request_or_revision_changes_rejected_on_copy(self):
        for variation in ('stage_id', 'pcm_path', 'pcm_bytes', 'revision', 'extra_request_field'):
            with self.subTest(variation=variation):
                def mutate(db):
                    row = db.execute('SELECT rowid,record FROM native_stages LIMIT 1').fetchone()
                    value = json.loads(row[1])
                    if variation == 'stage_id':
                        value['request']['stage_id'] = '0' * 64
                    elif variation == 'revision':
                        value['revision'] += 1
                    elif variation == 'pcm_path':
                        value['request']['operation']['pcm']['path'] += '-changed'
                    elif variation == 'extra_request_field':
                        value['request']['extra'] = True
                    else:
                        value['request']['operation']['pcm']['byte_len'] += 1
                    raw = encode(value)
                    db.execute('UPDATE native_stages SET record=?,record_hash=? WHERE rowid=?',
                               (raw, hashlib.sha256(raw).hexdigest(), row[0]))
                self.alter_copy_and_reject(mutate, 'Native')

    def test_native_raw_without_artifact_rejected_on_copy(self):
        def mutate(db):
            raw = b'{}'
            db.execute('UPDATE native_stages SET raw=?,raw_hash=? WHERE rowid=(SELECT rowid FROM native_stages LIMIT 1)',
                       (raw, hashlib.sha256(raw).hexdigest()))
        self.alter_copy_and_reject(mutate, 'Native raw without artifact')


if __name__ == '__main__':
    unittest.main()
