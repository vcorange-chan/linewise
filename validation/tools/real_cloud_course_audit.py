"""Read-only closed-run evidence check; never changes tasks or sends requests."""
import hashlib
import json
from contextlib import closing
from pathlib import Path
import sqlite3
import sys


def audit(database):
    with closing(sqlite3.connect(database.resolve().as_uri() + '?mode=ro', uri=True)) as db:
        db.execute('PRAGMA query_only=ON')
        tables = ('materials', 'sentences', 'tasks', 'task_dispatch', 'checkpoints',
                  'raw_responses', 'dispatch_attempt_audit', 'sentence_analysis',
                  'translation_cache_local', 'processing_commands')
        digests, counts = {}, {}
        for table in tables:
            rows = db.execute(f'SELECT * FROM {table} ORDER BY 1, 2').fetchall()
            counts[table] = len(rows)
            canonical = json.dumps([
                [value.hex() if isinstance(value, bytes) else value for value in row]
                for row in rows], ensure_ascii=False, separators=(',', ':'))
            digests[table] = hashlib.sha256(canonical.encode()).hexdigest()
        raw = []
        for task_id, expected, data in db.execute('SELECT task_id,hash,bytes FROM raw_responses ORDER BY task_id'):
            actual = hashlib.sha256(data).hexdigest()
            if actual != expected:
                raise ValueError('Stored raw response hash differs')
            try:
                payload = json.loads(data)
                model = payload.get('model') if isinstance(payload, dict) else None
            except (ValueError, UnicodeDecodeError):
                model = None
            raw.append({'task_id': task_id, 'sha256': actual, 'bytes': len(data), 'model': model})
        jobs = []
        for request_id, state, stage, generation, data in db.execute(
                'SELECT request_id,state,stage,generation,command FROM processing_jobs ORDER BY enqueue_seq'):
            admitted = json.loads(data)
            payload = json.loads(bytes(admitted['payload']))
            binding = payload.get('file_speech')
            jobs.append({'request_id': request_id, 'state': state, 'stage': stage,
                         'generation': generation, 'file_speech': binding,
                         'service_identity': admitted['service_identity']})
        if len(jobs) != 2 or any(job['state'] != 'completed' for job in jobs):
            raise ValueError('Both import and preparation must be completed')
        binding = jobs[0]['file_speech']
        if (not binding or binding.get('kind') != 'cloud'
                or not all(value in binding.get('identity', '') for value in ('elevenlabs', 'scribe_v2'))):
            raise ValueError('Import did not persist the selected cloud provider/model identity')
        attempts = [json.loads(row[0]) for row in db.execute('SELECT json FROM dispatch_attempt_audit ORDER BY task_id,ordinal')]
        if any(item.get('attempt', 1) != 1 for item in attempts):
            raise ValueError('Unexpected repeated dispatch attempt')
        if not raw or counts['sentence_analysis'] == 0 or counts['translation_cache_local'] == 0:
            raise ValueError('Missing raw/analysis/translation evidence')
        combined = json.dumps(digests, sort_keys=True, separators=(',', ':')).encode()
        return {'business_digest': hashlib.sha256(combined).hexdigest(), 'table_digests': digests,
                'counts': counts, 'raw': raw, 'jobs': jobs, 'dispatch_audit': attempts,
                'read_only': True, 'scope': 'actual headless chain, not GUI or vendor quality'}


if __name__ == '__main__':
    result = audit(Path(sys.argv[1]))
    with Path(sys.argv[2]).open('x', encoding='utf-8') as output:
        json.dump(result, output, ensure_ascii=False, indent=2)
