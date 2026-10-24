// Actual candidate library protocol test; fixtures never leave 127.0.0.1.
// Opt in with LINEWISE_FFI_LIBRARY and LINEWISE_CONTRACT_PYTHON.
// Optional LINEWISE_HEADLESS_EXE adds an independent same-source RPC run.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _credential = 'LINEWISE_AUTO_CONTRACT_FIXTURE';
const _secret = 'synthetic-loopback-only';
const _requestId = '019a0000-0000-7000-8000-000000009001';
Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

abstract class _Entry {
  Future<dynamic> query(Map<String, dynamic> command);
  Future<void> close();
}

class _Ffi extends _Entry {
  static Future<_Ffi> open(String db, Map<String, dynamic> config) async {
    await native.openSession(dbPath: db);
    await native.configureServices(
      configJson: jsonEncode(config),
      secretsJson: jsonEncode({_credential: _secret}),
    );
    return _Ffi();
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async => jsonDecode(
    await native.workspaceCommand(commandJson: jsonEncode(command)),
  );
  @override
  Future<void> close() => native.closeSession();
}

class _Rpc extends _Entry {
  _Rpc(this.child) {
    child.stdout.transform(utf8.decoder).transform(const LineSplitter()).listen(
      (line) {
        try {
          final reply = _map(jsonDecode(line));
          final done = pending.remove(reply['id']);
          if (done == null) throw StateError('Unmatched RPC reply');
          if (reply['error'] != null) {
            done.completeError(StateError(jsonEncode(reply['error'])));
          } else {
            done.complete(reply['result']);
          }
        } catch (error, stack) {
          for (final done in pending.values) {
            done.completeError(error, stack);
          }
          pending.clear();
        }
      },
    );
    child.stderr.transform(utf8.decoder).listen(diagnostics.write);
    unawaited(
      child.exitCode.then((code) {
        for (final done in pending.values) {
          done.completeError(StateError('RPC exited $code: $diagnostics'));
        }
        pending.clear();
      }),
    );
  }
  final Process child;
  final pending = <int, Completer<dynamic>>{};
  final diagnostics = StringBuffer();
  int serial = 0;
  static Future<_Rpc> open(String executable, String db, String config) async =>
      _Rpc(
        await Process.start(
          executable,
          ['--db', db, '--config', config],
          environment: {_credential: _secret},
        ),
      );
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    final id = ++serial;
    final done = Completer<dynamic>();
    pending[id] = done;
    child.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': 'workspace_command',
        'params': command,
      }),
    );
    await child.stdin.flush();
    return done.future.timeout(const Duration(seconds: 20));
  }

  @override
  Future<void> close() async {
    await child.stdin.close();
    expect(
      await child.exitCode.timeout(const Duration(seconds: 20)),
      0,
      reason: diagnostics.toString(),
    );
    expect(pending, isEmpty);
  }
}

Future<File> _wave(Directory root) async {
  const frames = 16000 * 3;
  final data = ByteData(44 + frames * 2);
  void ascii(int offset, String value) {
    for (var i = 0; i < value.length; i++) {
      data.setUint8(offset + i, value.codeUnitAt(i));
    }
  }

  ascii(0, 'RIFF');
  data.setUint32(4, 36 + frames * 2, Endian.little);
  ascii(8, 'WAVEfmt ');
  data.setUint32(16, 16, Endian.little);
  data.setUint16(20, 1, Endian.little);
  data.setUint16(22, 1, Endian.little);
  data.setUint32(24, 16000, Endian.little);
  data.setUint32(28, 32000, Endian.little);
  data.setUint16(32, 2, Endian.little);
  data.setUint16(34, 16, Endian.little);
  ascii(36, 'data');
  data.setUint32(40, frames * 2, Endian.little);
  for (var i = 0; i < frames; i++) {
    data.setInt16(44 + i * 2, 1200, Endian.little);
  }
  return File('${root.path}/declared-three-seconds.wav')
      .writeAsBytes(data.buffer.asUint8List());
}

Future<Map<String, dynamic>> _completed(_Entry entry) async {
  final deadline = DateTime.now().add(const Duration(seconds: 40));
  while (true) {
    final job = _map(
      await entry.query({
        'queue_get': {'request_id': _requestId},
      }),
    );
    if (job['state'] == 'completed') return job;
    if (!['queued', 'active', 'restoring'].contains(job['state']) ||
        DateTime.now().isAfter(deadline)) {
      throw StateError('Automatic preparation did not complete: $job');
    }
    await Future<void>.delayed(const Duration(milliseconds: 15));
  }
}

