import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:uuid/uuid.dart';

/// Diagnostic IO only. Business outcome and retry decisions remain in Rust.
enum ClientLogEvent {
  sessionStarted,
  sessionStartFailed,
  runtimeFailure,
  progressReadFailed,
  commandAccepted,
  taskFailed,
  settingsSaved,
  settingsSaveFailed,
  serviceCheckFailed,
  playbackFailed,
  playbackDiagnostic,
  closeRequested,
  closeFailed,
  sessionClosed,
  recordingStarted,
  recordingStopped,
  recordingFailed,
  noTranscript,
}

abstract interface class ClientRuntimeLog {
  bool get enabled;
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
  });
  Future<String> read();
}

/// Optional diagnostic cleanup capability; existing log sinks remain valid.
abstract interface class ClientRuntimeLogTaskCleanup {
  Future<bool> forgetTask(String requestId);
}

class NoopClientRuntimeLog
    implements ClientRuntimeLog, ClientRuntimeLogTaskCleanup {
  const NoopClientRuntimeLog();
  @override
  bool get enabled => false;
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
  }) {}
  @override
  Future<String> read() async => '';
  @override
  Future<bool> forgetTask(String requestId) async => true;
}

class ClientRuntimeLogReadFailure implements Exception {
  const ClientRuntimeLogReadFailure();
  @override
  String toString() => '本机运行日志暂时无法读取，请稍后重试。';
}

