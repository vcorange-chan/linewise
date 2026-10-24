import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/client_runtime_log.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

const _taskId = '019a0000-0000-7000-8000-000000009101';
const _learningId = '019a0000-0000-7000-8000-000000009102';
const _taskSuffixes = ['.json', '.ack', '.tmp', '.ack.tmp'];

Map<String, dynamic> _job() => {
  'request_id': _taskId,
  'operation': 'audio',
  'display_name': '保留课程.wav',
  'state': 'completed',
  'revision': 7,
  'allowed_actions': ['delete'],
};

class _DeletionApi implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  final writes = <PendingWrite>[];
  List<Map<String, dynamic>> jobs = [_job()];
  Map<String, dynamic> response = {'deleted': true};
  bool reject = false;
  Future<dynamic> Function()? snapshot;
  Completer<void>? gate;
  final entered = Completer<void>();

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
    throw StateError('Deletion must not submit any business command');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (command.containsKey('queue_delete')) {
      if (!entered.isCompleted) entered.complete();
      await gate?.future;
      if (reject) throw StateError('revision conflict');
      jobs = [];
      return {'request_id': _taskId, ...response};
    }
    if (command.containsKey('queue_snapshot')) {
      if (snapshot case final read?) return read();
      return {'jobs': jobs, 'queue_depth': 0};
    }
    throw StateError('Unexpected query: ${command.keys}');
  }
}

class _CleanupLog extends NoopClientRuntimeLog {
  final forgotten = <String>[];
  final entered = Completer<void>();
  final settled = Completer<void>();
  Completer<void>? gate;
  bool succeeds = true;
  bool throws = false;

  @override
  Future<bool> forgetTask(String requestId) async {
    forgotten.add(requestId);
    if (!entered.isCompleted) entered.complete();
    await gate?.future;
    try {
      if (throws) throw const FileSystemException('controlled log sharing');
      return succeeds;
    } finally {
      if (!settled.isCompleted) settled.complete();
    }
  }
}

class _FileCleanupLog extends FileClientRuntimeLog {
  _FileCleanupLog(
    super.directory, {
    required this.expected,
    this.blocked = false,
  });
  final int expected;
  final bool blocked;
  final forgotten = <String>[];
  final settled = Completer<void>();

  @override
  Future<bool> forgetTask(String requestId) async {
    final result = blocked ? false : await super.forgetTask(requestId);
    forgotten.add(requestId);
    if (forgotten.length == expected && !settled.isCompleted) {
      settled.complete();
    }
    return result;
  }
}

class _StartupApi extends _DeletionApi {
  _StartupApi(this.retainedCourse);
  final Map<String, dynamic> retainedCourse;

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    final key = command.keys.single;
    switch (key) {
      case 'runtime_paths':
        queries.add(command);
        return <String, dynamic>{};
      case 'learning_settings':
        queries.add(command);
        return {'desired_retention': 0.9};
      case 'library':
        queries.add(command);
        return [retainedCourse];
      case 'review_queue_summary':
        queries.add(command);
        return {'entries': <dynamic>[]};
      case 'events_since':
        queries.add(command);
        return <dynamic>[];
      default:
        return super.query(command);
    }
  }
}

class _Fixture {
  _Fixture(this.root, this.api, this.outbox, this.controller);
  final Directory root;
  final _DeletionApi api;
  final RequestOutbox outbox;
  final WorkspaceController controller;
  late PendingWrite task;
  late PendingWrite learning;
  final course = <String, dynamic>{
    'material_id': 'retained-course',
    'display_name': '保留课程',
    'sentences': [
      {'sentence_id': 'sentence-1', 'text': 'Keep this course.'},
    ],
  };
  final reviews = <Map<String, dynamic>>[
    {'sentence_id': 'sentence-1', 'rating': 'good'},
  ];

