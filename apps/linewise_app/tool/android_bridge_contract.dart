/// Explicit Android profile-only diagnostic target. No model, FGS or player.
/// Build with build_profile_proof.py --target tool/android_bridge_contract.dart.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show AnyhowException, PlatformInt64Util;
import 'package:path_provider/path_provider.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/api/echo.dart' as echo;
import 'package:linewise_app/src/rust/api/events.dart' as health;
import 'package:linewise_app/src/rust/api/handshake.dart' as handshake;
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/api/workspace_events.dart' as typed;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _sourceSha = String.fromEnvironment('LINEWISE_BRIDGE_SOURCE_SHA');
void _require(bool value, String message) {
  if (!value) throw StateError(message);
}

Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

Future<String> _sha(File file) async {
  // Identity IO only; no package/model probing or external network. Always
  // await this exact short-lived child, including nonzero exit diagnostics.
  final result = await Process.run('/system/bin/toybox', [
    'sha256sum',
    file.path,
  ]);
  _require(result.exitCode == 0, 'Diagnostic SHA process failed');
  final value = (result.stdout as String).split(RegExp(r'\s+')).first;
  _require(RegExp(r'^[0-9a-f]{64}$').hasMatch(value), 'Invalid SHA output');
  return value;
}

// Full field comparison, including optional/missing keys. Values never appear
// in a mismatch diagnostic: the getter fixture may contain private source text.
void _equal(dynamic left, dynamic right, [String path = r'$']) {
  if (left is Map && right is Map) {
    _require(left.length == right.length, 'Map shape mismatch at $path');
    for (final key in left.keys) {
      _require(right.containsKey(key), 'Missing key at $path.$key');
      _equal(left[key], right[key], '$path.$key');
    }
  } else if (left is List && right is List) {
    _require(left.length == right.length, 'List shape mismatch at $path');
    for (var i = 0; i < left.length; i++) {
      _equal(left[i], right[i], '$path[$i]');
    }
  } else {
    _require(left == right, 'Value mismatch at $path');
  }
}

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
Map<String, dynamic> _material(native.Material value) => {
  'material_id': value.materialId,
  'source_hash': value.sourceHash,
  'processing_fingerprint': value.processingFingerprint,
  'raw': _subtitle(value.raw),
  'linear': _subtitle(value.linear),
  'sentences': [
    for (final sentence in value.sentences)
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
int _bits(num value) => (ByteData(
  4,
)..setFloat32(0, value.toDouble(), Endian.little)).getUint32(0, Endian.little);
Map<String, dynamic> _confidenceBits(
  Map<String, dynamic> value,
  List<Map<String, dynamic>> evidence,
  String representation,
) {
  final result = _map(jsonDecode(jsonEncode(value)));
  void words(List<dynamic> words, String path) {
    for (var i = 0; i < words.length; i++) {
      final word = _map(words[i]);
      final probability = word['confidence'] as num;
      _require(
        probability.toDouble().isFinite,
        'Nonfinite confidence at $path',
      );
      final bits = _bits(probability);
      evidence.add({
        'representation': representation,
        'path': '$path[$i]',
        'original_numeric_value': probability,
        'ieee754_binary32_bits': bits,
      });
      word['confidence'] = {'ieee754_binary32_bits': bits};
      words[i] = word;
    }
  }

  for (final track in ['raw', 'linear']) {
    final cues = result[track]['cues'] as List;
    for (var i = 0; i < cues.length; i++) {
      words(cues[i]['words'] as List, '$track.cues[$i].words');
    }
  }
  final sentences = result['sentences'] as List;
  for (var i = 0; i < sentences.length; i++) {
    words(sentences[i]['words'] as List, 'sentences[$i].words');
  }
  return result;
}

Map<String, dynamic> _event(typed.WorkspaceEvent event) => {
  'seq': event.seq.toInt(),
  'event': switch (event.event) {
    typed.WorkspaceEventKind_ImportStarted() => {'kind': 'import_started'},
    typed.WorkspaceEventKind_TaskStageChanged(:final stage, :final percent) => {
      'kind': 'task_stage_changed',
      'stage': switch (stage) {
        typed.ProcessingStage.export_ => 'export',
        _ => stage.name,
      },
      'percent': percent,
    },
    typed.WorkspaceEventKind_MaterialReady(:final materialId) => {
      'kind': 'material_ready',
      'material_id': materialId,
    },
  },
};

class _Events {
  _Events(int after) {
    subscription = typed
        .subscribeWorkspaceEvents(afterSeq: BigInt.from(after))
        .listen(
          (batch) {
            batches.add(batch.map(_event).toList());
            _signal();
          },
          onError: (Object error, StackTrace stack) {
            errors.add('$error\n$stack');
            _signal();
          },
          onDone: () {
            done.complete();
            _signal();
          },
        );
  }
  late final StreamSubscription<List<typed.WorkspaceEvent>> subscription;
  final batches = <List<Map<String, dynamic>>>[], errors = <String>[];
  final done = Completer<void>();
  var changed = Completer<void>();
  List<Map<String, dynamic>> get events => batches.expand((v) => v).toList();
  int get empty => batches.where((v) => v.isEmpty).length;
  void _signal() {
    final old = changed;
    changed = Completer<void>();
    old.complete();
  }

  Future<void> until(bool Function() predicate) async {
    final deadline = DateTime.now().add(const Duration(seconds: 12));
    while (!predicate()) {
      _require(
        errors.isEmpty && !done.isCompleted,
        'Event stream closed/failed',
      );
      final remaining = deadline.difference(DateTime.now());
      _require(!remaining.isNegative, 'Event stream predicate timed out');
      await changed.future.timeout(remaining);
    }
  }

  Future<void> ready(String id) =>
      until(() => events.any((event) => event['event']['material_id'] == id));
  Map<String, dynamic> get evidence => {
    'batches': batches,
    'empty_batches': empty,
    'native_stream_done': done.isCompleted,
    'errors': errors,
  };
}

Future<List<dynamic>> _poll(int seq) async => jsonDecode(
  await native.workspaceCommand(
    commandJson: jsonEncode({
      'events_since': {'seq': seq},
    }),
  ),
) as List;

/// Shared host/device transport startup probe. Deliberately invalid media
/// inputs test registered entrypoints and original errors, not model execution.
/// Caller owns RustLib initialization and provides an unused private DB path.
Future<Map<String, dynamic>> probeBridgeEntrypoints(String dbPath) async {
  final seen = <String, String>{'init_app': 'RustLib.init completed'};
  Future<void> rejection(
    String name,
    String expected,
    Future<dynamic> Function() action,
  ) async {
    try {
      await action().timeout(const Duration(seconds: 8));
    } on AnyhowException catch (error) {
      final message = error.message.split('\n\nStack backtrace:\n').first;
      _require(message == expected, 'Unexpected original error for $name');
      seen[name] = 'expected_rejection: $message';
      return;
    }
    throw StateError('$name did not return the expected original error');
  }

  await rejection(
    'init_mismatch',
    'api_version mismatch: client=4 server=3',
    () => handshake.init(req: const handshake.InitRequest(apiVersion: 4)),
  );
  final init = await handshake.init(
    req: const handshake.InitRequest(apiVersion: 3),
  );
  _require(init.apiVersion == 3, 'Startup API mismatch');
  seen['init'] = 'api3';
  final before = await handshake.ping();
  final beat = await health.subscribeEvents().first.timeout(
    const Duration(seconds: 4),
  );
  final after = await handshake.ping();
  _require(
    beat is health.AppEvent_Echo &&
        beat.payload == 'echo' &&
        before.seq < beat.seq &&
        beat.seq < after.seq,
    'Health sequence/stream mismatch',
  );
  seen['ping'] = 'monotonic';
  seen['subscribe_events'] = 'real health stream, first receiver cancelled';
  final wide = (BigInt.one << 63) + BigInt.from(17);
  const text = '中文 أهلاً कि 👩‍💻 e\u0301';
  final echoed = await echo.echoSubtitle(
    req: echo.EchoSubtitleRequest(
      subtitle: echo.Subtitle(
        lang: 'und',
        cues: [
          echo.SubtitleCue(
            id: wide,
            startMs: BigInt.zero,
            endMs: BigInt.from(1000),
            endEstimated: true,
            text: text,
            words: [
              echo.WordSpan(
                startMs: BigInt.zero,
                endMs: BigInt.from(1000),
                text: text,
                confidence: .75,
              ),
            ],
          ),
        ],
      ),
    ),
  );
  final cue = echoed.cues.single;
  _require(
    cue.id == wide &&
        cue.text == text &&
        cue.endEstimated &&
        cue.words.single.confidence == .75,
    'Unicode/u64/optional echo mismatch',
  );
  seen['echo_subtitle'] =
      'Unicode, u64 above signed max, f32, bool and nested vector';
  final presets = jsonDecode(await native.servicePresets()) as List;
  _require(presets.isNotEmpty, 'Text catalog missing');
  seen['service_presets'] = 'offline catalog';
  final speech = jsonDecode(await native.speechServicePresets()) as List;
  _require(
    speech.any((p) => p['id'] == 'elevenlabs'),
    'Speech catalog missing',
  );
  seen['speech_service_presets'] = 'offline catalog';
  final metadata = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
  var metadataCalls = 0;
  final handled = metadata.first.then((request) async {
    metadataCalls++;
    _require(
      request.method == 'GET' &&
          request.uri.path == '/v1/models' &&
          request.headers.value('authorization') ==
              'Bearer startup-loopback-only',
      'Unexpected metadata request',
    );
    request.response.headers.contentType = ContentType.json;
    request.response.write('{"data":[{"id":"startup-fixture-model"}]}');
    await request.response.close();
  });
  try {
    final models = _map(
      jsonDecode(
        await native.discoverServiceModels(
          chatEndpoint: 'http://127.0.0.1:${metadata.port}/v1/chat/completions',
          apiKey: 'startup-loopback-only',
        ),
      ),
    );
    await handled;
    _require(
      (models['models'] as List).single['id'] == 'startup-fixture-model' &&
          metadataCalls == 1,
      'Metadata model/call count mismatch',
    );
    seen['discover_service_models'] = 'one authenticated numeric-loopback GET';
  } finally {
    await metadata.close(force: true);
  }
  await native.openSession(dbPath: dbPath);
  seen['open_session'] = 'owned SQLite only';
  try {
    await native.configureServices(
      configJson: '{"profiles":[],"routes":{}}',
      secretsJson: '{}',
    );
    seen['configure_services'] = 'explicit offline empty routes';
    final key = const Uuid().v7();
    await native.beginOperation(requestId: key);
    seen['begin_operation'] = 'valid UUID v7';
    await native.cancelCurrent();
    seen['cancel_current'] = 'empty owned session, no native work';
    await native.beginOperation(requestId: const Uuid().v7());
    await rejection(
      'start_dictation',
      'speech.dictation_not_configured',
      () => native.startDictation(),
    );
    await rejection(
      'append_dictation_audio',
      'speech.session_closed',
      () => native.appendDictationAudio(
        sessionId: 'startup-missing-session',
        pcm: Uint8List.fromList([1, 0, 26, 0]),
      ),
    );
    await rejection(
      'finish_dictation',
      'speech.session_closed',
      () => native.finishDictation(sessionId: 'startup-missing-session'),
    );
    await rejection(
      'dictation_events',
      'speech.session_closed',
      () => native.dictationEvents(sessionId: 'startup-missing-session'),
    );
    await native.cancelDictation(sessionId: 'startup-missing-session');
    seen['cancel_dictation'] = 'idempotent missing-session cancellation';
    final now = PlatformInt64Util.from(1700000000000);
    await rejection(
      'prepare_course',
      'invalid course preparation request',
      () => native.prepareCourse(requestJson: '{}', nowMs: now),
    );
    await rejection(
      'attach_audio',
      'invalid media attachment request',
      () => native.attachAudio(requestJson: '{}', nowMs: now),
    );
    await rejection(
      'process_audio',
      'invalid audio import request',
      () => native.processAudio(
        requestJson: '{}',
        whisperConfigJson: '{}',
        nowMs: now,
      ),
    );
    await rejection(
      'import_local_transcript',
      'invalid local speech response import',
      () => native.importLocalTranscript(requestJson: '{}', nowMs: now),
    );
    await rejection(
      'process_text',
      'invalid text import request',
      () => native.processText(
        requestJson: '{}',
        alignmentConfigJson: null,
        nowMs: now,
      ),
    );
  } finally {
    await native.closeSession();
    seen['close_session'] = 'owned session closed';
  }
  return {
    'status': 'passed',
    'entrypoints': seen,
    'metadata_loopback_calls': metadataCalls,
    'native_model_execution': false,
    'microphone_or_real_provider': false,
    'limits': 'Media/model and dictation errors prove transport registration and original error propagation, not successful inference or microphone behavior.',
  };
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final route = Uri.tryParse(
    WidgetsBinding.instance.platformDispatcher.defaultRouteName,
  );
  _require(
    Platform.isAndroid && route?.path == '/bridge-contract',
    'Explicit Android diagnostic route required',
  );
  final runId = route!.queryParameters['run_id'] ?? '';
  final expectedManifestSha = route.queryParameters['fixture_sha'] ?? '';
  _require(
    RegExp(r'^[a-z0-9][a-z0-9_-]{0,63}$').hasMatch(runId),
    'Invalid run ID',
  );
  _require(
    RegExp(r'^[0-9a-f]{64}$').hasMatch(_sourceSha),
    'Build source SHA required',
  );
  _require(
    RegExp(r'^[0-9a-f]{64}$').hasMatch(expectedManifestSha),
    'Fixture SHA required',
  );
  final support = await getApplicationSupportDirectory();
  final input = Directory('${support.path}/bridge-contract-inputs/$runId');
  final root = Directory('${support.path}/bridge-contract-proofs/$runId');
  _require(!root.existsSync(), 'Use a fresh proof ID');
  await root.create(recursive: true);
  final proof = File('${root.path}/android_bridge_contract.json');
  final report = <String, dynamic>{
    'run_id': runId,
    'status': 'started',
    'api_version_requested': 3,
    'diagnostic_target': 'tool/android_bridge_contract.dart',
    'source_sha256': _sourceSha,
    'default_release_gui_acceptance': false,
    'model_inference_calls': 0,
    'native_fgs_prepare_calls': 0,
    'real_provider_credentials_used': false,
    'phase': 'fixture',
    'errors': <String>[],
  };
  Future<void> save() => proof.writeAsString(
    const JsonEncoder.withIndent('  ').convert(report),
    flush: true,
  );
  runApp(
    const MaterialApp(
      home: Scaffold(
        body: Center(
          child: Text('API 3 bridge diagnostic — no model or media runtime'),
        ),
      ),
    ),
  );
  HttpServer? server;
  final observers = <_Events>[];
  var initialized = false;
  final entered = Completer<void>(), release = Completer<void>();
  final fixtureErrors = <String>[], fixtureInputs = <dynamic>[];
  try {
    await save();
    final manifestFile = File('${input.path}/fixture.json');
    _require(
      await _sha(manifestFile) == expectedManifestSha,
      'Fixture manifest checksum mismatch',
    );
    final manifest = _map(jsonDecode(await manifestFile.readAsString()));
    _require(
      manifest['run_id'] == runId && manifest['version'] == 1,
      'Fixture identity mismatch',
    );
    _require(
      manifest['diagnostic_source_sha256'] == _sourceSha,
      'Compiled diagnostic source mismatch',
    );
    final sourceDb = File('${input.path}/getter-input.sqlite');
    final expectedFile = File('${input.path}/getter-expected.json');
    _require(
      await _sha(sourceDb) == manifest['database']['sha256'],
      'Fixture DB checksum mismatch',
    );
    _require(
      await _sha(expectedFile) == manifest['expected_material']['sha256'],
      'Expected material checksum mismatch',
    );
    report['fixture'] = manifest;
    report['fixture_sha256'] = expectedManifestSha;
    await RustLib.init();
    initialized = true;
    final version = await handshake.init(
      req: handshake.InitRequest(apiVersion: 3),
    );
    _require(version.apiVersion == 3, 'Actual API 3 handshake failed');
    report['actual_api_version'] = version.apiVersion;
    report['server_version'] = version.serverVersion;
    report['phase'] = 'startup_channels';
    await save();
    report['startup_channels'] = await probeBridgeEntrypoints(
      '${root.path}/startup.sqlite',
    );
    // Pure getter of a completed owned copy: never configure a provider here.
    report['phase'] = 'getter';
    await save();
    final getterDb = File('${root.path}/getter.sqlite');
    await sourceDb.copy(getterDb.path);
    await native.openSession(dbPath: getterDb.path);
    final expected = _map(jsonDecode(await expectedFile.readAsString()));
    final value = await native.getMaterial(
      materialId: manifest['material_id'] as String,
    );
    _require(value != null, 'Saved material missing');
    final numeric = <Map<String, dynamic>>[];
    _equal(
      _confidenceBits(expected, numeric, 'stored_json'),
      _confidenceBits(_material(value!), numeric, 'typed_android'),
    );
    _require(
      numeric.isNotEmpty && manifest['raw_word_count'] == 34,
      'Nonempty real word fixture required',
    );
    final missing = await native.getMaterial(materialId: 'missing-material');
    _require(missing == null, 'Missing material must be null');
    report['getter'] = {
      'all_material_fields_equal_at_declared_f32_bits': true,
      'missing_result': missing,
      'confidence_observations': numeric,
      'stored_and_typed_confidence_occurrences': numeric.length,
      'no_configure_import_model_or_http_in_getter_phase': true,
    };
    await native.closeSession();
    _require(
      await _sha(sourceDb) == manifest['database']['sha256'],
      'Read-only original fixture DB changed',
    );
    _require(
      await _sha(expectedFile) == manifest['expected_material']['sha256'],
      'Expected JSON changed',
    );
    report['phase'] = 'business_events';
    await save();
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    var block = true;
    server.listen((request) async {
      try {
        final wire = _map(jsonDecode(await utf8.decoder.bind(request).join()));
        final business = _map(
          jsonDecode(wire['messages'][1]['content'] as String),
        );
        _require(
          business['operation'] == 'group_fragments' &&
              (business['cues'] as List).length == 1,
          'Unexpected fixture request',
        );
        fixtureInputs.add(business);
        if (block) {
          block = false;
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
        fixtureErrors.add('$error\n$stack');
        request.response.statusCode = 500;
        await request.response.close();
      }
    });
    final config = {
      'profiles': [
        {
          'id': 'bridge-event-fixture',
          'endpoint': 'http://127.0.0.1:${server.port}/chat/completions',
          'model': 'explicit-singleton-fixture',
          'credential_ref': 'fixture-only',
          'timeout_ms': 10000,
        },
      ],
      'routes': {'group_fragments': 'bridge-event-fixture'},
    };
    Future<void> open(String name) async {
      await native.openSession(dbPath: '${root.path}/$name.sqlite');
      await native.configureServices(
        configJson: jsonEncode(config),
        secretsJson: jsonEncode({'fixture-only': 'synthetic-loopback-only'}),
      );
    }

    Future<native.CommandResult> importFixture(String text) async {
      final id = const Uuid().v7();
      final request = {'idempotency_key': id, 'source': text};
      await File('${root.path}/request-$id.json')
          .writeAsString(jsonEncode(request), flush: true);
      return native.processSubtitle(
        request: native.ProcessSubtitleRequest(
          idempotencyKey: id,
          source: Uint8List.fromList(
            utf8.encode('1\n00:00:00,000 --> 00:00:01,000\n$text\n'),
          ),
          format: native.SubtitleFormat.srt,
          language: 'en',
          mediaDurationMs: BigInt.from(1000),
        ),
        nowMs: PlatformInt64Util.from(DateTime.now().millisecondsSinceEpoch),
      );
    }

    await open('events-first');
    final live = _Events(0);
    observers.add(live);
    await live.until(() => live.empty > 0);
    _require(
      live.events.isEmpty && (await _poll(0)).isEmpty,
      'Idle batch fabricated an event',
    );
    final importing = importFixture('Synthetic typed event first sentence.');
    await entered.future.timeout(const Duration(seconds: 12));
    await live.until(
      () => live.events.any((e) => e['event']['kind'] == 'task_stage_changed'),
    );
    _require(
      !release.isCompleted,
      'Live observation must precede HTTP response',
    );
    release.complete();
    final first = await importing;
    await live.ready(first.materialId);
    final originalEvents = await _poll(0);
    _equal(live.events, originalEvents);
    _require(
      originalEvents.first['seq'] == 1,
      'Original sequence must begin at one',
    );
    final cursor = originalEvents.first['seq'] as int;
    final backlog = _Events(cursor);
    observers.add(backlog);
    await backlog.ready(first.materialId);
    _equal(backlog.events, await _poll(cursor));
    final emptyBefore = live.empty;
    await live.until(() => live.empty > emptyBefore);
    _equal(await _poll(0), originalEvents);
    final cancelled = _Events(0);
    observers.add(cancelled);
    await cancelled.ready(first.materialId);
    await cancelled.subscription.cancel();
    final cancelledBatchCount = cancelled.batches.length;
    await native.closeSession();
    await open('events-second');
    _require((await _poll(0)).isEmpty, 'New session inherited old events');
    final fresh = _Events(0);
    observers.add(fresh);
    final second = await importFixture(
      'Synthetic typed event second sentence.',
    );
    await fresh.ready(second.materialId);
    await live.done.future.timeout(const Duration(seconds: 4));
    await backlog.done.future.timeout(const Duration(seconds: 4));
    _equal(fresh.events, await _poll(0));
    _equal(live.events, originalEvents);
    _require(
      fresh.events.first['seq'] == 1 && first.materialId != second.materialId,
      'New session sequence/material identity mismatch',
    );
    _require(
      cancelled.batches.length == cancelledBatchCount,
      'Cancelled receiver got late events',
    );
    _require(
      !live.events.any((e) => e['event']['material_id'] == second.materialId),
      'Old stream attached to new session',
    );
    _require(
      fixtureInputs.length == 2 && fixtureErrors.isEmpty,
      'Unexpected fixture dispatch count/error',
    );
    report['events'] = {
      'live': live.evidence,
      'backlog': backlog.evidence,
      'cancelled': cancelled.evidence,
      'fresh': fresh.evidence,
      'original_poll': originalEvents,
      'second_poll': await _poll(0),
      'http_fixture_calls': fixtureInputs.length,
      'fixture_errors': fixtureErrors,
      'fixture_inputs': fixtureInputs,
      'live_before_response': true,
      'empty_batches_preserve_seq': true,
      'backlog_exact_original_seq': true,
      'close_reopen_isolated': true,
    };
    final startup = _map(report['startup_channels']);
    report['ffi_entrypoints_seen'] = [
      ..._map(startup['entrypoints']).keys
          .where((name) => name != 'init_mismatch'),
      'get_material',
      'process_subtitle',
      'subscribe_workspace_events',
      'workspace_command',
    ]..sort();
    _require(
      (report['ffi_entrypoints_seen'] as List).toSet().length == 27,
      'Startup entrypoint coverage mismatch',
    );
    report['status'] = 'passed';
    report['phase'] = 'complete';
  } catch (error, stack) {
    report['status'] = 'failed';
    (report['errors'] as List).add('$error\n$stack');
  } finally {
    if (!release.isCompleted) release.complete();
    for (final observer in observers) {
      await observer.subscription.cancel();
    }
    if (initialized) {
      await native.closeSession();
      RustLib.dispose();
    }
    await server?.close(force: true);
    await save();
    // No course text, paths, credential values or confidence-body dump in logcat.
    // ignore: avoid_print
    print('LINEWISE_ANDROID_BRIDGE_CONTRACT|$runId|${report['status']}');
  }
}
