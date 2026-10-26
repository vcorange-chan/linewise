import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/review_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _NoIoApi implements WorkspaceApi {
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw StateError('Display cannot invoke services');
}

Map<String, dynamic> _sentence(String id) => {
  'sentence_id': id,
  'raw_text': 'Original $id.',
  'clean_text': 'Original $id.',
  'translation': null,
  'start_ms': 1000,
  'end_ms': 2000,
};

class _Workspace extends WorkspaceController {
  _Workspace()
    : super(
        api: _NoIoApi(),
        root: Directory('build/unused-review-flags'),
        outbox: RequestOutbox(
          Directory('build/unused-review-flags/outbox'),
          newId: () => throw StateError('No request allocation'),
        ),
      ) {
    ready = true;
    course = {
      'material_id': 'saved-course',
      'sentences': [
        _sentence('first'),
        _sentence('second'),
        {
          ..._sentence('third'),
          'fallback_reason': '本句译文未完成或与当前正文版本不符；原文原声仍可使用。',
          'review_reason': '本句译文未完成或与当前正文版本不符；原文原声仍可使用。',
        },
        {
          ..._sentence('fourth'),
          'has_ungrounded': true,
          'review_reason': '文字建议尚未核对到原音；采纳不会改变音频证据。',
        },
      ],
    };
  }
  final intents = <Map<String, dynamic>>[];
  @override
  Future<void> playbackIntent(Map<String, dynamic> intent) async {
    intents.add(intent);
  }
}

