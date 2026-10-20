// Two public transports, one cloud adapter/business pipeline. Synthetic loopback only.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:mime/mime.dart';

const _credential = 'LINEWISE_CLOUD_ENTRY_FIXTURE';
const _secret = 'synthetic-loopback-only';
const _now = 1792500000000;
const _uuid = '019a0000-0000-7000-8000-000000009601';
const _timeout = Duration(seconds: 15);
Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

abstract class _Entry {
  Future<dynamic> call(String method, Map<String, dynamic> params);
  Future<dynamic> query(Map<String, dynamic> command) =>
      call('workspace_command', command);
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
  Future<dynamic> call(String method, Map<String, dynamic> params) async {
    switch (method) {
      case 'workspace_command':
        return jsonDecode(
          await native.workspaceCommand(commandJson: jsonEncode(params)),
        );
      case 'start_dictation':
        return native.startDictation();
      case 'append_dictation_audio':
        await native.appendDictationAudio(
          sessionId: params['session_id'] as String,
          pcm: Uint8List.fromList((params['pcm'] as List).cast<int>()),
        );
        return null;
      case 'finish_dictation':
        await native.finishDictation(sessionId: params['session_id'] as String);
        return null;
      case 'cancel_dictation':
        await native.cancelDictation(sessionId: params['session_id'] as String);
        return null;
      case 'dictation_events':
        return jsonDecode(
          await native.dictationEvents(
            sessionId: params['session_id'] as String,
          ),
        );
      default:
        throw StateError('Unexpected fixture method $method');
    }
  }

  @override
  Future<void> close() => native.closeSession();
}

class _Rpc extends _Entry {
  _Rpc(this.child) {
    child.stderr.transform(utf8.decoder).listen(stderr.write);
    child.stdout
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen(
          (line) {
            final response = _map(jsonDecode(line));
            final completion = _pending.remove(response['id']);
            if (completion == null) {
              throw StateError('Unexpected RPC reply: $line');
            }
            completion.complete(response);
          },
          onDone: () {
            for (final pending in _pending.values) {
              pending.completeError(
                StateError('RPC exited before response: $stderr'),
              );
            }
            _pending.clear();
          },
        );
  }
  final Process child;
  final stderr = StringBuffer();
  final _pending = <int, Completer<Map<String, dynamic>>>{};
  int _serial = 0;

  static Future<_Rpc> open(String executable, String db, File config) async =>
      _Rpc(
        await Process.start(
          executable,
          ['--db', db, '--config', config.path],
          environment: {_credential: _secret},
        ),
      );

  @override
  Future<dynamic> call(String method, Map<String, dynamic> params) async {
    final id = ++_serial;
    final completion = Completer<Map<String, dynamic>>();
    _pending[id] = completion;
    child.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': method,
        'params': params,
      }),
    );
    await child.stdin.flush();
    final response = await completion.future.timeout(_timeout);
    if (response.containsKey('error')) {
      throw StateError(jsonEncode(response['error']));
    }
    return response['result'];
  }

  @override
  Future<void> close() async {
    await child.stdin.close();
    expect(await child.exitCode.timeout(_timeout), 0, reason: '$stderr');
    expect(_pending, isEmpty);
  }
}

class _Peer {
  _Peer(this.server) {
    _subscription = server.listen(_accept);
  }
  final HttpServer server;
  late StreamSubscription<HttpRequest> _subscription;
  final handlers = <Future<void>>{};
  final errors = <String>[];
  final files = <Map<String, dynamic>>[];
  final semantics = <Map<String, dynamic>>[];
  final live = <Map<String, dynamic>>[];
  final sockets = <WebSocket>[];
  String phase = '';
  Uint8List? expectedWav;

