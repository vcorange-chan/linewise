import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import 'controller.dart';

/// Presentation labels only. Actual per-job stage is persisted by Rust.
const processingStageNames = {
  'asr': '识别语音',
  'segment': '整理句子',
  'refill': '核对词语时间',
  'resegment': '拆分长句',
  'rewrite': '整理文稿',
  'mute': '准备学习音频',
  'translate': '翻译',
  'export': '导出课程',
};

const _names = {
  'subtitle': '字幕导入',
  'text_memory': '文稿导入',
  'text_file': '文稿导入',
  'audio_source': '本地语音识别',
  'audio_pcm': '本地语音识别',
  'local_transcript': '识别文稿整理',
  'prepare': '整理文稿与翻译',
};
const _states = {
  'queued': '排队中',
  'active': '处理中',
  'awaiting_retry': '等待确认或继续',
  'needs_manual': '需要处理',
  'cancelling': '正在停止',
  'interrupted': '上次处理已中断',
  'restoring': '正在恢复',
  'completed': '已完成',
  'cancelled': '已停止',
};

/// Labels only. All task actions come from the Rust allowed_actions projection.
class ProcessingJobsPanel extends StatelessWidget {
  const ProcessingJobsPanel({super.key, required this.workspace, this.nav});
  final WorkspaceController workspace;
  final ShellNav? nav;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Row(
        children: [
          Expanded(
            child: Text(
              '本机任务 · ${workspace.queueDepth} 项排队中',
              style: const TextStyle(fontSize: 17),
            ),
          ),
          IconButton(
            tooltip: '刷新处理进度',
            onPressed: workspace.refreshProcessing,
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      const Text('新素材先保存到队列。完成后选择打开结果，不会切走当前课程。'),
      if (workspace.queueNotice case final message?) Text(message),
      for (final job in workspace.processingJobs)
        Card(
          key: ValueKey('processing-${job['request_id']}'),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '任务 ${job['enqueue_seq']} · ${_names[job['operation']] ?? '本机处理'}',
                ),
                Text(_states[job['state']] ?? '状态待确认'),
                Text(
                  job['stage'] == null
                      ? '尚无工序记录'
                      : '工序：${processingStageNames[job['stage']] ?? '其他处理工序'}',
                  key: ValueKey('job-stage-${job['request_id']}'),
                ),
                if (job['cancel_requested'] == true &&
                    job['state'] != 'cancelled')
                  const Text('停止请求已保存，等待实际处理结束。'),
                if (job['failure'] is Map)
                  Text(
                    job['failure']['kind'] == 'ambiguous'
                        ? '结果未知，需核对原任务。原记录保留，继续原任务只核对已有结果。'
                        : job['stage'] == 'asr'
                        ? '本地语音识别未完成。原任务与已保存的结果保留，请检查本地工具、音频和模型。'
                        : '原任务记录保留，请核对服务设置或继续原任务查看结果。',
                  ),
                Wrap(
                  spacing: 10,
                  runSpacing: 8,
                  children: [
                    if ((job['allowed_actions'] as List? ?? []).contains(
                      'cancel',
                    ))
                      OutlinedButton(
                        key: ValueKey('cancel-job-${job['request_id']}'),
                        onPressed:
                            workspace.queueActionsInFlight.contains(
                              job['request_id'],
                            )
                            ? null
                            : () => workspace.processingAction(job, 'cancel'),
                        child: const Text('停止此任务'),
                      ),
                    if ((job['allowed_actions'] as List? ?? []).contains(
                      'resume',
                    ))
                      OutlinedButton(
                        key: ValueKey('resume-job-${job['request_id']}'),
                        onPressed:
                            workspace.queueActionsInFlight.contains(
                              job['request_id'],
                            )
                            ? null
                            : () => workspace.processingAction(job, 'resume'),
                        child: const Text('继续原任务'),
                      ),
                    if (job['state'] == 'completed')
                      FilledButton(
                        key: ValueKey('open-job-${job['request_id']}'),
                        onPressed: workspace.busy
                            ? null
                            : () async {
                                await workspace.openProcessingResult(
                                  job['request_id'] as String,
                                );
                                if (context.mounted &&
                                    workspace.notice == '已打开任务保存的课程结果。') {
                                  nav?.push(ShellPageId.review);
                                }
                              },
                        child: const Text('打开结果'),
                      ),
                  ],
                ),
              ],
            ),
          ),
        ),
      const SizedBox(height: 18),
    ],
  );
}
