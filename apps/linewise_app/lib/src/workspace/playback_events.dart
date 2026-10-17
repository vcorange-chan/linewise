/// Identity issued by the shared playback state, captured before native IO.
class PlaybackBinding {
  const PlaybackBinding(this.materialId, this.generation, this.playUntilMs);
  final String materialId;
  final int generation;
  final int? playUntilMs;

  static PlaybackBinding? fromView(Map<String, dynamic> view) {
    final material = view['material_id'];
    final generation = view['generation'];
    if (material is! String || generation is! int) return null;
    return PlaybackBinding(material, generation, view['play_until_ms'] as int?);
  }

  bool sameGeneration(PlaybackBinding? other) =>
      other != null &&
      materialId == other.materialId &&
      generation == other.generation;
}

/// Native completion reports the issued range, never an invented audio clock.
class PlaybackDeviceEvent {
  const PlaybackDeviceEvent.clock(this.binding, int position)
    : positionMs = position,
      ended = false;
  const PlaybackDeviceEvent.ended(this.binding)
    : positionMs = null,
      ended = true;
  final PlaybackBinding binding;
  final int? positionMs;
  final bool ended;

  Map<String, dynamic> get intent => ended
      ? {
          'ended': {
            'generation': binding.generation,
            'play_until_ms': binding.playUntilMs,
          },
        }
      : {
          'clock': {
            'generation': binding.generation,
            'position_ms': positionMs,
          },
        };
}