  Map<String, dynamic> get config => {
    'profiles': [
      {
        'id': 'text',
        'endpoint': 'http://127.0.0.1:${server.port}/text',
        'model': 'explicit-fixture',
        'credential_ref': _credential,
        'timeout_ms': 10000,
      },
    ],
    'routes': {'group_fragments': 'text'},
    'speech': {
      'schema_version': 1,
      'profiles': [
        {
          'id': 'file',
          'provider_id': 'elevenlabs',
          'model': 'scribe_v2',
          'endpoint': 'http://127.0.0.1:${server.port}/file',
          'credential_refs': {'api_key': _credential},
          'options': <String, dynamic>{},
        },
        {
          'id': 'live',
          'provider_id': 'elevenlabs',
          'model': 'scribe_v2_realtime',
          'endpoint': 'ws://127.0.0.1:${server.port}/live',
          'credential_refs': {'api_key': _credential},
          'options': <String, dynamic>{},
        },
      ],
      'routes': {
        'file_asr': {'kind': 'cloud', 'profile_id': 'file'},
        'dictation_asr': {'kind': 'cloud', 'profile_id': 'live'},
      },
    },
  };

  void _accept(HttpRequest request) {
    final label = phase;
    late Future<void> handler;
    handler = () async {
      try {
        if (request.uri.path == '/live') {
          expect(request.headers.value('xi-api-key'), _secret);
          expect(request.uri.queryParameters['model_id'], 'scribe_v2_realtime');
          expect(request.uri.queryParameters['audio_format'], 'pcm_16000');
          expect(request.uri.queryParameters['commit_strategy'], 'manual');
          final socket = await WebSocketTransformer.upgrade(request);
          sockets.add(socket);
          final trace = <String, dynamic>{
            'phase': label,
            'pcm': <int>[],
            'commits': <bool>[],
          };
          live.add(trace);
          await for (final message in socket) {
            final frame = _map(jsonDecode(message as String));
            expect(frame['message_type'], 'input_audio_chunk');
            final bytes = base64Decode(frame['audio_base_64'] as String);
            expect(bytes, isNotEmpty);
            (trace['pcm'] as List<int>).addAll(bytes);
            final commit = frame['commit'] as bool;
            (trace['commits'] as List<bool>).add(commit);
            socket.add(
              jsonEncode({
                'message_type': commit
                    ? 'committed_transcript'
                    : 'partial_transcript',
                'text': commit ? 'Hello world.' : 'Hello',
              }),
            );
          }
          trace['closed'] = true;
          return;
        }
        if (request.uri.path == '/file') {
          expect(request.headers.value('xi-api-key'), _secret);
          final boundary = request.headers.contentType!.parameters['boundary']!;
          final parts = <String, List<int>>{};
          await for (final part in MimeMultipartTransformer(
            boundary,
          ).bind(request)) {
            final disposition = part.headers['content-disposition']!;
            final name = RegExp(r'name="([^"]+)"')
                .firstMatch(disposition)!
                .group(1)!;
            parts[name] = await part.fold<List<int>>(
              [],
              (all, bytes) => all..addAll(bytes),
            );
          }
          expect(parts['file'], expectedWav);
          expect(utf8.decode(parts['model_id']!), 'scribe_v2');
          files.add({
            'phase': label,
            'file_bytes': parts['file']!.length,
            'model': 'scribe_v2',
          });
          request.response.headers.contentType = ContentType.json;
          request.response.write(
            jsonEncode({
              'text': 'Hello world.',
              'language_code': 'en',
              'language_probability': 1.0,
              'words': [
                {'type': 'word', 'text': 'Hello', 'start': 0.1, 'end': 0.4},
                // Spacing must be explicit in the provider's evidence.
                {'type': 'spacing', 'text': ' ', 'start': 0.4, 'end': 0.5},
                {'type': 'word', 'text': 'world.', 'start': 0.5, 'end': 0.9},
              ],
            }),
          );
        } else if (request.uri.path == '/text') {
          final envelope = _map(
            jsonDecode(await utf8.decoder.bind(request).join()),
          );
          final messages = envelope['messages'] as List;
          final input = _map(
            jsonDecode(_map(messages.last)['content'] as String),
          );
          expect(input['operation'], 'group_fragments');
          semantics.add({'phase': label, 'input': input});
          final response = input['mode'] == 'grouping_seam'
              ? {'decision': 'keep'}
              : {
                  'groups': [
                    List<int>.generate(
                      (input['cues'] as List).length,
                      (i) => i,
                    ),
                  ],
                };
          request.response.headers.contentType = ContentType.json;
          request.response.write(
            jsonEncode({
              'choices': [
                {
                  'finish_reason': 'stop',
                  'message': {'content': jsonEncode(response)},
                },
              ],
            }),
          );
        } else {
          throw StateError('Unexpected numeric-loopback route ${request.uri}');
        }
        await request.response.close();
      } catch (error, stack) {
        errors.add('$error\n$stack');
        try {
          request.response.statusCode = 500;
          await request.response.close();
        } catch (_) {}
      }
    }();
    handlers.add(handler);
    unawaited(handler.whenComplete(() => handlers.remove(handler)));
  }

