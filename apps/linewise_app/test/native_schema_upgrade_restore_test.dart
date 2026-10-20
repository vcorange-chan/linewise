// Explicit closed-private-fixture migration/restore acceptance. No model/provider.
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:flutter_test/flutter_test.dart';

const _nativeSource = 'a3d811a112dfac8f7b490e172397155a13b125f7';
const _oldHash =
    '4d29c9701206fee8ce8f8e2d4e6ea56f3f4b15121d720846527be2ed0a328703';
const _newHash =
    'd0ae44138e29cc6b0e73c467a45c4bcd62f4fcc611b513836f6581509ad2516c';
Map<String, dynamic> _map(dynamic v) => Map<String, dynamic>.from(v as Map);
Future<String> _sha(File f) async => '${await sha256.bind(f.openRead()).first}';
Future<void> _closed(File file) async {
  final wal = File('${file.path}-wal');
  expect(
    !await wal.exists() || await wal.length() == 0,
    true,
    reason: 'Only explicit closed fixtures with no pending WAL may be copied',
  );
}

const _sql = r'''
import sqlite3,json,hashlib,sys
from pathlib import Path
p=Path(sys.argv[1]);allowed=Path(sys.argv[2]).resolve()
c=sqlite3.connect(p.resolve().as_uri()+'?mode=ro&immutable=1',uri=True)
c.execute('PRAGMA query_only=ON')
assert c.execute('PRAGMA quick_check').fetchall()==[('ok',)]
def compact(v):return json.dumps(v,sort_keys=True,ensure_ascii=False,separators=(',',':'))
def val(v):return {'blob_hex':v.hex()} if isinstance(v,bytes) else v
business={}
for (name,) in c.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").fetchall():
 if name in ['processing_worker','sqlite_sequence']:continue
 columns=[r[1] for r in c.execute('PRAGMA table_info("'+name+'")')]
 rows=sorted(compact([val(v) for v in r]) for r in c.execute('SELECT * FROM "'+name+'"'))
 business[name]={'columns':columns,'rows':len(rows),'sha256':hashlib.sha256(compact(rows).encode()).hexdigest(),'per_row_sha256':[hashlib.sha256(r.encode()).hexdigest() for r in rows]}
raw=[]
for task,stored,b in c.execute('SELECT task_id,hash,bytes FROM raw_responses ORDER BY task_id'):
 assert hashlib.sha256(b).hexdigest()==stored
 raw.append({'task_id':task,'sha256':stored,'bytes':len(b)})
media=[]
for mid,blob in c.execute('SELECT material_id,json FROM material_media ORDER BY material_id'):
 value=json.loads(blob)
 for key in ['source_media_path','raw_audio_path','clean_audio_path']:
  if value.get(key) is None:continue
  f=Path(value[key]).resolve();assert f.is_relative_to(allowed) and f.is_file()
  with f.open('rb') as stream:digest=hashlib.file_digest(stream,'sha256').hexdigest()
  if key=='clean_audio_path':assert digest==value['rendered_sha256']
  media.append({'material_id':mid,'field':key,'path':str(f),'bytes':f.stat().st_size,'sha256':digest})
assert c.execute('SELECT count(*) FROM practice_events').fetchone()[0]>=2
assert c.execute('SELECT count(*) FROM learning_results').fetchone()[0]>=2
assert c.execute('SELECT count(*) FROM srs_records').fetchone()[0]>=1
assert c.execute('SELECT count(*) FROM course_revisions').fetchone()[0]>=1
assert c.execute('SELECT count(*) FROM processing_jobs WHERE state!="completed"').fetchone()[0]==0
out={'schema':c.execute('PRAGMA user_version').fetchone()[0],'business':business,'raw':raw,'media':media,'excluded_tables':['processing_worker','sqlite_sequence']}
c.close();print(json.dumps(out,ensure_ascii=False))
''';

Future<Map<String, dynamic>> _audit(
  String python,
  File db,
  String allowed,
) async {
  await _closed(db);
  final result = await Process.run(python, ['-c', _sql, db.path, allowed]);
  expect(result.exitCode, 0, reason: '${result.stderr}');
  return _map(jsonDecode(result.stdout as String));
}

Future<Map<String, dynamic>> _run(
  String executable,
  File db,
  File script,
  Directory proof,
  String phase,
) async {
  final result = await Process.run(executable, [
    '--db',
    db.path,
    '--script',
    script.path,
  ]);
  await File('${proof.path}/$phase.stdout')
      .writeAsString(result.stdout as String);
  await File('${proof.path}/$phase.stderr')
      .writeAsString(result.stderr as String);
  return {
    'actual_exit': result.exitCode,
    'stdout': result.stdout,
    'stderr': result.stderr,
  };
}

List<dynamic> _responses(Map<String, dynamic> result, int count) {
  expect(result['actual_exit'], 0, reason: '${result['stderr']}');
  final lines = (result['stdout'] as String).trim().split('\n');
  expect(lines, hasLength(count));
  return [
    for (final (index, line) in lines.indexed)
      (() {
        final row = _map(jsonDecode(line));
        expect(row['id'], index + 1);
        expect(row.containsKey('error'), false, reason: line);
        return row['result'];
      })(),
  ];
}

