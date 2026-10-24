import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/pages/import_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _CatalogApi implements WorkspaceApi, SpeechServiceCatalog {
  int catalogCalls = 0;
  int configureCalls = 0;
  bool failCatalog = false;
  bool sharedModel = false;
  bool legacyFile = false;

  @override
  Future<List<Map<String, dynamic>>> speechServicePresets() async {
    catalogCalls++;
    if (failCatalog) throw StateError('synthetic-secret-must-not-be-shown');
    return [
      {
        'id': 'fixture-cloud',
        'label': '测试语音供应商',
        'file_models': [if (!legacyFile) 'file-model'],
        if (legacyFile) 'legacy_file_models': ['file-model'],
        'realtime_models': ['live-model', if (sharedModel) 'file-model'],
        if (sharedModel) 'model_labels': {'file-model': '豆包流式语音识别模型 2.0'},
        'credential_fields': [
          {'id': 'api_key', 'label': '语音测试密钥'},
        ],
        'option_fields': <dynamic>[],
        'file_endpoint': 'https://fixture.invalid/file',
        'realtime_endpoint': 'wss://fixture.invalid/live',
      },
    ];
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> keys,
  ) async {
    configureCalls++;
  }

  @override
  Future<void> open(String _) async {}
  @override
  Future<dynamic> query(Map<String, dynamic> _) async => <dynamic>[];
  @override
  Future<dynamic> write(PendingWrite _) async =>
      throw StateError('No dispatch expected');
}

Map<String, dynamic> _speech() => {
  'schema_version': 1,
  'profiles': [
    for (final kind in ['file', 'live'])
      {
        'id': kind,
        'provider_id': 'fixture-cloud',
        'model': '$kind-model',
        'credential_refs': {'api_key': '$kind-key'},
        'options': <String, dynamic>{},
      },
  ],
  'routes': {
    'file_asr': {'kind': 'cloud', 'profile_id': 'file'},
    'dictation_asr': {'kind': 'cloud', 'profile_id': 'live'},
  },
};

class _Controller extends WorkspaceController {
  _Controller(_CatalogApi api, {Future<Map<String, String>> Function()? keys})
    : super(
        api: api,
        root: Directory('build/test-speech-settings-ui'),
        outbox: RequestOutbox(
          Directory('build/test-speech-settings-ui/outbox'),
          newId: () => 'unused',
        ),
        loadSecrets:
            keys ??
            () async => {
              'chat-key': 'chat-secret',
              'file-key': 'file-secret',
              'live-key': 'live-secret',
            },
      ) {
    ready = true;
    serviceSettingsLoaded = true;
    learningSettingsLoaded = true;
    serviceConfig = {
      'profiles': [
        {
          'id': 'chat',
          'endpoint': 'https://fixture.invalid/chat/completions',
          'model': 'chat-model',
          'credential_ref': 'chat-key',
        },
      ],
      'routes': {'group_fragments': 'chat'},
      'speech': _speech(),
    };
    preferences = {
      'whisper_model': 'saved-local',
      'unrendered_setting': 'preserve',
    };
  }

  Map<String, dynamic>? saved;
  Map<String, String>? savedKeys;
  Map<String, dynamic>? savedPreferences;

  @override
  Future<void> saveSettings(
    Map<String, dynamic> config,
    Map<String, String> keys,
    Map<String, dynamic> prefs,
  ) async {
    saved = jsonDecode(jsonEncode(config)) as Map<String, dynamic>;
    savedKeys = Map.from(keys);
    savedPreferences = Map.from(prefs);
    notice = '服务配置校验通过，设置已保存在这台设备。';
  }
}

Finder _key(String key) => find.byKey(ValueKey(key));

Future<void> _show(WidgetTester tester, _Controller controller) async {
  tester.view.devicePixelRatio = 1;
  tester.view.physicalSize = const Size(1400, 6000);
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(controller.dispose);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: WorkspaceScope(notifier: controller, child: const SettingsPage()),
      ),
    ),
  );
  await tester.pump(const Duration(milliseconds: 1));
  await tester.pumpAndSettle();
}

List<String?> _routeItems(WidgetTester tester, String operation) {
  final dropdown = find.descendant(
    of: _key('speech-route-$operation'),
    matching: find.byType(DropdownButton<String>),
  );
  expect(dropdown, findsOneWidget);
  return [
    for (final item in tester.widget<DropdownButton<String>>(dropdown).items!)
      item.value,
  ];
}

