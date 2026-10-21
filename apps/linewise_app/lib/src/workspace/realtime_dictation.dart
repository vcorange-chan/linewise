import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:record/record.dart';

import 'client_runtime_log.dart';

/// Optional transport capability; provider selection and protocol stay in Rust.
abstract interface class RealtimeDictationApi {
  Future<String> startDictation();
  Future<void> appendDictationAudio(String id, Uint8List pcm);
  Future<void> finishDictation(String id);
  Future<void> cancelDictation(String id);
  Future<List<Map<String, dynamic>>> dictationEvents(String id);
}

/// Only public, credential-redacted service errors cross this boundary.
class RealtimeDictationFailure implements Exception {
  const RealtimeDictationFailure(this.code, this.message);
  final String code;
  final String message;
}

abstract interface class DictationRecorder {
  Future<bool> hasPermission();
  Future<Stream<Uint8List>> start();
  Future<void> stop();
  Future<void> dispose();
}

/// Native recorder commands share one queue, including teardown after a late
/// start. PCM bytes are streamed directly; no temporary recording is uploaded.
class NativeDictationRecorder implements DictationRecorder {
  final AudioRecorder _recorder = AudioRecorder();
  Future<void> _tail = Future<void>.value();

  Future<T> _serial<T>(Future<T> Function() call) {
    final result = _tail.then((_) => call());
    _tail = result.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return result;
  }

  @override
  Future<bool> hasPermission() => _serial(() => _recorder.hasPermission());

  @override
  Future<Stream<Uint8List>> start() => _serial(
    () => _recorder.startStream(
      const RecordConfig(
        encoder: AudioEncoder.pcm16bits,
        sampleRate: 16000,
        numChannels: 1,
      ),
    ),
  );

  @override
  Future<void> stop() => _serial(() async {
    await _recorder.stop();
  });

  @override
  Future<void> dispose() => _serial(_recorder.dispose);
}

enum DictationPhase { idle, starting, recording, finishing }

/// UI lifecycle only: Rust owns transcript aggregation, service selection and
/// session termination. An epoch discards replies from a disposed input.
class RealtimeDictation extends ChangeNotifier {
  RealtimeDictation({
    required this.api,
    required this.recorder,
    this.runtimeLog = const NoopClientRuntimeLog(),
    this.technicalDetails = true,
  });
  final RealtimeDictationApi api;
  final DictationRecorder recorder;
  final ClientRuntimeLog runtimeLog;
  final bool technicalDetails;
  DictationPhase phase = DictationPhase.idle;
  String? error;
  String? feedback;
  String transcript = '';
  int revision = 0;
  int elapsedSeconds = 0;
  final List<double> levels = [];
  bool get active => phase != DictationPhase.idle;

  Future<void> _commands = Future<void>.value();
  Future<void>? _audioPump;
  Timer? _poll;
  Timer? _limit;
  Timer? _elapsed;
  String? _id;
  int _epoch = 0;
  int _lastSequence = 0;
  bool _polling = false;
  bool _closed = false;
  bool _acceptAudio = false;
  bool _recordingLogged = false;
  StreamSubscription<Uint8List>? _audioSubscription;
  Completer<void>? _audioDone;
  Future<void> _audioSending = Future<void>.value();

  bool _current(int epoch) => !_closed && epoch == _epoch;
  void _changed() {
    if (!_closed) notifyListeners();
  }

  Future<void> _queue(Future<void> Function() action) {
    final next = _commands.then((_) => action());
    _commands = next.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return next;
  }

  Future<void> start() {
    if (_closed || active) return Future<void>.value();
    final epoch = ++_epoch;
    phase = DictationPhase.starting;
    error = null;
    feedback = null;
    transcript = '';
    elapsedSeconds = 0;
    levels.clear();
    _lastSequence = 0;
    _polling = false;
    _changed();
    return _queue(() async {
      try {
        if (!await recorder.hasPermission()) {
          throw const RealtimeDictationFailure(
            'microphone_permission_denied',
            '未获得麦克风权限，请在系统设置中允许录音后重试。',
          );
        }
        if (!_current(epoch)) return;
        final id = await api.startDictation();
        _id = id;
        if (!_current(epoch)) return;
        final stream = await recorder.start();
        if (!_current(epoch)) return;
        _acceptAudio = true;
        _audioPump = _consumeAudio(stream, id, epoch);
        phase = DictationPhase.recording;
        _recordingLogged = true;
        _record(ClientLogEvent.recordingStarted);
        _poll = Timer.periodic(const Duration(milliseconds: 150), (_) {
          unawaited(_readEvents(id, epoch));
        });
        _limit = Timer(const Duration(seconds: 60), () => unawaited(finish()));
        _elapsed = Timer.periodic(const Duration(seconds: 1), (_) {
          if (_current(epoch) && phase == DictationPhase.recording) {
            elapsedSeconds++;
            _changed();
          }
        });
        _changed();
      } catch (failure) {
        if (_current(epoch)) {
          _setError(failure);
          await _release();
          if (_current(epoch)) {
            phase = DictationPhase.idle;
            _changed();
          }
        }
      }
    });
  }

