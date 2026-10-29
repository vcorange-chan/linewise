import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/client_runtime_log.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/native_commands.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/session_lifetime.dart';

const _id = '019a0000-0000-7000-8000-000000000001';
const _private = 'synthetic_private_key_and_transcript_should_never_be_logged';

class _Log implements ClientRuntimeLog {
  final records = <Map<String, dynamic>>[];
  var throwRecords = false;
  var failRead = false;
  var reads = 0;
  @override
  bool get enabled => true;
  @override
  void record(
    ClientLogEvent event, {
    String? code,
    String? requestId,
    int? httpStatus,
    String? vendorRequestId,
    String? vendorCode,
    int? wsCloseCode,
    String? wsMessageType,
    String? pausePhase,
    int? pauseElapsedMs,
    String? pauseFailureKind,
  }) {
    if (throwRecords) throw StateError(_private);
    records.add({
      'event': event.name,
      'code': ?code,
      'request_id': ?requestId,
      'http_status': ?httpStatus,
      'vendor_request_id': ?vendorRequestId,
      'vendor_code': ?vendorCode,
      'ws_close_code': ?wsCloseCode,
      'ws_message_type': ?wsMessageType,
      'pause_phase': ?pausePhase,
      'pause_elapsed_ms': ?pauseElapsedMs,
      'pause_failure_kind': ?pauseFailureKind,
    });
  }

  @override
  Future<String> read() async {
    reads++;
    if (failRead) throw StateError(_private);
    return records.map(jsonEncode).join('\n');
  }

  List<Map<String, dynamic>> events(ClientLogEvent event) =>
      records.where((value) => value['event'] == event.name).toList();
}

