import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/settings_store.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _Api implements WorkspaceApi {
  Completer<void>? configureGate;
  Completer<Map<String, dynamic>>? learningGate;
  final configureEntered = Completer<void>();
  final learningEntered = Completer<void>();
  var learningCalls = 0;
  var failLearning = false;
  String? rejectedModel;

  @override
  Future<void> open(String _) async {}

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> keys,
  ) async {
    if (rejectedModel != null &&
        (config['profiles'] as List).any(
          (profile) => profile['model'] == rejectedModel,
        )) {
      throw const SettingsValidationFailure(
        'settings.independent_model_required',
      );
    }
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

Map<String, dynamic> _savedSettings() => {
  'services': {
    'profiles': [
      {
        'id': 'saved',
        'endpoint': 'https://saved.example/chat/completions',
        'model': 'saved-model',
        'credential_ref': 'saved-key',
      },
    ],
    'routes': {'group_fragments': 'saved'},
  },
  'preferences': {'whisper_model': 'saved-small'},
};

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

  testWidgets(
    'save failure is visible beside the button and retry survives a new controller',
    (tester) async {
      await _show(tester, controller);
      await tester.runAsync(() async {
        opening = controller.start();
        await opening;
      });
      await _pumpUntil(
        tester,
        () =>
            tester
                .widget<FilledButton>(
                  find.byKey(const ValueKey('save-settings')),
                )
                .onPressed !=
            null,
        reason: 'Saved sources and secure storage must finish before saving',
      );
      final file = File('${root.path}/settings.json');
      final before = await tester.runAsync(file.readAsString);
      api.rejectedModel = 'rejected-model';
      await tester.enterText(_field('模型名称'), 'rejected-model');
      tester.view.physicalSize = const Size(844, 600);
      await tester.pump();
      final save = find.byKey(const ValueKey('save-settings'));
      await tester.ensureVisible(save);
      await tester.tap(save);
      final result = find.byKey(const ValueKey('settings-save-result'));
      await _pumpUntil(
        tester,
        () => result.evaluate().isNotEmpty,
        reason: 'Rejected save must show a result by the button',
      );
      expect(tester.widget<Text>(result).data, contains('设置未能保存'));
      expect(tester.widget<Text>(result).data, contains('独立核对须选择与文稿整理不同的模型'));
      expect(result.hitTestable(), findsOneWidget);
      expect(find.byType(SnackBar), findsOneWidget);
      expect(await tester.runAsync(file.readAsString), before);

      // The edit stays available to correct/retry, but was not published.
      expect(controller.serviceConfig['profiles'][0]['model'], 'saved-model');
      await tester.ensureVisible(_field('模型名称'));
      expect(
        tester.widget<TextField>(_field('模型名称')).controller!.text,
        'rejected-model',
      );
      await tester.enterText(_field('模型名称'), 'corrected-model');
      api.rejectedModel = null;
      await tester.runAsync(() async {
        api.configureGate = Completer<void>();
      });
      await tester.ensureVisible(save);
      await tester.tap(save);
      await tester.pump();
      for (final label in [
        '完整 chat/completions 地址',
        '模型名称',
        'API 密钥',
        'Whisper 模型名称',
      ]) {
        await tester.ensureVisible(_field(label));
        expect(
          tester.widget<TextField>(_field(label)).enabled,
          isFalse,
          reason: 'The form must not display an unsaved edit as the saved configuration',
        );
      }
      await tester.ensureVisible(save);
      await tester.runAsync(() async {
        api.configureGate!.complete();
      });
      await _pumpUntil(
        tester,
        () =>
            result.evaluate().isNotEmpty &&
            tester.widget<Text>(result).data!.contains('设置已保存在这台设备。'),
        reason: 'Successful retry must replace the previous failure message',
      );
      final persisted =
          jsonDecode((await tester.runAsync(file.readAsString))!) as Map;
      expect(persisted['services']['profiles'][0]['model'], 'corrected-model');
      expect(persisted['services']['routes']['group_fragments'], 'saved');
      expect(result.hitTestable(), findsOneWidget);

      await tester.pumpWidget(const SizedBox());
      controller.dispose();
      controller = WorkspaceController(
        api: _Api(),
        root: root,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: () => 'unused',
        ),
        loadSecrets: () => secrets(),
      );
      await tester.runAsync(() async {
        opening = controller.start();
        await opening;
      });
      await _show(tester, controller);
      await tester.pump();
      expect(
        tester.widget<TextField>(_field('模型名称')).controller!.text,
        'corrected-model',
      );
      expect(controller.serviceConfig['routes']['group_fragments'], 'saved');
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
        tester
            .widget<TextField>(_field('完整 chat/completions 地址'))
            .controller!
            .text,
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
      await tester.enterText(_field('模型名称'), 'edited-model');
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
        tester.widget<TextField>(_field('模型名称')).controller!.text,
        'edited-model',
      );
      expect(
        tester.widget<TextField>(_field('Whisper 模型名称')).controller!.text,
        'saved-small',
      );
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
        tester.widget<TextField>(_field('模型名称')).controller!.text,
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
      await tester.enterText(_field('模型名称'), 'keep-my-edit');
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
        tester.widget<TextField>(_field('模型名称')).controller!.text,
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
