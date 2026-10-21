import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../workspace/client_runtime_log.dart';
import '../workspace/realtime_dictation.dart';

class VoiceAnswerInput extends StatefulWidget {
  const VoiceAnswerInput({
    super.key,
    required this.controller,
    this.api,
    this.enabled = true,
    this.recorder,
    this.onActiveChanged,
    this.runtimeLog = const NoopClientRuntimeLog(),
    this.technicalDetails = true,
  });
  final TextEditingController controller;
  final RealtimeDictationApi? api;
  final bool enabled;
  final DictationRecorder? recorder;
  final ValueChanged<bool>? onActiveChanged;
  final ClientRuntimeLog runtimeLog;
  final bool technicalDetails;

  @override
  State<VoiceAnswerInput> createState() => _VoiceAnswerInputState();
}

class _VoiceAnswerInputState extends State<VoiceAnswerInput>
    with WidgetsBindingObserver {
  RealtimeDictation? _dictation;
  int _revision = 0;
  String _prefix = '';
  String _lastApplied = '';
  bool _manualEdit = false;
  bool _applying = false;
  bool _wasActive = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    widget.controller.addListener(_edited);
    _createDictation();
  }

  void _createDictation() {
    final api = widget.api;
    if (api == null) return;
    _dictation = RealtimeDictation(
      api: api,
      recorder: widget.recorder ?? NativeDictationRecorder(),
      runtimeLog: widget.runtimeLog,
      technicalDetails: widget.technicalDetails,
    )..addListener(_updated);
  }

  @override
  void didUpdateWidget(VoiceAnswerInput oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_edited);
      widget.controller.addListener(_edited);
    }
    if (oldWidget.api != widget.api ||
        oldWidget.recorder != widget.recorder ||
        oldWidget.runtimeLog != widget.runtimeLog ||
        oldWidget.technicalDetails != widget.technicalDetails) {
      _dictation?.removeListener(_updated);
      _dictation?.dispose();
      _dictation = null;
      _revision = 0;
      _createDictation();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      final dictation = _dictation;
      if (dictation != null) unawaited(dictation.cancel());
    }
  }

  void _edited() {
    if (!_applying &&
        _dictation?.active == true &&
        widget.controller.text != _lastApplied) {
      _manualEdit = true;
    }
  }

  String _combined(String transcript) {
    if (_prefix.isEmpty) return transcript;
    if (transcript.isEmpty) return _prefix;
    return '$_prefix $transcript';
  }

  void _apply(String text) {
    _applying = true;
    widget.controller.value = TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: text.length),
    );
    _lastApplied = text;
    _applying = false;
  }

  void _updated() {
    final dictation = _dictation!;
    if (dictation.revision != _revision) {
      _revision = dictation.revision;
      if (!_manualEdit) _apply(_combined(dictation.transcript));
    }
    if (_wasActive != dictation.active) {
      _wasActive = dictation.active;
      widget.onActiveChanged?.call(_wasActive);
    }
    if (mounted) setState(() {});
  }

  void _start() {
    _prefix = widget.controller.text;
    _lastApplied = _prefix;
    _manualEdit = false;
    unawaited(_dictation!.start());
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    widget.controller.removeListener(_edited);
    _dictation?.removeListener(_updated);
    _dictation?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final dictation = _dictation;
    final phase = dictation?.phase ?? DictationPhase.idle;
    final recording = phase == DictationPhase.recording;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        TextField(
          key: const ValueKey('dictation-input'),
          controller: widget.controller,
          minLines: 2,
          maxLines: 5,
          decoration: InputDecoration(
            labelText: '听到什么，写下来',
            border: const OutlineInputBorder(),
            suffixIcon: dictation == null
                ? null
                : IconButton(
                    key: const ValueKey('dictation-microphone'),
                    tooltip: recording ? '停止录音' : '语音输入（最长60秒）',
                    onPressed: recording
                        ? () => unawaited(dictation.finish())
                        : (widget.enabled && phase == DictationPhase.idle
                              ? _start
                              : null),
                    icon: Icon(recording ? Icons.stop : Icons.mic),
                  ),
          ),
        ),
        if (phase != DictationPhase.idle) ...[
          const SizedBox(height: 6),
          if (recording) ...[
            SizedBox(
              key: const ValueKey('dictation-waveform'),
              width: double.infinity,
              height: 44,
              child: CustomPaint(
                painter: _VoiceWaveform(
                  List<double>.of(dictation!.levels),
                  Theme.of(context).colorScheme.primary,
                ),
              ),
            ),
            const SizedBox(height: 4),
          ],
          Text(switch (phase) {
            DictationPhase.starting => '正在准备麦克风…',
            DictationPhase.recording => '录音 ${dictation!.elapsedSeconds}/60秒',
            DictationPhase.finishing => '录音已停止，正在接收文字…',
            DictationPhase.idle => '',
          }),
        ],
        if (_manualEdit && dictation?.transcript.isNotEmpty == true) ...[
          const SizedBox(height: 6),
          Text('已保留手动修改。本次识别：${dictation!.transcript}'),
          TextButton(
            key: const ValueKey('dictation-use-transcript'),
            onPressed: () {
              _manualEdit = false;
              _apply(_combined(dictation.transcript));
              setState(() {});
            },
            child: const Text('采用识别文字'),
          ),
        ],
        if (dictation?.feedback case final feedback?) ...[
          const SizedBox(height: 6),
          Semantics(
            liveRegion: true,
            child: Text(feedback, key: const ValueKey('dictation-feedback')),
          ),
        ],
        if (dictation?.error case final error?) ...[
          const SizedBox(height: 6),
          Text(
            error,
            key: const ValueKey('dictation-error'),
            style: TextStyle(color: Theme.of(context).colorScheme.error),
          ),
        ],
      ],
    );
  }
}

class _VoiceWaveform extends CustomPainter {
  _VoiceWaveform(this.levels, this.color);
  final List<double> levels;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = color
      ..strokeWidth = 2
      ..strokeCap = StrokeCap.round;
    for (var i = 0; i < 24; i++) {
      final index = i - (24 - levels.length);
      final peak = index < 0 ? 0.0 : levels[index];
      // PCM peak is linear full-scale amplitude. A fixed -60..0 dBFS display
      // makes normal speech visible without inventing samples or auto-gain.
      final level = peak <= 0
          ? 0.0
          : ((20 * math.log(peak) / math.ln10 + 60) / 60).clamp(0.0, 1.0);
      final half = (1 + level * (size.height / 2 - 1));
      final x = (i + 0.5) * size.width / 24;
      canvas.drawLine(
        Offset(x, size.height / 2 - half),
        Offset(x, size.height / 2 + half),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(_VoiceWaveform oldDelegate) =>
      color != oldDelegate.color || !listEquals(levels, oldDelegate.levels);
}
