import 'package:flutter/material.dart';

import '../mock/demo_data.dart';
import '../shell/widgets.dart';
import '../theme.dart';

/// 学习模式（语义对齐 04 §1：模式与音轨/文本自动绑定）。
enum StudyMode { continuous, intensive }

/// 学习模式扩展：用户语文案。
///
/// TODO(R4)：[trackLabel] 与页内 `_mode == continuous ? raw : clean`
/// 的文本轨源选择是反转门——接线时删除壳内绑定，文本轨改由 ViewState
/// 下发（06 §3.1：模式自动绑定由 Rust 状态机决定源，UI 绝不自己
/// switch，换源只在句边界）；模式开关保留（开关是用户意图，源选择不是）。
extension StudyModeX on StudyMode {
  String get label => switch (this) {
        StudyMode.continuous => '连续播放',
        StudyMode.intensive => '精听听写',
      };

  /// 当前展示的文本轨：连续 = 原始字幕；精听 = 润色稿。
  String get trackLabel => switch (this) {
        StudyMode.continuous => '原始字幕',
        StudyMode.intensive => '润色稿',
      };
}

/// 学习页骨架：舞台（画面+字幕占位）+ 句列表（演示数据）。
///
/// 仅视图状态（当前句 / 模式 / 播放图标），无播放引擎、无任何比对逻辑。
class StudyPage extends StatefulWidget {
  const StudyPage({super.key});

  @override
  State<StudyPage> createState() => _StudyPageState();
}

class _StudyPageState extends State<StudyPage> {
  int _cur = 0;
  bool _playing = false;
  StudyMode _mode = StudyMode.continuous;

  DemoSentence get _s => demoSentences[_cur];

