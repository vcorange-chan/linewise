"""Explicit public-queue real-model observation. No production code changes."""
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import os
from pathlib import Path
import queue
import secrets
import sqlite3
import subprocess
import threading
import time
import uuid
import argparse
from observer_status import publish_status

ROOT = Path(__file__).resolve().parents[2]
parser = argparse.ArgumentParser()
parser.add_argument('--resume-run')
parser.add_argument('--headless')
parser.add_argument('--headless-sha', default='759923d728be0d3a3692355f5f90e91976b9b94ff355a39761868a959119e366')
parser.add_argument('--no-kill-probe', action='store_true', help='Fresh complete inference without the optional intentional two-chunk kill test')
ARGS = parser.parse_args()
if ARGS.no_kill_probe and ARGS.resume_run:
    parser.error('--no-kill-probe requires a fresh UUID/database, not --resume-run')
RUN = Path(ARGS.resume_run).resolve() if ARGS.resume_run else ROOT / 'target/windows-4h-asr-20261018' / time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())
if not RUN.is_relative_to(ROOT / 'target/windows-4h-asr-20261018'):
    raise RuntimeError('Unexpected observation directory')
RUN.mkdir(parents=True, exist_ok=bool(ARGS.resume_run))
EXE = Path(ARGS.headless).resolve() if ARGS.headless else ROOT / 'target/windows-native-current-03/linewise-headless.exe'
WAV = ROOT / 'target/course-test-media-20261018/math2302-repeated-4h.wav'
MODEL = Path('C:/Users/1/.cache/whisper/small.pt')
DB = RUN / 'state.sqlite'
LOG = (RUN / 'observations.jsonl').open('a' if ARGS.resume_run else 'x', encoding='utf-8', buffering=1)
K = C.WinDLL('kernel32', use_last_error=True)
P = C.WinDLL('psapi', use_last_error=True)
K.OpenProcess.argtypes = [W.DWORD, W.BOOL, W.DWORD]
K.OpenProcess.restype = W.HANDLE
K.CloseHandle.argtypes = [W.HANDLE]
K.WaitForSingleObject.argtypes = [W.HANDLE, W.DWORD]
K.WaitForSingleObject.restype = W.DWORD
K.GetProcessTimes.argtypes = [W.HANDLE] + [C.POINTER(W.FILETIME)] * 4
P.GetProcessMemoryInfo.argtypes = [W.HANDLE, C.c_void_p, W.DWORD]


class Memory(C.Structure):
    _fields_ = [('cb', W.DWORD), ('PageFaultCount', W.DWORD)] + [
        (name, C.c_size_t) for name in ('PeakWorkingSetSize', 'WorkingSetSize',
        'QuotaPeakPagedPoolUsage', 'QuotaPagedPoolUsage', 'QuotaPeakNonPagedPoolUsage',
        'QuotaNonPagedPoolUsage', 'PagefileUsage', 'PeakPagefileUsage', 'PrivateUsage')]


def now():
    return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())


def save(path, value):
    if path.name == 'status.json':
        return publish_status(path, value, on_failure=lambda error, pending:
            record('optional_status_publish_failed', error_type=type(error).__name__,
                   pending_observation=str(pending)))
    temporary = path.with_suffix(path.suffix + '.tmp')
    with temporary.open('w', encoding='utf-8', newline='\n') as out:
        json.dump(value, out, ensure_ascii=False, indent=2)
        out.flush()
        os.fsync(out.fileno())
    os.replace(temporary, path)


def record(kind, **fields):
    value = {'utc': now(), 'elapsed_seconds': round(time.monotonic() - START, 3),
             'kind': kind, **fields}
    LOG.write(json.dumps(value, ensure_ascii=False) + '\n')
    return value


def sha(path):
    with path.open('rb') as source:
        return hashlib.file_digest(source, 'sha256').hexdigest()


def ft(value):
    return value.dwLowDateTime + (value.dwHighDateTime << 32)


