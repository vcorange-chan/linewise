import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';
import 'package:linewise_app/src/workspace/session_lifetime.dart';

const _id = '019a0000-0000-7000-8000-000000007001';

Map<String, dynamic> _report({int count = 1}) => {
  'request_id': _id,
  'status': 'available',
  'report_sha256': 'a' * 64,
  'pcm_sha256': 'b' * 64,
  'sentences_sha256': 'c' * 64,
  'review': {
    'recipe': 'sentence-timing-review-v1',
    'historical_min_word_confidence': 0.5,
    'word_count': count * 4,
    'low_word_count': count,
    'sentences': [
      for (var index = 0; index < count; index++)
        {
          'sentence_index': index,
          'source_sentence_index': index,
          'source_start': 0,
          'source_end': 28,
          'text': 'Original candidate sentence ${index + 1}.',
          'ending': 'punctuated',
          'word_start': index * 4,
          'word_end': index * 4 + 4,
          'start_ms': index * 1000,
          'end_ms': index * 1000 + 900,
          'low_word_indices': [index * 4 + 1],
          'issues': index == 0
              ? [
                  'low_start_anchor',
                  'low_end_anchor',
                  'low_previous_anchor',
                  'low_next_anchor',
                  'source_edge',
                  'unpunctuated_tail',
                ]
              : <String>[],
          'eligible_for_listening_confirmation': index != 0,
          'production_accepted': false,
          'human_listening_performed': false,
        },
    ],
  },
};

Map<String, dynamic> _job({
  bool native = true,
  String operation = 'text_file',
}) => {
  'request_id': _id,
  'enqueue_seq': 1,
  'operation': operation,
  'requires_native_runtime': native,
  'state': 'needs_manual',
  'stage': 'refill',
  'allowed_actions': <String>[],
  'failure': null,
};

class _ReadOnlyApi implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  final writes = <PendingWrite>[];
  int configurations = 0;
  Future<Map<String, dynamic>> Function() read = () async => _report();

  @override
  Future<dynamic> query(Map<String, dynamic> command) {
    queries.add(command);
    if (command.keys.single != 'queue_alignment_review') {
      throw StateError('Unexpected query');
    }
    return read();
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    throw StateError('A report read must not write');
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    configurations++;
    throw StateError('A report read must not check services');
  }

  @override
  Future<void> open(String path) async {}
}

Future<void> _panel(WidgetTester tester, WorkspaceController workspace) =>
    tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ProcessingJobsPanel(workspace: workspace),
          ),
        ),
      ),
    );

Future<void> _open(WidgetTester tester) async {
  await tester.tap(find.byKey(const ValueKey('alignment-review-$_id')));
  await tester.pumpAndSettle();
}