/// One shared writer per workspace. A subsequent instance may reuse the same
/// directory after read() has drained the previous writer. Construction does no
/// filesystem IO; a missing/unwritable directory cannot prevent app startup.
class FileClientRuntimeLog
    implements ClientRuntimeLog, ClientRuntimeLogTaskCleanup {
  FileClientRuntimeLog(
    Directory directory, {
    this.maxBytes = 1024 * 1024,
    this.retainedFiles = 3,
    this.maxPending = 128,
  }) : _directory = directory {
    if (maxBytes < 1 || retainedFiles < 1 || maxPending < 1) {
      throw ArgumentError('日志容量参数必须为正数。');
    }
  }

  final Directory _directory;
  final int maxBytes;
  final int retainedFiles;
  final int maxPending;
  final String _sessionId = const Uuid().v4();
  Future<void> _tail = Future<void>.value();
  bool _prepared = false;
  int _pending = 0;
  int _writeFailures = 0;
  int _droppedEntries = 0;
  final Set<String> _forgottenRequests = {};

  int get writeFailures => _writeFailures;
  int get droppedEntries => _droppedEntries;
  @override
  bool get enabled => true;

  static final _safeCode = RegExp(
    r'^(processing|asr|speech|media|client|runtime|service_check)\.[a-z0-9_]+(?:\.[a-z0-9_]+)*$',
  );
  static final _uuid = RegExp(
    r'^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$',
  );
  // Existing Rust JobFailure codes, preserved exactly rather than inventing a
  // namespace or accepting arbitrary underscore-separated provider prose.
  static const _queueCodes = {
    'dispatch_ambiguous',
    'provider_rate_limited',
    'provider_not_sent',
    'provider_unavailable',
    'operation_cancelled',
    'processing_requires_review',
    'invalid_payload',
    'service_context_changed',
    'progress_scope_unavailable',
    'cancellation_monitor_unavailable',
    'local_processing_requires_review',
    'invalid_business_result',
    // Exact public local-runtime codes from the shared Rust projection. Never
    // allow arbitrary storage/native namespaces or internal SQLite error text.
    'storage.database_corrupt',
    'native.cuda_probe_response_invalid',
    'native.cuda_worker_unsupported',
    'native.cuda_unavailable',
    'native.cuda_probe_failed',
    'native.cuda_probe_timeout',
    'native.cuda_worker_unavailable',
    'native.cuda_probe_io_failed',
  };
  static final _vendorRequest = RegExp(r'^[0-9a-fA-F]{16,64}$');
  static final _vendorNumber = RegExp(r'^[0-9]{1,12}$');
  static final _wsNumber = RegExp(r'^(?:[0-9]|1[0-5])$');
  // Exact tokens already present in the shared realtime/cloud adapter contract.
  // This is a diagnostic filter, never a provider/retry classifier.
  static const _vendorTokens = {
    'error',
    'auth_error',
    'input_error',
    'invalid_api_key',
    'model_not_found',
    'quota_exceeded',
    'insufficient_quota',
    'rate_limited',
    'rate_limit_exceeded',
    'rate_limit_reached_error',
    'transcriber_error',
    'resource_exhausted',
    'session_time_limit_exceeded',
    'chunk_size_exceeded',
    'queue_overflow',
    'exceeded_current_quota_error',
    'accountquotaexceeded',
    'modelaccounttpdratelimitexceeded',
    'accountoverdueerror',
    'operationdenied.serviceoverdue',
    'billing_error',
    'quotaexceeded',
    'quotaexceeded.agentplanquotaexceeded',
    'setlimitexceeded',
    'engine_overloaded_error',
    'ratelimitexceeded.endpointtpmexceeded',
    'serveroverloaded',
  };
  static const _wsTokens = {
    'error',
    'auth_error',
    'input_error',
    'quota_exceeded',
    'rate_limited',
    'transcriber_error',
    'resource_exhausted',
    'session_time_limit_exceeded',
    'chunk_size_exceeded',
    'queue_overflow',
  };
  static bool _entire(RegExp pattern, String value) =>
      pattern.matchAsPrefix(value)?.end == value.length;

  static final _ownedName = RegExp(r'^runtime(?:\.([1-9][0-9]*))?\.jsonl$');

  File _file(int index) =>
      File('${_directory.path}/runtime${index == 0 ? '' : '.$index'}.jsonl');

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
    if (requestId != null &&
        _entire(_uuid, requestId) &&
        _forgottenRequests.contains(requestId.toLowerCase())) {
      return;
    }
    if (_pending >= maxPending) {
      _droppedEntries++;
      return;
    }
    final semanticCode =
        code != null &&
            code.length <= 96 &&
            (_entire(_safeCode, code) || _queueCodes.contains(code))
        ? code
        : event._defaultCode;
    // Deliberately no free-form message, map, source, credential or path input.
    final bytes = utf8.encode(
      '${jsonEncode({
        'schema': 1,
        'utc': DateTime.now().toUtc().toIso8601String(),
        'session_id': _sessionId,
        'level': event._level,
        'event': event._wireName,
        'code': semanticCode,
        if (requestId != null && _entire(_uuid, requestId)) 'request_id': requestId,
        if (httpStatus != null && httpStatus >= 100 && httpStatus <= 599) 'http_status': httpStatus,
        if (vendorRequestId != null && (_entire(_uuid, vendorRequestId) || _entire(_vendorRequest, vendorRequestId))) 'vendor_request_id': vendorRequestId,
        if (vendorCode != null && vendorCode.length <= 64 && (_entire(_vendorNumber, vendorCode) || _vendorTokens.contains(vendorCode.toLowerCase()))) 'vendor_code': vendorCode,
        if (wsCloseCode != null && wsCloseCode >= 1000 && wsCloseCode <= 4999) 'ws_close_code': wsCloseCode,
        if (wsMessageType != null && (_entire(_wsNumber, wsMessageType) || _wsTokens.contains(wsMessageType))) 'ws_message_type': wsMessageType,
        if (event == ClientLogEvent.playbackFailed && const {'command', 'confirmation', 'unknown'}.contains(pausePhase)) 'pause_phase': pausePhase,
        if (event == ClientLogEvent.playbackFailed && pauseElapsedMs != null && pauseElapsedMs >= 0 && pauseElapsedMs <= 600000) 'pause_elapsed_ms': pauseElapsedMs,
        if (event == ClientLogEvent.playbackFailed && const {'timeout', 'io', 'unconfirmed'}.contains(pauseFailureKind)) 'pause_failure_kind': pauseFailureKind,
      })}\n',
    );
    if (bytes.length > maxBytes) {
      _droppedEntries++;
      return;
    }
    _pending++;
    _tail = _tail.then((_) async {
      try {
        await _append(bytes);
      } catch (_) {
        // Diagnostics never turn a successful operation into a business error.
        // Do not stringify or log the filesystem exception, which carries paths.
        _writeFailures++;
        _prepared = false;
      } finally {
        _pending--;
      }
    });
  }

  Future<void> _prepare() async {
    if (_prepared) return;
    await _directory.create(recursive: true);
    // Only this module's fixed filenames are owned. A reduced retention/size
    // setting on restart also removes obsolete oversized owned files.
    await for (final entity in _directory.list(followLinks: false)) {
      if (entity is! File) continue;
      final match = _ownedName.firstMatch(entity.uri.pathSegments.last);
      if (match == null) continue;
      final index = int.tryParse(match.group(1) ?? '0');
      if (index == null ||
          index >= retainedFiles ||
          await entity.length() > maxBytes) {
        await entity.delete();
      }
    }
    _prepared = true;
  }

  Future<void> _append(List<int> bytes) async {
    await _prepare();
    final active = _file(0);
    final length = await active.exists() ? await active.length() : 0;
    if (length + bytes.length > maxBytes) {
      if (retainedFiles == 1) {
        await active.delete();
      } else {
        for (var index = retainedFiles - 1; index >= 1; index--) {
          final destination = _file(index);
          if (await destination.exists()) await destination.delete();
          final source = _file(index - 1);
          if (await source.exists()) await source.rename(destination.path);
        }
      }
    }
    await active.writeAsBytes(bytes, mode: FileMode.append, flush: true);
  }

  @override
  Future<bool> forgetTask(String requestId) {
    if (!_entire(_uuid, requestId)) return Future<bool>.value(false);
    final key = requestId.toLowerCase();
    // Fence future callbacks immediately. Already accepted writes finish before
    // the purge through the same queue used by record(), read() and rotation.
    _forgottenRequests.add(key);
    final forgetting = _tail.then((_) async {
      try {
        final type = await FileSystemEntity.type(
          _directory.path,
          followLinks: false,
        );
        if (type == FileSystemEntityType.notFound) return true;
        if (type != FileSystemEntityType.directory) return false;
        await for (final entity in _directory.list(followLinks: false)) {
          if (entity is! File ||
              !_entire(_ownedName, entity.uri.pathSegments.last)) {
            continue;
          }
          if (await entity.length() > maxBytes) return false;
          final original = await entity.readAsString();
          final retained = StringBuffer();
          var offset = 0;
          var changed = false;
          while (offset < original.length) {
            final newline = original.indexOf('\n', offset);
            final end = newline < 0 ? original.length : newline + 1;
            final line = original.substring(offset, end);
            var matches = false;
            try {
              final value = jsonDecode(line);
              if (value is Map && value['request_id'] is String) {
                matches = (value['request_id'] as String).toLowerCase() == key;
              }
            } on FormatException {
              // A partial or malformed line cannot be attributed to this task.
            }
            if (matches) {
              changed = true;
            } else {
              retained.write(line);
            }
            offset = end;
          }
          if (!changed) continue;
          final temporary = File(
            '${entity.path}.forget-${const Uuid().v4()}.tmp',
          );
          try {
            await temporary.create(exclusive: true);
            await temporary.writeAsString(retained.toString(), flush: true);
            await temporary.rename(entity.path);
          } finally {
            if (await temporary.exists()) await temporary.delete();
          }
        }
        return true;
      } catch (_) {
        // Diagnostic cleanup cannot reverse the shared business deletion.
        return false;
      }
    });
    _tail = forgetting.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return forgetting;
  }

  @override
  Future<String> read() {
    // Queue the read itself: future record() calls cannot rotate files while
    // this snapshot is being read. It includes all records accepted before it.
    final reading = _tail.then((_) async {
      try {
        final type = await FileSystemEntity.type(_directory.path);
        if (type == FileSystemEntityType.notFound) return '';
        if (type != FileSystemEntityType.directory) {
          throw const ClientRuntimeLogReadFailure();
        }
        final result = StringBuffer();
        for (var index = retainedFiles - 1; index >= 0; index--) {
          final file = _file(index);
          if (!await file.exists()) continue;
          if (await file.length() > maxBytes) {
            throw const ClientRuntimeLogReadFailure();
          }
          result.write(await file.readAsString());
        }
        return result.toString();
      } catch (_) {
        throw const ClientRuntimeLogReadFailure();
      }
    });
    // Keep a failed export/read from poisoning subsequent best-effort writes.
    _tail = reading.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return reading;
  }
}

