"""Opt-in real Windows shutdown/reopen test. Import and --help load no model.

Only run after the independently owned full 4h observation and its actors exit.
The trigger is accepted chunk-1 final while the ASR task remains unfinished,
NOT a next_start/in-flight claim. One fresh UUID, no automatic inference retry.
"""
from __future__ import annotations

import argparse
from contextlib import closing
import ctypes as C
from ctypes import wintypes as W
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import ntpath
import os
from pathlib import Path, PureWindowsPath
import queue
import secrets
import socket
import sqlite3
import subprocess
import threading
import time
import uuid
import wave

from observer_status import publish_status

ROOT = Path(__file__).resolve().parents[2]
EXE_PATH = ROOT / 'target/windows-session-exit-native-pair-01/linewise-headless.exe'
EXE_SHA = '6b4c8b6f41a357a98a18dca1ff6a7d125129dc218c830633857e27f7015f8911'
SOURCE_COMMIT = 'bea00ce3174707baea0dab34f878fdc24237c348'
BUILD_DIRECTORY = ROOT / 'target/session-exit-release-preparation-20261018-01'
BUILD_RECEIPT_SHA = '445f26d7ced96178d34ed679f49b51ee37560c69bcbf1a022b6157ddb4ab8ef6'
BUILD_INPUTS_SHA = 'f4720964f98d2c799c69805ad6f0563be4bb3af4d53eec7adadc84c1f4469652'
PCM_SHA = 'c8bb3b2e7dcd8baf2d55c111dc08d22cd33b4aae725b9328d64181c4bf660d4a'
MODEL_SHA = '9ecf779972d90ba49c06d968637d720dd632c55bbf19d441fb42bf17a411e794'
PRIOR_RUN = ROOT / 'target/windows-4h-asr-20261018/20261017T213802Z'
PRIOR_UUID = '01a14bcc-ea2b-7d07-b284-c8b7b1ff1885'
TERMINAL = {'completed', 'cancelled', 'needs_manual', 'awaiting_retry'}


class NotCovered(RuntimeError):
    pass


def outcome_exit(report):
    if report.get('errors') or not report.get('resources_settled'):
        return 1
    return 0 if report.get('status') == 'passed' else 2 if report.get('status') == 'not_covered' else 1


def digest(value):
    return hashlib.sha256(value).hexdigest()


def file_hash(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def headless_provenance():
    """Read-only identity gate; does not start the product or load a model."""
    receipt_path = BUILD_DIRECTORY / 'headless-build-result-01.json'
    inputs_path = BUILD_DIRECTORY / 'tracked-inputs.json'
    if file_hash(receipt_path) != BUILD_RECEIPT_SHA or file_hash(inputs_path) != BUILD_INPUTS_SHA:
        raise ValueError('Fixed headless build evidence changed')
    receipt = json.loads(receipt_path.read_text(encoding='utf-8'))
    binary = receipt['binary']
    if (receipt['source_commit'] != SOURCE_COMMIT
            or receipt['build_exit_code'] != 0 or receipt['exit_code'] != 0
            or receipt['source_inputs'] != 852 or not receipt['source_inputs_unchanged']
            or receipt['git_status_after'] or receipt['model_started']
            or Path(binary['path']).resolve() != EXE_PATH.resolve()
            or binary['bytes'] != 9662976 or binary['sha256'] != EXE_SHA
            or EXE_PATH.stat().st_size != binary['bytes'] or file_hash(EXE_PATH) != EXE_SHA
            or file_hash(Path(receipt['log']['path'])) != receipt['log']['sha256']):
        raise ValueError('Headless binary does not match the fixed successful source-bound build')
    return {'source_commit': SOURCE_COMMIT, 'binary': binary,
            'build_receipt': {'path': str(receipt_path), 'sha256': BUILD_RECEIPT_SHA},
            'source_inputs': {'path': str(inputs_path), 'sha256': BUILD_INPUTS_SHA, 'count': 852},
            'build_log': receipt['log']}


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False).encode()


def immutable_json(path, value):
    with path.open('xb') as stream:
        stream.write(encode(value) + b'\n')
        stream.flush()
        os.fsync(stream.fileno())


def uuid7():
    return str(uuid.UUID(int=(int(time.time() * 1000) << 80) | (7 << 76) |
                         (secrets.randbits(12) << 64) | (2 << 62) | secrets.randbits(62)))


