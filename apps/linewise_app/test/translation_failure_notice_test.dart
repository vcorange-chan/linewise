import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/review_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _NoIoApi implements WorkspaceApi {
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw StateError('Rendering a saved failure cannot invoke services');
}

void main() {
  testWidgets(
    'saved translation failure names its stage and preserves other text',
    (tester) async {
      const reason = '编辑响应格式未通过，已保留原句\n本句翻译未完成：响应格式未通过，已保留原文原声';
      final workspace =
          WorkspaceController(
              api: _NoIoApi(),
              root: Directory('build/unused-translation-notice'),
              outbox: RequestOutbox(
                Directory('build/unused-translation-notice/outbox'),
                newId: () => 'unused',
              ),
            )
            ..ready = true
            ..course = {
              'material_id': 'fixture-course',
              'sentences': [
                {
                  'sentence_id': 'first',
                  'raw_text': 'Hello.',
                  'clean_text': 'Hello.',
                  'translation': null,
                  'fallback_reason': reason,
                },
                {
                  'sentence_id': 'second',
                  'raw_text': 'Goodbye.',
                  'clean_text': 'Goodbye.',
                  'translation': '再见。',
                },
              ],
            };
      final nav = ShellNav();
      addTearDown(workspace.dispose);
      addTearDown(nav.dispose);
      tester.view.physicalSize = const Size(1100, 1400);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: workspace,
              child: ReviewPage(nav: nav),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text(reason), findsOneWidget);
      expect(find.textContaining('Hello.'), findsWidgets);
      expect(find.text('再见。'), findsOneWidget);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());
    },
  );
}
