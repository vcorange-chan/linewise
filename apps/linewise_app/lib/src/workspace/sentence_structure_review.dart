import 'dart:async';

import 'package:flutter/material.dart';

import 'alignment_audition.dart';

/// Flutter collects the original-text cursor and confirmation; Rust owns rules.
class SentenceStructureReviewDialog extends StatefulWidget {
  const SentenceStructureReviewDialog({
    super.key,
    required this.rawText,
    required this.merge,
    required this.load,
    required this.adjust,
    required this.listen,
    required this.save,
    required this.closePreview,
    required this.isCurrent,
  });
  final String rawText;
  final bool merge;
  final Future<Map<String, dynamic>> Function(int? coordinate) load;
  final Future<Map<String, dynamic>> Function(Map<String, dynamic>, String)
  adjust;
  final Future<AlignmentAudition> Function(Map<String, dynamic>, int) listen;
  final Future<void> Function(Map<String, dynamic>, List<String>) save;
  final Future<void> Function() closePreview;
  final bool Function() isCurrent;
  @override
  State<SentenceStructureReviewDialog> createState() =>
      _SentenceStructureReviewDialogState();
}

/// The native command coordinate counts Unicode scalars, never Dart UTF-16 units.
int? structureSplitCoordinate(String text, int utf16Offset) {
  if (utf16Offset <= 0 || utf16Offset >= text.length) {
    return null;
  }
  final before = text.codeUnitAt(utf16Offset - 1);
  final after = text.codeUnitAt(utf16Offset);
  if (before >= 0xd800 &&
      before <= 0xdbff &&
      after >= 0xdc00 &&
      after <= 0xdfff) {
    return null;
  }
  return text.substring(0, utf16Offset).runes.length;
}

