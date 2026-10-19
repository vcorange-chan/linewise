import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/pages/progress_page.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/pages/study_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/widgets/voice_answer_input.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/realtime_dictation.dart';
import 'package:linewise_app/src/workspace/ui.dart';

// Reuse the populated_viewport/speech_settings facts. This checks production
// widgets with declared fixtures, without native IO, service calls or hardware.
class _LayoutApi implements WorkspaceApi, SpeechServiceCatalog {
  Never unexpected() => throw StateError('Layout must not dispatch native IO');
  @override
  Future<void> open(String path) async => unexpected();
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> keys,
  ) async => unexpected();
  @override
  Future<dynamic> query(Map<String, dynamic> command) async => unexpected();
  @override
  Future<dynamic> write(PendingWrite request) async => unexpected();
  @override
  Future<List<Map<String, dynamic>>> speechServicePresets() async => [
    {
      'id': 'fixture-cloud',
      'label': '测试语音供应商',
      'file_models': ['file-model'],
      'realtime_models': ['live-model'],
      'credential_fields': [
        {'id': 'api_key', 'label': '语音测试密钥'},
      ],
      'option_fields': <dynamic>[],
      'file_endpoint': 'https://fixture.invalid/file',
      'realtime_endpoint': 'wss://fixture.invalid/live',
    },
  ];
}

// ShellPage normally opens storage on mount. Keep that IO boundary fake while
// exercising the production shell, page, recorder adapter and scroll layout.
class _LayoutWorkspace extends WorkspaceController {
  _LayoutWorkspace({
    required super.api,
    required super.root,
    required super.outbox,
    required super.loadSecrets,
    required super.queueProcessing,
  });

  @override
  Future<void> start() async {}
}

WorkspaceController _workspace({WorkspaceApi? api}) =>
    _LayoutWorkspace(
        api: api ?? _LayoutApi(),
        root: Directory('build/unused-small-screen'),
        outbox: RequestOutbox(
          Directory('build/unused-small-screen/outbox'),
          newId: () => 'unused',
        ),
        loadSecrets: () async => <String, String>{},
        queueProcessing: true,
      )
      ..ready = true
      ..serviceSettingsLoaded = true
      ..learningSettingsLoaded = true
      ..desiredRetention = .93
      ..studyLimits = {'new_per_day': 7, 'review_per_day': 11}
      ..serviceConfig = {
        'profiles': [
          {
            'id': 'chat',
            'credential_ref': 'chat-key',
            'endpoint': 'https://fixture.invalid/chat/completions',
            'model': 'organization/a-long-compatible-model-name-with-version-20261018',
          },
        ],
        'routes': {
          for (final operation in [
            'group_fragments',
            'rewrite_sentence',
            'verify_equivalence',
            'translate',
          ])
            operation: 'chat',
        },
        'speech': {
          'schema_version': 1,
          'profiles': [
            for (final role in ['file', 'live'])
              {
                'id': role,
                'provider_id': 'fixture-cloud',
                'model': '$role-model',
                'credential_refs': {'api_key': '$role-key'},
                'options': <String, dynamic>{},
              },
          ],
          'routes': {
            'file_asr': {'kind': 'cloud', 'profile_id': 'file'},
            'dictation_asr': {'kind': 'cloud', 'profile_id': 'live'},
          },
        },
      }
      ..course = {
        'material_id': 'layout-course',
        'sentences': [
          {
            'sentence_id': 'sentence',
            'raw_text': 'A longer original sentence from the imported lesson.',
            'clean_text':
                'A longer original sentence from the imported lesson.',
            'translation': '导入课程中的较长句子。',
            'start_ms': 0,
            'end_ms': 5000,
          },
        ],
      }
      ..playback = {
        'sentence_id': 'sentence',
        'mode': 'intensive',
        'rate': 1.25,
        'playing': false,
      }
      ..processingJobs = [
        {
          'request_id': 'job',
          'enqueue_seq': 12,
          'operation': 'audio_source',
          'state': 'awaiting_retry',
          'stage': 'asr',
          'failure': {
            'kind': 'ambiguous',
            'details': {
              'http_status': 429,
              'vendor_code': 'controlled_quota_error',
              'message': 'Controlled service failure: 原任务与已保存结果保留。',
              'request_id': 'controlled-request-id-with-a-long-provider-reference-20261018',
            },
          },
          'allowed_actions': ['cancel', 'resume'],
        },
      ];

Future<void> _show(
  WidgetTester tester,
  Size size,
  WorkspaceController workspace,
  Widget page,
) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      builder: (context, child) => MediaQuery(
        data: MediaQuery.of(context)
            .copyWith(textScaler: TextScaler.linear(1.3)),
        child: child!,
      ),
      home: WorkspaceScope(
        notifier: workspace,
        child: Scaffold(body: page),
      ),
    ),
  );
  await tester.pump(const Duration(milliseconds: 1));
  await tester.pumpAndSettle();
}

