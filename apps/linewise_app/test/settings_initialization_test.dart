import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _Api implements WorkspaceApi {
  Completer<void>? configureGate;
  Completer<Map<String, dynamic>>? learningGate;
  final configureEntered = Completer<void>();
  final learningEntered = Completer<void>();
  var learningCalls = 0;
  var failLearning = false;

  @override
  Future<void> open(String _) async {}

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> keys,
  ) async {
    if (!configureEntered.isCompleted) configureEntered.complete();
    await configureGate?.future;
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (command.containsKey('learning_settings')) {
      learningCalls++;
      if (!learningEntered.isCompleted) learningEntered.complete();
      if (failLearning) {
        throw StateError('Controlled unavailable learning query');
      }
      return await learningGate?.future ??
          {
            'desired_retention': .93,
            'study_limits': {'new_per_day': 7, 'review_per_day': 11},
          };
    }
    if (command.containsKey('review_queue_summary')) return {'entries': []};
    if (command.containsKey('queue_snapshot')) {
      return {'jobs': [], 'queue_depth': 0};
    }
    return <dynamic>[];
  }

  @override
  Future<dynamic> write(PendingWrite _) async =>
      throw StateError('No dispatch expected');
}

class _DeepseekApi extends _Api implements ServiceModelDiscovery {
  @override
  Future<List<Map<String, dynamic>>> servicePresets() async => [
    {
      'id': 'deepseek',
      'label': 'DeepSeek',
      'chat_endpoint': 'https://api.deepseek.com/chat/completions',
    },
    {
      'id': 'claude',
      'label': 'Claude',
      'chat_endpoint': 'https://api.anthropic.com/v1/chat/completions',
      'request_options': {'dialect': 'prompt_json'},
    },
    {
      'id': 'example',
      'label': '示例云',
      'chat_endpoint': 'https://example.invalid/chat/completions',
    },
    {
      'id': 'kimi_cn',
      'label': 'Kimi（中国站）',
      'chat_endpoint': 'https://api.moonshot.cn/v1/chat/completions',
      'relative_reasoning_default': {
        'dialect': 'relative_reasoning_v1',
        'level': 'low',
        'mode': 'prompt',
        'json_mode': 'json_object',
      },
      'relative_reasoning_native_option': {
        'dialect': 'relative_reasoning_v1',
        'level': 'low',
        'mode': 'kimi_k26',
        'json_mode': 'json_object',
      },
    },
  ];

  @override
  Future<Map<String, dynamic>> discoverServiceModels({
    required String chatEndpoint,
    required String apiKey,
  }) async => throw StateError('No model/API request expected');
}

Map<String, dynamic> _savedSettings() => {
  'services': {
    'profiles': <Map<String, dynamic>>[
      {
        'id': 'saved',
        'endpoint': 'https://saved.example/chat/completions',
        'model': 'saved-model',
        'credential_ref': 'saved-key',
      },
    ],
    'routes': {'group_fragments': 'saved'},
  },
  'preferences': {
    'whisper_model': 'saved-small',
    'alignment_python': 'old/python.exe',
    'alignment_model_path': 'old/ctc.pth',
    'ffmpeg_path': 'user/ffmpeg.exe',
  },
};

class _SaveUiController extends WorkspaceController {
  _SaveUiController(_Api api, Directory root)
    : super(
        api: api,
        root: root,
        outbox: RequestOutbox(
          Directory('${root.path}/unused-ui-outbox'),
          newId: () => 'unused',
        ),
        loadSecrets: () async => {'saved-key': 'synthetic-old-key'},
      ) {
    ready = true;
    serviceSettingsLoaded = true;
    learningSettingsLoaded = true;
    serviceConfig = _savedSettings()['services'] as Map<String, dynamic>;
    preferences = _savedSettings()['preferences'] as Map<String, dynamic>;
  }

  Completer<String> saveGate = Completer<String>();
  final calls =
      <
        ({
          Map<String, dynamic> services,
          Map<String, String> secrets,
          Map<String, dynamic> preferences,
        })
      >[];

