import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/workspace/platform.dart';

const _credential = 'LINEWISE_SPEECH_TRANSPORT_FIXTURE';
const _secret = 'synthetic-speech-loopback-only';
const _deadline = Duration(seconds: 8);

Future<void> _untilEvent(
  NativeWorkspaceApi api,
  String id,
  List<Map<String, dynamic>> observed,
  String kind,
) async {
  final timer = Stopwatch()..start();
  while (timer.elapsed < _deadline) {
    observed.addAll(await api.dictationEvents(id).timeout(_deadline));
    expect(
      observed.where((event) => event['kind'] == 'failed'),
      isEmpty,
      reason: jsonEncode(observed),
    );
    if (observed.any((event) => event['kind'] == kind)) return;
    await Future<void>.delayed(const Duration(milliseconds: 20));
  }
  fail('No $kind from actual FFI speech session: ${jsonEncode(observed)}');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final skip = dll == null
      ? 'Set LINEWISE_FFI_LIBRARY to the same-source host library'
      : false;
  late Directory suite;
  final proof = <String, dynamic>{
    'passed': false,
    'scope':
        'Actual NativeWorkspaceApi → FFI → shared speech configuration '
        '→ ElevenLabs protocol on numeric loopback only.',
    'limits': [
      'Synthetic PCM and credential; no microphone, account or external API.',
      'No course processing, scoring or duplicate provider acceptance.',
    ],
  };

  setUpAll(() async {
    if (skip != false) return;
    suite = await Directory('build/native-speech-transport').absolute
        .create(recursive: true);
    suite = await suite.createTemp('actual-');
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
  });

  tearDownAll(() async {
    if (skip != false) return;
    await native.closeSession().timeout(_deadline);
    RustLib.dispose();
    await File('${suite.path}/evidence.json').writeAsString(
      const JsonEncoder.withIndent('  ').convert({'dll': dll, ...proof}),
    );
    // ignore: avoid_print
    print('SPEECH_TRANSPORT_PROOF|${suite.path}');
  });

  test(
    'actual shared speech profile yields partial and final Hello over FFI',
    () async {
      final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      final api = NativeWorkspaceApi(platformIsAndroid: false);
      final events = <Map<String, dynamic>>[];
      final errors = <String>[];
      final receivedAudio = <int>[];
      final commits = <bool>[];
      final connections = <WebSocket>[];
      var authenticated = false;
      var cleaningUp = false;
      final handlerDone = Completer<void>();
      final requests = server.listen((request) async {
        try {
          expect(request.uri.path, '/speech-to-text/realtime');
          expect(request.uri.queryParameters['model_id'], 'scribe_v2_realtime');
          expect(request.uri.queryParameters['audio_format'], 'pcm_16000');
          expect(request.uri.queryParameters['commit_strategy'], 'manual');
          expect(request.headers.value('xi-api-key'), _secret);
          authenticated = true;
          final socket = await WebSocketTransformer.upgrade(request);
          connections.add(socket);
          await for (final message in socket) {
            final frame = Map<String, dynamic>.from(
              jsonDecode(message as String) as Map,
            );
            expect(frame['message_type'], 'input_audio_chunk');
            final audio = base64Decode(frame['audio_base_64'] as String);
            expect(audio, isNotEmpty);
            receivedAudio.addAll(audio);
            final commit = frame['commit'] as bool;
            commits.add(commit);
            socket.add(
              jsonEncode({
                'message_type': commit
                    ? 'committed_transcript'
                    : 'partial_transcript',
                'text': 'Hello',
              }),
            );
          }
        } catch (error, stack) {
          if (!cleaningUp) errors.add('$error\n$stack');
          if (!authenticated) {
            request.response.statusCode = HttpStatus.badRequest;
            await request.response.close();
          }
        } finally {
          if (!handlerDone.isCompleted) handlerDone.complete();
        }
      });
      try {
        await api.open('${suite.path}/speech.sqlite').timeout(_deadline);
        final catalog = await api.speechServicePresets().timeout(_deadline);
        final eleven = catalog.singleWhere(
          (preset) => preset['id'] == 'elevenlabs',
        );
        expect(eleven['realtime_models'], contains('scribe_v2_realtime'));
        await api
            .configure(
              {
                'profiles': <dynamic>[],
                'routes': <String, dynamic>{},
                'speech': {
                  'schema_version': 1,
                  'profiles': [
                    {
                      'id': 'live-loopback',
                      'provider_id': eleven['id'],
                      'model': 'scribe_v2_realtime',
                      'endpoint':
                          'ws://127.0.0.1:${server.port}/speech-to-text/realtime',
                      'credential_refs': {'api_key': _credential},
                      'options': <String, dynamic>{},
                    },
                  ],
                  'routes': {
                    'file_asr': {'kind': 'local_whisper'},
                    'dictation_asr': {
                      'kind': 'cloud',
                      'profile_id': 'live-loopback',
                    },
                  },
                },
              },
              {_credential: _secret},
            )
            .timeout(_deadline);
        final id = await api.startDictation().timeout(_deadline);
        final first = Uint8List.fromList(
          List<int>.generate(3200, (i) => i % 256),
        );
        final last = Uint8List.fromList(
          List<int>.generate(1600, (i) => (i + 7) % 256),
        );
        // The shared client retains the last actual packet for manual commit.
        await api.appendDictationAudio(id, first).timeout(_deadline);
        await api.appendDictationAudio(id, last).timeout(_deadline);
        await _untilEvent(api, id, events, 'draft_replace');
        expect(events.last['text'], 'Hello');
        expect(events.any((event) => event['kind'] == 'completed'), isFalse);
        await api.finishDictation(id).timeout(_deadline);
        await _untilEvent(api, id, events, 'completed');
        expect(
          events.singleWhere((event) => event['kind'] == 'completed')['text'],
          'Hello',
        );
        expect(authenticated, isTrue);
        expect(commits, [false, true]);
        expect(receivedAudio, [...first, ...last]);
        final sequences = events.map((event) => event['seq'] as int).toList();
        expect(sequences.toSet().length, sequences.length);
        expect(sequences, orderedEquals(List<int>.of(sequences)..sort()));
        await api.cancelDictation(id).timeout(_deadline);
        expect(errors, isEmpty);
        proof.addAll({
          'passed': true,
          'provider_id': eleven['id'],
          'model': 'scribe_v2_realtime',
          'authenticated_with_synthetic_fixture': authenticated,
          'audio_bytes_received': receivedAudio.length,
          'commits': commits,
          'events': events,
        });
      } finally {
        cleaningUp = true;
        try {
          await api.closeSession().timeout(_deadline);
        } finally {
          for (final socket in connections) {
            await socket.close().timeout(_deadline);
          }
          await requests.cancel();
          await server.close(force: true);
          if (authenticated) await handlerDone.future.timeout(_deadline);
        }
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(seconds: 45)),
  );
}
