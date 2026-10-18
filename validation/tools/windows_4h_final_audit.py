"""Dedicated, read-only final oracle for owner32220; never starts an App/model.

The CLI requires terminal/actual-exit records before it opens an independent
SQLite backup. The prefix routine is also tested against the historical424
archive; a verified prefix is deliberately not a complete4h acceptance.
"""
import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import unicodedata
import wave

ROOT = Path(__file__).resolve().parents[2]
RUN = ROOT / 'target/windows-4h-asr-20261018/20261017T213802Z'
REQUEST = '01a14bcc-ea2b-7d07-b284-c8b7b1ff1885'
PCM_HASH = 'b5e7ff795e42e802aca4e00f773f30b551e10abfd553af9dbff1dae345f09ffb'
MODEL_HASH = '9ecf779972d90ba49c06d968637d720dd632c55bbf19d441fb42bf17a411e794'
RECIPE_HASH = '854bf9c62ce828eb4f917c228a92f69b654ce21300314457a1ccfcc5636d031f'
PLAN_ID = '76e5938717b688ef2ce46243aa0694aee33db133636c39704dea6877ef828477'
EXE_HASH = '06f9bba5a23bce2f825e11709fc463361ac1ba2c3fc7b12acb3da6ae22ed86eb'
FRAMES, RATE, CHUNK, COUNT = 230398396, 16000, 480000, 480
ACTORS = {('headless', 17988, 'filetime:01dd5e7fca5597e8'),
          ('python', 15808, 'filetime:01dd5e800fa72c08')}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def file_sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def pairs_unique(pairs):
    out = {}
    for key, value in pairs:
        require(key not in out, 'Duplicate JSON field')
        out[key] = value
    return out


def invalid_constant(_):
    raise ValueError('Nonfinite JSON constant')


DECODER = json.JSONDecoder(object_pairs_hook=pairs_unique,
                          parse_constant=invalid_constant)


def load(raw):
    return json.loads(raw, object_pairs_hook=pairs_unique,
                      parse_constant=invalid_constant)


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'),
                      allow_nan=False).encode()


def compare_local_path(path):
    # Rust canonical Windows paths use the extended drive prefix, while Python
    # canonical ordinary paths may omit it. Normalize only this syntactic prefix
    # AFTER resolving, for containment comparison; never change the IO path.
    value = str(path.resolve())
    if os.name == 'nt' and value.startswith('\\\\?\\') and len(value) > 6 and value[5] == ':':
        value = value[4:]
    return Path(value)


def label(value, maximum):
    return isinstance(value, str) and 0 < len(value.encode('utf-8')) <= maximum and not any(
        unicodedata.category(char) == 'Cc' for char in value)


def validate_domain(binding):
    require(set(binding) == {'coordinator', 'runner'}, 'Unexpected process domain fields')
    for actor in binding.values():
        require(set(actor) == {'platform', 'boot_identity', 'pid', 'start_token'} and
                actor['platform'] in ('windows', 'android') and
                type(actor['pid']) is int and 0 < actor['pid'] <= 2**32 - 1 and
                label(actor['boot_identity'], 256) and label(actor['start_token'], 256),
                'Invalid process incarnation')
    coordinator, runner = binding['coordinator'], binding['runner']
    require(coordinator['platform'] == runner['platform'] and
            coordinator['boot_identity'] == runner['boot_identity'] and
            (coordinator['platform'] != 'android' or coordinator == runner),
            'Invalid native execution process domain')


def compare_startup_domains(actual, initial):
    def identity(domain):
        validate_domain(domain)
        return tuple(tuple(domain[role][key] for key in
                           ('platform', 'boot_identity', 'pid', 'start_token'))
                     for role in ('coordinator', 'runner'))
    require(sorted(map(identity, actual)) == sorted(map(identity, initial)),
            'Complete process domain differs from startup binding')


