import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/echo.dart' as echo;
import 'package:linewise_app/src/rust/api/handshake.dart' as handshake;
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _credential = 'LINEWISE_TRANSPORT_CONTRACT_FIXTURE';
const _secret = 'synthetic-loopback-only';
const _now = 1700000000000;
String _id(int n) => '019a0000-0000-7000-8000-${n.toString().padLeft(12, '0')}';
Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
String _business(String original) =>
    original.split('\n\nStack backtrace:\n').first;
Map<String, dynamic> _result(native.CommandResult result) => {
  'material_id': result.materialId,
  'sentence_count': result.sentenceCount.toInt(),
};

// Only typed transport-to-serde encoding. Every shared Material field is kept;
// false end_estimated is omitted exactly as core SubtitleCue's serde attribute.
Map<String, dynamic> _word(echo.WordSpan word) => {
  'start_ms': word.startMs.toInt(),
  'end_ms': word.endMs.toInt(),
  'text': word.text,
  'confidence': word.confidence,
};
Map<String, dynamic> _subtitle(echo.Subtitle subtitle) => {
  'lang': subtitle.lang,
  'cues': [
    for (final cue in subtitle.cues)
      {
        'id': cue.id.toInt(),
        'start_ms': cue.startMs.toInt(),
        'end_ms': cue.endMs.toInt(),
        if (cue.endEstimated) 'end_estimated': true,
        'text': cue.text,
        'words': cue.words.map(_word).toList(),
      },
  ],
};
Map<String, dynamic> _material(native.Material material) => {
  'material_id': material.materialId,
  'source_hash': material.sourceHash,
  'processing_fingerprint': material.processingFingerprint,
  'raw': _subtitle(material.raw),
  'linear': _subtitle(material.linear),
  'sentences': [
    for (final sentence in material.sentences)
      {
        'id': sentence.id.toInt(),
        'first_cue_index': sentence.firstCueIndex,
        'last_cue_index': sentence.lastCueIndex,
        'start_ms': sentence.startMs.toInt(),
        'end_ms': sentence.endMs.toInt(),
        'raw_text': sentence.rawText,
        'words': sentence.words.map(_word).toList(),
        'fidelity': sentence.fidelity.name,
      },
  ],
};
String _source(String text) => '1\n00:00:00,000 --> 00:00:01,000\n$text\n';
Map<String, dynamic> _request(int id, String text) => {
  'idempotency_key': _id(id),
  'source': utf8.encode(_source(text)),
  'format': 'srt',
  'language': 'en',
  'media_duration_ms': 1000,
};
native.ProcessSubtitleRequest _ffiRequest(int id, String text) =>
    native.ProcessSubtitleRequest(
      idempotencyKey: _id(id),
      source: Uint8List.fromList(utf8.encode(_source(text))),
      format: native.SubtitleFormat.srt,
      language: 'en',
      mediaDurationMs: BigInt.from(1000),
    );
Future<dynamic> _query(Map<String, dynamic> command) async =>
    jsonDecode(await native.workspaceCommand(commandJson: jsonEncode(command)));
Future<Map<String, dynamic>> _observe(Future<dynamic> Function() action) async {
  try {
    return {'result': await action()};
  } on AnyhowException catch (error, stack) {
    return {
      'transport': 'AnyhowException',
      'message': error.message,
      'business_message': _business(error.message),
      'dart_stack': '$stack',
    };
  }
}

/// Public RPC wire only. No replacement business schema or test-only API.
class _Rpc {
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
  Future<Map<String, dynamic>> raw(String method, dynamic params) async {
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
    return done.future.timeout(const Duration(seconds: 15));
  }

