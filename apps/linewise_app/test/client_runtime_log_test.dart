import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/client_runtime_log.dart';

List<Map<String, dynamic>> rows(String text) => text
    .split('\n')
    .where((line) => line.isNotEmpty)
    .map((line) => Map<String, dynamic>.from(jsonDecode(line) as Map))
    .toList();

void main() {
  late Directory root;
  late List<FileClientRuntimeLog> writers;
  setUp(() async {
    root = await Directory.systemTemp.createTemp(
      'linewise-client-runtime-log-',
    );
    writers = [];
  });
  tearDown(() async {
    // read drains accepted records before deleting this test-owned directory.
    for (final writer in writers) {
      try {
        await writer.read();
      } on ClientRuntimeLogReadFailure {
        // Some cases deliberately leave the log directory blocked/unreadable.
      }
    }
    if (await root.exists()) await root.delete(recursive: true);
  });
  FileClientRuntimeLog writer({
    Directory? directory,
    int maxBytes = 1024 * 1024,
    int retainedFiles = 3,
    int maxPending = 128,
  }) {
    final value = FileClientRuntimeLog(
      directory ?? Directory('${root.path}/logs'),
      maxBytes: maxBytes,
      retainedFiles: retainedFiles,
      maxPending: maxPending,
    );
    writers.add(value);
    return value;
  }

  test(
    'pause diagnostics keep fixed fields and reject arbitrary strings',
    () async {
      final log = writer();
      log.record(
        ClientLogEvent.playbackFailed,
        pausePhase: 'confirmation',
        pauseElapsedMs: 401,
        pauseFailureKind: 'timeout',
      );
      log.record(
        ClientLogEvent.playbackFailed,
        pausePhase: 'private_path_or_key',
        pauseElapsedMs: -1,
        pauseFailureKind: 'secret_provider_text',
      );
      final output = rows(await log.read());
      expect(output[0]['pause_phase'], 'confirmation');
      expect(output[0]['pause_elapsed_ms'], 401);
      expect(output[0]['pause_failure_kind'], 'timeout');
      expect(output[1].keys, isNot(contains('pause_phase')));
      expect(output[1].keys, isNot(contains('pause_elapsed_ms')));
      expect(output[1].keys, isNot(contains('pause_failure_kind')));
      expect(jsonEncode(output), isNot(contains('private_path_or_key')));
    },
  );

  test(
    'disabled default is inert and does not require filesystem IO',
    () async {
      const ClientRuntimeLog log = NoopClientRuntimeLog();
      expect(log.enabled, false);
      log.record(
        ClientLogEvent.recordingStarted,
        code: 'client.recording_started',
      );
      expect(await log.read(), '');
      expect(
        await (log as ClientRuntimeLogTaskCleanup).forgetTask('unused'),
        true,
      );
      expect(await root.list().toList(), isEmpty);
    },
  );

  test(
    'native decoder diagnostics are retained as info without raw prose',
    () async {
      final log = writer();
      log.record(ClientLogEvent.playbackDiagnostic);
      final output = rows(await log.read());
      expect(output, hasLength(1));
      expect(output.single['event'], 'playback_diagnostic');
      expect(output.single['level'], 'info');
      expect(output.single['code'], 'client.playback_diagnostic');
      expect(output.single.keys, isNot(contains('message')));
      expect(output.single.keys, isNot(contains('path')));
      expect(output.single['event'], isNot('playback_failed'));
    },
  );

  test(
    'real file records only structured metadata; no-transcript is info',
    () async {
      final log = writer();
      expect(log.enabled, true);
      expect(await Directory('${root.path}/logs').exists(), false);
      const request = '019a0000-0000-7000-8000-000000000001';
      log.record(
        ClientLogEvent.runtimeFailure,
        code: 'processing.queue_settlement_failed',
        requestId: request,
        httpStatus: 503,
      );
      log.record(ClientLogEvent.noTranscript, code: 'asr.no_transcript');
      log.record(ClientLogEvent.serviceCheckFailed);
      log.record(
        ClientLogEvent.serviceCheckFailed,
        code: 'service_check.provider_rejected',
        vendorCode: 'invalid_api_key',
        httpStatus: 401,
      );
      final output = rows(await log.read());
      expect(output, hasLength(4));
      expect(output[0].keys.toSet(), {
        'schema',
        'utc',
        'session_id',
        'level',
        'event',
        'code',
        'request_id',
        'http_status',
      });
      expect(output[0]['schema'], 1);
      expect(DateTime.parse(output[0]['utc'] as String).isUtc, true);
      expect(output[0]['request_id'], request);
      expect(output[0]['http_status'], 503);
      expect(output[0]['code'], 'processing.queue_settlement_failed');
      expect(output[0]['level'], 'error');
      expect(output[1]['event'], 'no_transcript');
      expect(output[1]['level'], 'info');
      expect(output[2]['event'], 'service_check_failed');
      expect(output[2]['level'], 'error');
      expect(output[2]['code'], 'client.service_check_failed');
      expect(output[3]['code'], 'service_check.provider_rejected');
      expect(output[3]['vendor_code'], 'invalid_api_key');
      expect(output[3]['http_status'], 401);
      expect(log.writeFailures, 0);
      expect(log.droppedEntries, 0);
    },
  );

  test(
    'untrusted content cannot enter through code, request or status fields',
    () async {
      final log = writer();
      const secret = 'sk-fixture-private-do-not-log';
      log.record(
        ClientLogEvent.recordingFailed,
        code: 'asr.invalid\nAuthorization: Bearer $secret',
        requestId: 'C:/Users/private/$secret.wav',
        httpStatus: 700,
      );
      log.record(
        ClientLogEvent.taskFailed,
        code: 'provider arbitrary transcript',
      );
      log.record(ClientLogEvent.taskFailed, code: 'asr.${'x' * 97}');
      final text = await log.read();
      expect(text, isNot(contains(secret)));
      expect(text, isNot(contains('Authorization')));
      expect(text, isNot(contains('C:/Users')));
      expect(text, isNot(contains('arbitrary transcript')));
      final output = rows(text);
      for (final row in output) {
        expect(row.keys.toSet(), {
          'schema',
          'utc',
          'session_id',
          'level',
          'event',
          'code',
        });
      }
      expect(output[0]['code'], 'client.recording_failed');
      expect(output[1]['code'], 'processing.task_failed');
      expect(output[2]['code'], 'processing.task_failed');
    },
  );

  test(
    'later instances retain previous sessions in chronological order',
    () async {
      final first = writer(maxBytes: 800);
      first.record(ClientLogEvent.sessionStarted);
      first.record(ClientLogEvent.sessionClosed);
      final previous = rows(await first.read());
      final second = writer(maxBytes: 800);
      second.record(ClientLogEvent.sessionStarted);
      second.record(ClientLogEvent.recordingStopped);
      final output = rows(await second.read());
      expect(output, hasLength(4));
      expect(output.take(2).toList(), previous);
      expect(output.map((row) => row['event']), [
        'session_started',
        'session_closed',
        'session_started',
        'recording_stopped',
      ]);
      expect(output[0]['session_id'], output[1]['session_id']);
      expect(output[2]['session_id'], output[3]['session_id']);
      expect(output[2]['session_id'], isNot(output[0]['session_id']));
      final third = writer(maxBytes: 800);
      expect(rows(await third.read()), output);
    },
  );

  test(
    'rotation bounds every file and total retained files without losing order',
    () async {
      final log = writer(maxBytes: 300, retainedFiles: 3);
      for (var i = 0; i < 10; i++) {
        log.record(ClientLogEvent.sessionStarted, code: 'client.sequence_$i');
      }
      final output = rows(await log.read());
      expect(output.map((row) => row['code']), [
        'client.sequence_7',
        'client.sequence_8',
        'client.sequence_9',
      ]);
      final files = (await Directory(
        '${root.path}/logs',
      ).list().toList()).whereType<File>().toList();
      expect(files, hasLength(3));
      for (final file in files) {
        expect(await file.length(), lessThanOrEqualTo(300));
        expect(rows(await file.readAsString()), hasLength(1));
      }
      expect(log.droppedEntries, 0);
    },
  );

  test('smaller retention after restart prunes only owned log files', () async {
    final first = writer(maxBytes: 300, retainedFiles: 3);
    for (var i = 0; i < 4; i++) {
      first.record(ClientLogEvent.sessionStarted);
    }
    await first.read();
    final foreign = File('${root.path}/logs/keep-user-note.txt');
    await foreign.writeAsString('Unrelated file: not a log record');
    final next = writer(maxBytes: 300, retainedFiles: 1);
    next.record(ClientLogEvent.sessionClosed);
    final output = rows(await next.read());
    expect(output.map((row) => row['event']), ['session_closed']);
    expect(await foreign.readAsString(), 'Unrelated file: not a log record');
    final logs = (await Directory('${root.path}/logs').list().toList())
        .whereType<File>()
        .where((file) => file.path.endsWith('.jsonl'));
    expect(logs, hasLength(1));
  });

  test(
    'IO failure never throws from record and can recover with the same writer',
    () async {
      final blocker = File('${root.path}/blocked-secret-path');
      await blocker.writeAsString('block directory creation');
      final log = writer(directory: Directory(blocker.path));
      expect(() => log.record(ClientLogEvent.sessionStarted), returnsNormally);
      Object? readFailure;
      try {
        await log.read();
      } catch (error) {
        readFailure = error;
      }
      expect(readFailure, isA<ClientRuntimeLogReadFailure>());
      expect(readFailure.toString(), '本机运行日志暂时无法读取，请稍后重试。');
      expect(readFailure.toString(), isNot(contains(blocker.path)));
      expect(log.writeFailures, 1);
      await blocker.delete();
      log.record(ClientLogEvent.recordingStarted);
      final output = rows(await log.read());
      expect(output.map((row) => row['event']), ['recording_started']);
      expect(log.writeFailures, 1);
    },
  );

  test(
    'pending bound drops excess records without blocking the caller',
    () async {
      final log = writer(maxPending: 2);
      for (var i = 0; i < 32; i++) {
        log.record(ClientLogEvent.commandAccepted);
      }
      expect(log.droppedEntries, 30);
      expect(rows(await log.read()), hasLength(2));
      expect(log.writeFailures, 0);
      log.record(ClientLogEvent.sessionClosed);
      expect(rows(await log.read()), hasLength(3));
    },
  );

  test('serialized read is a snapshot before later accepted records', () async {
    final log = writer();
    log.record(ClientLogEvent.sessionStarted);
    final before = log.read();
    log.record(ClientLogEvent.sessionClosed);
    expect(rows(await before).map((row) => row['event']), ['session_started']);
    expect(rows(await log.read()).map((row) => row['event']), [
      'session_started',
      'session_closed',
    ]);
  });

  test(
    'an oversized record is dropped rather than exceeding disk cap',
    () async {
      final log = writer(maxBytes: 1);
      log.record(ClientLogEvent.runtimeFailure);
      expect(await log.read(), '');
      expect(log.droppedEntries, 1);
      expect(await Directory('${root.path}/logs').exists(), false);
    },
  );
  test('Doubao request id, numeric vendor code and WS type remain separate from local UUID', () async {
    final log = writer();
    const localId = '019a0000-0000-7000-8000-000000000001';
    const vendorId = '20261020103723DF211C25CDF2F89D06F7';
    log.record(
      ClientLogEvent.recordingFailed,
      code: 'asr.provider_rejected',
      requestId: localId,
      vendorRequestId: vendorId,
      vendorCode: '45000081',
      wsMessageType: '15',
      wsCloseCode: 1000,
      httpStatus: 400,
    );
    final row = rows(await log.read()).single;
    expect(row['request_id'], localId);
    expect(row['vendor_request_id'], vendorId);
    expect(row['vendor_code'], '45000081');
    expect(row['ws_message_type'], '15');
    expect(row['ws_close_code'], 1000);
    expect(row['http_status'], 400);
    expect(row['code'], 'asr.provider_rejected');
  });

  test(
    'known bad-key token is retained without accepting arbitrary vendor prose',
    () async {
      final log = writer();
      log.record(
        ClientLogEvent.recordingFailed,
        code: 'invalid_api_key',
        vendorRequestId: '019a0000-0000-7000-8000-000000000002',
        vendorCode: 'invalid_api_key',
        wsMessageType: 'auth_error',
        wsCloseCode: 1008,
      );
      log.record(
        ClientLogEvent.taskFailed,
        vendorCode: 'QuotaExceeded.AgentPlanQuotaExceeded',
      );
      final output = rows(await log.read());
      expect(output.first['code'], 'client.recording_failed');
      expect(output.first['vendor_code'], 'invalid_api_key');
      expect(output.first['ws_message_type'], 'auth_error');
      expect(output.first['ws_close_code'], 1008);
      expect(
        output.first['vendor_request_id'],
        '019a0000-0000-7000-8000-000000000002',
      );
      expect(output.first.containsKey('request_id'), false);
      expect(
        output.last['vendor_code'],
        'QuotaExceeded.AgentPlanQuotaExceeded',
      );
    },
  );

  test('private vendor fields and out-of-range values are omitted, not truncated into valid data', () async {
    final log = writer();
    const secret = 'sk-private-real-key-never-log';
    log.record(
      ClientLogEvent.taskFailed,
      code: 'asr.failed\n',
      requestId: '019a0000-0000-7000-8000-000000000001\n',
      vendorRequestId: 'C:/Users/private/$secret.wav',
      vendorCode: 'invalid_api_key Authorization: $secret',
      wsMessageType: 'auth_error $secret',
      wsCloseCode: 999,
    );
    log.record(
      ClientLogEvent.taskFailed,
      vendorRequestId: 'a' * 65,
      vendorCode: '1' * 13,
      wsMessageType: '16',
      wsCloseCode: 5000,
    );
    log.record(
      ClientLogEvent.taskFailed,
      vendorRequestId: 'a' * 15,
      vendorCode: 'unrecognized_vendor_payload',
      wsMessageType: '15\n',
    );
    final text = await log.read();
    expect(text, isNot(contains(secret)));
    expect(text, isNot(contains('C:/Users')));
    final output = rows(text);
    for (final row in output) {
      expect(row.keys.toSet(), {
        'schema',
        'utc',
        'session_id',
        'level',
        'event',
        'code',
      });
      expect(row['code'], 'processing.task_failed');
    }
    log.record(
      ClientLogEvent.taskFailed,
      vendorRequestId: 'a' * 16,
      vendorCode: '1',
      wsMessageType: '0',
      wsCloseCode: 4999,
    );
    log.record(
      ClientLogEvent.taskFailed,
      vendorRequestId: 'B' * 64,
      vendorCode: '9' * 12,
    );
    final valid = rows(await log.read()).skip(3).toList();
    expect(valid.first['vendor_request_id'], 'a' * 16);
    expect(valid.first['ws_close_code'], 4999);
    expect(valid.first['vendor_code'], '1');
    expect(valid.last['vendor_request_id'], 'B' * 64);
    expect(valid.last['vendor_code'], '9' * 12);
  });
  test(
    'exact public SQLite and seven CUDA diagnostics survive local logging',
    () async {
      final log = writer();
      const codes = [
        'storage.database_corrupt',
        'native.cuda_probe_response_invalid',
        'native.cuda_worker_unsupported',
        'native.cuda_unavailable',
        'native.cuda_probe_failed',
        'native.cuda_probe_timeout',
        'native.cuda_worker_unavailable',
        'native.cuda_probe_io_failed',
      ];
      for (final code in codes) {
        log.record(
          ClientLogEvent.taskFailed,
          code: code,
          requestId: '019a0000-0000-7000-8000-000000000001',
        );
      }
      final output = rows(await log.read());
      expect(output.map((row) => row['code']).toList(), codes);
      expect(output, hasLength(8));
      for (final row in output) {
        expect(row['event'], 'task_failed');
        expect(row['level'], 'error');
        expect(row['request_id'], '019a0000-0000-7000-8000-000000000001');
      }
      expect(log.writeFailures, 0);
      expect(log.droppedEntries, 0);
    },
  );

  test(
    'local diagnostic namespaces do not admit unknown codes or raw error prose',
    () async {
      final log = writer();
      const secret = 'sk-fixture-private-local-diagnostic';
      const rejected = [
        'storage.sqlite_corrupt',
        'storage.database_future_code',
        'storage.database_corrupt.detail',
        'storage.database_corrupt: C:/private/user-course.sqlite',
        'storage.database_corrupt\nAuthorization: Bearer $secret',
        ' storage.database_corrupt',
        'storage.database_corrupt ',
        'storage.database_corrupt\u0000',
        'native.cuda_future_code',
        'native.cuda_unavailable.detail',
        'native.cuda_unavailable: private model path',
        'native.cuda_probe_timeout\nAuthorization: Bearer $secret',
        'NATIVE.CUDA_UNAVAILABLE',
        'native.cuda_probe_failed ',
        'native.arbitrary_private_text',
      ];
      for (final code in rejected) {
        log.record(ClientLogEvent.taskFailed, code: code);
      }
      final text = await log.read();
      final output = rows(text);
      expect(output, hasLength(rejected.length));
      expect(
        output.every((row) => row['code'] == 'processing.task_failed'),
        isTrue,
      );
      for (final forbidden in [
        secret,
        'Authorization',
        'C:/private',
        'user-course.sqlite',
        'storage.',
        'native.',
        'arbitrary_private_text',
      ]) {
        expect(text, isNot(contains(forbidden)));
      }
      expect(log.writeFailures, 0);
      expect(log.droppedEntries, 0);
    },
  );

  test('fixed Rust queue failure code is retained while unknown text is not admitted', () async {
    final log = writer();
    log.record(
      ClientLogEvent.taskFailed,
      code: 'provider_rate_limited',
      requestId: '019a0000-0000-7000-8000-000000000001',
      httpStatus: 429,
    );
    log.record(
      ClientLogEvent.taskFailed,
      code: 'private_lecture_words_are_not_a_program_code',
    );
    final text = await log.read();
    final output = rows(text);
    expect(output.first['code'], 'provider_rate_limited');
    expect(output.first['http_status'], 429);
    expect(output.last['code'], 'processing.task_failed');
    expect(text, isNot(contains('private_lecture_words')));
  });

  test('task cleanup filters rotated owned logs and retains other tasks vendor IDs and exports', () async {
    const task = '019a0000-0000-7000-8000-000000000071';
    const other = '019a0000-0000-7000-8000-000000000072';
    final log = writer(maxBytes: 900, retainedFiles: 3);
    log.record(ClientLogEvent.commandAccepted, requestId: task);
    log.record(
      ClientLogEvent.taskFailed,
      requestId: other,
      vendorRequestId: task,
    );
    log.record(ClientLogEvent.sessionStarted);
    log.record(ClientLogEvent.taskFailed, requestId: task);
    log.record(ClientLogEvent.commandAccepted, requestId: other);
    log.record(ClientLogEvent.taskFailed, requestId: task);
    final before = rows(await log.read());
    expect(before.where((row) => row['request_id'] == task), isNotEmpty);
    expect(await File('${root.path}/logs/runtime.1.jsonl').exists(), true);
    final export = File('${root.path}/logs/linewise-runtime-log.jsonl');
    final exported = '${jsonEncode({'request_id': task})}\n';
    await export.writeAsString(exported);
    expect(await log.forgetTask(task), true);
    final after = rows(await log.read());
    expect(after, before.where((row) => row['request_id'] != task).toList());
    expect(
      after.any(
        (row) => row['request_id'] == other && row['vendor_request_id'] == task,
      ),
      true,
    );
    expect(after.any((row) => row['event'] == 'session_started'), true);
    expect(await export.readAsString(), exported);
  });

  test('purge drains accepted writes and fences later callbacks without losing concurrent records', () async {
    const task = '019a0000-0000-7000-8000-0000000000ab';
    const other = '019a0000-0000-7000-8000-000000000072';
    final log = writer();
    log.record(ClientLogEvent.commandAccepted, requestId: task);
    log.record(ClientLogEvent.commandAccepted, requestId: other);
    final purge = log.forgetTask(task);
    log.record(ClientLogEvent.taskFailed, requestId: task.toUpperCase());
    log.record(ClientLogEvent.taskFailed, requestId: other);
    log.record(ClientLogEvent.sessionClosed);
    final reading = log.read();
    expect(await purge, true);
    final retained = rows(await reading);
    expect(retained.map((row) => row['event']), [
      'command_accepted',
      'task_failed',
      'session_closed',
    ]);
    expect(retained.where((row) => row['request_id'] == other), hasLength(2));
    log.record(ClientLogEvent.commandAccepted, requestId: task);
    expect(rows(await log.read()), retained);
    expect(await log.forgetTask(task), true);
    expect(log.droppedEntries, 0);
  });

  test('cleanup preserves nonmatching line bytes and covers obsolete owned rotations only', () async {
    const task = '019a0000-0000-7000-8000-000000000071';
    const other = '019a0000-0000-7000-8000-000000000072';
    final directory = await Directory('${root.path}/logs').create();
    final log = writer();
    final keep =
        '  {"request_id":"$other","vendor_request_id":"$task","note":"中文"}\r\n';
    const partial = '{unfinished diagnostic line';
    final active = File('${directory.path}/runtime.jsonl');
    await active.writeAsString(
      '$keep${jsonEncode({'request_id': task})}\n$partial',
    );
    final obsolete = File('${directory.path}/runtime.10.jsonl');
    await obsolete.writeAsString('${jsonEncode({'request_id': task})}\n');
    final foreign = File('${directory.path}/runtime.backup.jsonl');
    await foreign.writeAsString(task);
    expect(await log.forgetTask(task), true);
    expect(await active.readAsBytes(), utf8.encode('$keep$partial'));
    expect(await obsolete.readAsString(), '');
    expect(await foreign.readAsString(), task);
    final temporary = (await directory.list().toList()).where(
      (file) => file.path.endsWith('.tmp'),
    );
    expect(temporary, isEmpty);
  });

  test('invalid IDs and IO failure return false without poisoning later diagnostic IO', () async {
    const task = '019a0000-0000-7000-8000-000000000071';
    const other = '019a0000-0000-7000-8000-000000000072';
    final blocker = File('${root.path}/blocked');
    await blocker.writeAsString('Unrelated owner file');
    final log = writer(directory: Directory(blocker.path));
    expect(await log.forgetTask('bad ID'), false);
    expect(await log.forgetTask(task), false);
    expect(await blocker.readAsString(), 'Unrelated owner file');
    await blocker.delete();
    log.record(ClientLogEvent.commandAccepted, requestId: task);
    log.record(ClientLogEvent.commandAccepted, requestId: other);
    expect(rows(await log.read()).map((row) => row['request_id']), [other]);
    expect(await log.forgetTask(task), true);
  });
}