  Future<void> close() async {
    for (final socket in sockets) {
      await socket.close();
    }
    await _subscription.cancel();
    await server.close(force: true);
    await Future.wait(handlers.toList()).timeout(_timeout);
  }
}

Future<Uint8List> _wav(File file) async {
  final bytes = Uint8List(32044);
  final data = ByteData.sublistView(bytes);
  bytes.setRange(0, 4, ascii.encode('RIFF'));
  data.setUint32(4, bytes.length - 8, Endian.little);
  bytes.setRange(8, 16, ascii.encode('WAVEfmt '));
  data.setUint32(16, 16, Endian.little);
  data.setUint16(20, 1, Endian.little);
  data.setUint16(22, 1, Endian.little);
  data.setUint32(24, 16000, Endian.little);
  data.setUint32(28, 32000, Endian.little);
  data.setUint16(32, 2, Endian.little);
  data.setUint16(34, 16, Endian.little);
  bytes.setRange(36, 40, ascii.encode('data'));
  data.setUint32(40, 32000, Endian.little);
  for (var i = 44; i < bytes.length; i += 2) {
    data.setInt16(i, (i % 400) - 200, Endian.little);
  }
  await file.writeAsBytes(bytes, flush: true);
  return bytes;
}

Future<Map<String, dynamic>> _settled(_Entry entry) async {
  final clock = Stopwatch()..start();
  while (clock.elapsed < _timeout) {
    final job = _map(
      await entry.query({
        'queue_get': {'request_id': _uuid},
      }),
    );
    if (![
      'queued',
      'active',
      'cancelling',
      'restoring',
    ].contains(job['state'])) {
      expect(job['state'], 'completed', reason: jsonEncode(job));
      return job;
    }
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
  throw TimeoutException('Cloud file job did not settle', _timeout);
}

const _sql = r'''
import sqlite3,json,hashlib,sys
c=sqlite3.connect('file:'+sys.argv[1]+'?mode=ro',uri=True);c.execute('PRAGMA query_only=ON')
def value(v): return {'blob_hex':v.hex()} if isinstance(v,bytes) else v
out={'schema':c.execute('PRAGMA user_version').fetchone()[0]}
for name in ['tasks','task_dispatch','dispatch_attempt_audit','raw_responses','checkpoints','processing_commands']:
 rows=[[value(v) for v in r] for r in c.execute('SELECT * FROM '+name)]
 out[name]=sorted(rows,key=lambda r:json.dumps(r,sort_keys=True))
for task,stored,b in c.execute('SELECT task_id,hash,bytes FROM raw_responses'):
 assert hashlib.sha256(b).hexdigest()==stored
out['jobs']=list(c.execute('SELECT request_id,state,revision,generation,cancel_requested FROM processing_jobs ORDER BY enqueue_seq'))
c.close();print(json.dumps(out,ensure_ascii=False))
''';

Future<dynamic> _audit(String python, String db) async {
  final result = await Process.run(python, ['-c', _sql, db]);
  expect(result.exitCode, 0, reason: '${result.stderr}');
  return jsonDecode(result.stdout as String);
}

Future<List<dynamic>> _eventsUntil(_Entry entry, String id, String kind) async {
  final events = <dynamic>[];
  final clock = Stopwatch()..start();
  while (clock.elapsed < _timeout) {
    events.addAll(
      await entry.call('dictation_events', {'session_id': id}) as List,
    );
    expect(
      events.where((e) => e['kind'] == 'failed'),
      isEmpty,
      reason: jsonEncode(events),
    );
    if (events.any((e) => e['kind'] == kind)) return events;
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
  throw TimeoutException('No $kind from public speech transport', _timeout);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final skip = dll == null || headless == null || python == null
      ? 'Explicit fixed DLL/headless and host audit Python required; no model runtime used'
      : false;
  late Directory suite;
  final evidence = <String, dynamic>{
    'scope': 'Independent FFI/RPC cloud file and live speech; synthetic numeric loopback only',
  };
  setUpAll(() async {
    if (skip != false) return;
    suite = await Directory('build/native-cloud-speech-entry').absolute
        .create(recursive: true);
    suite = await suite.createTemp('actual-');
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
  });
  tearDownAll(() async {
    if (skip != false) return;
    await native.closeSession();
    RustLib.dispose();
    await File('${suite.path}/proof.json')
        .writeAsString(jsonEncode(evidence), flush: true);
    // ignore: avoid_print
    print('CLOUD_SPEECH_ENTRY_PROOF|${suite.path}');
  });

  test(
    'cloud file PCM first success and cold UUID replay agree across FFI/RPC',
    () async {
      final peer = _Peer(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
      );
      final wav = File('${suite.path}/shared.wav');
      peer.expectedWav = await _wav(wav);
      final config = peer.config;
      final configFile = await File('${suite.path}/file-config.json')
          .writeAsString(jsonEncode(config));
      final submit = {
        'queue_submit': {
          'command': {
            'audio_pcm': {
              'request': {
                'idempotency_key': _uuid,
                'pcm_path': wav.path,
                'language': 'en',
              },
              'config': {
                'executable': '',
                'ffmpeg': '',
                'ffprobe_path': null,
                'model_dir': '',
                'model': '',
                'job_root': '${suite.path}/unused-local-jobs',
              },
            },
          },
          'now_ms': _now,
        },
      };
      final observations = <dynamic>[];
      _Entry? active;
      try {
        for (final phase in ['ffi', 'rpc']) {
          peer.phase = phase;
          final db = '${suite.path}/$phase-file.sqlite';
          Future<_Entry> open() => phase == 'ffi'
              ? _Ffi.open(db, config)
              : _Rpc.open(headless!, db, configFile);
          active = await open();
          final ack = _map(await active.query(submit));
          expect(ack['request_id'], _uuid);
          final completed = await _settled(active);
          final result = _map(completed['result']);
          final course = await active.query({
            'course': {'material_id': result['material_id']},
          });
          expect(_map(course)['reading_only'], false);
          expect(_map(course)['sentences'], isNotEmpty);
          final count = [peer.files.length, peer.semantics.length];
          expect(await active.query(submit), completed);
          expect([peer.files.length, peer.semantics.length], count);
          await active.close();
          active = null;
          final before = await _audit(python!, db);
          active = await open();
          expect(await active.query(submit), completed);
          expect(
            await active.query({
              'course': {'material_id': result['material_id']},
            }),
            course,
          );
          await active.close();
          active = null;
          final after = await _audit(python, db);
          expect(
            after,
            before,
            reason: 'Cold replay must preserve raw/dispatch/checkpoint rows',
          );
          expect([peer.files.length, peer.semantics.length], count);
          observations.add({
            'entry': phase,
            'job': completed,
            'course': course,
            'sql': after,
          });
        }
        expect(observations[0]['job'], observations[1]['job']);
        expect(observations[0]['course'], observations[1]['course']);
        expect(observations[0]['sql'], observations[1]['sql']);
        expect(peer.files.length, 2);
        expect(peer.files.map((x) => x['phase']), ['ffi', 'rpc']);
        expect(peer.errors, isEmpty);
        evidence['file'] = {
          'observations': observations,
          'file_requests': peer.files,
          'semantic_requests': peer.semantics,
          'passed': true,
        };
      } finally {
        await active?.close();
        await peer.close();
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 2)),
  );

  test(
    'live partial/final and public finish/cancel agree with explicit session mapping',
    () async {
      final peer = _Peer(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
      );
      final config = peer.config;
      final configFile = await File('${suite.path}/live-config.json')
          .writeAsString(jsonEncode(config));
      final pcm1 = List<int>.generate(3200, (i) => i % 256);
      final pcm2 = List<int>.generate(1600, (i) => (i + 7) % 256);
      final observations = <dynamic>[];
      final mapping = <String, dynamic>{};
      _Entry? active;
      try {
        for (final phase in ['ffi', 'rpc']) {
          peer.phase = phase;
          final db = '${suite.path}/$phase-live.sqlite';
          active = phase == 'ffi'
              ? await _Ffi.open(db, config)
              : await _Rpc.open(headless!, db, configFile);
          final finished = await active.call('start_dictation', {}) as String;
          mapping[phase] = {'finished_session': finished};
          expect(
            await active.call('append_dictation_audio', {
              'session_id': finished,
              'pcm': pcm1,
            }),
            null,
          );
          expect(
            await active.call('append_dictation_audio', {
              'session_id': finished,
              'pcm': pcm2,
            }),
            null,
          );
          final partial = await _eventsUntil(active, finished, 'draft_replace');
          expect(partial.last['text'], 'Hello');
          final finish = await active.call('finish_dictation', {
            'session_id': finished,
          });
          final finalEvents = await _eventsUntil(active, finished, 'completed');
          final all = [...partial, ...finalEvents];
          expect(all.last['text'], 'Hello world.');
          final seq = all.map((e) => e['seq'] as int).toList();
          expect(seq, orderedEquals(List<int>.of(seq)..sort()));
          expect(seq.toSet().length, seq.length);
          expect(
            await active.call('dictation_events', {'session_id': finished}),
            isEmpty,
          );
          final finishCleanup = await active.call('cancel_dictation', {
            'session_id': finished,
          });
          final cancelled = await active.call('start_dictation', {}) as String;
          (mapping[phase] as Map)['cancelled_session'] = cancelled;
          expect(cancelled, isNot(finished));
          await active.call('append_dictation_audio', {
            'session_id': cancelled,
            'pcm': pcm1,
          });
          await active.call('append_dictation_audio', {
            'session_id': cancelled,
            'pcm': pcm2,
          });
          final cancelledDraft = await _eventsUntil(
            active,
            cancelled,
            'draft_replace',
          );
          final cancel = await active.call('cancel_dictation', {
            'session_id': cancelled,
          });
          final cancelAgain = await active.call('cancel_dictation', {
            'session_id': cancelled,
          });
          expect(finish, null);
          expect(finishCleanup, null);
          expect(cancel, null);
          expect(cancelAgain, null);
          observations.add({
            'events': all,
            'cancelled_draft': cancelledDraft,
            'finish': finish,
            'finished_cleanup': finishCleanup,
            'cancel': cancel,
            'cancel_again': cancelAgain,
          });
          await active.close();
          active = null;
        }
        expect(observations[0], observations[1]);
        expect(peer.live.length, 4);
        for (var index = 0; index < peer.live.length; index++) {
          final row = peer.live[index];
          expect(row['pcm'], index.isEven ? [...pcm1, ...pcm2] : pcm1);
          expect(row['commits'], index.isEven ? [false, true] : [false]);
        }
        expect(peer.errors, isEmpty);
        evidence['live'] = {
          'session_identity_mapping': mapping,
          'observations': observations,
          'wire': peer.live,
          'passed': true,
          'mapping_scope': 'Actual per-entry IDs retained and named finished_session/cancelled_session; event fields compared whole, none discarded',
        };
      } finally {
        await active?.close();
        await peer.close();
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
