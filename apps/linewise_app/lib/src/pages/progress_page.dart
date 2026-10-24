import 'package:flutter/material.dart';

import '../bridge/bridge.dart';
import '../shell/nav_model.dart';
import '../workspace/ui.dart';
import '../workspace/outbox.dart';
import '../workspace/processing_jobs.dart';

class ProgressPage extends StatelessWidget {
  const ProgressPage({super.key, required this.bridge, this.nav});
  final BridgeController bridge;
  final ShellNav? nav;
  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final stages = <String, int>{};
    for (final value in workspace?.events ?? <Map<String, dynamic>>[]) {
      final event = value['event'] as Map;
      if (event['kind'] == 'import_started') stages.clear();
      if (event['kind'] == 'task_stage_changed') {
        stages[event['stage'] as String] = event['percent'] as int;
      }
    }
    return WorkspacePage(
      title: '处理进度',
      children: [
        if (workspace?.queueProcessing == true)
          ProcessingJobsPanel(workspace: workspace!, nav: nav),
        if (workspace?.queueProcessing != true) ...[
          const Text('工序阶段', style: TextStyle(fontSize: 17)),
          if (workspace?.queueProcessing != true &&
              workspace?.busy == true &&
              workspace?.cancelCurrent != null)
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton(
                onPressed: workspace!.cancelCurrent,
                child: const Text('停止当前处理'),
              ),
            ),
          if (stages.isEmpty)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 16),
              child: Text('暂无处理事件。选择素材后，这里显示实际进度。'),
            ),
          for (final stage in stages.entries)
            Padding(
              key: ValueKey('stage-${stage.key}'),
              padding: const EdgeInsets.symmetric(vertical: 10),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    '${processingStageNames[stage.key] ?? stage.key} · ${stage.value}%',
                  ),
                  const SizedBox(height: 6),
                  LinearProgressIndicator(value: stage.value / 100),
                ],
              ),
            ),
        ],
        if (workspace?.completedWrites.isNotEmpty == true) ...[
          const SizedBox(height: 20),
          const Text('确认记录待整理', style: TextStyle(fontSize: 17)),
          for (final completion in workspace!.completedWrites)
            ListTile(
              key: ValueKey('completed-${completion.request.id}'),
              contentPadding: EdgeInsets.zero,
              title: Text(
                completion.request.receiptKind ==
                        WriteReceiptKind.queueAdmission
                    ? (completion.receiptPersisted
                          ? '入队确认已保存，待整理记录。'
                          : '入队确认已收到，尚未保存。请保持应用打开后重试保存。')
                    : completion.receiptPersisted
                    ? '完成收条已保存，待清理请求文件。'
                    : '结果已收到，完成收条尚未保存。请保持应用打开后重试保存。',
              ),
              trailing: OutlinedButton(
                onPressed: workspace.busy
                    ? null
                    : () => workspace.cleanupCompleted(completion),
                child: const Text('仅整理记录'),
              ),
            ),
        ],
        if (workspace?.visiblePending.isNotEmpty == true) ...[
          const SizedBox(height: 20),
          const Text('待确认的请求', style: TextStyle(fontSize: 17)),
          const Text('重试会使用原编号，已完成的结果由本机记录恢复。'),
          for (final request in workspace!.visiblePending)
            ListTile(
              key: ValueKey('pending-${request.id}'),
              contentPadding: EdgeInsets.zero,
              title: Text(switch (request.route) {
                'import' => '字幕导入',
                'queue_import' =>
                  workspace.pendingAdmissionNotices.containsKey(request.id)
                      ? '字幕或文稿 · 入队未完成'
                      : '字幕或文稿 · 入队确认待核对',
                'queue_prepare' =>
                  workspace.pendingAdmissionNotices.containsKey(request.id)
                      ? '整理文稿 · 入队未完成'
                      : '整理文稿 · 入队确认待核对',
                'queue_audio' =>
                  workspace.pendingAdmissionNotices.containsKey(request.id)
                      ? '语音识别 · 入队未完成'
                      : '语音识别 · 入队确认待核对',
                'import_audio' => '语音识别',
                'prepare' => '文稿整理',
                'queue_resolve_text_failure' => '文字处理选择 · 确认待核对',
                'attach' => '音频准备',
                'dictation' => '听写记录',
                'rate' => '复习记录',
                'save_playback' => '播放位置',
                'set_learning_settings' => '学习目标',
                'set_study_limits' => '每日安排',
                _ => '处理请求',
              }),
              subtitle:
                  workspace.pendingAdmissionNotices.containsKey(request.id)
                  ? Text(
                      workspace.pendingAdmissionNotices[request.id]!,
                      key: ValueKey('pending-admission-failure-${request.id}'),
                      style: TextStyle(
                        color: Theme.of(context).colorScheme.error,
                      ),
                    )
                  : null,
              trailing: OutlinedButton(
                onPressed: workspace.busy
                    ? null
                    : () => workspace.retry(request),
                child: const Text('使用原请求重试'),
              ),
            ),
        ],
        const SizedBox(height: 18),
        if (workspace?.materialId != null && nav != null)
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              FilledButton(
                key: const ValueKey('progress-open-current-course'),
                onPressed: () => nav!.push(ShellPageId.study),
                child: Text(workspace!.readingOnly ? '打开阅读稿' : '去学习'),
              ),
              OutlinedButton(
                key: const ValueKey('progress-review-current-course'),
                onPressed: () => nav!.push(ShellPageId.review),
                child: const Text('审查文稿（可选）'),
              ),
            ],
          ),
      ],
    );
  }
}
