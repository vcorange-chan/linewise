import 'dart:async';

import 'package:flutter/material.dart';

import 'alignment_audition.dart';
import 'controller.dart';

Future<void> showAlignmentReview(
  BuildContext context,
  WorkspaceController workspace,
  String requestId, {
  VoidCallback? onCourseOpened,
}) async {
  final created = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    builder: (_) =>
        _AlignmentReviewDialog(workspace: workspace, requestId: requestId),
  );
  if (context.mounted && created == true) onCourseOpened?.call();
}

const _issueLabels = {
  'low_start_anchor': '句首词的时间证据偏弱',
  'low_end_anchor': '句尾词的时间证据偏弱',
  'low_previous_anchor': '上一句切点邻词的时间证据偏弱',
  'low_next_anchor': '下一句切点邻词的时间证据偏弱',
  'source_edge': '候选靠近音频边缘',
  'unpunctuated_tail': '原文尾部缺少完整句末标点',
};

String _time(int milliseconds) {
  final minutes = milliseconds ~/ 60000;
  final seconds = milliseconds ~/ 1000 % 60;
  final fraction = milliseconds % 1000;
  return '${minutes.toString().padLeft(2, '0')}:'
      '${seconds.toString().padLeft(2, '0')}.'
      '${fraction.toString().padLeft(3, '0')}';
}

class _SentenceCandidate {
  _SentenceCandidate(Map value)
    : index = value['sentence_index'] as int,
      text = value['text'] as String,
      start = value['start_ms'] as int,
      end = value['end_ms'] as int,
      lowWords = (value['low_word_indices'] as List).cast<int>().length,
      issues = (value['issues'] as List).cast<String>().toList(),
      eligible = value['eligible_for_listening_confirmation'] as bool;

  final int index, start, end, lowWords;
  final String text;
  final List<String> issues;
  final bool eligible;
}

class _AlignmentReviewDialog extends StatefulWidget {
  const _AlignmentReviewDialog({
    required this.workspace,
    required this.requestId,
  });
  final WorkspaceController workspace;
  final String requestId;

  @override
  State<_AlignmentReviewDialog> createState() => _AlignmentReviewDialogState();
}