class _Api implements WorkspaceApi, WorkspaceSessionOwner {
  bool failOpen = false, failConfigure = false, failSnapshot = false;
  int closeFailures = 0, closeCalls = 0, writes = 0;
  Map<String, dynamic> snapshot = {'jobs': <dynamic>[], 'queue_depth': 0};
  @override
  Future<void> open(String _) async {
    if (failOpen) throw StateError(_private);
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    if (failConfigure) throw StateError(_private);
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes++;
    return {'request_id': request.id};
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (command.containsKey('queue_snapshot')) {
      if (failSnapshot) throw StateError(_private);
      return snapshot;
    }
    if (command.containsKey('learning_settings')) {
      return {'desired_retention': .9};
    }
    if (command.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    if (command.containsKey('runtime_paths')) return <String, dynamic>{};
    return <dynamic>[];
  }

  @override
  Future<void> closeSession() async {
    closeCalls++;
    if (closeCalls <= closeFailures) throw StateError(_private);
  }
}

void main() {
  late Directory parent, directory;
  late _Api api;
  late _Log log;
  late WorkspaceController controller;
  setUp(() async {
    parent = await Directory('build/test-client-log-wiring')
        .create(recursive: true);
    directory = await parent.createTemp('case-');
    api = _Api();
    log = _Log();
    controller = WorkspaceController(
      api: api,
      root: directory,
      runtimeLog: log,
      queueProcessing: true,
      outbox: RequestOutbox(
        Directory('${directory.path}/outbox'),
        newId: () => _id,
      ),
    );
  });
  tearDown(() async {
    controller.dispose();
    final resolved = await directory.resolveSymbolicLinks();
    final prefix = await parent.resolveSymbolicLinks();
    if (!resolved.startsWith('$prefix${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped its own parent');
    }
    await directory.delete(recursive: true);
  });

  test(
    'native pause diagnostics retain phase duration and fixed failure category',
    () {
      controller.playbackFailure(
        const NativePauseUnconfirmed(
          phase: 'confirmation',
          elapsedMs: 401,
          failureKind: 'timeout',
        ),
      );
      final row = log.events(ClientLogEvent.playbackFailed).single;
      expect(row['pause_phase'], 'confirmation');
      expect(row['pause_elapsed_ms'], 401);
      expect(row['pause_failure_kind'], 'timeout');
    },
  );

  test('business actions record fixed metadata without reading or awaiting diagnostic IO', () async {
    await controller.start();
    await controller.importSubtitle('$_private.srt', 'en');
    await controller.saveSettings(
      {'profiles': <dynamic>[], 'routes': <String, dynamic>{}},
      {},
      {'private_fixture': _private},
    );
    controller.playbackFailure(StateError(_private));
    await controller.close();
    expect(log.events(ClientLogEvent.sessionStarted), hasLength(1));
    expect(
      log.events(ClientLogEvent.commandAccepted).single['request_id'],
      _id,
    );
    expect(log.events(ClientLogEvent.settingsSaved), hasLength(1));
    expect(log.events(ClientLogEvent.playbackFailed), hasLength(1));
    expect(log.events(ClientLogEvent.closeRequested), hasLength(1));
    expect(log.events(ClientLogEvent.sessionClosed), hasLength(1));
    expect(log.reads, 0);
    expect(api.writes, 1);
    expect(jsonEncode(log.records), isNot(contains(_private)));
    expect(jsonEncode(log.records), isNot(contains(directory.path)));
    expect(await File('${directory.path}/settings.json').exists(), isTrue);
  });

  test(
    'runtime and task failures do not flood polls or log provider messages',
    () async {
      api.snapshot = {
        'jobs': [
          {
            'request_id': _id,
            'revision': 1,
            'failure': {
              'code': 'asr.invalid_response',
              'kind': 'provider',
              'details': {
                'http_status': 429,
                'vendor_code': '45000081',
                'request_id': '20261019122259BD4768E5D47463603BB2',
                'ws_close_code': 1011,
                'ws_message_type': '15',
                'message': _private,
              },
            },
          },
        ],
        'queue_depth': 0,
        'runtime_failure': {
          'code': 'processing.queue_settlement_failed',
          'message': _private,
        },
      };
      await controller.refreshProcessing();
      await controller.refreshProcessing();
      api.snapshot = {...api.snapshot, 'queue_depth': 1};
      await controller.refreshProcessing();
      expect(log.events(ClientLogEvent.runtimeFailure), hasLength(1));
      expect(
        log.events(ClientLogEvent.runtimeFailure).single['code'],
        'processing.queue_settlement_failed',
      );
      expect(log.events(ClientLogEvent.taskFailed), [
        {
          'event': 'taskFailed',
          'code': 'asr.invalid_response',
          'request_id': _id,
          'http_status': 429,
          'vendor_request_id': '20261019122259BD4768E5D47463603BB2',
          'vendor_code': '45000081',
          'ws_close_code': 1011,
          'ws_message_type': '15',
        },
      ]);
      api.failSnapshot = true;
      await controller.refreshProcessing();
      await controller.refreshProcessing();
      expect(log.events(ClientLogEvent.progressReadFailed), hasLength(1));
      api.failSnapshot = false;
      api.snapshot = {'jobs': <dynamic>[], 'queue_depth': 0};
      await controller.refreshProcessing();
      api.snapshot['runtime_failure'] = {'code': _private, 'message': _private};
      await controller.refreshProcessing();
      expect(
        log.events(ClientLogEvent.runtimeFailure).last['code'],
        'client.runtime_failure',
      );
      expect(jsonEncode(log.records), isNot(contains(_private)));
      await controller.close();
    },
  );

  test('failed close logs fixed event and retry still closes without a diagnostic read', () async {
    api.closeFailures = 1;
    await expectLater(controller.close(), throwsStateError);
    expect(controller.closing, isTrue);
    expect(log.events(ClientLogEvent.closeFailed), hasLength(1));
    expect(log.events(ClientLogEvent.sessionClosed), isEmpty);
    await controller.close();
    expect(api.closeCalls, 2);
    expect(log.events(ClientLogEvent.sessionClosed), hasLength(1));
    expect(log.reads, 0);
    expect(jsonEncode(log.records), isNot(contains(_private)));
  });

  test('substituted throwing logger cannot change accepted writes or settings publication', () async {
    log.throwRecords = true;
    await controller.start();
    expect(controller.ready, isTrue);
    await controller.importSubtitle('$_private.srt', 'en');
    expect(api.writes, 1);
    expect(controller.lastSubmittedJobId, _id);
    await controller.saveSettings(
      {'profiles': <dynamic>[], 'routes': <String, dynamic>{}},
      {},
      {},
    );
    expect(controller.serviceSettingsLoaded, isTrue);
    expect(await File('${directory.path}/settings.json').exists(), isTrue);
    await controller.close();
    expect(api.closeCalls, 1);
    expect(log.reads, 0);
  });

  test(
    'start and settings failures log no exception or false saved result',
    () async {
      api.failOpen = true;
      await controller.start();
      expect(log.events(ClientLogEvent.sessionStartFailed), hasLength(1));
      expect(log.events(ClientLogEvent.sessionStarted), isEmpty);
      api.failConfigure = true;
      await controller.saveSettings(
        {'profiles': <dynamic>[], 'routes': <String, dynamic>{}},
        {},
        {},
      );
      expect(log.events(ClientLogEvent.settingsSaveFailed), hasLength(1));
      expect(log.events(ClientLogEvent.settingsSaved), isEmpty);
      expect(jsonEncode(log.records), isNot(contains(_private)));
      await controller.close();
    },
  );

  test(
    'friendly runtime presentation retains diagnostic codes in logs only',
    () async {
      controller.dispose();
      controller = WorkspaceController(
        api: api,
        root: directory,
        runtimeLog: log,
        queueProcessing: true,
        technicalDetails: false,
        outbox: RequestOutbox(
          Directory('${directory.path}/outbox'),
          newId: () => _id,
        ),
      );
      api.snapshot = {
        'jobs': <dynamic>[],
        'queue_depth': 0,
        'runtime_failure': {
          'code': 'processing.worker_exited',
          'message': '处理线程异常退出，原任务保留。',
        },
      };
      await controller.refreshProcessing();
      expect(controller.runtimeFailureNotice, '处理线程异常退出，原任务保留。');
      expect(
        controller.queueNotice,
        isNot(contains('processing.worker_exited')),
      );
      expect(
        log.events(ClientLogEvent.runtimeFailure).single['code'],
        'processing.worker_exited',
      );
      await controller.close();
    },
  );

  test(
    'explicit log read failure uses a fixed friendly notice and no API calls',
    () async {
      log.failRead = true;
      expect(await controller.readRuntimeLog(), isNull);
      expect(controller.notice, '运行日志暂时无法读取，请稍后重试。');
      expect(controller.notice, isNot(contains(_private)));
      expect(log.reads, 1);
      expect(api.writes, 0);
      await controller.close();
    },
  );
}
