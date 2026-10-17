import 'package:flutter/material.dart';

import '../mock/demo_data.dart';
import '../shell/nav_model.dart';
import '../shell/widgets.dart';
import '../theme.dart';

/// 审查页骨架：句列表占位（只读展示，编辑能力随正式版接入）。
class ReviewPage extends StatelessWidget {
  const ReviewPage({super.key, required this.nav});

  final ShellNav nav;

  @override
  Widget build(BuildContext context) {
    final changedCount =
        demoSentences.where((s) => s.changed || s.suggest).length;
    final suggestCount = demoSentences.where((s) => s.suggest).length;

    return ListView(
      padding: const EdgeInsets.all(18),
      children: [
        Row(
          children: [
            const Text('文稿审查',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w600)),
            const SizedBox(width: 10),
            const Expanded(
              child: Text('查看润色后的学习稿；正式版提供逐句对照、还原与采纳建议。',
                  style: TextStyle(fontSize: 12, color: ShellColors.fg1)),
            ),
            FilledButton(
              onPressed: () => nav.push(ShellPageId.study),
              child: const Text('确认，进入学习 →'),
            ),
          ],
        ),
        const SizedBox(height: 12),
        Wrap(
          spacing: 8,
          runSpacing: 6,
          children: [
            AppChip('全部 ${demoSentences.length}'),
            AppChip('有删改 $changedCount', color: ShellColors.warn),
            AppChip('建议修改 $suggestCount', color: ShellColors.fg1),
            const AppChip('已还原 0'),
          ],
        ),
        const SizedBox(height: 12),
        for (final (i, s) in demoSentences.indexed.take(8))
          _ReviewRow(index: i + 1, sentence: s),
        const SizedBox(height: 8),
        const Padding(
          padding: EdgeInsets.symmetric(vertical: 8),
          child: Text(
            '演示节选 · 共 14 句 · 原始版永久保留，正式版支持逐句还原与采纳建议',
            style: TextStyle(fontSize: 11.5, color: ShellColors.fg2),
          ),
        ),
      ],
    );
  }
}

class _ReviewRow extends StatelessWidget {
  const _ReviewRow({required this.index, required this.sentence});

  final int index;
  final DemoSentence sentence;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      margin: const EdgeInsets.only(bottom: 8),
      decoration: BoxDecoration(
        color: ShellColors.bg1,
        border: Border.all(color: ShellColors.line),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 34,
            child: Text('#$index', style: mono(11)),
          ),
          SizedBox(
            width: 70,
            child: Text(fmtSec(sentence.start), style: mono(11)),
          ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(sentence.clean,
                    style: const TextStyle(fontSize: 13.5, height: 1.5, color: ShellColors.fg)),
                const SizedBox(height: 2),
                Text(sentence.zh,
                    style: const TextStyle(fontSize: 11.5, color: ShellColors.fg2)),
              ],
            ),
          ),
          const SizedBox(width: 8),
          if (sentence.changed) const AppChip('有删改', color: ShellColors.warn),
          if (sentence.suggest) const AppChip('建议修改', color: ShellColors.fg1),
          if (!sentence.changed && !sentence.suggest)
            const AppChip('保持原文'),
        ],
      ),
    );
  }
}
