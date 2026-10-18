"""Explicit, one-shot continuation of the closed bea00ce3 recovery-02 job.

Import/--help are model-free. Only --run-real-continue may reopen the ORIGINAL
database. It never submits a task, changes service identity, or retries a model.
The original failed result and zero-byte after-close artifact stay immutable.
"""
from __future__ import annotations

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import shutil
import sqlite3
import time
import wave

from windows_shutdown_asr_recovery import (
    ROOT, EXE_PATH, EXE_SHA, PCM_SHA, MODEL_SHA, PRIOR_RUN, GroupingFixture,
    ProcessHandle, RpcClient, file_hash, headless_provenance,
    immutable_json, inspect_db, outcome_exit,
    prior_actors_exited, public_snapshot, publish_status,
    require_available_memory, resolved_owned_path, resume_original_job, stopped,
    verify_published_prefix, verify_resume_generations,
)

ORIGINAL_RUN = ROOT / 'target/windows-shutdown-asr-recovery/bea00ce3-20261018-02'
ORIGINAL_UUID = '01a14cae-6a97-7e00-b837-66062e1f0fb4'
ORIGINAL_PORT = 52635
ORIGINAL_FILES = {
    'result.json': 'a6112b4d4e12c128372835f519d8e1a329bdac771552236119acbf7a88897469',
    'before-close.json': '9011989259a47b83a725aaa39dd35fcd5906602c2cc3306472e109285eb65876',
    'after-close.json': 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
    'service-fixture.json': 'a2679647a431c5f1fa333480fe08d82d72bcf5180abbd10725e6b19e0bc10909',
    'submission-before-send.json': '01fa506cf923b062ae85fd60a9af6ff9fbd1c81865aa7008bc1574704992ccbd',
}
DATABASE_FILES = {'state.sqlite', 'state.sqlite-wal', 'state.sqlite-shm'}


def inventory(folder):
    result = {}
    for path in sorted(folder.rglob('*')):
        if path.is_file():
            resolved_owned_path(path, folder)  # refuse junction/symlink escape
            result[path.relative_to(folder).as_posix()] = {
                'bytes': path.stat().st_size, 'sha256': file_hash(path)}
    return result


def immutable_originals_unchanged(folder, before):
    """Only the explicitly resumed SQLite main/WAL/SHM may change in place."""
    for name, expected in before.items():
        if name in DATABASE_FILES:
            continue
        path = resolved_owned_path(folder / name, folder)
        if {'bytes': path.stat().st_size, 'sha256': file_hash(path)} != expected:
            raise ValueError('Original immutable evidence changed: ' + name)


def freeze_closed_files(source, destination):
    """File-copy a proven closed owner; never open its original SQLite here."""
    before = inventory(source)
    destination.mkdir()  # fresh caller-owned directory; never overwrite
    for name, expected in before.items():
        # SQLite's transient shared-memory index is not a database backup.
        if name == 'state.sqlite-shm' or (name == 'state.sqlite-wal' and expected['bytes'] == 0):
            continue
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        with (source / name).open('rb') as src, target.open('xb') as out:
            shutil.copyfileobj(src, out, length=1024 * 1024)
        if {'bytes': target.stat().st_size, 'sha256': file_hash(target)} != expected:
            raise ValueError('Closed evidence copy differs: ' + name)
    if inventory(source) != before:
        raise ValueError('Original files changed while freezing the closed database')
    return before


def verify_closed_snapshot(snapshot, before_close):
    job, plan = snapshot['job'], snapshot['plan']
    if (job is None or job['state'] != 'needs_manual' or job['stage'] != 'asr'
            or job['generation'] != 1 or job['revision'] != 3 or job['cancel_requested']
            or job['failure'] != {'kind': 'manual', 'code': 'local_processing_requires_review', 'task_id': None}
            or plan is None or plan['request_id'] != ORIGINAL_UUID
            or plan['source_pcm_hash'] != PCM_SHA or plan['model_hash'] != MODEL_SHA
            or (plan['total_frames'], plan['chunk_frames']) != (1520000, 480000)
            or snapshot['cursor'] != 2 or snapshot['next_frame'] != 960000
            or snapshot['manifest'] is not None
            or [(row['index'], row['accepted']) for row in snapshot['chunks']] != [(0, True), (1, True)]):
        raise ValueError('Only the verified original NeedsManual two-chunk prefix may continue')
    stopped(snapshot)
    if (before_close['job']['state'], before_close['job']['stage'], before_close['cursor']) != ('active', 'asr', 2):
        raise ValueError('Original unfinished close boundary differs')
    old = before_close['chunks']
    if len(old) != 2:
        raise ValueError('Original close prefix cardinality differs')
    for saved, closed in zip(old, snapshot['chunks']):
        for key in ('index', 'accepted', 'raw_hash', 'receipt_hash', 'receipt'):
            if saved[key] != closed[key]:
                raise ValueError('Original before-close prefix differs: ' + key)


