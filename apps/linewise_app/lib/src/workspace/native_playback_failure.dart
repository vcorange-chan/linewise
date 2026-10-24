/// A decoder log is evidence, not a terminal playback result. This guard only
/// classifies observations for the current native file preparation.
class NativePlaybackFailureGuard {
  int? _epoch;
  Object? _identity;
  String? _source;
  String? _diagnostic;
  bool _preparing = false;
  bool _reported = false;

  void begin(int epoch, Object identity, String source) {
    if (_identity != identity) {
      _reported = false;
      _diagnostic = null;
    }
    _epoch = epoch;
    _identity = identity;
    _source = source;
    _preparing = true;
  }

  void prepared(int epoch) {
    if (_epoch == epoch) _preparing = false;
  }

  void diagnostic(int epoch, String message) {
    if (_epoch == epoch) _diagnostic = message;
  }

  void stop() {
    _epoch = null;
    _identity = null;
    _source = null;
    _diagnostic = null;
    _preparing = false;
    _reported = false;
  }

  String? terminalFailure({
    required int epoch,
    required bool? idle,
    required bool? eof,
    required bool completed,
    required String nativeSource,
  }) {
    if (_epoch != epoch || _source == null || _preparing || _reported) {
      return null;
    }
    if (idle != true || eof == true || completed) return null;
    // Failed opens may have already released their native path. A nonempty
    // different path, however, is not evidence about this requested file.
    if (nativeSource.isNotEmpty && nativeSource != _source) return null;
    if (eof == null && _diagnostic == null) return null;
    _reported = true;
    return _diagnostic ?? 'Native playback exited without reaching EOF';
  }
}