void _checkLayout(WidgetTester tester, double width) {
  expect(tester.takeException(), isNull);
  for (final element
      in find
          .byWidgetPredicate(
            (widget) =>
                widget is TextField ||
                widget is DropdownButton ||
                widget is FilledButton ||
                widget is OutlinedButton ||
                widget is IconButton,
          )
          .evaluate()) {
    final box = element.findRenderObject();
    if (box is! RenderBox || !box.hasSize) continue;
    final rect = box.localToGlobal(Offset.zero) & box.size;
    if (rect.bottom <= 0 || rect.top >= tester.view.physicalSize.height) {
      continue;
    }
    expect(
      rect.left,
      greaterThanOrEqualTo(-.1),
      reason: '${element.widget.runtimeType} left edge',
    );
    expect(
      rect.right,
      lessThanOrEqualTo(width + .1),
      reason: '${element.widget.runtimeType} right edge',
    );
  }
}

Future<Set<String>> _walk(
  WidgetTester tester,
  Size size,
  Map<String, Finder> required,
) async {
  final seen = <String>{};
  final state = tester.state<ScrollableState>(
    find
        .descendant(
          of: find.byKey(const ValueKey('workspace-scroll')),
          matching: find.byType(Scrollable),
        )
        .first,
  );
  for (var step = 0; step < 120; step++) {
    _checkLayout(tester, size.width);
    for (final entry in required.entries) {
      if (entry.value.hitTestable().evaluate().isNotEmpty) seen.add(entry.key);
    }
    if (state.position.pixels >= state.position.maxScrollExtent) break;
    state.position.jumpTo(
      (state.position.pixels + 120).clamp(0, state.position.maxScrollExtent),
    );
    await tester.pump(const Duration(milliseconds: 1));
  }
  expect(
    seen,
    required.keys.toSet(),
    reason: 'Populated controls must be reachable by vertical scrolling',
  );
  return seen;
}

class _Recorder implements DictationRecorder {
  late final audio = StreamController<Uint8List>(onCancel: () async {});
  @override
  Future<bool> hasPermission() async => true;
  @override
  Future<Stream<Uint8List>> start() async => audio.stream;
  @override
  Future<void> stop() async {
    unawaited(audio.close());
  }

  @override
  Future<void> dispose() async {}
}

class _DictationApi implements RealtimeDictationApi {
  int appended = 0;
  @override
  Future<String> startDictation() async => 'layout-recording';
  @override
  Future<void> appendDictationAudio(String id, Uint8List pcm) async {
    appended += pcm.length;
  }

  @override
  Future<void> finishDictation(String id) async {}
  @override
  Future<void> cancelDictation(String id) async {}
  @override
  Future<List<Map<String, dynamic>>> dictationEvents(String id) async => [];
}

class _RecordingLayoutApi extends _LayoutApi implements RealtimeDictationApi {
  int starts = 0;
  int finishes = 0;
  int appended = 0;
  final events = <Map<String, dynamic>>[];

  @override
  Future<String> startDictation() async => 'keyboard-session-${++starts}';
  @override
  Future<void> appendDictationAudio(String id, Uint8List pcm) async {
    appended += pcm.length;
  }

  @override
  Future<void> finishDictation(String id) async {
    finishes++;
  }

  @override
  Future<void> cancelDictation(String id) async {}
  @override
  Future<List<Map<String, dynamic>>> dictationEvents(String id) async {
    final batch = List<Map<String, dynamic>>.of(events);
    events.clear();
    return batch;
  }
}

class _RecordingChannel {
  static const messages = MethodChannel('com.llfbandit.record/messages');
  final List<String> eventChannels = [];
  String? recorderId;
  int stops = 0;

  void install(WidgetTester tester) {
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(messages, (call) async {
      final args = call.arguments as Map;
      final id = args['recorderId'] as String;
      switch (call.method) {
        case 'create':
          recorderId = id;
          for (final prefix in ['events', 'eventsRecord']) {
            final channel = 'com.llfbandit.record/$prefix/$id';
            eventChannels.add(channel);
            messenger.setMockMethodCallHandler(
              MethodChannel(channel),
              (_) async => null,
            );
          }
          return null;
        case 'hasPermission':
          return true;
        case 'startStream':
          expect(args['encoder'], 'pcm16bits');
          expect(args['sampleRate'], 16000);
          expect(args['numChannels'], 1);
          return null;
        case 'stop':
          stops++;
          // A real capture backend ends the PCM event stream on stop. Supply
          // that independent exit signal as well as the method acknowledgement.
          tester.binding.channelBuffers.push(
            'com.llfbandit.record/eventsRecord/$id',
            null,
            (_) {},
          );
          return null;
        case 'dispose':
          return null;
        default:
          throw StateError('Unexpected recorder call: ${call.method}');
      }
    });
    addTearDown(() {
      messenger.setMockMethodCallHandler(messages, null);
      for (final channel in eventChannels) {
        messenger.setMockMethodCallHandler(MethodChannel(channel), null);
      }
    });
  }

