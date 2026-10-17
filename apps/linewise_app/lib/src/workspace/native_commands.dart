import 'dart:async';

abstract interface class NativePausePort {
  Future<void> pause();
  Future<String?> readPause();
}

class NativeCommandSuperseded implements Exception {
  const NativeCommandSuperseded();
}

class NativePauseUnconfirmed implements Exception {
  const NativePauseUnconfirmed();
  @override
  String toString() => 'Native pause could not be confirmed';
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
  bool _pauseUncertain = false;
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

  Future<T> run<T>(int epoch, Future<T> Function() command) {
    final task = _tail.then<T>((_) async {
      check(epoch);
      if (_pauseUncertain) throw const NativePauseUnconfirmed();
      final T value;
      try {
        value = await command();
      } catch (error, stack) {
        if (error is NativePauseUnconfirmed) rethrow;
        await _pauseConfirmed();
        if (!isCurrent(epoch)) throw const NativeCommandSuperseded();
        Error.throwWithStackTrace(error, stack);
      }
      if (!isCurrent(epoch)) {
        await _pauseConfirmed();
        throw const NativeCommandSuperseded();
      }
      return value;
    });
    _tail = task.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return task;
  }

  Future<void> pause(int epoch) => run(epoch, _pauseConfirmed);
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

  Future<void> _pauseConfirmed() async {
    try {
      // media_kit waits for player/video-controller cold initialization before
      // issuing pause. The confirmation deadline starts after command response.
      await _track(port.pause()).timeout(commandTimeout);
      final deadline = Stopwatch()..start();
      while (deadline.elapsed < pauseTimeout) {
        final remaining = pauseTimeout - deadline.elapsed;
        if (await _track(port.readPause()).timeout(remaining) == 'yes') return;
        final remainingDelay = pauseTimeout - deadline.elapsed;
        if (remainingDelay <= Duration.zero) break;
        await Future<void>.delayed(
          remainingDelay < const Duration(milliseconds: 5)
              ? remainingDelay
              : const Duration(milliseconds: 5),
        );
      }
    } catch (_) {
      _pauseUncertain = true;
      throw const NativePauseUnconfirmed();
    }
    _pauseUncertain = true;
    throw const NativePauseUnconfirmed();
  }
}
