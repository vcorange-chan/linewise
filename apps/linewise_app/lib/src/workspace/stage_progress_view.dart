import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

/// Renders the shared engine's measured progress. Counts, percentage and stage
/// completion are supplied by Rust; display never infers a business milestone.
class StageProgressView extends StatelessWidget {
  const StageProgressView({
    super.key,
    required this.jobId,
    required this.value,
  });
  final String jobId;
  final Map value;

  static const _names = {
    'prepare': '准备音频',
    'upload': '上传音频',
    'asr': '语音识别',
    'text': '文本处理',
    'cleanup': '清洗文稿',
    'verification': '独立核对',
    'alignment': '文字与声音对齐（CTC）',
    'acoustic': '声音边界校正（Silero）',
    'translation': '翻译',
    'media': '准备学习音频',
    'publish': '保存课程',
  };
  static const _statuses = {
    'waiting': '等待开始',
    'running': '处理中',
    'waiting_for_provider': '等待服务返回',
    'completed': '已完成',
    'skipped': '无需处理',
    'stopped': '已停止',
    'failed': '未完成',
  };

  String _audioTime(num milliseconds) {
    final seconds = milliseconds.toInt() ~/ 1000;
    return '${seconds ~/ 60}:${(seconds % 60).toString().padLeft(2, '0')}';
  }

  @override
  Widget build(BuildContext context) {
    final stage = value['stage'];
    final title = _names[stage] ?? '处理阶段';
    final status = value['status'];
    final nativeStage = stage == 'alignment' || stage == 'acoustic';
    final skipped = status == 'skipped';
    final lastObservation = value['observation_scope'] == 'last_measured_work';
    final taskFinished =
        lastObservation || value['observation_scope'] == 'finished_task';
    final percent = switch (value['percent']) {
      final num n when n.isFinite && n >= 0 && n <= 100 => n,
      _ => null,
    };
    final completed = switch (value['completed']) {
      final num n when n.isFinite && n >= 0 => n,
      _ => null,
    };
    final total = switch (value['total']) {
      final num n when n.isFinite && n > 0 => n,
      _ => null,
    };
    final basis = value['basis'];
    final String counts;
    if (nativeStage && total == null) {
      counts = taskFinished
          ? '已处理 ${completed?.toInt() ?? '未记录'}项；本次总量未记录。'
          : status == 'running'
          ? '正在处理，完成后显示实际总量。'
          : '实际总量待确认。';
    } else if (value['unit'] == 'audio_ms' && completed != null) {
      final action = stage == 'upload' ? '已上传' : '已处理';
      counts =
          '$action ${_audioTime(completed)} / '
          '${basis == 'whole_source' ? '全课 ' : '已收到 '}'
          '${total == null ? '时长待确认' : _audioTime(total)}';
    } else {
      final unit = switch (value['unit']) {
        'items' => switch (stage) {
          'cleanup' || 'verification' || 'translation' => '段文本',
          'acoustic' => '段音频',
          _ => '项',
        },
        'batches' => '批',
        'bytes' => '字节',
        _ => '',
      };
      counts =
          '已处理 ${completed?.toInt() ?? '待确认'} / '
          '${basis == 'received_input' ? '已收到 ' : '总计 '}'
          '${total?.toInt() ?? '待确认'}$unit';
    }
    final batch = value['batch'];
    final batchIndex = batch is Map ? batch['index'] : null;
    final batchTotal = batch is Map ? batch['total'] : null;
    final batchLabel = batchIndex is int && batchIndex >= 0
        ? '第 ${batchIndex + 1}${batchTotal is int && batchTotal > 0 ? ' / $batchTotal' : ''} 批'
        : null;
    final running = status == 'running' || status == 'waiting_for_provider';
    final progressLabel = skipped
        ? '无需处理'
        : lastObservation
        ? '最近一次处理记录'
        : nativeStage && total == null
        ? (_statuses[status] ?? '状态待确认')
        : percent == null
        ? '进度待确认'
        : '${percent.toInt()}%';
    final identity = '$jobId-$stage-${batchIndex ?? 'all'}';
    return Padding(
      key: ValueKey('stage-progress-row-$identity'),
      padding: const EdgeInsets.only(top: 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            '$title · $progressLabel',
            key: ValueKey('stage-progress-label-$identity'),
            style: const TextStyle(fontWeight: FontWeight.w600),
          ),
          if (!skipped && !lastObservation && (running || percent != null)) ...[
            const SizedBox(height: 6),
            LinearProgressIndicator(
              key: ValueKey('stage-progress-bar-$identity'),
              value: percent == null ? null : percent / 100,
              semanticsLabel: title,
              semanticsValue: percent == null ? '进度待确认' : '${percent.toInt()}%',
            ),
            const SizedBox(height: 6),
          ],
          if (skipped)
            const Text('本批没有新增处理项，无需重复执行。')
          else
            Text(lastObservation ? '最近一次实际处理：$counts' : counts),
          Text(
            [
              lastObservation && status == 'failed'
                  ? '本次阶段未全部完成'
                  : _statuses[status] ?? '状态待确认',
              ?batchLabel,
            ].join(' · '),
          ),
          if (value['text_stream'] case final Map stream
              when status != 'completed' && !skipped && !taskFinished)
            _TextStreamStatus(value: stream),
          if (lastObservation)
            Text(
              status == 'failed' || status == 'stopped'
                  ? '课程已保存，可继续学习；该阶段保留已有结果，详细说明见审查页。'
                  : '这里只显示最近一次阶段记录，不代表整课处理总量。',
            ),
          if (basis == 'received_input' &&
              !nativeStage &&
              !skipped &&
              !taskFinished)
            const Text('按当前已收到的内容计算；收到下一批后比例可能变化。'),
        ],
      ),
    );
  }
}