class _SentenceStructureReviewDialogState
    extends State<SentenceStructureReviewDialog> {
  late final TextEditingController _source = TextEditingController(
    text: widget.rawText,
  );
  final List<TextEditingController> _translations = [];
  final Set<int> _listened = {};
  Map<String, dynamic>? _view;
  bool _busy = false;
  bool _closing = false;
  bool _canPop = false;
  bool _confirmed = false;
  String? _error;
  int? _coordinate;
  Map<String, dynamic>? get _draft =>
      _view == null ? null : Map<String, dynamic>.from(_view!['draft'] as Map);
  bool get _current => mounted && !_closing && widget.isCurrent();
  @override
  void initState() {
    super.initState();
    _source.addListener(_selectionChanged);
    if (widget.merge) unawaited(_load());
  }

  void _selectionChanged() {
    if (!mounted || _view != null) return;
    final selection = _source.selection;
    setState(
      () => _coordinate = selection.isCollapsed
          ? structureSplitCoordinate(widget.rawText, selection.baseOffset)
          : null,
    );
  }

  Future<void> _load() async {
    if (!_current || _busy || (!widget.merge && _coordinate == null)) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final view = await widget.load(widget.merge ? null : _coordinate);
      if (!_current) return;
      for (final c in _translations) {
        c.dispose();
      }
      _translations.clear();
      _translations.addAll(
        (view['raw_parts'] as List).map((_) => TextEditingController()),
      );
      setState(() => _view = view);
    } catch (e) {
      if (_current) setState(() => _error = '无法分合句：$e');
    } finally {
      if (_current) setState(() => _busy = false);
    }
  }

  Future<void> _adjust(String direction) async {
    final draft = _draft;
    if (!_current || _busy || draft == null) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.closePreview();
      final view = await widget.adjust(draft, direction);
      if (!_current) return;
      setState(() {
        _view = view;
        _listened.clear();
        _confirmed = false;
      });
    } catch (_) {
      if (_current) setState(() => _error = '声音切点未调整，请重试。');
    } finally {
      if (_current) setState(() => _busy = false);
    }
  }

  Future<void> _listen(int part) async {
    final draft = _draft;
    if (!_current || _busy || draft == null) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final owner = await widget.listen(draft, part);
      if (!_current) {
        await owner.close();
        return;
      }
      if (!owner.closed) setState(() => _listened.add(part));
    } catch (_) {
      if (_current) setState(() => _error = '试听未开始，请重试。');
    } finally {
      if (_current) setState(() => _busy = false);
    }
  }

  Future<void> _save() async {
    final draft = _draft;
    if (!_current || _busy || draft == null || !_confirmed) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.closePreview();
      if (!_current) return;
      await widget.save(draft, _translations.map((c) => c.text).toList());
      if (mounted) await _close(true);
    } catch (e) {
      if (mounted && !_closing) {
        setState(() => _error = '保存未完成：$e');
      }
    } finally {
      if (mounted && !_closing) setState(() => _busy = false);
    }
  }

  Future<void> _close(bool saved) async {
    if (_closing) return;
    _closing = true;
    try {
      await widget.closePreview();
      if (!mounted) return;
      setState(() => _canPop = true);
      Navigator.of(context).pop(saved);
    } catch (_) {
      if (mounted) {
        setState(() {
          _closing = false;
          _error = '试听尚未关闭，请重试。';
        });
      }
    }
  }

  @override
  void dispose() {
    _source.removeListener(_selectionChanged);
    _source.dispose();
    for (final c in _translations) {
      c.dispose();
    }
    unawaited(widget.closePreview());
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final view = _view;
    final parts = (view?['raw_parts'] as List?) ?? const [];
    return PopScope(
      canPop: _canPop,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && !_busy) unawaited(_close(false));
      },
      child: AlertDialog(
        title: Text(widget.merge ? '合并相邻两句' : '拆分本句'),
        content: SizedBox(
          width: 600,
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (view == null && !widget.merge) ...[
                  const Text('先在原文中点选要拆开的位置；接着试听并确认声音切点。'),
                  TextField(
                    key: const ValueKey('structure-original-cursor'),
                    controller: _source,
                    readOnly: true,
                    showCursor: true,
                    maxLines: null,
                    decoration: const InputDecoration(labelText: '原文（只选位置）'),
                  ),
                  FilledButton(
                    key: const ValueKey('structure-choose-position'),
                    onPressed: _busy || _coordinate == null ? null : _load,
                    child: const Text('设置声音切点'),
                  ),
                ],
                if (view != null) ...[
                  Text(view['notice'] as String),
                  if (!widget.merge) ...[
                    Text(
                      '候选声音切点：${(view['draft'] as Map)['split_ms']} 毫秒（请试听确认）',
                    ),
                    Wrap(
                      spacing: 8,
                      children: [
                        OutlinedButton(
                          onPressed:
                              !_busy && view['can_adjust_earlier'] == true
                              ? () => _adjust('earlier')
                              : null,
                          child: const Text('切点提前 300ms'),
                        ),
                        OutlinedButton(
                          onPressed: !_busy && view['can_adjust_later'] == true
                              ? () => _adjust('later')
                              : null,
                          child: const Text('切点延后 300ms'),
                        ),
                      ],
                    ),
                  ],
                  for (final reference
                      in view['translation_references'] as List)
                    Text('旧译文参考：$reference'),
                  for (final (i, text) in parts.indexed) ...[
                    const SizedBox(height: 12),
                    SelectableText('${i + 1}. $text'),
                    OutlinedButton(
                      key: ValueKey('structure-listen-$i'),
                      onPressed: _busy ? null : () => _listen(i),
                      child: Text('试听第 ${i + 1} 句'),
                    ),
                    TextField(
                      key: ValueKey('structure-translation-$i'),
                      controller: _translations[i],
                      enabled: !_busy,
                      maxLines: null,
                      decoration: const InputDecoration(
                        labelText: '本句匹配译文（可留空，稍后填写）',
                      ),
                    ),
                  ],
                  CheckboxListTile(
                    key: const ValueKey('structure-confirm'),
                    value: _confirmed,
                    contentPadding: EdgeInsets.zero,
                    onChanged: !_busy && _listened.length == parts.length
                        ? (v) => setState(() => _confirmed = v ?? false)
                        : null,
                    title: const Text('已试听并确认原文划分、声音范围和译文对应'),
                  ),
                ],
                if (_busy) const LinearProgressIndicator(),
                if (_error != null)
                  Text(
                    _error!,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
              ],
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: _busy ? null : () => _close(false),
            child: const Text('取消'),
          ),
          FilledButton(
            key: const ValueKey('structure-save'),
            onPressed: !_busy && _confirmed ? _save : null,
            child: const Text('保存分合句'),
          ),
        ],
      ),
    );
  }
}
