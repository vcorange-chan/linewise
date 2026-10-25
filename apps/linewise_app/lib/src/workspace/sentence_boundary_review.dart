import 'dart:async';

import 'package:flutter/material.dart';

import 'alignment_audition.dart';

/// Rendering and preview transport only. Rust owns draft ranges and validation.
class SentenceBoundaryReviewDialog extends StatefulWidget {
  const SentenceBoundaryReviewDialog({
    super.key,
    required this.load,
    required this.adjust,
    required this.listen,
    required this.save,
    required this.closePreview,
    required this.isCurrent,
  });

  final Future<Map<String, dynamic>> Function() load;
  final Future<Map<String, dynamic>> Function(
    Map<String, dynamic> draft,
    String edge,
    String direction,
  )
  adjust;
  final Future<AlignmentAudition> Function(Map<String, dynamic> draft) listen;
  final Future<void> Function(Map<String, dynamic> draft) save;
  final Future<void> Function() closePreview;
  final bool Function() isCurrent;

  @override
  State<SentenceBoundaryReviewDialog> createState() =>
      _SentenceBoundaryReviewDialogState();
}

String _time(int milliseconds) {
  final minutes = milliseconds ~/ 60000;
  final seconds = milliseconds ~/ 1000 % 60;
  final fraction = milliseconds % 1000;
  return '${minutes.toString().padLeft(2, '0')}:'
      '${seconds.toString().padLeft(2, '0')}.'
      '${fraction.toString().padLeft(3, '0')}';
}