Future<ShellNav> _show(
  WidgetTester tester,
  _Workspace workspace, {
  Size size = const Size(1100, 1400),
  double scale = 1,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(workspace.dispose);
  final nav = ShellNav()..selectRoot(ShellPageId.review);
  addTearDown(nav.dispose);
  await tester.pumpWidget(
    MaterialApp(
      theme: ShellTheme.dark(),
      builder: (context, child) => MediaQuery(
        data: MediaQuery.of(context)
            .copyWith(textScaler: TextScaler.linear(scale)),
        child: child!,
      ),
      home: Scaffold(
        body: WorkspaceScope(
          notifier: workspace,
          child: ReviewPage(nav: nav),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return nav;
}

Future<void> _open(WidgetTester tester, String id) async {
  final tile = find.byKey(ValueKey('review-flag-$id'));
  await tester.ensureVisible(tile);
  await tester.tap(tile);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets(
    'saved findings are red and keep actual course sentence numbers',
    (tester) async {
      final workspace = _Workspace();
      await _show(tester, workspace);
      expect(find.text('需复查 · 2 句'), findsOneWidget);
      expect(find.byKey(const ValueKey('review-flag-first')), findsNothing);
      expect(find.byKey(const ValueKey('review-flag-second')), findsNothing);
      expect(find.text('第 3 句 · 需复查'), findsOneWidget);
      expect(find.text('第 4 句 · 需复查'), findsOneWidget);
      expect(
        tester.widget<Text>(find.text('第 3 句 · 需复查')).style?.color,
        ShellColors.err,
      );
      expect(workspace.intents, isEmpty);
      expect(tester.takeException(), isNull);
    },
  );
  testWidgets(
    'open reads original and explicit listen selects the saved sentence',
    (tester) async {
      final workspace = _Workspace();
      final nav = await _show(tester, workspace);
      await _open(tester, 'third');
      expect(
        find.descendant(
          of: find.byType(BottomSheet),
          matching: find.text('Original third.'),
        ),
        findsNWidgets(2),
      );
      expect(workspace.intents, isEmpty);
      await tester.tap(find.byKey(const ValueKey('review-listen-third')));
      await tester.pumpAndSettle();
      expect(workspace.intents, [
        {
          'select': {'sentence_id': 'third'},
        },
      ]);
      expect(nav.current, ShellPageId.study);
      expect(workspace.sentences.length, 4);
      expect(workspace.sentences[2]['fallback_reason'], isNotNull);
    },
  );
  testWidgets('a course count or missing translation cannot invent findings', (
    tester,
  ) async {
    final workspace = _Workspace();
    workspace.course = {
      'material_id': 'course',
      'fallback_count': 16,
      'sentences': [
        {..._sentence('clean'), 'fallback_reason': '  '},
      ],
    };
    await _show(tester, workspace);
    expect(find.byKey(const ValueKey('sentence-review-flags')), findsNothing);
    expect(workspace.intents, isEmpty);
  });
  testWidgets('reading draft shows original and reason but disables audio', (
    tester,
  ) async {
    final workspace = _Workspace();
    workspace.course!['reading_only'] = true;
    await _show(tester, workspace);
    await _open(tester, 'third');
    expect(
      tester
          .widget<FilledButton>(
            find.byKey(const ValueKey('review-listen-third')),
          )
          .onPressed,
      isNull,
    );
    expect(workspace.intents, isEmpty);
  });
  testWidgets('old sheet cannot select into a different course', (
    tester,
  ) async {
    final workspace = _Workspace();
    final nav = await _show(tester, workspace);
    await _open(tester, 'third');
    workspace.course = {
      'material_id': 'other',
      'sentences': [_sentence('other')],
    };
    await tester.tap(find.byKey(const ValueKey('review-listen-third')));
    await tester.pumpAndSettle();
    expect(workspace.intents, isEmpty);
    expect(nav.current, ShellPageId.review);
  });
  testWidgets('320px large text keeps long reason sheet scrollable', (
    tester,
  ) async {
    final workspace = _Workspace();
    workspace.course!['sentences'] = [
      {
        ..._sentence('long'),
        'fallback_reason': '本句译文缺失，需要补充。' * 12,
        'review_reason': '本句译文缺失，需要补充。' * 12,
      },
    ];
    await _show(tester, workspace, size: const Size(320, 700), scale: 1.4);
    await _open(tester, 'long');
    final listen = find.byKey(const ValueKey('review-listen-long'));
    await tester.ensureVisible(listen);
    await tester.pumpAndSettle();
    expect(listen.hitTestable(), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
  testWidgets(
    'ordinary Rust information remains visible without inventing a red finding',
    (tester) async {
      const note = '内部词时间不足，当前句范围仍可播放。';
      final workspace = _Workspace();
      workspace.course!['sentences'] = [
        {
          ..._sentence('info'),
          'fallback_reason': note,
          'review_reason': null,
          'information': note,
          'has_ungrounded': false,
        },
        {
          ..._sentence('real'),
          'fallback_reason': '普通说明\n本句译文未完成或与当前正文版本不符；原文原声仍可使用。',
          'review_reason': '本句译文未完成或与当前正文版本不符；原文原声仍可使用。',
          'information': '普通说明',
        },
        {
          ..._sentence('boundary'),
          'fallback_reason': '原始材料已变化，旧手调播放范围未采用；请重新核对句界。',
          'review_reason': '原始材料已变化，旧手调播放范围未采用；请重新核对句界。',
          'information': null,
        },
      ];
      await _show(tester, workspace);
      expect(find.text('需复查 · 2 句'), findsOneWidget);
      expect(find.byKey(const ValueKey('review-flag-info')), findsNothing);
      expect(find.byKey(const ValueKey('review-flag-real')), findsOneWidget);
      expect(
        find.byKey(const ValueKey('review-flag-boundary')),
        findsOneWidget,
      );
      expect(find.text(note), findsNothing);
      await tester.ensureVisible(
        find.byKey(const ValueKey('review-processing-records')),
      );
      await tester.tap(find.byKey(const ValueKey('review-processing-records')));
      await tester.pumpAndSettle();
      final information = tester.widget<Text>(find.text(note));
      expect(information.style?.color, ShellColors.fg1);
      expect(workspace.intents, isEmpty);
    },
  );
}
