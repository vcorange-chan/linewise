import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/pages/courses_page.dart';
import 'package:linewise_app/src/shell/command_palette.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/course_library.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

const _task = '019a0000-0000-7000-8000-000000000091';
Map<String, dynamic> _summary(String id, {bool reading = false}) => {
  'material_id': id,
  'display_name': reading ? '保留原文的阅读稿' : '已经保存的课程',
  'language': 'en',
  'sentence_count': 3,
  'reading_only': reading,
};

class _Api implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  final writes = <PendingWrite>[];
  List<Map<String, dynamic>> library = [_summary('saved')];
  List<Map<String, dynamic>> jobs = [];
  Completer<void>? courseRead;
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    throw StateError('The library must not submit business writes');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    final value = command.values.single as Map;
    switch (command.keys.single) {
      case 'library':
        return List.of(library);
      case 'learning_settings':
        return {'desired_retention': .9};
      case 'review_queue_summary':
        return {'entries': <dynamic>[]};
      case 'queue_snapshot':
        return {'jobs': jobs, 'queue_depth': 0};
      case 'queue_delete':
        jobs = jobs
            .where((job) => job['request_id'] != value['request_id'])
            .toList();
        return {
          'request_id': value['request_id'],
          'deleted': true,
          'cleanup_pending': 0,
        };
      case 'rename_course':
        library = [
          for (final item in library)
            if (item['material_id'] == value['material_id'])
              {...item, 'display_name': value['display_name']}
            else
              item,
        ];
        return {
          'material_id': value['material_id'],
          'display_name': value['display_name'],
        };
      case 'course':
        await courseRead?.future;
        final item = library.singleWhere(
          (item) => item['material_id'] == value['material_id'],
        );
        return {...item, 'sentences': <dynamic>[]};
      case 'playback':
        return {
          'material_id': value['material_id'],
          'playing': false,
          'progress_dirty': false,
          'audio_path': null,
        };
    }
    throw StateError('Unexpected library query ${command.keys.single}');
  }
}

class _MemoryOutbox extends RequestOutbox {
  _MemoryOutbox()
    : super(Directory('unused-course-library/outbox'), newId: () => _task);
  @override
  Future<List<PendingWrite>> pending() async => [];
  @override
  Future<List<CompletedWrite>> completed() async => [];
  @override
  Future<bool> forgetTask(String requestId) async => true;
}

// Shell attachment must not start a second session or filesystem in widget time.
// List/open/rename/delete actions below still use the real shared controller.
class _Workspace extends WorkspaceController {
  _Workspace(_Api api, {super.onPlayback})
    : super(
        api: api,
        root: Directory('unused-course-library'),
        outbox: _MemoryOutbox(),
        queueProcessing: true,
      );
  @override
  Future<void> start() async {}

  void showNotice(String value) {
    notice = value;
    notifyListeners();
  }
}

