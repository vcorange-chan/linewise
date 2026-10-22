import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _UnusedApi implements WorkspaceApi {
  @override
  Future<void> open(String _) async => throw StateError('No native IO');
  @override
  Future<void> configure(
    Map<String, dynamic> _,
    Map<String, String> keys,
  ) async => throw StateError('No configure');
  @override
  Future<dynamic> query(Map<String, dynamic> _) async =>
      throw StateError('No query');
  @override
  Future<dynamic> write(PendingWrite _) async => throw StateError('No write');
}

class _ViewWorkspace extends WorkspaceController {
  _ViewWorkspace()
    : super(
        api: _UnusedApi(),
        root: Directory('build/unused-check-ui'),
        outbox: RequestOutbox(
          Directory('build/unused-check-ui/outbox'),
          newId: () => 'unused',
        ),
        loadSecrets: () async => {},
      ) {
    ready = true;
    busy = true;
    serviceSettingsLoaded = true;
    learningSettingsLoaded = true;
    serviceAvailabilityChecking = true;
    notice = '设置已保存，正在检查服务可用性…';
  }

  void results() {
    busy = false;
    serviceAvailabilityChecking = false;
    serviceAvailabilityNotice = '服务检查已结束，逐项结果如下；设置已保存。';
    serviceAvailabilityResults = [
      {
        'domain': 'chat',
        'profile_id': 'primary',
        'model': 'text-example',
        'uses': ['translate', 'group_fragments'],
        'status': 'available',
        'code': 'service.available',
        'message': '文字服务响应正常',
      },
      {
        'domain': 'speech',
        'profile_id': 'voice',
        'model': 'speech-example',
        'uses': ['dictation_asr'],
        'status': 'failed',
        'http_status': 401,
        'provider_code': 'invalid_key',
        'code': 'service.authentication_failed',
        'message': '供应商拒绝此凭据',
        'request_id': 'fixture-request',
      },
      {
        'domain': 'speech',
        'profile_id': 'file',
        'model': 'file-example',
        'uses': ['file_asr'],
        'status': 'unverified',
        'code': 'service.unverified',
        'message': '仅确认连接，识别效果未验证',
      },
      {
        'domain': 'configuration',
        'uses': ['group_fragments'],
        'status': 'unverified',
        'code': 'settings.operation_not_configured',
        'message': '以下文字用途尚未选择服务；使用这些用途前请完成选择。设置仍已保存。',
      },
    ];
    notifyListeners();
  }
}

Future<void> _showControl(WidgetTester tester, Finder target) async {
  if (target.evaluate().isEmpty) {
    await tester.scrollUntilVisible(
      target,
      200,
      scrollable: find
          .descendant(
            of: find.byKey(const ValueKey('workspace-scroll')),
            matching: find.byType(Scrollable),
          )
          .first,
    );
  }
  await tester.ensureVisible(target);
  await tester.pump();
}

void _expectResultColor(
  WidgetTester tester,
  int index, {
  required bool hasError,
}) {
  final status = find.byKey(ValueKey('settings-service-check-status-$index'));
  final errorColor = Theme.of(tester.element(status)).colorScheme.error;
  for (final part in ['status', 'details']) {
    final text = tester.widget<Text>(
      find.byKey(ValueKey('settings-service-check-$part-$index')),
    );
    expect(text.style?.color, hasError ? errorColor : isNull);
  }
}

void main() {
  test('native capability directly forwards one shared check without writes or runtime startup', () async {
    final commands = <Map<String, dynamic>>[];
    var nativeStarts = 0;
    final api = NativeWorkspaceApi(
      platformIsAndroid: true,
      prepareNativeRuntime: () async {
        nativeStarts++;
      },
      readCommand: (command) async {
        commands.add(command);
        return {
          'results': [
            {
              'domain': 'chat',
              'profile_id': 'id',
              'model': 'model',
              'uses': ['translate'],
              'status': 'failed',
              'code': 'service.unavailable',
              'message': 'Synthetic failure',
            },
          ],
        };
      },
    );
    final config = <String, dynamic>{'profiles': [], 'routes': {}};
    final keys = {'immutable-reference': 'synthetic-secret'};
    final results = await api.checkServices(config, keys);
    expect(commands, [
      {
        'check_services': {'config': config, 'secrets': keys},
      },
    ]);
    expect(results.single['status'], 'failed');
    expect(nativeStarts, 0);
  });

  testWidgets(
    'settings separates saved state from per-service availability and ignores replies after page leaves',
    (tester) async {
      final workspace = _ViewWorkspace();
      addTearDown(workspace.dispose);
      tester.view.physicalSize = const Size(800, 1600);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: workspace,
              child: const SettingsPage(),
            ),
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 1));
      // The real busy state intentionally animates an indeterminate indicator.
      // Wait for the async secure-store fixture, not for animation to settle.
      await tester.pump(const Duration(milliseconds: 20));
      await _showControl(
        tester,
        find.byKey(const ValueKey('settings-services-checking')),
      );
      expect(find.text('正在检查服务…'), findsOneWidget);
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('save-settings')))
            .onPressed,
        isNull,
      );
      workspace.results();
      await tester.pump();
      await _showControl(
        tester,
        find.byKey(const ValueKey('settings-service-check-0')),
      );
      expect(find.text('文字服务 · primary · text-example'), findsOneWidget);
      expect(find.text('用途：翻译、整理句子'), findsOneWidget);
      expect(find.text('检查通过：文字服务响应正常'), findsOneWidget);
      _expectResultColor(tester, 0, hasError: false);
      await _showControl(
        tester,
        find.byKey(const ValueKey('settings-service-check-1')),
      );
      expect(find.text('用途：听写答题语音输入'), findsOneWidget);
      expect(find.text('检查失败：供应商拒绝此凭据'), findsOneWidget);
      _expectResultColor(tester, 1, hasError: true);
      expect(
        find.textContaining('HTTP 401 · invalid_key · 请求编号 fixture-request'),
        findsOneWidget,
      );
      await _showControl(
        tester,
        find.byKey(const ValueKey('settings-service-check-2')),
      );
      expect(find.text('用途：文件制课识别'), findsOneWidget);
      expect(find.text('尚未验证：仅确认连接，识别效果未验证'), findsOneWidget);
      _expectResultColor(tester, 2, hasError: true);
      await _showControl(
        tester,
        find.byKey(const ValueKey('settings-service-check-3')),
      );
      expect(find.text('用途配置'), findsOneWidget);
      expect(find.text('用途：整理句子'), findsOneWidget);
      expect(find.textContaining('以下文字用途尚未选择服务'), findsOneWidget);
      expect(find.text('settings.operation_not_configured'), findsOneWidget);
      _expectResultColor(tester, 3, hasError: true);
      await _showControl(tester, find.byKey(const ValueKey('save-settings')));
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('save-settings')))
            .onPressed,
        isNotNull,
        reason: 'Failed or unverified services must not prevent another save',
      );
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());
      expect(workspace.serviceAvailabilityResults, isEmpty);
      expect(workspace.serviceAvailabilityChecking, isFalse);
    },
  );
}