  Future<dynamic> call(String method, dynamic params) async {
    final response = await raw(method, params);
    expect(response['error'], isNull, reason: jsonEncode(response));
    return response['result'];
  }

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

class _Fixture {
  _Fixture(this.server, {this.blockFirst = false}) {
    server.listen((request) async {
      try {
        final wire = _map(jsonDecode(await utf8.decoder.bind(request).join()));
        final input = _map(
          jsonDecode(wire['messages'][1]['content'] as String),
        );
        expect(input['operation'], 'group_fragments');
        receipts.add({'phase': phase, 'input': input});
        if (blockFirst && receipts.length == 1) {
          entered.complete();
          await release.future;
        }
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {'content': '{"groups":[[0]]}'},
              },
            ],
          }),
        );
        await request.response.close();
      } catch (error, stack) {
        errors.add('$error\n$stack');
        request.response.statusCode = 500;
        await request.response.close();
      }
    });
  }
  final HttpServer server;
  final bool blockFirst;
  final entered = Completer<void>(), release = Completer<void>();
  final receipts = <Map<String, dynamic>>[], errors = <String>[];
  String phase = '';
  Map<String, dynamic> get config => {
    'profiles': [
      {
        'id': 'transport-contract',
        'endpoint': 'http://127.0.0.1:${server.port}/chat/completions',
        'model': 'explicit-grouping-protocol-fixture',
        'credential_ref': _credential,
        'timeout_ms': 10000,
      },
    ],
    'routes': {'group_fragments': 'transport-contract'},
  };
  Future<void> close() async {
    if (!release.isCompleted) release.complete();
    await server.close(force: true);
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final skip = dll == null || headless == null
      ? 'Set fixed DLL and same-source headless'
      : false;
  late Directory suite;
  final cases = <Map<String, dynamic>>[];
  setUpAll(() async {
    if (skip != false) return;
    suite = await Directory('build/native-transport-contract').absolute
        .create(recursive: true);
    suite = await suite.createTemp('actual-');
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
  });
  tearDownAll(() async {
    if (skip != false) return;
    await native.closeSession();
    RustLib.dispose();
    await File('${suite.path}/evidence.json').writeAsString(
      const JsonEncoder.withIndent('  ').convert({
        'dll': dll,
        'headless': headless,
        'cases': cases,
        'limits': [
          'No Echo stream is subscribed; business events are actual EventLog polling only.',
          'No model, player, GUI, device or external semantic provider. Handshake/begin/cancel have no RPC method equivalents.',
        ],
      }),
    );
    // ignore: avoid_print
    print('TRANSPORT_CONTRACT_PROOF|${suite.path}');
  });

  test('real FFI handshake mismatch, ping sequence and closed-session original errors', () async {
    await native.closeSession();
    final presets = jsonDecode(await native.servicePresets()) as List;
    expect(presets, hasLength(8));
    final reference = _map(
      jsonDecode(
        await native.discoverServiceModels(
          chatEndpoint: 'https://api.upstage.ai/v1/chat/completions',
          apiKey: '',
        ),
      ),
    );
    expect(reference['source'], 'official_reference');
    expect(reference['models'][0]['id'], 'solar-pro4');
    final metadataServer = await HttpServer.bind(
      InternetAddress.loopbackIPv4,
      0,
    );
    Map<String, dynamic>? metadataRequest;
    final metadataHandled = metadataServer.first.then((request) async {
      metadataRequest = {
        'method': request.method,
        'path': request.uri.path,
        'credential_matched_fixture':
            request.headers.value('authorization') == 'Bearer $_secret',
      };
      request.response.headers.contentType = ContentType.json;
      request.response.write(
        jsonEncode({
          'data': [
            {'id': 'actual-metadata-model'},
          ],
        }),
      );
      await request.response.close();
    });
    late Map<String, dynamic> liveModels;
    try {
      liveModels = _map(
        jsonDecode(
          await native.discoverServiceModels(
            chatEndpoint:
                'http://127.0.0.1:${metadataServer.port}/v1/chat/completions',
            apiKey: _secret,
          ),
        ),
      );
      await metadataHandled;
      expect(metadataRequest, {
        'method': 'GET',
        'path': '/v1/models',
        'credential_matched_fixture': true,
      });
      expect(liveModels['models'][0]['id'], 'actual-metadata-model');
    } finally {
      await metadataServer.close(force: true);
    }
    final init = await handshake.init(
      req: handshake.InitRequest(apiVersion: 3),
    );
    expect(init.apiVersion, 3);
    expect(init.capabilities, ['command', 'query', 'event']);
    final mismatch = await _observe(
      () => handshake.init(req: handshake.InitRequest(apiVersion: 999)),
    );
    expect(
      mismatch['business_message'],
      'api_version mismatch: client=999 server=3',
    );
    final first = await handshake.ping(), second = await handshake.ping();
    expect(second.seq, greaterThan(first.seq));
    final closed = <String, dynamic>{
      'begin': await _observe(
        () => native.beginOperation(requestId: _id(5001)),
      ),
      'cancel': await _observe(native.cancelCurrent),
      'get_material': await _observe(
        () => native.getMaterial(materialId: 'missing'),
      ),
      'workspace': await _observe(() => _query({'library': {}})),
      'invalid_begin': await _observe(
        () => native.beginOperation(requestId: 'not-a-uuid'),
      ),
    };
    for (final name in ['begin', 'cancel', 'get_material', 'workspace']) {
      expect(closed[name]['business_message'], 'session is not open');
    }
    expect(
      closed['invalid_begin']['business_message'],
      'request UUID v7 required',
    );
    cases.add({
      'case': 'ffi-lifecycle-handshake',
      'init': {
        'api_version': init.apiVersion,
        'server_version': init.serverVersion,
        'capabilities': init.capabilities,
      },
      'mismatch_original_error': mismatch,
      'ping_sequences': [first.seq.toString(), second.seq.toString()],
      'closed_errors': closed,
      'service_metadata': {
        'presets': presets,
        'reference': reference,
        'loopback_models': liveModels,
        'request': metadataRequest,
      },
      'scope': 'Transport API behavior, not business stage stream acceptance.',
    });
  }, skip: skip);

  test(
    'independent actual get_material and events_since RPC aliases match workspace polling',
    () async {
      final root = await Directory('${suite.path}/aliases').create();
      final fixture = _Fixture(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
      );
      final config = await File('${root.path}/services.json')
          .writeAsString(jsonEncode(fixture.config));
      final out = <String, dynamic>{};
      final caseEvidence = <String, dynamic>{
        'case': 'independent-named-aliases',
        'outcomes': out,
        'http_receipts': fixture.receipts,
        'fixture_errors': fixture.errors,
        'status': 'started',
      };
      cases.add(caseEvidence);
      try {
        fixture.phase = 'ffi';
        await native.openSession(dbPath: '${root.path}/ffi.sqlite');
        final credentialFailures = <String>[];
        for (final invalid in ['', 'synthetic\ninvalid']) {
          final rejected = await _observe(
            () => native.configureServices(
              configJson: jsonEncode(fixture.config),
              secretsJson: jsonEncode({_credential: invalid}),
            ),
          );
          expect(rejected['business_message'], 'settings.invalid_credential');
          credentialFailures.add(rejected['business_message'] as String);
        }
        await native.configureServices(
          configJson: jsonEncode(fixture.config),
          secretsJson: jsonEncode({
            _credential: _secret,
            'unreferenced-empty-version': '',
            'unreferenced-control-version': 'synthetic\ninvalid',
          }),
        );
        caseEvidence['credential_projection'] = {
          'referenced_invalid_rejections': credentialFailures,
          'unused_invalid_versions_ignored': true,
        };
        final imported = await native.processSubtitle(
          request: _ffiRequest(5011, 'Actual alias contract.'),
          nowMs: PlatformInt64Util.from(_now),
        );
        final present = await native.getMaterial(
          materialId: imported.materialId,
        );
        expect(present!.materialId, imported.materialId);
        expect(present.sentences.length, imported.sentenceCount.toInt());
        expect(await native.getMaterial(materialId: 'missing'), isNull);
        final events = await _query({
          'events_since': {'seq': 0},
        }) as List;
        expect(events, isNotEmpty);
        final seq = events.first['seq'] as int;
        final increment = await _query({
          'events_since': {'seq': seq},
        });
        expect(increment, events.where((v) => v['seq'] > seq).toList());
        expect(
          await _query({
            'events_since': {'seq': events.last['seq']},
          }),
          isEmpty,
        );
        out['ffi'] = {
          'material': _material(present),
          'missing': null,
          'events': events,
          'increment': increment,
        };
        await native.closeSession();
        fixture.phase = 'rpc';
        final rpc = await _Rpc.open(
          headless!,
          '${root.path}/rpc.sqlite',
          config,
        );
        try {
          final importedRpc = await rpc.call(
            'process_subtitle',
            _request(5011, 'Actual alias contract.'),
          );
          expect(importedRpc, _result(imported));
          final material = await rpc.call('get_material', {
            'material_id': imported.materialId,
          });
          final missing = await rpc.call('get_material', {
            'material_id': 'missing',
          });
          final directEvents = await rpc.call('events_since', {'seq': 0});
          expect(
            await rpc.call('workspace_command', {
              'events_since': {'seq': 0},
            }),
            directEvents,
          );
          final directIncrement = await rpc.call('events_since', {'seq': seq});
          expect(
            await rpc.call('workspace_command', {
              'events_since': {'seq': seq},
            }),
            directIncrement,
          );
          expect(
            await rpc.call('events_since', {'seq': events.last['seq']}),
            isEmpty,
          );
          out['rpc'] = {
            'material': material,
            'missing': missing,
            'events': directEvents,
            'increment': directIncrement,
          };
          expect(out['rpc'], out['ffi']);
        } finally {
          await rpc.close();
        }
        expect(fixture.receipts.length, 2);
        expect(fixture.receipts[0]['input'], fixture.receipts[1]['input']);
        expect(fixture.errors, isEmpty);
        caseEvidence['status'] = 'passed';
      } catch (error, stack) {
        caseEvidence['status'] = 'failed';
        caseEvidence['error'] = '$error';
        caseEvidence['stack'] = '$stack';
        rethrow;
      } finally {
        await native.closeSession();
        await fixture.close();
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(seconds: 45)),
  );

  test(
    'actual legacy begin/cancel does not reset an active cancellation or cancel the next UUID',
    () async {
      final root = await Directory('${suite.path}/cancellation').create();
      final fixture = _Fixture(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
        blockFirst: true,
      );
      final observed = <String, dynamic>{
        'case': 'legacy-cancellation-isolation',
        'http_receipts': fixture.receipts,
        'fixture_errors': fixture.errors,
      };
      cases.add(observed);
      Future<Map<String, dynamic>> job(int id) async => _map(
        await _query({
          'queue_get': {'request_id': _id(id)},
        }),
      );
      Future<Map<String, dynamic>> process(int id, String text) => _observe(
        () async => _result(
          await native.processSubtitle(
            request: _ffiRequest(id, text),
            nowMs: PlatformInt64Util.from(_now),
          ),
        ),
      );
      try {
        await native.openSession(dbPath: '${root.path}/state.sqlite');
        await native.configureServices(
          configJson: jsonEncode(fixture.config),
          secretsJson: jsonEncode({_credential: _secret}),
        );
        await native.beginOperation(requestId: _id(5021));
        final first = process(5021, 'First active request.');
        await fixture.entered.future.timeout(const Duration(seconds: 10));
        observed['first_before_cancel'] = await job(5021);
        expect(observed['first_before_cancel']['state'], 'active');
        await native.cancelCurrent();
        await native.beginOperation(requestId: _id(5022));
        final second = process(5022, 'Next independent request.');
        // Observe actual admission; never assume a future has already enqueued.
        final deadline = DateTime.now().add(const Duration(seconds: 10));
        dynamic queued;
        do {
          queued = await _query({
            'queue_get': {'request_id': _id(5022)},
          });
          if (queued != null) break;
          if (DateTime.now().isAfter(deadline)) {
            throw StateError('Second request not admitted');
          }
          await Future<void>.delayed(const Duration(milliseconds: 5));
        } while (true);
        observed['second_while_first_http_blocked'] = queued;
        expect(queued['state'], 'queued');
        await native.beginOperation(requestId: _id(5022));
        observed['first_after_begin_second'] = await job(5021);
        expect(
          observed['first_after_begin_second']['cancel_requested'],
          isTrue,
        );
        fixture.release.complete();
        final firstOutcome = await first.timeout(const Duration(seconds: 15));
        final secondOutcome = await second.timeout(const Duration(seconds: 15));
        observed['first_outcome'] = firstOutcome;
        observed['second_outcome'] = secondOutcome;
        expect(firstOutcome['business_message'], 'Cancelled');
        expect(secondOutcome['result'], isA<Map<String, dynamic>>());
        observed['first_final'] = await job(5021);
        observed['second_final'] = await job(5022);
        expect(observed['first_final']['state'], 'cancelled');
        expect(observed['second_final']['state'], 'completed');
        final callsBeforeReplay = fixture.receipts.length;
        expect(await process(5022, 'Next independent request.'), secondOutcome);
        expect(fixture.receipts.length, callsBeforeReplay);
        await native.beginOperation(requestId: _id(5023));
        await native.cancelCurrent();
        observed['pre_admission_cancel_outcome'] = await process(
          5023,
          'Explicitly restarted original UUID.',
        );
        expect(
          observed['pre_admission_cancel_outcome']['business_message'],
          'Cancelled',
        );
        expect(
          await _query({
            'queue_get': {'request_id': _id(5023)},
          }),
          isNull,
        );
        expect(fixture.receipts.length, callsBeforeReplay);
        await native.beginOperation(requestId: _id(5023));
        observed['explicit_begin_same_uuid_result'] = await process(
          5023,
          'Explicitly restarted original UUID.',
        );
        expect(
          observed['explicit_begin_same_uuid_result']['result'],
          isA<Map<String, dynamic>>(),
        );
        observed['explicit_begin_same_uuid_job'] = await job(5023);
        expect(observed['explicit_begin_same_uuid_job']['state'], 'completed');
        expect(fixture.receipts.length, 3);
        expect(fixture.errors, isEmpty);
        observed['status'] = 'passed';
      } catch (error, stack) {
        observed['status'] = 'failed';
        observed['error'] = '$error';
        observed['stack'] = '$stack';
        rethrow;
      } finally {
        if (!fixture.release.isCompleted) fixture.release.complete();
        await native.closeSession();
        await fixture.close();
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );
}
