import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/widgets/voice_answer_input.dart';
import 'package:linewise_app/src/workspace/realtime_dictation.dart';

class _Recorder implements DictationRecorder {
  // A native recording stream has an asynchronous cancellation receipt. Model
  // that receipt in this test's zone: a bare controller instead returns the
  // SDK's root-zone Future._nullFuture, which FakeAsync.pump cannot advance.
  late final audio = StreamController<Uint8List>(
    onCancel: () async {
      cancellationReceipts++;
    },
  );
  bool permission = true;
  bool stopped = false;
  bool disposed = false;
  int starts = 0;
  int cancellationReceipts = 0;

  @override
  Future<bool> hasPermission() async => permission;
  @override
  Future<Stream<Uint8List>> start() async {
    starts++;
    return audio.stream;
  }

  @override
  Future<void> stop() async {
    stopped = true;
    unawaited(audio.close());
  }

  @override
  Future<void> dispose() async {
    disposed = true;
  }
}

class _Api implements RealtimeDictationApi {
  final audio = <int>[];
  final events = <Map<String, dynamic>>[];
  int starts = 0;
  int finishes = 0;
  int cancels = 0;
  int audioAtFinish = -1;
  Completer<List<Map<String, dynamic>>>? pendingEvents;
  Object? startFailure;

  @override
  Future<String> startDictation() async {
    starts++;
    if (startFailure case final Object failure) throw failure;
    return 'session-$starts';
  }

  @override
  Future<void> appendDictationAudio(String id, Uint8List pcm) async {
    audio.addAll(pcm);
  }

  @override
  Future<void> finishDictation(String id) async {
    finishes++;
    audioAtFinish = audio.length;
  }

  @override
  Future<void> cancelDictation(String id) async {
    cancels++;
  }

  @override
  Future<List<Map<String, dynamic>>> dictationEvents(String id) async {
    final pending = pendingEvents;
    if (pending != null) return pending.future;
    final batch = List<Map<String, dynamic>>.of(events);
    events.clear();
    return batch;
  }
}

Future<void> _show(
  WidgetTester tester,
  TextEditingController input,
  _Api api,
  _Recorder recorder,
) => tester.pumpWidget(
  MaterialApp(
    home: Scaffold(
      body: VoiceAnswerInput(controller: input, api: api, recorder: recorder),
    ),
  ),
);

class _WaveformCanvas implements Canvas {
  final heights = <double>[];

