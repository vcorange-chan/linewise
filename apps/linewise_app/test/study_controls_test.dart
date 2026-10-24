import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/foundation.dart'
    show debugDefaultTargetPlatformOverride;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/pages/study_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

class _UnusedApi implements WorkspaceApi {
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw StateError('No native or service IO in display tests');
}

class _Workspace extends WorkspaceController {
  _Workspace({String? translation = '这是第一句的译文。'})
    : super(
        api: _UnusedApi(),
        root: Directory('build/unused-study-controls'),
        outbox: RequestOutbox(
          Directory('build/unused-study-controls/outbox'),
          newId: () => 'unused',
        ),
      ) {
    ready = true;
    course = {
      'material_id': 'course',
      'sentences': [
        {
          'sentence_id': 'first',
          'raw_text': 'Secret first sentence.',
          'clean_text': 'Secret first sentence.',
          'translation': translation,
          'start_ms': 1200,
          'end_ms': 2300,
        },
        {
          'sentence_id': 'second',
          'raw_text': 'Secret second sentence.',
          'clean_text': 'Secret second sentence.',
          'translation': '这是第二句的译文。',
          'start_ms': 3000,
          'end_ms': 4200,
        },
      ],
    };
    playback = {
      'sentence_id': 'first',
      'mode': 'intensive',
      'rate': 1.0,
      'playing': false,
      'can_previous_sentence': false,
      'can_next_sentence': true,
      'loop_active': false,
    };
  }
  final intents = <Map<String, dynamic>>[];
  @override
  Future<void> start() async {}
  @override
  Future<void> playbackIntent(Map<String, dynamic> intent) async {
    intents.add(intent);
  }

  void project(Map<String, dynamic> values) {
    playback = {...playback!, ...values};
    notifyListeners();
  }
}