  @override
  Future<void> saveSettings(
    Map<String, dynamic> config,
    Map<String, String> secrets,
    Map<String, dynamic> prefs,
  ) async {
    calls.add((
      services: jsonDecode(jsonEncode(config)) as Map<String, dynamic>,
      secrets: Map<String, String>.of(secrets),
      preferences: Map<String, dynamic>.of(prefs),
    ));
    busy = true;
    notice = null;
    notifyListeners();
    notice = await saveGate.future;
    busy = false;
    notifyListeners();
  }
}

Future<void> _show(WidgetTester tester, WorkspaceController controller) async {
  tester.view.devicePixelRatio = 1;
  tester.view.physicalSize = const Size(1400, 5000);
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: WorkspaceScope(notifier: controller, child: const SettingsPage()),
      ),
    ),
  );
}

Finder _field(String label) => find.byWidgetPredicate(
  (widget) => widget is TextField && widget.decoration?.labelText == label,
);

Future<void> _pumpUntil(
  WidgetTester tester,
  bool Function() ready, {
  required String reason,
}) async {
  // Let actual file IO progress without awaiting a Future whose continuation
  // belongs to FakeAsync. Then explicitly flush that queue/build the widget.
  for (var attempt = 0; attempt < 100; attempt++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 10)),
    );
    await tester.pump(const Duration(milliseconds: 1));
    if (ready()) return;
  }
  expect(ready(), isTrue, reason: reason);
}

