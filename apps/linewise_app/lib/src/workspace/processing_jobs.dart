import 'dart:io';

import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import 'controller.dart';
import 'alignment_review.dart';
import 'media_configuration_failure.dart';
import 'ui.dart';
import 'stage_progress_view.dart';

/// Presentation labels only. Actual per-job stage is persisted by Rust.
const processingStageNames = {
  'asr': '识别语音',
  'segment': '整理句子',
  'refill': '核对词语时间',
  'resegment': '整理句子',
  'rewrite': '整理文稿',
  'mute': '准备学习音频',
  'translate': '翻译',
  'export': '导出学习数据',
};

const _names = {
  'subtitle': '字幕导入',
  'text_memory': '文稿导入',
  'text_file': '文稿导入',
  'audio_source': '语音识别',
  'audio_pcm': '语音识别',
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

const _batchFailureMessages = {
  'course_batch.audio_boundary_conflict': '批次声音衔接未完成，前后句范围存在冲突。原文、译文和已保存课程保留。',
  'course_batch.save_conflict': '保存课程时检测到资料版本冲突，已有结果保留；请继续原任务核对。',
};

String? _displayName(Map<String, dynamic> job) => switch (job['display_name']) {
  final String name when name.isNotEmpty => name,
  _ => null,
};

String _failureDetailLabel(Map<String, dynamic> job) =>
    (job['failure']?['code'] as String?)?.endsWith(
          'semantic_invalid_response',
        ) ==
        true
    ? '响应校验详情'
    : '服务返回';

/// Each card reads only its own durable projection. Session events have no job
/// identity, so their percentages/completion messages cannot describe this job.
class _JobProgress extends StatelessWidget {
  const _JobProgress(this.job);
  final Map<String, dynamic> job;

  static const _running = {
    'asr': '正在语音识别',
    'segment': '正在整理句子',
    'refill': '正在核对词语时间',
    'resegment': '正在整理句子',
    'rewrite': '正在清洗文稿',
    'mute': '正在准备学习音频',
    'translate': '正在翻译',
    'export': '正在导出学习数据',
  };

  @override
  Widget build(BuildContext context) {
    final stage = job['stage'] == null
        ? '尚无工序记录'
        : '最后记录工序：${processingStageNames[job['stage']] ?? '其他处理工序'}';
    final measured = (job['stage_progress'] as List? ?? const [])
        .whereType<Map>()
        .toList();
    final nativeActive = measured
        .where(
          (p) =>
              const {'alignment', 'acoustic'}.contains(p['stage']) &&
              const {'running', 'waiting_for_provider'}.contains(p['status']) &&
              p['measurement_issue'] == null,
        )
        .toList();
    final verificationActive = measured.any(
      (p) =>
          p['stage'] == 'verification' &&
          const {'running', 'waiting_for_provider'}.contains(p['status']) &&
          p['measurement_issue'] == null,
    );
    final activeMessage = nativeActive.isEmpty
        ? verificationActive
              ? '正在独立核对'
              : _running[job['stage']] ?? '正在处理，等待工序记录'
        : nativeActive.any((p) => p['stage'] == 'alignment')
        ? '正在对齐文字与声音'
        : '正在校正声音边界';
    final message = switch (job['state']) {
      'active' => activeMessage,
      'restoring' => '正在恢复任务 · $stage',
      'cancelling' => '正在停止任务 · $stage',
      'queued' => '等待开始处理',
      'completed' =>
        job['completion_notice'] is Map ? '课程已保存，部分处理未完成' : '处理完成，结果已保存',
      'cancelled' => '任务已停止 · $stage',
      'interrupted' => '任务已中断 · $stage',
      'awaiting_retry' => '等待继续 · $stage',
      'needs_manual' =>
        measured.isNotEmpty ? '处理未完成，请查看阶段与原因' : '处理未完成 · $stage',
      _ => '进度待确认',
    };

    final running = const [
      'active',
      'restoring',
      'cancelling',
    ].contains(job['state']);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Semantics(
          liveRegion: true,
          child: Text(
            message,
            key: ValueKey('job-progress-status-${job['request_id']}'),
            style: const TextStyle(fontWeight: FontWeight.w600),
          ),
        ),
        if (running && measured.isEmpty) ...[
          const SizedBox(height: 8),
          LinearProgressIndicator(
            key: ValueKey('job-progress-${job['request_id']}'),
            semanticsLabel: message,
          ),
          const SizedBox(height: 8),
        ],
        for (final progress in measured)
          StageProgressView(
            jobId: job['request_id'] as String,
            value: progress,
          ),
      ],
    );
  }
}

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
      if (workspace.queueBlocker case final blocker?)
        Text(
          '「${_displayName(blocker) ?? '待处理素材'}」${_states[blocker['state']] ?? '等待处理'}，后续任务尚未开始。请在该任务卡片选择可用操作。',
          key: const ValueKey('queue-blocker'),
        ),
      for (final job in workspace.processingJobs)
        Card(
          key: ValueKey('processing-${job['request_id']}'),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (job['display_name'] case final String name
                    when name.isNotEmpty)
                  Text(
                    name,
                    key: ValueKey('job-name-${job['request_id']}'),
                    style: const TextStyle(fontSize: 17),
                  ),
                Text(_names[job['operation']] ?? '本机处理'),
                Text(_states[job['state']] ?? '状态待确认'),
                _JobProgress(job),
                if (job['completion_notice'] case {
                  'affected_sentences': final num count,
                })
                  Text(
                    '当前课程有$count个片段保留原版或需复查，可先使用已有成果。',
                    key: ValueKey('job-completion-notice-${job['request_id']}'),
                  ),
                Text(
                  _batchFailureMessages.containsKey(job['failure']?['code'])
                      ? '失败环节：批次声音衔接／保存课程'
                      : job['stage'] == null
                      ? '尚无工序记录'
                      : '工序：${processingStageNames[job['stage']] ?? '其他处理工序'}',
                  key: ValueKey('job-stage-${job['request_id']}'),
                ),
                if (job['cancel_requested'] == true &&
                    job['state'] != 'cancelled')
                  const Text('停止请求已保存，等待实际处理结束。'),
                if (job['text_failure_decision'] is Map)
                  _TextFailureDecision(
                    job: job,
                    workspace: workspace,
                    nav: nav,
                  ),
                if (job['failure'] is Map &&
                    job['text_failure_decision'] is! Map)
                  Text(
                    _batchFailureMessages[job['failure']['code']] ??
                        (job['failure']['code'] == 'storage.database_corrupt'
                            ? '本地任务资料无法读取，素材仍保留。请先恢复本地资料，再查看原任务。'
                            : MediaConfigurationFailure.fromNativeMessage(
                                    job['failure']['code'] as String? ?? '',
                                  )?.message ??
                                  (job['failure']['kind'] == 'ambiguous'
                                      ? '结果未知，需核对原任务。原记录保留，继续原任务只核对已有结果。'
                                      : job['stage'] == 'asr'
                                      ? '制课未完成。原任务与已保存结果保留，请查看具体阶段和原因。'
                                      : '原任务记录保留，请核对服务设置或继续原任务查看结果。')),
                  ),
                if (workspace.technicalDetails)
                  if (job['failure'] case {'details': final Map details}
                      when job['failure']['code'] != 'storage.database_corrupt')
                    Column(
                      key: ValueKey('provider-failure-${job['request_id']}'),
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(switch (_displayName(job)) {
                          final name? => '$name · ${_failureDetailLabel(job)}',
                          _ => _failureDetailLabel(job),
                        }),
                        Text(
                          [
                            if (details['http_status'] case final int status
                                when status > 0)
                              'HTTP $status',
                            if (details['ws_message_type']
                                case final String type when type.isNotEmpty)
                              'WS 消息：$type',
                            if (details['vendor_code'] case final String code
                                when code.isNotEmpty)
                              code,
                          ].join(' · '),
                        ),
                        SelectableText(details['message'] as String? ?? ''),
                        if (details['request_id'] case final String requestId
                            when requestId.isNotEmpty)
                          SelectableText('服务请求编号：$requestId'),
                      ],
                    ),
                Wrap(
                  spacing: 10,
                  runSpacing: 8,
                  children: [
                    if (Platform.isWindows &&
                        job['operation'] == 'text_file' &&
                        job['requires_native_runtime'] == true)
                      OutlinedButton(
                        key: ValueKey('alignment-review-${job['request_id']}'),
                        onPressed: workspace.ready && !workspace.closing
                            ? () => showAlignmentReview(
                                context,
                                workspace,
                                job['request_id'] as String,
                                onCourseOpened: () =>
                                    nav?.push(ShellPageId.study),
                              )
                            : null,
                        child: const Text('查看对齐候选'),
                      ),
                    if ((job['allowed_actions'] as List? ?? []).contains(
                      'rename',
                    ))
                      OutlinedButton(
                        key: ValueKey('rename-job-${job['request_id']}'),
                        onPressed:
                            workspace.queueActionsInFlight.contains(
                              job['request_id'],
                            )
                            ? null
                            : () async {
                                final name = await editDisplayName(
                                  context,
                                  title: '修改任务名称',
                                  value: job['display_name'] as String? ?? '',
                                );
                                if (name != null) {
                                  await workspace.processingAction(
                                    job,
                                    'rename',
                                    displayName: name,
                                  );
                                }
                              },
                        child: const Text('修改名称'),
                      ),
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
                    if (job['text_failure_decision'] is! Map &&
                        (job['allowed_actions'] as List? ?? []).contains(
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
                    if ((job['allowed_actions'] as List? ?? []).contains(
                      'delete',
                    ))
                      OutlinedButton(
                        key: ValueKey('delete-job-${job['request_id']}'),
                        onPressed:
                            workspace.queueActionsInFlight.contains(
                              job['request_id'],
                            )
                            ? null
                            : () => workspace.processingAction(job, 'delete'),
                        child: const Text('从列表删除'),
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
                                  nav?.push(ShellPageId.study);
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

class _TextFailureDecision extends StatelessWidget {
  const _TextFailureDecision({
    required this.job,
    required this.workspace,
    this.nav,
  });
  final Map<String, dynamic> job;
  final WorkspaceController workspace;
  final ShellNav? nav;
  @override
  Widget build(BuildContext context) {
    final value = job['text_failure_decision'] as Map;
    final enabled =
        workspace.ready &&
        !workspace.closing &&
        !workspace.queueActionsInFlight.contains(job['request_id']);
    String? field(String key) =>
        value[key] is String && (value[key] as String).isNotEmpty
        ? value[key] as String
        : null;
    final provider = field('provider_label') ?? field('provider_identity');
    final model = field('model');
    final canUpgradeRecipe =
        value['stage'] == 'segment' &&
        (value['cue_grouping_version'] ?? 1) == 1 &&
        workspace.currentCueGroupingVersion == 2 &&
        workspace.currentTextServiceIdentity == value['provider_identity'];
    final at = value['occurred_at_ms'];
    String? time;
    if (at is int) {
      try {
        time = DateTime.fromMillisecondsSinceEpoch(at).toLocal().toString();
      } catch (_) {}
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          value['can_keep_original'] == true
              ? '整理仍未完成。可以更换文字服务，或使用原文原声继续制课。'
              : '文字处理未完成，已保留识别原文。请明确选择本次如何继续。',
          key: ValueKey('text-failure-${job['request_id']}'),
        ),
        if (time != null) Text('发生时间：$time'),
        if (provider != null) Text('文字服务：$provider'),
        if (model != null) Text('模型：$model'),
        if (field('stage') case final String stage)
          Text('失败工序：${processingStageNames[stage] ?? stage}'),
        if (field('reason_code') case final String reason)
          Text(
            reason == 'result_unknown'
                ? '原因：服务结果尚未确认。'
                : workspace.technicalDetails
                ? '原因：$reason'
                : '文字服务暂未完成本次处理。',
          ),
        Wrap(
          spacing: 10,
          runSpacing: 8,
          children: [
            if (value['can_retry'] == true)
              FilledButton(
                key: ValueKey('retry-text-${job['request_id']}'),
                onPressed: enabled
                    ? () => workspace.resolveTextFailure(job, 'retry_once')
                    : null,
                child: const Text('重试整理一次'),
              ),
            if (value['can_change_service'] == true) ...[
              if (canUpgradeRecipe)
                FilledButton(
                  key: ValueKey('upgrade-text-recipe-${job['request_id']}'),
                  onPressed: enabled
                      ? () =>
                            workspace.resolveTextFailure(job, 'change_service')
                      : null,
                  child: const Text('采用新划句规则继续'),
                ),
              OutlinedButton(
                key: ValueKey('change-text-service-${job['request_id']}'),
                onPressed: enabled && nav != null
                    ? () => nav!.push(ShellPageId.settings)
                    : null,
                child: const Text('更换文字服务'),
              ),
              OutlinedButton(
                key: ValueKey('apply-text-service-${job['request_id']}'),
                onPressed:
                    enabled &&
                        workspace.currentTextServiceIdentity != null &&
                        workspace.currentTextServiceIdentity !=
                            value['provider_identity']
                    ? () => workspace.resolveTextFailure(job, 'change_service')
                    : null,
                child: const Text('使用已保存的服务重新整理'),
              ),
            ],
            if (value['can_keep_original'] == true)
              FilledButton(
                key: ValueKey('keep-original-${job['request_id']}'),
                onPressed: enabled
                    ? () => workspace.resolveTextFailure(job, 'keep_original')
                    : null,
                child: const Text('使用原文原声继续制课'),
              ),
          ],
        ),
        if (value['can_change_service'] == true)
          const Text('更换并保存文字服务后，回到这里明确选择重新整理；不会自动发送。'),
      ],
    );
  }
}