class ProcessHandle:
    """Same opened OS object; PID absence/timeout never substitutes for wait."""
    def __init__(self, pid, expected_token=None):
        if os.name != 'nt':
            raise RuntimeError('Actual Windows HANDLE required')
        self.pid = pid
        self.api = C.WinDLL('kernel32', use_last_error=True)
        self.api.OpenProcess.argtypes = [W.DWORD, W.BOOL, W.DWORD]
        self.api.OpenProcess.restype = W.HANDLE
        self.api.GetProcessTimes.argtypes = [W.HANDLE] + [C.POINTER(W.FILETIME)] * 4
        self.api.WaitForSingleObject.argtypes = [W.HANDLE, W.DWORD]
        self.api.CloseHandle.argtypes = [W.HANDLE]
        self.handle = self.api.OpenProcess(0x1000 | 0x100000, False, pid)
        if not self.handle:
            raise C.WinError(C.get_last_error())
        birth, end, kernel, user = [W.FILETIME() for _ in range(4)]
        if not self.api.GetProcessTimes(self.handle, C.byref(birth), C.byref(end), C.byref(kernel), C.byref(user)):
            self.close()
            raise C.WinError(C.get_last_error())
        self.token = 'filetime:' + format(birth.dwLowDateTime + (birth.dwHighDateTime << 32), '016x')
        if expected_token is not None and self.token != expected_token:
            self.close()
            raise RuntimeError('PID creation differs from durable execution binding')

    def dead(self):
        value = self.api.WaitForSingleObject(self.handle, 0)
        if value not in (0, 258):
            raise C.WinError(C.get_last_error())
        return value == 0

    def close(self):
        if self.handle:
            self.api.CloseHandle(self.handle)
            self.handle = None


class RpcClient:
    def __init__(self, command, folder, env=None, log=lambda *_: None):
        self.log, self.serial = log, 0
        self.errors = (folder / f'client-{time.time_ns()}.stderr').open('xb')
        self.child = subprocess.Popen(command, cwd=ROOT, env=env, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=self.errors, text=True, encoding='utf-8', bufsize=1)
        try:
            self.handle = ProcessHandle(self.child.pid)
        except BaseException:
            # No command has been sent. Do not abandon a partially constructed
            # child merely because the independent observer could not attach.
            self.child.stdin.close()
            self.child.wait()
            self.child.stdout.close()
            self.errors.close()
            raise
        self.output = queue.Queue()
        def read():
            try:
                for line in self.child.stdout:
                    self.output.put(json.loads(line))
            except BaseException as error:
                self.output.put(error)
            finally:
                self.output.put(None)
        self.reader = threading.Thread(target=read, name='shutdown-proof-rpc-reader')
        self.reader.start()

    def rpc(self, params, method='workspace_command', timeout=120):
        self.serial += 1
        message = {'jsonrpc': '2.0', 'id': self.serial, 'method': method, 'params': params}
        self.child.stdin.write(json.dumps(message) + '\n')
        self.child.stdin.flush()
        value = self.output.get(timeout=timeout)
        if (not isinstance(value, dict) or value.get('jsonrpc') != '2.0'
                or type(value.get('id')) is not int or value.get('id') != self.serial):
            raise RuntimeError('Actual RPC EOF/protocol error/incorrect response id')
        self.log('rpc_reply', value)
        if 'error' in value:
            raise RuntimeError('Public RPC rejected the original command: ' + json.dumps(value['error']))
        return value['result']

    def close_and_wait(self):
        if not self.child.stdin.closed:
            self.child.stdin.close()  # ordinary application close, never queue_cancel
        announced = time.monotonic()
        while self.child.poll() is None:
            time.sleep(0.05)
            if time.monotonic() - announced > 30:
                self.log('still_waiting_for_actual_headless_exit', {'pid': self.child.pid})
                announced = time.monotonic()
        self.reader.join()  # no timeout is interpreted as reader/process exit
        self.child.stdout.close()
        if not self.handle.dead():
            raise RuntimeError('Parent return did not prove same HANDLE exit')
        self.errors.close()
        return {'pid': self.child.pid, 'start_token': self.handle.token,
                'exit_code': self.child.returncode, 'same_handle_signalled': True, 'reader_joined': True}


