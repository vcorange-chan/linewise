import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/review_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _NoIo implements WorkspaceApi {
  @override
  dynamic noSuchMethod(Invocation invocation) => throw StateError(
    'Navigation confirmation must not write, check services, or upgrade evidence',
  );
}

class _Workspace extends WorkspaceController {
  _Workspace()
    : super(
        api: _NoIo(),
        root: Directory('unused-review-confirmation'),
        outbox: RequestOutbox(
          Directory('unused-review-confirmation/outbox'),
          newId: () => throw StateError('No confirmation request allocation'),
        ),
      ) {
    ready = true;
    course = {
      'material_id': 'course',
      'sentences': [
        <String, dynamic>{
          'sentence_id': 'sentence',
          'raw_text': 'Original words.',
          'clean_text': 'Original words.',
          'translation': '原始文稿译文。',
          'fallback_reason': '保留原版，尚需复查。',
          'review_reason': '保留原版，尚需复查。',
          'has_ungrounded': true,
          'start_ms': 0,
          'end_ms': 1000,
        },
      ],
    };
  }
  final edits = <String>[];
  @override
  Future<void> reviewSentence(String id, String action) async {
    edits.add('$id:$action');
  }
}

Future<ShellNav> _show(WidgetTester tester, _Workspace workspace) async {
  tester.view.physicalSize = const Size(1100, 1800);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(workspace.dispose);
  final nav = ShellNav()..selectRoot(ShellPageId.review);
  addTearDown(nav.dispose);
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
  if (workspace.busy) {
    await tester.pump();
  } else {
    await tester.pumpAndSettle();
  }
  return nav;
}

void main() {
  testWidgets(
    'explicit review confirmation opens courses without changing saved findings or translations',
    (tester) async {
      final workspace = _Workspace();
      final saved = workspace.course;
      final nav = await _show(tester, workspace);
      expect(find.text('译文'), findsOneWidget);
      expect(find.text('原始文稿译文。'), findsOneWidget);
      expect(find.textContaining('确认后仍可返回修改'), findsOneWidget);
      final confirm = find.byKey(const ValueKey('confirm-review-course'));
      await tester.ensureVisible(confirm);
      await tester.tap(confirm);
      await tester.pump();
      expect(nav.current, ShellPageId.courses);
      expect(workspace.course, same(saved));
      expect(workspace.sentences.single['fallback_reason'], '保留原版，尚需复查。');
      expect(workspace.sentences.single['has_ungrounded'], true);
      expect(find.text('第 1 句 · 需复查'), findsOneWidget);
      expect(find.textContaining('复查标记保留'), findsOneWidget);
      nav.selectRoot(ShellPageId.review);
      await tester.pump();
      final restore = find.byKey(const ValueKey('restore-sentence'));
      await tester.ensureVisible(restore);
      await tester.tap(restore);
      await tester.pump();
      expect(workspace.edits, ['sentence:restore']);
    },
  );
  testWidgets('review confirmation waits for an in-progress user operation', (
    tester,
  ) async {
    final workspace = _Workspace()..busy = true;
    await _show(tester, workspace);
    expect(
      tester
          .widget<FilledButton>(
            find.byKey(const ValueKey('confirm-review-course')),
          )
          .onPressed,
      isNull,
    );
  });
  testWidgets('a course without optional translation can still be confirmed', (
    tester,
  ) async {
    final workspace = _Workspace();
    workspace.sentences.single['translation'] = null;
    final nav = await _show(tester, workspace);
    expect(find.text('译文'), findsNothing);
    final confirm = find.byKey(const ValueKey('confirm-review-course'));
    await tester.ensureVisible(confirm);
    await tester.tap(confirm);
    await tester.pump();
    expect(nav.current, ShellPageId.courses);
    expect(workspace.sentences.single['fallback_reason'], isNotNull);
  });
}