Future<void> _reveal(WidgetTester tester, Finder target) async {
  if (target.evaluate().isEmpty) {
    await tester.scrollUntilVisible(
      target,
      150,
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

Future<void> _show(WidgetTester tester, _Workspace workspace) async {
  addTearDown(workspace.dispose);
  tester.view.physicalSize = const Size(1100, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: WorkspaceScope(notifier: workspace, child: const StudyPage()),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  testWidgets(
    'timeline forwards exact time through the shared playback intent without selecting a sentence',
    (tester) async {
      final workspace = _Workspace();
      workspace.project({
        'duration_ms': 8000,
        'position_ms': 1200,
        'generation': 4,
      });
      await _show(tester, workspace);
      final slider = tester.widget<Slider>(
        find.byKey(const ValueKey('playback-timeline-slider')),
      );
      slider.onChangeStart!(3650);
      slider.onChanged!(3650);
      expect(workspace.intents, isEmpty);
      slider.onChangeEnd!(3650);
      await tester.pumpAndSettle();
      expect(workspace.intents, [
        {
          'seek': {'position_ms': 3650},
        },
      ]);
      expect(
        workspace.playback!['sentence_id'],
        'first',
        reason: 'Only Rust may select the new sentence',
      );
    },
  );

  for (final platform in [TargetPlatform.windows, TargetPlatform.android]) {
    testWidgets(
      '$platform Space is Windows-only and never captures editable text or IME',
      (tester) async {
        debugDefaultTargetPlatformOverride = platform;
        addTearDown(() => debugDefaultTargetPlatformOverride = null);
        final workspace = _Workspace();
        addTearDown(workspace.dispose);
        final nav = ShellNav()..selectRoot(ShellPageId.study);
        addTearDown(nav.dispose);
        final bridge = BridgeController(
          handshake: () async => throw StateError('offline fixture'),
        );
        addTearDown(bridge.dispose);
        await tester.pumpWidget(
          MaterialApp(
            home: ShellPage(workspace: workspace, nav: nav, bridge: bridge),
          ),
        );
        await tester.pumpAndSettle();
        await tester.sendKeyEvent(LogicalKeyboardKey.space);
        await tester.pump();
        if (platform == TargetPlatform.windows) {
          expect(workspace.intents, [
            {'play': <String, dynamic>{}},
          ]);
          workspace.project({'playing': true});
          await tester.pump();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.space);
          await tester.pump();
          await tester.sendKeyRepeatEvent(LogicalKeyboardKey.space);
          await tester.pump();
          await tester.sendKeyUpEvent(LogicalKeyboardKey.space);
          await tester.pump();
          expect(workspace.intents.last, {'pause': <String, dynamic>{}});
          expect(workspace.intents, hasLength(2));
        } else {
          expect(workspace.intents, isEmpty);
        }
        final beforeInput = workspace.intents.length;
        final input = find.byKey(const ValueKey('dictation-input'));
        await _reveal(tester, input);
        await tester.enterText(input, 'editable answer');
        await tester.pump();
        await tester.sendKeyEvent(LogicalKeyboardKey.space);
        await tester.pump();
        tester.testTextInput.updateEditingValue(
          const TextEditingValue(
            text: '正在组词',
            selection: TextSelection.collapsed(offset: 4),
            composing: TextRange(start: 0, end: 4),
          ),
        );
        await tester.pump();
        await tester.sendKeyEvent(LogicalKeyboardKey.space);
        await tester.pump();
        expect(workspace.intents, hasLength(beforeInput));
        expect(tester.takeException(), isNull);
        await tester.pumpWidget(const SizedBox());
        debugDefaultTargetPlatformOverride = null;
      },
    );
  }

  testWidgets(
    'sentence menu defaults to numbers and only reveals text on explicit choice',
    (tester) async {
      final workspace = _Workspace();
      await _show(tester, workspace);
      final menu = find.descendant(
        of: find.byKey(const ValueKey('selected-first')),
        matching: find.byType(DropdownButton<String>),
      );
      List<String> labels() => tester
          .widget<DropdownButton<String>>(menu)
          .items!
          .map((item) => (item.child as Text).data!)
          .toList();
      expect(labels(), ['第1句', '第2句']);
      final toggle = find.byKey(const ValueKey('sentence-menu-show-text'));
      await _reveal(tester, toggle);
      await tester.tap(toggle);
      await tester.pump();
      expect(labels(), [
        '1. Secret first sentence.',
        '2. Secret second sentence.',
      ]);
      expect(workspace.intents, isEmpty);
      await tester.tap(toggle);
      await tester.pump();
      expect(labels(), ['第1句', '第2句']);
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets(
    'loop highlight and previous/next availability follow only shared projection',
    (tester) async {
      final workspace = _Workspace();
      await _show(tester, workspace);
      final previous = find.byKey(const ValueKey('previous-sentence'));
      final next = find.byKey(const ValueKey('next-sentence'));
      final loop = find.byKey(const ValueKey('loop-current-sentence'));
      expect(tester.widget<IconButton>(previous).onPressed, isNull);
      expect(tester.widget<IconButton>(next).onPressed, isNotNull);
      await tester.tap(next);
      await tester.pump();
      expect(workspace.intents.single, {'next_sentence': <String, dynamic>{}});
      await tester.tap(loop);
      await tester.pump();
      expect(workspace.intents.last, {
        'loop': {'start_ms': 1200, 'end_ms': 2300},
      });
      expect(
        tester.widget<OutlinedButton>(loop).style,
        isNull,
        reason: 'Click alone cannot invent active-loop state',
      );
      workspace.project({'loop_active': true, 'can_previous_sentence': true});
      await tester.pump();
      expect(
        tester.widget<OutlinedButton>(loop).style!.backgroundColor!.resolve({}),
        ShellColors.accent,
      );
      await tester.tap(previous);
      await tester.pump();
      expect(workspace.intents.last, {
        'previous_sentence': <String, dynamic>{},
      });
      await tester.tap(find.byKey(const ValueKey('clear-sentence-loop')));
      await tester.pump();
      expect(workspace.intents.last, {
        'loop': {'start_ms': null, 'end_ms': null},
      });
      expect(
        tester.widget<OutlinedButton>(loop).style,
        isNotNull,
        reason: 'Cancel reply, not click, determines highlight',
      );
      workspace.project({'loop_active': false});
      await tester.pump();
      expect(tester.widget<OutlinedButton>(loop).style, isNull);
      await tester.pumpWidget(const SizedBox());
    },
  );

  for (final translation in ['这是第一句的译文。', null]) {
    testWidgets(
      'translation is independent of hidden transcript; missing=$translation',
      (tester) async {
        final workspace = _Workspace(translation: translation);
        await _show(tester, workspace);
        await _reveal(tester, find.text('隐藏文稿'));
        await tester.tap(find.text('隐藏文稿'));
        await tester.pump();
        expect(find.byKey(const ValueKey('sentence-first')), findsNothing);
        final expected = translation ?? '当前句尚未生成译文，可到审查页整理与翻译。';
        expect(find.text(expected), findsOneWidget);
        await tester.tap(find.text('隐藏译文'));
        await tester.pump();
        expect(find.text(expected), findsNothing);
        await tester.tap(find.text('显示译文'));
        await tester.pump();
        expect(find.text(expected), findsOneWidget);
        expect(
          workspace.intents,
          isEmpty,
          reason: 'Translation visibility does not dispatch model work',
        );
        await tester.pumpWidget(const SizedBox());
      },
    );
  }

  testWidgets(
    'Windows arrow shortcuts navigate outside editor and leave text/IME arrows untouched',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      final workspace = _Workspace();
      addTearDown(workspace.dispose);
      final nav = ShellNav()..selectRoot(ShellPageId.study);
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline fixture'),
      );
      addTearDown(nav.dispose);
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(workspace: workspace, nav: nav, bridge: bridge),
        ),
      );
      await tester.pumpAndSettle();
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
      await tester.pump();
      expect(workspace.intents, [
        {'next_sentence': <String, dynamic>{}},
      ]);
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
      await tester.pump();
      expect(
        workspace.intents,
        hasLength(1),
        reason: 'Shared false can_previous does not dispatch',
      );
      final input = find.byKey(const ValueKey('dictation-input'));
      await _reveal(tester, input);
      await tester.enterText(input, 'editable answer');
      await tester.pump();
      workspace.project({'can_previous_sentence': true});
      await tester.pump();
      for (final key in [
        LogicalKeyboardKey.arrowLeft,
        LogicalKeyboardKey.arrowRight,
      ]) {
        await tester.sendKeyEvent(key);
        await tester.pump();
      }
      expect(workspace.intents, hasLength(1));
      tester.testTextInput.updateEditingValue(
        const TextEditingValue(
          text: '正在组词',
          selection: TextSelection.collapsed(offset: 4),
          composing: TextRange(start: 0, end: 4),
        ),
      );
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
      await tester.pump();
      expect(workspace.intents, hasLength(1));
      expect(nav.current, ShellPageId.study);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());
      debugDefaultTargetPlatformOverride = null;
    },
  );
}