extension on ClientLogEvent {
  String get _wireName => switch (this) {
    ClientLogEvent.sessionStarted => 'session_started',
    ClientLogEvent.sessionStartFailed => 'session_start_failed',
    ClientLogEvent.runtimeFailure => 'runtime_failure',
    ClientLogEvent.progressReadFailed => 'progress_read_failed',
    ClientLogEvent.commandAccepted => 'command_accepted',
    ClientLogEvent.taskFailed => 'task_failed',
    ClientLogEvent.settingsSaved => 'settings_saved',
    ClientLogEvent.settingsSaveFailed => 'settings_save_failed',
    ClientLogEvent.serviceCheckFailed => 'service_check_failed',
    ClientLogEvent.playbackFailed => 'playback_failed',
    ClientLogEvent.playbackDiagnostic => 'playback_diagnostic',
    ClientLogEvent.closeRequested => 'close_requested',
    ClientLogEvent.closeFailed => 'close_failed',
    ClientLogEvent.sessionClosed => 'session_closed',
    ClientLogEvent.recordingStarted => 'recording_started',
    ClientLogEvent.recordingStopped => 'recording_stopped',
    ClientLogEvent.recordingFailed => 'recording_failed',
    ClientLogEvent.noTranscript => 'no_transcript',
  };

  String get _defaultCode => switch (this) {
    ClientLogEvent.runtimeFailure => 'runtime.failure',
    ClientLogEvent.taskFailed => 'processing.task_failed',
    ClientLogEvent.playbackFailed => 'media.playback_failed',
    ClientLogEvent.noTranscript => 'asr.no_transcript',
    _ => 'client.$_wireName',
  };

  String get _level => switch (this) {
    ClientLogEvent.sessionStartFailed ||
    ClientLogEvent.runtimeFailure ||
    ClientLogEvent.taskFailed ||
    ClientLogEvent.settingsSaveFailed ||
    ClientLogEvent.serviceCheckFailed ||
    ClientLogEvent.playbackFailed ||
    ClientLogEvent.closeFailed ||
    ClientLogEvent.recordingFailed => 'error',
    ClientLogEvent.progressReadFailed => 'warning',
    _ => 'info',
  };
}
