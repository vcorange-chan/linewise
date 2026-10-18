import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/pages/import_page.dart';
import 'package:linewise_app/src/pages/progress_page.dart';
import 'package:linewise_app/src/pages/recall_page.dart';
import 'package:linewise_app/src/pages/review_page.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/pages/study_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _NoIo implements WorkspaceApi {
  Never unexpected() => throw StateError('Layout must not dispatch native IO');
  @override
  Future<void> open(String path) async => unexpected();
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async => unexpected();
  @override
  Future<dynamic> query(Map<String, dynamic> command) async => unexpected();
  @override
  Future<dynamic> write(PendingWrite request) async => unexpected();
}

void main() {
  for (final size in [const Size(320, 700), const Size(844, 320)]) {
    testWidgets('populated pages remain usable at $size with larger text', (
      tester,
    ) async {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final workspace =
          WorkspaceController(
              api: _NoIo(),
              root: Directory('build/unused-layout'),
              outbox: RequestOutbox(
                Directory('build/unused-layout/outbox'),
                newId: () => 'unused',
              ),
              queueProcessing: true,
            )
            ..ready = true
            ..serviceSettingsLoaded = true
            ..learningSettingsLoaded = true
            ..desiredRetention = .93
            ..studyLimits = {'new_per_day': 7, 'review_per_day': 11};
      workspace.serviceConfig = {
        'profiles': [
          {
            'id': 'service',
            'credential_ref': 'service-key',
            'endpoint': 'https://example.invalid/v1',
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
            operation: 'service',
        },
      };
      workspace.library = [
        {
          'material_id': '019a0000-0000-7000-8000-000000000001',
          'language': 'en',
          'sentence_count': 1200,
        },
      ];
      workspace.course = {
        'material_id': '019a0000-0000-7000-8000-000000000001',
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
      };
      workspace.playback = {
        'sentence_id': 'sentence',
        'mode': 'intensive',
        'rate': 1.25,
        'playing': false,
      };
      workspace.processingJobs = [
        {
          'request_id': 'job',
          'enqueue_seq': 12,
          'operation': 'audio_source',
          'state': 'needs_manual',
          'stage': 'segment',
          'failure': {'kind': 'manual'},
          'allowed_actions': ['cancel', 'resume'],
        },
      ];
      workspace.reviews = [
        {
          'material_id': workspace.materialId,
          'sentence_id': 'sentence',
          'due_at': 1800000000000,
          'is_new': false,
        },
      ];
      final nav = ShellNav();
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline'),
      );
      addTearDown(workspace.dispose);
      addTearDown(nav.dispose);
      addTearDown(bridge.dispose);
      for (final page in <Widget>[
        ImportPage(nav: nav),
        ProgressPage(bridge: bridge, nav: nav),
        ReviewPage(nav: nav),
        const StudyPage(),
        RecallPage(nav: nav),
        const SettingsPage(),
      ]) {
        final seenSettingsFields = <String>{};
        final expectedSettingsFields = {
          '完整 chat/completions 地址': 'https://example.invalid/v1',
          '模型名称':
              'organization/a-long-compatible-model-name-with-version-20261018',
          '目标保持率（%）': '93',
          '每日新句': '7',
          '每日复习句': '11',
        };
        void checkPopulatedSettings() {
          if (page is! SettingsPage) return;
          for (final field in tester.widgetList<TextField>(
            find.byType(TextField),
          )) {
            final label = field.decoration?.labelText;
            if (!expectedSettingsFields.containsKey(label)) continue;
            expect(field.controller!.text, expectedSettingsFields[label]);
            seenSettingsFields.add(label!);
          }
        }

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
        await tester.pumpAndSettle();
        checkPopulatedSettings();
        expect(
          tester.takeException(),
          isNull,
          reason: '${page.runtimeType} initial layout',
        );
        final scroll = find.byKey(const ValueKey('workspace-scroll'));
        final state = tester.state<ScrollableState>(
          find.descendant(of: scroll, matching: find.byType(Scrollable)).first,
        );
        final end = state.position.maxScrollExtent;
        for (double position = 0; position < end; position += 180) {
          state.position.jumpTo(position);
          await tester.pump();
          checkPopulatedSettings();
          expect(
            tester.takeException(),
            isNull,
            reason: '${page.runtimeType} at $position',
          );
        }
        state.position.jumpTo(state.position.maxScrollExtent);
        await tester.pump();
        checkPopulatedSettings();
        expect(
          tester.takeException(),
          isNull,
          reason: '${page.runtimeType} final controls',
        );
        if (page is SettingsPage) {
          expect(
            seenSettingsFields,
            expectedSettingsFields.keys.toSet(),
            reason: 'Populated layout must actually build the saved service and learning fields',
          );
        }
      }
      await tester.pumpWidget(const SizedBox());
    });
  }
}