class GroupingFixture:
    """Only an explicit singleton HTTP protocol fixture, never model quality."""
    def __init__(self, port=0):
        owner = self
        self.calls, self.errors = [], []
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass
            def do_POST(self):
                try:
                    wire = self.rfile.read(int(self.headers['Content-Length']))
                    body = json.loads(wire)
                    operation = json.loads(body['messages'][1]['content'])
                    if operation['operation'] != 'group_fragments':
                        raise ValueError('Only explicit group_fragments fixture permitted')
                    mode = operation.get('mode')
                    if mode == 'grouping_seam':
                        response = {'decision': 'keep'}
                    else:
                        response = {'groups': [[index] for index in range(len(operation['cues']))]}
                    owner.calls.append({'request_sha256': digest(wire), 'bytes': len(wire), 'mode': mode})
                    payload = encode({'choices': [{'finish_reason': 'stop', 'message': {'content': encode(response).decode()}}]})
                    self.send_response(200)
                    self.send_header('Content-Type', 'application/json')
                    self.send_header('Content-Length', str(len(payload)))
                    self.end_headers()
                    self.wfile.write(payload)
                except Exception as error:
                    owner.errors.append(type(error).__name__)
                    self.send_error(500)
        class Server(ThreadingHTTPServer):
            # A continuation must own the exact original endpoint. Never reuse
            # another listener's port or silently choose an alternate identity.
            allow_reuse_address = port == 0
            def server_bind(self):
                if port and os.name == 'nt':
                    self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
                super().server_bind()
        self.server = Server(('127.0.0.1', port), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, name='explicit-grouping-fixture')
        self.thread.start()

    def config(self):
        return {'profiles': [{'id': 'shutdown-singleton-fixture',
            'endpoint': f'http://127.0.0.1:{self.server.server_port}/v1/chat/completions',
            'model': 'explicit-singleton-protocol-fixture', 'credential_ref': 'LINEWISE_SHUTDOWN_FIXTURE_KEY',
            'timeout_ms': 10000}], 'routes': {'group_fragments': 'shutdown-singleton-fixture'}}

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()



def decoded_job_failure(value):
    """Only the documented processing_jobs.failure JSON column is decoded.

    Raw ASR/receipt bytes are handled separately and must never be normalized by
    a generic JSON default/bytes conversion. Malformed failure evidence fails.
    """
    if value is None:
        return None
    if isinstance(value, dict):
        return dict(value)
    if isinstance(value, (bytes, bytearray, memoryview)):
        value = bytes(value).decode('utf-8', errors='strict')
    if not isinstance(value, str):
        raise TypeError('processing_jobs.failure must be NULL or a JSON object')
    result = json.loads(value)
    if not isinstance(result, dict):
        raise ValueError('processing_jobs.failure JSON must be an object')
    return result


