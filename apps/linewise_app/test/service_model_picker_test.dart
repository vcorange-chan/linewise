import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _ManualApi implements WorkspaceApi {
  Map<String, dynamic>? configured;
  @override
  Future<void> open(String _) async {}

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    configured = config;
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async => <dynamic>[];

  @override
  Future<dynamic> write(PendingWrite request) async =>
      throw StateError('No business dispatch expected');
}

class _DiscoveryApi extends _ManualApi implements ServiceModelDiscovery {
  int catalogCalls = 0;
  final requests = <({String endpoint, String key})>[];
  Future<Map<String, dynamic>> Function()? response;

  @override
  Future<List<Map<String, dynamic>>> servicePresets() async {
    catalogCalls++;
    return [
      {
        'id': 'example',
        'label': '示例云',
        'chat_endpoint': 'https://example.invalid/v1/chat/completions',
        'discovery_hint': '账号可用模型以实际返回为准。',
        'console_url': 'https://console.example.invalid/models',
      },
      {
        'id': 'another',
        'label': '另一云',
        'chat_endpoint': 'https://another.invalid/v1/chat/completions',
        'discovery_hint': '从控制台复制已开通的模型 ID。',
      },
    ];
  }

  @override
  Future<Map<String, dynamic>> discoverServiceModels({
    required String chatEndpoint,
    required String apiKey,
  }) {
    requests.add((endpoint: chatEndpoint, key: apiKey));
    return response?.call() ?? Future.value(_models());
  }
}

Map<String, dynamic> _models({String source = 'service'}) => {
  'source': source,
  'notice': source == 'service' ? '已读取账号模型。' : '仅供参考，请按账号权限选择。',
  'models': [
    {'id': 'chat-fast', 'name': '快速'},
    {'id': 'chat-pro', 'name': '专业'},
  ],
};

WorkspaceController _controller(WorkspaceApi api, {Directory? root}) {
  final controller = WorkspaceController(
    api: api,
    root: root ?? Directory('build/test-service-model-picker'),
    outbox: RequestOutbox(
      Directory('build/test-service-model-picker/outbox'),
      newId: () => 'unused',
    ),
    loadSecrets: () async => {'saved-key': 'synthetic-key'},
  );
  controller.ready = true;
  controller.serviceSettingsLoaded = true;
  controller.learningSettingsLoaded = true;
  controller.serviceConfig = {
    'profiles': [
      {
        'id': 'saved',
        'credential_ref': 'saved-key',
        'endpoint': 'https://custom.invalid/chat/completions',
        'model': 'saved-model',
      },
    ],
    'routes': {'group_fragments': 'saved'},
  };
  return controller;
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
  await tester.pump(const Duration(milliseconds: 1));
  await tester.pump();
}

Finder _key(String key) => find.byKey(ValueKey(key));

String _fieldText(WidgetTester tester, String key) =>
    tester.widget<TextField>(_key(key)).controller!.text;

Future<void> _fetch(WidgetTester tester) async {
  await tester.tap(_key('discover-models-saved'));
  await tester.pump();
}

bool _saveEnabled(WidgetTester tester) =>
    tester.widget<FilledButton>(_key('save-settings')).onPressed != null;

