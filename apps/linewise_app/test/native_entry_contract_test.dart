import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _now = 1700000000000;
const _credential = 'LINEWISE_ENTRY_CONTRACT_FIXTURE';
const _secret = 'synthetic-loopback-only';
String _id(int value) =>
    '019a0000-0000-7000-8000-${value.toString().padLeft(12, '0')}';
Map<String, dynamic> _object(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

/// Test-only transport ports; all business requests remain the public JSON DTO.
abstract class _Entry {
  Future<dynamic> query(Map<String, dynamic> command);
  Future<void> close();

  Future<Map<String, dynamic>> failure(Map<String, dynamic> command) async {
    try {
      await query(command);
    } on AnyhowException catch (error) {
      // Keep the original error, including FRB's diagnostic backtrace.
      const marker = '\n\nStack backtrace:\n';
      final boundary = error.message.indexOf(marker);
      return {
        'transport_type': 'AnyhowException',
        'message': error.message,
        'business_message': boundary < 0
            ? error.message
            : error.message.substring(0, boundary),
      };
    } on _RpcFailure catch (error) {
      return {
        'transport_type': 'JSON-RPC',
        ...error.raw,
        'business_message': error.raw['message'],
      };
    }
    throw StateError('Expected the original command to fail');
  }
}

class _FfiEntry extends _Entry {
  static Future<_FfiEntry> open(String db, Map<String, dynamic> config) async {
    await native.openSession(dbPath: db);
    await native.configureServices(
      configJson: jsonEncode(config),
      secretsJson: jsonEncode({_credential: _secret}),
    );
    return _FfiEntry();
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async => jsonDecode(
    await native.workspaceCommand(commandJson: jsonEncode(command)),
  );

  @override
  Future<void> close() => native.closeSession();
}

class _RpcFailure implements Exception {
  _RpcFailure(this.raw);
  final Map<String, dynamic> raw;
}

class _HeadlessEntry extends _Entry {
  _HeadlessEntry(this.child) {
    child.stdout.transform(utf8.decoder).transform(const LineSplitter()).listen(
      (line) {
        final response = _object(jsonDecode(line));
        final completer = pending.remove(response['id']);
        if (completer == null) {
          throw StateError('Unmatched RPC response: $line');
        }
        completer.complete(response);
      },
    );
    child.stderr.transform(utf8.decoder).listen(stderr.write);
  }
  final Process child;
  final pending = <int, Completer<Map<String, dynamic>>>{};
  int serial = 0;

  static Future<_HeadlessEntry> open(
    String executable,
    String db,
    File config,
  ) async => _HeadlessEntry(
    await Process.start(
      executable,
      ['--db', db, '--config', config.path],
      environment: {_credential: _secret},
    ),
  );

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    final id = ++serial;
    final completion = Completer<Map<String, dynamic>>();
    pending[id] = completion;
    child.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': 'workspace_command',
        'params': command,
      }),
    );
    await child.stdin.flush();
    final response = await completion.future.timeout(
      const Duration(seconds: 10),
    );
    if (response['error'] != null) {
      throw _RpcFailure(_object(response['error']));
    }
    return response['result'];
  }

  @override
  Future<void> close() async {
    await child.stdin.close();
    expect(await child.exitCode.timeout(const Duration(seconds: 10)), 0);
    expect(pending, isEmpty);
  }
}

class _Fixture {
  _Fixture(this.server, this.groups) {
    server.listen((request) async {
      final body = await utf8.decoder.bind(request).join();
      receipts.add({'phase': phase, 'body': jsonDecode(body)});
      entered?.complete();
      entered = null;
      await release?.future;
      request.response.headers.contentType = ContentType.json;
      request.response.write(
        jsonEncode({
          'choices': [
            {
              'finish_reason': 'stop',
              'message': {
                'content': jsonEncode({'groups': groups}),
              },
            },
          ],
        }),
      );
      await request.response.close();
    });
  }
  final HttpServer server;
  final List<List<int>> groups;
  final receipts = <Map<String, dynamic>>[];
  final acknowledgements = <Map<String, dynamic>>[];
  String phase = '';
  Completer<void>? entered;
  Completer<void>? release;

  Map<String, dynamic> get config => {
    'profiles': [
      {
        'id': 'entry-contract-fixture',
        'endpoint': 'http://127.0.0.1:${server.port}/chat/completions',
        'model': 'explicit-contract-fixture',
        'credential_ref': _credential,
        'timeout_ms': 10000,
      },
    ],
    'routes': {'group_fragments': 'entry-contract-fixture'},
  };
}