def inspect_db(path, request_id):
    with closing(sqlite3.connect(path.resolve().as_uri() + '?mode=ro', uri=True)) as db:
        db.row_factory = sqlite3.Row
        db.execute('BEGIN')
        job = db.execute('SELECT state,stage,generation,revision,cancel_requested,failure FROM processing_jobs WHERE request_id=?', (request_id,)).fetchone()
        plan_row = db.execute('SELECT * FROM asr_plans WHERE request_id=?', (request_id,)).fetchone()
        value = {'job': dict(job) if job else None, 'plan': None, 'chunks': [], 'stages': [], 'bindings': []}
        if value['job'] is not None:
            value['job']['failure'] = decoded_job_failure(value['job']['failure'])
        if not plan_row:
            return value
        plan = json.loads(plan_row['plan'])
        if digest(plan_row['plan']) != plan_row['plan_hash'] or plan_row['plan_id'] != plan_row['plan_hash']:
            raise ValueError('Plan content-address binding mismatch')
        value['plan'] = plan
        value['plan_id'] = plan_row['plan_id']
        value['cursor'] = plan_row['next_index']
        value['next_frame'] = plan_row['next_frame']
        value['chain_hash'] = plan_row['chain_hash']
        value['manifest'] = json.loads(plan_row['manifest']) if plan_row['manifest'] is not None else None
        if plan_row['manifest'] is not None and digest(plan_row['manifest']) != plan_row['manifest_hash']:
            raise ValueError('Manifest digest mismatch')
        chain, cursor, frame = value['plan_id'], 0, 0
        for row in db.execute('SELECT * FROM asr_chunks WHERE plan_id=? ORDER BY chunk_index', (value['plan_id'],)):
            receipt = json.loads(row['receipt'])
            window = receipt['window']
            if digest(row['raw']) != row['raw_hash'] or digest(row['receipt']) != row['receipt_hash']:
                raise ValueError('Actual raw/receipt bytes mismatch')
            if receipt['plan_id'] != value['plan_id'] or receipt['raw_hash'] != row['raw_hash'] or receipt['raw_len'] != len(row['raw']):
                raise ValueError('Raw receipt binding differs')
            if row['accepted']:
                if row['chunk_index'] != cursor or window['start_frame'] != frame or receipt['previous_chain_hash'] != chain:
                    raise ValueError('Non-contiguous accepted prefix')
                expected_end = min(frame + plan['chunk_frames'], plan['total_frames'])
                typed_window = {'index': cursor, 'start_frame': frame, 'end_frame': expected_end}
                expected = digest(encode([value['plan_id'], typed_window, chain, row['raw_hash'], len(row['raw'])]))
                if window != typed_window or receipt['chain_hash'] != expected:
                    raise ValueError('Actual chunk chain/window mismatch')
                chain, cursor, frame = expected, cursor + 1, expected_end
            value['chunks'].append({'index': row['chunk_index'], 'accepted': bool(row['accepted']),
                'raw': row['raw'], 'receipt_bytes': row['receipt'], 'receipt': receipt,
                'raw_hash': row['raw_hash'], 'receipt_hash': row['receipt_hash']})
        if (cursor, frame, chain) != (value['cursor'], value['next_frame'], value['chain_hash']):
            raise ValueError('Durable cursor is not the verified complete chain')
        for row in db.execute('SELECT record,record_hash,output_path,state FROM native_stages WHERE request_id=?', (request_id,)):
            if digest(row['record']) != row['record_hash']:
                raise ValueError('Native stage checksum mismatch')
            record = json.loads(row['record'])
            if record['state'] != row['state'] or record['output_path'] != row['output_path']:
                raise ValueError('Native stage projection mismatch')
            value['stages'].append(record)
        for row in db.execute('SELECT binding,binding_hash FROM native_execution_processes WHERE request_id=?', (request_id,)):
            if digest(row['binding']) != row['binding_hash']:
                raise ValueError('Actual process binding checksum mismatch')
            value['bindings'].append(json.loads(row['binding']))
        return value


def public_snapshot(snapshot):
    value = {key: value for key, value in snapshot.items() if key != 'chunks'}
    if value.get('job') is not None:
        value['job'] = dict(value['job'])
        value['job']['failure'] = decoded_job_failure(value['job']['failure'])
    value['chunks'] = [{key: value for key, value in row.items()
                        if key not in ('raw', 'receipt_bytes')} for row in snapshot['chunks']]
    return value


def stopped(snapshot):
    if not snapshot['stages']:
        raise ValueError('No actual native stage')
    for stage in snapshot['stages']:
        if stage['state'] != 'stopped' or stage.get('stop', {}).get('key') != stage['key']:
            raise ValueError('Native resource stop receipt missing or mismatched')


def prefix_unchanged(before, after):
    current = {row['index']: row for row in after['chunks']}
    for old in before['chunks']:
        row = current.get(old['index'])
        if row is None or any(row[key] != old[key] for key in ('raw', 'receipt_bytes', 'raw_hash', 'receipt_hash')):
            raise ValueError('Existing exact raw/receipt bytes or provenance changed')


def verify_resume_generations(closed, final):
    """Saved-but-not-accepted raw retains its old execution as well."""
    prefix_unchanged(closed, final)
    saved = {row['index'] for row in closed['chunks']}
    added = {row['index'] for row in final['chunks']} - saved
    for row in final['chunks']:
        if row['index'] in added and row['receipt']['execution']['generation'] <= closed['job']['generation']:
            raise ValueError('New missing chunk lacks new execution generation')
    return added


