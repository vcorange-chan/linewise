import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';
import 'package:linewise_app/src/shell/nav_model.dart';

String id(int n) => '019a0000-0000-7000-8000-${n.toString().padLeft(12, '0')}';
Map<String, dynamic> failed({bool retried = false, bool evidence = true}) => {
  'request_id': id(1),
  'state': 'needs_manual',
  'stage': 'segment',
  'operation': 'audio_source',
  'revision': 7,
  'generation': 1,
  'display_name': 'Lecture.wav',
  'allowed_actions': ['resume', 'cancel'],
  'failure': {
    'kind': 'ambiguous',
    'code': 'dispatch_ambiguous',
    'task_id': 'failed-text-task',
  },
  'text_failure_decision': {
    'failed_task_id': 'failed-text-task',
    'occurred_at_ms': evidence ? 1700000000000 : null,
    'stage': 'segment',
    'provider_identity': evidence ? 'text-A' : null,
    'provider_label': evidence ? 'Declared provider' : null,
    'model': evidence ? 'declared-model' : null,
    'reason_code': 'result_unknown',
    'retry_used': retried,
    'can_retry': !retried,
    'can_keep_original': retried,
    'can_change_service': true,
  },
};

class Api implements WorkspaceApi {
  Api(this.root);
  final Directory root;
  final writes = <PendingWrite>[];
  bool reject = false;
  String identity = 'text-A';
  int? cueVersion;
  Map<String, dynamic> row = failed();
  @override
  Future<void> open(String _) async {}
  @override
  Future<void> configure(Map<String, dynamic> c, Map<String, String> s) async {}
  @override
  Future<dynamic> query(Map<String, dynamic> c) async {
    if (c.containsKey('queue_delete')) {
      return {'deleted': true, 'cleanup_pending': 0};
    }
    if (c.containsKey('queue_snapshot')) {
      return {
        'jobs': [row],
        'queue_depth': 0,
        'current_text_service_identity': identity,
        'current_cue_grouping_version': cueVersion,
      };
    }
    if (c.containsKey('learning_settings')) return {'desired_retention': 0.9};
    if (c.containsKey('library')) return <dynamic>[];
    if (c.containsKey('review_queue_summary')) return {'entries': <dynamic>[]};
    return <dynamic>[];
  }

  @override
  Future<dynamic> write(PendingWrite r) async {
    final disk = File('${root.path}/requests/${r.id}.json');
    expect(
      await disk.exists(),
      isTrue,
      reason: 'Control UUID must be flushed before send',
    );
    expect(
      (jsonDecode(await disk.readAsString()) as Map)['payload'],
      r.payload,
    );
    writes.add(r);
    if (reject) throw StateError('controlled lost reply');
    if (r.route == 'queue_resolve_text_failure') {
      return {
        'record': {'request': r.payload},
        'job': {'state': 'active'},
      };
    }
    return {'request_id': r.id, 'state': 'queued'};
  }
}

