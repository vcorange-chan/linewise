import 'package:flutter/material.dart';

/// Presentation only: Rust resolves the committed time to a sentence and range.
class PlaybackTimeline extends StatefulWidget {
  const PlaybackTimeline({
    super.key,
    required this.materialId,
    required this.generation,
    required this.positionMs,
    required this.durationMs,
    required this.enabled,
    required this.onSeek,
  });
  final String materialId;
  final int generation;
  final int positionMs;
  final int durationMs;
  final bool enabled;
  final Future<void> Function(int positionMs) onSeek;
  @override
  State<PlaybackTimeline> createState() => _PlaybackTimelineState();
}

class _PlaybackTimelineState extends State<PlaybackTimeline> {
  double? _preview;
  int? _dragGeneration;
  int _interaction = 0;
  @override
  void didUpdateWidget(covariant PlaybackTimeline oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.materialId != widget.materialId ||
        oldWidget.generation != widget.generation ||
        oldWidget.durationMs != widget.durationMs ||
        !widget.enabled) {
      _preview = null;
      _dragGeneration = null;
      _interaction++;
    }
  }

  String _time(int ms) {
    final seconds = ms ~/ 1000;
    final minutes = seconds ~/ 60;
    final rest = (seconds % 60).toString().padLeft(2, '0');
    return minutes < 60
        ? '$minutes:$rest'
        : '${minutes ~/ 60}:${(minutes % 60).toString().padLeft(2, '0')}:$rest';
  }

  Future<void> _commit(double value) async {
    if (!widget.enabled || _dragGeneration != widget.generation) return;
    _dragGeneration = null;
    final interaction = ++_interaction;
    final target = value.round();
    setState(() => _preview = value);
    try {
      await widget.onSeek(target);
    } finally {
      if (mounted && interaction == _interaction) {
        setState(() => _preview = null);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final maximum = widget.durationMs > 0 ? widget.durationMs.toDouble() : 1.0;
    final value = (_preview ?? widget.positionMs.toDouble()).clamp(
      0.0,
      maximum,
    );
    final enabled = widget.enabled && widget.durationMs > 0;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          label: '播放进度',
          child: Slider(
            key: const ValueKey('playback-timeline-slider'),
            min: 0,
            max: maximum,
            value: value,
            label: _time(value.round()),
            semanticFormatterCallback: (value) => _time(value.round()),
            onChangeStart: !enabled
                ? null
                : (value) {
                    _dragGeneration = widget.generation;
                    setState(() => _preview = value);
                  },
            onChanged: !enabled
                ? null
                : (value) {
                    if (_dragGeneration == widget.generation) {
                      setState(() => _preview = value);
                    }
                  },
            onChangeEnd: !enabled ? null : _commit,
          ),
        ),
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: [
            Text(
              _time(value.round()),
              key: const ValueKey('playback-timeline-position'),
            ),
            Text(
              widget.durationMs > 0 ? _time(widget.durationMs) : '时长读取中',
              key: const ValueKey('playback-timeline-duration'),
            ),
          ],
        ),
      ],
    );
  }
}