  Future<void> _consumeAudio(
    Stream<Uint8List> stream,
    String id,
    int epoch,
  ) async {
    final done = Completer<void>();
    _audioDone = done;
    _audioSending = Future<void>.value();
    int? carry;
    _audioSubscription = stream.listen(
      (bytes) {
        _audioSubscription?.pause();
        _audioSending = _audioSending
            .then((_) async {
              if (!_current(epoch) || !_acceptAudio) return;
              final pcm = carry == null
                  ? bytes
                  : (Uint8List(bytes.length + 1)
                      ..[0] = carry!
                      ..setRange(1, bytes.length + 1, bytes));
              final count = pcm.length - pcm.length % 2;
              carry = count == pcm.length ? null : pcm.last;
              if (count > 0) {
                var peak = 0;
                for (var i = 0; i < count; i += 2) {
                  final raw = pcm[i] | (pcm[i + 1] << 8);
                  final sample = (raw >= 32768 ? raw - 65536 : raw).abs();
                  if (sample > peak) peak = sample;
                }
                levels.add(peak / 32768);
                if (levels.length > 24) levels.removeAt(0);
                _changed();
                for (var offset = 0; offset < count; offset += 3200) {
                  if (!_current(epoch) || !_acceptAudio) return;
                  final end = (offset + 3200).clamp(0, count);
                  await api.appendDictationAudio(
                    id,
                    Uint8List.sublistView(pcm, offset, end),
                  );
                }
              }
            })
            .then<void>(
              (_) => _audioSubscription?.resume(),
              onError: (Object failure, StackTrace stack) {
                if (!done.isCompleted) done.completeError(failure, stack);
                _audioSubscription?.cancel();
              },
            );
      },
      onError: (Object failure, StackTrace stack) {
        if (!done.isCompleted) done.completeError(failure, stack);
      },
      onDone: () async {
        await _audioSending;
        if (!done.isCompleted) {
          if (carry != null) {
            done.completeError(
              const RealtimeDictationFailure(
                'microphone_invalid_pcm',
                '麦克风返回了不完整的音频数据，请重试。',
              ),
            );
          } else {
            done.complete();
            if (_current(epoch) && phase == DictationPhase.recording) {
              unawaited(finish());
            }
          }
        }
      },
    );
    try {
      await done.future;
    } catch (failure) {
      if (_current(epoch)) {
        _setError(failure);
        unawaited(cancel(keepError: true));
      }
    }
  }

  Future<void> finish() {
    if (_closed || phase != DictationPhase.recording) {
      return Future<void>.value();
    }
    final epoch = _epoch;
    final id = _id!;
    phase = DictationPhase.finishing;
    _limit?.cancel();
    _elapsed?.cancel();
    _changed();
    return _queue(() async {
      try {
        // stop closes the PCM stream; send its final real bytes before commit.
        await recorder.stop();
        _recordStopped();
        await _audioPump;
        if (!_current(epoch)) return;
        _acceptAudio = false;
        await api.finishDictation(id);
      } catch (failure) {
        if (_current(epoch)) {
          _setError(failure);
          unawaited(cancel(keepError: true));
        }
      }
    });
  }

  Future<void> _readEvents(String id, int epoch) async {
    if (_polling || !_current(epoch)) return;
    _polling = true;
    try {
      final events = await api.dictationEvents(id);
      if (!_current(epoch)) return;
      for (final event in events) {
        final sequence = (event['seq'] as num?)?.toInt() ?? 0;
        if (sequence <= _lastSequence) continue;
        _lastSequence = sequence;
        switch (event['kind']) {
          case 'draft_replace':
          case 'completed':
            transcript = event['text'] as String? ?? '';
            revision++;
            _changed();
            if (event['kind'] == 'completed') {
              unawaited(cancel());
              return;
            }
          case 'failed':
            _presentFailure(
              code: event['code'] as String?,
              detailedMessage: _serviceFailureMessage(event),
              vendorRequestId: event['request_id'] as String?,
              vendorCode: event['code'] as String?,
              httpStatus: event['http_status'] as int?,
              wsCloseCode: event['ws_close_code'] as int?,
              wsMessageType: event['ws_message_type'] as String?,
            );
            unawaited(cancel(keepError: true));
            return;
        }
      }
    } catch (failure) {
      if (_current(epoch)) {
        _setError(failure);
        unawaited(cancel(keepError: true));
      }
    } finally {
      _polling = false;
    }
  }