void main() {
  testWidgets(
    'legacy file route is labeled without changing saved identity or microphone route',
    (tester) async {
      final api = _CatalogApi()..legacyFile = true;
      final controller = _Controller(api);
      await _show(tester, controller);
      expect(find.text('当前选择：旧版文件流式识别'), findsOneWidget);
      expect(find.textContaining('长课上传接近实时速度'), findsOneWidget);
      expect(_routeItems(tester, 'file_asr'), ['__local__', 'profile:file']);
      expect(_routeItems(tester, 'dictation_asr'), [
        '__disabled__',
        'profile:live',
      ]);
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      expect(controller.saved!['speech'], _speech());
      expect(api.configureCalls, 0);
    },
  );
  testWidgets(
    'removing a selected text service detaches fields and saves cleared routes',
    (tester) async {
      final controller = _Controller(_CatalogApi());
      await _show(tester, controller);
      final card = _key('service-profile-chat');
      await tester.ensureVisible(card);
      await tester.tap(
        find.descendant(of: card, matching: find.byTooltip('移除服务')),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(card, findsNothing);
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      expect(controller.saved!['profiles'], isEmpty);
      expect(controller.saved!['routes']['group_fragments'], isNull);
    },
  );

  testWidgets(
    'removing a selected speech service detaches fields and clears its route',
    (tester) async {
      final controller = _Controller(_CatalogApi());
      controller.preferences['windows_gpu_offline_v1'] = true;
      await _show(tester, controller);
      final card = _key('speech-profile-file');
      await tester.ensureVisible(card);
      await tester.tap(
        find.descendant(of: card, matching: find.byTooltip('移除语音服务')),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(card, findsNothing);
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      final speech = controller.saved!['speech'] as Map;
      expect((speech['profiles'] as List).map((p) => p['id']), ['live']);
      expect(speech['routes']['file_asr'], {'kind': 'local_whisper'});
      if (Platform.isWindows) {
        expect(controller.savedPreferences!['windows_gpu_offline_v1'], isFalse);
      }
      expect(speech['routes']['dictation_asr'], {
        'kind': 'cloud',
        'profile_id': 'live',
      });
    },
  );
  testWidgets(
    'file-only selection explains the empty dictation route and marks live model choices',
    (tester) async {
      final api = _CatalogApi();
      final controller = _Controller(api);
      final speech = controller.serviceConfig['speech'] as Map<String, dynamic>;
      speech['profiles'] = [(speech['profiles'] as List).first];
      speech['routes']['dictation_asr'] = {'kind': 'disabled'};
      await _show(tester, controller);
      expect(_routeItems(tester, 'dictation_asr'), ['__disabled__']);
      expect(find.textContaining('仅支持文件识别的型号不会出现在此列表中'), findsOneWidget);
      final dropdown = tester.widget<DropdownButton<String>>(
        find.descendant(
          of: _key('speech-model-options-file'),
          matching: find.byType(DropdownButton<String>),
        ),
      );
      expect(dropdown.items!.map((item) => (item.child as Text).data), [
        'file-model（文件识别）',
        'live-model（实时听写）',
      ]);
      expect(api.configureCalls, 0);
    },
  );

  testWidgets(
    'catalog display names preserve protocol identity and allow one profile for both speech uses',
    (tester) async {
      final api = _CatalogApi()..sharedModel = true;
      final controller = _Controller(api);
      final speech = controller.serviceConfig['speech'] as Map<String, dynamic>;
      speech['profiles'] = [(speech['profiles'] as List).first];
      speech['routes'] = {
        'file_asr': {'kind': 'cloud', 'profile_id': 'file'},
        'dictation_asr': {'kind': 'cloud', 'profile_id': 'file'},
      };
      await _show(tester, controller);
      expect(_routeItems(tester, 'file_asr'), ['__local__', 'profile:file']);
      expect(_routeItems(tester, 'dictation_asr'), [
        '__disabled__',
        'profile:file',
      ]);
      final modelDropdown = tester.widget<DropdownButton<String>>(
        find.descendant(
          of: _key('speech-model-options-file'),
          matching: find.byType(DropdownButton<String>),
        ),
      );
      expect(modelDropdown.value, 'file-model');
      expect(
        (modelDropdown.items!.first.child as Text).data,
        '豆包流式语音识别模型 2.0（文件识别／实时听写）',
      );
      expect(_key('speech-model-file'), findsNothing);
      expect(api.configureCalls, 0);
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      final savedSpeech = controller.saved!['speech'] as Map<String, dynamic>;
      expect((savedSpeech['profiles'] as List).single['model'], 'file-model');
      expect(savedSpeech['routes'], speech['routes']);
      expect(controller.savedKeys!['file-key'], 'file-secret');
      expect(api.configureCalls, 0);
    },
  );

  testWidgets(
    'two speech uses stay separate from unified text processing and optional review',
    (tester) async {
      final api = _CatalogApi();
      final controller = _Controller(api);
      await _show(tester, controller);
      expect(api.catalogCalls, 1);
      expect(
        api.configureCalls,
        0,
        reason: 'Reading the offline catalog cannot configure or dispatch',
      );
      expect(_routeItems(tester, 'file_asr'), ['__local__', 'profile:file']);
      expect(_routeItems(tester, 'dictation_asr'), [
        '__disabled__',
        'profile:live',
      ]);
      expect(find.text('文字处理（划句、清洗、翻译）'), findsOneWidget);
      expect(find.text('独立核对（可选）'), findsOneWidget);
      expect(find.text('整理句子'), findsNothing);
      expect(find.text('文稿整理'), findsNothing);
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      expect(controller.saved!['speech'], _speech());
      expect(controller.saved!['routes']['text_processing'], 'chat');
      expect(controller.saved!['routes'].containsKey('group_fragments'), isFalse);
      expect(controller.savedKeys!['file-key'], 'file-secret');
      expect(controller.savedKeys!['live-key'], 'live-secret');
      expect(controller.savedPreferences!['unrendered_setting'], 'preserve');
    },
  );

  testWidgets(
    'catalog failure keeps existing speech and does not block saving text settings',
    (tester) async {
      final api = _CatalogApi()..failCatalog = true;
      final controller = _Controller(api);
      await _show(tester, controller);
      expect(find.textContaining('语音服务目录暂时无法读取'), findsOneWidget);
      expect(
        find.textContaining('synthetic-secret-must-not-be-shown'),
        findsNothing,
      );
      expect(
        tester.widget<TextField>(_key('speech-model-file')).controller!.text,
        'file-model',
      );
      await tester.enterText(_key('service-model-chat'), 'changed-chat-model');
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      expect(controller.saved!['profiles'][0]['model'], 'changed-chat-model');
      expect(controller.saved!['speech'], _speech());
      expect(api.configureCalls, 0);
    },
  );

  testWidgets(
    'late secure read never replaces a speech key already edited or cleared',
    (tester) async {
      final gate = Completer<Map<String, String>>();
      final controller = _Controller(_CatalogApi(), keys: () => gate.future);
      await _show(tester, controller);
      expect(
        tester.widget<FilledButton>(_key('save-settings')).onPressed,
        isNull,
      );
      await tester.enterText(_key('speech-key-file-api_key'), 'typed-new-key');
      await tester.enterText(_key('speech-key-live-api_key'), 'temporary');
      await tester.enterText(_key('speech-key-live-api_key'), '');
      gate.complete({'file-key': 'late-old-key', 'live-key': 'late-other-key'});
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<TextField>(_key('speech-key-file-api_key'))
            .controller!
            .text,
        'typed-new-key',
      );
      expect(
        tester
            .widget<TextField>(_key('speech-key-live-api_key'))
            .controller!
            .text,
        isEmpty,
      );
      expect(
        tester.widget<FilledButton>(_key('save-settings')).onPressed,
        isNotNull,
      );
    },
  );
  testWidgets(
    'Windows local route requires explicit GPU offline confirmation and cloud clears it',
    (tester) async {
      final controller = _Controller(_CatalogApi());
      (controller.serviceConfig['speech'] as Map)['routes']['file_asr'] = {
        'kind': 'local_whisper',
      };
      await _show(tester, controller);
      final confirm = _key('windows-gpu-offline-confirm');
      expect(tester.widget<CheckboxListTile>(confirm).value, isFalse);
      expect(find.textContaining('不翻译，保留原文原声'), findsOneWidget);
      await tester.ensureVisible(confirm);
      await tester.tap(confirm);
      await tester.pumpAndSettle();
      expect(tester.widget<CheckboxListTile>(confirm).value, isTrue);
      final field = find.descendant(
        of: _key('speech-route-file_asr'),
        matching: find.byType(DropdownButton<String>),
      );
      tester.widget<DropdownButton<String>>(field).onChanged!('profile:file');
      await tester.pumpAndSettle();
      expect(confirm, findsNothing);
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      expect(controller.saved!['speech']['routes']['file_asr'], {
        'kind': 'cloud',
        'profile_id': 'file',
      });
      expect(controller.savedPreferences!['windows_gpu_offline_v1'], isFalse);
      tester.widget<DropdownButton<String>>(field).onChanged!('__local__');
      await tester.pumpAndSettle();
      expect(tester.widget<CheckboxListTile>(confirm).value, isFalse);
      await tester.ensureVisible(confirm);
      await tester.tap(confirm);
      await tester.pumpAndSettle();
      await tester.ensureVisible(_key('save-settings'));
      await tester.tap(_key('save-settings'));
      await tester.pumpAndSettle();
      expect(controller.savedPreferences!['windows_gpu_offline_v1'], isTrue);
      expect(controller.saved!['speech']['routes']['file_asr'], {
        'kind': 'local_whisper',
      });
      expect((controller.api as _CatalogApi).configureCalls, 0);
    },
    skip: !Platform.isWindows,
  );

  testWidgets(
    'Windows offline import shows the selected mode and settings link without starting work',
    (tester) async {
      final api = _CatalogApi();
      final controller = _Controller(api);
      (controller.serviceConfig['speech'] as Map)['routes']['file_asr'] = {
        'kind': 'local_whisper',
      };
      controller.preferences['windows_gpu_offline_v1'] = true;
      final nav = ShellNav();
      addTearDown(controller.dispose);
      addTearDown(nav.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: controller,
              child: ImportPage(nav: nav),
            ),
          ),
        ),
      );
      expect(find.text('GPU 英文离线 · 不翻译 · 保留原文原声'), findsOneWidget);
      expect(find.text('尚未导入本地语音识别模型，请先到设置导入并保存。'), findsOneWidget);
      final settings = _key('audio-import-settings');
      await tester.ensureVisible(settings);
      await tester.tap(settings);
      await tester.pumpAndSettle();
      expect(nav.current, ShellPageId.settings);
      expect(api.configureCalls, 0);
      expect(api.catalogCalls, 0);
      expect(controller.lastSubmittedJobId, isNull);
    },
    skip: !Platform.isWindows,
  );

  testWidgets('GPU ASR and text service policy save and reopen independently', (
    tester,
  ) async {
    final controller = _Controller(_CatalogApi());
    (controller.serviceConfig['speech'] as Map)['routes']['file_asr'] = {
      'kind': 'local_whisper',
    };
    controller.preferences['windows_gpu_offline_v1'] = true;
    await _show(tester, controller);
    final field = find.descendant(
      of: _key('windows-local-text-policy'),
      matching: find.byType(DropdownButton<String>),
    );
    expect(tester.widget<DropdownButton<String>>(field).value, 'original');
    tester.widget<DropdownButton<String>>(field).onChanged!('services');
    await tester.pumpAndSettle();
    expect(
      tester
          .widget<CheckboxListTile>(_key('windows-gpu-offline-confirm'))
          .value,
      isTrue,
    );
    await tester.ensureVisible(_key('save-settings'));
    await tester.tap(_key('save-settings'));
    await tester.pumpAndSettle();
    expect(controller.savedPreferences!['windows_gpu_offline_v1'], isTrue);
    expect(
      controller.savedPreferences!['windows_local_text_services_v1'],
      isTrue,
    );
    expect(controller.saved!['routes']['text_processing'], 'chat');
    expect(controller.saved!['speech']['routes']['file_asr'], {
      'kind': 'local_whisper',
    });
    final restored = _Controller(_CatalogApi())
      ..preferences = Map.from(controller.savedPreferences!)
      ..serviceConfig = Map.from(controller.saved!);
    await tester.pumpWidget(const SizedBox.shrink());
    await _show(tester, restored);
    final restoredField = find.descendant(
      of: _key('windows-local-text-policy'),
      matching: find.byType(DropdownButton<String>),
    );
    expect(
      tester.widget<DropdownButton<String>>(restoredField).value,
      'services',
    );
    expect(
      tester
          .widget<CheckboxListTile>(_key('windows-gpu-offline-confirm'))
          .value,
      isTrue,
    );
    expect((restored.api as _CatalogApi).configureCalls, 0);
    tester.view.physicalSize = const Size(430, 900);
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(
      _key('windows-local-text-policy'),
      280,
      scrollable: find.byType(Scrollable).first,
      maxScrolls: 40,
    );
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
  }, skip: !Platform.isWindows);
}
