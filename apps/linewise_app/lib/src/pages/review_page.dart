import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import '../workspace/platform.dart';
import '../workspace/review_flags.dart';
import '../workspace/ui.dart';
import '../theme.dart';

class ReviewPage extends StatefulWidget {
  const ReviewPage({super.key, required this.nav});
  final ShellNav nav;
  @override
  State<ReviewPage> createState() => _ReviewPageState();
}

class _ReviewPageState extends State<ReviewPage> {
  String _target = 'zh';
  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final available = workspace?.ready == true && workspace?.busy == false;
    final material = workspace?.materialId;
    return WorkspacePage(
      title: '文稿审查',
      children: [
        if (workspace?.course == null)
          NoCourse(nav: widget.nav)
        else ...[
          if (workspace!.readingOnly)
            Text(
              workspace.course?['reading_notice'] as String? ??
                  '当前为阅读稿，尚无音频时间轴。',
            ),
          SentenceReviewFlags(
            sentences: workspace.sentences,
            canListen: available && !workspace.readingOnly,
            onLocate: (sentence) async {
              if (!workspace.ready ||
                  workspace.busy ||
                  workspace.closing ||
                  material != workspace.materialId) {
                return;
              }
              await workspace.run(() async {
                await workspace.playbackIntent({
                  'select': {'sentence_id': sentence['sentence_id']},
                });
                if (mounted && material == workspace.materialId) {
                  widget.nav.push(ShellPageId.study);
                }
              });
            },
          ),
          const Text('原始文稿始终保留。只有通过核对的修改会进入学习文稿和音频。'),
          const SizedBox(height: 12),
          FilledButton.icon(
            key: const ValueKey('confirm-review-course'),
            onPressed: !available || workspace.closing
                ? null
                : () {
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(content: Text('本次审查已确认，仍可返回修改；复查标记保留。')),
                    );
                    widget.nav.selectRoot(ShellPageId.courses);
                  },
            icon: const Icon(Icons.check),
            label: const Text('确认审查并进入课程'),
          ),
          const SizedBox(height: 6),
          const Text('确认当前看过的文稿和译文后进入课程列表；确认后仍可返回修改。'),
          const SizedBox(height: 12),
          DropdownButtonFormField<String>(
            initialValue: _target,
            decoration: const InputDecoration(labelText: '译文语言'),
            items: const [
              DropdownMenuItem(value: 'zh', child: Text('中文')),
              DropdownMenuItem(value: 'en', child: Text('英语')),
            ],
            onChanged: available
                ? (value) => setState(() => _target = value!)
                : null,
          ),
          const SizedBox(height: 12),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              FilledButton(
                key: const ValueKey('prepare-course'),
                onPressed: available ? () => workspace.prepare(_target) : null,
                child: const Text('整理文稿并翻译'),
              ),
              OutlinedButton(
                onPressed: !available || workspace.readingOnly
                    ? null
                    : () => workspace.attachMedia(null),
                child: const Text('重新准备音频'),
              ),
              OutlinedButton(
                onPressed: !available || workspace.readingOnly
                    ? null
                    : () => showActionError(context, () async {
                        final path = await pickPrivateFile(
                          workspace,
                          subtitle: false,
                        );
                        if (path != null) await workspace.attachMedia(path);
                      }),
                child: const Text('准备对应音视频'),
              ),
              OutlinedButton(
                onPressed: !available
                    ? null
                    : () => showActionError(context, () async {
                        final destination = await saveCourseToUser(workspace);
                        if (destination != null && context.mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text('课程已保存：$destination')),
                          );
                        }
                      }),
                child: const Text('导出课程'),
              ),
              OutlinedButton(
                onPressed: () => widget.nav.push(ShellPageId.study),
                child: const Text('去学习'),
              ),
            ],
          ),
          const SizedBox(height: 16),
          for (final (index, sentence) in workspace.sentences.indexed) ...[
            Text(
              '第 ${index + 1} 句',
              style: TextStyle(
                color: sentenceReviewReason(sentence) == null
                    ? null
                    : ShellColors.err,
                fontWeight: FontWeight.w600,
              ),
            ),
            SentenceText(
              sentence: sentence,
              showRaw: true,
              showTranslation: false,
            ),
            if (sentence['translation'] is String) ...[
              const Text('译文', style: TextStyle(color: ShellColors.fg1)),
              SelectableText(sentence['translation'] as String),
              const SizedBox(height: 8),
            ],
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final change in sentence['diff'] as List? ?? [])
                  Chip(
                    label: Text(
                      switch (change['kind']) {
                        'removed' => '删：${change['word']}',
                        'replaced' =>
                          '改：${change['original']} → ${change['replacement']}',
                        'inserted' => '增：${change['word']}',
                        _ => '文字建议',
                      },
                      style: TextStyle(
                        color: change['kind'] == 'removed'
                            ? ShellColors.err
                            : change['kind'] == 'inserted'
                            ? ShellColors.ok
                            : ShellColors.warn,
                      ),
                    ),
                  ),
              ],
            ),
            if (sentence['fallback_reason'] != null)
              Text(
                sentence['fallback_reason'] as String,
                style: const TextStyle(color: ShellColors.err),
              ),
            if (sentence['has_ungrounded'] == true)
              const Text('这句含尚未核对到原音的文字建议；采纳不会改变音频证据。'),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                OutlinedButton(
                  key: ValueKey('restore-${sentence['sentence_id']}'),
                  onPressed: !available
                      ? null
                      : () => workspace.reviewSentence(
                          sentence['sentence_id'] as String,
                          'restore',
                        ),
                  child: const Text('还原本句'),
                ),
                OutlinedButton(
                  key: ValueKey('use-clean-${sentence['sentence_id']}'),
                  onPressed: !available
                      ? null
                      : () => workspace.reviewSentence(
                          sentence['sentence_id'] as String,
                          'use_clean',
                        ),
                  child: const Text('使用整理稿'),
                ),
                if (sentence['has_ungrounded'] == true)
                  OutlinedButton(
                    key: ValueKey('adopt-${sentence['sentence_id']}'),
                    onPressed: !available
                        ? null
                        : () => workspace.reviewSentence(
                            sentence['sentence_id'] as String,
                            'adopt_ungrounded',
                          ),
                    child: const Text('采纳文字建议'),
                  ),
              ],
            ),
            const Divider(),
          ],
        ],
      ],
    );
  }
}
