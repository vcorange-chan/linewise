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
  bool rejectRuntimePaths = false;
  Map<String, dynamic> runtimePaths = {};
  String? renamedJobMaterial;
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
    if (command.containsKey('runtime_paths')) {
      if (rejectRuntimePaths) {
        throw StateError('controlled runtime metadata unavailable');
      }
      return runtimePaths;
    }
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
        command.containsKey('queue_resume') ||
        command.containsKey('queue_delete') ||
        command.containsKey('queue_rename') ||
        command.containsKey('rename_course')) {
      await actionGate?.future;
      if (rejectAction) throw StateError('revision conflict');
      if (command['queue_delete'] case final Map request) {
        jobs = jobs
            .where((job) => job['request_id'] != request['request_id'])
            .toList();
        return {'request_id': request['request_id'], 'hidden': true};
      }
      if (command['queue_rename'] case final Map request) {
        final name = (request['display_name'] as String).trim();
        jobs = [
          for (final job in jobs)
            if (job['request_id'] == request['request_id'])
              {...job, 'display_name': name}
            else
              job,
        ];
        return {
          'request_id': request['request_id'],
          'display_name': name,
          'hidden': false,
          'material_id': renamedJobMaterial,
        };
      }
      if (command['rename_course'] case final Map request) {
        return {
          'material_id': request['material_id'],
          'display_name': (request['display_name'] as String).trim(),
        };
      }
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
    if (command.containsKey('playback')) {
      return {
        'material_id': command['playback']['material_id'],
        'playing': false,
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
  test(
    'stopped runtime notice is shown and clears without redispatch',
    () async {
      api.jobs = [job('blocked', state: 'needs_manual', actions: [])];
      api.snapshot = () async => {
        'jobs': api.jobs,
        'queue_depth': 0,
        'runtime_notice': '处理引擎已停止，原任务保留；请关闭并重新打开应用。',
      };
      await controller.refreshProcessing();
      expect(controller.queueNotice, '处理引擎已停止，原任务保留；请关闭并重新打开应用。');
      expect(controller.processingJobs.single['allowed_actions'], isEmpty);
      await controller.refreshProcessing();
      expect(controller.queueNotice, isNotNull);
      api.snapshot = () async => {
        'jobs': api.jobs,
        'queue_depth': 0,
        'runtime_notice': null,
      };
      await controller.refreshProcessing();
      expect(controller.queueNotice, isNull);
      expect(api.writes, isEmpty);
    },
  );
  testWidgets(
    'runtime diagnostic is displayed unchanged and retained after a failed snapshot',
    (tester) async {
      const notice = '处理引擎已停止，原任务保留；请关闭并重新打开应用。';
      const message = '保存队列结果失败。';
      const code = 'runtime.fixture_future_code';
      api.jobs = [
        job('blocked', state: 'active', actions: ['cancel']),
      ];
      api.snapshot = () async => {
        'jobs': api.jobs,
        'queue_depth': 0,
        'runtime_notice': notice,
        'runtime_failure': {'code': code, 'message': message},
      };
      await tester.runAsync(controller.refreshProcessing);
      final bridge = BridgeController();
      await tester.pumpWidget(
        MaterialApp(
          home: WorkspaceScope(
            notifier: controller,
            child: ProgressPage(bridge: bridge),
          ),
        ),
      );
      expect(find.text('$notice\n$message\n诊断码：$code'), findsOneWidget);
      expect(controller.runtimeFailureNotice, '$message\n诊断码：$code');
      expect(controller.processingJobs.single['allowed_actions'], ['cancel']);
      api.snapshot = () => Future.error(StateError('private SQL/path/key'));
      await tester.runAsync(controller.refreshProcessing);
      await tester.pump();
      expect(controller.queueNotice, contains('$message\n诊断码：$code'));
      expect(controller.runtimeFailureNotice, '$message\n诊断码：$code');
      expect(controller.queueNotice, isNot(contains('private SQL/path/key')));
      expect(api.writes, isEmpty);
      await tester.pumpWidget(const SizedBox());
      bridge.dispose();
    },
  );
  for (final includeNull in [true, false]) {
    test(
      'successful snapshot clears old runtime diagnostic with ${includeNull ? 'null' : 'missing'} field',
      () async {
        api.snapshot = () async => {
          'jobs': <dynamic>[],
          'queue_depth': 0,
          'runtime_notice': '原任务保留。',
          'runtime_failure': {
            'code': 'runtime.fixture_future_code',
            'message': '保存队列结果失败。',
          },
        };
        await controller.refreshProcessing();
        expect(controller.queueNotice, contains('runtime.fixture_future_code'));
        api.snapshot = () async => {
          'jobs': <dynamic>[],
          'queue_depth': 0,
          'runtime_notice': '原任务保留。',
          if (includeNull) 'runtime_failure': null,
        };
        await controller.refreshProcessing();
        expect(controller.queueNotice, '原任务保留。');
        expect(controller.runtimeFailureNotice, isNull);
        expect(api.writes, isEmpty);
      },
    );
  }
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
    final parentPath = await Directory('build/test-processing-ui')
        .resolveSymbolicLinks();
    final targetPath = await root.resolveSymbolicLinks();
    if (!targetPath.startsWith('$parentPath${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped its own parent');
    }
    await root.delete(recursive: true);
  });

  test(
    'queue blocker follows shared snapshot and clears without a write',
    () async {
      final blocker = <String, dynamic>{
        'request_id': 'old',
        'enqueue_seq': 5,
        'display_name': '旧课程.mp4',
        'state': 'needs_manual',
      };
      api.snapshot = () async => {
        'jobs': <dynamic>[],
        'queue_depth': 1,
        'blocked_by': blocker,
      };
      await controller.refreshProcessing();
      expect(controller.queueBlocker, blocker);
      api.snapshot = () async => {'jobs': <dynamic>[], 'queue_depth': 0};
      await controller.refreshProcessing();
      expect(controller.queueBlocker, isNull);
      expect(api.writes, isEmpty);
      expect(
        api.queries.every((value) => value.containsKey('queue_snapshot')),
        isTrue,
      );
    },
  );

  testWidgets(
    'old provider failure belongs to its own card, not the queued video',
    (tester) async {
      tester.view.physicalSize = const Size(320, 900);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final bridge = BridgeController();
      controller.processingJobs = [
        {
          ...job('old-error', state: 'cancelled', actions: []),
          'enqueue_seq': 1,
          'failure': {
            'kind': 'manual',
            'code': 'processing_requires_review',
            'details': {
              'ws_message_type': '15',
              'vendor_code': '45000081',
              'message': 'Old audio packet timeout',
              'request_id': 'old-service-id',
            },
          },
        },
        {...job('old', state: 'needs_manual', actions: []), 'enqueue_seq': 5},
        {...job('new-video', actions: []), 'enqueue_seq': 6},
      ];
      controller.queueBlocker = {
        'request_id': 'old',
        'enqueue_seq': 5,
        'display_name': '一份名称很长但必须完整显示的旧课程.mp4',
        'state': 'needs_manual',
      };
      controller.queueDepth = 1;
      await tester.pumpWidget(
        MaterialApp(
          home: WorkspaceScope(
            notifier: controller,
            child: ProgressPage(bridge: bridge),
          ),
        ),
      );
      expect(find.textContaining('后续任务尚未开始'), findsOneWidget);
      expect(
        find.textContaining('「一份名称很长但必须完整显示的旧课程.mp4」需要处理'),
        findsOneWidget,
      );
      expect(find.textContaining(RegExp(r'任务 [156]')), findsNothing);
      final evidence = find.byKey(const ValueKey('provider-failure-old-error'));
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('processing-old-error')),
          matching: evidence,
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('processing-new-video')),
          matching: evidence,
        ),
        findsNothing,
      );
      expect(find.text('WS 消息：15 · 45000081'), findsOneWidget);
      expect(find.text('Old audio packet timeout'), findsOneWidget);
      expect(find.text('服务请求编号：old-service-id'), findsOneWidget);
      expect(tester.takeException(), isNull);
      expect(api.writes, isEmpty);
      expect(api.queries, isEmpty);
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
    },
  );

  testWidgets(
    'a retained course with failed local media does not suggest another service request',
    (tester) async {
      controller.processingJobs = [
        {
          ...job('media-tail', state: 'needs_manual', actions: ['resume']),
          'stage': 'translate',
          'failure': {'kind': 'manual', 'code': 'media.preparation_failed'},
        },
      ];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: ProcessingJobsPanel(workspace: controller)),
        ),
      );
      expect(find.textContaining('文稿已保存，但音频准备失败'), findsOneWidget);
      expect(find.textContaining('无需重新识别或整理'), findsOneWidget);
      expect(find.textContaining('核对服务设置'), findsNothing);
      expect(find.text('继续原任务'), findsOneWidget);
      expect(api.writes, isEmpty);
      expect(api.queries, isEmpty);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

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
    await controller.importSubtitle('first.srt', 'en', displayName: '原视频.mp4');
    expect(controller.busy, false);
    expect(controller.lastSubmittedJobId, api.writes.first.id);
    expect(api.writes.first.receiptKind, WriteReceiptKind.queueAdmission);
    expect(api.writes.first.displayName, '原视频.mp4');
    expect(api.writes.first.payload.containsKey('display_name'), isFalse);
    await controller.importSubtitle('second.txt', 'en');
    expect(api.writes.length, 2);
    expect(controller.processingJobs.length, 2);
    expect(controller.pending, isEmpty);
    await controller.prepare('zh');
    expect(api.writes.last.route, 'queue_prepare');
    expect(
      api.writes.last.payload['translation_recipe'],
      'neighbor_context_v1',
    );
    expect(controller.materialId, 'selected');
    expect(api.queries.where((value) => value.containsKey('course')), isEmpty);
  });

  test('Windows audio admission preserves the selected course and durable identity', () async {
    controller.course = {'material_id': 'selected', 'sentences': <dynamic>[]};
    controller.preferences = {
      'whisper_executable': 'old/python-whisper.exe',
      'whisper_model_dir': 'old/models',
      'whisper_model': 'old-small',
      'local_whisper_model_path': 'installed/models/ggml-small.bin',
    };
    controller.runtimePaths = {
      'whisper_executable': 'installed/linewise-whisper-worker.exe',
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
          'sentence_policy': 'sentence_first_v1',
        },
        'config': {
          'runtime': 'whisper_cpp_v1',
          'executable': 'installed/linewise-whisper-worker.exe',
          'ffmpeg': 'installed/ffmpeg.exe',
          'model_dir': File('installed/models/ggml-small.bin').parent.path,
          'model': 'ggml-small.bin',
          'job_root': '${root.path}/speech',
          'ffprobe_path': 'installed/ffprobe.exe',
        },
      },
    });
    expect(controller.preferences['whisper_model'], 'old-small');
  }, skip: !Platform.isWindows);

  test(
    'audio automatic preparation choice is frozen in the admission intent',
    () async {
      for (final target in ['zh', 'en']) {
        await controller.importAudio(
          'private/$target.mp4',
          'en',
          preparationTargetLanguage: target,
        );
        final intent = api.writes.last;
        final expected = {
          'target_language': target,
          'translation_recipe': 'neighbor_context_v1',
          'batch_review': {'mode': 'disabled'},
        };
        expect(intent.payload['preparation'], expected);
        expect(
          (await processingCommand(
            intent,
          ))['audio_source']['request']['preparation'],
          expected,
        );
        expect(
          (intent.payload['whisper_config'] as Map).containsKey('preparation'),
          false,
        );
      }
    },
    skip: !Platform.isWindows,
  );

  test('new sentence policy is frozen before send and old pending bytes stay legacy', () async {
    api.admissionFailure = StateError('controlled intake unavailable');
    await controller.importAudio('private/new-policy.mp4', 'en');
    final pending = (await controller.outbox.pending()).single;
    expect(pending.payload['sentence_policy'], 'sentence_first_v1');
    final restored = (await RequestOutbox(
      controller.outbox.directory,
      newId: () => throw StateError('reopen cannot allocate a UUID'),
    ).pending()).single;
    expect(restored.payload['sentence_policy'], 'sentence_first_v1');
    api.admissionFailure = null;
    controller.serviceConfig['routes'] = {'verify_equivalence': 'new-reviewer'};
    await controller.retry(restored);
    expect(api.writes.last.payload['sentence_policy'], 'sentence_first_v1');
    expect(
      (await processingCommand(
        restored,
      ))['audio_source']['request']['sentence_policy'],
      'sentence_first_v1',
    );
    final oldPayload = Map<String, dynamic>.from(restored.payload)
      ..remove('sentence_policy');
    final old = PendingWrite(
      restored.id,
      restored.route,
      oldPayload,
      restored.createdAt,
    );
    expect(
      (await processingCommand(
        old,
      ))['audio_source']['request'].containsKey('sentence_policy'),
      isFalse,
    );
  }, skip: !Platform.isWindows);

  test('new sentence policy is language independent and pure offline keeps its original mode', () async {
    await controller.importAudio('private/chinese.mp4', 'zh');
    expect(api.writes.last.payload['sentence_policy'], 'sentence_first_v1');
    controller.serviceConfig['speech'] = {
      'routes': {
        'file_asr': {'kind': 'local_whisper'},
      },
    };
    controller.preferences = {'windows_gpu_offline_v1': true};
    await controller.importAudio('private/offline.mp4', 'en');
    expect(controller.windowsGpuOfflineSelected, isTrue);
    expect(api.writes.last.payload.containsKey('sentence_policy'), isFalse);
  }, skip: !Platform.isWindows);

  test('new audio and Prepare freeze optional reviewer and retries never reinterpret settings', () async {
    controller.serviceConfig = {
      'profiles': <dynamic>[],
      'routes': {'verify_equivalence': 'reviewer'},
    };
    api.admissionFailure = StateError('controlled intake unavailable');
    await controller.importAudio(
      'private/review.mp4',
      'en',
      preparationTargetLanguage: 'zh',
    );
    final frozen = (await controller.outbox.pending()).single;
    expect(frozen.payload['preparation']['batch_review'], {
      'mode': 'configured',
      'thinking_recipe': 'enabled_v1',
    });
    controller.serviceConfig['routes'] = <String, dynamic>{};
    api.admissionFailure = null;
    await controller.retry(frozen);
    expect(api.writes.last.payload['preparation']['batch_review'], {
      'mode': 'configured',
      'thinking_recipe': 'enabled_v1',
    });
    controller.course = {'material_id': 'selected', 'sentences': <dynamic>[]};
    await controller.prepare('zh');
    expect(api.writes.last.payload['batch_review'], {'mode': 'disabled'});
    controller.serviceConfig['routes'] = {'verify_equivalence': 'reviewer'};
    await controller.prepare('zh');
    expect(api.writes.last.payload['batch_review'], {
      'mode': 'configured',
      'thinking_recipe': 'enabled_v1',
    });
    final converted = await processingCommand(api.writes.last);
    expect(
      converted['prepare']['request']['batch_review'],
      api.writes.last.payload['batch_review'],
    );
  }, skip: !Platform.isWindows);

  test('review without a target checks source only while pure offline ignores global reviewer', () async {
    controller.serviceConfig = {
      'profiles': <dynamic>[],
      'routes': {'verify_equivalence': 'reviewer'},
      'speech': {
        'routes': {
          'file_asr': {'kind': 'local_whisper'},
        },
      },
    };
    controller.preferences = {
      'windows_gpu_offline_v1': true,
      'windows_local_text_services_v1': true,
    };
    await controller.importAudio('private/source-only.mp4', 'en');
    expect(api.writes.last.payload['preparation'], {
      'target_language': '',
      'translation_recipe': 'neighbor_context_v1',
      'batch_review': {'mode': 'configured', 'thinking_recipe': 'enabled_v1'},
    });
    controller.preferences = {'windows_gpu_offline_v1': true};
    await controller.importAudio('private/offline.mp4', 'en');
    expect(api.writes.last.payload.containsKey('preparation'), isFalse);
  }, skip: !Platform.isWindows);

  test('audio admission retry after reopening keeps the original preparation language', () async {
    api.admissionFailure = StateError('controlled unavailable intake');
    await controller.importAudio(
      'private/original.mp4',
      'en',
      preparationTargetLanguage: 'zh',
    );
    final original = (await controller.outbox.pending()).single;
    final reopened = RequestOutbox(
      controller.outbox.directory,
      newId: () => throw StateError('Retry cannot allocate a new request'),
    );
    final saved = (await reopened.pending()).single;
    expect(saved.id, original.id);
    api.admissionFailure = null;
    await controller.retry(saved);
    final retried = api.writes.last;
    expect(retried.id, original.id);
    expect(retried.payload['preparation'], {
      'target_language': 'zh',
      'translation_recipe': 'neighbor_context_v1',
      'batch_review': {'mode': 'disabled'},
    });
    expect(
      (await processingCommand(
        retried,
      ))['audio_source']['request']['preparation'],
      retried.payload['preparation'],
    );
  }, skip: !Platform.isWindows);

  for (final selection in [
    (name: 'unconfigured', route: null, confirmed: true, offline: false),
    (
      name: 'legacy local',
      route: 'local_whisper',
      confirmed: false,
      offline: false,
    ),
    (
      name: 'confirmed local',
      route: 'local_whisper',
      confirmed: true,
      offline: true,
    ),
    (name: 'cloud', route: 'cloud', confirmed: true, offline: false),
  ]) {
    test(
      'Windows audio ${selection.name} keeps explicit runtime routing',
      () async {
        controller.preferences = {
          'windows_gpu_offline_v1': selection.confirmed,
          'local_whisper_model_path': 'installed/models/ggml-base.bin',
          'local_alignment_model_path': 'installed/models/english.onnx',
        };
        if (selection.route != null) {
          controller.serviceConfig['speech'] = {
            'routes': {
              'file_asr': {
                'kind': selection.route,
                if (selection.route == 'cloud') 'profile_id': 'cloud-file',
              },
            },
          };
        }
        await controller.importAudio('natural.wav', 'en');
        expect(controller.windowsGpuOfflineSelected, selection.offline);
        final intent = api.writes.single;
        expect(
          intent.payload['whisper_config']['runtime'],
          selection.offline ? 'whisper_cpp_cuda_offline_v1' : 'whisper_cpp_v1',
        );
        final command = await processingCommand(intent);
        expect(
          command['audio_source']['config']['runtime'],
          intent.payload['whisper_config']['runtime'],
        );
        expect(command['audio_source']['request']['language'], 'en');
        final config = command['audio_source']['config'] as Map;
        if (selection.offline) {
          expect(config['offline_alignment'], {
            'model_path': 'installed/models/english.onnx',
            'job_root': '${root.path}/offline-alignment',
          });
        } else {
          expect(
            config.containsKey('offline_alignment'),
            isFalse,
            reason: 'A saved CTC model must not alter cloud or legacy jobs.',
          );
        }
        expect(intent.payload.containsKey('native_alignment_config'), isFalse);
        await controller.openProcessingResult(intent.id);
        expect(api.writes, hasLength(1));
        expect(
          api.writes.where((write) => write.route == 'queue_prepare'),
          isEmpty,
          reason: 'Opening an offline result cannot request translation.',
        );
      },
      skip: !Platform.isWindows,
    );
  }

  testWidgets(
    'actual local configuration rejection remains visible beside its pending request',
    (tester) async {
      api.admissionFailure = MediaConfigurationFailure.fromNativeMessage(
        'invalid local speech configuration\n\nStack backtrace:\nprivate/model/path',
      );
      await tester.runAsync(
        () => controller.importAudio('private/input.mp4', 'en'),
      );
      final request = controller.pending.single;
      expect(
        controller.pendingAdmissionNotices[request.id],
        contains('Whisper .bin'),
      );
      expect(controller.notice, contains('Whisper .bin'));
      expect(controller.processingJobs, isEmpty);
      expect(controller.lastSubmittedJobId, isNull);
      final original = jsonEncode(request.toJson());
      final bridge = BridgeController();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: controller,
              child: ProgressPage(bridge: bridge),
            ),
          ),
        ),
      );
      expect(find.text('语音识别 · 入队未完成'), findsOneWidget);
      final reason = find.byKey(
        ValueKey('pending-admission-failure-${request.id}'),
      );
      expect(reason, findsOneWidget);
      expect(tester.widget<Text>(reason).data, contains('Whisper .bin'));
      expect(find.textContaining('private/model/path'), findsNothing);
      expect(api.writes, hasLength(1));
      expect(jsonEncode(controller.pending.single.toJson()), original);
      await tester.pumpWidget(const SizedBox());
      bridge.dispose();
    },
  );

  test('an unknown acknowledgement never becomes a known local rejection or loses its intent', () async {
    api.admissionFailure = StateError(
      'invalid local speech configuration in unrelated unknown response',
    );
    await controller.importAudio('private/input.mp4', 'en');
    expect(controller.pending, hasLength(1));
    expect(controller.pendingAdmissionNotices, isEmpty);
    expect(controller.notice, isNot(contains('Whisper .bin')));
    expect(controller.notice, contains('原编号'));
    expect(api.writes, hasLength(1));
    expect(controller.processingJobs, isEmpty);
  });
  test('missing offline model preserves explicit choice and directs settings without fallback', () async {
    controller.preferences = {'windows_gpu_offline_v1': true};
    controller.serviceConfig['speech'] = {
      'routes': {
        'file_asr': {'kind': 'local_whisper'},
      },
    };
    api.admissionFailure = MediaConfigurationFailure.fromNativeMessage(
      'speech.file_not_configured',
    );
    await controller.importAudio('natural.wav', 'en');
    expect(api.writes, hasLength(1));
    expect(
      api.writes.single.payload['whisper_config']['runtime'],
      'whisper_cpp_cuda_offline_v1',
    );
    expect(api.writes.single.payload['whisper_config']['model'], '');
    expect(
      api.writes.single.payload['whisper_config'].containsKey(
        'offline_alignment',
      ),
      isFalse,
    );
    expect(controller.notice, contains('设置'));
    expect(controller.preferences['windows_gpu_offline_v1'], isTrue);
    expect(controller.pending, hasLength(1));
    expect(
      api.writes.where((write) => write.route == 'queue_prepare'),
      isEmpty,
    );
  }, skip: !Platform.isWindows);

  test('runtime defaults are read once after settings without overwriting explicit preferences', () async {
    await File('${root.path}/settings.json').writeAsString(
      jsonEncode({
        'services': {'profiles': [], 'routes': {}},
        'preferences': {
          'ffmpeg_path': 'user/ffmpeg.exe',
          'whisper_model': 'old-pt',
        },
      }),
    );
    api.runtimePaths = {
      'ffmpeg_path': 'user/ffmpeg.exe',
      'ffprobe_path': 'installed/ffprobe.exe',
      'whisper_executable': 'installed/worker.exe',
    };
    await controller.start();
    expect(controller.runtimePaths, api.runtimePaths);
    expect(controller.preferences, {
      'ffmpeg_path': 'user/ffmpeg.exe',
      'whisper_model': 'old-pt',
    });
    await controller.reloadServiceSettings();
    await controller.importAudio('new.wav', 'en');
    expect(
      api.queries.where((query) => query.containsKey('runtime_paths')).single,
      {
        'runtime_paths': {
          'ffmpeg_path': 'user/ffmpeg.exe',
          'ffprobe_path': null,
        },
      },
    );
  }, skip: !Platform.isWindows);

  test('runtime metadata failure does not disable service configuration or reading imports', () async {
    api.rejectRuntimePaths = true;
    await controller.start();
    expect(controller.runtimePaths, isEmpty);
    expect(controller.runtimePathsNotice, contains('本地运行组件'));
    await controller.importSubtitle('reading.txt', 'en');
    expect(api.writes, hasLength(1));
    expect(
      (await processingCommand(api.writes.single))['text_file']['config'],
      isNull,
    );
    expect(api.configurationCalls, 1);
  }, skip: !Platform.isWindows);

  test(
    'new native TXT config does not reuse old Python model preferences',
    () async {
      controller.preferences = {
        'alignment_python': 'legacy/python.exe',
        'alignment_model_path': 'legacy/model.pth',
        'local_alignment_model_path': 'private/alignment.onnx',
        'local_acoustic_model_path': 'private/silero.onnx',
      };
      controller.runtimePaths = {
        'ffmpeg_path': 'installed/ffmpeg.exe',
        'ffprobe_path': 'installed/ffprobe.exe',
      };
      await controller.importSubtitle('new.txt', 'en', audioPath: 'audio.wav');
      final config = (await processingCommand(
        api.writes.single,
      ))['native_text_file']['config'];
      expect(config, {
        'model_path': 'private/alignment.onnx',
        'job_root': '${root.path}/alignment',
        'acoustic': {'model_path': 'private/silero.onnx'},
        'decode': {
          'ffmpeg': 'installed/ffmpeg.exe',
          'ffprobe': 'installed/ffprobe.exe',
          'job_root': '${root.path}/alignment-decode',
        },
      });
      await controller.importSubtitle('no-audio.txt', 'en');
      expect(
        (await processingCommand(api.writes.last))['text_file']['config'],
        isNull,
      );
      controller.preferences.remove('local_alignment_model_path');
      await controller.importSubtitle(
        'no-native-model.txt',
        'en',
        audioPath: 'audio.wav',
      );
      expect(
        (await processingCommand(api.writes.last))['text_file']['config'],
        isNull,
      );
      expect(
        controller.preferences['alignment_model_path'],
        'legacy/model.pth',
      );
    },
    skip: !Platform.isWindows,
  );

  test('explicit offline TXT keeps local configuration even without audio or a model', () async {
    controller.preferences = {
      'alignment_python': 'legacy/python.exe',
      'alignment_model_path': 'legacy/model.pth',
      'local_alignment_model_path': 'private/english.onnx',
    };
    controller.runtimePaths = {
      'ffmpeg_path': 'installed/ffmpeg.exe',
      'ffprobe_path': 'installed/ffprobe.exe',
    };
    for (final (path, audio) in [
      ('with-model.txt', 'course.wav'),
      ('reading-only.txt', null),
      ('without-model.txt', 'course.wav'),
    ]) {
      if (path == 'without-model.txt') {
        controller.preferences.remove('local_alignment_model_path');
      }
      await controller.importSubtitle(
        path,
        'en',
        audioPath: audio,
        displayName: 'Local lesson',
        textProcessing: offlineEnglishTextProcessing,
      );
      final intent = api.writes.last;
      expect(intent.payload['text_processing'], offlineEnglishTextProcessing);
      expect(intent.payload['audio_path'], audio);
      final command = await processingCommand(intent);
      expect(command.keys, ['offline_native_text_file']);
      final body = command['offline_native_text_file'] as Map;
      expect(body['request'], {
        'idempotency_key': intent.id,
        'source_path': path,
        'language': 'en',
        'audio_path': audio,
      });
      expect(body['config'], {
        'model_path': path == 'without-model.txt' ? '' : 'private/english.onnx',
        'job_root': '${root.path}/alignment',
        'evaluation': 'complete_words_v1',
        'decode': {
          'ffmpeg': 'installed/ffmpeg.exe',
          'ffprobe': 'installed/ffprobe.exe',
          'job_root': '${root.path}/alignment-decode',
        },
      });
      expect(intent.displayName, 'Local lesson');
      expect(controller.course, isNull);
    }
    expect(api.configurationCalls, 0);
    expect(
      api.queries.every((query) => query.containsKey('queue_snapshot')),
      isTrue,
    );
    await controller.importSubtitle('default.txt', 'en');
    expect(api.writes.last.payload.containsKey('text_processing'), isFalse);
    expect(
      (await processingCommand(api.writes.last))['text_file']['config'],
      isNull,
    );
    controller.preferences['local_alignment_model_path'] = 'legacy/model.onnx';
    await controller.importSubtitle(
      'default-with-model.txt',
      'en',
      audioPath: 'course.wav',
    );
    final legacy = await processingCommand(api.writes.last);
    expect(legacy.keys, ['native_text_file']);
    expect(
      (legacy['native_text_file']['config'] as Map).containsKey('evaluation'),
      isFalse,
    );
    expect(api.writes.last.payload.containsKey('text_processing'), isFalse);
  }, skip: !Platform.isWindows);

  test(
    'offline TXT retry after reopening uses its saved choice and configuration',
    () async {
      controller.preferences = {
        'local_alignment_model_path': 'original/model.onnx',
      };
      api.admissionFailure = StateError('Synthetic unknown admission response');
      await controller.importSubtitle(
        'original.txt',
        'en',
        audioPath: 'original.wav',
        textProcessing: offlineEnglishTextProcessing,
      );
      final original = (await controller.outbox.pending()).single;
      final originalJson = jsonEncode(original.toJson());
      final originalCommand = await processingCommand(original);
      final reopenedApi = _Api();
      final reopened = WorkspaceController(
        api: reopenedApi,
        root: root,
        queueProcessing: true,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: () => throw StateError('Retry must not create a new UUID'),
        ),
      );
      try {
        reopened.preferences = {
          'local_alignment_model_path': 'different/model.onnx',
        };
        reopened.runtimePaths = {'ffmpeg_path': 'different/ffmpeg.exe'};
        final restored = (await reopened.outbox.pending()).single;
        expect(jsonEncode(restored.toJson()), originalJson);
        await reopened.retry(restored);
        final sent = reopenedApi.writes.single;
        expect(jsonEncode(sent.toJson()), originalJson);
        expect(await processingCommand(sent), originalCommand);
        expect(reopened.lastSubmittedJobId, original.id);
        expect(await reopened.outbox.pending(), isEmpty);
        expect(reopenedApi.configurationCalls, 0);
      } finally {
        reopened.dispose();
      }
    },
    skip: !Platform.isWindows,
  );

  test('V2 TXT is explicit and journals both configured models and the exact shared policy', () async {
    controller.preferences = {
      'local_alignment_model_path': 'private/english.onnx',
      'local_acoustic_model_path': 'private/silero.onnx',
    };
    await controller.importSubtitle(
      'v2.txt',
      'en',
      audioPath: 'v2.mp4',
      textProcessing: offlineEnglishSentenceBoundariesV2,
    );
    final intent = api.writes.single;
    expect(
      intent.payload['text_processing'],
      offlineEnglishSentenceBoundariesV2,
    );
    final command = await processingCommand(intent);
    expect(command.keys, ['offline_native_text_file']);
    final config = command['offline_native_text_file']['config'] as Map;
    expect(config['model_path'], 'private/english.onnx');
    expect(config['acoustic'], {'model_path': 'private/silero.onnx'});
    expect(config['evaluation'], {
      'sentence_boundaries_v2': {
        'policy': {
          'preferred_margin_ms': 100,
          'minimum_quiet_ms': 32,
          'speech_threshold_milli': 500,
        },
      },
    });
    expect(controller.course, isNull);
    expect(api.configurationCalls, 0);
  }, skip: !Platform.isWindows);

  test('V2 missing optional audio or model capability still reaches the shared reading-draft decision', () async {
    for (final settings in [
      <String, dynamic>{},
      {'local_alignment_model_path': 'private/english.onnx'},
    ]) {
      controller.preferences = settings;
      await controller.importSubtitle(
        'reading-v2.txt',
        'en',
        textProcessing: offlineEnglishSentenceBoundariesV2,
      );
      final command = await processingCommand(api.writes.last);
      final body = command['offline_native_text_file'] as Map;
      expect(body['request']['audio_path'], isNull);
      expect(
        body['config']['model_path'],
        settings['local_alignment_model_path'] ?? '',
      );
      expect((body['config'] as Map).containsKey('acoustic'), isFalse);
      expect(body['config']['evaluation'], contains('sentence_boundaries_v2'));
    }
    expect(api.writes.length, 2);
    expect(
      controller.course,
      isNull,
      reason: 'The shell must not fabricate a reading/course before Rust returns one',
    );
  }, skip: !Platform.isWindows);

  test('V2 cold retry keeps the saved payload despite current model and policy choices', () async {
    controller.preferences = {
      'local_alignment_model_path': 'original/ctc.onnx',
      'local_acoustic_model_path': 'original/silero.onnx',
    };
    api.admissionFailure = StateError('Synthetic unknown admission response');
    await controller.importSubtitle(
      'original-v2.txt',
      'en',
      audioPath: 'original.wav',
      textProcessing: offlineEnglishSentenceBoundariesV2,
    );
    final original = (await controller.outbox.pending()).single;
    final bytes = jsonEncode(original.toJson());
    final command = await processingCommand(original);
    final reopenedApi = _Api();
    final reopened = WorkspaceController(
      api: reopenedApi,
      root: root,
      queueProcessing: true,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => throw StateError('Retry must keep its UUID'),
      ),
    );
    try {
      reopened.preferences = {
        'local_alignment_model_path': 'different/ctc.onnx',
        'local_acoustic_model_path': 'different/silero.onnx',
      };
      await reopened.retry((await reopened.outbox.pending()).single);
      expect(jsonEncode(reopenedApi.writes.single.toJson()), bytes);
      expect(await processingCommand(reopenedApi.writes.single), command);
      expect(await reopened.outbox.pending(), isEmpty);
    } finally {
      reopened.dispose();
    }
  }, skip: !Platform.isWindows);

  test(
    'V2 marker cannot silently route a saved V1 or missing evaluation as V2',
    () async {
      for (final evaluation in [
        null,
        'complete_words_v1',
        <String, dynamic>{},
      ]) {
        final request = PendingWrite('original-v2', 'queue_import', {
          'format': 'txt',
          'source_path': 'original.txt',
          'language': 'en',
          'text_processing': offlineEnglishSentenceBoundariesV2,
          'native_alignment_config': {
            'model_path': 'model.onnx',
            'evaluation': evaluation,
          },
        }, 123);
        final before = jsonEncode(request.toJson());
        await expectLater(processingCommand(request), throwsFormatException);
        expect(jsonEncode(request.toJson()), before);
      }
      expect(api.writes, isEmpty);
    },
  );

  test('unknown TXT modes and incomplete explicit offline payloads cannot select an API route', () async {
    for (final payload in [
      {
        'text_processing': 'future-unknown-mode',
        'native_alignment_config': {'model_path': 'model.onnx'},
      },
      {'text_processing': offlineEnglishTextProcessing},
    ]) {
      final intent = PendingWrite('original', 'queue_import', {
        'format': 'txt',
        'source_path': 'original.txt',
        'language': 'en',
        ...payload,
      }, 123);
      await expectLater(processingCommand(intent), throwsFormatException);
    }
    expect(api.writes, isEmpty);
  });

  test(
    'unsupported offline TXT choices do not create a pending intent',
    () async {
      for (final (path, language, mode) in [
        ('original.txt', 'zh', offlineEnglishTextProcessing),
        ('original.srt', 'en', offlineEnglishTextProcessing),
        ('original.txt', 'en', 'unknown'),
      ]) {
        await controller.importSubtitle(path, language, textProcessing: mode);
      }
      expect(api.writes, isEmpty);
      expect(await controller.outbox.pending(), isEmpty);
    },
    skip: !Platform.isWindows,
  );

  test('manual attachment forwards installed runtime paths without requiring legacy path fields', () async {
    controller.course = {'material_id': 'selected', 'reading_only': false};
    controller.runtimePaths = {
      'ffmpeg_path': 'installed/ffmpeg.exe',
      'ffprobe_path': 'installed/ffprobe.exe',
    };
    expect(controller.preferences, isEmpty);
    await controller.attachMedia('private/video.mp4');
    final request = api.writes.single;
    expect(request.route, 'attach');
    expect(request.payload['ffmpeg_path'], 'installed/ffmpeg.exe');
    expect(request.payload['ffprobe_path'], 'installed/ffprobe.exe');
    expect(request.payload['source_path'], 'private/video.mp4');
    expect(controller.notice, '音频已准备好，可以开始学习。');
    expect(api.configurationCalls, 0);
  });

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

  testWidgets(
    'file speech admission failure shows actionable settings guidance without changing routes',
    (tester) async {
      final config = jsonEncode(controller.serviceConfig);
      api.admissionFailure = MediaConfigurationFailure.fromNativeMessage(
        'speech.file_not_configured: select a cloud service or configure local Whisper\n\nStack backtrace:\nprivate/path/key',
      );
      await tester.runAsync(
        () => controller.importAudio('private/input.wav', 'en'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: controller,
              child: const WorkspacePage(title: '导入', children: []),
            ),
          ),
        ),
      );
      expect(find.text('请在设置中选择文件制课识别服务；使用离线引擎时需先配置本地工具和模型。'), findsOneWidget);
      expect(find.textContaining('private/path'), findsNothing);
      expect(controller.processingJobs, isEmpty);
      expect(controller.lastSubmittedJobId, isNull);
      expect(jsonEncode(controller.serviceConfig), config);
      expect(api.configurationCalls, 0);
      expect(api.writes, hasLength(1));
      await tester.pumpWidget(const SizedBox.shrink());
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

  test('subtitle plus media admission keeps both files in one original queue command', () async {
    final source = await File('${root.path}/paired.vtt')
        .writeAsString('WEBVTT\n\n00:00.000 --> 00:01.000\nHello.');
    controller.runtimePaths = {
      'ffmpeg_path': 'fixture-ffmpeg',
      'ffprobe_path': 'fixture-ffprobe',
    };
    await controller.importSubtitle(
      source.path,
      'en',
      audioPath: '${root.path}/paired.wav',
      displayName: 'paired lesson',
    );
    expect(api.writes, hasLength(1));
    final intent = api.writes.single;
    expect(intent.route, 'queue_import');
    expect(intent.displayName, 'paired lesson');
    expect(intent.payload['audio_path'], '${root.path}/paired.wav');
    final config = intent.payload['subtitle_media_config'] as Map;
    expect(config['source_path'], '${root.path}/paired.wav');
    expect(config['job_root'], '${root.path}/subtitle-media');
    if (Platform.isWindows) {
      expect(config['decode'], {
        'ffmpeg': 'fixture-ffmpeg',
        'ffprobe': 'fixture-ffprobe',
        'job_root': '${root.path}/subtitle-decode',
      });
    }
    final command = await processingCommand(intent);
    final body = command['subtitle_media'] as Map;
    expect(body['config'], config);
    expect(body['request']['idempotency_key'], intent.id);
    expect(body['request']['source'], await source.readAsBytes());
    expect(body['request']['format'], 'vtt');
    expect(body['request']['language'], 'en');
    expect(body['request']['media_duration_ms'], isNull);
    expect(controller.lastSubmittedJobId, intent.id);
    expect(controller.notice, contains('完成后可在进度页打开结果'));
    expect(
      controller.course,
      isNull,
      reason: 'Queue acceptance is not course completion',
    );
  });

  test('subtitle bytes and TXT/prepare transport preserve UUID and explicit configuration', () async {
    final source = await File('${root.path}/source.srt').writeAsString('原文😀');
    final request = PendingWrite(
      'original',
      'queue_import',
      {'source_path': source.path, 'format': 'srt', 'language': 'zh'},
      123,
      displayName: '原视频 中文.mp4',
    );
    final calls = <Map<String, dynamic>>[];
    await submitProcessing(request, (command) async {
      calls.add(command);
      return command.containsKey('queue_get') ? null : job('original');
    });
    final submitted = calls.last['queue_submit'] as Map;
    expect(submitted['now_ms'], 123);
    expect(submitted['display_name'], '原视频 中文.mp4');
    expect(submitted['command'].toString(), isNot(contains('display_name')));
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
    expect(
      (prepare['prepare'] as Map).containsKey('translation_recipe'),
      isFalse,
    );
    final contextual = await processingCommand(
      PendingWrite('new-prepare', 'queue_prepare', {
        'material_id': 'current',
        'target_language': 'zh',
        'translation_recipe': 'neighbor_context_v1',
      }, 1),
    );
    expect(contextual['prepare']['translation_recipe'], 'neighbor_context_v1');
    expect(
      (contextual['prepare']['request'] as Map).containsKey(
        'translation_recipe',
      ),
      isFalse,
    );
    expect(contextual['prepare']['request']['request_id'], 'new-prepare');
  });

  test('default original filename stays outside audio and subtitle business inputs', () async {
    await controller.importSubtitle(
      'private/7f1-captions.srt',
      'en',
      audioPath: 'private/abc-video.mp4',
      defaultDisplayName: '原视频.mp4',
    );
    final subtitle = api.writes.last;
    expect(subtitle.defaultDisplayName, '原视频.mp4');
    expect(subtitle.displayName, isNull);
    expect(subtitle.payload.containsKey('default_display_name'), false);
    expect(subtitle.payload.containsKey('display_name'), false);
    await controller.importAudio(
      'private/abc-audio.wav',
      'en',
      defaultDisplayName: '原音频.wav',
    );
    final audio = api.writes.last;
    expect(audio.defaultDisplayName, '原音频.wav');
    expect(audio.displayName, isNull);
    expect(audio.payload['source_path'], 'private/abc-audio.wav');
    expect(audio.payload.containsKey('default_display_name'), false);
  });

  test('default name submit metadata preserves command and never renames an admitted UUID', () async {
    final request = PendingWrite(
      'original',
      'queue_prepare',
      {'material_id': 'material', 'target_language': 'zh'},
      12,
      defaultDisplayName: '原始文件.mp4',
    );
    final calls = <Map<String, dynamic>>[];
    await submitProcessing(request, (command) async {
      calls.add(command);
      return command.containsKey('queue_get') ? null : job('original');
    });
    final submitted = calls.last['queue_submit'] as Map;
    expect(submitted['default_display_name'], '原始文件.mp4');
    expect(submitted.containsKey('display_name'), false);
    expect(submitted['now_ms'], 12);
    final withoutName = PendingWrite(
      request.id,
      request.route,
      request.payload,
      request.createdAt,
    );
    expect(
      await processingCommand(request),
      await processingCommand(withoutName),
    );
    calls.clear();
    final accepted = {...job('original'), 'display_name': '原始文件 (2).mp4'};
    expect(
      await submitProcessing(request, (command) async {
        calls.add(command);
        return accepted;
      }),
      same(accepted),
    );
    expect(calls, [
      {
        'queue_get': {'request_id': 'original'},
      },
    ]);
  });

  test('name metadata does not resubmit an admitted UUID or change the business command', () async {
    final request = PendingWrite(
      'original',
      'queue_prepare',
      {'material_id': 'material', 'target_language': 'zh'},
      1,
      displayName: '后来编辑的名字',
    );
    final calls = <Map<String, dynamic>>[];
    final existing = {...job('original'), 'display_name': '后端已改名'};
    expect(
      await submitProcessing(request, (command) async {
        calls.add(command);
        return existing;
      }),
      same(existing),
    );
    expect(calls, [
      {
        'queue_get': {'request_id': 'original'},
      },
    ]);
    final withoutName = PendingWrite(
      request.id,
      request.route,
      request.payload,
      request.createdAt,
    );
    expect(
      await processingCommand(request),
      await processingCommand(withoutName),
    );
  });

  test('rename and delete bypass service restore and only hide after a successful revision ACK', () async {
    api.configureGate = Completer<void>();
    api.configureEntered = Completer<void>();
    api.jobs = [
      {
        ...job('stopped', state: 'cancelled', actions: ['rename', 'delete']),
        'display_name': '原名',
      },
    ];
    final opening = controller.start();
    await api.configureEntered!.future;
    try {
      final old = controller.processingJobs.single;
      controller.course = {
        'material_id': 'linked-course',
        'display_name': '原名',
      };
      controller.library = [
        {'material_id': 'linked-course', 'display_name': '原名'},
      ];
      api.renamedJobMaterial = 'linked-course';
      await controller.processingAction(old, 'rename', displayName: ' 新名字 ');
      expect(
        api.queries.where((query) => query.containsKey('queue_rename')).single,
        {
          'queue_rename': {'request_id': 'stopped', 'display_name': ' 新名字 '},
        },
      );
      expect(controller.processingJobs.single['display_name'], '新名字');
      expect(controller.course!['display_name'], '新名字');
      expect(controller.library.single['display_name'], '新名字');
      expect(
        api.queries.where((query) => query.containsKey('library')),
        isEmpty,
      );
      api.rejectAction = true;
      await controller.processingAction(
        controller.processingJobs.single,
        'delete',
      );
      expect(controller.processingJobs.single['request_id'], 'stopped');
      expect(controller.notice, contains('原任务编号保留'));
      api.rejectAction = false;
      api.actionGate = Completer<void>();
      final deleting = controller.processingAction(
        controller.processingJobs.single,
        'delete',
      );
      await Future<void>.delayed(Duration.zero);
      expect(controller.processingJobs, hasLength(1));
      expect(controller.queueActionsInFlight, contains('stopped'));
      api.actionGate!.complete();
      await deleting;
      expect(controller.processingJobs, isEmpty);
      expect(
        api.queries.where((query) => query.containsKey('queue_delete')).last,
        {
          'queue_delete': {'request_id': 'stopped', 'expected_revision': 7},
        },
      );
      expect(controller.notice, '已从列表移除，课程和原文件保留。');
      expect(api.writes, isEmpty);
    } finally {
      api.configureGate!.complete();
      await opening;
      // start() intentionally returns before the local refresh finishes.
      // Drain that real work before tearDown removes this test's files.
      await controller.close();
    }
  });

  test('course rename uses the returned display name without a new business request', () async {
    controller.course = {'material_id': 'course', 'display_name': '旧名'};
    controller.library = [
      {'material_id': 'course', 'display_name': '旧名'},
    ];
    controller.busy = true;
    await controller.renameCourse('course', ' 新课名 ');
    expect(
      api.queries.where((query) => query.containsKey('rename_course')).single,
      {
        'rename_course': {'material_id': 'course', 'display_name': ' 新课名 '},
      },
    );
    expect(controller.course!['display_name'], '新课名');
    expect(controller.library.single['display_name'], '新课名');
    api.rejectAction = true;
    await controller.renameCourse('course', '被拒绝的名字');
    expect(controller.course!['display_name'], '新课名');
    expect(controller.notice, contains('未保存'));
    expect(api.writes, isEmpty);
    controller.busy = false;
  });

  testWidgets(
    'named jobs expose only backend-authorized rename and list removal',
    (tester) async {
      api.jobs = [
        {
          ...job('stopped', state: 'cancelled', actions: ['rename', 'delete']),
          'display_name': '原课程.mp4',
        },
        {...job('active', state: 'active'), 'display_name': '仍在处理'},
      ];
      await controller.refreshProcessing();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: AnimatedBuilder(
              animation: controller,
              builder: (context, _) =>
                  ProcessingJobsPanel(workspace: controller),
            ),
          ),
        ),
      );
      expect(find.text('原课程.mp4'), findsOneWidget);
      expect(find.byKey(const ValueKey('delete-job-active')), findsNothing);
      expect(find.byKey(const ValueKey('rename-job-active')), findsNothing);
      await tester.tap(find.byKey(const ValueKey('rename-job-stopped')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      await tester.enterText(
        find.byKey(const ValueKey('edit-display-name')),
        '改过的名称',
      );
      await tester.tap(find.text('保存名称'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.text('改过的名称'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('delete-job-stopped')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byType(AlertDialog), findsNothing);
      expect(find.text('改过的名称'), findsNothing);
      expect(find.text('仍在处理'), findsOneWidget);
      expect(api.writes, isEmpty);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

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
    expect(controller.notice, contains('停止请求已保存'));
    api.jobs = [
      {
        ...job('only-this-job', state: 'cancelled', actions: []),
        'cancel_requested': true,
      },
    ];
    await controller.refreshProcessing();
    expect(controller.processingJobs.single['state'], 'cancelled');
    expect(controller.notice, '停止请求已保存。实际状态请看任务卡片。');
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
    'completion notices stay on the affected saved course without service calls',
    (tester) async {
      controller.processingJobs = [
        {
          ...job('healthy-course', state: 'completed', actions: []),
          'enqueue_seq': 1,
        },
        {
          ...job('partial-course', state: 'completed', actions: []),
          'enqueue_seq': 2,
          'completion_notice': {'affected_sentences': 3},
        },
      ];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: ProcessingJobsPanel(workspace: controller),
            ),
          ),
        ),
      );
      final healthy = find.byKey(const ValueKey('processing-healthy-course'));
      final partial = find.byKey(const ValueKey('processing-partial-course'));
      expect(
        find.descendant(of: healthy, matching: find.text('处理完成，结果已保存')),
        findsOneWidget,
      );
      expect(
        find.descendant(of: healthy, matching: find.text('课程已保存，部分处理未完成')),
        findsNothing,
      );
      expect(
        find.descendant(of: partial, matching: find.text('课程已保存，部分处理未完成')),
        findsOneWidget,
      );
      const detail = '当前课程有3个片段保留原版或需复查，可先使用已有成果。';
      expect(
        find.descendant(of: partial, matching: find.text(detail)),
        findsOneWidget,
      );
      expect(
        find.descendant(of: healthy, matching: find.text(detail)),
        findsNothing,
      );
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(api.configurationCalls, 0);
      expect(api.queries, isEmpty);
      expect(api.writes, isEmpty);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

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
      final bars = tester.widgetList<LinearProgressIndicator>(
        find.byType(LinearProgressIndicator),
      );
      expect(bars, hasLength(1));
      expect(bars.every((bar) => bar.value == null), isTrue);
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
        expect(find.text('语音识别'), findsOneWidget);
        expect(find.text('服务返回'), findsOneWidget);
        expect(find.textContaining('任务 1'), findsNothing);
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

  for (final local in [true, false]) {
    test(
      'Windows text service choice preserves independent ${local ? "local" : "cloud"} ASR admission',
      () async {
        controller.preferences = {
          'windows_gpu_offline_v1': true,
          'windows_local_text_services_v1': true,
          'local_whisper_model_path': 'installed/models/ggml-base.bin',
          'local_alignment_model_path': 'installed/models/english.onnx',
        };
        controller.serviceConfig['speech'] = {
          'routes': {
            'file_asr': local
                ? {'kind': 'local_whisper'}
                : {'kind': 'cloud', 'profile_id': 'cloud-file'},
          },
        };
        await controller.importAudio('natural.wav', 'en');
        final original = api.writes.single;
        expect(controller.windowsGpuWhisperSelected, local);
        expect(controller.windowsLocalTextServicesSelected, local);
        expect(controller.windowsGpuOfflineSelected, isFalse);
        final expected = local ? 'whisper_cpp_cuda_v1' : 'whisper_cpp_v1';
        expect(original.payload['whisper_config']['runtime'], expected);
        final command = await processingCommand(original);
        expect(command['audio_source']['config']['runtime'], expected);
        expect(
          (command['audio_source']['config'] as Map).containsKey(
            'offline_alignment',
          ),
          isFalse,
        );
        controller.preferences['windows_local_text_services_v1'] = false;
        expect(
          original.payload['whisper_config']['runtime'],
          expected,
          reason: 'A settings change cannot rewrite an admitted UUID payload.',
        );
      },
      skip: !Platform.isWindows,
    );
  }
}