  Future<void> seed() async {
    task = await outbox.begin(
      'queue_audio',
      {'source_path': 'retained-source.wav'},
      receiptKind: WriteReceiptKind.queueAdmission,
      displayName: '保留课程.wav',
    );
    learning = await outbox.begin('dictation', {'answer': 'Keep this answer.'});
    await File('${outbox.directory.path}/$_taskId.ack').writeAsString(
      jsonEncode({
        'version': 1,
        'request': task.toJson(),
        'result': {'material_id': 'retained-course'},
      }),
      flush: true,
    );
    await File('${outbox.directory.path}/$_taskId.tmp')
        .writeAsString('interrupted task write');
    await File('${outbox.directory.path}/$_taskId.ack.tmp')
        .writeAsString('interrupted receipt write');
    await File('${root.path}/retained-source.wav').writeAsBytes([1, 2, 3]);
    await File('${root.path}/retained-course.wav').writeAsBytes([4, 5, 6]);
    controller
      ..course = course
      ..library = [course]
      ..reviews = reviews
      ..pending = [task, learning]
      ..completedWrites = [
        CompletedWrite(task, {'material_id': 'retained-course'}),
        CompletedWrite(learning, {'saved': true}),
      ];
    await controller.refreshProcessing();
  }

  File taskFile(String suffix) =>
      File('${outbox.directory.path}/$_taskId$suffix');

  Future<void> expectRetained() async {
    expect(controller.course, same(course));
    expect(controller.library, [course]);
    expect(controller.reviews, same(reviews));
    expect(await File('${root.path}/retained-source.wav').readAsBytes(), [
      1,
      2,
      3,
    ]);
    expect(await File('${root.path}/retained-course.wav').readAsBytes(), [
      4,
      5,
      6,
    ]);
    final learningFile = File('${outbox.directory.path}/$_learningId.json');
    expect(jsonDecode(await learningFile.readAsString()), learning.toJson());
    expect(api.writes, isEmpty);
  }
}

Future<void> _withFixture(
  Future<void> Function(_Fixture fixture) body, {
  Future<void> Function(File file)? deleteIntent,
  ClientRuntimeLog runtimeLog = const NoopClientRuntimeLog(),
  ClientRuntimeLog Function(Directory root)? runtimeLogFactory,
}) async {
  final parent = await Directory('build/test-task-deletion')
      .create(recursive: true);
  final root = await parent.createTemp('case-');
  final api = _DeletionApi();
  var ids = 0;
  final outbox = RequestOutbox(
    Directory('${root.path}/outbox'),
    newId: () => ids++ == 0 ? _taskId : _learningId,
    deleteIntent: deleteIntent,
  );
  final controller = WorkspaceController(
    api: api,
    root: root,
    outbox: outbox,
    queueProcessing: true,
    runtimeLog: runtimeLogFactory?.call(root) ?? runtimeLog,
  );
  try {
    final fixture = _Fixture(root, api, outbox, controller);
    await fixture.seed();
    await body(fixture);
  } finally {
    controller.dispose();
    final base = await parent.resolveSymbolicLinks();
    final target = await root.resolveSymbolicLinks();
    if (!target.startsWith('$base${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped its own parent');
    }
    await root.delete(recursive: true);
  }
}

Future<PendingWrite> _relatedWrite(
  _Fixture fixture,
  String id,
  String route,
  String sourceId, {
  bool completed = false,
}) async {
  final request = PendingWrite(id, route, {
    'binding': {'source_request_id': sourceId},
  }, 1);
  await File('${fixture.outbox.directory.path}/$id.json')
      .writeAsString(jsonEncode(request.toJson()), flush: true);
  if (completed) {
    await File('${fixture.outbox.directory.path}/$id.ack').writeAsString(
      jsonEncode({
        'version': 1,
        'request': request.toJson(),
        'result': {'material_id': 'retained-course'},
      }),
      flush: true,
    );
  }
  return request;
}

