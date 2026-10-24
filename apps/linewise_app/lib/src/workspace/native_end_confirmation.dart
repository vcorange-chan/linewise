import 'package:media_kit/media_kit.dart';
import 'package:media_kit/ffi/ffi.dart';

/// An acknowledged end write plus the representation produced by this libmpv.
/// end is a relative-time option: DOUBLE is unsupported and STRING/NODE uses
/// C %g, including platform tie rounding. No formatter or time tolerance here.
class NativeEndConfirmation {
  const NativeEndConfirmation(this.issuedEndMs, this.renderedEnd);
  final int? issuedEndMs;
  final String renderedEnd;

  bool matches(int exactIssuedMs, String currentRepresentation) {
    final written = double.tryParse(renderedEnd);
    final current = double.tryParse(currentRepresentation);
    return issuedEndMs == exactIssuedMs &&
        written != null &&
        written.isFinite &&
        written >= 0 &&
        current != null &&
        current.isFinite &&
        current == written;
  }
}

typedef NativeEndWriter = Future<NativeEndConfirmation> Function(
  NativePlayer native,
  int? endMs,
);

/// Reuse this player's existing C binding and handle; no second library/player.
/// media_kit.setProperty discards the native return code, so confirm the actual
/// write result before caching the exact command and its observable rendering.
Future<NativeEndConfirmation> writeNativeEnd(
  NativePlayer native,
  int? endMs,
) async {
  await native.handle;
  if (native.disposed || (endMs != null && endMs < 0)) {
    throw StateError('Native playback range is unavailable');
  }
  final key = 'end'.toNativeUtf8();
  final value = (endMs == null ? 'none' : '${endMs / 1000}').toNativeUtf8();
  try {
    final result = native.mpv.mpv_set_property_string(
      native.ctx,
      key.cast(),
      value.cast(),
    );
    if (result < 0) throw StateError('Native playback range was rejected');
  } finally {
    calloc.free(key);
    calloc.free(value);
  }
  final rendered = await native.getProperty('end');
  final numeric = double.tryParse(rendered);
  if (endMs == null
      ? rendered != 'none'
      : numeric == null || !numeric.isFinite || numeric < 0) {
    throw StateError('Native playback range confirmation is unavailable');
  }
  return NativeEndConfirmation(endMs, rendered);
}
