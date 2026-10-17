import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import '../workspace/ui.dart';

class RecallPage extends StatelessWidget {
  const RecallPage({super.key, required this.nav});
  final ShellNav nav;
  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final available = workspace?.ready == true && workspace?.busy == false;
    return WorkspacePage(
      title: '复习队列',
      children: [
        Row(
          children: [
            const Expanded(child: Text('错句会进入本机复习，复习时间由学习记录安排。')),
            IconButton(
              tooltip: '刷新复习队列',
              onPressed: available ? workspace!.refresh : null,
              icon: const Icon(Icons.refresh),
            ),
          ],
        ),
        if (workspace?.reviewSummary.isNotEmpty == true) ...[
          Text(
            '今日已完成：新句 ${(workspace!.reviewSummary['completed'] as Map)['new_cards']} · 复习 ${(workspace.reviewSummary['completed'] as Map)['review_cards']}',
          ),
          Text(
            '今日剩余安排：新句 ${workspace.reviewSummary['remaining_new'] ?? '不限'} · 复习 ${workspace.reviewSummary['remaining_reviews'] ?? '不限'}',
          ),
          if (workspace.reviewSummary['deferred_new'] != 0 ||
              workspace.reviewSummary['deferred_reviews'] != 0)
            Text(
              '未纳入今日自动安排：新句 ${workspace.reviewSummary['deferred_new']} · 复习 ${workspace.reviewSummary['deferred_reviews']}',
            ),
        ],
        if (workspace?.reviews.isEmpty != false)
          const Padding(
            padding: EdgeInsets.symmetric(vertical: 20),
            child: Text('当前没有到期的复习。'),
          ),
        for (final entry in workspace?.reviews ?? <Map<String, dynamic>>[])
          ListTile(
            key: ValueKey('review-${entry['sentence_id']}'),
            contentPadding: EdgeInsets.zero,
            title: Text(entry['is_new'] == true ? '新错句' : '到期复习'),
            subtitle: Text(
              DateTime.fromMillisecondsSinceEpoch(entry['due_at'] as int)
                  .toLocal()
                  .toString(),
            ),
            trailing: OutlinedButton(
              onPressed: !available
                  ? null
                  : () async {
                      await workspace!.openCourse(
                        entry['material_id'] as String,
                        sentenceId: entry['sentence_id'] as String,
                      );
                      nav.push(ShellPageId.study);
                    },
              child: const Text('打开听写'),
            ),
          ),
        if (workspace?.readingOnly != true &&
            workspace?.currentSentence != null) ...[
          const Divider(),
          const Text('当前句自评', style: TextStyle(fontSize: 17)),
          SentenceText(sentence: workspace!.currentSentence!),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              for (final rating in const {
                'again': '忘了',
                'hard': '困难',
                'good': '良好',
                'easy': '简单',
              }.entries)
                OutlinedButton(
                  key: ValueKey('rate-${rating.key}'),
                  onPressed: available
                      ? () => workspace.rate(rating.key)
                      : null,
                  child: Text(rating.value),
                ),
            ],
          ),
        ],
      ],
    );
  }
}