def close_trigger(snapshot):
    plan = snapshot.get('plan')
    if not plan:
        return False
    count = (plan['total_frames'] + plan['chunk_frames'] - 1) // plan['chunk_frames']
    job = snapshot['job']
    return (job['state'] == 'active' and job['stage'] == 'asr' and snapshot['manifest'] is None
            and 2 <= snapshot['cursor'] < count
            and any(row['index'] == 1 and row['accepted'] for row in snapshot['chunks']))


def windows_comparison_path(value):
    """Compare only normal drive/UNC namespaces, after filesystem resolution.

    Rust canonicalize may return extended paths while pathlib keeps ordinary
    roots ordinary. Strip only equivalent drive/UNC prefixes, never arbitrary
    device namespaces. PureWindowsPath supplies case-insensitive component
    comparison; string-prefix checks would admit e.g. jobs-other.
    """
    text = str(value).replace('/', '\\')
    if text[:8].casefold() == '\\\\?\\unc\\':
        text = '\\\\' + text[8:]
    elif text.startswith('\\\\?\\'):
        text = text[4:]
        if len(text) < 3 or not text[0].isascii() or not text[0].isalpha() or text[1:3] != ':\\':
            raise ValueError('Unsupported native output path namespace')
    if text.startswith('\\\\.\\'):
        raise ValueError('Unsupported native output path namespace')
    path = PureWindowsPath(ntpath.normpath(text))
    if not path.is_absolute():
        raise ValueError('Absolute native output path required')
    return path


def resolved_owned_path(path, root):
    # Resolve first: prefix normalization must not conceal directory junctions
    # or symlink targets that actually escape the owned filesystem tree.
    actual = Path(path).resolve(strict=True)
    owned = Path(root).resolve(strict=True)
    compared = windows_comparison_path(actual) if os.name == 'nt' else actual
    owned_compared = windows_comparison_path(owned) if os.name == 'nt' else owned
    if not compared.is_relative_to(owned_compared):
        raise ValueError('Published final outside the owned native output root')
    return actual


def verify_published_prefix(snapshot, job_root):
    for row in snapshot['chunks']:
        execution = row['receipt']['execution']
        matches = [stage for stage in snapshot['stages'] if stage['key'] == execution]
        if len(matches) != 1:
            raise ValueError('Raw source execution was not the actual native stage')
        directory = resolved_owned_path(Path(matches[0]['output_path']).parent, job_root)
        final = resolved_owned_path(directory / f"chunk-{row['index']:06d}.json", directory)
        if final.read_bytes() != row['raw']:
            raise ValueError('Actual complete published final differs from immutable DB raw')


def prior_actors_exited(run):
    if run.resolve() != PRIOR_RUN.resolve():
        raise ValueError('Only the currently owned fresh 4h run can release this resource gate')
    submission = json.loads((run / 'submission.json').read_text(encoding='utf-8-sig'))
    if submission['queue_submit']['command']['audio_pcm']['request']['idempotency_key'] != PRIOR_UUID:
        raise ValueError('Prior resource owner UUID changed')
    events = []
    with (run / 'observations.jsonl').open(encoding='utf-8') as stream:
        for line in stream:
            try:
                events.append(json.loads(line))
            except json.JSONDecodeError:
                continue
    if not any(e.get('kind') == 'monitor_end' for e in events):
        raise RuntimeError('Four-hour owner has not reached a terminal observation')
    parents = [e for e in events if e.get('kind') == 'headless_graceful_exit']
    runners = [e for e in events if e.get('kind') == 'final_bound_runner_exit']
    if not parents or not parents[-1].get('reader_joined') or not parents[-1].get('same_handle_exit_confirmed') or not runners:
        raise RuntimeError('Four-hour actors have no recorded actual exit/join')
    if not all(e.get('exited') is True for e in runners):
        raise RuntimeError('A prior bound runner lacks real HANDLE exit')
    for event in [parents[-1], *runners]:
        try:
            handle = ProcessHandle(event['pid'], event.get('start_token'))
        except OSError as error:
            if getattr(error, 'winerror', None) != 87:
                raise
        else:
            try:
                if not handle.dead():
                    raise RuntimeError('Prior process still live; no second model permitted')
            finally:
                handle.close()


