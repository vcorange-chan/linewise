import 'package:flutter/material.dart';

import '../workspace/ui.dart';
import '../workspace/review_flags.dart';
import '../shell/nav_model.dart';
import '../workspace/source_coverage_view.dart';
import '../workspace/realtime_dictation.dart';
import '../widgets/voice_answer_input.dart';
import '../widgets/playback_timeline.dart';
import '../theme.dart';

class StudyPage extends StatefulWidget {
  const StudyPage({super.key, this.nav});
  final ShellNav? nav;
  @override
  State<StudyPage> createState() => _StudyPageState();
}

class _StudyPageState extends State<StudyPage> {
  final _input = TextEditingController();
  String? _sentenceId;
  bool _showText = true;
  bool _showTranslation = true;
  bool _showAnswer = false;
  bool _showSentenceText = false;
  bool _voiceActive = false;
  @override
  void initState() {
    super.initState();
    _input.addListener(_changed);
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _input.removeListener(_changed);
    _input.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final view = workspace?.playback;
    final sentence = workspace?.currentSentence;
    final available = workspace?.ready == true && workspace?.busy == false;
    if (sentence != null && _sentenceId != sentence['sentence_id']) {
      _sentenceId = sentence['sentence_id'] as String;
      _showAnswer = false;
      _voiceActive = false;
      _input.removeListener(_changed);
      _input.clear();
      _input.addListener(_changed);
    }
    final composing =
        _input.value.composing.isValid && !_input.value.composing.isCollapsed;
    return WorkspacePage(
      title: '学习',
      children: [
        if (workspace?.course != null)
          SourceCoverageView(
            course: workspace!.course!,
            enabled: available,
            onOpenSource: (id) => workspace.openCourse(id),
          ),
        if (workspace?.materialId != null &&
            sentence != null &&
            widget.nav != null)
          Align(
            alignment: Alignment.centerRight,
            child: OutlinedButton.icon(
              key: const ValueKey('review-current-sentence'),
              onPressed: !available
                  ? null
                  : () => widget.nav!.openSentenceReview(
                      materialId: workspace!.materialId!,
                      sentenceId: sentence['sentence_id'] as String,
                    ),
              icon: Icon(
                Icons.fact_check_outlined,
                color: sentenceReviewReason(sentence) == null
                    ? null
                    : ShellColors.err,
              ),
              label: const Text('审查当前句（可选）'),
            ),
          ),
        if (workspace?.readingOnly != true)
          Text(
            view?['mode'] == 'intensive' ? '逐句精听' : '连续播放',
            style: const TextStyle(fontSize: 17),
          ),
        if (sentence == null)
          const NoCourse()
        else if (workspace!.readingOnly) ...[
          Text(
            workspace.course?['reading_notice'] as String? ??
                '阅读稿没有音频时间轴，可阅读和翻译。',
          ),
          const SizedBox(height: 16),
          for (final item in workspace.sentences) ...[
            SentenceText(sentence: item),
            const Divider(),
          ],
        ] else ...[
          const SizedBox(height: 12),
          SizedBox(
            height: (MediaQuery.sizeOf(context).height * 0.34).clamp(
              120.0,
              260.0,
            ),
            child: ColoredBox(
              color: Colors.black,
              child:
                  workspace.device?.buildVideo() ??
                  const Center(child: Icon(Icons.headphones)),
            ),
          ),
          PlaybackTimeline(
            key: ValueKey('timeline-${workspace.materialId}'),
            materialId: workspace.materialId!,
            generation: (view?['generation'] as num? ?? 0).toInt(),
            positionMs: (view?['position_ms'] as num? ?? 0).toInt(),
            durationMs: (view?['duration_ms'] as num? ?? 0).toInt(),
            enabled: available,
            onSeek: (position) => workspace.run(
              () => workspace.playbackIntent({
                'seek': {'position_ms': position},
              }),
            ),
          ),
          const SizedBox(height: 12),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              FilledButton.icon(
                key: const ValueKey('play-pause'),
                onPressed: !available
                    ? null
                    : () => workspace.run(
                        () => workspace.playbackIntent({
                          (view?['playing'] == true ? 'pause' : 'play'):
                              <String, dynamic>{},
                        }),
                      ),
                icon: Icon(
                  view?['playing'] == true ? Icons.pause : Icons.play_arrow,
                ),
                label: Text(view?['playing'] == true ? '暂停' : '播放'),
              ),
              IconButton(
                key: const ValueKey('previous-sentence'),
                tooltip: '上一句',
                onPressed: available && view?['can_previous_sentence'] == true
                    ? () => workspace.run(
                        () => workspace.playbackIntent({
                          'previous_sentence': <String, dynamic>{},
                        }),
                      )
                    : null,
                icon: const Icon(Icons.chevron_left),
              ),
              IconButton(
                key: const ValueKey('next-sentence'),
                tooltip: '下一句',
                onPressed: available && view?['can_next_sentence'] == true
                    ? () => workspace.run(
                        () => workspace.playbackIntent({
                          'next_sentence': <String, dynamic>{},
                        }),
                      )
                    : null,
                icon: const Icon(Icons.chevron_right),
              ),
              DropdownButton<String>(
                value: view?['mode'] as String? ?? 'continuous',
                items: const [
                  DropdownMenuItem(value: 'continuous', child: Text('连续模式')),
                  DropdownMenuItem(value: 'intensive', child: Text('逐句精听')),
                ],
                onChanged: !available
                    ? null
                    : (mode) => workspace.run(
                        () => workspace.playbackIntent({
                          'mode': {'mode': mode},
                        }),
                      ),
              ),
              DropdownButton<double>(
                value: (view?['rate'] as num? ?? 1).toDouble(),
                items: [0.5, 0.75, 1.0, 1.25, 1.5, 2.0]
                    .map(
                      (rate) => DropdownMenuItem(
                        value: rate,
                        child: Text('${rate}x'),
                      ),
                    )
                    .toList(),
                onChanged: !available
                    ? null
                    : (rate) => workspace.run(
                        () => workspace.playbackIntent({
                          'rate': {'rate': rate},
                        }),
                      ),
              ),
              OutlinedButton(
                key: const ValueKey('loop-current-sentence'),
                style: view?['loop_active'] == true
                    ? OutlinedButton.styleFrom(
                        backgroundColor: ShellColors.accent,
                        foregroundColor: ShellColors.bg,
                      )
                    : null,
                onPressed: !available
                    ? null
                    : () => workspace.run(
                        () => workspace.playbackIntent({
                          'loop': {
                            'start_ms': sentence['start_ms'],
                            'end_ms': sentence['end_ms'],
                          },
                        }),
                      ),
                child: const Text('循环本句'),
              ),
              TextButton(
                key: const ValueKey('clear-sentence-loop'),
                onPressed: !available
                    ? null
                    : () => workspace.run(
                        () => workspace.playbackIntent({
                          'loop': {'start_ms': null, 'end_ms': null},
                        }),
                      ),
                child: const Text('取消循环'),
              ),
            ],
          ),
          if (view?['pending_mode'] != null) const Text('将在句末切换模式。'),
          const SizedBox(height: 10),
          DropdownButtonFormField<String>(
            initialValue: sentence['sentence_id'] as String,
            key: ValueKey('selected-${sentence['sentence_id']}'),
            isExpanded: true,
            decoration: const InputDecoration(labelText: '选择句子'),
            items: [
              for (final (index, item) in workspace.sentences.indexed)
                DropdownMenuItem(
                  value: item['sentence_id'] as String,
                  child: Text(
                    _showSentenceText
                        ? '${index + 1}. ${item['clean_text']}'
                        : '第${index + 1}句',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
            ],
            onChanged: !available
                ? null
                : (id) => workspace.run(
                    () => workspace.playbackIntent({
                      'select': {'sentence_id': id},
                    }),
                  ),
          ),
          CheckboxListTile(
            key: const ValueKey('sentence-menu-show-text'),
            contentPadding: EdgeInsets.zero,
            dense: true,
            controlAffinity: ListTileControlAffinity.leading,
            title: const Text('选句列表显示文稿'),
            value: _showSentenceText,
            onChanged: (value) => setState(() => _showSentenceText = value!),
          ),
          const SizedBox(height: 12),
          Wrap(
            spacing: 8,
            children: [
              TextButton(
                onPressed: () => setState(() => _showText = !_showText),
                child: Text(_showText ? '隐藏文稿' : '显示文稿'),
              ),
              TextButton(
                onPressed: () =>
                    setState(() => _showTranslation = !_showTranslation),
                child: Text(_showTranslation ? '隐藏译文' : '显示译文'),
              ),
              TextButton(
                onPressed: () => setState(() => _showAnswer = !_showAnswer),
                child: Text(_showAnswer ? '隐藏答案' : '显示答案'),
              ),
            ],
          ),
          if (_showText)
            SentenceText(
              sentence: sentence,
              displayText: view?['text'] as String?,
              playbackSpans: view?['text_spans'] as List<dynamic>?,
              showTranslation: false,
            ),
          if (_showTranslation)
            Padding(
              key: const ValueKey('study-translation'),
              padding: const EdgeInsets.only(top: 8, bottom: 12),
              child:
                  sentence['translation'] is String &&
                      (sentence['translation'] as String).trim().isNotEmpty
                  ? SelectableText(
                      sentence['translation'] as String,
                      style: const TextStyle(color: ShellColors.fg1),
                    )
                  : const Text('当前句尚未生成译文，可到审查页整理与翻译。'),
            ),
          if (_showAnswer) ...[
            const Text('RAW · 原文', style: TextStyle(color: ShellColors.fg1)),
            SelectableText(sentence['raw_text'] as String),
          ],
          const Divider(),
          VoiceAnswerInput(
            key: ValueKey('voice-${sentence['sentence_id']}'),
            controller: _input,
            enabled: available,
            runtimeLog: workspace.runtimeLog,
            technicalDetails: workspace.technicalDetails,
            api: switch (workspace.api) {
              RealtimeDictationApi api => api,
              _ => null,
            },
            onActiveChanged: (active) {
              if (mounted) setState(() => _voiceActive = active);
            },
          ),
          const SizedBox(height: 10),
          Align(
            alignment: Alignment.centerLeft,
            child: FilledButton(
              key: const ValueKey('submit-dictation'),
              onPressed:
                  available &&
                      !_voiceActive &&
                      !composing &&
                      _input.text.isNotEmpty
                  ? () => workspace.submit(_input.text, composing)
                  : null,
              child: Text(composing ? '请先完成输入法组词' : '核对并保存'),
            ),
          ),
          if (workspace.score?['outcome'] == 'scored') ...[
            const SizedBox(height: 12),
            const Text('核对完成，记录已保存在本机。'),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final token in workspace.score!['tokens'] as List)
                  if (token['verdict'] != 'correct')
                    Text(
                      token['verdict'] == 'extra'
                          ? '多写：${token['actual']}'
                          : token['expected'] as String? ?? '',
                      style: TextStyle(
                        color: token['verdict'] == 'wrong'
                            ? ShellColors.err
                            : token['verdict'] == 'marked'
                            ? ShellColors.warn
                            : ShellColors.fg1,
                      ),
                    ),
              ],
            ),
          ],
        ],
      ],
    );
  }
}