class ObservedProcess:
    def __init__(self, pid, role, expected_token=None):
        self.pid, self.role = pid, role
        self.handle = K.OpenProcess(0x0400 | 0x0010 | 0x100000, False, pid)
        if not self.handle:
            raise OSError(C.get_last_error(), 'Cannot observe exact process; not death proof')
        born, exited, kernel, user = (W.FILETIME() for _ in range(4))
        if not K.GetProcessTimes(self.handle, C.byref(born), C.byref(exited), C.byref(kernel), C.byref(user)):
            raise OSError(C.get_last_error(), 'Cannot obtain process creation token')
        self.token = 'filetime:' + format(ft(born), '016x')
        if expected_token is not None and self.token != expected_token:
            raise RuntimeError('Process birth token differs from durable native binding')
        record('process_handle_opened', pid=pid, role=role, start_token=self.token)

    def dead(self):
        result = K.WaitForSingleObject(self.handle, 0)
        if result not in (0, 258):
            raise OSError(C.get_last_error(), 'Process exit is unknown')
        return result == 0

    def sample(self):
        counters = Memory(); counters.cb = C.sizeof(counters)
        born, exited, kernel, user = (W.FILETIME() for _ in range(4))
        if self.dead():
            if not K.GetProcessTimes(self.handle, C.byref(born), C.byref(exited), C.byref(kernel), C.byref(user)):
                raise OSError(C.get_last_error(), 'Final CPU time unavailable')
            return {'pid': self.pid, 'role': self.role, 'exited': True,
                    'start_token': self.token, 'cpu_seconds': (ft(kernel) + ft(user)) / 10_000_000}
        if not P.GetProcessMemoryInfo(self.handle, C.byref(counters), C.sizeof(counters)):
            raise OSError(C.get_last_error(), 'Process memory unavailable')
        if not K.GetProcessTimes(self.handle, C.byref(born), C.byref(exited), C.byref(kernel), C.byref(user)):
            raise OSError(C.get_last_error(), 'Process CPU time unavailable')
        return {'pid': self.pid, 'role': self.role, 'start_token': self.token,
                'working_set_bytes': counters.WorkingSetSize,
                'private_bytes': counters.PrivateUsage,
                'peak_working_set_bytes': counters.PeakWorkingSetSize,
                'cpu_seconds': (ft(kernel) + ft(user)) / 10_000_000}


class Client:
    def __init__(self):
        self.errors = (RUN / ('headless-' + str(time.time_ns()) + '.stderr')).open('x', encoding='utf-8')
        self.child = subprocess.Popen([str(EXE), '--db', str(DB)], cwd=ROOT,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.errors,
            text=True, encoding='utf-8', bufsize=1)
        self.output = queue.Queue()
        self.serial = 0
        def read():
            try:
                for line in self.child.stdout:
                    self.output.put(json.loads(line))
            except BaseException as error:
                self.output.put(error)
            finally:
                self.output.put(None)
        self.reader = threading.Thread(target=read, name='headless-json-reader')
        self.reader.start()
        self.observed = ObservedProcess(self.child.pid, 'headless')

    def rpc(self, params, timeout=120):
        self.serial += 1
        message = {'jsonrpc': '2.0', 'id': self.serial, 'method': 'workspace_command', 'params': params}
        self.child.stdin.write(json.dumps(message) + '\n'); self.child.stdin.flush()
        reply = self.output.get(timeout=timeout)
        if not isinstance(reply, dict) or reply.get('id') != self.serial:
            raise RuntimeError('Headless RPC reader closed/failed or reply ID mismatch')
        record('public_rpc', request=params if 'queue_submit' not in params else {'queue_submit': '<saved exact command>'}, reply=reply)
        if 'error' in reply:
            raise RuntimeError('Public queue RPC rejected: ' + json.dumps(reply['error']))
        return reply['result']

    def kill_and_join(self):
        self.child.kill(); code = self.child.wait(timeout=30)
        self.reader.join(timeout=10)
        if self.reader.is_alive() or not self.observed.dead():
            raise RuntimeError('Headless actual exit/reader join not established')
        self.child.stdin.close(); self.errors.close()
        record('headless_killed_and_joined', pid=self.child.pid, exit_code=code,
               same_handle_exit_confirmed=True, reader_joined=True)

    def close_and_join(self):
        self.child.stdin.close()
        started = time.monotonic()
        while self.child.poll() is None:
            time.sleep(1)
            if time.monotonic() - started > 120:
                record('shutdown_waiting_for_actual_owner_exit', pid=self.child.pid)
                started = time.monotonic()
        self.reader.join()
        self.errors.close()
        record('headless_graceful_exit', pid=self.child.pid, exit_code=self.child.returncode,
               reader_joined=True, same_handle_exit_confirmed=self.observed.dead())


