import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/pages/progress_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';
import 'package:linewise_app/src/workspace/queue_transport.dart';
import 'package:linewise_app/src/workspace/ui.dart';
import 'package:linewise_app/src/workspace/media_configuration_failure.dart';

import '../tool/processing_action_wait.dart';

Map<String, dynamic> job(
  String id, {
  String state = 'queued',
  List<String> actions = const ['cancel'],
}) => {
  'request_id': id,
  'operation': 'subtitle',
  'enqueue_seq': 1,
  'state': state,
  'stage': null,
  'revision': 7,
  'generation': 0,
  'cancel_requested': false,
  'created_at_ms': 1,
  'failure': null,
  'allowed_actions': actions,
};

class _Api implements WorkspaceApi {
  final writes = <PendingWrite>[];
  final queries = <Map<String, dynamic>>[];
  List<Map<String, dynamic>> jobs = [];
  Completer<void>? localGate, courseGate, actionGate, configureGate;
  Completer<void>? configureEntered, eventRead;
  bool rejectAction = false, rejectConfigure = false;
  Object? admissionFailure;
  int configurationCalls = 0;
  Future<dynamic> Function()? snapshot;
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    configurationCalls++;
    if (configureEntered?.isCompleted == false) configureEntered!.complete();
    await configureGate?.future;
    if (rejectConfigure) throw StateError('configuration not confirmed');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    if (isQueueSubmission(request.route)) {
      if (admissionFailure case final failure?) {
        throw failure;
      }
      final value = job(request.id);
      jobs = [...jobs, value];
      return {...value, 'result': null};
    }
    return {'material_id': 'legacy-result'};
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (command.containsKey('events_since')) {
      if (eventRead?.isCompleted == false) eventRead!.complete();
      return <dynamic>[];
    }
    if (command.containsKey('queue_snapshot')) {
      if (snapshot != null) return snapshot!();
      return {'jobs': jobs, 'queue_depth': jobs.length};
    }
    if (command.containsKey('queue_get')) {
      return {
        ...job(
          command['queue_get']['request_id'],
          state: 'completed',
          actions: [],
        ),
        'result': {'material_id': 'finished-course'},
      };
    }
    if (command.containsKey('queue_cancel') ||
        command.containsKey('queue_resume')) {
      await actionGate?.future;
      if (rejectAction) throw StateError('revision conflict');
      return {};
    }
    if (command.containsKey('learning_settings')) {
      await localGate?.future;
      return {'desired_retention': .9};
    }
    if (command.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    if (command.containsKey('course')) {
      await courseGate?.future;
      return {
        'material_id': command['course']['material_id'],
        'reading_only': true,
        'sentences': <dynamic>[],
      };
    }
    return <dynamic>[];
  }
}