def operation_hash(operation):
    require(set(operation) == {'kind', 'pcm', 'model', 'language'} and
            operation['kind'] == 'transcribe' and label(operation['language'], 128),
            'Unexpected native operation fields')
    ordered = {'kind': 'transcribe'}
    for key in ('pcm', 'model'):
        value = operation[key]
        require(set(value) == {'path', 'sha256', 'byte_len'} and label(value['path'], 32*1024) and
                isinstance(value['sha256'], str) and len(value['sha256']) == 64 and
                all(c in '0123456789abcdef' for c in value['sha256']) and
                type(value['byte_len']) is int and 0 < value['byte_len'] <= 2**63-1,
                'Invalid native file reference')
        # Explicit Rust enum/struct declaration order, never input-map order.
        ordered[key] = {field: value[field] for field in ('path', 'sha256', 'byte_len')}
    ordered['language'] = operation['language']
    return sha(encode(ordered))


def verify_outer_artifact(record, raw, raw_hash, expected=None):
    artifact = record['artifact']
    if artifact is None:
        require(raw is None and raw_hash is None, 'Native raw without artifact')
        return None
    require(set(artifact) == {'file'}, 'Unexpected native artifact fields')
    file = artifact['file']
    require(set(file) == {'path', 'sha256', 'byte_len'} and
            file['path'] == record['output_path'] and raw is not None and
            file['sha256'] == raw_hash == sha(raw) and file['byte_len'] == len(raw),
            'Native outer artifact/raw byte identity mismatch')
    path = Path(record['output_path'])
    require(path.is_absolute() and path.is_file() and path.resolve() == path and
            path.read_bytes() == raw, 'Native outer final missing or changed')
    if expected is not None:
        require(raw == expected, 'Outer final differs from saved parent manifest bytes')
    return raw


def original_response(raw):
    """Locate a top-level value's exact UTF8 range; never reserialize it.

    Matches Rust Box<RawValue> and whisper_chunk_worker.py metadata+response
    concatenation. Also checks duplicate keys in both metadata and response.
    """
    value = load(raw)
    require(set(value) == {'version', 'plan_id', 'execution', 'window',
                          'complete', 'response_sha256', 'response'},
            'Unexpected v2 envelope metadata')
    text = raw.decode('utf-8')
    pos, result = 0, None
    def white(i):
        while i < len(text) and text[i] in ' \r\n\t':
            i += 1
        return i
    pos = white(pos)
    require(text[pos] == '{', 'Envelope must be an object')
    pos += 1
    while True:
        pos = white(pos)
        if text[pos] == '}':
            break
        key, pos = DECODER.raw_decode(text, pos)
        pos = white(pos)
        require(text[pos] == ':', 'Invalid object separator')
        begin = white(pos + 1)
        _, pos = DECODER.raw_decode(text, begin)
        if key == 'response':
            result = text[begin:pos].encode('utf-8')
        pos = white(pos)
        if text[pos] == '}':
            break
        require(text[pos] == ',', 'Invalid field separator')
        pos += 1
    require(result is not None and sha(result) == value['response_sha256'],
            'Exact embedded response checksum mismatch')
    return value, result


