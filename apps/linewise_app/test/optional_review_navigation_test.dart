import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/pages/progress_page.dart';
import 'package:linewise_app/src/pages/review_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/course_library.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';
import 'package:linewise_app/src/workspace/ui.dart';
import 'package:linewise_app/src/theme.dart';

class _NoIo implements WorkspaceApi {
  @override
  dynamic noSuchMethod(Invocation invocation) => throw StateError(
    'Optional review navigation must not invoke models or confirmation writes',
  );
}

class _Workspace extends WorkspaceController {
  _Workspace({bool reading = false})
    : super(
        api: _NoIo(),
        root: Directory('unused-optional-review'),
        outbox: RequestOutbox(
          Directory('unused-optional-review/outbox'),
          newId: () => throw StateError('No navigation request'),
        ),
      ) {
    ready = true;
    course = {
      'material_id': 'course',
      'reading_only': reading,
      'sentences': [
        for (var i = 0; i < 2; i++)
          <String, dynamic>{
            'sentence_id': 'sentence-$i',
            'raw_text': 'Original sentence $i.',
            'clean_text': 'Original sentence $i.',
            'translation': '第$i句译文。',
            'start_ms': i * 1000,
            'end_ms': i * 1000 + 900,
            if (i == 1) 'fallback_reason': '本句保留原版，需复查。',
            if (i == 1) 'review_reason': '本句保留原版，需复查。',
          },
      ],
    };
    playback = {
      'material_id': 'course',
      'sentence_id': 'sentence-1',
      'mode': 'intensive',
      'playing': false,
      'position_ms': 1000,
      'duration_ms': 2000,
      'generation': 9,
      'rate': 1.0,
      'loop_active': false,
      'can_previous_sentence': true,
      'can_next_sentence': false,
    };
    library = [
      {
        'material_id': 'course',
        'display_name': 'Saved course',
        'language': 'en',
        'sentence_count': 2,
        'reading_only': reading,
      },
    ];
    processingJobs = [
      {
        'request_id': 'finished',
        'operation': 'audio_source',
        'state': 'completed',
        'enqueue_seq': 1,
        'display_name': 'Saved course',
        'allowed_actions': <String>[],
        'failure': null,
        'stage': 'export',
        'requires_native_runtime': false,
        'result': {'material_id': 'course'},
      },
    ];
  }
  final opens = <String>[];
  @override
  Future<void> start() async {}
  @override
  Future<void> openProcessingResult(String id) async {
    opens.add('job:$id');
    notice = '已打开任务保存的课程结果。';
  }

  @override
  Future<void> openCourse(String id, {String? sentenceId}) async {
    opens.add('course:$id');
  }
}

