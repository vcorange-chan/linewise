import 'package:flutter/material.dart';

import '../theme.dart';
import 'ui.dart';

/// Displays existing Rust findings. It does not infer quality from a course
/// total, missing translations, text, confidence values or playback times.
String? sentenceReviewReason(Map<String, dynamic> sentence) {
  // Rust classifies persisted findings; the shell never infers risk from
  // fallback text, fidelity, absent words, or a course-wide count.
  final reason = sentence['review_reason'];
  return reason is String && reason.trim().isNotEmpty ? reason.trim() : null;
}

class SentenceReviewFlags extends StatelessWidget {
  const SentenceReviewFlags({
    super.key,
    required this.sentences,
    required this.canListen,
    required this.onLocate,
  });
  final List<Map<String, dynamic>> sentences;
  final bool canListen;
  final Future<void> Function(Map<String, dynamic>) onLocate;

  @override
  Widget build(BuildContext context) {
    final flagged = [
      for (final (index, sentence) in sentences.indexed)
        if (sentenceReviewReason(sentence) case final reason?)
          (index: index, sentence: sentence, reason: reason),
    ];
    if (flagged.isEmpty) return const SizedBox.shrink();
    return Column(
      key: const ValueKey('sentence-review-flags'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          '需复查 · ${flagged.length} 句',
          style: const TextStyle(
            color: ShellColors.err,
            fontWeight: FontWeight.w700,
          ),
        ),
        const SizedBox(height: 6),
        const Text('以下句子已保留原文或已有成果。点击查看原因及原文，可定位试听；其他句子仍可正常学习。'),
        for (final item in flagged)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Material(
              color: ShellColors.err.withValues(alpha: .06),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(12),
                side: const BorderSide(color: ShellColors.err),
              ),
              child: ListTile(
                key: ValueKey('review-flag-${item.sentence['sentence_id']}'),
                leading: const Icon(
                  Icons.error_outline,
                  color: ShellColors.err,
                ),
                title: Text(
                  '第 ${item.index + 1} 句 · 需复查',
                  style: const TextStyle(
                    color: ShellColors.err,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                subtitle: Text(
                  item.reason,
                  style: const TextStyle(color: ShellColors.err),
                ),
                trailing: const Icon(
                  Icons.chevron_right,
                  color: ShellColors.err,
                ),
                onTap: () => showModalBottomSheet<void>(
                  context: context,
                  isScrollControlled: true,
                  useSafeArea: true,
                  builder: (sheetContext) => SingleChildScrollView(
                    padding: const EdgeInsets.all(20),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          '第 ${item.index + 1} 句 · 需复查',
                          style: const TextStyle(
                            color: ShellColors.err,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        const SizedBox(height: 8),
                        Text(
                          item.reason,
                          style: const TextStyle(color: ShellColors.err),
                        ),
                        SentenceText(sentence: item.sentence, showRaw: true),
                        Wrap(
                          spacing: 8,
                          runSpacing: 8,
                          children: [
                            OutlinedButton(
                              onPressed: () => Navigator.pop(sheetContext),
                              child: const Text('关闭'),
                            ),
                            FilledButton.icon(
                              key: ValueKey(
                                'review-listen-${item.sentence['sentence_id']}',
                              ),
                              onPressed:
                                  !canListen ||
                                      item.sentence['start_ms'] == null ||
                                      item.sentence['end_ms'] == null
                                  ? null
                                  : () async {
                                      Navigator.pop(sheetContext);
                                      await onLocate(item.sentence);
                                    },
                              icon: const Icon(Icons.headphones),
                              label: const Text('去本句试听'),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        const SizedBox(height: 20),
      ],
    );
  }
}