  Future<void> pcm(WidgetTester tester) async {
    final complete = Completer<void>();
    tester.binding.channelBuffers.push(
      'com.llfbandit.record/eventsRecord/$recorderId',
      const StandardMethodCodec().encodeSuccessEnvelope(
        Uint8List.fromList([0, 32, 0, 64]),
      ),
      (_) => complete.complete(),
    );
    await tester.pump();
    await complete.future;
    await tester.pump();
  }
}

Future<void> _reachableAboveKeyboard(
  WidgetTester tester,
  Finder finder,
  Size size,
) async {
  if (finder.evaluate().isEmpty) {
    await tester.scrollUntilVisible(
      finder,
      100,
      scrollable: find
          .descendant(
            of: find.byKey(const ValueKey('workspace-scroll')),
            matching: find.byType(Scrollable),
          )
          .first,
    );
  }
  await tester.ensureVisible(finder);
  await tester.pump();
  expect(finder.hitTestable(), findsOneWidget);
  final bounds = tester.getRect(finder);
  expect(bounds.left, greaterThanOrEqualTo(0));
  expect(bounds.right, lessThanOrEqualTo(size.width));
  expect(bounds.top, greaterThanOrEqualTo(0));
  expect(bounds.bottom, lessThanOrEqualTo(size.height - 300));
  expect(tester.takeException(), isNull);
}

