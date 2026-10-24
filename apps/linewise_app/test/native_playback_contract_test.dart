import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _credential = 'LINEWISE_PLAYBACK_CONTRACT_FIXTURE';
const _secret = 'synthetic-loopback-only';
const _now = 1700000000000;
String _id(int n) => '019a0000-0000-7000-8000-${n.toString().padLeft(12, '0')}';
Map<String, dynamic> _map(dynamic v) => Map<String, dynamic>.from(v as Map);

/// Test transport only: all state transitions remain public Rust commands.
abstract class _Entry {
  Future<dynamic> query(Map<String, dynamic> command);
  Future<dynamic> attach(Map<String, dynamic> request, int now);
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
  Future<dynamic> attach(Map<String, dynamic> request, int now) async =>
      jsonDecode(
        await native.attachAudio(
          requestJson: jsonEncode(request),
          nowMs: PlatformInt64Util.from(now),
        ),
      );
  @override
  Future<void> close() => native.closeSession();
}

class _RpcError implements Exception {
  _RpcError(this.response);
  final Map<String, dynamic> response;
}

class _Rpc extends _Entry {
  _Rpc(this.child) {
    child.stdout.transform(utf8.decoder).transform(const LineSplitter()).listen(
      (line) {
        final value = _map(jsonDecode(line));
        final done = pending.remove(value['id']);
        if (done == null) throw StateError('Unmatched RPC response: $line');
        done.complete(value);
      },
    );
    child.stderr.transform(utf8.decoder).listen(diagnostics.write);
  }
  final Process child;
  final pending = <int, Completer<Map<String, dynamic>>>{};
  final diagnostics = StringBuffer();
  int serial = 0;
  static Future<_Rpc> open(String executable, String db, File config) async =>
      _Rpc(
        await Process.start(
          executable,
          ['--db', db, '--config', config.path],
          environment: {_credential: _secret},
        ),
      );
  Future<dynamic> call(String method, dynamic params) async {
    final id = ++serial;
    final done = Completer<Map<String, dynamic>>();
    pending[id] = done;
    child.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': method,
        'params': params,
      }),
    );
    await child.stdin.flush();
    final reply = await done.future.timeout(const Duration(seconds: 15));
    if (reply['error'] != null) throw _RpcError(_map(reply['error']));
    return reply['result'];
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) =>
      call('workspace_command', command);
  @override
  Future<dynamic> attach(Map<String, dynamic> request, int now) =>
      call('attach_audio', request); // Legacy RPC supplies its actual wall clock.
  @override
  Future<void> close() async {
    await child.stdin.close();
    expect(
      await child.exitCode.timeout(const Duration(seconds: 15)),
      0,
      reason: diagnostics.toString(),
    );
    expect(pending, isEmpty);
  }
}

