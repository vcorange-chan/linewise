import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/study_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

const _request = '019a0000-0000-7000-8000-000000008001';
Map<String, dynamic> _course(int count, {String id = 'course'}) => {
  'material_id': id,
  'reading_only': false,
  'language': 'en',
  'sentences': [
    for (var i = 0; i < count; i++)
      {
        'sentence_id': '$id-$i',
        'raw_text': 'Original $i.',
        'clean_text': 'Original $i.',
        'translation': null,
        'start_ms': i * 1000,
        'end_ms': i * 1000 + 900,
      },
  ],
};
Map<String, dynamic> _job(int batches, {String id = 'course'}) => {
  'request_id': _request,
  'material_id': id,
  'state': 'active',
  'stage': 'asr',
  'stage_progress': [
    {
      'stage': 'publish',
      'unit': 'batches',
      'completed': batches,
      'total': 10,
      'basis': 'whole_source',
      'status': 'running',
      'measurement_issue': null,
    },
  ],
};

Map<String, dynamic> _withPreparation(
  Map<String, dynamic> job, {
  String stage = 'translation',
  int completed = 0,
  int total = 2,
  String status = 'running',
}) => {
  ...job,
  'stage_progress': [
    ...job['stage_progress'] as List,
    {
      'stage': stage,
      'unit': 'items',
      'basis': 'received_input',
      'completed': completed,
      'total': total,
      'status': status,
      'measurement_issue': null,
    },
  ],
};