def audit_database(snapshot, request_id, run_root, complete=True, expected_domains=None):
    """Only detached immutable snapshots, not a product session or live DB."""
    snapshot, run_root = snapshot.resolve(), run_root.resolve()
    require(snapshot.name != 'state.sqlite', 'Live database name is forbidden')
    require(not Path(str(snapshot) + '-wal').exists() or
            Path(str(snapshot) + '-wal').stat().st_size == 0,
            'Use a consistent SQLite backup, not a WAL-dependent file copy')
    before = file_sha(snapshot)
    with closing(sqlite3.connect(snapshot.as_uri() + '?mode=ro&immutable=1',
                                 uri=True)) as db:
        db.row_factory = sqlite3.Row
        require(db.execute('PRAGMA integrity_check').fetchone()[0] == 'ok',
                'SQLite integrity check failed')
        require(not db.execute('PRAGMA foreign_key_check').fetchall(),
                'SQLite foreign-key check failed')
        jobs = db.execute('SELECT * FROM processing_jobs').fetchall()
        require(len(jobs) == 1 and jobs[0]['request_id'] == request_id,
                'Expected isolated original UUID job')
        job = jobs[0]
        command = load(job['command'])
        payload = bytes(command['payload'])
        require(command['request_id'] == request_id and
                command['operation'] == 'audio_pcm' and
                command['service_identity'] == 'unconfigured' and
                sha(payload) == command['payload_hash'], 'Queue command identity mismatch')
        submitted = load(payload)['command']['audio_pcm']
        require(submitted['request']['idempotency_key'] == request_id and
                submitted['request']['language'] == 'en' and
                submitted['config']['model'] == 'small', 'Unexpected ASR input configuration')
        plans = db.execute('SELECT * FROM asr_plans').fetchall()
        require(len(plans) == 1, 'Expected exactly one immutable plan')
        row = plans[0]
        plan = load(row['plan'])
        plan_id = sha(row['plan'])
        require(plan_id == row['plan_id'] == row['plan_hash'] and
                plan['request_id'] == row['request_id'] == request_id and
                plan['parent_task_id'] == row['parent_task_id'], 'Plan byte/identity mismatch')
        expected = {'version': 1, 'source_pcm_hash': PCM_HASH, 'model_hash': MODEL_HASH,
                    'engine_recipe_hash': RECIPE_HASH, 'language': 'en',
                    'sample_rate': RATE, 'channels': 1, 'total_frames': FRAMES,
                    'chunk_frames': CHUNK, 'context_policy': 'independent'}
        require(all(plan.get(k) == v for k, v in expected.items()),
                'Plan source/model/recipe/PCM format mismatch')
        stages, bindings, outer_raw = {}, {}, []
        for s in db.execute('SELECT * FROM native_stages WHERE request_id=?', (request_id,)):
            record = load(s['record']); key = record['key']
            require(set(record) == {'key', 'request', 'output_path', 'state', 'revision',
                                    'cancel_requested', 'artifact', 'stop'} and
                    set(record['request']) == {'stage_id', 'operation', 'request_hash'} and
                    set(key) == {'request_id', 'worker', 'generation', 'stage_id', 'attempt',
                                 'request_hash', 'broker_session'} and
                    set(key['worker']) == {'owner_id', 'term'} and
                    set(record['stop']) == {'key'} and type(record['cancel_requested']) is bool and
                    type(record['revision']) is int and 0 <= record['revision'] <= 2**63-1,
                    'Native record fields/type mismatch')
            require(sha(s['record']) == s['record_hash'] and key['request_id'] == request_id and
                    (key['stage_id'], key['attempt'], key['generation'], key['worker']['owner_id'], key['worker']['term']) ==
                    (s['stage_id'], s['attempt'], s['generation'], s['owner_id'], s['owner_term']) and
                    record['state'] == s['state'] == 'stopped' and record['revision'] == s['revision'] and
                    record['stop']['key'] == key and record['output_path'] == s['output_path'],
                    'Native original key/state/hash/stop mismatch')
            operation = record['request']['operation']
            require(operation['kind'] == 'transcribe' and
                    operation['pcm']['sha256'] == PCM_HASH and
                    operation['model']['sha256'] == MODEL_HASH and
                    operation['language'] == 'en' and
                    record['request']['stage_id'] == key['stage_id'] and
                    record['request']['request_hash'] == key['request_hash'] == operation_hash(operation),
                    'Native request differs from original plan')
            artifact_bytes = verify_outer_artifact(record, s['raw'], s['raw_hash'])
            if artifact_bytes is not None:
                outer_raw.append(artifact_bytes)
            stages[(s['stage_id'], s['attempt'])] = record
        require(stages, 'No original native execution records')
        for b in db.execute('SELECT * FROM native_execution_processes WHERE request_id=?', (request_id,)):
            require(sha(b['binding']) == b['binding_hash'], 'Process binding byte hash mismatch')
            key = (b['stage_id'], b['attempt']); require(key in stages, 'Unrelated process binding')
            bindings[key] = load(b['binding'])
            validate_domain(bindings[key])
        require(set(stages) == set(bindings), 'Original execution domain missing')
        if expected_domains is not None:
            compare_startup_domains(list(bindings.values()), expected_domains)
        chunks = []; chain, frame, cursor = plan_id, 0, 0
        for c in db.execute('SELECT * FROM asr_chunks WHERE plan_id=? ORDER BY chunk_index', (plan_id,)):
            receipt, raw = load(c['receipt']), c['raw']
            require(sha(c['receipt']) == c['receipt_hash'] and sha(raw) == c['raw_hash'] and
                    receipt['raw_hash'] == c['raw_hash'] and receipt['raw_len'] == len(raw),
                    'Raw/receipt byte hash or length mismatch')
            window = {'index': cursor, 'start_frame': frame,
                      'end_frame': min(frame + CHUNK, FRAMES)}
            require(c['accepted'] == 1 and c['chunk_index'] == cursor and
                    receipt['window'] == window and receipt['plan_id'] == plan_id and
                    receipt['previous_chain_hash'] == chain,
                    'Accepted window/prefix is not contiguous')
            chain = sha(encode([plan_id, window, chain, c['raw_hash'], len(raw)]))
            require(receipt['chain_hash'] == chain, 'Receipt chain does not match Rust tuple encoding')
            execution = receipt['execution']; key = (execution['stage_id'], execution['attempt'])
            require(key in stages and execution == stages[key]['key'], 'Chunk original provenance changed')
            envelope, response = original_response(raw)
            require(envelope['version'] == 2 and envelope['complete'] is True and
                    envelope['plan_id'] == plan_id and envelope['execution'] == execution and
                    envelope['window'] == window, 'V2 final does not match exact raw receipt')
            directory = Path(stages[key]['output_path']).parent.resolve()
            require(compare_local_path(directory).is_relative_to(compare_local_path(run_root / 'jobs')),
                    'Final escaped original attempt root')
            final = directory / f'chunk-{cursor:06d}.json'
            require(final.is_file() and final.resolve() == final and final.read_bytes() == raw,
                    'Original immutable final file differs from DB raw bytes')
            chunks.append({'index': cursor, 'window': window, 'raw_bytes': len(raw),
                'raw_sha256': c['raw_hash'], 'receipt_sha256': c['receipt_hash'],
                'response_original_bytes': len(response), 'response_sha256': sha(response),
                'execution': execution})
            cursor, frame = cursor + 1, window['end_frame']
        require((cursor, frame, chain) == (row['next_index'], row['next_frame'], row['chain_hash']),
                'Durable cursor differs from independently rebuilt prefix')
        manifest = None if row['manifest'] is None else load(row['manifest'])
        if manifest is not None:
            require(cursor == COUNT and frame == FRAMES and
                    sha(row['manifest']) == row['manifest_hash'] and manifest ==
                    {'version': 1, 'plan_id': plan_id, 'chunk_count': COUNT,
                     'total_frames': FRAMES, 'chain_hash': chain}, 'Invalid complete manifest')
        else:
            require(row['manifest_hash'] is None, 'Unexpected manifest hash')
        task = db.execute('SELECT request_hash FROM tasks WHERE task_id=?', (plan['parent_task_id'],)).fetchone()
        require(task is not None and task['request_hash'] == plan['parent_request_hash'],
                'Parent ASR task/request binding mismatch')
        if complete:
            require(cursor == COUNT and frame == FRAMES and manifest is not None,
                    'Full480 accepted frames and manifest required')
            require(job['state'] in ('completed', 'needs_manual', 'awaiting_retry') and
                    not job['cancel_requested'], 'Unexpected final processing/cancel state')
            parent = db.execute('SELECT hash,bytes FROM raw_responses WHERE task_id=?', (plan['parent_task_id'],)).fetchone()
            require(parent is not None and sha(parent['bytes']) == parent['hash'] and
                    load(parent['bytes']) == {'format': 'linewise-asr-chunks-v1', 'manifest': manifest},
                    'Saved parent response is not the complete chunk manifest')
            require(outer_raw and all(raw == parent['bytes'] for raw in outer_raw),
                    'Native outer artifact/raw differs from parent manifest bytes')
            checkpoints = [load(c[0]) for c in db.execute('SELECT json FROM checkpoints WHERE task_id=? ORDER BY ordinal', (plan['parent_task_id'],))]
            require([c['step'] for c in checkpoints] == ['dispatched', 'sent', 'response_persisted', 'parsed', 'state_advanced'] and
                    all(c['task_id'] == plan['parent_task_id'] and c['request_hash'] == plan['parent_request_hash'] for c in checkpoints) and
                    all(c['response_hash'] == parent['hash'] for c in checkpoints[2:]),
                    'Parent ASR checkpoint sequence/response mismatch')
            audits = [load(c[0]) for c in db.execute('SELECT json FROM dispatch_attempt_audit WHERE task_id=? ORDER BY ordinal', (plan['parent_task_id'],))]
            require(len(audits) == 2 and
                    all(a['task_id'] == plan['parent_task_id'] and a['request_hash'] == plan['parent_request_hash'] and a['attempt'] == 1 for a in audits) and
                    audits[0]['event'] == {'kind': 'intent'} and
                    audits[1]['event'] == {'kind': 'response_persisted', 'response_hash': parent['hash']},
                    'Fresh original ASR dispatch audit mismatch')
        result = {'prefix_verified': True, 'complete480_verified': complete,
            'request_id': request_id, 'job_state': job['state'], 'job_stage': job['stage'],
            'plan_id': plan_id, 'plan': plan, 'accepted': cursor, 'next_frame': frame,
            'chain_hash': chain, 'manifest': manifest, 'chunks': chunks,
            'native_keys_stopped': [s['key'] for s in stages.values()],
            'execution_domains': list(bindings.values()), 'database_sha256': before}
    require(file_sha(snapshot) == before, 'Read-only audit changed snapshot')
    return result