Future<Map<String, dynamic>> _completed(_Entry entry, String id) async {
  final deadline = DateTime.now().add(const Duration(seconds: 15));
  while (true) {
    final job = _map(
      await entry.query({
        'queue_get': {'request_id': id},
      }),
    );
    if (job['state'] == 'completed') return job;
    if (!['queued', 'active', 'restoring'].contains(job['state']) ||
        DateTime.now().isAfter(deadline)) {
      throw StateError('Import did not complete: $job');
    }
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}

Future<File> _pcm(Directory root) async {
  const size = 16000 * 2 * 2;
  final bytes = ByteData(44 + size);
  void text(int start, String value) {
    for (var i = 0; i < value.length; i++) {
      bytes.setUint8(start + i, value.codeUnitAt(i));
    }
  }

  text(0, 'RIFF');
  bytes.setUint32(4, 36 + size, Endian.little);
  text(8, 'WAVEfmt ');
  bytes.setUint32(16, 16, Endian.little);
  bytes.setUint16(20, 1, Endian.little);
  bytes.setUint16(22, 1, Endian.little);
  bytes.setUint32(24, 16000, Endian.little);
  bytes.setUint32(28, 32000, Endian.little);
  bytes.setUint16(32, 2, Endian.little);
  bytes.setUint16(34, 16, Endian.little);
  text(36, 'data');
  bytes.setUint32(40, size, Endian.little);
  return File('${root.path}/two-seconds-silent.wav')
      .writeAsBytes(bytes.buffer.asUint8List());
}

/// Keep exact tokens/paths in evidence. Compare only their validated roles:
/// generation is a process-local opaque domain, output directories are unique.
List<dynamic> _comparableViews(
  List<dynamic> source,
  Map<String, dynamic> assets,
) {
  final generations = <int, int>{};
  return source.map((item) {
    final view = _map(item['view']);
    final generation = view['generation'] as int;
    expect(generation, greaterThan(0));
    final path = view['audio_path'];
    expect(path, assets['${view['audio_track']}_audio_path']);
    return {
      'label': item['label'],
      'view': {
        ...view,
        'generation': generations.putIfAbsent(
          generation,
          () => generations.length + 1,
        ),
        'audio_path': 'actual-${view['audio_track']}-file-verified-by-sha256',
      },
    };
  }).toList();
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final executable = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final skip = dll == null || executable == null || python == null
      ? 'Set fixed candidate DLL, same-source headless and Python for real contracts'
      : false;
  test(
    'actual media: independent FFI/RPC playback, current EOF, AB, mode and reopen',
    () async {
      final parent = await Directory('build/native-playback-contract').absolute
          .create(recursive: true);
      final root = await parent.createTemp('actual-');
      final receipts = <Map<String, dynamic>>[];
      final fixtureErrors = <String>[];
      String phase = '';
      final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      server.listen((request) async {
        try {
          final wire = _map(
            jsonDecode(await utf8.decoder.bind(request).join()),
          );
          final input = _map(
            jsonDecode(wire['messages'][1]['content'] as String),
          );
          expect(input['operation'], 'group_fragments');
          receipts.add({'phase': phase, 'input': input});
          request.response.headers.contentType = ContentType.json;
          request.response.write(
            jsonEncode({
              'choices': [
                {
                  'finish_reason': 'stop',
                  'message': {
                    'content': jsonEncode({
                      'groups': [
                        [0],
                        [1],
                      ],
                    }),
                  },
                },
              ],
            }),
          );
          await request.response.close();
        } catch (error, stack) {
          fixtureErrors.add('$error\n$stack');
          request.response.statusCode = 500;
          await request.response.close();
        }
      });
      final config = {
        'profiles': [
          {
            'id': 'playback-contract-fixture',
            'endpoint': 'http://127.0.0.1:${server.port}/chat/completions',
            'model': 'explicit-grouping-protocol-fixture',
            'credential_ref': _credential,
            'timeout_ms': 10000,
          },
        ],
        'routes': {'group_fragments': 'playback-contract-fixture'},
      };
      final configFile = await File('${root.path}/services.json')
          .writeAsString(jsonEncode(config));
      final pcm = await _pcm(root);
      final outcomes = <String, Map<String, dynamic>>{};
      final evidence = <String, dynamic>{
        'dll': dll,
        'headless': executable,
        'outcomes': outcomes,
        'http_receipts': receipts,
        'fixture_errors': fixtureErrors,
        'scope': 'Real shared business state and real WAV files only; declared Clock/Ended inputs are not device clocks or player EOF observations. No player/model/GUI.',
      };
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        for (final transport in ['ffi', 'headless']) {
          phase = transport;
          final db = '${root.path}/$transport.sqlite';
          Future<_Entry> open() => transport == 'ffi'
              ? _Ffi.open(db, config)
              : _Rpc.open(executable!, db, configFile);
          final entry = await open();
          final out = <String, dynamic>{'database': db, 'views': <dynamic>[]};
          outcomes[transport] = out;
          final views = out['views'] as List<dynamic>;
          late String material;
          late Map<String, dynamic> attachRequest;
          late Map<String, dynamic> bookmarkRequest;
          try {
            final submit = {
              'queue_submit': {
                'command': {
                  'subtitle': {
                    'request': {
                      'idempotency_key': _id(4001),
                      'source': utf8.encode(
                        '1\n00:00:00,000 --> 00:00:01,000\nFirst test sentence.\n\n2\n00:00:01,500 --> 00:00:02,000\nSecond test sentence.\n',
                      ),
                      'format': 'srt',
                      'language': 'en',
                      'media_duration_ms': 2000,
                    },
                  },
                },
                'now_ms': _now,
              },
            };
            out['admission'] = await entry.query(submit);
            final job = await _completed(entry, _id(4001));
            out['completed_import'] = job;
            expect(await entry.query(submit), job);
            material = job['result']['material_id'] as String;
            final course = _map(
              await entry.query({
                'course': {'material_id': material},
              }),
            );
            out['course'] = course;
            final second = course['sentences'][1]['sentence_id'] as String;
            attachRequest = {
              'request_id': _id(4002),
              'material_id': material,
              'source_path': pcm.path,
              'workspace_dir': root.path,
            };
            out['attach_request'] = attachRequest;
            final assets = _map(
              await entry.attach(
                attachRequest,
                DateTime.now().millisecondsSinceEpoch,
              ),
            );
            out['assets'] = assets;
            expect(
              await entry.attach(
                attachRequest,
                DateTime.now().millisecondsSinceEpoch,
              ),
              assets,
            );
            Future<Map<String, dynamic>> view(
              String label,
              Map<String, dynamic> intent,
            ) async {
              final result = _map(
                await entry.query({
                  'playback': {'material_id': material, 'intent': intent},
                }),
              );
              expect(
                result['audio_path'],
                assets['${result['audio_track']}_audio_path'],
              );
              expect(
                await File(result['audio_path'] as String).exists(),
                isTrue,
              );
              views.add({'label': label, 'view': result});
              return result;
            }

            Map<String, dynamic> ended(Map<String, dynamic> v) => {
              'ended': {
                'generation': v['generation'],
                'play_until_ms': v['play_until_ms'],
              },
            };
            final snapshot = await view('attached-snapshot', {'snapshot': {}});
            expect(snapshot['playing'], isFalse);
            expect(snapshot['audio_track'], 'clean');
            expect(snapshot['duration_ms'], 2000);
            final seekSecond = await view('precise-seek-second-sentence', {
              'seek': {'position_ms': 1750},
            });
            expect(seekSecond['position_ms'], 1750);
            expect(seekSecond['seek_ms'], 1750);
            expect(seekSecond['sentence_index'], 1);
            expect(seekSecond['position_in_sentence'], isTrue);
            expect(seekSecond['playing'], isFalse);
            final seekGap = await view('precise-seek-gap', {
              'seek': {'position_ms': 1250},
            });
            expect(seekGap['position_ms'], 1250);
            expect(seekGap['position_in_sentence'], isFalse);
            final oldClock = await view('clock-before-seek-ignored', {
              'clock': {
                'generation': snapshot['generation'],
                'position_ms': 200,
              },
            });
            expect(oldClock['position_ms'], 1250);
            await view('seek-back-for-existing-range-tests', {
              'seek': {'position_ms': 0},
            });
            final play = await view('continuous-play-success', {'play': {}});
            expect(play['playing'], isTrue);
            expect(play['play_until_ms'], 2000);
            expect(
              play['generation'],
              greaterThan(snapshot['generation'] as int),
            );
            final clock = await view('current-clock-inside-first', {
              'clock': {'generation': play['generation'], 'position_ms': 100},
            });
            expect(clock['position_ms'], 100);
            expect(clock['generation'], play['generation']);
            final intensive = await view('immediate-intensive-keeps-stream', {
              'mode': {'mode': 'intensive'},
            });
            expect(intensive['mode'], 'intensive');
            expect(intensive['pending_mode'], isNull);
            expect(intensive['audio_track'], 'clean');
            expect(intensive['audio_path'], clock['audio_path']);
            expect(intensive['position_ms'], clock['position_ms']);
            expect(intensive['sentence_index'], clock['sentence_index']);
            expect(intensive['playing'], isTrue);
            expect(intensive['seek_ms'], isNull);
            expect(intensive['play_until_ms'], 1000);
            expect(
              intensive['generation'],
              greaterThan(play['generation'] as int),
            );
            final stale = await view('old-ended-ignored', ended(play));
            expect(stale['position_ms'], 100);
            expect(stale['generation'], intensive['generation']);
            final wrong = await view('current-generation-wrong-end-ignored', {
              'ended': {
                'generation': intensive['generation'],
                'play_until_ms': 2000,
              },
            });
            expect(wrong['playing'], isTrue);
            expect(wrong['generation'], intensive['generation']);
            final paused = await view(
              'current-ended-pauses-intensive',
              ended(intensive),
            );
            expect(paused['playing'], isFalse);
            expect(paused['position_ms'], 1000);
            expect(paused['audio_track'], 'clean');
            expect(paused['mode'], 'intensive');
            expect(paused['pending_mode'], isNull);
            expect(paused['progress_dirty'], isTrue);
            final duplicate = await view(
              'duplicate-ended-no-second-transition',
              ended(intensive),
            );
            expect(duplicate['generation'], paused['generation']);
            expect(duplicate['progress_dirty'], isFalse);
            final pausedContinuous = await view('paused-mode-keeps-position', {
              'mode': {'mode': 'continuous'},
            });
            final pausedIntensive = await view('paused-mode-roundtrip', {
              'mode': {'mode': 'intensive'},
            });
            for (final v in [pausedContinuous, pausedIntensive]) {
              expect(v['position_ms'], paused['position_ms']);
              expect(v['sentence_index'], paused['sentence_index']);
              expect(v['audio_track'], 'clean');
              expect(v['audio_path'], paused['audio_path']);
              expect(v['playing'], isFalse);
              expect(v['pending_mode'], isNull);
              expect(v['seek_ms'], isNull);
            }
            final replay = await view('replay-rewinds-to-real-sentence-start', {
              'play': {},
            });
            expect(replay['seek_ms'], 0);
            expect(replay['position_ms'], 0);
            expect(replay['playing'], isTrue);
            var loop = await view('set-real-AB', {
              'loop': {'start_ms': 200, 'end_ms': 400},
            });
            expect(loop['play_until_ms'], 400);
            for (var index = 0; index < 3; index++) {
              final previous = loop;
              loop = await view('current-AB-ended-$index', ended(previous));
              expect(loop['playing'], isTrue);
              expect(loop['position_ms'], 200);
              expect(loop['seek_ms'], 200);
              expect(
                loop['generation'],
                greaterThan(previous['generation'] as int),
              );
              final old = await view(
                'duplicate-AB-ended-$index',
                ended(previous),
              );
              expect(old['seek_ms'], isNull);
              expect(old['generation'], loop['generation']);
            }
            final rate = await view('actual-rate-success', {
              'rate': {'rate': 1.5},
            });
            expect(rate['rate'], 1.5);
            expect(rate['generation'], greaterThan(loop['generation'] as int));
            final staleClock = await view('old-clock-after-rate-ignored', {
              'clock': {'generation': loop['generation'], 'position_ms': 900},
            });
            expect(staleClock['position_ms'], 200);
            expect(staleClock['generation'], rate['generation']);
            final explicitPause = await view('pause-active-AB', {'pause': {}});
            expect(explicitPause['playing'], isFalse);
            final late = await view(
              'paused-current-ended-ignored',
              ended(explicitPause),
            );
            expect(late['generation'], explicitPause['generation']);
            expect(late['playing'], isFalse);
            expect(late['seek_ms'], isNull);
            await view('play-after-explicit-pause', {'play': {}});
            final clear = await view('clear-AB', {
              'loop': {'start_ms': null, 'end_ms': null},
            });
            expect(clear['play_until_ms'], 1000);
            final continuous = await view('immediate-continuous-keeps-stream', {
              'mode': {'mode': 'continuous'},
            });
            expect(continuous['mode'], 'continuous');
            expect(continuous['pending_mode'], isNull);
            expect(continuous['audio_track'], 'clean');
            expect(continuous['audio_path'], clear['audio_path']);
            expect(continuous['position_ms'], clear['position_ms']);
            expect(continuous['sentence_index'], clear['sentence_index']);
            expect(continuous['playing'], isTrue);
            expect(continuous['seek_ms'], isNull);
            expect(continuous['play_until_ms'], 2000);
            final oldSentenceEnd = await view('old-intensive-limit-ignored', {
              'ended': {
                'generation': continuous['generation'],
                'play_until_ms': 1000,
              },
            });
            expect(oldSentenceEnd['generation'], continuous['generation']);
            expect(oldSentenceEnd['position_ms'], continuous['position_ms']);
            expect(oldSentenceEnd['playing'], isTrue);
            final gap = await view('continuous-clock-preserves-original-gap', {
              'clock': {
                'generation': continuous['generation'],
                'position_ms': 1000,
              },
            });
            expect(gap['mode'], 'continuous');
            expect(gap['audio_track'], 'clean');
            expect(gap['sentence_index'], 1);
            expect(gap['position_ms'], 1000);
            expect(gap['seek_ms'], isNull);
            expect(gap['start_ms'], 1500);
            expect(gap['playing'], isTrue);
            expect(gap['play_until_ms'], 2000);
            final secondClock = await view('current-clock-second-sentence', {
              'clock': {'generation': gap['generation'], 'position_ms': 1600},
            });
            expect(secondClock['position_ms'], 1600);
            expect(secondClock['generation'], gap['generation']);
            final selected = await view('select-stops-and-seeks-second', {
              'select': {'sentence_id': second},
            });
            expect(selected['playing'], isFalse);
            expect(selected['seek_ms'], 1500);
            final last = await view('play-second-success', {'play': {}});
            final finished = await view(
              'last-valid-ended-pauses-at-course-end',
              ended(last),
            );
            expect(finished['playing'], isFalse);
            expect(finished['position_ms'], 2000);
            bookmarkRequest = {
              'save_playback': {
                'request_id': _id(4003),
                'material_id': material,
                'sentence_id': second,
                'position_ms': 1650,
                'mode': 'intensive',
                'pending_mode': 'continuous',
                'rate': 1.25,
                'now_ms': _now + 1000,
              },
            };
            out['bookmark_request'] = bookmarkRequest;
            out['bookmark'] = await entry.query(bookmarkRequest);
            expect(await entry.query(bookmarkRequest), out['bookmark']);
          } finally {
            await entry.close();
          }
          final reopened = await open();
          try {
            expect(
              await reopened.attach(
                attachRequest,
                DateTime.now().millisecondsSinceEpoch,
              ),
              out['assets'],
            );
            expect(await reopened.query(bookmarkRequest), out['bookmark']);
            final restored = _map(
              await reopened.query({
                'playback': {
                  'material_id': material,
                  'intent': {'snapshot': {}},
                },
              }),
            );
            out['reopened_views'] = <dynamic>[
              {'label': 'reopened-paused-bookmark', 'view': restored},
            ];
            expect(restored['playing'], isFalse);
            expect(restored['position_ms'], 1650);
            expect(restored['mode'], 'continuous');
            expect(restored['pending_mode'], isNull);
            expect(restored['audio_track'], 'clean');
            expect(restored['rate'], 1.25);
            expect(restored['seek_ms'], isNull);
            expect(restored['progress_dirty'], isFalse);
            out['reopened_completed_import'] = await _completed(
              reopened,
              _id(4001),
            );
            expect(out['reopened_completed_import'], out['completed_import']);
          } finally {
            await reopened.close();
          }
          expect(
            receipts.where((v) => v['phase'] == transport).length,
            1,
            reason:
                'Import/attach/bookmark replay and reopen must not redispatch',
          );
        }
        final left = outcomes['ffi']!, right = outcomes['headless']!;
        expect(left['course'], right['course']);
        expect(left['attach_request'], right['attach_request']);
        expect(left['bookmark_request'], right['bookmark_request']);
        expect(left['bookmark'], right['bookmark']);
        expect(
          _comparableViews(left['views'], _map(left['assets'])),
          _comparableViews(right['views'], _map(right['assets'])),
        );
        expect(
          _comparableViews(left['reopened_views'], _map(left['assets'])),
          _comparableViews(right['reopened_views'], _map(right['assets'])),
        );
        final inspected = await Process.run(python!, [
          '-c',
          r'''
import json,sys,pathlib,hashlib,wave,sqlite3
out={'assets':[],'dbs':[]}
for a in json.loads(sys.argv[1]):
 files={}
 for key in ['raw_audio_path','clean_audio_path']:
  p=pathlib.Path(a[key]);s=p.stat()
  with wave.open(str(p),'rb') as w: info={'frames':w.getnframes(),'sample_rate':w.getframerate(),'channels':w.getnchannels(),'sample_width':w.getsampwidth()}
  assert info==dict(frames=32000,sample_rate=16000,channels=1,sample_width=2)
  h=hashlib.sha256(p.read_bytes()).hexdigest()
  if key=='clean_audio_path': assert h==a['rendered_sha256']
  files[key]={'path':str(p),'identity':f'{s.st_dev:x}:{s.st_ino:x}','sha256':h,'bytes':s.st_size,'wav':info}
 out['assets'].append(files)
for p in map(pathlib.Path,json.loads(sys.argv[2])):
 d=sqlite3.connect(p.resolve().as_uri()+'?mode=ro',uri=True)
 assert d.execute('pragma integrity_check').fetchone()[0]=='ok'
 required=['materials','sentences','material_media','processing_jobs','processing_commands','raw_responses','tasks','dispatch_attempt_audit','playback_bookmarks','idempotency_keys','learning_results']
 tables={x[0] for x in d.execute("select name from sqlite_master where type='table'")}; assert set(required)<=tables
 counts={t:d.execute('select count(*) from '+t).fetchone()[0] for t in required}
 assert counts['materials']==counts['material_media']==counts['playback_bookmarks']==1
 assert counts['sentences']==2 and counts['tasks']==counts['raw_responses']==1
 for h,b in d.execute('select hash,bytes from raw_responses'): assert hashlib.sha256(b).hexdigest()==h
 out['dbs'].append({'path':str(p),'sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'counts':counts,'bookmark_rows':d.execute('select * from playback_bookmarks').fetchall()})
 d.close()
print(json.dumps(out))
''',
          jsonEncode([left['assets'], right['assets']]),
          jsonEncode([left['database'], right['database']]),
        ]);
        expect(inspected.exitCode, 0, reason: '${inspected.stderr}');
        final oracle = _map(jsonDecode(inspected.stdout as String));
        evidence['independent_physical_file_and_sqlite_oracle'] = oracle;
        for (final field in ['raw_audio_path', 'clean_audio_path']) {
          final a = _map(oracle['assets'][0][field]),
              b = _map(oracle['assets'][1][field]);
          expect(a['identity'], isNot(b['identity']));
          expect(
            {...a}
              ..remove('path')
              ..remove('identity'),
            {...b}
              ..remove('path')
              ..remove('identity'),
          );
        }
        final stableLeft = _map(left['assets'])
          ..remove('raw_audio_path')
          ..remove('clean_audio_path');
        final stableRight = _map(right['assets'])
          ..remove('raw_audio_path')
          ..remove('clean_audio_path');
        expect(stableLeft, stableRight);
        expect(oracle['dbs'][0]['counts'], oracle['dbs'][1]['counts']);
        expect(
          oracle['dbs'][0]['bookmark_rows'],
          oracle['dbs'][1]['bookmark_rows'],
        );
        expect(receipts[0]['input'], receipts[1]['input']);
        expect(fixtureErrors, isEmpty);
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
        print('PLAYBACK_CONTRACT_PROOF|${root.path}');
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