  void _setError(Object failure) {
    final message = switch (failure) {
      RealtimeDictationFailure(
        code: 'speech.dictation_not_configured' || 'speech.not_configured',
      ) =>
        '尚未选择实时听写服务。请到设置的“听写答题语音输入”中选择实时听写模型并保存。',
      RealtimeDictationFailure(:final code, :final message) =>
        '$code: $message',
      _ => _retryMessage,
    };
    _presentFailure(
      code: failure is RealtimeDictationFailure ? failure.code : null,
      detailedMessage: message,
    );
  }

  void _presentFailure({
    required String? code,
    required String detailedMessage,
    String? vendorRequestId,
    String? vendorCode,
    int? httpStatus,
    int? wsCloseCode,
    String? wsMessageType,
  }) {
    final noTranscript = code == 'asr.no_transcript';
    feedback = noTranscript ? _noTranscriptMessage : null;
    error = noTranscript
        ? null
        : (technicalDetails ? detailedMessage : _retryMessage);
    _record(
      noTranscript
          ? ClientLogEvent.noTranscript
          : ClientLogEvent.recordingFailed,
      code: code,
      vendorRequestId: vendorRequestId,
      vendorCode: vendorCode,
      httpStatus: httpStatus,
      wsCloseCode: wsCloseCode,
      wsMessageType: wsMessageType,
    );
    _changed();
  }

  void _recordStopped() {
    if (!_recordingLogged) return;
    _recordingLogged = false;
    _record(ClientLogEvent.recordingStopped);
  }

  void _record(
    ClientLogEvent event, {
    String? code,
    String? vendorRequestId,
    String? vendorCode,
    int? httpStatus,
    int? wsCloseCode,
    String? wsMessageType,
  }) {
    try {
      runtimeLog.record(
        event,
        code: code,
        vendorRequestId: vendorRequestId,
        vendorCode: vendorCode,
        httpStatus: httpStatus,
        wsCloseCode: wsCloseCode,
        wsMessageType: wsMessageType,
      );
    } catch (_) {
      // Diagnostics cannot interrupt recording or teardown. Do not stringify
      // sink failures: they may contain filesystem paths or other private data.
    }
  }

  Future<void> cancel({bool keepError = false}) {
    ++_epoch;
    _acceptAudio = false;
    _cancelTimers();
    if (!keepError) {
      error = null;
      feedback = null;
    }
    return _queue(() async {
      await _release();
      phase = DictationPhase.idle;
      _changed();
    });
  }

  void _cancelTimers() {
    _poll?.cancel();
    _limit?.cancel();
    _elapsed?.cancel();
  }

  Future<void> _release() async {
    _cancelTimers();
    _acceptAudio = false;
    final id = _id;
    _id = null;
    try {
      await recorder.stop();
      _recordStopped();
    } catch (failure) {
      if (!_closed && error == null) _setError(failure);
    }
    try {
      await _audioSubscription?.cancel();
      _audioSubscription = null;
      await _audioSending;
      if (_audioDone?.isCompleted == false) _audioDone!.complete();
      _audioDone = null;
      await _audioPump;
      _audioPump = null;
    } catch (failure) {
      if (!_closed && error == null) _setError(failure);
    } finally {
      if (id != null) {
        try {
          await api.cancelDictation(id);
        } catch (failure) {
          if (!_closed && error == null) _setError(failure);
        }
      }
    }
  }

  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    ++_epoch;
    _acceptAudio = false;
    _cancelTimers();
    try {
      await _queue(_release);
    } finally {
      await recorder.dispose();
    }
  }

  @override
  void dispose() {
    // A disposed widget has no error surface; close() remains awaitable for
    // explicit owners, while teardown cannot leak an unhandled platform error.
    unawaited(close().catchError((Object _) {}));
    super.dispose();
  }
}

const _retryMessage = '录音或语音服务未完成，请检查麦克风及服务设置后重试。';
const _noTranscriptMessage = '未识别到语音，可重新录音；当前输入已保留。';

/// Presentation only. Status, business code and request ID are extracted and
/// redacted by shared Rust; unknown status is omitted rather than guessed.
String _serviceFailureMessage(Map<String, dynamic> event) {
  final statuses = <String>[
    if (event['http_status'] case final int status) 'HTTP $status',
    if (event['ws_message_type'] case final String type when type.isNotEmpty)
      'WS 消息：$type',
    if (event['ws_close_code'] case final int code) 'WS 关闭码：$code',
  ];
  return [
    if (statuses.isNotEmpty) statuses.join(' · '),
    '${event['code'] ?? 'asr_failed'}: '
        '${event['message'] ?? '语音识别未完成，请重试。'}',
    if (event['request_id'] case final String id when id.isNotEmpty)
      '服务请求编号：$id',
  ].join('\n');
}
