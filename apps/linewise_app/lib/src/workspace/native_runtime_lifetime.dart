/// Platform service transitions only. Queue idleness comes from shared Rust
/// state; a native resource gap between stages is not evidence of queue idle.
class NativeRuntimeLifetime {
  factory NativeRuntimeLifetime({
    required Future<void> Function() start,
    required Future<bool> Function() stop,
  }) => NativeRuntimeLifetime._(start, stop);

  NativeRuntimeLifetime._(this._start, this._stop);

  final Future<void> Function() _start;
  final Future<bool> Function() _stop;
  Future<void> _transition = Future.value();
  int _epoch = 0;
  int _pending = 0;
  bool _owned = false;

  /// Capture immediately before reading the durable queue projection.
  int get epoch => _epoch;

  /// Cleanup responsibility, including a failed start/registration attempt.
  /// This does not assert that foreground admission is currently valid.
  bool get owned => _owned;

  /// Protect the whole admission, including lookup and its final durable ACK.
  /// Business submissions run concurrently; only start/stop transitions queue.
  Future<T> protectSubmission<T>(Future<T> Function() send) async {
    _pending++;
    _epoch++;
    try {
      return await send();
    } finally {
      _pending--;
      // Also invalidate idle snapshots read during admission before its ACK.
      _epoch++;
    }
  }

  Future<void> prepare() => _serialize(() async {
    // Cleanup ownership does not prove that OS foreground admission is still
    // valid. Every visible admission rechecks the actual platform service.
    // The platform can start its service and then fail bridge registration.
    // Retain cleanup responsibility before invoking it, even on exceptions.
    _owned = true;
    _epoch++;
    await _start();
    _epoch++;
  });

  /// A false result includes stale/busy snapshots and unconfirmed native stop.
  /// Exceptions propagate without discarding ownership, allowing a later poll.
  Future<bool> stopIfIdle({
    required bool queueIdle,
    required int observedEpoch,
  }) => _serialize(() async {
    if (!queueIdle || !_owned || _pending != 0 || observedEpoch != _epoch) {
      return false;
    }
    final stopped = await _stop();
    if (stopped) {
      _owned = false;
      _epoch++;
    }
    return stopped;
  });

  Future<T> _serialize<T>(Future<T> Function() action) {
    final result = _transition.then((_) => action());
    _transition = result.then<void>(
      (_) {},
      onError: (Object _, StackTrace _) {},
    );
    return result;
  }
}