class _TextStreamStatus extends StatefulWidget {
  const _TextStreamStatus({required this.value});
  final Map value;
  @override
  State<_TextStreamStatus> createState() => _TextStreamStatusState();
}

class _TextStreamStatusState extends State<_TextStreamStatus> {
  Timer? _timer;
  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted && _active) setState(() {});
    });
  }

  bool get _active => const [
    'queued',
    'waiting',
    'thinking',
    'writing',
  ].contains(widget.value['phase']);
  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  static const _phases = {
    'queued': '等待请求名额',
    'waiting': '请求已发起，等待服务响应',
    'thinking': '服务正在思考',
    'writing': '正在接收生成结果',
    'received': '本次响应已收齐',
    'failed': '本次请求失败',
    'stopped': '本次请求已停止',
  };
  @override
  Widget build(BuildContext context) {
    final value = widget.value;
    final model = value['model'] as String? ?? '文字服务';
    final phase = value['phase'];
    final batch = value['batch'];
    final batchIndex = batch is Map ? batch['index'] : null;
    final batchTotal = batch is Map ? batch['total'] : null;
    final requestBatch = batchIndex is int && batchIndex >= 0
        ? '本次请求第${batchIndex + 1}${batchTotal is int && batchTotal > 0 ? '/$batchTotal' : ''}批'
        : null;
    final savedElapsed = (value['elapsed_ms'] as num? ?? 0).toInt();
    final started = (value['started_at_ms'] as num?)?.toInt();
    final elapsed = _active && started != null
        ? math.max(
            savedElapsed,
            math.max(0, DateTime.now().millisecondsSinceEpoch - started),
          )
        : savedElapsed;
    final seconds = elapsed ~/ 1000;
    final count = (value['received_sentences'] as num? ?? 0).toInt();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          [
            model,
            ?requestBatch,
            _phases[phase] ?? '正在等待状态',
            '本次请求累计 ${seconds ~/ 60}分${seconds % 60}秒',
          ].join(' · '),
        ),
        if (value['stage'] != 'verification')
          Text('本次已返回 $count 个句子候选；保存进度见处理阶段。'),
        if (value['error'] case final String error when error.isNotEmpty)
          Text(
            error,
            style: TextStyle(color: Theme.of(context).colorScheme.error),
          ),
      ],
    );
  }
}