def database():
    if not DB.exists():
        return {'plan': None, 'chunks': [], 'bindings': [], 'stages': []}
    with sqlite3.connect(DB.as_uri() + '?mode=ro', uri=True, timeout=3) as connection:
        connection.row_factory = sqlite3.Row
        plan = connection.execute('SELECT plan_id,next_index,next_frame,revision,chain_hash FROM asr_plans WHERE request_id=?', (REQUEST_ID,)).fetchone()
        chunks = [] if not plan else [dict(row) for row in connection.execute(
            'SELECT chunk_index,receipt_hash,raw_hash,accepted,receipt FROM asr_chunks WHERE plan_id=? ORDER BY chunk_index', (plan['plan_id'],))]
        for chunk in chunks:
            chunk['receipt'] = json.loads(chunk['receipt'])
        bindings = [json.loads(row[0]) for row in connection.execute('SELECT binding FROM native_execution_processes WHERE request_id=?', (REQUEST_ID,))]
        stages = [dict(row) for row in connection.execute('SELECT stage_id,attempt,generation,state,revision,output_path FROM native_stages WHERE request_id=?', (REQUEST_ID,))]
        return {'plan': dict(plan) if plan else None, 'chunks': chunks, 'bindings': bindings, 'stages': stages}


START = time.monotonic()
REQUEST_ID = str(uuid.UUID(int=(int(time.time() * 1000) << 80) | (7 << 76) |
    (secrets.randbits(12) << 64) | (2 << 62) | secrets.randbits(62)))
request = {'queue_submit': {'command': {'audio_pcm': {'request': {
    'idempotency_key': REQUEST_ID, 'pcm_path': str(WAV), 'language': 'en'}, 'config': {
    'executable': 'C:/Users/1/AppData/Local/Programs/Python/Python312/Scripts/whisper.exe',
    'ffmpeg': 'C:/Users/1/AppData/Local/Programs/ffmpeg/bin/ffmpeg.exe',
    'ffprobe_path': 'C:/Users/1/AppData/Local/Programs/ffmpeg/bin/ffprobe.exe',
    'model_dir': str(MODEL.parent), 'model': 'small', 'job_root': str(RUN / 'jobs')}}},
    'now_ms': int(time.time() * 1000)}}
if ARGS.resume_run:
    request = json.loads((RUN / 'submission.json').read_text(encoding='utf-8-sig'))
    REQUEST_ID = request['queue_submit']['command']['audio_pcm']['request']['idempotency_key']
else:
    # UUID and exact request persist before opening a business process or sending.
    save(RUN / 'submission.json', request)
    save(RUN / 'control.json', {'cancel': False})
save(ROOT / 'target/windows-4h-asr-20261018/latest.json', {'run': str(RUN), 'request_id': REQUEST_ID, 'monitor_pid': os.getpid()})
client = None
observed_runners = {}
status = {'run': str(RUN), 'request_id': REQUEST_ID, 'status': 'preflight',
          'input_kind': 'repeated natural course, 14399.89975 seconds, 480 windows',
          'model': 'installed small.pt, actual CPU inference, fixed recipe threads=1',
          'scope': 'headless and bound Python process memory; not full GUI',
          'external_service': 'unconfigured; no HTTP/replay fixture', 'kill_resume': 'pending'}