Map<String, dynamic> _submit(int id, String source) => {
  'queue_submit': {
    'command': {
      'subtitle': {
        'request': {
          'idempotency_key': _id(id),
          'source': utf8.encode(source),
          'format': 'srt',
          'language': 'en',
          'media_duration_ms': null,
        },
      },
    },
    'now_ms': _now,
  },
};

Future<Map<String, dynamic>> _job(_Entry entry, String id, String state) async {
  final deadline = DateTime.now().add(const Duration(seconds: 10));
  while (true) {
    final result = _object(
      await entry.query({
        'queue_get': {'request_id': id},
      }),
    );
    if (result['state'] == state) return result;
    if (!['queued', 'active', 'restoring'].contains(result['state']) ||
        DateTime.now().isAfter(deadline)) {
      throw StateError('Did not reach $state: $result');
    }
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}

void _sameFailure(Map<String, dynamic> ffi, Map<String, dynamic> rpc) {
  expect(ffi['transport_type'], 'AnyhowException');
  expect(rpc['transport_type'], 'JSON-RPC');
  expect(rpc['code'], -32000); // Original RPC code; FFI has no numeric code.
  expect(ffi['business_message'], rpc['message']);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final executable = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final skip = dll == null || executable == null
      ? 'Set both native artifact paths for independent-entry integration'
      : false;
  setUpAll(() async {
    if (skip == false) {
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
    }
  });
  tearDownAll(() async {
    if (skip == false) {
      await native.closeSession();
      RustLib.dispose();
    }
  });

  Future<void> paired(
    String label,
    List<List<int>> groups,
    Future<Map<String, dynamic>> Function(_Entry, _Fixture) exercise,
    void Function(Map<String, dynamic>, Map<String, dynamic>) compare,
  ) async {
    final root = await Directory('build/native-entry-contract')
        .create(recursive: true);
    final folder = await root.createTemp('$label-');
    final fixture = _Fixture(
      await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
      groups,
    );
    final config = File('${folder.path}/services.json');
    await config.writeAsString(jsonEncode(fixture.config));
    final outcomes = <String, Map<String, dynamic>>{};
    try {
      for (final transport in ['ffi', 'headless']) {
        fixture.phase = transport;
        final db = '${folder.path}/$transport.sqlite';
        final entry = transport == 'ffi'
            ? await _FfiEntry.open(db, fixture.config)
            : await _HeadlessEntry.open(executable!, db, config);
        try {
          outcomes[transport] = await exercise(entry, fixture);
        } finally {
          fixture.release?.complete();
          fixture.release = null;
          await entry.close();
        }
        final reopened = transport == 'ffi'
            ? await _FfiEntry.open(db, fixture.config)
            : await _HeadlessEntry.open(executable!, db, config);
        try {
          outcomes[transport]!['reopened_library'] = await reopened.query({
            'library': {},
          });
          outcomes[transport]!['reopened_queue'] = await reopened.query({
            'queue_snapshot': {},
          });
          outcomes[transport]!['reopened_reviews'] = await reopened.query({
            'review_queue_summary': {
              'now_ms': _now + 864000000,
              'utc_offset_minutes': 600,
            },
          });
        } finally {
          await reopened.close();
        }
        expect(
          fixture.receipts.where((r) => r['phase'] == transport).length,
          1,
          reason:
              'Replay, conflict, learning and reopen must not dispatch again',
        );
      }
      await File('${folder.path}/evidence.json').writeAsString(
        const JsonEncoder.withIndent('  ').convert({
          'outcomes': outcomes,
          'http': fixture.receipts,
          // ACK actions can observe a moving revision. Keep every original
          // field; complete job views compare at stable gated checkpoints.
          'admission_acknowledgements': fixture.acknowledgements,
        }),
      );
      compare(outcomes['ffi']!, outcomes['headless']!);
      // Keep actual independent DBs and transport errors for external audit.
      // ignore: avoid_print
      print('ENTRY_CONTRACT_PROOF|$label|${folder.absolute.path}');
    } finally {
      await fixture.server.close(force: true);
    }
  }

  test(
    'independent FFI/RPC: import replay conflict export dictation and four ratings',
    () async {
      const source =
          '1\n00:00:00,000 --> 00:00:00,400\nHello world.\n\n'
          '2\n00:00:00,400 --> 00:00:00,800\nGood morning.\n';
      await paired(
        'business',
        [
          [0],
          [1],
        ],
        (entry, fixture) async {
          fixture.acknowledgements.add({
            'phase': fixture.phase,
            'ack': await entry.query(_submit(1001, source)),
          });
          final completed = await _job(entry, _id(1001), 'completed');
          final replayed = await entry.query(_submit(1001, source));
          expect(replayed, completed);
          final conflict = await entry.failure(
            _submit(1001, '$source\nchanged'),
          );
          expect(
            conflict['business_message'],
            'queue request UUID conflicts with its original command or service',
          );
          final material = _object(completed['result'])['material_id'];
          final course = _object(
            await entry.query({
              'course': {'material_id': material},
            }),
          );
          expect((course['sentences'] as List).length, 2);
          expect(course['sentences'][0]['raw_text'], 'Hello world.');
          final sentence = course['sentences'][0]['sentence_id'];
          final exported = await entry.query({
            'export': {'material_id': material},
          });
          expect(exported, course);
          final dictation = {
            'dictation': {
              'request_id': _id(1002),
              'material_id': material,
              'sentence_id': sentence,
              'input': 'Hello',
              'composition_active': false,
              'now_ms': _now + 1000,
            },
          };
          final scored = _object(await entry.query(dictation));
          expect(scored['outcome'], 'scored');
          expect(
            (scored['tokens'] as List).any(
              (token) => token['verdict'] == 'wrong',
            ),
            isTrue,
          );
          expect(await entry.query(dictation), scored);
          final dictationConflict = await entry.failure({
            'dictation': {...dictation['dictation']!, 'input': 'changed'},
          });
          expect(dictationConflict['business_message'], contains('Conflict'));
          final ratings = <dynamic>[];
          for (final (index, rating) in [
            'again',
            'hard',
            'good',
            'easy',
          ].indexed) {
            final request = {
              'rate': {
                'request_id': _id(1010 + index),
                'material_id': material,
                'sentence_id': sentence,
                'rating': rating,
                'now_ms': _now + (index + 1) * 60000,
                'utc_offset_minutes': 600,
              },
            };
            final result = await entry.query(request);
            expect(await entry.query(request), result);
            ratings.add(result);
          }
          return {
            'completed': completed,
            'course': course,
            'export': exported,
            'scored': scored,
            'ratings': ratings,
            'import_conflict': conflict,
            'dictation_conflict': dictationConflict,
          };
        },
        (ffi, rpc) {
          for (final key in ['import_conflict', 'dictation_conflict']) {
            _sameFailure(_object(ffi[key]), _object(rpc[key]));
          }
          for (final key in ffi.keys.where(
            (key) => !key.endsWith('_conflict'),
          )) {
            expect(
              ffi[key],
              rpc[key],
              reason: 'Exact cross-entry business field: $key',
            );
          }
        },
      );
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );

  test(
    'independent FFI/RPC: blocked active queue, queued cancel and persistent completion',
    () async {
      const source =
          '1\n00:00:00,000 --> 00:00:01,000\nBlocked original sentence.\n';
      await paired(
        'queue',
        [
          [0],
        ],
        (entry, fixture) async {
          final entered = Completer<void>();
          fixture.entered = entered;
          fixture.release = Completer<void>();
          final ack = _object(await entry.query(_submit(1101, source)));
          fixture.acknowledgements.add({'phase': fixture.phase, 'ack': ack});
          expect(ack['request_id'], _id(1101));
          expect(ack['state'], 'queued');
          expect(ack['created_at_ms'], _now);
          expect(ack['result'], isNull);
          await entered.future.timeout(const Duration(seconds: 10));
          final active = await _job(entry, _id(1101), 'active');
          expect(active['stage'], isNotNull);
          final second = _object(
            await entry.query(
              _submit(
                1102,
                '1\n00:00:00,000 --> 00:00:01,000\nQueued must never dispatch.\n',
              ),
            ),
          );
          expect(second['state'], 'queued');
          final overview = await entry.query({'queue_snapshot': {}});
          final cancelled = await entry.query({
            'queue_cancel': {
              'request_id': _id(1102),
              'expected_revision': second['revision'],
            },
          });
          expect(_object(cancelled)['state'], 'cancelled');
          expect(
            await entry.query({
              'queue_get': {'request_id': _id(1102)},
            }),
            cancelled,
          );
          fixture.release!.complete();
          fixture.release = null;
          final completed = await _job(entry, _id(1101), 'completed');
          expect(await entry.query(_submit(1101, source)), completed);
          return {
            'active': active,
            'blocked_overview': overview,
            'cancelled': cancelled,
            'completed': completed,
          };
        },
        (ffi, rpc) {
          // Stable, gated checkpoints compare every field, including revision,
          // generation, stage, failure, allowed_actions and caller-supplied time.
          expect(ffi, rpc);
        },
      );
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );
}