void main() {
  late Directory root;
  late _ReadOnlyApi api;
  late WorkspaceController workspace;

  setUp(() async {
    final parent = await Directory('build/test-alignment-review')
        .create(recursive: true);
    root = await parent.createTemp('case-');
    api = _ReadOnlyApi();
    workspace = WorkspaceController(
      api: api,
      root: root,
      queueProcessing: true,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => throw StateError('A report read must not allocate a UUID'),
      ),
    )..ready = true;
    workspace.processingJobs = [_job()];
    workspace.course = {'material_id': 'existing-course', 'sentences': []};
    workspace.playback = {'material_id': 'existing-course', 'playing': true};
  });

  tearDown(() async {
    workspace.dispose();
    final parent = await Directory('build/test-alignment-review')
        .resolveSymbolicLinks();
    final target = await root.resolveSymbolicLinks();
    if (!target.startsWith('$parent${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped its own directory');
    }
    await root.delete(recursive: true);
  });

  testWidgets(
    'report reads only after clicking and leaves the busy workspace unchanged',
    (tester) async {
      workspace.busy = true;
      final before = jsonEncode([
        workspace.processingJobs,
        workspace.course,
        workspace.playback,
      ]);
      await _panel(tester, workspace);
      expect(api.queries, isEmpty);
      await _open(tester);
      expect(api.queries, [
        {
          'queue_alignment_review': {'request_id': _id},
        },
      ]);
      expect(find.text('Original candidate sentence 1.'), findsOneWidget);
      expect(find.text('范围：00:00.000 → 00:00.900'), findsOneWidget);
      expect(find.text('本句低分词：1 个'), findsOneWidget);
      expect(find.textContaining('不是识别正确率'), findsOneWidget);
      expect(find.textContaining('尚未试听确认'), findsOneWidget);
      expect(
        jsonEncode([
          workspace.processingJobs,
          workspace.course,
          workspace.playback,
        ]),
        before,
      );
      expect(workspace.busy, isTrue);
      expect(api.writes, isEmpty);
      expect(api.configurations, 0);
      expect(Directory('${root.path}/outbox').existsSync(), isFalse);
      await tester.pumpWidget(const SizedBox());
    },
    skip: !Platform.isWindows,
  );

  testWidgets('missing report does not suggest resubmission or inference', (
    tester,
  ) async {
    api.read = () async => {
      'request_id': _id,
      'status': 'not_available',
      'report_sha256': null,
      'pcm_sha256': null,
      'sentences_sha256': null,
      'review': null,
    };
    await _panel(tester, workspace);
    await _open(tester);
    expect(find.text('尚无完整对齐报告，原任务不会因此重新推理。'), findsOneWidget);
    expect(api.queries, hasLength(1));
    expect(api.writes, isEmpty);
    expect(find.text('采用'), findsNothing);
    expect(find.text('试听'), findsNothing);
    await tester.pumpWidget(const SizedBox());
  }, skip: !Platform.isWindows);

  testWidgets('read failure can retry in the dialog without changing the job', (
    tester,
  ) async {
    var reads = 0;
    api.read = () async {
      if (reads++ == 0) throw StateError('private-path-or-service-detail');
      return _report();
    };
    final jobs = jsonEncode(workspace.processingJobs);
    await _panel(tester, workspace);
    await _open(tester);
    expect(
      find.byKey(const ValueKey('alignment-review-error')),
      findsOneWidget,
    );
    expect(find.textContaining('private-path-or-service-detail'), findsNothing);
    await tester.tap(find.byKey(const ValueKey('retry-alignment-review')));
    await tester.pumpAndSettle();
    expect(find.text('Original candidate sentence 1.'), findsOneWidget);
    expect(api.queries, hasLength(2));
    expect(api.writes, isEmpty);
    expect(jsonEncode(workspace.processingJobs), jobs);
    expect(workspace.notice, isNull);
    await tester.pumpWidget(const SizedBox());
  }, skip: !Platform.isWindows);

  testWidgets(
    '320px report lazily scrolls many candidates and translates every issue',
    (tester) async {
      tester.view.physicalSize = const Size(320, 640);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      api.read = () async => _report(count: 40);
      await _panel(tester, workspace);
      await _open(tester);
      final list = find.byKey(const ValueKey('alignment-review-list'));
      expect(list, findsOneWidget);
      expect(
        find.byKey(const ValueKey('alignment-candidate-39')),
        findsNothing,
      );
      for (final issue in [
        '句首词的时间证据偏弱',
        '句尾词的时间证据偏弱',
        '上一句切点邻词的时间证据偏弱',
        '下一句切点邻词的时间证据偏弱',
        '候选靠近音频边缘',
        '原文尾部缺少完整句末标点',
      ]) {
        expect(find.text(issue), findsOneWidget);
      }
      await tester.scrollUntilVisible(
        find.byKey(const ValueKey('alignment-candidate-39')),
        240,
        maxScrolls: 100,
        scrollable: find.descendant(
          of: list,
          matching: find.byType(Scrollable),
        ),
      );
      expect(find.text('候选第40句'), findsOneWidget);
      expect(find.text('Original candidate sentence 40.'), findsOneWidget);
      expect(tester.takeException(), isNull);
      expect(api.queries, hasLength(1));
      expect(api.writes, isEmpty);
      await tester.pumpWidget(const SizedBox());
    },
    skip: !Platform.isWindows,
  );

  testWidgets('closing during a pending read ignores its late result', (
    tester,
  ) async {
    final pending = Completer<Map<String, dynamic>>();
    api.read = () => pending.future;
    await _panel(tester, workspace);
    await tester.tap(find.byKey(const ValueKey('alignment-review-$_id')));
    await tester.pump();
    expect(find.text('正在读取已保存的对齐报告…'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('close-alignment-review')));
    await tester.pumpAndSettle();
    pending.complete(_report());
    await tester.pump();
    expect(find.byKey(const ValueKey('alignment-review-dialog')), findsNothing);
    expect(tester.takeException(), isNull);
    expect(api.writes, isEmpty);
    await tester.pumpWidget(const SizedBox());
  }, skip: !Platform.isWindows);

  testWidgets(
    'only native TXT cards expose the read action and readiness disables it',
    (tester) async {
      for (final value in [
        _job(native: false),
        _job(operation: 'subtitle'),
        _job(operation: 'audio_source'),
      ]) {
        workspace.processingJobs = [value];
        await _panel(tester, workspace);
        expect(find.text('查看对齐候选'), findsNothing);
      }
      workspace.processingJobs = [_job()];
      workspace.ready = false;
      await _panel(tester, workspace);
      final button = tester.widget<OutlinedButton>(
        find.byKey(const ValueKey('alignment-review-$_id')),
      );
      expect(button.onPressed, isNull);
      expect(api.queries, isEmpty);
      await tester.pumpWidget(const SizedBox());
    },
    skip: !Platform.isWindows,
  );

  test(
    'thin query rejects a mismatched task and does no IO before ready',
    () async {
      workspace.ready = false;
      await expectLater(
        workspace.readAlignmentReview(_id),
        throwsA(isA<WorkspaceClosing>()),
      );
      expect(api.queries, isEmpty);
      workspace.ready = true;
      api.read = () async => {..._report(), 'request_id': 'different-task'};
      await expectLater(
        workspace.readAlignmentReview(_id),
        throwsFormatException,
      );
      expect(api.writes, isEmpty);
      expect(await Directory('${root.path}/outbox').exists(), isFalse);
    },
  );
}
