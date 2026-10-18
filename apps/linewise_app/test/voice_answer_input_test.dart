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

  @override
  Future<String> startDictation() async {
    starts++;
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

void main() {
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
      });
      await tester.pump(const Duration(milliseconds: 150));
      await tester.pump();
      expect(
        find.text('quota_exceeded: Account quota exhausted'),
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
