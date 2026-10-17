import 'dart:async';

/// Transport lifetime only. Closing is not a business cancellation or retry.
class WorkspaceClosing implements Exception {
  const WorkspaceClosing();
  @override
  String toString() => 'The local session is closing.';
}

/// Optional ownership capability; callers that only query a workspace need not
/// implement session teardown. Once close starts this owner cannot reopen.
abstract interface class WorkspaceSessionOwner {
  Future<void> closeSession();
}

/// Synchronous admission barrier plus joins for calls already admitted. A
/// successful in-flight response is still returned to its caller unchanged.
class SessionDispatchGate {
  bool _sealed = false;
  final Set<Future<void>> _pending = {};
  bool get sealed => _sealed;

  void check() {
    if (_sealed) throw const WorkspaceClosing();
  }

  void seal() => _sealed = true;

  Future<T> run<T>(Future<T> Function() operation) {
    check();
    final result = Future<T>.sync(operation);
    late final Future<void> joined;
    joined = result.then<void>(
      (_) => _pending.remove(joined),
      onError: (Object _, StackTrace _) => _pending.remove(joined),
    );
    _pending.add(joined);
    return result;
  }

  Future<void> drain() async {
    while (_pending.isNotEmpty) {
      await Future.wait(_pending.toList());
    }
  }
}