void main() {
  late Directory root;
  late _Api api;
  late WorkspaceController controller;
  Future<void>? opening;
  late Future<Map<String, String>> Function() secrets;

  setUp(() async {
    root = await Directory('build/test-settings-initialization')
        .create(recursive: true);
    root = await root.createTemp('case-');
    await File('${root.path}/settings.json')
        .writeAsString(jsonEncode(_savedSettings()));
    api = _Api();
    secrets = () async => {'saved-key': 'synthetic-old-key'};
    opening = null;
    controller = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'unused',
      ),
      loadSecrets: () => secrets(),
    );
  });

  tearDown(() async {
    if (api.configureGate case final gate? when !gate.isCompleted) {
      gate.complete();
    }
    if (api.learningGate case final gate? when !gate.isCompleted) {
      gate.complete({'desired_retention': .93, 'study_limits': {}});
    }
    await opening;
    controller.dispose();
    await root.delete(recursive: true);
  });

  for (final action in ['keep', 'select-medium', 'edit-endpoint', 'legacy']) {
    testWidgets('chat request options survive settings save: $action', (
      tester,
    ) async {
      controller.dispose();
      final ui = _SaveUiController(api, root);
      controller = ui;
      final profile = Map<String, dynamic>.from(
        ui.serviceConfig['profiles'][0] as Map,
      );
      ui.serviceConfig['profiles'][0] = profile;
      profile['timeout_ms'] = 54321;
      if (action != 'legacy') {
        profile['request_options'] = {
          'dialect': 'deepseek',
          'thinking': 'disabled',
        };
      }
      await _show(tester, ui);
      await tester.pumpAndSettle();
      final level = find.byKey(
        const ValueKey('service-reasoning-level-saved-legacy'),
      );
      if (action == 'select-medium') {
        await tester.tap(level);
        await tester.pumpAndSettle();
        await tester.tap(find.text('Medium（中，独立核对默认）').last);
        await tester.pumpAndSettle();
      } else if (action == 'edit-endpoint') {
        await tester.enterText(_field('服务地址'), 'https://another.invalid/chat');
        await tester.pump();
        expect(level, findsOneWidget);
      }
      final save = find.byKey(const ValueKey('save-settings'));
      await tester.scrollUntilVisible(
        save,
        400,
        scrollable: find.byType(Scrollable).first,
        maxScrolls: 30,
      );
      await tester.tap(save);
      await tester.pump();
      final saved = ui.calls.single.services['profiles'][0] as Map;
      expect(saved['timeout_ms'], 54321);
      if (action == 'legacy' || action == 'edit-endpoint') {
        expect(saved.containsKey('request_options'), isFalse);
      } else if (action == 'keep') {
        expect(saved['request_options'], {
          'dialect': 'deepseek',
          'thinking': 'disabled',
        });
      } else {
        expect(saved['request_options'], {
          'dialect': 'relative_reasoning_v1',
          'level': 'medium',
          'mode': 'prompt',
          'json_mode': 'json_object',
        });
      }
      ui.saveGate.complete('设置已保存');
      await tester.pumpAndSettle();
      await tester.pumpWidget(const SizedBox.shrink());
    });
  }

  for (final action in ['save-old', 'select-preset', 'custom-endpoint']) {
    testWidgets(
      'Claude wire default published only on explicit save: $action',
      (tester) async {
        controller.dispose();
        final ui = _SaveUiController(_DeepseekApi(), root);
        controller = ui;
        final profile = ui.serviceConfig['profiles'][0] as Map;
        profile['endpoint'] = 'https://api.anthropic.com/v1/chat/completions';
        await _show(tester, ui);
        await tester.pumpAndSettle();
        expect(profile.containsKey('request_options'), isFalse);
        expect(ui.calls, isEmpty);
        if (action == 'select-preset') {
          await tester.tap(find.byKey(const ValueKey('service-preset-saved')));
          await tester.pumpAndSettle();
          await tester.tap(find.text('Claude').last);
          await tester.pumpAndSettle();
        } else if (action == 'custom-endpoint') {
          await tester.enterText(_field('服务地址'), 'https://custom.invalid/chat');
          await tester.pump();
        }
        final save = find.byKey(const ValueKey('save-settings'));
        await tester.scrollUntilVisible(
          save,
          400,
          scrollable: find.byType(Scrollable).first,
          maxScrolls: 30,
        );
        await tester.tap(save);
        await tester.pump();
        final saved = ui.calls.single.services['profiles'][0] as Map;
        if (action == 'custom-endpoint') {
          expect(saved.containsKey('request_options'), isFalse);
        } else if (action == 'save-old') {
          expect(saved['request_options'], {'dialect': 'prompt_json'});
        } else {
          expect(saved['request_options'], {
            'dialect': 'relative_reasoning_v1',
            'level': 'low',
            'mode': 'prompt',
            'json_mode': 'prompt_only',
          });
        }
        ui.saveGate.complete('设置已保存');
        await tester.pumpAndSettle();
        await tester.pumpWidget(const SizedBox.shrink());
      },
    );
  }

  testWidgets(
    'relative reasoning preset selection uses compatible defaults without disabling thinking',
    (tester) async {
      controller.dispose();
      final ui = _SaveUiController(_DeepseekApi(), root);
      controller = ui;
      ui.serviceConfig['profiles'][0]['endpoint'] =
          'https://api.deepseek.com/chat/completions';
      await _show(tester, ui);
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('service-reasoning-level-saved-legacy')),
        findsOneWidget,
      );
      expect(ui.calls, isEmpty);
      final preset = find.byKey(const ValueKey('service-preset-saved'));
      await tester.tap(preset);
      await tester.pumpAndSettle();
      await tester.tap(find.text('DeepSeek').last);
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('service-reasoning-level-saved-low')),
        findsOneWidget,
      );
      await tester.tap(preset);
      await tester.pumpAndSettle();
      await tester.tap(find.text('示例云').last);
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('service-reasoning-mode-saved-prompt')),
        findsOneWidget,
      );
      final save = find.byKey(const ValueKey('save-settings'));
      await tester.scrollUntilVisible(
        save,
        400,
        scrollable: find.byType(Scrollable).first,
        maxScrolls: 30,
      );
      await tester.tap(save);
      await tester.pump();
      expect(
        (ui.calls.single.services['profiles'][0] as Map)['request_options'],
        {
          'dialect': 'relative_reasoning_v1',
          'level': 'low',
          'mode': 'prompt',
          'json_mode': 'json_object',
        },
      );
      ui.saveGate.complete('设置已保存');
      await tester.pumpAndSettle();
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  for (final choice in ['low', 'medium', 'prompt']) {
    testWidgets('Kimi K2.6 thinking switch is explicit and saves $choice', (
      tester,
    ) async {
      controller.dispose();
      final ui = _SaveUiController(_DeepseekApi(), root);
      controller = ui;
      ui.serviceConfig['profiles'][0]['endpoint'] =
          'https://api.moonshot.cn/v1/chat/completions';
      await _show(tester, ui);
      await tester.pumpAndSettle();
      expect(ui.calls, isEmpty);
      expect(
        find.byKey(const ValueKey('service-reasoning-level-saved-legacy')),
        findsOneWidget,
      );
      await tester.tap(find.byKey(const ValueKey('service-preset-saved')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Kimi（中国站）').last);
      await tester.pumpAndSettle();
      final promptMode = find.byKey(
        const ValueKey('service-reasoning-mode-saved-prompt'),
      );
      expect(promptMode, findsOneWidget);
      await tester.ensureVisible(promptMode);
      await tester.tap(promptMode);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Kimi K2.6 原生思考开关（需模型支持）').last);
      await tester.pumpAndSettle();
      expect(find.text('Low（快速，不深度思考）'), findsOneWidget);
      if (choice == 'medium') {
        await tester.tap(
          find.byKey(const ValueKey('service-reasoning-level-saved-low')),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.text('Medium（开启思考，非硬预算）').last);
        await tester.pumpAndSettle();
      } else if (choice == 'prompt') {
        final nativeMode = find.byKey(
          const ValueKey('service-reasoning-mode-saved-kimi_k26'),
        );
        await tester.ensureVisible(nativeMode);
        await tester.tap(nativeMode);
        await tester.pumpAndSettle();
        await tester.tap(find.text('相对提示（兼容默认）').last);
        await tester.pumpAndSettle();
      }
      // Selecting a transport option must leave a hand-entered model available.
      await tester.enterText(_field('模型 ID'), 'kimi-k2.6');
      final save = find.byKey(const ValueKey('save-settings'));
      await tester.scrollUntilVisible(
        save,
        400,
        scrollable: find.byType(Scrollable).first,
        maxScrolls: 30,
      );
      await tester.tap(save);
      await tester.pump();
      final saved = ui.calls.single.services['profiles'][0] as Map;
      expect(saved['model'], 'kimi-k2.6');
      expect(saved['request_options'], {
        'dialect': 'relative_reasoning_v1',
        'level': choice == 'medium' ? 'medium' : 'low',
        'mode': choice == 'prompt' ? 'prompt' : 'kimi_k26',
        'json_mode': 'json_object',
      });
      ui.saveGate.complete('设置已保存');
      await tester.pumpAndSettle();
      await tester.pumpWidget(const SizedBox.shrink());
    });
  }

  testWidgets(
    'relative reasoning review defaults medium and explicit native mode can return to prompt',
    (tester) async {
      controller.dispose();
      final ui = _SaveUiController(_DeepseekApi(), root);
      controller = ui;
      ui.serviceConfig['routes'] = <String, String>{};
      ui.serviceConfig['profiles'][0]['endpoint'] =
          'https://api.deepseek.com/chat/completions';
      await _show(tester, ui);
      await tester.pumpAndSettle();
      expect(ui.calls, isEmpty);
      await tester.tap(find.byKey(const ValueKey('service-preset-saved')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('DeepSeek').last);
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('service-reasoning-level-saved-low')),
        findsOneWidget,
      );
      final reviewRoute = find.byKey(const ValueKey('verify_equivalence-null'));
      await tester.ensureVisible(reviewRoute);
      await tester.tap(reviewRoute);
      await tester.pumpAndSettle();
      await tester.tap(find.text('服务 1 · saved-model').last);
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('service-reasoning-level-saved-medium')),
        findsOneWidget,
      );
      final mode = find.byKey(
        const ValueKey('service-reasoning-mode-saved-prompt'),
      );
      await tester.ensureVisible(mode);
      await tester.tap(mode);
      await tester.pumpAndSettle();
      await tester.tap(find.text('DeepSeek 原生（需模型支持）').last);
      await tester.pumpAndSettle();
      expect(
        find.text('DeepSeek 相对 Low 发送 low，相对 Medium 发送 high，均保持思考开启。'),
        findsOneWidget,
      );
      final native = find.byKey(
        const ValueKey('service-reasoning-mode-saved-deepseek'),
      );
      await tester.ensureVisible(native);
      await tester.tap(native);
      await tester.pumpAndSettle();
      await tester.tap(find.text('相对提示（兼容默认）').last);
      await tester.pumpAndSettle();
      final save = find.byKey(const ValueKey('save-settings'));
      await tester.scrollUntilVisible(
        save,
        400,
        scrollable: find.byType(Scrollable).first,
        maxScrolls: 30,
      );
      await tester.tap(save);
      await tester.pump();
      expect(
        (ui.calls.single.services['profiles'][0] as Map)['request_options'],
        {
          'dialect': 'relative_reasoning_v1',
          'level': 'medium',
          'mode': 'prompt',
          'json_mode': 'json_object',
        },
      );
      ui.saveGate.complete('设置已保存');
      await tester.pumpAndSettle();
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'native model settings replace manual program fields and do not reinterpret legacy models',
    (tester) async {
      final ui = _SaveUiController(api, root);
      ui.preferences = {
        ...ui.preferences,
        'local_whisper_model_path': 'private/ggml-small.bin',
        'local_alignment_model_path': 'private/ctc.onnx',
        'local_acoustic_model_path': 'private/silero.onnx',
      };
      ui.runtimePaths = {
        'ffmpeg_path': 'installed/ffmpeg.exe',
        'ffprobe_path': 'installed/ffprobe.exe',
        'whisper_executable': 'installed/worker.exe',
        'ctc_runtime_path': 'installed/onnxruntime.dll',
      };
      await _show(tester, ui);
      await tester.pumpAndSettle();
      await tester.scrollUntilVisible(
        _field('本地语音识别模型（GGML .bin）'),
        400,
        scrollable: find.byType(Scrollable).first,
        maxScrolls: 30,
      );
      final whisper = tester.widget<TextField>(_field('本地语音识别模型（GGML .bin）'));
      expect(whisper.readOnly, isTrue);
      expect(whisper.controller!.text, 'private/ggml-small.bin');
      final alignment = tester.widget<TextField>(_field('英文文稿对齐模型（OMP ONNX）'));
      expect(alignment.readOnly, isTrue);
      expect(alignment.controller!.text, 'private/ctc.onnx');
      final acoustic = tester.widget<TextField>(
        _field('句子音频边界模型（Silero ONNX，可选）'),
      );
      expect(acoustic.readOnly, isTrue);
      expect(acoustic.controller!.text, 'private/silero.onnx');
      for (final label in [
        'Whisper 程序',
        'Whisper 模型目录',
        'Whisper 模型名称',
        '英文文稿对齐 Python 程序',
        'FFmpeg 程序',
        'FFprobe 程序',
      ]) {
        expect(_field(label), findsNothing);
      }
      expect(ui.preferences['alignment_model_path'], 'old/ctc.pth');
      expect(ui.preferences['whisper_model'], 'saved-small');
      await tester.pumpWidget(const SizedBox.shrink());
      ui.dispose();
    },
  );

  testWidgets(
    'optional acoustic model can be disabled without clearing the CTC model',
    (tester) async {
      controller.dispose();
      final ui = _SaveUiController(api, root);
      controller = ui;
      ui.preferences = {
        ...ui.preferences,
        'local_alignment_model_path': 'private/ctc.onnx',
        'local_acoustic_model_path': 'private/silero.onnx',
      };
      await _show(tester, ui);
      await tester.pumpAndSettle();
      final disable = find.byTooltip('不使用边界修整');
      await tester.scrollUntilVisible(
        disable,
        400,
        scrollable: find.byType(Scrollable).first,
        maxScrolls: 30,
      );
      await tester.tap(disable);
      expect(
        tester
            .widget<TextField>(_field('句子音频边界模型（Silero ONNX，可选）'))
            .controller!
            .text,
        isEmpty,
      );
      expect(
        tester.widget<TextField>(_field('英文文稿对齐模型（OMP ONNX）')).controller!.text,
        'private/ctc.onnx',
      );
      final save = find.byKey(const ValueKey('save-settings'));
      await tester.scrollUntilVisible(
        save,
        200,
        scrollable: find.byType(Scrollable).first,
        maxScrolls: 20,
      );
      await tester.tap(save);
      await tester.pump();
      expect(ui.calls.single.preferences['local_acoustic_model_path'], '');
      expect(
        ui.calls.single.preferences['local_alignment_model_path'],
        'private/ctc.onnx',
      );
      ui.saveGate.complete('服务设置已保存');
      await tester.pumpAndSettle();
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'save feedback stays visible and retry keeps the edited form on a small screen',
    (tester) async {
      controller.dispose();
      final ui = _SaveUiController(api, root);
      controller = ui;
      await _show(tester, controller);
      await tester.pump(const Duration(milliseconds: 1));
      await tester.pumpAndSettle();
      await tester.enterText(
        _field('服务地址'),
        ' https://saved.example/chat/completions ',
      );
      await tester.enterText(_field('模型 ID'), 'rejected-model');
      await tester.enterText(_field('API 密钥'), 'synthetic-user-key');
      tester.view.physicalSize = const Size(844, 600);
      await tester.pump();
      final save = find.byKey(const ValueKey('save-settings'));
      Future<void> scrollTo(Finder target, {bool backward = false}) async {
        // Flush form/caret layout before scrolling. Saving deliberately keeps
        // an activity indicator running, so do not wait for all animations.
        await tester.pump();
        await tester.scrollUntilVisible(
          target,
          backward ? -350 : 350,
          scrollable: find.byType(Scrollable).first,
          maxScrolls: 30,
        );
        await tester.pump();
        await tester.ensureVisible(target);
        await tester.pump();
      }

      await scrollTo(save);
      await tester.tap(save);
      await tester.pump();
      expect(ui.calls, hasLength(1));
      expect(
        ui.calls.single.services['profiles'][0]['endpoint'],
        'https://saved.example/chat/completions',
      );
      expect(
        ui.calls.single.services['profiles'][0]['model'],
        'rejected-model',
      );
      expect(ui.calls.single.services['routes']['text_processing'], 'saved');
      expect(ui.calls.single.secrets, {'saved-key': 'synthetic-user-key'});
      expect(ui.calls.single.preferences['whisper_model'], 'saved-small');
      expect(ui.calls.single.preferences['alignment_python'], 'old/python.exe');
      expect(
        ui.calls.single.preferences['alignment_model_path'],
        'old/ctc.pth',
      );
      expect(ui.calls.single.preferences['ffmpeg_path'], 'user/ffmpeg.exe');
      expect(tester.widget<FilledButton>(save).onPressed, isNull);
      expect(find.text('正在保存…'), findsOneWidget);

      for (final label in ['服务地址', '模型 ID', 'API 密钥', '本地语音识别模型（GGML .bin）']) {
        await scrollTo(_field(label), backward: label == '服务地址');
        expect(tester.widget<TextField>(_field(label)).enabled, isFalse);
      }
      await scrollTo(save);
      const failure = '设置未能保存：独立核对须选择与文稿整理不同的模型。';
      ui.saveGate.complete(failure);
      await tester.pumpAndSettle();
      final result = find.byKey(const ValueKey('settings-save-result'));
      await scrollTo(result);
      expect(tester.widget<Text>(result).data, contains('设置未能保存'));
      expect(tester.widget<Text>(result).data, contains('独立核对须选择与文稿整理不同的模型'));
      expect(result.hitTestable(), findsOneWidget);
      expect(save.hitTestable(), findsOneWidget);
      expect(find.byType(SnackBar), findsOneWidget);
      expect(tester.widget<FilledButton>(save).onPressed, isNotNull);

      // These controls prove UI feedback, not actual disk publication.
      // Let the temporary toast leave the small viewport before retrying;
      // the persistent result must remain available after it disappears.
      await tester.pump(const Duration(seconds: 5));
      await tester.pumpAndSettle();
      expect(find.byType(SnackBar), findsNothing);
      expect(tester.widget<Text>(result).data, contains('设置未能保存'));
      expect(controller.serviceConfig['profiles'][0]['model'], 'saved-model');
      await scrollTo(_field('模型 ID'), backward: true);
      expect(
        tester.widget<TextField>(_field('模型 ID')).controller!.text,
        'rejected-model',
      );
      await tester.enterText(_field('模型 ID'), 'corrected-model');
      ui.saveGate = Completer<String>();
      await scrollTo(save);
      await tester.tap(save);
      await tester.pump();
      expect(ui.calls, hasLength(2));
      expect(ui.calls.last.services['profiles'][0]['model'], 'corrected-model');
      expect(ui.calls.first.services['profiles'][0]['model'], 'rejected-model');
      expect(ui.calls.last.services['routes']['text_processing'], 'saved');
      expect(ui.calls.last.secrets, {'saved-key': 'synthetic-user-key'});
      ui.saveGate.complete('服务配置校验通过，设置已保存在这台设备。');
      await tester.pumpAndSettle();
      await scrollTo(result);
      expect(tester.widget<Text>(result).data, contains('设置已保存在这台设备。'));
      expect(tester.widget<Text>(result).data, isNot(contains('设置未能保存')));
      expect(result.hitTestable(), findsOneWidget);
      expect(tester.widget<FilledButton>(save).onPressed, isNotNull);
    },
  );

  testWidgets(
    'early settings uses separately arriving saved sources and never resets edits',
    (tester) async {
      await _show(tester, controller);
      expect(find.text('正在读取已保存的服务设置…'), findsOneWidget);
      await tester.runAsync(() async {
        // Create and complete these gates in the same real-async zone as the
        // controller; a FakeAsync-created Future cannot complete runAsync.
        api.configureGate = Completer<void>();
        api.learningGate = Completer<Map<String, dynamic>>();
        opening = controller.start();
        await api.configureEntered.future.timeout(const Duration(seconds: 3));
      });
      await tester.pump();
      expect(controller.ready, isTrue);
      expect(controller.serviceSettingsLoaded, isTrue);
      expect(controller.learningSettingsLoaded, isFalse);
      expect(
        tester.widget<TextField>(_field('服务地址')).controller!.text,
        'https://saved.example/chat/completions',
      );
      expect(
        tester
            .widget<TextField>(find.byKey(const ValueKey('desired-retention')))
            .controller!
            .text,
        '',
      );
      expect(
        tester
            .widget<TextField>(find.byKey(const ValueKey('desired-retention')))
            .enabled,
        isFalse,
      );
      await tester.enterText(_field('模型 ID'), 'edited-model');
      await tester.runAsync(() async {
        api.configureGate!.complete();
        await api.learningEntered.future.timeout(const Duration(seconds: 3));
        api.learningGate!.complete({
          'desired_retention': .93,
          'study_limits': {'new_per_day': 7, 'review_per_day': 11},
        });
        await opening;
      });
      await tester.pump();
      expect(
        tester
            .widget<TextField>(find.byKey(const ValueKey('desired-retention')))
            .controller!
            .text,
        '93',
      );
      expect(
        tester
            .widget<TextField>(find.byKey(const ValueKey('new-per-day')))
            .controller!
            .text,
        '7',
      );
      expect(
        tester.widget<TextField>(_field('模型 ID')).controller!.text,
        'edited-model',
      );
      expect(
        tester
            .widget<TextField>(_field('本地语音识别模型（GGML .bin）'))
            .controller!
            .text,
        '',
      );
      expect(controller.preferences['whisper_model'], 'saved-small');
    },
  );

  testWidgets(
    'failed service file read has a real retry without publishing empty defaults',
    (tester) async {
      final file = File('${root.path}/settings.json');
      await tester.runAsync(() => file.writeAsString('{broken'));
      await _show(tester, controller);
      await tester.runAsync(() async {
        opening = controller.start();
        await opening;
      });
      await tester.pump();
      expect(controller.serviceSettingsLoaded, isFalse);
      expect(api.configureEntered.isCompleted, isFalse);
      expect(
        find.byKey(const ValueKey('retry-service-settings')),
        findsOneWidget,
      );
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('save-settings')))
            .onPressed,
        isNull,
      );
      await tester.runAsync(
        () => file.writeAsString(jsonEncode(_savedSettings())),
      );
      await tester.tap(find.byKey(const ValueKey('retry-service-settings')));
      await _pumpUntil(
        tester,
        () =>
            controller.serviceSettingsLoaded &&
            !controller.serviceSettingsLoading &&
            tester
                    .widget<FilledButton>(
                      find.byKey(const ValueKey('save-settings')),
                    )
                    .onPressed !=
                null,
        reason: 'Retry must finish source loading and the scheduled secure read before service Save is available',
      );
      expect(
        tester.widget<TextField>(_field('模型 ID')).controller!.text,
        'saved-model',
      );
      expect(controller.serviceSettingsReadError, isNull);
    },
  );

  testWidgets(
    'learning failure exposes retry and leaves edited service fields alone',
    (tester) async {
      api.failLearning = true;
      await _show(tester, controller);
      await tester.runAsync(() async {
        opening = controller.start();
        await opening;
      });
      await tester.pump();
      expect(controller.learningSettingsLoaded, isFalse);
      expect(
        find.byKey(const ValueKey('retry-learning-settings')),
        findsOneWidget,
      );
      expect(
        tester
            .widget<TextField>(find.byKey(const ValueKey('desired-retention')))
            .controller!
            .text,
        '',
      );
      await tester.enterText(_field('模型 ID'), 'keep-my-edit');
      api.failLearning = false;
      await tester.tap(find.byKey(const ValueKey('retry-learning-settings')));
      await _pumpUntil(
        tester,
        () =>
            controller.learningSettingsLoaded &&
            tester
                    .widget<TextField>(
                      find.byKey(const ValueKey('desired-retention')),
                    )
                    .controller!
                    .text ==
                '93',
        reason: 'Actual retry button must deliver the persisted learning value to the form',
      );
      expect(api.learningCalls, 2);
      expect(
        tester
            .widget<TextField>(find.byKey(const ValueKey('desired-retention')))
            .controller!
            .text,
        '93',
      );
      expect(
        tester.widget<TextField>(_field('模型 ID')).controller!.text,
        'keep-my-edit',
      );
    },
  );

  testWidgets(
    'late secure read cannot refill a key the user typed and then cleared',
    (tester) async {
      final delayed = Completer<Map<String, String>>();
      var reads = 0;
      secrets = () => ++reads == 1
          ? Future.value({'saved-key': 'synthetic-old-key'})
          : delayed.future;
      await _show(tester, controller);
      await tester.runAsync(() async {
        opening = controller.start();
        await opening;
      });
      await tester.pump();
      await tester.pump();
      final key = find.byKey(const ValueKey('api-key-saved'));
      await tester.enterText(key, 'synthetic-user-key');
      await tester.enterText(key, '');
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('save-settings')))
            .onPressed,
        isNull,
      );
      delayed.complete({'saved-key': 'synthetic-old-key'});
      await tester.pump();
      expect(tester.widget<TextField>(key).controller!.text, '');
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('save-settings')))
            .onPressed,
        isNotNull,
      );
    },
  );

  testWidgets(
    'secure read failure retries once in flight and preserves a replacement key',
    (tester) async {
      final retry = Completer<Map<String, String>>();
      var reads = 0;
      secrets = () {
        reads++;
        if (reads == 1) return Future.value({'saved-key': 'synthetic-old-key'});
        if (reads == 2) {
          return Future.error(
            StateError('Controlled secure storage unavailable'),
          );
        }
        return retry.future;
      };
      await _show(tester, controller);
      await tester.runAsync(() async {
        opening = controller.start();
        await opening;
      });
      await _pumpUntil(
        tester,
        () => find
            .byKey(const ValueKey('retry-settings-secrets'))
            .evaluate()
            .isNotEmpty,
        reason: 'The scheduled failed secure read must render its real retry control',
      );
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('save-settings')))
            .onPressed,
        isNull,
      );
      final key = find.byKey(const ValueKey('api-key-saved'));
      await tester.enterText(key, 'synthetic-replacement');
      await tester.tap(find.byKey(const ValueKey('retry-settings-secrets')));
      await tester.tap(find.byKey(const ValueKey('retry-settings-secrets')));
      expect(
        reads,
        3,
        reason: 'Both presses share the single pending secure read',
      );
      retry.complete({'saved-key': 'synthetic-old-key'});
      await _pumpUntil(
        tester,
        () =>
            find
                .byKey(const ValueKey('retry-settings-secrets'))
                .evaluate()
                .isEmpty &&
            tester
                    .widget<FilledButton>(
                      find.byKey(const ValueKey('save-settings')),
                    )
                    .onPressed !=
                null,
        reason: 'Secure retry must settle and render safe service Save before the test completes',
      );
      expect(
        tester.widget<TextField>(key).controller!.text,
        'synthetic-replacement',
      );
      expect(
        find.byKey(const ValueKey('retry-settings-secrets')),
        findsNothing,
      );
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('save-settings')))
            .onPressed,
        isNotNull,
      );
    },
  );
}
