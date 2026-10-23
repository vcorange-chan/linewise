import 'package:flutter/material.dart';

/// Presentation of Rust's saved coverage. No sentence counting or timing rules.
class SourceCoverageView extends StatelessWidget {
  const SourceCoverageView({
    super.key,
    required this.course,
    this.onOpenSource,
    this.enabled = true,
  });
  final Map<String, dynamic> course;
  final bool enabled;
  final void Function(String materialId)? onOpenSource;

  @override
  Widget build(BuildContext context) {
    final coverage = course['source_coverage'];
    if (coverage is! Map) return const SizedBox.shrink();
    final notice = course['reading_notice'];
    final summary = notice is String && notice.isNotEmpty
        ? notice
        : [
            '${coverage['playable_source_sentence_count']}/${coverage['source_sentence_count']}句可播放',
            if ((coverage['coarse_unit_count'] as num? ?? 0) > 0)
              '含${coverage['coarse_unit_count']}个粗块（整段播放）',
            if (coverage['complete_source_coverage'] == false) '部分内容待对齐',
            if (coverage['word_timing_verified'] == false) '逐词时间未核定',
          ].join(' · ');
    final sourceId = coverage['source_reading_id'];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(summary, key: const ValueKey('source-coverage-summary')),
        if (sourceId is String && sourceId.isNotEmpty && onOpenSource != null)
          TextButton.icon(
            key: const ValueKey('open-source-reading'),
            onPressed: enabled ? () => onOpenSource!(sourceId) : null,
            icon: const Icon(Icons.article_outlined),
            label: const Text('查看完整原稿'),
          ),
      ],
    );
  }
}