void main() {
  test('true task deletion clears local records only after the shared ACK and preserves the course and learning', () async {
    await _withFixture((fixture) async {
      fixture.api.gate = Completer<void>();
      final deleting = fixture.controller.processingAction(_job(), 'delete');
      await fixture.api.entered.future;
      for (final suffix in _taskSuffixes) {
        expect(await fixture.taskFile(suffix).exists(), true);
      }
      expect(await fixture.taskFile('.deleted').exists(), false);
      expect(fixture.controller.pending.map((request) => request.id), [
        _taskId,
        _learningId,
      ]);
      fixture.api.gate!.complete();
      await deleting;

      for (final suffix in _taskSuffixes) {
        expect(await fixture.taskFile(suffix).exists(), false);
      }
      expect(await fixture.taskFile('.deleted').exists(), true);
      expect(fixture.controller.pending.single.id, _learningId);
      expect(fixture.controller.completedWrites.single.request.id, _learningId);
      expect(fixture.controller.processingJobs, isEmpty);
      expect(fixture.controller.notice, '任务记录和无用临时文件已清除，课程保留。');
      expect(fixture.api.queries, [
        {'queue_snapshot': <String, dynamic>{}},
        {
          'queue_delete': {'request_id': _taskId, 'expected_revision': 7},
        },
        {'queue_snapshot': <String, dynamic>{}},
      ]);
      await fixture.expectRetained();
    });
  });

  test('local cleanup failure keeps successful deletion and permits later exact cleanup without replay', () async {
    var blocked = true;
    await _withFixture(
      (fixture) async {
        await fixture.controller.processingAction(_job(), 'delete');
        expect(fixture.controller.notice, '任务记录已删除，课程保留；部分临时文件待清理。');
        expect(fixture.controller.processingJobs, isEmpty);
        expect(fixture.controller.pending.single.id, _learningId);
        expect(
          fixture.controller.completedWrites.single.request.id,
          _learningId,
        );
        expect(await fixture.taskFile('.json').exists(), true);
        for (final suffix in _taskSuffixes.skip(1)) {
          expect(await fixture.taskFile(suffix).exists(), false);
        }
        expect(await fixture.taskFile('.deleted').exists(), true);
        blocked = false;
        final reopened = RequestOutbox(
          fixture.outbox.directory,
          newId: () => throw StateError('No new command expected'),
        );
        expect((await reopened.pending()).single.id, _learningId);
        expect(await fixture.taskFile('.json').exists(), false);
        expect(await reopened.completion(fixture.task), isNull);
        await fixture.expectRetained();
      },
      deleteIntent: (file) async {
        if (blocked && file.path.endsWith('$_taskId.json')) {
          throw FileSystemException('controlled sharing violation', file.path);
        }
        await file.delete();
      },
    );
  });

  for (final legacyHidden in [false, true]) {
    test(
      '${legacyHidden ? 'legacy hidden response' : 'rejected deletion'} retains every local task record',
      () async {
        await _withFixture((fixture) async {
          fixture.api
            ..reject = !legacyHidden
            ..response = {'hidden': true};
          final originals = {
            for (final suffix in _taskSuffixes)
              suffix: await fixture.taskFile(suffix).readAsBytes(),
          };
          await fixture.controller.processingAction(_job(), 'delete');
          for (final entry in originals.entries) {
            expect(
              await fixture.taskFile(entry.key).readAsBytes(),
              entry.value,
            );
          }
          expect(await fixture.taskFile('.deleted').exists(), false);
          expect(fixture.controller.pending, hasLength(2));
          expect(fixture.controller.completedWrites, hasLength(2));
          expect(
            fixture.controller.notice,
            legacyHidden ? '已从列表移除，课程和原文件保留。' : '任务状态可能已变化，请查看最新进度；原任务编号保留。',
          );
          expect(
            fixture.controller.processingJobs,
            hasLength(legacyHidden ? 0 : 1),
          );
          await fixture.expectRetained();
        });
      },
    );
  }

  for (final sharedCleanup in [
    {'cleanup_pending': 1},
    {'cleanup_notice': 'A native output is still in use.'},
  ]) {
    test(
      'shared cleanup evidence $sharedCleanup is retained after local records are cleared',
      () async {
        await _withFixture((fixture) async {
          fixture.api.response = {'deleted': true, ...sharedCleanup};
          await fixture.controller.processingAction(_job(), 'delete');
          expect(fixture.controller.notice, '任务记录已删除，课程保留；部分临时文件待清理。');
          for (final suffix in _taskSuffixes) {
            expect(await fixture.taskFile(suffix).exists(), false);
          }
          expect(fixture.controller.pending.single.id, _learningId);
          expect(fixture.controller.processingJobs, isEmpty);
          await fixture.expectRetained();
        });
      },
    );
  }

  test('deletion forgets only timing and publication requests bound to this source including persisted receipts', () async {
    final log = _CleanupLog();
    await _withFixture((fixture) async {
      const confirmationId = '019a0000-0000-7000-8000-000000009103';
      const publicationId = '019a0000-0000-7000-8000-000000009104';
      const otherSourceId = '019a0000-0000-7000-8000-000000009105';
      const learningBindingId = '019a0000-0000-7000-8000-000000009106';
      const diskOnlyId = '019a0000-0000-7000-8000-000000009107';
      final confirmation = await _relatedWrite(
        fixture,
        confirmationId,
        'confirm_sentence_timing',
        _taskId,
      );
      final publication = await _relatedWrite(
        fixture,
        publicationId,
        'create_alignment_course',
        _taskId,
        completed: true,
      );
      await _relatedWrite(
        fixture,
        diskOnlyId,
        'confirm_sentence_timing',
        _taskId,
        completed: true,
      );
      final otherSource = await _relatedWrite(
        fixture,
        otherSourceId,
        'confirm_sentence_timing',
        _learningId,
      );
      final unrelatedLearning = await _relatedWrite(
        fixture,
        learningBindingId,
        'dictation',
        _taskId,
      );
      final retained = {
        for (final id in [otherSourceId, learningBindingId])
          id: await File('${fixture.outbox.directory.path}/$id.json')
              .readAsBytes(),
      };
      fixture.controller.pending.addAll([
        confirmation,
        publication,
        otherSource,
        unrelatedLearning,
      ]);
      fixture.controller.completedWrites.addAll([
        CompletedWrite(publication, {'material_id': 'retained-course'}),
        CompletedWrite(otherSource, {'saved': true}),
      ]);
      await fixture.controller.processingAction(_job(), 'delete');
      for (final id in [_taskId, confirmationId, publicationId, diskOnlyId]) {
        for (final suffix in _taskSuffixes) {
          expect(
            await File('${fixture.outbox.directory.path}/$id$suffix').exists(),
            false,
          );
        }
        expect(
          await File('${fixture.outbox.directory.path}/$id.deleted').exists(),
          true,
        );
      }
      expect(log.forgotten.toSet(), {
        _taskId,
        confirmationId,
        publicationId,
        diskOnlyId,
      });
      expect(fixture.controller.pending.map((value) => value.id), [
        _learningId,
        otherSourceId,
        learningBindingId,
      ]);
      expect(
        fixture.controller.completedWrites.map((value) => value.request.id),
        [_learningId, otherSourceId],
      );
      for (final entry in retained.entries) {
        expect(
          await File('${fixture.outbox.directory.path}/${entry.key}.json')
              .readAsBytes(),
          entry.value,
        );
        expect(
          await File('${fixture.outbox.directory.path}/${entry.key}.deleted')
              .exists(),
          false,
        );
      }
      expect(fixture.controller.notice, '任务记录和无用临时文件已清除，课程保留。');
      await fixture.expectRetained();
    }, runtimeLog: log);
  });

  test('deleted card and blocker stay cleared when an earlier snapshot arrives and the final refresh fails', () async {
    final log = _CleanupLog()..gate = Completer<void>();
    await _withFixture((fixture) async {
      const runtimeFailure = 'An unrelated worker still needs attention.';
      fixture.controller
        ..queueBlocker = _job()
        ..lastSubmittedJobId = _taskId
        ..runtimeFailureNotice = runtimeFailure;
      final oldSnapshot = Completer<dynamic>();
      final snapshotEntered = Completer<void>();
      fixture.api.snapshot = () {
        snapshotEntered.complete();
        return oldSnapshot.future;
      };
      final oldRead = fixture.controller.refreshProcessing();
      await snapshotEntered.future;
      fixture.api.snapshot = () =>
          Future.error(StateError('controlled refresh unavailable'));
      final deleting = fixture.controller.processingAction(_job(), 'delete');
      await log.entered.future;
      expect(fixture.controller.processingJobs, isEmpty);
      expect(fixture.controller.queueBlocker, isNull);
      expect(fixture.controller.lastSubmittedJobId, isNull);
      oldSnapshot.complete({
        'jobs': [
          {
            ..._job(),
            'failure': {'code': 'old_failure'},
          },
        ],
        'queue_depth': 0,
        'blocked_by': _job(),
      });
      await oldRead;
      expect(fixture.controller.processingJobs, isEmpty);
      expect(fixture.controller.queueBlocker, isNull);
      log.gate!.complete();
      await deleting;
      expect(fixture.controller.processingJobs, isEmpty);
      expect(fixture.controller.queueBlocker, isNull);
      expect(fixture.controller.runtimeFailureNotice, runtimeFailure);
      expect(fixture.controller.queueNotice, contains(runtimeFailure));
      expect(fixture.controller.notice, '任务记录和无用临时文件已清除，课程保留。');
      await fixture.expectRetained();
    }, runtimeLog: log);
  });

  test('cold startup clears previously deferred source and child logs from existing outbox fences', () async {
    late _FileCleanupLog firstLog;
    await _withFixture(
      (fixture) async {
        const childId = '019a0000-0000-7000-8000-000000009108';
        await _relatedWrite(
          fixture,
          childId,
          'confirm_sentence_timing',
          _taskId,
        );
        for (final id in [_taskId, childId, _learningId]) {
          firstLog.record(
            ClientLogEvent.taskFailed,
            requestId: id,
            code: 'asr.invalid_response',
          );
        }
        await firstLog.read();
        await fixture.controller.processingAction(_job(), 'delete');
        expect(fixture.controller.notice, contains('部分临时文件待清理'));
        expect(await firstLog.read(), contains(_taskId));
        expect(await firstLog.read(), contains(childId));
        final restartedLog = _FileCleanupLog(
          Directory('${fixture.root.path}/logs'),
          expected: 2,
        );
        final restartedApi = _StartupApi(fixture.course);
        final restarted = WorkspaceController(
          api: restartedApi,
          root: fixture.root,
          outbox: RequestOutbox(
            fixture.outbox.directory,
            newId: () => throw StateError('No new request expected'),
          ),
          runtimeLog: restartedLog,
        );
        try {
          await restarted.start();
          await restartedLog.settled.future;
          expect(restarted.ready, true);
          expect(restartedLog.forgotten.toSet(), {_taskId, childId});
          final rows = (await restartedLog.read())
              .split('\n')
              .where((line) => line.isNotEmpty)
              .map((line) => jsonDecode(line) as Map);
          expect(rows.where((row) => row['request_id'] == _taskId), isEmpty);
          expect(rows.where((row) => row['request_id'] == childId), isEmpty);
          expect(
            rows.where((row) => row['request_id'] == _learningId),
            hasLength(1),
          );
          expect(restarted.library.single['material_id'], 'retained-course');
          expect(restartedApi.writes, isEmpty);
          expect(
            restartedApi.queries.any(
              (query) =>
                  query.containsKey('queue_delete') ||
                  query.containsKey('queue_resume'),
            ),
            false,
          );
        } finally {
          await restarted.close();
          restarted.dispose();
          await restartedLog.read();
        }
        await fixture.expectRetained();
      },
      runtimeLogFactory: (root) => firstLog = _FileCleanupLog(
        Directory('${root.path}/logs'),
        expected: 2,
        blocked: true,
      ),
    );
  });

  test('cold startup diagnostic cleanup never blocks readiness and is not repeated by refresh', () async {
    final firstLog = _CleanupLog()..succeeds = false;
    await _withFixture((fixture) async {
      await fixture.controller.processingAction(_job(), 'delete');
      final restartedLog = _CleanupLog()
        ..succeeds = false
        ..gate = Completer<void>();
      final restartedApi = _StartupApi(fixture.course);
      final restarted = WorkspaceController(
        api: restartedApi,
        root: fixture.root,
        outbox: RequestOutbox(
          fixture.outbox.directory,
          newId: () => throw StateError('No new request expected'),
        ),
        runtimeLog: restartedLog,
      );
      try {
        await restarted.start().timeout(const Duration(seconds: 1));
        await restartedLog.entered.future;
        expect(restarted.ready, true);
        expect(restartedLog.settled.isCompleted, false);
        await restarted.refresh();
        await restarted.refresh();
        expect(restartedLog.forgotten, [_taskId]);
        expect(restarted.notice, isNot(contains('无法打开')));
        expect(restartedApi.writes, isEmpty);
        expect(await fixture.taskFile('.deleted').exists(), true);
      } finally {
        restartedLog.gate!.complete();
        await restartedLog.settled.future;
        await restarted.close();
        restarted.dispose();
      }
      await fixture.expectRetained();
    }, runtimeLog: firstLog);
  });

  for (final throws in [false, true]) {
    test(
      'log cleanup ${throws ? 'exception' : 'false result'} only defers diagnostics after successful task deletion',
      () async {
        final log = _CleanupLog()
          ..succeeds = false
          ..throws = throws;
        await _withFixture((fixture) async {
          await fixture.controller.processingAction(_job(), 'delete');
          expect(log.forgotten, [_taskId]);
          expect(fixture.controller.notice, '任务记录已删除，课程保留；部分临时文件待清理。');
          expect(fixture.controller.processingJobs, isEmpty);
          expect(fixture.controller.pending.single.id, _learningId);
          for (final suffix in _taskSuffixes) {
            expect(await fixture.taskFile(suffix).exists(), false);
          }
          await fixture.expectRetained();
        }, runtimeLog: log);
      },
    );
  }
}