void main() {
  for (final mixed in [false, true]) {
    testWidgets('legacy text routes mixed=$mixed migrate only through save', (
      tester,
    ) async {
      final parent = Directory('build/test-unified-text-settings');
      final root = (await tester.runAsync(() async {
        await parent.create(recursive: true);
        return parent.createTemp('settings-');
      }))!;
      addTearDown(
        () => tester.runAsync(() async {
          final owner = await parent.resolveSymbolicLinks();
          final target = await root.resolveSymbolicLinks();
          expect(target.startsWith('$owner${Platform.pathSeparator}'), isTrue);
          await root.delete(recursive: true);
        }),
      );
      final api = _ManualApi();
      final controller = _controller(api, root: root);
      addTearDown(controller.dispose);
      controller.serviceConfig['profiles'] = <Map<String, dynamic>>[
        Map<String, dynamic>.from(
          controller.serviceConfig['profiles'][0] as Map,
        ),
        {
          'id': 'other',
          'credential_ref': 'saved-key',
          'endpoint': 'https://other.invalid/chat/completions',
          'model': 'other-model',
        },
      ];
      final originalRoutes = <String, dynamic>{
        'group_fragments': 'saved',
        'rewrite_sentence': mixed ? 'other' : 'saved',
        'translate': 'saved',
        'verify_equivalence': null,
      };
      controller.serviceConfig['routes'] = originalRoutes;
      await _show(tester, controller);
      expect(find.text('文字处理（划句、清洗、翻译）'), findsOneWidget);
      expect(find.text('独立核对（可选）'), findsOneWidget);
      expect(find.text('文稿整理'), findsNothing);
      expect(find.text('整理句子'), findsNothing);
      expect(controller.serviceConfig['routes'], originalRoutes);
      Future<void> save() async {
        await tester.runAsync(() async {
          await tester.tap(_key('save-settings'));
          final deadline = DateTime.now().add(const Duration(seconds: 5));
          while (controller.busy && DateTime.now().isBefore(deadline)) {
            await Future<void>.delayed(const Duration(milliseconds: 5));
          }
          expect(controller.busy, isFalse);
        });
        await tester.pumpAndSettle();
      }

      if (mixed) {
        expect(find.text('旧配置使用多个服务，请选择统一文字服务'), findsOneWidget);
        await save();
        expect(api.configured!['routes'], originalRoutes);
        await tester.tap(_key('text_processing-__legacy_text_routes__'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('服务 1 · saved-model').last);
        await tester.pumpAndSettle();
      }
      await save();
      expect(api.configured!['routes'], {
        'text_processing': 'saved',
        'verify_equivalence': null,
      });
      final body = await tester.runAsync(
        () => File('${root.path}/settings.json').readAsString(),
      );
      expect((jsonDecode(body!) as Map)['services']['routes'], {
        'text_processing': 'saved',
        'verify_equivalence': null,
      });
      expect(tester.takeException(), isNull);
    });
  }

  for (final initialLimit in <int?>[null, 2]) {
    testWidgets('account concurrency $initialLimit survives save and reopen', (
      tester,
    ) async {
      final parent = Directory('build/test-service-concurrency');
      final root = (await tester.runAsync(() async {
        await parent.create(recursive: true);
        return parent.createTemp('settings-');
      }))!;
      addTearDown(() async {
        await tester.runAsync(() async {
          final owner = await parent.resolveSymbolicLinks();
          final target = await root.resolveSymbolicLinks();
          expect(target.startsWith('$owner${Platform.pathSeparator}'), isTrue);
          await root.delete(recursive: true);
        });
      });
      final api = _ManualApi();
      final controller = _controller(api, root: root);
      addTearDown(controller.dispose);
      final profile = Map<String, dynamic>.from(
        controller.serviceConfig['profiles'][0] as Map,
      );
      controller.serviceConfig['profiles'] = <Map<String, dynamic>>[profile];
      if (initialLimit != null) profile['max_concurrency'] = initialLimit;
      await _show(tester, controller);
      expect(
        tester
            .widget<DropdownButtonFormField<int>>(
              _key('service-concurrency-saved'),
            )
            .initialValue,
        initialLimit ?? 0,
      );
      await tester.runAsync(() async {
        await tester.tap(_key('save-settings'));
        final deadline = DateTime.now().add(const Duration(seconds: 5));
        while (controller.busy && DateTime.now().isBefore(deadline)) {
          await Future<void>.delayed(const Duration(milliseconds: 5));
        }
        expect(controller.busy, isFalse);
      });
      await tester.pumpAndSettle();
      expect(api.configured, isNotNull);
      final body = await tester.runAsync(
        () => File('${root.path}/settings.json').readAsString(),
      );
      final saved = (jsonDecode(body!) as Map)['services'] as Map;
      final savedProfile = (saved['profiles'] as List).single as Map;
      expect(savedProfile['max_concurrency'], initialLimit);
      expect(savedProfile.containsKey('max_concurrency'), initialLimit != null);
      await tester.pumpWidget(const SizedBox());
      final reopened = _controller(_ManualApi(), root: root)
        ..serviceConfig = Map<String, dynamic>.from(saved);
      addTearDown(reopened.dispose);
      await _show(tester, reopened);
      expect(
        tester
            .widget<DropdownButtonFormField<int>>(
              _key('service-concurrency-saved'),
            )
            .initialValue,
        initialLimit ?? 0,
      );
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('new services default to one request and allow a higher quota', (
    tester,
  ) async {
    final controller = _controller(_ManualApi());
    addTearDown(controller.dispose);
    controller.serviceConfig['profiles'] = <Map<String, dynamic>>[];
    controller.serviceConfig['routes'] = <String, dynamic>{};
    await _show(tester, controller);
    await tester.tap(find.text('添加服务'));
    await tester.pumpAndSettle();
    final concurrency = find.byWidgetPredicate(
      (widget) =>
          widget is DropdownButtonFormField<int> &&
          widget.key.toString().contains('service-concurrency-'),
    );
    expect(
      tester.widget<DropdownButtonFormField<int>>(concurrency).initialValue,
      1,
    );
    await tester.tap(concurrency);
    await tester.pumpAndSettle();
    await tester.tap(find.text('2个').last);
    await tester.pumpAndSettle();
    expect(find.text('2个'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('preset and model selection use the optional shared capability', (
    tester,
  ) async {
    final api = _DiscoveryApi();
    final controller = _controller(api);
    addTearDown(controller.dispose);
    await _show(tester, controller);
    expect(api.catalogCalls, 1);
    expect(api.requests, isEmpty, reason: 'Opening settings must stay offline');
    await tester.tap(_key('service-preset-saved'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('示例云').last);
    await tester.pumpAndSettle();
    expect(
      _fieldText(tester, 'service-endpoint-saved'),
      'https://example.invalid/v1/chat/completions',
    );
    expect(_fieldText(tester, 'service-model-saved'), isEmpty);
    expect(_fieldText(tester, 'api-key-saved'), 'synthetic-key');
    expect(find.text('已切换服务商，原模型 ID 已清空。请填写对应密钥，再选择或手填模型 ID。'), findsOneWidget);
    expect(find.text('账号可用模型以实际返回为准。'), findsOneWidget);
    expect(
      tester.widget<SelectableText>(_key('service-console-saved')).data,
      '控制台：https://console.example.invalid/models',
    );

    await _fetch(tester);
    await tester.pumpAndSettle();
    expect(
      api.requests.single.endpoint,
      'https://example.invalid/v1/chat/completions',
    );
    expect(api.requests.single.key, 'synthetic-key');
    expect(
      _fieldText(tester, 'service-model-saved'),
      isEmpty,
      reason: 'Fetching a list must not automatically choose a model',
    );
    await tester.tap(_key('service-model-options-saved'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('chat-pro · 专业').last);
    await tester.pumpAndSettle();
    expect(_fieldText(tester, 'service-model-saved'), 'chat-pro');
    expect(_key('service-model-change-saved'), findsNothing);
    expect(api.catalogCalls, 1);
    expect(_saveEnabled(tester), isTrue);
  });

  testWidgets('switching providers clears the model and fences the old list', (
    tester,
  ) async {
    final reply = Completer<Map<String, dynamic>>();
    final api = _DiscoveryApi()..response = () => reply.future;
    final controller = _controller(api);
    controller.serviceConfig['profiles'][0]['endpoint'] =
        'https://example.invalid/v1/chat/completions';
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    await tester.tap(_key('service-preset-saved'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('另一云').last);
    await tester.pumpAndSettle();
    expect(_fieldText(tester, 'service-model-saved'), isEmpty);
    expect(
      _fieldText(tester, 'service-endpoint-saved'),
      'https://another.invalid/v1/chat/completions',
    );
    expect(_key('service-model-change-saved'), findsOneWidget);
    reply.complete(_models());
    await tester.pumpAndSettle();
    expect(_key('service-model-options-saved'), findsNothing);
    expect(find.text('已读取账号模型。'), findsNothing);
    await tester.enterText(_key('service-model-saved'), 'account-new-model-id');
    await tester.pump();
    expect(_fieldText(tester, 'service-model-saved'), 'account-new-model-id');
    expect(_key('service-model-change-saved'), findsNothing);
    expect(api.requests, hasLength(1));
    expect(controller.serviceConfig['profiles'][0]['model'], 'saved-model');
  });

  testWidgets('empty model list points to console and permits an account ID', (
    tester,
  ) async {
    final api = _DiscoveryApi()
      ..response = () async => {
        'source': 'official_reference',
        'notice': '从控制台复制已开通的模型 ID。',
        'models': <Map<String, dynamic>>[],
      };
    final controller = _controller(api);
    controller.serviceConfig['profiles'][0]['endpoint'] =
        'https://example.invalid/v1/chat/completions';
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    await tester.pumpAndSettle();
    expect(_key('service-model-options-saved'), findsNothing);
    expect(
      tester.widget<SelectableText>(_key('service-console-saved')).data,
      '控制台：https://console.example.invalid/models',
    );
    expect(
      find.text('没有列表或找不到模型？到服务商控制台查看已开通的模型 ID，再填入上方；模型不限于列表。'),
      findsOneWidget,
    );
    await tester.enterText(
      _key('service-model-saved'),
      'my-enabled-deployment',
    );
    await tester.pump();
    expect(_fieldText(tester, 'service-model-saved'), 'my-enabled-deployment');
    expect(_saveEnabled(tester), isTrue);
  });

  testWidgets('editing endpoint and restoring it still invalidates old reply', (
    tester,
  ) async {
    final reply = Completer<Map<String, dynamic>>();
    final api = _DiscoveryApi()..response = () => reply.future;
    final controller = _controller(api);
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    expect(_saveEnabled(tester), isTrue);
    expect(_fieldText(tester, 'service-model-saved'), 'saved-model');
    await tester.enterText(
      _key('service-endpoint-saved'),
      'https://replacement.invalid/chat/completions',
    );
    await tester.enterText(
      _key('service-endpoint-saved'),
      'https://custom.invalid/chat/completions',
    );
    reply.complete(_models());
    await tester.pumpAndSettle();
    expect(_key('service-model-options-saved'), findsNothing);
    expect(find.text('已读取账号模型。'), findsNothing);
    expect(_fieldText(tester, 'service-model-saved'), 'saved-model');
    expect(_saveEnabled(tester), isTrue);
  });

  testWidgets(
    'saved exact endpoint selects preset and custom keeps its inputs',
    (tester) async {
      final api = _DiscoveryApi();
      final controller = _controller(api);
      controller.serviceConfig['profiles'][0]['endpoint'] =
          'https://example.invalid/v1/chat/completions';
      addTearDown(controller.dispose);
      await _show(tester, controller);
      expect(
        tester
            .widget<DropdownButtonFormField<String>>(
              _key('service-preset-saved'),
            )
            .initialValue,
        'example',
      );
      await tester.tap(_key('service-preset-saved'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('自定义兼容服务').last);
      await tester.pumpAndSettle();
      expect(
        _fieldText(tester, 'service-endpoint-saved'),
        'https://example.invalid/v1/chat/completions',
      );
      expect(_fieldText(tester, 'service-model-saved'), 'saved-model');
      expect(_fieldText(tester, 'api-key-saved'), 'synthetic-key');
      expect(api.requests, isEmpty);
    },
  );

  testWidgets('clearing a key fences the previous account model reply', (
    tester,
  ) async {
    final reply = Completer<Map<String, dynamic>>();
    final api = _DiscoveryApi()..response = () => reply.future;
    final controller = _controller(api);
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    expect(_saveEnabled(tester), isTrue);
    expect(_fieldText(tester, 'service-model-saved'), 'saved-model');
    await tester.enterText(_key('api-key-saved'), '');
    reply.complete(_models());
    await tester.pumpAndSettle();
    expect(_fieldText(tester, 'api-key-saved'), isEmpty);
    expect(_key('service-model-options-saved'), findsNothing);
    expect(_fieldText(tester, 'service-model-saved'), 'saved-model');
  });

  testWidgets(
    'moving carets preserves a pending reply and the displayed list',
    (tester) async {
      final reply = Completer<Map<String, dynamic>>();
      final api = _DiscoveryApi()..response = () => reply.future;
      final controller = _controller(api);
      addTearDown(controller.dispose);
      await _show(tester, controller);
      await _fetch(tester);
      final endpoint = tester
          .widget<TextField>(_key('service-endpoint-saved'))
          .controller!;
      final key = tester.widget<TextField>(_key('api-key-saved')).controller!;
      endpoint.selection = const TextSelection.collapsed(offset: 5);
      key.selection = const TextSelection.collapsed(offset: 3);
      await tester.pump();
      reply.complete(_models());
      await tester.pumpAndSettle();
      expect(_key('service-model-options-saved'), findsOneWidget);
      expect(find.text('已读取账号模型。'), findsOneWidget);
      endpoint.selection = const TextSelection.collapsed(offset: 0);
      key.selection = const TextSelection.collapsed(offset: 0);
      // A manual model edit also rebuilds the page, so a list cleared silently
      // by a controller listener cannot pass just because old widgets survived.
      await tester.enterText(_key('service-model-saved'), 'manual-after-fetch');
      await tester.pump();
      expect(_key('service-model-options-saved'), findsOneWidget);
      expect(_fieldText(tester, 'service-model-saved'), 'manual-after-fetch');
      expect(api.requests, hasLength(1));
    },
  );

  testWidgets('removing a profile discards reply without blocking saving', (
    tester,
  ) async {
    final reply = Completer<Map<String, dynamic>>();
    final api = _DiscoveryApi()..response = () => reply.future;
    final controller = _controller(api);
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    await tester.tap(find.byTooltip('移除服务'));
    await tester.pump();
    expect(_saveEnabled(tester), isTrue);
    reply.complete(_models());
    await tester.pumpAndSettle();
    expect(_key('service-profile-saved'), findsNothing);
    expect(find.text('已读取账号模型。'), findsNothing);
    expect(controller.serviceConfig['profiles'][0]['model'], 'saved-model');
    expect(_saveEnabled(tester), isTrue);
    expect(tester.takeException(), isNull);
  });

  testWidgets('discovery failure keeps the saved model and shows safe error', (
    tester,
  ) async {
    final api = _DiscoveryApi()
      ..response = () =>
          Future.error(const ServiceModelDiscoveryFailure('服务暂时不可用，请稍后再试。'));
    final controller = _controller(api);
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    await tester.pumpAndSettle();
    expect(find.text('服务暂时不可用，请稍后再试。'), findsOneWidget);
    expect(_fieldText(tester, 'service-model-saved'), 'saved-model');
    expect(controller.serviceConfig['profiles'][0]['model'], 'saved-model');
    expect(_saveEnabled(tester), isTrue);
  });

  testWidgets('official references are labelled and keep manual model entry', (
    tester,
  ) async {
    final api = _DiscoveryApi()
      ..response = () async => _models(source: 'official_reference');
    final controller = _controller(api);
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    await tester.pumpAndSettle();
    expect(find.text('官方参考列表：尚未验证当前账号可用的模型。'), findsOneWidget);
    expect(_fieldText(tester, 'service-model-saved'), 'saved-model');
    await tester.enterText(_key('service-model-saved'), 'my-deployment-id');
    await tester.pump();
    expect(_fieldText(tester, 'service-model-saved'), 'my-deployment-id');
  });

  testWidgets('leaving settings discards a pending list safely', (
    tester,
  ) async {
    final reply = Completer<Map<String, dynamic>>();
    final api = _DiscoveryApi()..response = () => reply.future;
    final controller = _controller(api);
    addTearDown(controller.dispose);
    await _show(tester, controller);
    await _fetch(tester);
    await tester.pumpWidget(const SizedBox());
    reply.complete(_models());
    await tester.pump();
    expect(tester.takeException(), isNull);
    expect(controller.serviceConfig['profiles'][0]['model'], 'saved-model');
  });

  testWidgets('transports without discovery retain manual configuration', (
    tester,
  ) async {
    final controller = _controller(_ManualApi());
    addTearDown(controller.dispose);
    await _show(tester, controller);
    expect(_key('service-preset-saved'), findsNothing);
    expect(_key('discover-models-saved'), findsNothing);
    await tester.enterText(_key('service-model-saved'), 'manual-model');
    expect(_fieldText(tester, 'service-model-saved'), 'manual-model');
  });
}
