import 'playback_events.dart';

/// One issued native range, shared by clock polling and EOF notifications.
/// This gate owns delivery only; the shared playback state decides AB/advance.
class NativeRangeEventGate {
  PlaybackBinding? _armed;
  int _scope = 0;
  bool _delivering = false;

  PlaybackBinding? get armed => _armed;

  void arm(PlaybackBinding binding) {
    _scope++;
    _armed = binding;
  }

  void disarm() {
    _scope++;
    _armed = null;
  }

  /// EOF is the sole final-boundary event for a native range. Earlier clocks
  /// still update progress and cross internal sentence boundaries normally.
  bool canEmitClock(PlaybackBinding binding, int positionMs) =>
      identical(binding, _armed) &&
      !_delivering &&
      (binding.playUntilMs == null || positionMs < binding.playUntilMs!);

  /// Admit at most one notification across both native observation entrances.
  /// A failed ACK retains this range; a later observation may retry its event.
  /// An ACK from a superseded arm cannot consume the newly issued range.
  Future<bool> deliver(
    PlaybackBinding binding,
    Future<void> Function() send,
  ) async {
    if (_delivering || !identical(binding, _armed)) return false;
    final scope = _scope;
    _delivering = true;
    try {
      await send();
      if (scope == _scope && identical(binding, _armed)) _armed = null;
      return true;
    } finally {
      _delivering = false;
    }
  }
}