void main() {
  late Directory root;
  late _Api api;
  late WorkspaceController controller;
  var ids = 0;
  setUp(() async {
    root = await Directory('build/test-processing-ui').create(recursive: true);
    root = await root.createTemp('case-');
    api = _Api();
    controller = WorkspaceController(
      api: api,
      root: root,
      queueProcessing: true,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'request-${ids++}',
      ),
    );
  });
  tearDown(() async {
    controller.dispose();
    await root.delete(recursive: true);
  });

  test('blocked configuration restores queue polling and cancel before App is available', () async {
    api.configureGate = Completer<void>();
    api.configureEntered = Completer<void>();
    api.eventRead = Completer<void>();
    api.jobs = [
      job('surviving-active', state: 'active'),
      job('paused-original', state: 'needs_manual', actions: ['resume']),
    ];
    var started = false;
    final opening = controller.start().then((_) {
      started = true;
    });
    await api.configureEntered!.future.timeout(const Duration(seconds: 1));
    expect(started, isFalse);
    expect(controller.ready, isTrue);
    expect(controller.processingJobs.first['request_id'], 'surviving-active');
    expect(controller.notice, contains('服务设置正在恢复'));
    await api.eventRead!.future.timeout(const Duration(seconds: 1));
    expect(
      api.queries.any((query) => query.containsKey('learning_settings')),
      isFalse,
    );
    await controller.processingAction(api.jobs.first, 'cancel');
    expect(
      api.queries.where((query) => query.containsKey('queue_cancel')).length,
      1,
    );
    await controller.processingAction(api.jobs.last, 'resume');
    await controller.importSubtitle('must-not-open.srt', 'en');
    await controller.saveSettings({'profiles': [], 'routes': {}}, {}, {});
    expect(
      api.configurationCalls,
      1,
    ); // No competing publication while restoring.
    expect(
      api.queries.where((query) => query.containsKey('queue_resume')),
      isEmpty,
    );
    expect(api.writes, isEmpty);
    expect(await controller.outbox.pending(), isEmpty);
    expect(await File('${root.path}/settings.json').exists(), isFalse);
    api.configureGate!.complete();
    await opening.timeout(const Duration(seconds: 1));
    expect(started, isTrue);
    await controller.processingAction(api.jobs.last, 'resume');
    expect(
      api.queries.where((query) => query.containsKey('queue_resume')).length,
      1,
    );
    await controller.importSubtitle('allowed-after-confirmation.srt', 'en');
    expect(api.writes.single.route, 'queue_import');
  });

  test('failed startup configuration keeps resume and new work blocked but cancel available', () async {
    api.rejectConfigure = true;
    api.jobs = [
      job('original', state: 'needs_manual', actions: ['cancel', 'resume']),
    ];
    await controller.start();
    expect(controller.ready, isTrue);
    expect(controller.processingJobs.single['request_id'], 'original');
    await controller.processingAction(api.jobs.single, 'resume');
    await controller.importAudio('must-not-open.wav', 'en');
    expect(api.writes, isEmpty);
    expect(
      api.queries.where((query) => query.containsKey('queue_resume')),
      isEmpty,
    );
    await controller.processingAction(api.jobs.single, 'cancel');
    expect(
      api.queries.where((query) => query.containsKey('queue_cancel')).length,
      1,
    );
    api.rejectConfigure = false;
    await controller.saveSettings({'profiles': [], 'routes': {}}, {}, {});
    await controller.processingAction(api.jobs.single, 'resume');
    expect(
      api.queries.where((query) => query.containsKey('queue_resume')).length,
      1,
    );
  });

  test('uncertain settings publication cannot bypass the guard through queue resume', () async {
    await controller.start();
    api.jobs = [
      job('original', state: 'awaiting_retry', actions: ['resume']),
    ];
    api.rejectConfigure = true; // New publication and its rollback both fail.
    await controller.saveSettings({'profiles': [], 'routes': {}}, {}, {});
    expect(controller.notice, contains('设置未能完整保存'));
    await controller.processingAction(api.jobs.single, 'resume');
    expect(
      api.queries.where((query) => query.containsKey('queue_resume')),
      isEmpty,
    );
    expect(controller.notice, contains('服务设置尚未确认'));
    expect(api.writes, isEmpty);
  });

  test('short-flow does not inspect stale failure before resume ACK', () async {
    api.actionGate = Completer<void>();
    final action = controller.processingAction(
      job('original', state: 'awaiting_retry', actions: ['resume']),
      'resume',
    );
    var acknowledged = false;
    final waiting = waitProcessingAction(controller, 'original').then((_) {
      acknowledged = true;
    });
    await Future<void>.delayed(const Duration(milliseconds: 30));
    expect(controller.queueActionsInFlight, contains('original'));
    expect(acknowledged, isFalse);
    api.actionGate!.complete();
    await action;
    await waiting;
    expect(acknowledged, isTrue);
    expect(api.queries.where((query) => query.containsKey('queue_resume')), [
      {
        'queue_resume': {'request_id': 'original', 'expected_revision': 7},
      },
    ]);
  });

  test('admission frees UI for second input and never switches the selected course', () async {
    controller.course = {'material_id': 'selected', 'sentences': <dynamic>[]};
    await controller.importSubtitle('first.srt', 'en');
    expect(controller.busy, false);
    expect(controller.lastSubmittedJobId, api.writes.first.id);
    expect(api.writes.first.receiptKind, WriteReceiptKind.queueAdmission);
    await controller.importSubtitle('second.txt', 'en');
    expect(api.writes.length, 2);
    expect(controller.processingJobs.length, 2);
    expect(controller.pending, isEmpty);
    await controller.prepare('zh');
    expect(api.writes.last.route, 'queue_prepare');
    expect(controller.materialId, 'selected');
    expect(api.queries.where((value) => value.containsKey('course')), isEmpty);
  });

  test('Windows audio admission preserves the selected course and durable identity', () async {
    controller.course = {'material_id': 'selected', 'sentences': <dynamic>[]};
    controller.preferences = {
      'whisper_executable': 'installed/whisper.exe',
      'whisper_model_dir': 'installed/models',
      'whisper_model': 'small',
      'ffmpeg_path': 'installed/ffmpeg.exe',
      'ffprobe_path': 'installed/ffprobe.exe',
    };
    await controller.importAudio('private/speech.mp4', 'en');
    final intent = api.writes.single;
    expect(intent.route, 'queue_audio');
    expect(intent.receiptKind, WriteReceiptKind.queueAdmission);
    expect(controller.lastSubmittedJobId, intent.id);
    expect(controller.materialId, 'selected');
    expect(controller.busy, false);
    expect(controller.pending, isEmpty);
    expect(api.queries.where((value) => value.containsKey('course')), isEmpty);
    final command = await processingCommand(intent);
    expect(command, {
      'audio_source': {
        'request': {
          'idempotency_key': intent.id,
          'source_path': 'private/speech.mp4',
          'language': 'en',
        },
        'config': {
          'executable': 'installed/whisper.exe',
          'ffmpeg': 'installed/ffmpeg.exe',
          'model_dir': 'installed/models',
          'model': 'small',
          'job_root': '${root.path}/speech',
          'ffprobe_path': 'installed/ffprobe.exe',
        },
      },
    });
  }, skip: !Platform.isWindows);

  for (final (code, tool) in [
    ('media.ffmpeg_not_configured', 'FFmpeg'),
    ('media.ffprobe_not_configured', 'FFprobe'),
  ]) {
    test(
      'shared $code rejection explains the missing tool without an accepted job',
      () async {
        api.admissionFailure = MediaConfigurationFailure.fromNativeMessage(
          code,
        )!;
        controller.course = {
          'material_id': 'selected',
          'sentences': <dynamic>[],
        };
        await controller.importAudio('private/input.mp4', 'en');
        expect(controller.notice, contains(tool));
        expect(controller.notice, contains('设置'));
        expect(controller.notice, contains('重新导入'));
        expect(controller.notice, isNot(contains('private')));
        expect(controller.busy, false);
        expect(controller.materialId, 'selected');
        expect(controller.processingJobs, isEmpty);
        expect(controller.lastSubmittedJobId, isNull);
        expect(api.writes, hasLength(1));
        expect(controller.pending.single.id, api.writes.single.id);
      },
    );
  }

  test(
    'lost audio ACK reads the original task before touching removed input',
    () async {
      final intent = PendingWrite(
        'same-audio-id',
        'queue_audio',
        {
          'source_path': '${root.path}/removed.mp4',
          'language': 'en',
          'whisper_config': {'model': 'small'},
        },
        42,
        receiptKind: WriteReceiptKind.queueAdmission,
      );
      final commands = <Map<String, dynamic>>[];
      final saved = job(intent.id, state: 'active');
      final reply = await submitProcessing(intent, (command) async {
        commands.add(command);
        return saved;
      });
      expect(identical(reply, saved), true);
      expect(commands, [
        {
          'queue_get': {'request_id': 'same-audio-id'},
        },
      ]);
      expect(await File('${root.path}/removed.mp4').exists(), false);
    },
  );

  test(
    'lost ACK queries the original ID before opening a removed source',
    () async {
      final request = PendingWrite(
        'original',
        'queue_import',
        {
          'source_path': '${root.path}/removed.srt',
          'format': 'srt',
          'language': 'en',
        },
        123,
        receiptKind: WriteReceiptKind.queueAdmission,
      );
      final calls = <Map<String, dynamic>>[];
      final response = await submitProcessing(request, (command) async {
        calls.add(command);
        return job('original');
      });
      expect(response['request_id'], 'original');
      expect(calls, [
        {
          'queue_get': {'request_id': 'original'},
        },
      ]);
    },
  );

  test('subtitle bytes and TXT/prepare transport preserve UUID and explicit configuration', () async {
    final source = await File('${root.path}/source.srt').writeAsString('原文😀');
    final request = PendingWrite('original', 'queue_import', {
      'source_path': source.path,
      'format': 'srt',
      'language': 'zh',
    }, 123);
    final calls = <Map<String, dynamic>>[];
    await submitProcessing(request, (command) async {
      calls.add(command);
      return command.containsKey('queue_get') ? null : job('original');
    });
    final submitted = calls.last['queue_submit'] as Map;
    expect(submitted['now_ms'], 123);
    final subtitle = submitted['command']['subtitle']['request'] as Map;
    expect(subtitle['idempotency_key'], 'original');
    expect(utf8.decode((subtitle['source'] as List).cast<int>()), '原文😀');
    final config = {'model_path': 'explicit-model'};
    final text = await processingCommand(
      PendingWrite('txt-id', 'queue_import', {
        'format': 'txt',
        'source_path': 'original.txt',
        'language': 'en',
        'alignment_config': config,
      }, 1),
    );
    expect(text['text_file']['config'], config);
    expect(text['text_file']['request']['idempotency_key'], 'txt-id');
    final prepare = await processingCommand(
      PendingWrite('prepare-id', 'queue_prepare', {
        'material_id': 'current',
        'target_language': 'zh',
      }, 1),
    );
    expect(prepare['prepare']['request']['request_id'], 'prepare-id');
  });

  test(
    'legacy intent without receipt kind keeps business-result semantics',
    () async {
      final raw = {
        'id': 'old-id',
        'route': 'import',
        'payload': {'source_path': 'original.srt'},
        'created_at': 1,
      };
      await controller.outbox.directory.create(recursive: true);
      await File('${controller.outbox.directory.path}/old-id.json')
          .writeAsString(jsonEncode(raw));
      final original = (await controller.outbox.pending()).single;
      expect(original.receiptKind, WriteReceiptKind.businessResult);
      await controller.retry(original);
      expect(api.writes.single.route, 'import');
      expect(controller.materialId, 'legacy-result');
      expect(controller.lastSubmittedJobId, isNull);
    },
  );

  test('queue control bypasses blocked App reads, keeps CAS and never retries a conflict', () async {
    api.courseGate = Completer<void>();
    final opening = controller.openProcessingResult('finished');
    await Future<void>.delayed(Duration.zero);
    expect(controller.busy, true);
    await controller.processingAction(job('only-this-job'), 'cancel');
    expect(
      api.queries.where((value) => value.containsKey('queue_cancel')).single,
      {
        'queue_cancel': {'request_id': 'only-this-job', 'expected_revision': 7},
      },
    );
    api.courseGate!.complete();
    await opening;
    api.rejectAction = true;
    await controller.processingAction(
      job('same-id', actions: ['resume']),
      'resume',
    );
    expect(
      api.queries.where((value) => value.containsKey('queue_resume')).length,
      1,
    );
    expect(controller.notice, contains('原任务编号保留'));
    expect(api.writes, isEmpty);
  });

  test(
    'startup exposes restored queue while local App reads are still blocked',
    () async {
      api.localGate = Completer<void>();
      api.jobs = [job('restored-active', state: 'active')];
      await controller.start().timeout(const Duration(seconds: 1));
      expect(controller.ready, true);
      expect(controller.processingJobs.single['request_id'], 'restored-active');
      api.localGate!.complete();
      await controller.refresh();
    },
  );

  test(
    'late queue snapshot cannot overwrite a newer cancellation projection',
    () async {
      final old = Completer<dynamic>();
      var calls = 0;
      api.snapshot = () async {
        if (calls++ == 0) return old.future;
        return {
          'jobs': [job('same-id', state: 'cancelled', actions: [])],
          'queue_depth': 0,
        };
      };
      final delayed = controller.refreshProcessing();
      await Future<void>.delayed(Duration.zero);
      await controller.refreshProcessing();
      old.complete({
        'jobs': [job('same-id', state: 'queued')],
        'queue_depth': 1,
      });
      await delayed;
      expect(controller.processingJobs.single['state'], 'cancelled');
      expect(controller.queueDepth, 0);
    },
  );

  testWidgets('UI follows allowed_actions, not a second permission table', (
    tester,
  ) async {
    controller.processingJobs = [
      job('shared-permission', state: 'active', actions: ['resume']),
    ];
    controller.busy = true;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(body: ProcessingJobsPanel(workspace: controller)),
      ),
    );
    expect(find.text('停止此任务'), findsNothing);
    await tester.tap(find.text('继续原任务'));
    await tester.pump();
    expect(
      api.queries.where((value) => value.containsKey('queue_resume')).single,
      {
        'queue_resume': {
          'request_id': 'shared-permission',
          'expected_revision': 7,
        },
      },
    );
    controller.busy = false;
  });

  testWidgets(
    'queue page shows each persisted job stage without unrelated session percentages',
    (tester) async {
      final bridge = BridgeController();
      controller.processingJobs = [
        {
          ...job('audio', state: 'active'),
          'stage': 'asr',
          'operation': 'audio_source',
        },
        {...job('prepare', state: 'interrupted'), 'stage': 'rewrite'},
        job('not-started'),
      ];
      controller.events.addAll([
        {
          'seq': 1,
          'event': {
            'kind': 'task_stage_changed',
            'stage': 'translate',
            'percent': 99,
          },
        },
      ]);
      await tester.pumpWidget(
        MaterialApp(
          home: WorkspaceScope(
            notifier: controller,
            child: ProgressPage(bridge: bridge),
          ),
        ),
      );
      expect(find.text('工序：识别语音'), findsOneWidget);
      expect(find.text('工序：整理文稿'), findsOneWidget);
      expect(find.text('尚无工序记录'), findsOneWidget);
      expect(find.text('翻译 · 99%'), findsNothing);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
    },
  );

  testWidgets(
    'ASR failure uses neutral engine guidance and actual HTTP or WS fields',
    (tester) async {
      final bridge = BridgeController();
      final scenarios = [
        (
          details: <String, dynamic>{
            'http_status': 429,
            'vendor_code': 'quota_exceeded',
            'message': 'Original account quota reason',
            'request_id': 'original-request-42',
          },
          title: 'HTTP 429 · quota_exceeded',
        ),
        (
          details: <String, dynamic>{
            'ws_message_type': '15',
            'vendor_code': '45000010',
            'message': 'Original WS reason',
          },
          title: 'WS 消息：15 · 45000010',
        ),
      ];
      for (final scenario in scenarios) {
        controller.processingJobs = [
          {
            ...job('asr-failure', state: 'needs_manual', actions: ['resume']),
            'operation': 'audio_source',
            'stage': 'asr',
            'failure': {
              'kind': 'manual',
              'code': 'processing_requires_review',
              'details': scenario.details,
            },
          },
        ];
        await tester.pumpWidget(
          MaterialApp(
            home: WorkspaceScope(
              notifier: controller,
              child: ProgressPage(bridge: bridge),
            ),
          ),
        );
        expect(find.text('任务 1 · 语音识别'), findsOneWidget);
        expect(find.textContaining('请检查音频、识别服务或本地引擎配置'), findsOneWidget);
        expect(find.textContaining('本地语音识别'), findsNothing);
        expect(find.text(scenario.title), findsOneWidget);
        expect(
          find.text(scenario.details['message'] as String),
          findsOneWidget,
        );
        if (scenario.details.containsKey('request_id')) {
          expect(find.text('服务请求编号：original-request-42'), findsOneWidget);
        } else {
          expect(find.textContaining('HTTP'), findsNothing);
          expect(find.textContaining('服务请求编号'), findsNothing);
        }
        expect(api.writes, isEmpty);
        expect(
          api.queries,
          isEmpty,
        ); // Presentation cannot resubmit or query by itself.
        await tester.pumpWidget(const SizedBox.shrink());
      }
      bridge.dispose();
    },
  );
}