void main() {
  late Directory root;
  late Api api;
  late WorkspaceController controller;
  late RequestOutbox outbox;
  var serial = 10;
  WorkspaceController open() => WorkspaceController(
    api: api,
    root: root,
    outbox: outbox,
    queueProcessing: true,
  )..ready = true;
  setUp(() async {
    root = await Directory('build/test-text-failure-decision').absolute
        .create(recursive: true)
        .then((d) => d.createTemp('case-'));
    outbox = RequestOutbox(
      Directory('${root.path}/requests'),
      newId: () => id(serial++),
    );
    api = Api(root);
    controller = open();
    await controller.refreshProcessing();
  });
  tearDown(() async {
    controller.dispose();
    await root.delete(recursive: true);
  });
  test('control intent is durable and lost acknowledgement replays the same UUID and action', () async {
    api.reject = true;
    await controller.resolveTextFailure(api.row, 'retry_once');
    final pending = (await outbox.pending()).single;
    expect(pending.route, 'queue_resolve_text_failure');
    expect(pending.payload, {
      'request_id': id(1),
      'expected_revision': 7,
      'failed_task_id': 'failed-text-task',
      'action': {'retry_once': <String, dynamic>{}},
    });
    api.reject = false;
    api.identity = 'text-B';
    await controller.retry(pending);
    expect(api.writes.map((r) => r.id).toSet(), {pending.id});
    expect(api.writes[0].createdAt, api.writes[1].createdAt);
    expect(await outbox.pending(), isEmpty);
  });
  test(
    'change service freezes projected identity only on explicit decision',
    () async {
      api.identity = 'text-B';
      await controller.refreshProcessing();
      expect(api.writes, isEmpty);
      await controller.resolveTextFailure(api.row, 'change_service');
      expect(api.writes.single.payload['action'], {
        'change_service': {'text_service_identity': 'text-B'},
      });
    },
  );
  test(
    'Rust capability rejects a second retry without Dart click counting',
    () async {
      api.row = failed(retried: true);
      await controller.refreshProcessing();
      await controller.resolveTextFailure(api.row, 'retry_once');
      expect(api.writes, isEmpty);
      await controller.resolveTextFailure(api.row, 'keep_original');
      expect(api.writes.single.payload['action'], {
        'keep_original': <String, dynamic>{},
      });
    },
  );
  testWidgets(
    'failure panel renders evidence, settings navigation never sends and second failure offers original',
    (tester) async {
      final nav = ShellNav();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: ProcessingJobsPanel(workspace: controller, nav: nav),
            ),
          ),
        ),
      );
      expect(find.text('重试整理一次'), findsOneWidget);
      expect(find.text('使用原文原声继续制课'), findsNothing);
      expect(find.text('继续原任务'), findsNothing);
      expect(find.text('文字服务：Declared provider'), findsOneWidget);
      expect(find.text('模型：declared-model'), findsOneWidget);
      expect(find.textContaining('发生时间：'), findsOneWidget);
      await tester.tap(find.text('更换文字服务'));
      expect(nav.current, ShellPageId.settings);
      expect(api.writes, isEmpty);
      api.row = failed(retried: true, evidence: false);
      await tester.runAsync(controller.refreshProcessing);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: ProcessingJobsPanel(workspace: controller, nav: nav),
            ),
          ),
        ),
      );
      expect(find.text('重试整理一次'), findsNothing);
      expect(find.text('使用原文原声继续制课'), findsOneWidget);
      expect(find.textContaining('发生时间：'), findsNothing);
      expect(find.textContaining('Declared provider'), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
      nav.dispose();
    },
  );
  testWidgets(
    'same-service grouping upgrade is explicit and uses the durable existing action',
    (tester) async {
      api.row = failed(retried: true);
      api.row['text_failure_decision']['cue_grouping_version'] = 1;
      api.cueVersion = 2;
      await controller.refreshProcessing();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: ProcessingJobsPanel(workspace: controller),
            ),
          ),
        ),
      );
      expect(find.text('采用新划句规则继续'), findsOneWidget);
      expect(api.writes, isEmpty);
      await tester.runAsync(() async {
        await tester.tap(find.text('采用新划句规则继续'));
        for (var wait = 0; (api.writes.isEmpty || controller.queueActionsInFlight.isNotEmpty) && wait < 100; wait++) {
          await Future<void>.delayed(const Duration(milliseconds: 10));
        }
      });
      await tester.pump();
      expect(api.writes.single.route, 'queue_resolve_text_failure');
      expect(api.writes.single.payload['action'], {
        'change_service': {'text_service_identity': 'text-A'},
      });
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );
  test(
    'same-service same-recipe remains blocked before control intent is made',
    () async {
      api.row = failed(retried: true);
      api.row['text_failure_decision']['cue_grouping_version'] = 2;
      api.cueVersion = 2;
      await controller.refreshProcessing();
      await controller.resolveTextFailure(api.row, 'change_service');
      expect(api.writes, isEmpty);
      expect(await outbox.pending(), isEmpty);
    },
  );
  Future<(PendingWrite, PendingWrite)> oldAdmission() async {
    final known = await outbox.begin('queue_audio', {
      'source_path': 'known.wav',
    }, receiptKind: WriteReceiptKind.queueAdmission);
    await outbox.recordAdmissionFailure(
      known,
      'speech.file_not_configured',
      'Known local admission rejection',
    );
    final unknown = await outbox.begin('queue_audio', {
      'source_path': 'unknown.wav',
    }, receiptKind: WriteReceiptKind.queueAdmission);
    await controller.refresh();
    return (known, unknown);
  }

  test('saved settings retire only known admission notices across cold reopen, not unknown requests', () async {
    final (known, unknown) = await oldAdmission();
    expect(controller.visiblePending, hasLength(2));
    await controller.saveSettings(
      {'profiles': <dynamic>[], 'routes': <String, dynamic>{}},
      {},
      {},
    );
    expect(
      controller.pending.map((r) => r.id),
      containsAll([known.id, unknown.id]),
    );
    expect(controller.visiblePending.map((r) => r.id), [unknown.id]);
    controller.dispose();
    controller = open();
    await controller.refresh();
    expect(controller.visiblePending.map((r) => r.id), [unknown.id]);
    expect(controller.pendingAdmissionNotices, isEmpty);
  });
  test('new accepted task retires known old notice without deleting its audit intent', () async {
    final (known, unknown) = await oldAdmission();
    await controller.retry(unknown);
    expect(controller.visiblePending, isEmpty);
    expect((await outbox.pending()).single.id, known.id);
    final diagnostic = (await outbox.admissionDiagnostics())[known.id]!;
    expect(diagnostic['resolved'], isTrue);
    expect(diagnostic['code'], 'speech.file_not_configured');
  });
  test(
    'retry after resolved rejection cannot hide a newly unknown request',
    () async {
      final (known, unknown) = await oldAdmission();
      await outbox.resolveAdmissionFailures();
      await controller.refresh();
      api.reject = true;
      await controller.retry(known);
      expect(
        controller.visiblePending.map((r) => r.id),
        containsAll([known.id, unknown.id]),
      );
      controller.dispose();
      controller = open();
      await controller.refresh();
      expect(
        controller.visiblePending.map((r) => r.id),
        containsAll([known.id, unknown.id]),
      );
    },
  );
  test('Native transport uses exact saved control UUID/time without beginning a direct operation', () async {
    final sent = <Map<String, dynamic>>[];
    final native = NativeWorkspaceApi(
      platformIsAndroid: false,
      beginNativeOperation: ({required requestId}) async {
        fail('Not a direct native operation');
      },
      readCommand: (command) async {
        sent.add(command);
        return {'record': {}, 'job': {}};
      },
    );
    final request = PendingWrite(id(90), 'queue_resolve_text_failure', {
      'request_id': id(1),
      'expected_revision': 7,
      'failed_task_id': 'failed-text-task',
      'action': {'retry_once': <String, dynamic>{}},
    }, 12345);
    await native.write(request);
    expect(sent.single, {
      'queue_resolve_text_failure': {
        ...request.payload,
        'control_request_id': request.id,
        'now_ms': 12345,
      },
    });
  });
  test('Android decision prepares declared native lifetime before the same public control command', () async {
    final calls = <String>[];
    final native = NativeWorkspaceApi(
      platformIsAndroid: true,
      beginNativeOperation: ({required requestId}) async {
        fail('Not direct native IO');
      },
      prepareNativeRuntime: () async {
        calls.add('foreground-ready');
      },
      readCommand: (command) async {
        calls.add(command.keys.single);
        if (command.containsKey('queue_get')) {
          return {
            'requires_native_runtime': true,
            'text_failure_decision': {'can_keep_original': true},
            'allowed_actions': <String>[],
          };
        }
        return {'record': {}, 'job': {}};
      },
    );
    await native.write(
      PendingWrite(id(91), 'queue_resolve_text_failure', {
        'request_id': id(1),
        'expected_revision': 8,
        'failed_task_id': 'next-failed-task',
        'action': {'keep_original': <String, dynamic>{}},
      }, 12346),
    );
    expect(calls, [
      'queue_get',
      'foreground-ready',
      'queue_resolve_text_failure',
    ]);
  });
  test('deleting parent clears its pending control intent through the existing outbox fence', () async {
    api.reject = true;
    await controller.resolveTextFailure(api.row, 'retry_once');
    final control = (await outbox.pending()).single;
    api.row = {
      ...api.row,
      'state': 'cancelled',
      'allowed_actions': ['delete'],
    };
    await controller.refreshProcessing();
    await controller.processingAction(api.row, 'delete');
    expect(await outbox.pending(), isEmpty);
    expect(await outbox.deletedTaskIds(), containsAll([id(1), control.id]));
    expect(controller.pending, isEmpty);
  });
}