Future<void> _show(
  WidgetTester tester,
  _Workspace workspace,
  Widget child,
) async {
  tester.view.physicalSize = const Size(1100, 1400);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: WorkspaceScope(
          notifier: workspace,
          child: SingleChildScrollView(child: child),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  for (final reading in [false, true]) {
    testWidgets(
      'completed ${reading ? "reading" : "playable"} course opens without mandatory review',
      (tester) async {
        final workspace = _Workspace(reading: reading);
        final nav = ShellNav()..selectRoot(ShellPageId.progress);
        addTearDown(workspace.dispose);
        addTearDown(nav.dispose);
        await _show(
          tester,
          workspace,
          ProcessingJobsPanel(workspace: workspace, nav: nav),
        );
        final open = find.byKey(const ValueKey('open-job-finished'));
        await tester.ensureVisible(open);
        await tester.tap(open);
        await tester.pump();
        expect(workspace.opens, ['job:finished']);
        expect(nav.current, ShellPageId.study);
        expect(workspace.sentences[1]['fallback_reason'], isNotNull);
      },
    );
    testWidgets(
      'library opens ${reading ? "reading" : "playable"} course directly',
      (tester) async {
        final workspace = _Workspace(reading: reading);
        final nav = ShellNav();
        addTearDown(workspace.dispose);
        addTearDown(nav.dispose);
        await _show(tester, workspace, CourseLibrary(nav: nav));
        await tester.tap(find.byKey(const ValueKey('course-course')));
        await tester.pump();
        expect(workspace.opens, ['course:course']);
        expect(nav.current, ShellPageId.study);
      },
    );
  }
  testWidgets(
    'progress primary action learns and review remains a separate optional action',
    (tester) async {
      final workspace = _Workspace();
      final nav = ShellNav()..selectRoot(ShellPageId.progress);
      final bridge = BridgeController();
      addTearDown(workspace.dispose);
      addTearDown(nav.dispose);
      addTearDown(bridge.dispose);
      tester.view.physicalSize = const Size(1100, 1400);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: workspace,
              child: ProgressPage(bridge: bridge, nav: nav),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final learn = find.byKey(const ValueKey('progress-open-current-course'));
      expect(tester.widget(learn), isA<FilledButton>());
      await tester.ensureVisible(learn);
      await tester.tap(learn);
      await tester.pump();
      expect(nav.current, ShellPageId.study);
      final review = find.byKey(
        const ValueKey('progress-review-current-course'),
      );
      await tester.ensureVisible(review);
      await tester.tap(review);
      await tester.pump();
      expect(nav.current, ShellPageId.review);
      expect(nav.reviewSentenceId, isNull);
    },
  );
  testWidgets(
    'learning can explicitly review its current sentence with no prior confirmation',
    (tester) async {
      final workspace = _Workspace();
      final playback = workspace.playback;
      final nav = ShellNav()..selectRoot(ShellPageId.study);
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline fixture'),
      );
      addTearDown(workspace.dispose);
      addTearDown(nav.dispose);
      addTearDown(bridge.dispose);
      tester.view.physicalSize = const Size(1100, 1400);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(workspace: workspace, nav: nav, bridge: bridge),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<FilledButton>(find.byKey(const ValueKey('play-pause')))
            .onPressed,
        isNotNull,
      );
      await tester.tap(find.byKey(const ValueKey('review-current-sentence')));
      await tester.pumpAndSettle();
      expect(nav.current, ShellPageId.review);
      expect(nav.reviewMaterialId, 'course');
      expect(nav.reviewSentenceId, 'sentence-1');
      expect(find.text('正在审查第 2 句'), findsOneWidget);
      expect(find.text('Original sentence 1.'), findsNWidgets(2));
      expect(find.text('Original sentence 0.'), findsNothing);
      expect(find.text('第1句译文。'), findsOneWidget);
      final reason = tester.widget<Text>(find.text('本句保留原版，需复查。'));
      expect(reason.style?.color, ShellColors.err);
      expect(workspace.playback, same(playback));
      await tester.tap(find.byKey(const ValueKey('review-show-whole-course')));
      await tester.pumpAndSettle();
      expect(find.text('Original sentence 0.'), findsNWidgets(2));
      await tester.pumpWidget(const SizedBox());
    },
  );
  testWidgets(
    'a review target for another course cannot hide this courses content',
    (tester) async {
      final workspace = _Workspace();
      final nav = ShellNav();
      addTearDown(workspace.dispose);
      addTearDown(nav.dispose);
      tester.view.physicalSize = const Size(1100, 1800);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: workspace,
              child: ReviewPage(
                nav: nav,
                focusMaterialId: 'old-course',
                focusSentenceId: 'sentence-1',
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('review-focused-sentence')),
        findsNothing,
      );
      expect(find.text('Original sentence 0.'), findsNWidgets(2));
    },
  );
  test('review focus is transient navigation and is cleared by back or independent review', () {
    final nav = ShellNav()..selectRoot(ShellPageId.study);
    addTearDown(nav.dispose);
    nav.openSentenceReview(materialId: 'course', sentenceId: 'second');
    expect(nav.depth, 2);
    nav.pop();
    expect(nav.current, ShellPageId.study);
    expect(nav.reviewSentenceId, isNull);
    nav.openSentenceReview(materialId: 'course', sentenceId: 'second');
    nav.selectRoot(ShellPageId.review);
    expect(nav.reviewMaterialId, isNull);
    expect(nav.reviewSentenceId, isNull);
    expect(nav.depth, 1);
  });
}
