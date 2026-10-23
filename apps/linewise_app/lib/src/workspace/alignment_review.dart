import 'package:flutter/material.dart';

import 'controller.dart';

Future<void> showAlignmentReview(
  BuildContext context,
  WorkspaceController workspace,
  String requestId,
) => showDialog<void>(
  context: context,
  builder: (_) =>
      _AlignmentReviewDialog(workspace: workspace, requestId: requestId),
);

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
      if (result['status'] == 'available') {
        final review = result['review'] as Map;
        sentences = (review['sentences'] as List)
            .map((value) => _SentenceCandidate(value as Map))
            .toList();
        words = review['word_count'] as int;
        lowWords = review['low_word_count'] as int;
      }
      if (!mounted) return;
      setState(() {
        _loading = false;
        _sentences = sentences;
        _wordCount = words;
        _lowWordCount = lowWords;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _loading = false;
        _failed = true;
      });
    }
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
          return Padding(
            padding: const EdgeInsets.only(bottom: 12),
            child: Text(
              '完整词证据：$_wordCount 个词；低分词：$_lowWordCount 个。\n'
              '词评分是诊断信息，不是识别正确率。\n'
              '以下仅为候选，尚未试听确认；本页不采用候选或改变当前课程。',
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
              Text(sentence.eligible ? '可安排试听，尚未确认句界。' : '目前不符合试听候选条件。'),
            ],
          ),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    key: const ValueKey('alignment-review-dialog'),
    insetPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 20),
    title: const Text('本地对齐候选（只读）'),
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
        onPressed: () => Navigator.pop(context),
        child: const Text('关闭'),
      ),
    ],
  );
}
