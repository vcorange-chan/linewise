import 'dart:async';

const nativePauseUnconfirmedNotice = '播放器暂停状态暂未确认，已阻止继续播放。请稍后重试播放，仍失败时再重启应用。';

abstract interface class NativePausePort {
  Future<void> pause();
  Future<String?> readPause();
}

class NativeCommandSuperseded implements Exception {
  const NativeCommandSuperseded();
}

class NativePauseUnconfirmed implements Exception {
  const NativePauseUnconfirmed({
    this.phase = 'unknown',
    this.elapsedMs = 0,
    this.failureKind = 'unconfirmed',
  });
  final String phase;
  final int elapsedMs;
  final String failureKind;
  @override
  String toString() =>
      'Native pause could not be confirmed ($phase, ${elapsedMs}ms)';
}

/// One native command executor. A stale command may already have taken effect;
/// its compensating pause is acknowledged before the next command may run.
/// pause=yes confirms native state, never physical audio-buffer drainage.
class NativePlaybackCommandBroker {
  NativePlaybackCommandBroker(
    this.port, {
    this.pauseTimeout = const Duration(milliseconds: 400),
    this.commandTimeout = const Duration(seconds: 5),
  });
  final NativePausePort port;
  final Duration pauseTimeout;
  final Duration commandTimeout;
  Future<void> _tail = Future.value();
  final Set<Future<dynamic>> _pendingNative = {};
  int _epoch = 0;
  NativePauseUnconfirmed? _pauseFailure;
  int? _pauseFailureEpoch;
  int get epoch => _epoch;
  int invalidate() => ++_epoch;
  bool isCurrent(int epoch) => epoch == _epoch;
  void check(int epoch) {
    if (!isCurrent(epoch)) throw const NativeCommandSuperseded();
  }

  Future<T> observe<T>(int epoch, Future<T> Function() read) async {
    check(epoch);
    final value = await read();
    check(epoch);
    return value;
  }

  Future<T> run<T>(int epoch, Future<T> Function() command) =>
      _enqueue(epoch, command);

  Future<T> _enqueue<T>(
    int epoch,
    Future<T> Function() command, {
    bool recoveryPause = false,
  }) {
    final task = _tail.then<T>((_) async {
      check(epoch);
      if (_pauseFailure != null &&
          (!recoveryPause ||
              epoch <= _pauseFailureEpoch! ||
              _pendingNative.isNotEmpty)) {
        throw _pauseFailure!;
      }
      final T value;
      try {
        value = await command();
      } catch (error, stack) {
        if (error is NativePauseUnconfirmed) rethrow;
        await _pauseConfirmed(epoch);
        if (!isCurrent(epoch)) throw const NativeCommandSuperseded();
        Error.throwWithStackTrace(error, stack);
      }
      if (!isCurrent(epoch)) {
        await _pauseConfirmed(epoch);
        throw const NativeCommandSuperseded();
      }
      return value;
    });
    _tail = task.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return task;
  }

  // Only an explicit pause in a newer generation may recover a failed pause.
  // Never overlap native IO that merely timed out, and never clear this gate
  // by invalidation alone. Queued commands retain their original generation.
  Future<void> pause(int epoch) =>
      _enqueue(epoch, () => _pauseConfirmed(epoch), recoveryPause: true);
  Future<void> drain() async {
    await _tail;
    // A timeout does not cancel libmpv initialization/property IO. Do not free
    // its native handle while one of those futures can still resume against it.
    while (_pendingNative.isNotEmpty) {
      await Future.wait(
        _pendingNative
            .map(
              (future) => future.then<void>(
                (_) {},
                onError: (Object _, StackTrace _) {},
              ),
            )
            .toList(),
      );
    }
  }

  Future<T> _track<T>(Future<T> future) {
    _pendingNative.add(future);
    future.then<void>(
      (_) {
        _pendingNative.remove(future);
      },
      onError: (Object _, StackTrace _) {
        _pendingNative.remove(future);
      },
    );
    return future;
  }

  Future<void> _pauseConfirmed(int epoch) async {
    final elapsed = Stopwatch()..start();
    var phase = 'command';
    try {
      // media_kit waits for player/video-controller cold initialization before
      // issuing pause. The confirmation deadline starts after command response.
      await _track(port.pause()).timeout(commandTimeout);
      phase = 'confirmation';
      final deadline = Stopwatch()..start();
      while (deadline.elapsed < pauseTimeout) {
        final remaining = pauseTimeout - deadline.elapsed;
        if (await _track(port.readPause()).timeout(remaining) == 'yes') {
          _pauseFailure = null;
          _pauseFailureEpoch = null;
          return;
        }
        final remainingDelay = pauseTimeout - deadline.elapsed;
        if (remainingDelay <= Duration.zero) break;
        await Future<void>.delayed(
          remainingDelay < const Duration(milliseconds: 5)
              ? remainingDelay
              : const Duration(milliseconds: 5),
        );
      }
    } catch (error) {
      _pauseFailureEpoch = epoch;
      _pauseFailure ??= NativePauseUnconfirmed(
        phase: phase,
        elapsedMs: elapsed.elapsedMilliseconds,
        failureKind: error is TimeoutException ? 'timeout' : 'io',
      );
      throw _pauseFailure!;
    }
    _pauseFailureEpoch = epoch;
    _pauseFailure ??= NativePauseUnconfirmed(
      phase: phase,
      elapsedMs: elapsed.elapsedMilliseconds,
    );
    throw _pauseFailure!;
  }
}