def verify_recorded_actor_exits(result):
    parents, runners = result['actual_parent_exits'], result['actual_runner_exits']
    if (len(parents) != 1 or len(runners) != 1
            or (parents[0]['pid'], parents[0]['start_token']) != (16580, 'filetime:01dd5ea23267dea0')
            or (runners[0]['pid'], runners[0]['start_token']) != (44512, 'filetime:01dd5ea2343318b3')
            or parents[0]['exit_code'] != 0 or not parents[0]['reader_joined']
            or not all(row['same_handle_signalled'] is True for row in parents + runners)):
        raise ValueError('Actual original process HANDLE exits/reader join are not proven')
    observed = []
    for row in parents + runners:
        try:
            handle = ProcessHandle(row['pid'])
        except OSError as error:
            if getattr(error, 'winerror', None) != 87:
                raise
            observed.append({**row, 'current_pid': 'absent_after_recorded_handle_exit'})
        else:
            try:
                if handle.token == row['start_token'] and not handle.dead():
                    raise RuntimeError('Original model owner is still live; refuse another process')
                observed.append({**row, 'current_pid': 'different_birth' if handle.token != row['start_token']
                                 else 'same_handle_signalled', 'current_start_token': handle.token})
            finally:
                handle.close()
    return observed


def pinned_original():
    for name, expected in ORIGINAL_FILES.items():
        if file_hash(ORIGINAL_RUN / name) != expected:
            raise ValueError('Original recovery-02 evidence identity differs: ' + name)
    result = json.loads((ORIGINAL_RUN / 'result.json').read_text(encoding='utf-8'))
    if (result['request_id'] != ORIGINAL_UUID or result['status'] != 'failed'
            or result['errors'] != ['TypeError: Object of type bytes is not JSON serializable']
            or result['same_uuid_resume'] or not result['resources_settled'] or not result['terminal']):
        raise ValueError('Only the serialization-failed, actually closed original run is authorized')
    submission = json.loads((ORIGINAL_RUN / 'submission-before-send.json').read_text(encoding='utf-8'))
    audio = submission['queue_submit']['command']['audio_pcm']
    if (audio['request']['idempotency_key'] != ORIGINAL_UUID or audio['request']['language'] != 'en'
            or Path(audio['config']['job_root']).resolve() != (ORIGINAL_RUN / 'jobs').resolve()):
        raise ValueError('Pinned original request or native output root differs')
    return result, audio


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run-real-continue', action='store_true')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--minimum-free-gib', type=float, choices=(3.5, 3.35), default=3.5,
                        help='Default 3.5 GiB; 3.35 is the user-authorized single low-memory continuation attempt')
    parser.add_argument('--allow-low-memory-attempt', action='store_true',
                        help='Explicit user authorization: observe memory for this one continuation instead of blocking startup')
    args = parser.parse_args()
    if not args.run_real_continue:
        parser.error('No database/model execution without explicit --run-real-continue')
    output = args.output.resolve()
    if (not output.is_relative_to(ROOT / 'target/windows-shutdown-asr-recovery')
            or output.exists() or output.is_relative_to(ORIGINAL_RUN)):
        parser.error('A fresh owned sibling continuation output directory is required')
    original_result, audio = pinned_original()
    original_exits = verify_recorded_actor_exits(original_result)
    prior_actors_exited(PRIOR_RUN)
    minimum_gib = 0 if args.allow_low_memory_attempt else args.minimum_free_gib
    free = require_available_memory(minimum_gib)
    provenance = headless_provenance()
    pcm, model = Path(audio['request']['pcm_path']), Path(audio['config']['model_dir']) / 'small.pt'
    if [file_hash(path) for path in (EXE_PATH, pcm, model)] != [EXE_SHA, PCM_SHA, MODEL_SHA]:
        raise ValueError('Original binary/PCM/model identity differs')
    with wave.open(str(pcm)) as stream:
        if (stream.getnframes(), stream.getframerate(), stream.getnchannels(), stream.getsampwidth()) != (1520000, 16000, 1, 2):
            raise ValueError('Expected original 95s PCM16 mono')
    output.mkdir(parents=True)
    report = {'status': 'started', 'request_id': ORIGINAL_UUID, 'new_uuid_created': False,
        'original_run': str(ORIGINAL_RUN), 'original_failed_result_sha256': ORIGINAL_FILES['result.json'],
        'same_uuid_resume': False, 'real_model_test': True, 'semantic_fixture_quality_claimed': False,
        'gui_or_android_acceptance': False, 'precise_next_start_or_inflight_claimed': False,
        'driver_sha256': file_hash(Path(__file__)),
        'shared_driver_sha256': file_hash(Path(__file__).with_name('windows_shutdown_asr_recovery.py')),
        'observer_status_helper_sha256': file_hash(Path(__file__).with_name('observer_status.py')),
        'free_physical_bytes_before_start': free,
        'minimum_free_gib_for_this_attempt': None if args.allow_low_memory_attempt else minimum_gib,
        'memory_gate_mode': 'observe_only_user_authorized' if args.allow_low_memory_attempt else 'minimum_free',
        'minimum_observed_host_free_bytes': free,
        'latest_host_free_bytes': free, 'host_memory_samples': 1,
        'headless_provenance': provenance,
        'original_recorded_exits_current_pid_check': original_exits, 'errors': []}
    log_file = (output / 'observations.jsonl').open('x', encoding='utf-8', buffering=1)
    def log(kind, value):
        try:
            log_file.write(json.dumps({'utc': time.time(), 'kind': kind, 'value': value}) + '\n')
        except OSError:
            pass  # optional observer file locking must not abort healthy inference
    def save():
        publish_status(output / 'status.json', report)
    fixture, client, handles, baseline = None, None, {}, None
    next_memory_sample = 0.0
    def observe(snapshot):
        nonlocal next_memory_sample
        if time.monotonic() >= next_memory_sample:
            available = require_available_memory(0)
            report['minimum_observed_host_free_bytes'] = min(report['minimum_observed_host_free_bytes'], available)
            report['latest_host_free_bytes'] = available
            report['host_memory_samples'] += 1
            log('host_memory', {'available_physical_bytes': available})
            next_memory_sample = time.monotonic() + 5
        for binding in snapshot['bindings']:
            coordinator = binding['coordinator']
            if (coordinator['pid'], coordinator['start_token']) != (client.child.pid, client.handle.token):
                continue
            runner = binding['runner']
            key = (runner['pid'], runner['start_token'])
            if key not in handles:
                handles[key] = ProcessHandle(*key)
    def end_client():
        nonlocal client
        proof = client.close_and_wait()
        client.handle.close()
        client = None
        for (pid, token), handle in handles.items():
            next_notice = time.monotonic() + 30
            while not handle.dead():
                time.sleep(0.05)
                if time.monotonic() >= next_notice:
                    log('still_waiting_for_actual_runner_exit', {'pid': pid, 'start_token': token})
                    next_notice = time.monotonic() + 30
        report.setdefault('actual_parent_exits', []).append(proof)
    try:
        baseline = freeze_closed_files(ORIGINAL_RUN, output / 'before-resume-files')
        immutable_json(output / 'original-files-before.json', baseline)
        copied_db = output / 'before-resume-files/state.sqlite'
        closed = inspect_db(copied_db, ORIGINAL_UUID)
        with closing(sqlite3.connect(copied_db.as_uri() + '?mode=ro', uri=True)) as connection:
            identities = connection.execute('SELECT request_id FROM processing_jobs').fetchall()
        if identities != [(ORIGINAL_UUID,)]:
            raise ValueError('Isolated original database contains other tasks')
        before_close = json.loads((ORIGINAL_RUN / 'before-close.json').read_text(encoding='utf-8'))
        verify_closed_snapshot(closed, before_close)
        verify_published_prefix(closed, ORIGINAL_RUN / 'jobs')
        immutable_json(output / 'before-resume-database.json', public_snapshot(closed))
        if inventory(ORIGINAL_RUN) != baseline:
            raise ValueError('Original files changed before explicit Resume')
        fixture = GroupingFixture(port=ORIGINAL_PORT)
        config = ORIGINAL_RUN / 'service-fixture.json'
        if fixture.config() != json.loads(config.read_text(encoding='utf-8')):
            raise ValueError('Exact original service registry identity was not preserved')
        report['service_config_sha256'] = file_hash(config)
        report['service_endpoint'] = fixture.config()['profiles'][0]['endpoint']
        immutable_json(output / 'continuation-intent.json', {
            'request_id': ORIGINAL_UUID, 'database_to_update': str(ORIGINAL_RUN / 'state.sqlite'),
            'original_generation': closed['job']['generation'], 'original_cursor': closed['cursor'],
            'service_config_sha256': file_hash(config), 'queue_submit_permitted': False})
        # Recheck just before the only model-bearing public call. Opening the
        # original NeedsManual database does not authorize automatic retry.
        require_available_memory(minimum_gib)
        env = dict(os.environ, LINEWISE_SHUTDOWN_FIXTURE_KEY='explicit-local-fixture-not-a-user-secret')
        db = ORIGINAL_RUN / 'state.sqlite'
        command = [str(EXE_PATH), '--db', str(db), '--config', str(config)]
        client = RpcClient(command, output, env, log)
        parent = (client.child.pid, client.handle.token)
        job = resume_original_job(client, closed, db, ORIGINAL_UUID, output, observe, report, save)
        material_id = job['result']['material_id']
        material = client.rpc({'material_id': material_id}, method='get_material')
        course = client.rpc({'course': {'material_id': material_id}})
        if (material is None or material['source_hash'] != PCM_SHA or material['material_id'] != material_id
                or course['material_id'] != material_id or course['reading_only']
                or not course['sentences'] or len(course['sentences']) != job['result']['sentence_count']):
            raise ValueError('Resumed original result is not a timed Material/Course')
        immutable_json(output / 'material-private.json', material)
        immutable_json(output / 'course-private.json', course)
        end_client()
        final = inspect_db(db, ORIGINAL_UUID)
        stopped(final)
        verify_published_prefix(final, ORIGINAL_RUN / 'jobs')
        if (final['job']['state'] != 'completed' or final['job']['failure'] is not None
                or final['job']['cancel_requested'] or final['cursor'] != 4 or final['next_frame'] != 1520000):
            raise ValueError('Original resumed task did not finish all four contiguous chunks')
        manifest = final['manifest']
        if (manifest is None or (manifest['plan_id'], manifest['chunk_count'], manifest['total_frames'], manifest['chain_hash'])
                != (final['plan_id'], 4, 1520000, final['chain_hash'])):
            raise ValueError('Final manifest differs from independently checked raw chain')
        added = verify_resume_generations(closed, final)
        if added != {2, 3}:
            raise ValueError('Only the two previously missing chunks may be inferred')
        if not any((binding['coordinator']['pid'], binding['coordinator']['start_token']) == parent
                   and (binding['runner']['pid'], binding['runner']['start_token']) in handles
                   for binding in final['bindings']):
            raise ValueError('New generation has no independently observed same-HANDLE model actor')
        for stage in final['stages']:
            if stage['key']['generation'] > closed['job']['generation']:
                directory = resolved_owned_path(Path(stage['output_path']).parent, ORIGINAL_RUN / 'jobs')
                if any((directory / f'chunk-{index:06d}.json').exists() for index in (0, 1)):
                    raise ValueError('New native attempt republished an already saved prefix chunk')
        if not fixture.calls or fixture.errors:
            raise ValueError('Original singleton grouping fixture was not actually consumed')
        immutable_originals_unchanged(ORIGINAL_RUN, baseline)
        if [file_hash(path) for path in (EXE_PATH, pcm, model)] != [EXE_SHA, PCM_SHA, MODEL_SHA]:
            raise ValueError('Pinned binary/PCM/model changed')
        immutable_json(output / 'final-database.json', public_snapshot(final))
        report.update(status='passed', original_prefix_raw_and_receipt_bytes_unchanged=True,
            original_failed_reports_unchanged=True, newly_inferred_window_indices=sorted(added),
            remaining_inference_after_reopen_covered=True, final_chunk_count=4,
            complete_manifest_verified=True, semantic_fixture_calls=fixture.calls,
            no_repeated_prefix_scope='Original raw/receipt bytes and generation retained; no prefix finals in new attempt; pinned pull protocol, no independent next_start instrumentation')
    except Exception as error:
        report['errors'].append(type(error).__name__ + ': ' + str(error))
        report['status'] = 'failed'
    finally:
        if client is not None:
            try:
                end_client()
            except Exception as error:
                report['errors'].append('Cleanup: ' + str(error))
        for (pid, token), handle in handles.items():
            try:
                signalled = handle.dead()
            except OSError as error:
                signalled = None
                report['errors'].append('Runner HANDLE wait failed: ' + str(error))
            report.setdefault('actual_runner_exits', []).append({
                'pid': pid, 'start_token': token, 'same_handle_signalled': signalled})
            handle.close()
        if fixture is not None:
            fixture.close()
            report['semantic_fixture_calls'] = fixture.calls
        if baseline is not None:
            try:
                immutable_originals_unchanged(ORIGINAL_RUN, baseline)
                report['original_immutable_files_unchanged'] = True
            except Exception as error:
                report['errors'].append('Original evidence: ' + str(error))
        report['resources_settled'] = client is None and all(
            row['same_handle_signalled'] is True for row in report.get('actual_runner_exits', []))
        if report['errors']:
            report['status'] = 'failed'
        report['terminal'] = report['resources_settled']
        report['exit_code'] = outcome_exit(report)
        immutable_json(output / 'result.json', report)
        log_file.close()
        print(json.dumps({'status': report['status'], 'request_id': ORIGINAL_UUID, 'errors': report['errors']}), flush=True)
    return report['exit_code']


if __name__ == '__main__':
    raise SystemExit(main())