  void _jump(int delta) => setState(() {
        _cur = (_cur + delta).clamp(0, demoSentences.length - 1);
        _playing = false;
      });

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(14),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Expanded(
            child: Column(
              children: [
                _buildControls(),
                const SizedBox(height: 10),
                _buildStage(),
                const SizedBox(height: 8),
                _buildTimeline(),
                const SizedBox(height: 10),
                _buildTransport(),
                const SizedBox(height: 10),
                if (_mode == StudyMode.intensive) _buildDictationPlaceholder(),
              ],
            ),
          ),
          const SizedBox(width: 14),
          SizedBox(width: 360, child: _buildSentenceList()),
        ],
      ),
    );
  }

  Widget _buildControls() {
    return Wrap(
      spacing: 10,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Container(
          decoration: BoxDecoration(
            border: Border.all(color: ShellColors.line2),
            borderRadius: BorderRadius.circular(6),
            color: ShellColors.bg2,
          ),
          child: Row(
            children: [
              for (final m in StudyMode.values)
                InkWell(
                  onTap: () => setState(() => _mode = m),
                  child: Container(
                    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
                    decoration: BoxDecoration(
                      color: _mode == m ? ShellColors.bg3 : Colors.transparent,
                      borderRadius: BorderRadius.circular(5),
                    ),
                    child: Text(
                      m.label,
                      style: TextStyle(
                        fontSize: 12,
                        color: _mode == m ? ShellColors.accent : ShellColors.fg1,
                        fontWeight: _mode == m ? FontWeight.w600 : FontWeight.w400,
                      ),
                    ),
                  ),
                ),
            ],
          ),
        ),
        AppChip('文本 · ${_mode.trackLabel}', color: ShellColors.accent),
        const AppChip('演示素材', color: ShellColors.fg1),
      ],
    );
  }

  Widget _buildStage() {
    return AspectRatio(
      aspectRatio: 16 / 7,
      child: Container(
        decoration: BoxDecoration(
          color: const Color(0xFF05070A),
          border: Border.all(color: ShellColors.line),
          borderRadius: BorderRadius.circular(8),
        ),
        child: Stack(
          children: [
            Positioned(
              top: 8,
              left: 10,
              child: IgnorePointer(
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                  decoration: BoxDecoration(
                    color: Colors.black38,
                    border: Border.all(color: ShellColors.line2),
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text('演示视频画面', style: mono(10.5, ShellColors.fg1)),
                ),
              ),
            ),
            Positioned(
              top: 8,
              right: 10,
              child: Text('${fmtSec(_s.start)} / ${fmtSec(demoDuration)}', style: mono(11, ShellColors.fg1)),
            ),
            Align(
              alignment: const Alignment(0, 0.55),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 40),
                child: FittedBox(
                  fit: BoxFit.scaleDown,
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        _mode == StudyMode.continuous ? _s.raw : _s.clean,
                        textAlign: TextAlign.center,
                        style: const TextStyle(
                          fontSize: 20,
                          height: 1.45,
                          color: ShellColors.fg,
                        ),
                      ),
                      const SizedBox(height: 6),
                      Text(
                        _s.zh,
                        textAlign: TextAlign.center,
                        style: const TextStyle(fontSize: 13, color: ShellColors.fg1),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  /// 句时间条：按句长分段，当前句高亮（纯展示）。
  Widget _buildTimeline() {
    return SizedBox(
      height: 10,
      child: Row(
        children: [
          for (final (i, s) in demoSentences.indexed)
            Expanded(
              flex: ((s.end - s.start) * 10).round().clamp(1, 100),
              child: Container(
                margin: const EdgeInsets.symmetric(horizontal: 0.5),
                color: i == _cur
                    ? ShellColors.accent
                    : i < _cur
                        ? ShellColors.bg3
                        : const Color(0xFF1A2230).withValues(alpha: 0.5),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildTransport() {
    Widget btn(String glyph, VoidCallback onTap, {bool primary = false}) {
      return InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(6),
        child: Container(
          width: 40,
          height: 32,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: primary ? ShellColors.accent : ShellColors.bg2,
            border: Border.all(color: primary ? ShellColors.accent : ShellColors.line2),
            borderRadius: BorderRadius.circular(6),
          ),
          child: Text(
            glyph,
            style: TextStyle(
              fontFamily: 'Consolas',
              fontSize: 14,
              color: primary ? ShellColors.bg : ShellColors.fg,
            ),
          ),
        ),
      );
    }

    return Row(
      children: [
        btn('⏮', () => _jump(-1)),
        const SizedBox(width: 6),
        btn(_playing ? '⏸' : '▶', () => setState(() => _playing = !_playing), primary: true),
        const SizedBox(width: 6),
        btn('⏭', () => _jump(1)),
        const SizedBox(width: 6),
        btn('↻', () => setState(() => _playing = true)),
        const SizedBox(width: 14),
        Flexible(
          child: Text(
            '#${_cur + 1}/${demoSentences.length} · ${fmtSec(_s.start)}–${fmtSec(_s.end)}',
            overflow: TextOverflow.ellipsis,
            style: mono(12, ShellColors.fg1),
          ),
        ),
        const Spacer(),
        Flexible(
          child: Text(
            _mode == StudyMode.continuous ? '像看剧一样理解内容' : '逐句细听 · 听完打出来',
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 11.5, color: ShellColors.fg2),
          ),
        ),
      ],
    );
  }

  Widget _buildDictationPlaceholder() {
    return Panel(
      title: '听写练习',
      trailing: const Text('正式版开放', style: TextStyle(fontSize: 11, color: ShellColors.fg2)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Container(
            height: 56,
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
            decoration: BoxDecoration(
              color: ShellColors.bg,
              border: Border.all(color: ShellColors.line2),
              borderRadius: BorderRadius.circular(6),
            ),
            alignment: Alignment.centerLeft,
            child: const Text(
              '听完本句后把听到的话打在这里（本版暂不比对答案）',
              style: TextStyle(fontSize: 12.5, color: ShellColors.fg2),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSentenceList() {
    return Container(
      decoration: BoxDecoration(
        color: ShellColors.bg1,
        border: Border.all(color: ShellColors.line),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        children: [
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
            decoration: const BoxDecoration(
              border: Border(bottom: BorderSide(color: ShellColors.line)),
            ),
            child: Text('${_mode.trackLabel} · ${demoSentences.length} 句 · 演示数据',
                style: mono(11)),
          ),
          Expanded(
            child: ListView.builder(
              itemCount: demoSentences.length,
              itemBuilder: (context, i) {
                final s = demoSentences[i];
                final cur = i == _cur;
                return InkWell(
                  onTap: () => setState(() {
                    _cur = i;
                    _playing = false;
                  }),
                  child: Container(
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
                    decoration: BoxDecoration(
                      color: cur ? const Color(0xFF10202C) : Colors.transparent,
                      border: Border(
                        left: BorderSide(
                          width: 2,
                          color: cur ? ShellColors.accent : Colors.transparent,
                        ),
                      ),
                    ),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        SizedBox(
                          width: 24,
                          child: Text('${i + 1}', style: mono(11)),
                        ),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                _mode == StudyMode.continuous ? s.raw : s.clean,
                                style: TextStyle(
                                  fontSize: 12.5,
                                  height: 1.45,
                                  color: cur ? ShellColors.fg : ShellColors.fg1,
                                ),
                              ),
                              Text(s.zh,
                                  style: const TextStyle(
                                      fontSize: 11.5, color: ShellColors.fg2)),
                            ],
                          ),
                        ),
                        const SizedBox(width: 6),
                        Column(
                          children: [
                            if (s.changed)
                              Container(
                                width: 7,
                                height: 7,
                                margin: const EdgeInsets.only(bottom: 4),
                                decoration: const BoxDecoration(
                                  color: ShellColors.warn,
                                  shape: BoxShape.circle,
                                ),
                              ),
                            if (s.suggest)
                              Container(
                                width: 7,
                                height: 7,
                                decoration: const BoxDecoration(
                                  color: ShellColors.fg1,
                                  shape: BoxShape.circle,
                                ),
                              ),
                          ],
                        ),
                      ],
                    ),
                  ),
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