class _SentenceBoundaryReviewDialogState
    extends State<SentenceBoundaryReviewDialog> {
  Map<String, dynamic>? _view;
  Map<String, dynamic>? get _draft => _view?['draft'] is Map
      ? Map<String, dynamic>.from(_view!['draft'] as Map)
      : null;
  AlignmentAudition? _preview;
  bool _busy = true;
  bool _saving = false;
  bool _closing = false;
  bool _canPop = false;
  int _revision = 0;
  String? _error;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  bool get _current => mounted && !_closing && widget.isCurrent();

  Future<void> _load() async {
    try {
      final draft = await widget.load();
      if (!_current) return;
      setState(() => _view = Map<String, dynamic>.from(draft));
    } catch (_) {
      if (_current) {
        setState(() => _error = '暂时无法读取本句范围，请关闭后重试。');
      }
    } finally {
      if (_current) setState(() => _busy = false);
    }
  }

  void _previewChanged() {
    if (mounted) setState(() {});
  }

  void _watch(AlignmentAudition preview) {
    if (identical(preview, _preview)) return;
    _preview?.removeListener(_previewChanged);
    _preview = preview..addListener(_previewChanged);
  }

  Future<void> _adjust(String edge, String direction) async {
    final draft = _draft;
    if (!_current || _busy || draft == null) return;
    final revision = ++_revision;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.closePreview();
      if (!_current || revision != _revision) return;
      final next = await widget.adjust(draft, edge, direction);
      if (!_current || revision != _revision) return;
      setState(() => _view = Map<String, dynamic>.from(next));
    } catch (_) {
      if (_current && revision == _revision) {
        setState(() => _error = '调整未完成，当前显示范围已保留。请重试。');
      }
    } finally {
      if (_current && revision == _revision) setState(() => _busy = false);
    }
  }

  Future<void> _listen() async {
    final draft = _draft;
    if (!_current || _busy || draft == null) return;
    final revision = ++_revision;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final preview = await widget.listen(draft);
      if (!_current || revision != _revision) {
        await preview.close();
        return;
      }
      _watch(preview);
    } catch (_) {
      if (_current && revision == _revision) {
        setState(() => _error = '本次试听未开始，请重试；已保存句界未改动。');
      }
    } finally {
      if (_current && revision == _revision) setState(() => _busy = false);
    }
  }

  Future<void> _pause() async {
    if (!_current || _busy) return;
    try {
      await _preview?.intent({'pause': <String, dynamic>{}});
    } catch (_) {
      if (_current) setState(() => _error = '试听暂停尚未确认，请重试。');
    }
  }

  Future<void> _save() async {
    final draft = _draft;
    if (!_current || _busy || draft == null) return;
    setState(() {
      _busy = true;
      _saving = true;
      _error = null;
    });
    try {
      await widget.closePreview();
      if (!_current) return;
      await widget.save(draft);
      if (_current) await _close(true);
    } catch (_) {
      if (_current) setState(() => _error = '句界尚未确认保存，请保留当前窗口并重试。');
    } finally {
      if (_current) {
        setState(() {
          _busy = false;
          _saving = false;
        });
      }
    }
  }

  Future<void> _close(bool saved) async {
    if (_closing) return;
    _closing = true;
    _revision++;
    if (mounted) setState(() {});
    try {
      await widget.closePreview();
      if (!mounted) return;
      setState(() => _canPop = true);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) Navigator.of(context).pop(saved);
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _closing = false;
        _error = '试听关闭尚未确认，请再点一次取消。';
      });
    }
  }

  @override
  void dispose() {
    _revision++;
    _preview?.removeListener(_previewChanged);
    unawaited(widget.closePreview());
    super.dispose();
  }

  Widget _boundary(String edge, String label) {
    final draft = _draft!;
    final flags = ((_view?['adjustments'] as Map?)?[edge] as Map?) ?? const {};
    final time = draft['${edge}_ms'] as int;
    return Padding(
      padding: const EdgeInsets.only(bottom: 18),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            '$label  ${_time(time)}',
            key: ValueKey('boundary-$edge-value'),
            style: const TextStyle(fontWeight: FontWeight.w700),
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              for (final direction in const ['earlier', 'later'])
                OutlinedButton.icon(
                  key: ValueKey('boundary-$edge-$direction'),
                  onPressed:
                      !_busy &&
                          !_closing &&
                          widget.isCurrent() &&
                          flags[direction] == true
                      ? () => _adjust(edge, direction)
                      : null,
                  icon: Icon(
                    direction == 'earlier'
                        ? Icons.arrow_back
                        : Icons.arrow_forward,
                  ),
                  label: Text(
                    direction == 'earlier' ? '$label提前0.3秒' : '$label延后0.3秒',
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final draft = _draft;
    final available = !_busy && !_closing && widget.isCurrent();
    return PopScope(
      canPop: _canPop,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && !_saving) unawaited(_close(false));
      },
      child: AlertDialog(
        key: const ValueKey('sentence-boundary-dialog'),
        insetPadding: const EdgeInsets.all(16),
        title: const Text('调整句首／句尾'),
        content: SizedBox(
          width: 520,
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Text('每次调整0.3秒，可试听原声范围后保存。\n此处试听原声；保存后沿用课程当前音轨和新范围。'),
                const SizedBox(height: 14),
                if (_busy) const LinearProgressIndicator(),
                if (draft != null) ...[
                  Text(
                    '原范围：${_time(draft['original_start_ms'] as int)} — ${_time(draft['original_end_ms'] as int)}',
                  ),
                  const SizedBox(height: 14),
                  _boundary('start', '句首'),
                  _boundary('end', '句尾'),
                  for (final warning in _view?['warnings'] as List? ?? const [])
                    Text(warning as String),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      FilledButton.icon(
                        key: const ValueKey('boundary-listen'),
                        onPressed: available && _view?['can_preview'] == true
                            ? _listen
                            : null,
                        icon: const Icon(Icons.play_arrow),
                        label: const Text('试听原声范围'),
                      ),
                      OutlinedButton.icon(
                        key: const ValueKey('boundary-pause'),
                        onPressed: available && _preview?.playing == true
                            ? _pause
                            : null,
                        icon: const Icon(Icons.pause),
                        label: const Text('暂停试听'),
                      ),
                    ],
                  ),
                ],
                if (_error != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 12),
                    child: Text(_error!, key: const ValueKey('boundary-error')),
                  ),
              ],
            ),
          ),
        ),
        actions: [
          TextButton(
            key: const ValueKey('boundary-cancel'),
            onPressed: _saving || _closing ? null : () => _close(false),
            child: const Text('取消'),
          ),
          FilledButton(
            key: const ValueKey('boundary-save'),
            onPressed: available && _view?['can_save'] == true ? _save : null,
            child: const Text('保存句界'),
          ),
        ],
      ),
    );
  }
}