Map<String, dynamic> _speechResponse() => {
  'language': 'english',
  'segments': [
    {'start': 0.0, 'end': 1.0, 'text': 'Um we can hear this.'},
    {'start': 1.2, 'end': 2.9, 'text': 'Second complete sentence.'},
  ],
  'words': [
    {'start': 0.10, 'end': 0.30, 'word': 'Um'},
    {'start': 0.45, 'end': 0.55, 'word': 'we'},
    {'start': 0.60, 'end': 0.70, 'word': 'can'},
    {'start': 0.75, 'end': 0.85, 'word': 'hear'},
    {'start': 0.90, 'end': 0.99, 'word': 'this.'},
    {'start': 1.25, 'end': 1.60, 'word': 'Second'},
    {'start': 1.70, 'end': 2.10, 'word': 'complete'},
    {'start': 2.20, 'end': 2.85, 'word': 'sentence.'},
  ],
};

Map<String, dynamic> _textResponse(Map<String, dynamic> input) {
  switch (input['operation']) {
    case 'group_fragments':
      return {
        'groups': [
          [0],
          [1],
        ],
      };
    case 'rewrite_sentence':
      final text = input['sentence']['raw_text'] as String;
      final start = text.startsWith('Um ') ? 3 : 0;
      return {
        'schema_version': 2,
        'ops': [
          if (start > 0)
            {
              'op': 'delete',
              'src_span': {'start': 0, 'end': 3},
              'new_text': null,
              'ts': null,
              'grounded': null,
              'reason': 'filler',
            },
          {
            'op': 'keep',
            'src_span': {'start': start, 'end': text.length},
            'new_text': null,
            'ts': null,
            'grounded': null,
            'reason': null,
          },
        ],
      };
    case 'verify_equivalence':
      return {'verdict': 'pass'};
    case 'translate':
      return {'translation': '译文：${input['text']}'};
    default:
      throw StateError('Unexpected operation: ${input['operation']}');
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final executable = Platform.environment['LINEWISE_HEADLESS_EXE'];
  test(
    'actual candidate auto-course: speech, cleanup, MT, WAV, SQLite and replay',
    () async {
      final parent = await Directory('build/native-automatic-course-contract')
          .absolute
          .create(recursive: true);
      final root = await parent.createTemp('actual-');
      final calls = <Map<String, dynamic>>[];
      final errors = <String>[];
      final outcomes = <String, dynamic>{};
      var phase = 'setup';
      final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      server.listen((request) async {
        try {
          expect(
            request.headers.value(HttpHeaders.authorizationHeader),
            'Bearer $_secret',
          );
          final body = await request.fold<List<int>>(
            [],
            (all, part) => all..addAll(part),
          );
          request.response.headers.contentType = ContentType.json;
          if (request.uri.path == '/audio/transcriptions') {
            final wire = latin1.decode(body);
            expect(
              request.headers.contentType?.mimeType,
              'multipart/form-data',
            );
            expect(wire, contains('whisper-1'));
            expect(wire, contains('verbose_json'));
            expect(wire, contains('RIFF'));
            calls.add({
              'phase': phase,
              'operation': 'file_asr',
              'bytes': body.length,
            });
            request.response.write(jsonEncode(_speechResponse()));
          } else {
            expect(request.uri.path, '/chat/completions');
            final wire = _map(jsonDecode(utf8.decode(body)));
            final input = _map(
              jsonDecode(wire['messages'][1]['content'] as String),
            );
            calls.add({
              'phase': phase,
              'operation': input['operation'],
              'model': wire['model'],
              'input': input,
            });
            expect(
              wire['model'],
              input['operation'] == 'verify_equivalence'
                  ? 'independent-verification-fixture'
                  : 'text-fixture',
            );
            request.response.write(
              jsonEncode({
                'choices': [
                  {
                    'finish_reason': 'stop',
                    'message': {'content': jsonEncode(_textResponse(input))},
                  },
                ],
              }),
            );
          }
          await request.response.close();
        } catch (error, stack) {
          errors.add('$error\n$stack');
          request.response.statusCode = 500;
          await request.response.close();
        }
      });
      final base = 'http://127.0.0.1:${server.port}';
      final config = <String, dynamic>{
        'profiles': [
          for (final kind in [
            'text-fixture',
            'independent-verification-fixture',
          ])
            {
              'id': kind,
              'endpoint': '$base/chat/completions',
              'model': kind,
              'credential_ref': _credential,
              'timeout_ms': 10000,
            },
        ],
        'routes': {
          'group_fragments': 'text-fixture',
          'rewrite_sentence': 'text-fixture',
          'translate': 'text-fixture',
          'verify_equivalence': 'independent-verification-fixture',
        },
        'speech': {
          'schema_version': 1,
          'profiles': [
            {
              'id': 'file',
              'provider_id': 'openai',
              'model': 'whisper-1',
              'endpoint': '$base/audio/transcriptions',
              'credential_refs': {'api_key': _credential},
              'options': {},
            },
          ],
          'routes': {
            'file_asr': {'kind': 'cloud', 'profile_id': 'file'},
            'dictation_asr': {'kind': 'disabled'},
          },
        },
      };
      final configFile = await File('${root.path}/services.json')
          .writeAsString(jsonEncode(config));
      final wav = await _wave(root);
      final evidence = <String, dynamic>{
        'dll': dll,
        'headless': executable,
        'outcomes': outcomes,
        'calls': calls,
        'fixture_errors': errors,
        'scope': 'Actual public FFI/RPC queue, SQLite and WAV IO with declared loopback model responses. No real provider, player, speech quality or device acceptance.',
      };
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        for (final transport in ['ffi', if (executable != null) 'headless']) {
          phase = transport;
          final db = '${root.path}/$transport.sqlite';
          Future<_Entry> open() => transport == 'ffi'
              ? _Ffi.open(db, config)
              : _Rpc.open(executable!, db, configFile.path);
          final command = <String, dynamic>{
            'queue_submit': {
              'command': {
                'audio_source': {
                  'request': {
                    'idempotency_key': _requestId,
                    'source_path': wav.path,
                    'language': 'en',
                    'preparation': {
                      'target_language': 'zh',
                      'translation_recipe': 'neighbor_context_v1',
                    },
                  },
                  'config': {
                    'executable': '',
                    'ffmpeg': '',
                    'ffprobe_path': '',
                    'model_dir': '',
                    'model': '',
                    'job_root': '${root.path}/$transport-jobs',
                  },
                },
              },
              'now_ms': 1700000000000,
            },
          };
          final start = calls.length;
          var entry = await open();
          var closed = false;
          try {
            await entry.query(command);
            var job = await _completed(entry);
            final progressObservations = <dynamic>[job['stage_progress']];
            final progressDeadline = DateTime.now().add(
              const Duration(seconds: 2),
            );
            while ((job['stage_progress'] as List).any(
              (row) => row['status'] != 'completed',
            )) {
              if (DateTime.now().isAfter(progressDeadline)) {
                throw StateError(
                  'Completed job has unsettled stage counts: $job',
                );
              }
              await Future<void>.delayed(const Duration(milliseconds: 10));
              job = _map(
                await entry.query({
                  'queue_get': {'request_id': _requestId},
                }),
              );
              progressObservations.add(job['stage_progress']);
            }
            final progress = {
              for (final row in job['stage_progress'] as List)
                row['stage']: _map(row),
            };
            for (final stage in [
              'asr',
              'cleanup',
              'translation',
              'verification',
              'media',
            ]) {
              expect(progress[stage]?['status'], 'completed');
              expect(progress[stage]?['completed'], progress[stage]?['total']);
            }
            expect(progress['asr']?['completed'], 3000);
            expect(progress['cleanup']?['completed'], 2);
            expect(progress['translation']?['completed'], 2);
            final material = job['result']['material_id'] as String;
            final course = _map(
              await entry.query({
                'course': {'material_id': material},
              }),
            );
            expect(course['sentences'], hasLength(2));
            final sentences = (course['sentences'] as List).map(_map).toList();
            expect(sentences[0]['raw_text'], 'Um we can hear this.');
            expect(sentences[0]['clean_text'], 'we can hear this.');
            expect(sentences[0]['translation'], '译文：we can hear this.');
            expect(sentences[1]['translation'], '译文：Second complete sentence.');
            expect(sentences[0]['start_ms'], 0);
            expect(sentences[0]['end_ms'], 1000);
            final view = _map(
              await entry.query({
                'playback': {
                  'material_id': material,
                  'intent': {'snapshot': {}},
                },
              }),
            );
            expect(view['audio_track'], 'clean');
            final completedCount = calls.length;
            final operations = calls
                .skip(start)
                .map((c) => c['operation'])
                .toList();
            expect(operations.where((o) => o == 'file_asr'), hasLength(1));
            for (final required in [
              'group_fragments',
              'rewrite_sentence',
              'verify_equivalence',
              'translate',
            ]) {
              expect(operations, contains(required));
            }
            await entry.query(command);
            expect(calls.length, completedCount);
            await entry.close();
            closed = true;
            phase = '$transport-reopened';
            entry = await open();
            closed = false;
            expect(
              await entry.query({
                'course': {'material_id': material},
              }),
              course,
            );
            expect(await entry.query(command), job);
            expect(
              calls.length,
              completedCount,
              reason: 'Cold reopen/replay must not dispatch',
            );
            outcomes[transport] = {
              'database': db,
              'job': job,
              'course': course,
              'playback': view,
              'requests': completedCount - start,
              'completion_progress_observations': progressObservations,
              'reopened_extra_requests': calls.length - completedCount,
            };
            await entry.close();
            closed = true;
          } finally {
            if (!closed) {
              await entry.close();
            }
          }
        }
        final inspected = await Process.run(python!, [
          '-c',
          r'''
import json,sys,pathlib,sqlite3,wave,hashlib,struct
out=[]
for item in json.loads(sys.argv[1]):
 p=pathlib.Path(item['database']); d=sqlite3.connect(p.resolve().as_uri()+'?mode=ro',uri=True)
 assert d.execute('pragma integrity_check').fetchone()[0]=='ok'
 rows=d.execute('select json from material_media').fetchall(); assert len(rows)==1
 media=json.loads(rows[0][0]); files={}
 for key in ['raw_audio_path','clean_audio_path']:
  f=pathlib.Path(media[key]); blob=f.read_bytes()
  with wave.open(str(f),'rb') as w:
   info=dict(frames=w.getnframes(),rate=w.getframerate(),channels=w.getnchannels(),width=w.getsampwidth()); samples=w.readframes(w.getnframes())
  assert info==dict(frames=48000,rate=16000,channels=1,width=2),info
  files[key]=dict(path=str(f),wav=info,sha256=hashlib.sha256(blob).hexdigest(),samples=list(struct.unpack('<48000h',samples)))
 raw=files['raw_audio_path']['samples']; clean=files['clean_audio_path']['samples']
 assert all(v==1200 for v in raw)
 assert any(v==0 for v in clean) and any(v==1200 for v in clean)
 assert all(0<=v<=1200 for v in clean)
 spans=media['contract']['mute_spans']['spans']
 for span in spans:
  start=(span['start_ms']*16000+999)//1000; end=(span['end_ms']*16000+999)//1000
  assert all(v==0 for v in clean[start:end])
 for frame,value in enumerate(clean):
  if all(frame<max(0,(s['start_ms']-50)*16) or frame>=(s['end_ms']+50)*16 for s in spans):
   assert value==raw[frame]
 assert files['clean_audio_path']['sha256']==media['rendered_sha256']
 assert media['contract']['source_pcm_samples']==media['contract']['rendered_pcm_samples']==48000
 assert len(media['contract']['mute_spans']['spans'])>0
 analyses=[json.loads(r[0]) for r in d.execute('select json from sentence_analysis')]; assert len(analyses)==2
 assert all(a['target_language']=='zh' and a['translation_source_hash'] for a in analyses)
 raw_rows=d.execute('select hash,bytes from raw_responses').fetchall(); assert len(raw_rows)>=5
 for digest,blob in raw_rows: assert hashlib.sha256(blob).hexdigest()==digest
 for key in files: del files[key]['samples']
 counts={t:d.execute('select count(*) from '+t).fetchone()[0] for t in ['materials','sentences','sentence_analysis','material_media','raw_responses','tasks']}
 assert counts['materials']==counts['material_media']==1 and counts['sentences']==2
 out.append(dict(database=str(p),media=media,files=files,counts=counts,analyses=analyses));d.close()
print(json.dumps(out))
''',
          jsonEncode(outcomes.values.toList()),
        ]);
        expect(inspected.exitCode, 0, reason: '${inspected.stderr}');
        evidence['independent_sqlite_and_wav_oracle'] = jsonDecode(
          inspected.stdout as String,
        );
        if (outcomes.length == 2) {
          expect(outcomes['ffi']['course'], outcomes['headless']['course']);
          final left = calls
              .where((c) => c['phase'] == 'ffi')
              .map((c) => c['input'] ?? c['operation'])
              .toList();
          final right = calls
              .where((c) => c['phase'] == 'headless')
              .map((c) => c['input'] ?? c['operation'])
              .toList();
          expect(right, left);
        }
        expect(errors, isEmpty);
        evidence['status'] = 'passed';
      } catch (error, stack) {
        evidence['status'] = 'failed';
        evidence['error'] = '$error';
        evidence['stack'] = '$stack';
        rethrow;
      } finally {
        await native.closeSession();
        RustLib.dispose();
        await server.close(force: true);
        await File(
          '${root.path}/evidence.json',
        ).writeAsString(const JsonEncoder.withIndent('  ').convert(evidence));
        // ignore: avoid_print
        print('AUTOMATIC_COURSE_CONTRACT_PROOF|${root.path}');
      }
    },
    skip: dll == null || python == null
        ? 'Set fixed candidate LINEWISE_FFI_LIBRARY and oracle LINEWISE_CONTRACT_PYTHON'
        : false,
    timeout: const Timeout(Duration(minutes: 3)),
  );
}
