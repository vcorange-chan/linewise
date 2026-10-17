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
  final observedCommands = <String>{};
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
  Future<dynamic> query(Map<String, dynamic> command) async {
    observedCommands.addAll(command.keys);
    return jsonDecode(
      await native.workspaceCommand(commandJson: jsonEncode(command)),
    );
  }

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
    observedCommands.addAll(command.keys);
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
  _Fixture(HttpServer server, this.groups) : port = server.port {
    _listen(server);
  }

  void _listen(HttpServer current) {
    server = current;
    current.listen((request) async {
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

  HttpServer? server;
  final int port;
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
        'endpoint': 'http://127.0.0.1:$port/chat/completions',
        'model': 'explicit-contract-fixture',
        'credential_ref': _credential,
        'timeout_ms': 10000,
      },
    ],
    'routes': {'group_fragments': 'entry-contract-fixture'},
  };

  Future<void> suspend() async {
    final current = server;
    server = null;
    await current?.close(force: true);
  }

  Future<void> reopenSameEndpoint() async {
    if (server != null) {
      throw StateError('Fixture is already listening');
    }
    _listen(await HttpServer.bind(InternetAddress.loopbackIPv4, port));
  }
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

void _sameResults(Map<String, dynamic> ffi, Map<String, dynamic> rpc) {
  expect(ffi.keys, unorderedEquals(rpc.keys));
  for (final key in ffi.keys) {
    if (key == 'errors') {
      final left = _object(ffi[key]);
      final right = _object(rpc[key]);
      expect(left.keys, unorderedEquals(right.keys));
      for (final name in left.keys) {
        _sameFailure(_object(left[name]), _object(right[name]));
      }
    } else {
      expect(ffi[key], rpc[key], reason: 'Exact public field: $key');
    }
  }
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
    void Function(Map<String, dynamic>, Map<String, dynamic>) compare, {
    int expectedHttpCalls = 1,
    Future<dynamic> Function(_Entry entry, Map<String, dynamic> outcome)?
    afterReopen,
  }) async {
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
          outcomes[transport]!['observed_commands'] =
              entry.observedCommands.toList()..sort();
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
          outcomes[transport]!['reopened_settings'] = await reopened.query({
            'learning_settings': {},
          });
          outcomes[transport]!['reopened_events'] = await reopened.query({
            'events_since': {'seq': 0},
          });
          if (afterReopen != null) {
            outcomes[transport]!['reopened_specific'] = await afterReopen(
              reopened,
              outcomes[transport]!,
            );
          }
        } finally {
          outcomes[transport]!['observed_commands'] = <String>{
            ...entry.observedCommands,
            ...reopened.observedCommands,
          }.toList()..sort();
          await reopened.close();
        }
        expect(
          fixture.receipts.where((r) => r['phase'] == transport).length,
          expectedHttpCalls,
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
      await fixture.suspend();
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

  test(
    'independent FFI/RPC: settings limits review choices and original errors',
    () async {
      const source =
          '1\n00:00:00,000 --> 00:00:00,400\nFirst original sentence.\n\n'
          '2\n00:00:00,400 --> 00:00:00,800\nSecond original sentence.\n';
      await paired(
        'preferences-review',
        [
          [0],
          [1],
        ],
        (entry, fixture) async {
          final errors = <String, dynamic>{};
          final initialSettings = await entry.query({'learning_settings': {}});
          final settingsRequest = {
            'set_learning_settings': {
              'request_id': _id(1201),
              'desired_retention': 0.85,
              'now_ms': _now,
            },
          };
          final saved = _object(await entry.query(settingsRequest));
          expect(saved['desired_retention'], closeTo(0.85, 0.000001));
          expect(await entry.query(settingsRequest), saved);
          errors['retention_uuid_conflict'] = await entry.failure({
            'set_learning_settings': {
              ...settingsRequest['set_learning_settings']!,
              'desired_retention': 0.8,
            },
          });
          expect(
            errors['retention_uuid_conflict']['business_message'],
            contains('Conflict'),
          );
          errors['invalid_retention'] = await entry.failure({
            'set_learning_settings': {
              'request_id': _id(1202),
              'desired_retention': 2.0,
              'now_ms': _now,
            },
          });
          errors['invalid_uuid'] = await entry.failure({
            'set_learning_settings': {
              'request_id': 'invalid',
              'desired_retention': 0.9,
              'now_ms': _now,
            },
          });
          final limitsRequest = {
            'set_study_limits': {
              'request_id': _id(1203),
              'new_per_day': 1,
              'review_per_day': 2,
              'now_ms': _now,
            },
          };
          final limited = await entry.query(limitsRequest);
          expect(await entry.query(limitsRequest), limited);
          errors['limits_uuid_conflict'] = await entry.failure({
            'set_study_limits': {
              ...limitsRequest['set_study_limits']!,
              'new_per_day': 3,
            },
          });
          expect(
            errors['limits_uuid_conflict']['business_message'],
            contains('Conflict'),
          );
          await entry.query(_submit(1204, source));
          final completed = await _job(entry, _id(1204), 'completed');
          final material = _object(completed['result'])['material_id'];
          final original = _object(
            await entry.query({
              'course': {'material_id': material},
            }),
          );
          final sentences = original['sentences'] as List;
          final scores = <dynamic>[];
          for (var i = 0; i < sentences.length; i++) {
            scores.add(
              await entry.query({
                'dictation': {
                  'request_id': _id(1210 + i),
                  'material_id': material,
                  'sentence_id': sentences[i]['sentence_id'],
                  'input': 'deliberately wrong',
                  'composition_active': false,
                  'now_ms': _now + 1000,
                },
              }),
            );
          }
          final beforeRating = await entry.query({
            'review_queue_summary': {
              'now_ms': _now + 2000,
              'utc_offset_minutes': 600,
            },
          });
          expect(beforeRating['entries'].length, 1);
          expect(beforeRating['deferred_new'], 1);
          final queue = await entry.query({
            'review_queue': {'now_ms': _now + 2000, 'utc_offset_minutes': 600},
          });
          expect(queue, beforeRating['entries']);
          // The automatic limit must not reject a user's explicit second review.
          final ratings = <dynamic>[];
          for (var i = 0; i < sentences.length; i++) {
            final request = {
              'rate': {
                'request_id': _id(1220 + i),
                'material_id': material,
                'sentence_id': sentences[i]['sentence_id'],
                'rating': 'good',
                'now_ms': _now + 3000 + i,
                'utc_offset_minutes': 600,
              },
            };
            final result = await entry.query(request);
            expect(await entry.query(request), result);
            ratings.add(result);
          }
          final afterRating = await entry.query({
            'review_queue_summary': {
              'now_ms': _now + 4000,
              'utc_offset_minutes': 600,
            },
          });
          expect(afterRating['completed']['new_cards'], 2);
          expect(afterRating['remaining_new'], 0);
          errors['no_speculative_script'] = await entry.failure({
            'review': {
              'request_id': _id(1230),
              'material_id': material,
              'sentence_id': sentences.first['sentence_id'],
              'action': 'adopt_ungrounded',
              'now_ms': _now + 5000,
            },
          });
          expect(
            errors['no_speculative_script']['business_message'],
            contains('no speculative suggestion'),
          );
          final restore = {
            'review': {
              'request_id': _id(1231),
              'material_id': material,
              'sentence_id': sentences.first['sentence_id'],
              'action': 'restore',
              'now_ms': _now + 6000,
            },
          };
          final restored = _object(await entry.query(restore));
          expect(await entry.query(restore), restored);
          expect(restored['material_id'], isNot(material));
          expect(restored['sentences'][0]['restored'], isTrue);
          expect(
            restored['sentences'][0]['raw_text'],
            sentences.first['raw_text'],
          );
          expect(
            restored['sentences'][0]['clean_text'],
            sentences.first['raw_text'],
          );
          expect(
            await entry.query({
              'course': {'material_id': material},
            }),
            original,
          );
          final cleanRequest = {
            'review': {
              'request_id': _id(1232),
              'material_id': restored['material_id'],
              'sentence_id': restored['sentences'][0]['sentence_id'],
              'action': 'use_clean',
              'now_ms': _now + 7000,
            },
          };
          final clean = await entry.query(cleanRequest);
          expect(await entry.query(cleanRequest), clean);
          expect(clean['sentences'][0]['restored'], isFalse);
          expect(clean['material_id'], restored['material_id']);
          return {
            'initial_settings': initialSettings,
            'saved_settings': saved,
            'limited_settings': limited,
            'scores': scores,
            'before_rating': beforeRating,
            'review_queue': queue,
            'ratings': ratings,
            'after_rating': afterRating,
            'old_course': original,
            'restored_revision': restored,
            'clean_selection': clean,
            'events': await entry.query({
              'events_since': {'seq': 0},
            }),
            'errors': errors,
          };
        },
        _sameResults,
      );
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );

  test(
    'independent FFI/RPC: bookmark and no-media playback projection contracts',
    () async {
      const source =
          '1\n00:00:00,000 --> 00:00:00,400\nFirst actual SRT cue.\n\n'
          '2\n00:00:00,400 --> 00:00:00,800\nSecond actual SRT cue.\n';
      await paired(
        'bookmark-playback',
        [
          [0],
          [1],
        ],
        (entry, fixture) async {
          await entry.query(_submit(1301, source));
          final job = await _job(entry, _id(1301), 'completed');
          final material = _object(job['result'])['material_id'];
          final course = await entry.query({
            'course': {'material_id': material},
          });
          final sentences = course['sentences'] as List;
          final bookmarkRequest = {
            'save_playback': {
              'request_id': _id(1302),
              'material_id': material,
              'sentence_id': sentences[1]['sentence_id'],
              'position_ms': 650,
              'mode': 'intensive',
              'pending_mode': 'continuous',
              'rate': 1.25,
              'now_ms': _now + 1000,
            },
          };
          final bookmark = await entry.query(bookmarkRequest);
          expect(await entry.query(bookmarkRequest), bookmark);
          final errors = <String, dynamic>{
            'bookmark_uuid_conflict': await entry.failure({
              'save_playback': {
                ...bookmarkRequest['save_playback']!,
                'position_ms': 600,
              },
            }),
          };
          final views = <Map<String, dynamic>>[];
          Future<Map<String, dynamic>> view(
            String label,
            Map<String, dynamic> intent,
          ) async {
            final result = _object(
              await entry.query({
                'playback': {'material_id': material, 'intent': intent},
              }),
            );
            expect(result['audio_path'], isNull);
            expect(result['source_path'], isNull);
            expect(result['playing'], isFalse);
            expect(result['generation'], greaterThan(0));
            views.add({'label': label, 'view': result});
            return result;
          }

          final initial = await view('snapshot', {'snapshot': {}});
          expect(initial['position_ms'], 650);
          expect(initial['sentence_id'], sentences[1]['sentence_id']);
          final initialGeneration = initial['generation'] as int;
          final selected = await view('select', {
            'select': {'sentence_id': sentences[0]['sentence_id']},
          });
          expect(selected['generation'], greaterThan(initialGeneration));
          await view('mode', {
            'mode': {'mode': 'intensive'},
          });
          await view('rate', {
            'rate': {'rate': 1.5},
          });
          final looped = await view('loop', {
            'loop': {'start_ms': 0, 'end_ms': 300},
          });
          final staleClock = await view('stale-clock', {
            'clock': {'generation': initialGeneration, 'position_ms': 750},
          });
          expect(staleClock['generation'], looped['generation']);
          expect(staleClock['position_ms'], looped['position_ms']);
          final staleEnd = await view('stale-ended', {
            'ended': {'generation': initialGeneration, 'play_until_ms': 400},
          });
          expect(staleEnd['generation'], looped['generation']);
          expect(staleEnd['position_ms'], looped['position_ms']);
          await view('paused-legacy-tick', {
            'tick': {'position_ms': 750},
          });
          await view('pause', {'pause': {}});
          await view('clear-loop', {
            'loop': {'start_ms': null, 'end_ms': null},
          });
          errors['no_media_play'] = await entry.failure({
            'playback': {
              'material_id': material,
              'intent': {'play': {}},
            },
          });
          expect(
            errors['no_media_play']['business_message'],
            contains('choose a media file to play'),
          );
          errors['rate_out_of_range'] = await entry.failure({
            'playback': {
              'material_id': material,
              'intent': {
                'rate': {'rate': 3.0},
              },
            },
          });
          errors['incomplete_ab'] = await entry.failure({
            'playback': {
              'material_id': material,
              'intent': {
                'loop': {'start_ms': 0, 'end_ms': null},
              },
            },
          });
          errors['ab_out_of_sentence'] = await entry.failure({
            'playback': {
              'material_id': material,
              'intent': {
                'loop': {'start_ms': 0, 'end_ms': 500},
              },
            },
          });
          return {
            'material_id': material,
            'bookmark': bookmark,
            'views': views,
            'errors': errors,
            'scope': 'No MediaAssets or player: projections/errors only, no real clock/EOF/audio claim',
          };
        },
        (ffi, rpc) {
          final left = Map<String, dynamic>.from(ffi);
          final right = Map<String, dynamic>.from(rpc);
          List<dynamic> canonicalViews(List<dynamic> source) {
            final tokens = <int, int>{};
            return source.map((item) {
              final raw = _object(item['view']);
              final generation = raw['generation'] as int;
              final role = tokens.putIfAbsent(
                generation,
                () => tokens.length + 1,
              );
              return {
                'label': item['label'],
                'view': {...raw, 'generation': 'opaque-$role'},
              };
            }).toList();
          }

          expect(
            canonicalViews(left.remove('views') as List),
            canonicalViews(right.remove('views') as List),
          );
          final leftReopen = _object(left.remove('reopened_specific'));
          final rightReopen = _object(right.remove('reopened_specific'));
          expect(leftReopen['generation'], greaterThan(0));
          expect(rightReopen['generation'], greaterThan(0));
          expect(
            {...leftReopen, 'generation': 'new-process-token'},
            {...rightReopen, 'generation': 'new-process-token'},
          );
          _sameResults(left, right);
        },
        afterReopen: (entry, outcome) async {
          final restored = _object(
            await entry.query({
              'playback': {
                'material_id': outcome['material_id'],
                'intent': {'snapshot': {}},
              },
            }),
          );
          expect(restored['position_ms'], 650);
          expect(restored['rate'], 1.25);
          expect(restored['playing'], isFalse);
          return restored;
        },
      );
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );

  test(
    'independent FFI/RPC: real missing-audio reading draft and forbidden operations',
    () async {
      const body = 'Original reading only.\nNo audio timeline.';
      await paired(
        'reading-errors',
        [],
        (entry, fixture) async {
          final request = {
            'queue_submit': {
              'command': {
                'text': {
                  'request': {
                    'idempotency_key': _id(1401),
                    'source': utf8.encode(body),
                    'language': 'en',
                    'audio_path': null,
                    'audio_hash': null,
                    'audio_duration_ms': null,
                  },
                },
              },
              'now_ms': _now,
            },
          };
          await entry.query(request);
          final completed = await _job(entry, _id(1401), 'completed');
          expect(await entry.query(request), completed);
          final material = _object(completed['result'])['material_id'];
          final course = await entry.query({
            'course': {'material_id': material},
          });
          expect(course['reading_only'], isTrue);
          expect(
            (course['sentences'] as List).map((s) => s['raw_text']).join(),
            body,
          );
          expect(
            (course['sentences'] as List).every(
              (s) => s['start_ms'] == null && s['end_ms'] == null,
            ),
            isTrue,
          );
          expect(
            await entry.query({
              'export': {'material_id': material},
            }),
            course,
          );
          final sentence = course['sentences'][0]['sentence_id'];
          final errors = <String, dynamic>{};
          errors['reading_playback'] = await entry.failure({
            'playback': {
              'material_id': material,
              'intent': {'snapshot': {}},
            },
          });
          expect(
            errors['reading_playback']['business_message'],
            contains('reading draft has no verified audio timeline'),
          );
          errors['reading_dictation'] = await entry.failure({
            'dictation': {
              'request_id': _id(1402),
              'material_id': material,
              'sentence_id': sentence,
              'input': 'irrelevant',
              'composition_active': false,
              'now_ms': _now,
            },
          });
          errors['reading_rating'] = await entry.failure({
            'rate': {
              'request_id': _id(1403),
              'material_id': material,
              'sentence_id': sentence,
              'rating': 'good',
              'now_ms': _now,
            },
          });
          errors['reading_bookmark'] = await entry.failure({
            'save_playback': {
              'request_id': _id(1404),
              'material_id': material,
              'sentence_id': sentence,
              'position_ms': 0,
              'mode': 'continuous',
              'pending_mode': null,
              'rate': 1.0,
              'now_ms': _now,
            },
          });
          errors['malformed_queue'] = await entry.failure({
            'queue_snapshot': {'extra': true},
          });
          expect(
            errors['malformed_queue']['business_message'],
            'invalid processing queue command',
          );
          errors['unknown_workspace_command'] = await entry.failure({
            'unknown_contract_command': {},
          });
          expect(
            await entry.query({
              'queue_get': {'request_id': _id(1499)},
            }),
            isNull,
          );
          return {
            'completed': completed,
            'course': course,
            'errors': errors,
            'review_queue': await entry.query({
              'review_queue': {'now_ms': _now},
            }),
          };
        },
        _sameResults,
        expectedHttpCalls: 0,
      );
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );

  test(
    'independent FFI/RPC: same-context NotSent original UUID resume',
    () async {
      const source =
          '1\n00:00:00,000 --> 00:00:01,000\nSame original retry context.\n';
      await paired(
        'resume-not-sent',
        [
          [0],
        ],
        (entry, fixture) async {
          final configBefore = jsonEncode(fixture.config);
          final beforeCalls = fixture.receipts.length;
          await fixture.suspend();
          await entry.query(_submit(1501, source));
          final deadline = DateTime.now().add(const Duration(seconds: 10));
          Map<String, dynamic> failed;
          while (true) {
            failed = _object(
              await entry.query({
                'queue_get': {'request_id': _id(1501)},
              }),
            );
            if (failed['state'] == 'awaiting_retry') break;
            if (DateTime.now().isAfter(deadline)) {
              throw StateError('NotSent did not settle: $failed');
            }
            await Future<void>.delayed(const Duration(milliseconds: 10));
          }
          expect(failed['failure']['kind'], 'retryable');
          expect(failed['failure']['code'], 'provider_not_sent');
          expect(fixture.receipts.length, beforeCalls);
          final errors = {
            'stale_resume_revision': await entry.failure({
              'queue_resume': {
                'request_id': _id(1501),
                'expected_revision': (failed['revision'] as int) - 1,
              },
            }),
          };
          await fixture.reopenSameEndpoint();
          expect(jsonEncode(fixture.config), configBefore);
          final resumed = _object(
            await entry.query({
              'queue_resume': {
                'request_id': _id(1501),
                'expected_revision': failed['revision'],
              },
            }),
          );
          expect(resumed['request_id'], _id(1501));
          expect(
            resumed['generation'],
            greaterThan(failed['generation'] as int),
          );
          final completed = await _job(entry, _id(1501), 'completed');
          expect(completed['failure'], isNull);
          expect(await entry.query(_submit(1501, source)), completed);
          return {
            'not_sent': failed,
            'completed': completed,
            'errors': errors,
            'same_endpoint_and_config': true,
            'received_before_resume': 0,
          };
        },
        _sameResults,
      );
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );
}