void main() {
  for (final width in [320.0, 360.0]) {
    testWidgets('shell study, recording and sixty-second stop remain reachable '
        'above keyboard at $width', (tester) async {
      final size = Size(width, 640);
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetViewInsets);
      final channel = _RecordingChannel()..install(tester);
      final api = _RecordingLayoutApi();
      final workspace = _workspace(api: api);
      final nav = ShellNav()..selectRoot(ShellPageId.study);
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline fixture'),
      );
      addTearDown(workspace.dispose);
      addTearDown(nav.dispose);
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        MaterialApp(
          builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(textScaler: TextScaler.linear(1.3)),
            child: child!,
          ),
          home: ShellPage(workspace: workspace, nav: nav, bridge: bridge),
        ),
      );
      await tester.pumpAndSettle();
      final answer = find.byKey(const ValueKey('dictation-input'));
      await tester.scrollUntilVisible(
        answer,
        160,
        scrollable: find
            .descendant(
              of: find.byKey(const ValueKey('workspace-scroll')),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await tester.pump();
      await tester.showKeyboard(answer);
      tester.view.viewInsets = const FakeViewPadding(bottom: 300);
      await tester.pumpAndSettle();
      await _reachableAboveKeyboard(tester, answer, size);
      await tester.enterText(answer, 'My answer');
      final microphone = find.byKey(const ValueKey('dictation-microphone'));
      await _reachableAboveKeyboard(tester, microphone, size);
      await tester.tap(microphone);
      await tester.pump();
      for (var step = 0; step < 20 && api.starts == 0; step++) {
        await tester.pump(const Duration(milliseconds: 1));
      }
      await channel.pcm(tester);
      expect(api.starts, 1);
      expect(api.appended, 4);
      final waveform = find.byKey(const ValueKey('dictation-waveform'));
      await _reachableAboveKeyboard(tester, waveform, size);
      await _reachableAboveKeyboard(tester, microphone, size);
      expect(find.byIcon(Icons.stop).hitTestable(), findsOneWidget);
      expect(
        tester
            .widget<FilledButton>(
              find.byKey(const ValueKey('submit-dictation')),
            )
            .onPressed,
        isNull,
      );
      await tester.pump(const Duration(seconds: 59));
      expect(find.text('录音 59/60秒'), findsOneWidget);
      expect(channel.stops, 0);
      await tester.pump(const Duration(seconds: 1));
      for (var step = 0; step < 20 && api.finishes == 0; step++) {
        await tester.pump(const Duration(milliseconds: 1));
      }
      expect(channel.stops, 1);
      expect(api.finishes, 1);
      expect(waveform, findsNothing);
      expect(find.byIcon(Icons.stop), findsNothing);
      await _reachableAboveKeyboard(tester, answer, size);
      await tester.enterText(answer, 'Editable answer after stop');
      expect(
        tester.widget<TextField>(answer).controller!.text,
        'Editable answer after stop',
      );
      api.events.add({
        'seq': 1,
        'kind': 'completed',
        'text': 'Late transcript must not replace my edited answer',
      });
      await tester.pump(const Duration(milliseconds: 151));
      // record's internal broadcast stream has no onCancel future. Its SDK
      // Future._nullFuture belongs to the root zone; let that cancellation
      // receipt drain without substituting recorder lifecycle logic.
      await tester.runAsync(() async {
        await Future<void>.delayed(Duration.zero);
      });
      for (var step = 0; step < 20; step++) {
        await tester.pump(const Duration(milliseconds: 1));
      }
      expect(
        tester.widget<TextField>(answer).controller!.text,
        'Editable answer after stop',
      );
      await _reachableAboveKeyboard(
        tester,
        find.byKey(const ValueKey('submit-dictation')),
        size,
      );
      expect(
        tester
            .widget<FilledButton>(
              find.byKey(const ValueKey('submit-dictation')),
            )
            .onPressed,
        isNotNull,
      );
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
    });
  }
  for (final width in [320.0, 360.0, 390.0]) {
    for (final height in [640.0, 800.0]) {
      final size = Size(width, height);
      testWidgets('populated study and recording controls fit $size', (
        tester,
      ) async {
        final workspace = _workspace();
        addTearDown(workspace.dispose);
        await _show(tester, size, workspace, const StudyPage());
        expect(find.text('先从导入页选择本地课程。'), findsNothing);
        await _walk(tester, size, {
          'play': find.byKey(const ValueKey('play-pause')),
          'sentence': find.byKey(const ValueKey('selected-sentence')),
          'answer': find.byKey(const ValueKey('dictation-input')),
          'submit': find.byKey(const ValueKey('submit-dictation')),
        });
        final text = TextEditingController(
          text: 'Editable answer from the lesson',
        );
        final recorder = _Recorder();
        final api = _DictationApi();
        await _show(
          tester,
          size,
          workspace,
          WorkspacePage(
            title: '学习录音控件',
            children: [
              VoiceAnswerInput(controller: text, api: api, recorder: recorder),
            ],
          ),
        );
        await tester.tap(find.byKey(const ValueKey('dictation-microphone')));
        await tester.pump();
        recorder.audio.add(Uint8List.fromList([0, 32, 0, 64]));
        for (var step = 0; step < 10 && api.appended < 4; step++) {
          await tester.pump(const Duration(milliseconds: 1));
        }
        expect(api.appended, 4);
        expect(
          find.byKey(const ValueKey('dictation-waveform')).hitTestable(),
          findsOneWidget,
        );
        expect(find.byIcon(Icons.stop).hitTestable(), findsOneWidget);
        _checkLayout(tester, width);
        await tester.tap(find.byIcon(Icons.stop));
        await tester.pump();
        expect(find.byKey(const ValueKey('dictation-waveform')), findsNothing);
        await tester.pumpWidget(const SizedBox());
        await tester.pump();
        text.dispose();
      });
      testWidgets('saved speech profiles and both uses fit $size', (
        tester,
      ) async {
        final workspace = _workspace();
        addTearDown(workspace.dispose);
        await _show(tester, size, workspace, const SettingsPage());
        await _walk(tester, size, {
          'chat': find.byKey(const ValueKey('service-model-chat')),
          'file-profile': find.byKey(
            const ValueKey('speech-model-options-file'),
          ),
          'live-profile': find.byKey(
            const ValueKey('speech-model-options-live'),
          ),
          'file-use': find.byKey(const ValueKey('speech-route-file_asr')),
          'live-use': find.byKey(const ValueKey('speech-route-dictation_asr')),
          'save': find.byKey(const ValueKey('save-settings')),
        });
        await tester.pumpWidget(const SizedBox());
      });
      testWidgets('queue state, service error and actions fit $size', (
        tester,
      ) async {
        final workspace = _workspace();
        final bridge = BridgeController(
          handshake: () async => throw StateError('offline'),
        );
        addTearDown(workspace.dispose);
        addTearDown(bridge.dispose);
        await _show(tester, size, workspace, ProgressPage(bridge: bridge));
        await _walk(tester, size, {
          'state': find.text('等待确认或继续'),
          'stage': find.byKey(const ValueKey('job-stage-job')),
          'cancel': find.byKey(const ValueKey('cancel-job-job')),
          'resume': find.byKey(const ValueKey('resume-job-job')),
          'failure': find.text('HTTP 429 · controlled_quota_error'),
        });
        await tester.pumpWidget(const SizedBox());
      });
    }
  }
}