try:
    assert sha(EXE) == ARGS.headless_sha
    assert sha(WAV) == 'b5e7ff795e42e802aca4e00f773f30b551e10abfd553af9dbff1dae345f09ffb'
    assert sha(MODEL) == '9ecf779972d90ba49c06d968637d720dd632c55bbf19d441fb42bf17a411e794'
    status['hashes_verified'] = True
    save(RUN / 'status.json', status)
    baseline = database() if ARGS.resume_run else None
    client = Client()
    if ARGS.resume_run:
        prior = client.rpc({'queue_get': {'request_id': REQUEST_ID}})
        if 'resume' not in prior.get('allowed_actions', []):
            raise RuntimeError('Original UUID does not authorize explicit resume')
        save(RUN / ('resume-source-' + str(time.time_ns()) + '.json'),
             {'headless': str(EXE), 'sha256': ARGS.headless_sha, 'before': baseline, 'prior_job': prior})
        client.rpc({'queue_resume': {'request_id': REQUEST_ID, 'expected_revision': prior['revision']}})
    else:
        client.rpc(request)
    killed = ARGS.no_kill_probe or bool(ARGS.resume_run and (RUN / 'recovery-first-new-accepted.json').exists())
    if killed:
        status['kill_resume'] = 'not_requested_fresh_complete_run' if ARGS.no_kill_probe else 'passed'
    prefix = None
    cancelled = False
    previous_cursor = -1
    while True:
        job = client.rpc({'queue_get': {'request_id': REQUEST_ID}}, timeout=30)
        db = database()
        cursor = db['plan']['next_index'] if db['plan'] else 0
        for binding in db['bindings']:
            if binding['coordinator']['pid'] != client.child.pid:
                continue
            runner = binding['runner']; token = runner['start_token']; key = (runner['pid'], token)
            if key not in observed_runners:
                # Old stopped domains were already observed before the kill.
                observed_runners[key] = ObservedProcess(runner['pid'], 'python', token)
        memory = [client.observed.sample()] + [process.sample() for process in observed_runners.values()]
        if baseline:
            current = {chunk['chunk_index']: chunk for chunk in db['chunks']}
            for original in baseline['chunks']:
                saved = current.get(original['chunk_index'])
                if saved is None or any(saved[field] != original[field] for field in ('receipt_hash', 'raw_hash', 'receipt')):
                    raise RuntimeError('Resume changed previously stored original chunk evidence')
        record('sample', job_state=job['state'], generation=job['generation'], cursor=db['plan'], memory=memory)
        if cursor != previous_cursor:
            record('accepted_cursor_changed', cursor=db['plan'])
            previous_cursor = cursor
        status.update(status='running', job=job, accepted_chunks=cursor,
            accepted_frame=db['plan']['next_frame'] if db['plan'] else 0,
            elapsed_seconds=round(time.monotonic() - START, 3), latest_memory=memory)
        if cursor:
            status['rough_remaining_seconds_from_observed_rate'] = round((time.monotonic() - START) / cursor * (480 - cursor))
        save(RUN / 'status.json', status)
        if not killed and cursor >= 2 and observed_runners and any(not p.dead() for p in observed_runners.values()):
            prefix = [dict(chunk) for chunk in db['chunks'] if chunk['accepted']]
            save(RUN / 'before-kill.json', db)
            client.kill_and_join()
            deadline = time.monotonic() + 30
            while not all(process.dead() for process in observed_runners.values()):
                if time.monotonic() > deadline:
                    raise RuntimeError('Bound Python did not actually exit after parent kill; resume forbidden')
                time.sleep(0.1)
            record('all_old_bound_python_handles_signalled', runners=[process.sample() for process in observed_runners.values()])
            save(RUN / 'after-kill.json', database())
            client = Client()
            old = client.rpc({'queue_get': {'request_id': REQUEST_ID}})
            if 'resume' not in old.get('allowed_actions', []):
                raise RuntimeError('Shared Rust does not authorize original UUID resume after verified death')
            client.rpc({'queue_resume': {'request_id': REQUEST_ID, 'expected_revision': old['revision']}})
            save(RUN / 'explicit-resume-ack.json', old)
            killed = True
            status['kill_resume'] = 'actual parent and bound Python exit verified; same UUID resume ACK'
            continue
        if killed and prefix:
            current = {chunk['chunk_index']: chunk for chunk in db['chunks']}
            for original in prefix:
                if current.get(original['chunk_index']) != original:
                    raise RuntimeError('Previously accepted chunk provenance or raw bytes changed')
            new = [chunk for chunk in db['chunks'] if chunk['accepted'] and chunk['receipt']['execution']['generation'] > prefix[-1]['receipt']['execution']['generation']]
            if new:
                if new[0]['chunk_index'] < len(prefix):
                    raise RuntimeError('New generation repeated an accepted prefix chunk')
                if status['kill_resume'] != 'passed':
                    save(RUN / 'recovery-first-new-accepted.json', {'prefix': prefix, 'first_new': new[0], 'stages': db['stages']})
                    status['kill_resume'] = 'passed'
                    record('recovery_verified', prefix_chunks=len(prefix), first_new_window=new[0]['receipt']['window'], old_prefix_unchanged=True)
        control = json.loads((RUN / 'control.json').read_text(encoding='utf-8-sig'))
        if control.get('cancel') and not cancelled and 'cancel' in job.get('allowed_actions', []):
            client.rpc({'queue_cancel': {'request_id': REQUEST_ID, 'expected_revision': job['revision']}})
            cancelled = True
        if job['state'] in ('completed', 'cancelled', 'needs_manual', 'awaiting_retry'):
            save(RUN / 'final-database-metadata.json', db)
            status['status'] = 'finished'
            status['all_asr_chunks_accepted'] = cursor == 480
            status['full_course_complete_claimed'] = False
            save(RUN / 'status.json', status)
            break
        time.sleep(5)
except BaseException as error:
    status.update(status='observation_failed', error_type=type(error).__name__, error=str(error))
    save(RUN / 'status.json', status)
    record('observation_failed', error_type=type(error).__name__, error=str(error))
finally:
    if client is not None and client.child.poll() is None:
        # EOF shutdown retains the owner until actual local processes stopped.
        client.close_and_join()
    for process in observed_runners.values():
        record('final_bound_runner_exit', **process.sample())
    record('monitor_end', status=status['status'])
    LOG.close()
print(json.dumps({'run': str(RUN), 'status': status['status']}), flush=True)