class _AlignmentReviewDialogState extends State<_AlignmentReviewDialog> {
  bool _loading = true;
  bool _failed = false;
  List<_SentenceCandidate>? _sentences;
  int _wordCount = 0;
  int _lowWordCount = 0;
  Map<String, dynamic>? _binding;
  AlignmentAudition? _audition;
  int? _selected;
  int _selectionRevision = 0;
  bool _preparing = false;
  bool _closing = false;
  bool _canPop = false;
  bool _creating = false;
  bool _createFailed = false;
  Map<String, dynamic>? _createPayload;
  String? _auditionNotice;
  final Set<int> _listened = {};
  final Map<int, Map<String, dynamic>> _decisions = {};
  final Set<int> _saving = {};
  final Set<int> _saveFailed = {};
  final Map<int, String> _saved = {};
  final Map<int, String> _savedReceipts = {};
  bool get _decisionsLocked => _closing || _creating || _createPayload != null;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _failed = false;
    });
    try {
      final result = await widget.workspace.readAlignmentReview(
        widget.requestId,
      );
      List<_SentenceCandidate>? sentences;
      var words = 0;
      var lowWords = 0;
      Map<String, dynamic>? binding;
      final saved = <int, String>{};
      final receipts = <int, String>{};
      if (result['status'] == 'available') {
        final review = result['review'] as Map;
        sentences = (review['sentences'] as List)
            .map((value) => _SentenceCandidate(value as Map))
            .toList();
        words = review['word_count'] as int;
        lowWords = review['low_word_count'] as int;
        binding = {
          'source_request_id': widget.requestId,
          'report_sha256': result['report_sha256'] as String,
          'pcm_sha256': result['pcm_sha256'] as String,
          'sentences_sha256': result['sentences_sha256'] as String,
          'review_recipe': review['recipe'] as String,
        };
        for (final value in result['confirmations'] as List? ?? const []) {
          final request = (value as Map)['request'] as Map;
          saved[request['sentence_index'] as int] =
              request['decision'] as String;
          receipts[request['sentence_index'] as int] =
              request['request_id'] as String;
        }
      }
      if (!mounted) return;
      setState(() {
        _loading = false;
        _sentences = sentences;
        _wordCount = words;
        _lowWordCount = lowWords;
        _binding = binding;
        _saved
          ..clear()
          ..addAll(saved);
        _savedReceipts
          ..clear()
          ..addAll(receipts);
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _loading = false;
        _failed = true;
      });
    }
  }

  void _auditionChanged() {
    if (mounted) setState(() {});
  }

  void _watch(AlignmentAudition? owner) {
    if (identical(owner, _audition)) return;
    _audition?.removeListener(_auditionChanged);
    _audition = owner;
    owner?.addListener(_auditionChanged);
  }

  Future<void> _listen(_SentenceCandidate sentence) async {
    final binding = _binding;
    if (binding == null || _closing) return;
    final revision = ++_selectionRevision;
    setState(() {
      _selected = sentence.index;
      _preparing = true;
      _auditionNotice = null;
    });
    try {
      final opening = widget.workspace.openAlignmentAudition(
        binding,
        sentence.index,
      );
      _watch(widget.workspace.alignmentAudition);
      final owner = await opening;
      if (!mounted || _closing || revision != _selectionRevision) return;
      _watch(owner);
      if (owner.closed) return;
      await owner.intent({'play': <String, dynamic>{}});
    } catch (_) {
      if (mounted && revision == _selectionRevision) {
        setState(() => _auditionNotice = '原声试听暂时不可用，可以重试；当前课程未被改动。');
      }
    } finally {
      if (mounted && revision == _selectionRevision) {
        setState(() => _preparing = false);
      }
    }
  }

  Future<void> _pauseAudition() async {
    try {
      await _audition?.intent({'pause': <String, dynamic>{}});
    } catch (_) {
      if (mounted) setState(() => _auditionNotice = '试听暂停尚未确认，请关闭试听后重试。');
    }
  }

  Future<void> _save(_SentenceCandidate sentence, String decision) async {
    if (_decisionsLocked || _saving.contains(sentence.index)) return;
    // Freeze this explicit decision before journal IO. Retry keeps this exact
    // payload, timestamp and consequently the original outbox request UUID.
    final payload = _decisions.putIfAbsent(
      sentence.index,
      () => {
        'binding': _binding!,
        'sentence_index': sentence.index,
        'start_ms': sentence.start,
        'end_ms': sentence.end,
        'decision': decision,
        'listened': _listened.contains(sentence.index),
        'now_ms': DateTime.now().millisecondsSinceEpoch,
      },
    );
    setState(() {
      _saving.add(sentence.index);
      _saveFailed.remove(sentence.index);
    });
    try {
      final receipt = await widget.workspace.confirmAlignmentTiming(payload);
      final savedRequest = receipt['request'] as Map;
      if (!mounted) return;
      setState(() {
        _saved[sentence.index] = payload['decision'] as String;
        _savedReceipts[sentence.index] = savedRequest['request_id'] as String;
        _decisions.remove(sentence.index);
      });
    } catch (_) {
      if (mounted) setState(() => _saveFailed.add(sentence.index));
    } finally {
      if (mounted) setState(() => _saving.remove(sentence.index));
    }
  }

  Future<void> _createCourse() async {
    if (_creating || _closing || _binding == null) return;
    final ids = [
      for (final sentence in _sentences ?? <_SentenceCandidate>[])
        if (_saved[sentence.index] == 'accept' &&
            _savedReceipts[sentence.index] != null)
          _savedReceipts[sentence.index]!,
    ];
    if (_createPayload == null && ids.isEmpty) return;
    _createPayload ??= {
      'binding': Map<String, dynamic>.from(_binding!),
      'confirmation_request_ids': ids,
      'now_ms': DateTime.now().millisecondsSinceEpoch,
    };
    setState(() {
      _creating = true;
      _createFailed = false;
    });
    var created = false;
    try {
      await widget.workspace.createAlignmentCourse(_createPayload!);
      created = true;
    } catch (_) {
      if (mounted) setState(() => _createFailed = true);
    } finally {
      if (mounted) setState(() => _creating = false);
    }
    if (mounted && created) await _closeDialog(created: true);
  }

  Future<void> _closeDialog({bool created = false}) async {
    if (_closing || _creating) return;
    setState(() => _closing = true);
    _selectionRevision++;
    try {
      if (identical(widget.workspace.alignmentAudition, _audition)) {
        await widget.workspace.closeAlignmentAudition();
      } else {
        await _audition?.close();
      }
      if (!mounted) return;
      setState(() => _canPop = true);
      await WidgetsBinding.instance.endOfFrame;
      if (!mounted) return;
      Navigator.pop(context, created);
    } catch (_) {
      if (mounted) {
        setState(() {
          _closing = false;
          _auditionNotice = '试听尚未完整关闭，请重试关闭。';
        });
      }
    }
  }

  @override
  void dispose() {
    _selectionRevision++;
    _audition?.removeListener(_auditionChanged);
    unawaited(_audition?.close());
    super.dispose();
  }

  Widget _content() {
    if (_loading) {
      return const Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            CircularProgressIndicator(),
            SizedBox(height: 12),
            Text('正在读取已保存的对齐报告…'),
          ],
        ),
      );
    }
    if (_failed) {
      return const Text(
        '对齐报告暂时无法读取，可以重试。原任务、课程和播放保持不变。',
        key: ValueKey('alignment-review-error'),
      );
    }
    final sentences = _sentences;
    if (sentences == null) {
      return const Text(
        '尚无完整对齐报告，原任务不会因此重新推理。',
        key: ValueKey('alignment-review-unavailable'),
      );
    }
    return ListView.builder(
      key: const ValueKey('alignment-review-list'),
      itemCount: sentences.length + 1,
      itemBuilder: (context, index) {
        if (index == 0) {
          final accepted = _saved.entries
              .where(
                (entry) =>
                    entry.value == 'accept' &&
                    _savedReceipts.containsKey(entry.key),
              )
              .length;
          return Padding(
            padding: const EdgeInsets.only(bottom: 12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '完整词证据：$_wordCount 个词；低分词：$_lowWordCount 个。\n'
                  '词评分是诊断信息，不是识别正确率。\n'
                  '以下仅为候选，尚未试听确认。试听使用原声；确认只保存句界意见。'
                  '生成课程会另存已明确接受的句子，原阅读稿保留；'
                  '低分词仍不能用于逐词高亮或精确声音清洗。',
                ),
                if (accepted > 0) ...[
                  const SizedBox(height: 10),
                  Text(
                    accepted < sentences.length
                        ? '将生成节选课程（$accepted/${sentences.length}句），其余内容保留在原阅读稿。'
                        : '已明确接受全部${sentences.length}句，原阅读稿仍保留。',
                  ),
                  FilledButton.icon(
                    key: const ValueKey('create-alignment-course'),
                    onPressed:
                        _creating ||
                            _closing ||
                            _saving.isNotEmpty ||
                            _saveFailed.isNotEmpty
                        ? null
                        : _createCourse,
                    icon: const Icon(Icons.library_add),
                    label: Text(
                      _creating
                          ? '正在生成并打开…'
                          : _createFailed
                          ? '原请求重试生成并打开（$accepted/${sentences.length}）'
                          : '生成并打开已确认句子课程（$accepted/${sentences.length}）',
                    ),
                  ),
                ],
                if (_createFailed) const Text('生成尚未确认，可用原请求重试；原阅读稿与已保存的确认保留。'),
              ],
            ),
          );
        }
        final sentence = sentences[index - 1];
        return Padding(
          key: ValueKey('alignment-candidate-${sentence.index}'),
          padding: const EdgeInsets.only(bottom: 18),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                '候选第${sentence.index + 1}句',
                style: const TextStyle(fontWeight: FontWeight.w600),
              ),
              Text('范围：${_time(sentence.start)} → ${_time(sentence.end)}'),
              Text(sentence.text),
              Text('本句低分词：${sentence.lowWords} 个'),
              for (final issue in sentence.issues)
                Text(_issueLabels[issue] ?? '其他时间证据问题：$issue'),
              Text(sentence.eligible ? '可试听后确认句界。' : '可试听诊断；本句暂不能确认采用。'),
              if (_saved[sentence.index] case final decision?)
                Text(
                  decision == 'accept' ? '已保存：试听认为句界完整。' : '已保存：此候选有问题。',
                  key: ValueKey('alignment-saved-${sentence.index}'),
                ),
              Wrap(
                spacing: 8,
                children: [
                  OutlinedButton.icon(
                    key: ValueKey('audition-play-${sentence.index}'),
                    onPressed:
                        !_decisionsLocked &&
                            !_preparing &&
                            widget.workspace.createAuditionDevice != null
                        ? () => _listen(sentence)
                        : null,
                    icon: const Icon(Icons.play_arrow),
                    label: const Text('试听原声'),
                  ),
                  if (_selected == sentence.index)
                    OutlinedButton.icon(
                      key: ValueKey('audition-pause-${sentence.index}'),
                      onPressed:
                          !_creating && !_closing && _audition?.playing == true
                          ? _pauseAudition
                          : null,
                      icon: const Icon(Icons.pause),
                      label: const Text('暂停试听'),
                    ),
                ],
              ),
              if (_selected == sentence.index && _preparing)
                const Text('正在准备原声试听…'),
              if (_selected == sentence.index &&
                  (_auditionNotice != null || _audition?.error != null))
                Text(_auditionNotice ?? '试听发生错误，可以重新试听或关闭。'),
              CheckboxListTile(
                key: ValueKey('alignment-listened-${sentence.index}'),
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                title: const Text('我已试听本句原声'),
                value: _listened.contains(sentence.index),
                onChanged:
                    !_decisionsLocked &&
                        !_saving.contains(sentence.index) &&
                        !_saveFailed.contains(sentence.index)
                    ? (value) => setState(() {
                        if (value == true) {
                          _listened.add(sentence.index);
                        } else {
                          _listened.remove(sentence.index);
                        }
                      })
                    : null,
              ),
              Wrap(
                spacing: 8,
                children: [
                  FilledButton(
                    key: ValueKey('alignment-accept-${sentence.index}'),
                    onPressed:
                        !_decisionsLocked &&
                            !_saving.contains(sentence.index) &&
                            !_saveFailed.contains(sentence.index) &&
                            sentence.eligible &&
                            _listened.contains(sentence.index)
                        ? () => _save(sentence, 'accept')
                        : null,
                    child: const Text('完整且不串句'),
                  ),
                  OutlinedButton(
                    key: ValueKey('alignment-reject-${sentence.index}'),
                    onPressed:
                        !_decisionsLocked &&
                            !_saving.contains(sentence.index) &&
                            !_saveFailed.contains(sentence.index)
                        ? () => _save(sentence, 'reject')
                        : null,
                    child: const Text('有问题'),
                  ),
                  if (_saveFailed.contains(sentence.index))
                    TextButton(
                      key: ValueKey('alignment-retry-save-${sentence.index}'),
                      onPressed:
                          _decisionsLocked || _saving.contains(sentence.index)
                          ? null
                          : () => _save(sentence, ''),
                      child: const Text('原请求重试保存'),
                    ),
                ],
              ),
              if (_saving.contains(sentence.index)) const Text('正在保存确认…'),
              if (_saveFailed.contains(sentence.index))
                const Text('确认尚未保存，可用原请求重试；不会重新运行对齐。'),
            ],
          ),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: _canPop,
    onPopInvokedWithResult: (didPop, _) {
      if (!didPop) unawaited(_closeDialog());
    },
    child: AlertDialog(
      key: const ValueKey('alignment-review-dialog'),
      insetPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 20),
      title: const Text('本地对齐候选'),
      content: SizedBox(
        width: 560,
        height: MediaQuery.sizeOf(context).height * .6,
        child: _content(),
      ),
      actions: [
        if (_failed)
          TextButton(
            key: const ValueKey('retry-alignment-review'),
            onPressed: widget.workspace.ready && !widget.workspace.closing
                ? _load
                : null,
            child: const Text('重试读取'),
          ),
        TextButton(
          key: const ValueKey('close-alignment-review'),
          onPressed: _closing || _creating ? null : _closeDialog,
          child: Text(_closing ? '正在关闭试听…' : '关闭'),
        ),
      ],
    ),
  );
}
