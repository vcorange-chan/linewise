import 'package:flutter/material.dart';

import '../mock/demo_data.dart';
import '../shell/nav_model.dart';
import '../shell/widgets.dart';
import '../theme.dart';

/// 复习页骨架：队列统计占位（练习能力随正式版接入）。
class RecallPage extends StatelessWidget {
  const RecallPage({super.key, required this.nav});

  final ShellNav nav;

  @override
  Widget build(BuildContext context) {
    return ListView(
      padding: const EdgeInsets.all(18),
      children: [
        Row(
          children: [
            const Text('复习', style: TextStyle(fontSize: 18, fontWeight: FontWeight.w600)),
            const SizedBox(width: 10),
            const Text('写错的句子自动进入队列 · 进度只存本机',
                style: TextStyle(fontSize: 12, color: ShellColors.fg1)),
          ],
        ),
        const SizedBox(height: 14),
        Row(
          children: [
            Expanded(child: StatCard('$demoDueCount', '待复习')),
            const SizedBox(width: 12),
            Expanded(
              child: StatCard('$demoWrongCount', '错题', color: ShellColors.err),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: StatCard('$demoMasteredCount', '已掌握', color: ShellColors.ok),
            ),
            const SizedBox(width: 12),
            Expanded(child: StatCard('$demoDictationCount', '听写次数')),
          ],
        ),
        const SizedBox(height: 14),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 720),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Panel(
                title: '复习队列',
                trailing: const Text('演示数据', style: TextStyle(fontSize: 11, color: ShellColors.fg2)),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text('队列 $demoDueCount 句 · 来自 $demoMaterialName',
                        style: const TextStyle(fontSize: 13, color: ShellColors.fg)),
                    const SizedBox(height: 6),
                    const Text(
                      '错句用处理后的声音重播，听写后自评，间隔自动拉长。',
                      style: TextStyle(fontSize: 12, color: ShellColors.fg1),
                    ),
                    const SizedBox(height: 10),
                    Row(
                      children: [
                        FilledButton(
                          onPressed: null,
                          child: const Text('开始复习（正式版开放）'),
                        ),
                        const SizedBox(width: 10),
                        OutlinedButton(
                          onPressed: () => nav.selectRoot(ShellPageId.study),
                          child: const Text('去学习页听写 →'),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 12),
              Panel(
                title: '错题本',
                trailing: Text('$demoWrongCount 句 · 演示', style: mono(11)),
                child: demoWrongWords.isEmpty
                    ? const Text('没有错题。', style: TextStyle(color: ShellColors.fg2))
                    : Column(
                        children: [
                          for (final (idx, wrong) in demoWrongWords)
                            Padding(
                              padding: const EdgeInsets.symmetric(vertical: 4),
                              child: Row(
                                children: [
                                  SizedBox(
                                    width: 32,
                                    child: Text('#$idx', style: mono(11)),
                                  ),
                                  Expanded(
                                    child: Text(
                                      demoSentences[idx - 1].clean,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: const TextStyle(
                                          fontSize: 12.5, color: ShellColors.fg1),
                                    ),
                                  ),
                                  AppChip(wrong, color: ShellColors.err),
                                ],
                              ),
                            ),
                        ],
                      ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}