def terminal_evidence(run):
    require(run.resolve() == RUN.resolve(), 'Only original owner32220 run is permitted')
    raw = (run / 'observations.jsonl').read_bytes()
    require(raw.endswith(b'\n'), 'Incomplete final monitor log')
    events = [load(line) for line in raw.splitlines()]
    require(events and sum(e['kind'] == 'monitor_end' for e in events) == 1 and events[-1]['kind'] == 'monitor_end' and
            events[-1]['status'] == 'finished', 'Original monitor not finally finished')
    opened_entries = [(i, e) for i, e in enumerate(events) if e['kind'] == 'process_handle_opened']
    opened = {(e['role'], e['pid'], e['start_token']): i for i, e in opened_entries}
    require(set(opened) == ACTORS and len(opened_entries) == len(ACTORS), 'Original actor identities changed')
    exits = [(i, e) for i, e in enumerate(events) if e['kind'] == 'headless_graceful_exit']
    require(len(exits) == 1 and exits[0][1]['pid'] == 17988 and
            exits[0][1]['exit_code'] == 0 and exits[0][1]['reader_joined'] is True and
            exits[0][1]['same_handle_exit_confirmed'] is True,
            'Parent actual HANDLE exit/reader join missing')
    runners = [(i, e) for i, e in enumerate(events) if e['kind'] == 'final_bound_runner_exit']
    require(len(runners) == 1 and runners[0][0] > exits[0][0] and
            ('python', runners[0][1]['pid'], runners[0][1]['start_token']) in ACTORS and
            runners[0][1].get('exited') is True, 'Bound runner actual original HANDLE exit missing')
    require(not any(e['kind'] in ('observation_failed', 'headless_killed_and_joined') for e in events),
            'Failure/intentional kill is not this fresh continuous run')
    samples = [(i, e) for i, e in enumerate(events) if e['kind'] == 'sample']
    require(samples and samples[-1][0] < exits[0][0] and
            (samples[-1][1].get('cursor') or {}).get('next_index') == COUNT,
            'Final actual monitor sample does not show480')
    cpu = {}
    for sample_index, sample in samples:
        if sample['cursor'] is not None:
            require(sample['cursor'].get('plan_id') == PLAN_ID, 'Sample plan differs from original startup plan')
        for actor in sample['memory']:
            identity = (actor['role'], actor['pid'], actor['start_token'])
            require(identity in ACTORS and opened[identity] < sample_index and
                    actor['cpu_seconds'] >= cpu.get(identity, 0),
                    'Sample actor identity/CPU sequence changed')
            cpu[identity] = actor['cpu_seconds']
    require(set(cpu) == ACTORS and runners[0][1]['cpu_seconds'] >=
            cpu[('python', 15808, 'filetime:01dd5e800fa72c08')],
            'Final runner CPU does not belong to the sampled HANDLE')
    status = load((run / 'status.json').read_bytes())
    require(status['request_id'] == REQUEST and status['status'] == 'finished' and
            status.get('all_asr_chunks_accepted') is True and status['accepted_chunks'] == COUNT,
            'Final status does not independently agree with full480')
    return {'log_sha256': sha(raw), 'parent_exit': exits[0][1],
            'runner_exit': runners[0][1], 'monitor_end': events[-1]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    try:
        terminal = terminal_evidence(RUN)  # Must precede every actual DB read.
        startup = load((ROOT / 'validation/windows-4h-asr-fresh-start-20261018-01.json').read_bytes())
        require(startup['request_id'] == REQUEST and startup['headless']['sha256'] == EXE_HASH,
                'Original binary/startup identity mismatch')
        for source in startup['sources']:
            require(file_sha(ROOT / source['path']) == source['sha256'],
                    'Frozen monitor/helper source changed')
        submission = load((RUN / 'submission.json').read_bytes())
        require(sha((RUN / 'submission.json').read_bytes()) == startup['submission_saved_before_send']['sha256'] and
                submission['queue_submit']['command']['audio_pcm']['request']['idempotency_key'] == REQUEST,
                'Original saved-before-send submission changed')
        exe = ROOT / 'target/windows-4h-headless-02/linewise-headless.exe'
        pcm = ROOT / 'target/course-test-media-20261018/math2302-repeated-4h.wav'
        model = Path('C:/Users/1/.cache/whisper/small.pt')
        require([file_sha(p) for p in (exe, pcm, model)] == [EXE_HASH, PCM_HASH, MODEL_HASH],
                'Original binary/PCM/model bytes changed')
        with wave.open(str(pcm)) as audio:
            require((audio.getnframes(), audio.getframerate(), audio.getnchannels(), audio.getsampwidth()) ==
                    (FRAMES, RATE, 1, 2), 'Original PCM frames/format changed')
        original = startup['initial_durable_observation']
        result = audit_database(args.snapshot, REQUEST, RUN,
                                expected_domains=original['native_execution_processes'])
        require(result['plan_id'] == original['plan_id'], 'Original startup plan changed')
        for saved in original['chunks']:
            actual = result['chunks'][saved['index']]
            require(actual['raw_sha256'] == saved['raw_hash'] and
                    actual['receipt_sha256'] == saved['receipt_hash'] and
                    actual['window'] == saved['window'] and
                    actual['execution'] == saved['execution'],
                    'Startup accepted raw prefix changed')
        domains = {('headless', d['coordinator']['pid'], d['coordinator']['start_token']) for d in result['execution_domains']}
        domains |= {('python', d['runner']['pid'], d['runner']['start_token']) for d in result['execution_domains']}
        require(domains == ACTORS, 'Durable execution domain differs from actual HANDLE records')
        report = {'status': 'original_ASR480_evidence_verified', 'terminal': terminal,
            'database': result, 'auditor_sha256': file_sha(Path(__file__)),
            'input_duration': {'frames': FRAMES, 'rate': RATE, 'seconds': 14399.89975,
                               'short_of_exact4h_seconds': .10025, 'repeated_natural_course': True},
            'full_course_or_semantic_quality': False, 'complete_App_memory_acceptance': False,
            'new_bea_shutdown_behavior_accepted': False,
            'binary_sha256': EXE_HASH, 'scope': 'Original06f headless ASR only; final memory trend is separate'}
        code = 0
    except (OSError, ValueError, KeyError, TypeError, sqlite3.Error) as error:
        report = {'status': 'audit_failed', 'complete480_verified': False,
                  'error': type(error).__name__ + ': ' + str(error)}
        code = 1
    with args.output.open('x', encoding='utf-8') as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write('\n')
    print(json.dumps({'status': report['status'], 'exit_code': code}))
    return code


if __name__ == '__main__':
    raise SystemExit(main())