def require_available_memory(minimum_gib=3.5):
    class MemoryStatus(C.Structure):
        _fields_ = [('length', W.DWORD), ('load', W.DWORD)] + [
            (name, C.c_ulonglong) for name in ('total_physical', 'available_physical',
            'total_pagefile', 'available_pagefile', 'total_virtual', 'available_virtual', 'extended')]
    value = MemoryStatus()
    value.length = C.sizeof(value)
    library = C.WinDLL('kernel32', use_last_error=True)
    if not library.GlobalMemoryStatusEx(C.byref(value)):
        raise C.WinError(C.get_last_error())
    # 2026-10-18: the user approved a 3.5 GiB floor for this host validation.
    # Historical frozen scripts/attempts retain their original resource gate.
    if value.available_physical < minimum_gib * 1024 ** 3:
        raise RuntimeError(f'Less than {minimum_gib:g} GiB free; preserve existing tasks and wait for a resource window')
    return value.available_physical


def resume_original_job(client, closed, db, request_id, output, observe, report, save):
    """Shared original-UUID CAS/resume/polling; never submit a new request."""
    prior = client.rpc({'queue_get': {'request_id': request_id}})
    if (prior['request_id'] != request_id or prior['state'] != 'needs_manual'
            or prior['generation'] != closed['job']['generation']
            or prior['revision'] != closed['job']['revision'] or prior['cancel_requested']
            or 'resume' not in prior['allowed_actions']):
        raise ValueError('Shared queue did not authorize original UUID Resume')
    resume_command = {'queue_resume': {'request_id': request_id, 'expected_revision': prior['revision']}}
    report['resume_requested'] = True
    resume_ack = client.rpc(resume_command)
    if resume_ack['request_id'] != request_id or resume_ack['generation'] <= closed['job']['generation']:
        raise ValueError('Resume ACK does not belong to the original UUID/new generation')
    report['same_uuid_resume'] = True
    immutable_json(output / 'resume-ack.json', {'command': resume_command, 'ack': resume_ack})
    deadline = time.monotonic() + 600
    while True:
        job = client.rpc({'queue_get': {'request_id': request_id}})
        current = inspect_db(db, request_id)
        observe(current)
        prefix_unchanged(closed, current)
        report.update(job=job, accepted=current.get('cursor', 0))
        save()
        if job['state'] in TERMINAL:
            break
        if time.monotonic() > deadline:
            raise TimeoutError('Resume did not reach a real terminal result; no retry')
        time.sleep(0.1)
    if job['state'] != 'completed' or job['failure'] is not None:
        raise ValueError('Actual resumed ASR/grouping did not complete')
    return job


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run-real', action='store_true', help='Explicitly authorize this single new real inference test')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--after-four-hour-run', type=Path, required=True)
    args = parser.parse_args()
    if not args.run_real:
        parser.error('Preparation only unless --run-real is explicitly supplied')
    output = args.output.resolve()
    if not output.is_relative_to(ROOT / 'target/windows-shutdown-asr-recovery') or output.exists():
        parser.error('Fresh owned target/windows-shutdown-asr-recovery output required')
    prior_actors_exited(args.after_four_hour_run.resolve())
    free_before = require_available_memory()
    provenance = headless_provenance()
    exe = EXE_PATH
    pcm = ROOT / 'target/course-test-media-20261018/math2302-natural-95s.wav'
    model = Path(r'C:/Users/1/.cache/whisper/small.pt')
    if [file_hash(path) for path in (exe, pcm, model)] != [EXE_SHA, PCM_SHA, MODEL_SHA]:
        raise ValueError('Explicit fixed binary/PCM/model identity changed')
    with wave.open(str(pcm)) as audio:
        if (audio.getnframes(), audio.getframerate(), audio.getnchannels(), audio.getsampwidth()) != (1520000, 16000, 1, 2):
            raise ValueError('Expected original natural 95s PCM16 mono')
    output.mkdir(parents=True)
    request_id = uuid7()
    report = {'status': 'started', 'request_id': request_id, 'real_model_test': True,
        'precise_next_start_or_inflight_claimed': False, 'same_uuid_resume': False,
        'semantic_fixture_quality_claimed': False, 'gui_or_android_acceptance': False,
        'free_physical_bytes_before_start': free_before, 'headless_provenance': provenance,
        'driver_sha256': file_hash(Path(__file__)),
        'observer_status_helper_sha256': file_hash(Path(__file__).with_name('observer_status.py')),
        'errors': []}
    log_file = (output / 'observations.jsonl').open('x', encoding='utf-8', buffering=1)
    def log(kind, value):
        try:
            log_file.write(json.dumps({'utc': time.time(), 'kind': kind, 'value': value}) + '\n')
        except OSError:
            pass  # optional observer IO must not terminate healthy inference
    def save():
        publish_status(output / 'status.json', report)
    fixture, client, handles = None, None, {}
    def observe(snapshot):
        for binding in snapshot['bindings']:
            if binding['coordinator']['pid'] != client.child.pid:
                continue
            runner = binding['runner']
            key = (runner['pid'], runner['start_token'])
            if key not in handles:
                handles[key] = ProcessHandle(*key)
    def end_client():
        nonlocal client
        exit_proof = client.close_and_wait()
        client.handle.close()
        client = None
        for (pid, token), handle in handles.items():
            announced = time.monotonic()
            while not handle.dead():
                time.sleep(0.05)
                if time.monotonic() - announced > 30:
                    log('still_waiting_for_actual_runner_exit', {'pid': pid, 'start_token': token})
                    announced = time.monotonic()
        report.setdefault('actual_parent_exits', []).append(exit_proof)
        return exit_proof
    try:
        fixture = GroupingFixture()
        config = output / 'service-fixture.json'
        immutable_json(config, fixture.config())
        db = output / 'state.sqlite'
        submit = {'queue_submit': {'command': {'audio_pcm': {'request': {'idempotency_key': request_id,
            'pcm_path': str(pcm), 'language': 'en'}, 'config': {
            'executable': r'C:/Users/1/AppData/Local/Programs/Python/Python312/Scripts/whisper.exe',
            'ffmpeg': r'C:/Users/1/AppData/Local/Programs/ffmpeg/bin/ffmpeg.exe',
            'ffprobe_path': r'C:/Users/1/AppData/Local/Programs/ffmpeg/bin/ffprobe.exe',
            'model_dir': str(model.parent), 'model': 'small', 'job_root': str(output / 'jobs')}}},
            'now_ms': int(time.time() * 1000)}}
        immutable_json(output / 'submission-before-send.json', submit)
        env = dict(os.environ, LINEWISE_SHUTDOWN_FIXTURE_KEY='explicit-local-fixture-not-a-user-secret')
        command = [str(exe), '--db', str(db), '--config', str(config)]
        client = RpcClient(command, output, env, log)
        client.rpc(submit)
        deadline = time.monotonic() + 600
        next_projection = 0
        while True:
            job = client.rpc({'queue_get': {'request_id': request_id}})
            snapshot = inspect_db(db, request_id)
            observe(snapshot)
            if time.monotonic() >= next_projection:
                report.update(phase='awaiting_unfinished_asr_close_boundary', job=job,
                              accepted=snapshot.get('cursor', 0))
                save()
                next_projection = time.monotonic() + 1
            if close_trigger(snapshot):
                verify_published_prefix(snapshot, output / 'jobs')
                immutable_json(output / 'before-close.json', public_snapshot(snapshot))
                break
            if job['state'] in TERMINAL:
                if job['state'] == 'completed':
                    raise NotCovered('Natural ASR completed before the unfinished-ASR close boundary')
                raise ValueError('Actual ASR failed before close coverage: ' + json.dumps(job))
            if time.monotonic() > deadline:
                raise TimeoutError('Close scenario not reached; no new model retry')
            time.sleep(0.1)
        before_close = snapshot
        report['close_trigger'] = 'Actual accepted chunk-1 final; task still Active/asr and complete cursor below total'
        end_client()
        closed = inspect_db(db, request_id)
        stopped(closed)
        verify_published_prefix(closed, output / 'jobs')
        prefix_unchanged(before_close, closed)
        immutable_json(output / 'after-close.json', public_snapshot(closed))
        if closed['job']['state'] == 'completed':
            raise NotCovered('Natural completion won the close boundary; no unfinished original job to resume')
        if closed['job']['state'] != 'needs_manual' or closed['job']['cancel_requested']:
            raise ValueError('Ordinary close did not preserve a recoverable non-user-cancelled job')
        report['preserved_prefix_after_actual_exit'] = closed['cursor']
        report['preserved_raw_windows_after_actual_exit'] = len(closed['chunks'])
        client = RpcClient(command, output, env, log)
        reopened_parent_pid = client.child.pid
        job = resume_original_job(client, closed, db, request_id, output, observe, report, save)
        material = client.rpc({'material_id': job['result']['material_id']}, method='get_material')
        course = client.rpc({'course': {'material_id': job['result']['material_id']}})
        if (material is None or material['source_hash'] != PCM_SHA or material['material_id'] != job['result']['material_id']
                or course['material_id'] != material['material_id'] or course['reading_only']
                or not course['sentences'] or len(course['sentences']) != job['result']['sentence_count']):
            raise ValueError('Actual Material/Course result was not a timed ASR course')
        immutable_json(output / 'material-private.json', material)
        immutable_json(output / 'course-private.json', course)
        end_client()
        final = inspect_db(db, request_id)
        stopped(final)
        verify_published_prefix(final, output / 'jobs')
        prefix_unchanged(closed, final)
        count = (final['plan']['total_frames'] + final['plan']['chunk_frames'] - 1) // final['plan']['chunk_frames']
        manifest = final['manifest']
        if final['cursor'] != count or final['next_frame'] != 1520000 or manifest is None:
            raise ValueError('Complete contiguous raw journal/manifest missing')
        if (manifest['plan_id'], manifest['chunk_count'], manifest['total_frames'], manifest['chain_hash']) != (final['plan_id'], count, 1520000, final['chain_hash']):
            raise ValueError('Manifest differs from independently checked raw hash chain')
        if not fixture.calls or fixture.errors:
            raise ValueError('Explicit localhost semantic fixture not actually consumed')
        new_windows = verify_resume_generations(closed, final)
        new_actor_observed = any(binding['coordinator']['pid'] == reopened_parent_pid
            and (binding['runner']['pid'], binding['runner']['start_token']) in handles
            for binding in final['bindings'])
        if new_windows and not new_actor_observed:
            raise ValueError('New inference windows have no independently observed bound model actor')
        for stage in final['stages']:
            if stage['key']['generation'] > closed['job']['generation']:
                directory = Path(stage['output_path']).parent
                for index in {row['index'] for row in closed['chunks']}:
                    if (directory / f'chunk-{index:06d}.json').exists():
                        raise ValueError('New attempt published an already saved prefix chunk')
        immutable_json(output / 'final-database.json', public_snapshot(final))
        if any(file_hash(path) != expected for path, expected in [(exe, EXE_SHA), (pcm, PCM_SHA), (model, MODEL_SHA)]):
            raise ValueError('Original file identity changed')
        report.update(status='passed', actual_prefix_bytes_unchanged=True, final_chunk_count=count,
            complete_manifest_verified=True, semantic_fixture_calls=fixture.calls,
            remaining_inference_after_reopen_covered=bool(new_windows) and new_actor_observed,
            newly_inferred_window_indices=sorted(new_windows),
            no_repeated_prefix_scope='Same immutable raw/receipt bytes, old generation provenance, no new prefix final, pinned pull protocol; no independent next_start instrumentation')
    except NotCovered as error:
        report.update(status='not_covered', reason=str(error))
    except Exception as error:
        report['errors'].append(type(error).__name__ + ': ' + str(error))
        report['status'] = 'failed'
    finally:
        if client is not None:
            try:
                end_client()
            except Exception as error:
                report['errors'].append('Cleanup: ' + str(error))
                report['status'] = 'failed'
        for (pid, token), handle in handles.items():
            try:
                signalled = handle.dead()
            except OSError:
                signalled = None
                report['errors'].append('Runner wait is unknown: ' + str(pid))
            report.setdefault('actual_runner_exits', []).append({'pid': pid, 'start_token': token, 'same_handle_signalled': signalled})
            handle.close()
        if fixture is not None:
            fixture.close()
        report['resources_settled'] = client is None and all(
            row['same_handle_signalled'] is True for row in report.get('actual_runner_exits', []))
        if report['errors']:
            report['status'] = 'failed'
        report['terminal'] = report['resources_settled']
        report['exit_code'] = outcome_exit(report)
        immutable_json(output / 'result.json', report)
        log_file.close()
        print(json.dumps({'status': report['status'], 'request_id': request_id, 'errors': report['errors']}), flush=True)
    return report['exit_code']


if __name__ == '__main__':
    raise SystemExit(main())