void main() {
  final env = Platform.environment;
  final old = env['LINEWISE_SCHEMA19_HEADLESS'];
  final newer = env['LINEWISE_SCHEMA20_HEADLESS'];
  final sourcePath = env['LINEWISE_SCHEMA19_SOURCE_DB'];
  final python = env['LINEWISE_CONTRACT_PYTHON'];
  final proofRoot = env['LINEWISE_SCHEMA_RESTORE_PROOF'];
  test(
    'real learned cloud schema19 upgrades20, old rejects, backup restores19 without redispatch',
    () async {
      expect(await _sha(File(old!)), _oldHash);
      expect(await _sha(File(newer!)), _newHash);
      final source = File(sourcePath!).absolute;
      expect(
        source.path.replaceAll('\\', '/'),
        contains(
          '/target/windows-visible-queue-cloud-d98-20261020-01/interop/learning-',
        ),
      );
      await _closed(source);
      final sourceBefore = await _sha(source);
      final proof = await Directory(proofRoot!).createTemp('schema-');
      final backup = await source.copy('${proof.path}/backup19.sqlite');
      final backupHash = await _sha(backup);
      expect(backupHash, sourceBefore);
      final allowedMedia = source.parent.parent.parent.path;
      final original = await _audit(python!, backup, allowedMedia);
      expect(original['schema'], 19);
      final materialRows = _map(_map(original['business'])['materials']);
      expect(materialRows['rows'], 2);
      expect(original['raw'], hasLength(6));
      expect(original['media'], hasLength(4));
      final sourceProof = _map(
        jsonDecode(
          await File('${source.parent.path}/proof.json').readAsString(),
        ),
      );
      final mids = [
        sourceProof['material_id'],
        sourceProof['revised_material_id'],
      ];
      final commands = <Map<String, dynamic>>[
        for (final mid in mids) ...[
          {
            'method': 'get_material',
            'params': {'material_id': mid},
          },
          {
            'method': 'workspace_command',
            'params': {
              'course': {'material_id': mid},
            },
          },
          {
            'method': 'workspace_command',
            'params': {
              'export': {'material_id': mid},
            },
          },
        ],
        {
          'method': 'workspace_command',
          'params': {
            'review_queue_summary': {
              'now_ms': 1792500000000 + 30 * 86400000,
              'utc_offset_minutes': 600,
            },
          },
        },
        {
          'method': 'workspace_command',
          'params': {'queue_snapshot': {}},
        },
      ];
      final script = File('${proof.path}/queries.jsonl');
      await script.writeAsString(
        '${commands.indexed.map((e) => jsonEncode({'jsonrpc': '2.0', 'id': e.$1 + 1, ...e.$2})).join('\n')}\n',
      );
      final baseline = await backup.copy('${proof.path}/baseline19.sqlite');
      final baselineRun = await _run(
        old,
        baseline,
        script,
        proof,
        'baseline19',
      );
      final expected = _responses(baselineRun, commands.length);
      expect(expected[0], isNotNull);
      expect(expected[3], isNotNull);
      final baselineAudit = await _audit(python, baseline, allowedMedia);
      expect(baselineAudit, original);
      final upgraded = await backup.copy('${proof.path}/upgraded20.sqlite');
      final upgradedRun = await _run(
        newer,
        upgraded,
        script,
        proof,
        'upgraded20',
      );
      expect(
        _responses(upgradedRun, commands.length),
        expected,
        reason: 'Whole public material/course/export/review/queue results unchanged',
      );
      final upgradedAudit = await _audit(python, upgraded, allowedMedia);
      expect(upgradedAudit['schema'], 20);
      for (final key in ['business', 'raw', 'media']) {
        expect(upgradedAudit[key], original[key], reason: key);
      }
      final beforeRefusal = await upgraded.readAsBytes();
      final refused = await _run(
        old,
        upgraded,
        script,
        proof,
        'old19-refuses20',
      );
      expect(refused['actual_exit'], isNot(0));
      expect(
        refused['stderr'],
        contains('database version newer than supported'),
      );
      expect((refused['stdout'] as String).trim(), isEmpty);
      expect(await upgraded.readAsBytes(), beforeRefusal);
      final refusedAudit = await _audit(python, upgraded, allowedMedia);
      expect(refusedAudit, upgradedAudit);
      final restored = await backup.copy('${proof.path}/restored19.sqlite');
      expect(await _sha(restored), backupHash);
      final restoredRun = await _run(
        old,
        restored,
        script,
        proof,
        'restored19',
      );
      expect(_responses(restoredRun, commands.length), expected);
      final restoredAudit = await _audit(python, restored, allowedMedia);
      expect(restoredAudit, original);
      expect(
        ByteData.sublistView(await restored.readAsBytes())
            .getUint32(60, Endian.big),
        19,
      );
      expect(await _sha(source), sourceBefore);
      expect(await _sha(backup), backupHash);
      await File('${proof.path}/proof.json').writeAsString(
        jsonEncode({
          'status': 'passed',
          'scope': 'Explicit learned real-cloud private clone only; no providers/models/GUI',
          'schema20_binary_source': _nativeSource,
          'not_current_integration_package': true,
          'old_headless': {'path': old, 'sha256': _oldHash},
          'new_headless': {'path': newer, 'sha256': _newHash},
          'source': source.path,
          'source_sha256_before_after': sourceBefore,
          'backup': backup.path,
          'backup_sha256_before_after': backupHash,
          'commands': commands,
          'baseline_public_responses': expected,
          'runs': {
            'baseline19': baselineRun,
            'upgrade20': upgradedRun,
            'old19_refuses20': refused,
            'restore19': restoredRun,
          },
          'baseline_audit': original,
          'upgraded_audit': upgradedAudit,
          'restored_audit': restoredAudit,
          'all_business_raw_media_unchanged': true,
          'no_redispatch': true,
          'no_in_place_downgrade': 'Restored from pre-upgrade copy; user_version never manually changed',
        }),
        flush: true,
      );
      // ignore: avoid_print
      print('SCHEMA_UPGRADE_RESTORE_PROOF|${proof.path}');
    },
    skip: [old, newer, sourcePath, python, proofRoot].any((v) => v == null)
        ? 'Explicit frozen schema19/schema20 binaries, closed learned fixture, Python and proof root required'
        : false,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