void main() {
  late _Api api;
  late _Workspace workspace;
  late ShellNav nav;
  setUp(() {
    api = _Api();
    workspace = _Workspace(api)
      ..ready = true
      ..library = List.of(api.library);
    nav = ShellNav()..selectRoot(ShellPageId.courses);
  });
  tearDown(() {
    workspace.dispose();
    nav.dispose();
  });

  Future<void> page(WidgetTester tester) => tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: WorkspaceScope(
          notifier: workspace,
          child: CoursesPage(nav: nav),
        ),
      ),
    ),
  );

  testWidgets('saved courses open directly without consulting task history', (
    tester,
  ) async {
    workspace.processingJobs = [
      {'request_id': 'unrelated', 'state': 'needs_manual'},
    ];
    await page(tester);
    expect(find.byKey(const ValueKey('saved-courses')), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('course-saved')));
    await tester.pumpAndSettle();
    expect(workspace.materialId, 'saved');
    expect(nav.current, ShellPageId.study);
    expect(api.queries.map((query) => query.keys.single), [
      'course',
      'playback',
    ]);
    expect(api.writes, isEmpty);
  });

  for (final entryPage in [ShellPageId.courses, ShellPageId.import]) {
    for (final delayedAt in ['course API', 'media preparation']) {
      testWidgets(
        '${entryPage.name} delayed library $delayedAt retains context through busy and notice frames',
        (tester) async {
          final gate = Completer<void>();
          addTearDown(() {
            if (!gate.isCompleted) gate.complete();
          });
          if (delayedAt == 'course API') api.courseRead = gate;
          workspace.dispose();
          workspace =
              _Workspace(
                  api,
                  onPlayback: delayedAt == 'media preparation'
                      ? (_) => gate.future
                      : null,
                )
                ..ready = true
                ..library = List.of(api.library);
          nav.selectRoot(entryPage);
          final bridge = BridgeController(
            handshake: () async => throw StateError('offline fixture'),
          );
          addTearDown(bridge.dispose);
          await tester.pumpWidget(
            MaterialApp(
              home: ShellPage(nav: nav, bridge: bridge, workspace: workspace),
            ),
          );
          await tester.pumpAndSettle();
          await tester.scrollUntilVisible(
            find.byKey(const ValueKey('course-saved')),
            250,
            scrollable: find
                .descendant(
                  of: find.byKey(const ValueKey('workspace-scroll')),
                  matching: find.byType(Scrollable),
                )
                .first,
          );
          final libraryContext = tester.element(find.byType(CourseLibrary));
          await tester.tap(find.byKey(const ValueKey('course-saved')));
          // Keep the operation pending across an actual ListView rebuild.
          await tester.pump();
          expect(workspace.busy, isTrue);
          expect(nav.current, entryPage);
          expect(
            libraryContext.mounted,
            isTrue,
            reason:
                'Inserting the busy row must not destroy the callback owner',
          );
          workspace.showNotice('Preparing the saved course fixture');
          await tester.pump();
          expect(libraryContext.mounted, isTrue);
          expect(workspace.busy, isTrue);
          gate.complete();
          await tester.pumpAndSettle();
          expect(workspace.materialId, 'saved');
          expect(workspace.busy, isFalse);
          expect(nav.current, ShellPageId.study);
          expect(api.writes, isEmpty);
          expect(tester.takeException(), isNull);
          await tester.pumpWidget(const SizedBox.shrink());
        },
      );
    }

    testWidgets(
      '${entryPage.name} leaving the library during delayed open prevents a late navigation',
      (tester) async {
        final gate = Completer<void>();
        addTearDown(() {
          if (!gate.isCompleted) gate.complete();
        });
        api.courseRead = gate;
        nav.selectRoot(entryPage);
        final bridge = BridgeController(
          handshake: () async => throw StateError('offline fixture'),
        );
        addTearDown(bridge.dispose);
        await tester.pumpWidget(
          MaterialApp(
            home: ShellPage(nav: nav, bridge: bridge, workspace: workspace),
          ),
        );
        await tester.pumpAndSettle();
        await tester.scrollUntilVisible(
          find.byKey(const ValueKey('course-saved')),
          250,
          scrollable: find
              .descendant(
                of: find.byKey(const ValueKey('workspace-scroll')),
                matching: find.byType(Scrollable),
              )
              .first,
        );
        final libraryContext = tester.element(find.byType(CourseLibrary));
        await tester.tap(find.byKey(const ValueKey('course-saved')));
        await tester.pump();
        expect(workspace.busy, isTrue);
        nav.selectRoot(ShellPageId.settings);
        await tester.pump();
        expect(libraryContext.mounted, isFalse);
        gate.complete();
        await tester.pumpAndSettle();
        expect(workspace.materialId, 'saved');
        expect(nav.current, ShellPageId.settings);
        expect(api.writes, isEmpty);
        expect(tester.takeException(), isNull);
        await tester.pumpWidget(const SizedBox.shrink());
      },
    );
  }

  testWidgets('deleting a task leaves its saved course visible and openable', (
    tester,
  ) async {
    final job = <String, dynamic>{
      'request_id': _task,
      'state': 'completed',
      'revision': 1,
      'allowed_actions': ['delete'],
      'result': {'material_id': 'saved'},
    };
    api.jobs = [job];
    workspace.processingJobs = [job];
    await page(tester);
    await workspace.processingAction(job, 'delete');
    await tester.pumpAndSettle();
    expect(workspace.processingJobs, isEmpty);
    expect(workspace.library.single['material_id'], 'saved');
    expect(find.byKey(const ValueKey('course-saved')), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('course-saved')));
    await tester.pumpAndSettle();
    expect(workspace.materialId, 'saved');
    expect(nav.current, ShellPageId.study);
    expect(api.writes, isEmpty);
  });

  testWidgets(
    'empty library refresh uses the saved library and groups readings',
    (tester) async {
      workspace.library = [];
      await page(tester);
      expect(find.text('还没有课程，先选择素材并点击“确认并开始制课”。'), findsOneWidget);
      api.library = [_summary('reading', reading: true), _summary('saved')];
      await tester.tap(find.byKey(const ValueKey('refresh-course-library')));
      await tester.pumpAndSettle();
      expect(find.text('课程（1）'), findsOneWidget);
      expect(find.text('阅读稿（1）'), findsOneWidget);
      expect(
        tester.getTopLeft(find.byKey(const ValueKey('course-saved'))).dy,
        lessThan(
          tester.getTopLeft(find.byKey(const ValueKey('course-reading'))).dy,
        ),
      );
      await tester.tap(find.byKey(const ValueKey('course-reading')));
      await tester.pumpAndSettle();
      expect(workspace.readingOnly, true);
      expect(workspace.playback, isNull);
      expect(api.queries.any((query) => query.containsKey('playback')), false);
      expect(nav.current, ShellPageId.study);
      expect(api.writes, isEmpty);
    },
  );

  testWidgets(
    'course rename reuses the shared controller and updates the list',
    (tester) async {
      await page(tester);
      await tester.tap(find.byKey(const ValueKey('rename-course-saved')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const ValueKey('edit-display-name')),
        '新的课程名称',
      );
      await tester.tap(find.text('保存名称'));
      await tester.pumpAndSettle();
      expect(find.text('新的课程名称'), findsOneWidget);
      expect(api.queries.where((query) => query.containsKey('rename_course')), [
        {
          'rename_course': {'material_id': 'saved', 'display_name': '新的课程名称'},
        },
      ]);
      expect(api.writes, isEmpty);
    },
  );

  testWidgets(
    'V2 saved library shows source sentence coverage and coarse pending distinctions',
    (tester) async {
      tester.view.physicalSize = const Size(320, 700);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      workspace.library = [
        {
          ..._summary('saved'),
          'source_coverage': {
            'source_reading_id': 'complete-original',
            'source_sentence_count': 7,
            'playable_source_sentence_count': 3,
            'playable_unit_count': 1,
            'coarse_unit_count': 1,
            'complete_source_coverage': false,
            'word_timing_verified': false,
          },
        },
      ];
      await page(tester);
      expect(find.textContaining('3/7句可播放'), findsOneWidget);
      expect(find.textContaining('1/7'), findsNothing);
      expect(find.textContaining('粗块'), findsOneWidget);
      expect(find.textContaining('部分内容待对齐'), findsOneWidget);
      expect(find.textContaining('逐词时间未核定'), findsOneWidget);
      expect(api.queries, isEmpty);
      expect(api.writes, isEmpty);
      expect(tester.takeException(), isNull);
    },
  );
  testWidgets('course groups and long names fit the 320px shell', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(320, 700);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    workspace.library = [
      {..._summary('saved'), 'display_name': '课堂名称很长仍应当可以完整换行显示的已保存课程'},
      _summary('reading', reading: true),
    ];
    final bridge = BridgeController(
      handshake: () async => throw StateError('offline'),
    );
    await tester.pumpWidget(
      MaterialApp(
        home: ShellPage(nav: nav, bridge: bridge, workspace: workspace),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('我的课程'), findsOneWidget);
    expect(find.text('课程（1）'), findsOneWidget);
    expect(find.text('阅读稿（1）'), findsOneWidget);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox());
    bridge.dispose();
  });

  testWidgets(
    'courses uses key 7 while old keys and editing guards are preserved',
    (tester) async {
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(nav: nav, bridge: bridge, workspace: workspace),
        ),
      );
      await tester.pumpAndSettle();
      for (final (key, expected) in [
        (LogicalKeyboardKey.digit1, ShellPageId.import),
        (LogicalKeyboardKey.digit2, ShellPageId.progress),
        (LogicalKeyboardKey.digit3, ShellPageId.review),
        (LogicalKeyboardKey.digit4, ShellPageId.study),
        (LogicalKeyboardKey.digit5, ShellPageId.recall),
        (LogicalKeyboardKey.digit6, ShellPageId.settings),
        (LogicalKeyboardKey.digit7, ShellPageId.courses),
      ]) {
        await tester.sendKeyEvent(key);
        await tester.pumpAndSettle();
        expect(nav.current, expected);
      }
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '课程');
      // Submitting in the same frame must use the updated query, not the
      // matches captured by the last rendered palette.
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      expect(nav.root, ShellPageId.courses);
      expect(find.byType(TextField), findsNothing);
      expect(ShellPageId.values[1], ShellPageId.courses);
      expect(ShellPageId.courses.hint, '7');

      nav.selectRoot(ShellPageId.import);
      await tester.pumpAndSettle();
      await tester.scrollUntilVisible(
        find.byKey(const ValueKey('import-display-name')),
        200,
        scrollable: find
            .descendant(
              of: find.byKey(const ValueKey('workspace-scroll')),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await tester.pumpAndSettle();
      await tester.ensureVisible(
        find.byKey(const ValueKey('import-display-name')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('import-display-name')));
      await tester.pumpAndSettle();
      await tester.sendKeyEvent(LogicalKeyboardKey.digit7);
      await tester.pumpAndSettle();
      expect(nav.current, ShellPageId.import);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());
      bridge.dispose();
    },
  );

  testWidgets('palette arrows use the current query before another frame', (
    tester,
  ) async {
    for (final arrow in [
      LogicalKeyboardKey.arrowDown,
      LogicalKeyboardKey.arrowUp,
    ]) {
      nav.selectRoot(ShellPageId.import);
      var closed = false;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Stack(
              children: [
                CommandPalette(
                  key: ValueKey(arrow),
                  nav: nav,
                  onClose: () => closed = true,
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final shortcuts = tester.widget<CallbackShortcuts>(
        find.descendant(
          of: find.byType(CommandPalette),
          matching: find.byType(CallbackShortcuts),
        ),
      );
      await tester.enterText(find.byType(TextField), '习');
      // Two moves wrap the new two-result query back to its first page.
      // Invoke the captured UI callbacks before rebuild to model rapid input.
      final move = shortcuts.bindings.entries
          .singleWhere(
            (entry) =>
                entry.key is SingleActivator &&
                (entry.key as SingleActivator).trigger == arrow,
          )
          .value;
      move();
      move();
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      expect(nav.current, ShellPageId.study);
      expect(closed, true);
      expect(tester.takeException(), isNull);
    }
    await tester.pumpWidget(const SizedBox());
  });
}