class _Api implements WorkspaceApi {
  List<Map<String, dynamic>> jobs = [_job(1)];
  List<Map<String, dynamic>> library = [
    {'material_id': 'course', 'sentence_count': 2},
  ];
  Map<String, dynamic> current = _course(2);
  final queries = <Map<String, dynamic>>[];
  final writes = <PendingWrite>[];
  Completer<List<Map<String, dynamic>>>? libraryGate;
  Completer<Map<String, dynamic>>? courseGate;
  Completer<void>? enteredLibrary, enteredCourse;
  bool failLibrary = false;
  int calls(String name) => queries.where((q) => q.containsKey(name)).length;
  @override
  Future<void> open(String path) async {
    throw StateError('No service setup');
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    throw StateError('No service checks');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> query) async {
    queries.add(query);
    if (query.containsKey('queue_snapshot')) {
      return {'jobs': jobs, 'queue_depth': 0};
    }
    if (query.containsKey('library')) {
      if (enteredLibrary?.isCompleted == false) enteredLibrary!.complete();
      final held = libraryGate;
      libraryGate = null;
      if (failLibrary) throw StateError('Temporary local read failure');
      return held == null ? library : held.future;
    }
    if (query.containsKey('course')) {
      if (enteredCourse?.isCompleted == false) enteredCourse!.complete();
      final held = courseGate;
      courseGate = null;
      return held == null ? current : held.future;
    }
    if (query.containsKey('playback')) {
      return {
        'material_id': 'course',
        'sentence_id': 'course-0',
        'playing': false,
        'progress_dirty': false,
      };
    }
    if (query.containsKey('learning_settings')) {
      return {'desired_retention': .9};
    }
    if (query.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    throw StateError('Unexpected query: $query');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    if (request.route != 'remove_course') {
      throw StateError('No processing or model request');
    }
    jobs = [];
    library = [];
    return {
      'request': {...request.payload, 'request_id': request.id},
      'effect': 'deleted_local',
      'replayed': false,
      'retired_request_ids': [_request],
      'cleanup_pending': 0,
      'retained_shared_evidence': true,
      'retained_unowned_files': 0,
    };
  }
}

void main() {
  late Directory root;
  late _Api api;
  late WorkspaceController workspace;
  final applied = <Map<String, dynamic>>[];
  setUp(() async {
    root = await Directory.systemTemp.createTemp(
      'linewise-incremental-refresh-',
    );
    api = _Api();
    applied.clear();
    workspace =
        WorkspaceController(
            api: api,
            root: root,
            queueProcessing: true,
            onPlayback: (view) async {
              applied.add(view);
            },
            outbox: RequestOutbox(
              Directory('${root.path}/outbox'),
              newId: () => '019a0000-0000-7000-8000-000000008002',
            ),
          )
          ..ready = true
          ..course = _course(1)
          ..score = {'answer': 'kept'}
          ..playback = {
            'material_id': 'course',
            'sentence_id': 'course-0',
            'playing': true,
            'position_ms': 450,
            'generation': 17,
            'mode': 'intensive',
            'rate': 1.25,
          };
  });
  tearDown(() async {
    workspace.dispose();
    await root.delete(recursive: true);
  });

  test('publish appends current projection without changing playback, score or native commands', () async {
    final playback = workspace.playback;
    final score = workspace.score;
    await workspace.refreshProcessing();
    expect(workspace.sentences.length, 2);
    expect(workspace.playback, same(playback));
    expect(workspace.score, same(score));
    expect(workspace.currentSentence!['sentence_id'], 'course-0');
    expect(api.calls('library'), 1);
    expect(api.calls('course'), 1);
    expect(api.calls('playback'), 0);
    expect(applied, isEmpty);
    expect(api.writes, isEmpty);
    expect(workspace.busy, false);
  });
  test('unchanged publications and unrelated stage ticks do not reread library or course', () async {
    await workspace.refreshProcessing();
    for (var i = 0; i < 5; i++) {
      api.jobs = [
        {..._job(1), 'revision': i},
      ];
      await workspace.refreshProcessing();
    }
    expect(api.calls('library'), 1);
    expect(api.calls('course'), 1);
  });
  test('a first background prefix appears in library without replacing the open course', () async {
    workspace.course = _course(1, id: 'other');
    final before = workspace.course;
    await workspace.refreshProcessing();
    expect(workspace.library.single['material_id'], 'course');
    expect(workspace.course, same(before));
    expect(api.calls('course'), 0);
    expect(api.calls('playback'), 0);
  });
  test(
    'read started before a course switch cannot replace the new open course',
    () async {
      api.enteredCourse = Completer<void>();
      final held = Completer<Map<String, dynamic>>();
      api.courseGate = held;
      final refresh = workspace.refreshProcessing();
      await api.enteredCourse!.future;
      final selected = _course(1, id: 'other');
      workspace.course = selected;
      held.complete(_course(2));
      await refresh;
      expect(workspace.course, same(selected));
      expect(api.calls('playback'), 0);
    },
  );
  test('a newer publication supersedes the old read and is coalesced on the next observation', () async {
    api.enteredLibrary = Completer<void>();
    final held = Completer<List<Map<String, dynamic>>>();
    api.libraryGate = held;
    final old = workspace.refreshProcessing();
    await api.enteredLibrary!.future;
    api.jobs = [_job(2)];
    api.current = _course(3);
    api.library = [
      {'material_id': 'course', 'sentence_count': 3},
    ];
    await workspace.refreshProcessing();
    held.complete([
      {'material_id': 'course', 'sentence_count': 2},
    ]);
    await old;
    expect(workspace.library, isEmpty);
    expect(workspace.sentences.length, 1);
    await workspace.refreshProcessing();
    expect(workspace.sentences.length, 3);
    expect(workspace.library.single['sentence_count'], 3);
    expect(api.calls('playback'), 0);
    expect(api.calls('library'), 2);
  });
  test('deletion prevents a held publication read from restoring a course or list row', () async {
    workspace.library = [
      {'material_id': 'course', 'sentence_count': 1},
    ];
    api.enteredCourse = Completer<void>();
    final held = Completer<Map<String, dynamic>>();
    api.courseGate = held;
    final old = workspace.refreshProcessing();
    await api.enteredCourse!.future;
    await workspace.removeCourse('course');
    held.complete(_course(2));
    await old;
    expect(workspace.course, isNull);
    expect(workspace.library, isEmpty);
    expect(api.writes.map((w) => w.route), ['remove_course']);
  });
  test('same-course user review wins over an earlier append read', () async {
    api.enteredCourse = Completer<void>();
    final held = Completer<Map<String, dynamic>>();
    api.courseGate = held;
    final old = workspace.refreshProcessing();
    await api.enteredCourse!.future;
    final reviewed = {
      ...workspace.course!,
      'display_name': 'User reviewed name',
    };
    workspace.course = reviewed;
    held.complete(_course(2));
    await old;
    expect(workspace.course, same(reviewed));
    expect(api.calls('playback'), 0);
  });
  test(
    'a late ordinary library refresh cannot overwrite a newer published prefix',
    () async {
      api.enteredLibrary = Completer<void>();
      final held = Completer<List<Map<String, dynamic>>>();
      api.libraryGate = held;
      final old = workspace.refresh();
      await api.enteredLibrary!.future;
      await workspace.refreshProcessing();
      held.complete([
        {'material_id': 'course', 'sentence_count': 1},
      ]);
      await old;
      expect(workspace.library.single['sentence_count'], 2);
      expect(workspace.sentences.length, 2);
    },
  );
  for (final stage in ['cleanup', 'verification', 'translation']) {
    test(
      '$stage completed count refreshes saved details without reading the library again',
      () async {
        api.jobs = [_withPreparation(_job(1), stage: stage)];
        await workspace.refreshProcessing();
        final playback = workspace.playback;
        final score = workspace.score;
        api.current = _course(2);
        (api.current['sentences'] as List).first['translation'] = '新保存的译文';
        api.jobs = [_withPreparation(_job(1), stage: stage, completed: 1)];
        await workspace.refreshProcessing();
        expect(workspace.sentences.first['translation'], '新保存的译文');
        expect(workspace.playback, same(playback));
        expect(workspace.score, same(score));
        expect(api.calls('library'), 1);
        expect(api.calls('course'), 2);
        expect(api.calls('playback'), 0);
        expect(applied, isEmpty);
      },
    );
  }
  test('a received-input denominator change refreshes once even when completed is unchanged', () async {
    api.jobs = [_withPreparation(_job(1), completed: 1, total: 2)];
    await workspace.refreshProcessing();
    api.jobs = [_withPreparation(_job(1), completed: 1, total: 4)];
    await workspace.refreshProcessing();
    await workspace.refreshProcessing();
    expect(api.calls('library'), 1);
    expect(api.calls('course'), 2);
  });
  test('a settled status change refreshes once without inventing new completion counts', () async {
    api.jobs = [_withPreparation(_job(1), completed: 2)];
    await workspace.refreshProcessing();
    api.jobs = [_withPreparation(_job(1), completed: 2, status: 'completed')];
    await workspace.refreshProcessing();
    await workspace.refreshProcessing();
    expect(api.calls('library'), 1);
    expect(api.calls('course'), 2);
  });
  test('stable failed preparation with unrelated revisions never loops course refresh', () async {
    api.jobs = [_withPreparation(_job(1))];
    await workspace.refreshProcessing();
    for (var i = 0; i < 4; i++) {
      api.jobs = [
        {..._withPreparation(_job(1), status: 'failed'), 'revision': i},
      ];
      await workspace.refreshProcessing();
    }
    expect(api.calls('library'), 1);
    expect(api.calls('course'), 2);
    expect(api.writes, isEmpty);
  });
  test('preparation measurements without a published prefix cannot open or fetch a course', () async {
    api.jobs = [_withPreparation(_job(0), completed: 1)];
    await workspace.refreshProcessing();
    api.jobs = [
      _withPreparation({
        ..._job(0),
        'stage_progress': <dynamic>[],
      }, completed: 1),
    ];
    await workspace.refreshProcessing();
    expect(api.calls('library'), 0);
    expect(api.calls('course'), 0);
    expect(api.writes, isEmpty);
  });
  test('a newer translation measurement fences a held old response', () async {
    api.jobs = [_withPreparation(_job(1))];
    await workspace.refreshProcessing();
    api.enteredCourse = Completer<void>();
    final held = Completer<Map<String, dynamic>>();
    api.courseGate = held;
    api.jobs = [_withPreparation(_job(1), completed: 1)];
    final old = workspace.refreshProcessing();
    await api.enteredCourse!.future;
    api.jobs = [_withPreparation(_job(1), completed: 2, status: 'completed')];
    await workspace.refreshProcessing();
    final stale = _course(2);
    (stale['sentences'] as List).first['translation'] = '旧译文';
    held.complete(stale);
    await old;
    expect(workspace.sentences.first['translation'], isNull);
    api.current = _course(2);
    (api.current['sentences'] as List).first['translation'] = '最终译文';
    await workspace.refreshProcessing();
    expect(workspace.sentences.first['translation'], '最终译文');
    expect(api.calls('library'), 1);
    expect(api.calls('playback'), 0);
  });

  test('busy user operations defer append reads without losing the publication token', () async {
    workspace.busy = true;
    await workspace.refreshProcessing();
    expect(api.calls('library'), 0);
    workspace.busy = false;
    await workspace.refreshProcessing();
    expect(workspace.sentences.length, 2);
  });
  test('local read failure retains existing state and does not poll library every 250ms', () async {
    final before = workspace.course;
    api.failLibrary = true;
    await workspace.refreshProcessing();
    await workspace.refreshProcessing();
    expect(workspace.course, same(before));
    expect(api.calls('library'), 1);
    expect(api.writes, isEmpty);
    expect(workspace.queueNotice, contains('课程内容暂时无法刷新'));
  });
  testWidgets(
    'appended sentences keep the visible typed answer and current playback binding',
    (tester) async {
      tester.view.physicalSize = const Size(1000, 1400);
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
      final input = find.byKey(const ValueKey('dictation-input'));
      await tester.ensureVisible(input);
      await tester.enterText(input, 'My unfinished answer');
      final binding = workspace.playback;
      await workspace.refreshProcessing();
      await tester.pumpAndSettle();
      expect(
        tester.widget<TextField>(input).controller!.text,
        'My unfinished answer',
      );
      expect(workspace.playback, same(binding));
      api.current = _course(2);
      (api.current['sentences'] as List).first['translation'] = '自动补入的译文';
      api.jobs = [_withPreparation(_job(1), completed: 1)];
      await workspace.refreshProcessing();
      await tester.pumpAndSettle();
      expect(
        tester.widget<TextField>(input).controller!.text,
        'My unfinished answer',
      );
      expect(workspace.playback, same(binding));
      expect(workspace.sentences.first['translation'], '自动补入的译文');
      expect(workspace.sentences.length, 2);
      expect(applied, isEmpty);
      await tester.pumpWidget(const SizedBox());
    },
  );
}