  @override
  void drawLine(Offset p1, Offset p2, Paint paint) {
    heights.add((p2.dy - p1.dy).abs());
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

CustomPainter _waveformPainter(WidgetTester tester) => tester
    .widget<CustomPaint>(
      find.descendant(
        of: find.byKey(const ValueKey('dictation-waveform')),
        matching: find.byType(CustomPaint),
      ),
    )
    .painter!;

List<double> _barHeights(CustomPainter painter) {
  final canvas = _WaveformCanvas();
  painter.paint(canvas, const Size(320, 44));
  return canvas.heights;
}

Future<void> _deliverPcm(
  WidgetTester tester,
  _Recorder recorder,
  _Api api,
  List<int> bytes,
  int expectedBytes,
) async {
  recorder.audio.add(Uint8List.fromList(bytes));
  // The real pump pauses capture while the prior append is in flight.
  for (var frame = 0; frame < 10; frame++) {
    await tester.pump(const Duration(milliseconds: 1));
    if (api.audio.length == expectedBytes) break;
  }
  expect(api.audio.length, expectedBytes, reason: 'PCM append must complete');
  await tester.pump();
}

void main() {
  testWidgets(
    'waveform below the answer responds only to real PCM and hides on stop',
    (tester) async {
      final input = TextEditingController();
      final api = _Api();
      final recorder = _Recorder();
      await _show(tester, input, api, recorder);
      expect(find.byKey(const ValueKey('dictation-waveform')), findsNothing);
      await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
      await tester.pump();
      final waveform = find.byKey(const ValueKey('dictation-waveform'));
      final answer = find.byKey(const ValueKey('dictation-input'));
      expect(tester.getSize(waveform).width, tester.getSize(answer).width);
      expect(tester.getSize(waveform).height, 44);
      expect(
        tester.getTopLeft(waveform).dy,
        greaterThan(tester.getBottomLeft(answer).dy),
      );
      final noAudio = _waveformPainter(tester);
      expect(_barHeights(noAudio), everyElement(2.0));
      await tester.pump(const Duration(seconds: 1));
      expect(_waveformPainter(tester).shouldRepaint(noAudio), isFalse);
      expect(api.audio, isEmpty);

      await _deliverPcm(tester, recorder, api, [0, 0], 2);
      expect(_barHeights(_waveformPainter(tester)).last, 2.0);
      await _deliverPcm(tester, recorder, api, [0, 1], 4); // PCM16 peak 256.
      final quiet = _barHeights(_waveformPainter(tester));
      expect(quiet.last, greaterThan(10));
      expect(quiet.take(23), everyElement(2.0));
      await _deliverPcm(tester, recorder, api, [0, 64], 6); // PCM16 peak 16384.
      final louder = _barHeights(_waveformPainter(tester));
      expect(louder.last, greaterThan(quiet.last));
      expect(louder[22], quiet.last);
      expect(api.audio, [0, 0, 0, 1, 0, 64]);

      await tester.tap(find.byIcon(Icons.stop));
      await tester.pump();
      expect(waveform, findsNothing);
      expect(api.audioAtFinish, 6);
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
      expect(recorder.disposed, isTrue);
      input.dispose();
    },
  );

  testWidgets(
    'unconfigured dictation explains the missing use without recording or changing the answer',
    (tester) async {
      final input = TextEditingController(text: 'typed answer');
      final api = _Api()
        ..startFailure = const RealtimeDictationFailure(
          'speech.dictation_not_configured',
          '请先在设置中选择实时听写服务。',
        );
      final recorder = _Recorder();
      await _show(tester, input, api, recorder);
      await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
      await tester.pump();
      await tester.pump();
      expect(
        find.textContaining('请到设置的“听写答题语音输入”中选择实时听写模型并保存'),
        findsOneWidget,
      );
      expect(
        find.textContaining('speech.dictation_not_configured'),
        findsNothing,
      );
      expect(recorder.starts, 0);
      expect(api.audio, isEmpty);
      expect(api.finishes, 0);
      expect(input.text, 'typed answer');
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
      input.dispose();
    },
  );

  testWidgets(
    'mic streams real PCM, replaces drafts, stops before final and never submits',
    (tester) async {
      final input = TextEditingController();
      final api = _Api();
      final recorder = _Recorder();
      await _show(tester, input, api, recorder);
      await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
      await tester.pump();
      expect(recorder.starts, 1);
      expect(find.byIcon(Icons.stop), findsOneWidget);
      recorder.audio.add(Uint8List.fromList([0, 16, 0, 32]));
      await tester.pump();
      api.events.add({'seq': 1, 'kind': 'draft_replace', 'text': 'hello'});
      await tester.pump(const Duration(milliseconds: 150));
      expect(input.text, 'hello');
      api.events.add({
        'seq': 2,
        'kind': 'draft_replace',
        'text': 'hello world',
      });
      await tester.pump(const Duration(milliseconds: 150));
      expect(input.text, 'hello world');
      await tester.tap(find.byIcon(Icons.stop));
      await tester.pump();
      expect(recorder.stopped, isTrue);
      expect(api.finishes, 1);
      expect(api.audioAtFinish, 4);
      expect(api.audio, [0, 16, 0, 32]);
      api.events.add({'seq': 3, 'kind': 'completed', 'text': 'Hello world.'});
      await tester.pump(const Duration(milliseconds: 150));
      await tester.pump();
      expect(input.text, 'Hello world.');
      expect(api.cancels, 1);
      expect(recorder.cancellationReceipts, 1);
      expect(find.byIcon(Icons.mic), findsOneWidget);
      // The input owns no submit callback: final text remains editable.
      await tester.enterText(
        find.byKey(const ValueKey('dictation-input')),
        'my answer',
      );
      expect(input.text, 'my answer');
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
      input.dispose();
    },
  );

  testWidgets(
    'manual edits survive new drafts and disposing discards a late reply',
    (tester) async {
      final input = TextEditingController();
      final api = _Api();
      final recorder = _Recorder();
      await _show(tester, input, api, recorder);
      await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
      await tester.pump();
      api.events.add({
        'seq': 1,
        'kind': 'draft_replace',
        'text': 'first draft',
      });
      await tester.pump(const Duration(milliseconds: 150));
      await tester.enterText(
        find.byKey(const ValueKey('dictation-input')),
        'my correction',
      );
      api.events.add({
        'seq': 2,
        'kind': 'draft_replace',
        'text': 'revised draft',
      });
      await tester.pump(const Duration(milliseconds: 150));
      expect(input.text, 'my correction');
      expect(find.textContaining('revised draft'), findsOneWidget);
      api.pendingEvents = Completer<List<Map<String, dynamic>>>();
      await tester.pump(const Duration(milliseconds: 150));
      await tester.pumpWidget(const SizedBox());
      api.pendingEvents!.complete([
        {'seq': 3, 'kind': 'completed', 'text': 'stale final'},
      ]);
      await tester.pump();
      expect(input.text, 'my correction');
      expect(api.cancels, 1);
      expect(recorder.cancellationReceipts, 1);
      expect(recorder.disposed, isTrue);
      input.dispose();
    },
  );

  testWidgets(
    'permission refusal never opens service; service failure preserves answer',
    (tester) async {
      final input = TextEditingController(text: 'typed answer');
      final api = _Api();
      final recorder = _Recorder()..permission = false;
      await _show(tester, input, api, recorder);
      await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
      await tester.pump();
      expect(api.starts, 0);
      expect(
        find.textContaining('microphone_permission_denied'),
        findsOneWidget,
      );
      expect(input.text, 'typed answer');
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
      final activeRecorder = _Recorder();
      await _show(tester, input, api, activeRecorder);
      await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
      await tester.pump();
      api.events.add({
        'seq': 1,
        'kind': 'failed',
        'code': 'quota_exceeded',
        'message': 'Account quota exhausted',
        'http_status': 429,
        'request_id': 'controlled-request-42',
      });
      await tester.pump(const Duration(milliseconds: 150));
      await tester.pump();
      expect(
        find.text(
          'HTTP 429\nquota_exceeded: Account quota exhausted\n服务请求编号：controlled-request-42',
        ),
        findsOneWidget,
      );
      expect(input.text, 'typed answer');
      expect(activeRecorder.stopped, isTrue);
      expect(api.cancels, 1);
      expect(activeRecorder.cancellationReceipts, 1);
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
      input.dispose();
    },
  );

  testWidgets(
    'WS and legacy failures preserve their separate fields without invented status',
    (tester) async {
      final cases = [
        (
          fields: <String, dynamic>{'ws_close_code': 1008},
          code: 'asr.connection_closed',
          message: 'Policy denied',
          expected: 'WS 关闭码：1008\nasr.connection_closed: Policy denied',
        ),
        (
          fields: <String, dynamic>{'ws_message_type': 'auth_error'},
          code: 'invalid_api_key',
          message: 'Original reason',
          expected: 'WS 消息：auth_error\ninvalid_api_key: Original reason',
        ),
        (
          fields: <String, dynamic>{},
          code: 'legacy_error',
          message: 'Original reason',
          expected: 'legacy_error: Original reason',
        ),
      ];
      for (final scenario in cases) {
        final input = TextEditingController(text: 'typed answer');
        final api = _Api();
        final recorder = _Recorder();
        await _show(tester, input, api, recorder);
        await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
        await tester.pump();
        api.events.add({
          'seq': 1,
          'kind': 'failed',
          'code': scenario.code,
          'message': scenario.message,
          ...scenario.fields,
        });
        await tester.pump(const Duration(milliseconds: 150));
        await tester.pump();
        expect(find.text(scenario.expected), findsOneWidget);
        expect(find.textContaining('HTTP'), findsNothing);
        expect(find.textContaining('服务请求编号'), findsNothing);
        expect(input.text, 'typed answer');
        expect(api.cancels, 1);
        await tester.pumpWidget(const SizedBox());
        await tester.pump();
        input.dispose();
      }
    },
  );

  testWidgets('recording stops automatically at sixty seconds', (tester) async {
    final input = TextEditingController();
    final api = _Api();
    final recorder = _Recorder();
    await _show(tester, input, api, recorder);
    await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
    await tester.pump();
    recorder.audio.add(Uint8List.fromList([0, 1]));
    await tester.pump();
    await tester.pump(const Duration(seconds: 60));
    await tester.pump();
    expect(recorder.stopped, isTrue);
    expect(api.finishes, 1);
    expect(find.text('录音已停止，正在接收文字…'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    await tester.pump();
    expect(recorder.disposed, isTrue);
    expect(recorder.cancellationReceipts, 1);
    input.dispose();
  });
}
