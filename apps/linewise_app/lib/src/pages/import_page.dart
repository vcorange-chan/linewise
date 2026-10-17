import 'package:flutter/material.dart';

import '../mock/demo_data.dart';
import '../shell/nav_model.dart';
import '../shell/widgets.dart';
import '../theme.dart';

/// 导入页骨架：拖放区占位（不接真文件对话框）+ 演示素材入口（跳学习页）。
class ImportPage extends StatelessWidget {
  const ImportPage({super.key, required this.nav});

  final ShellNav nav;

  @override
  Widget build(BuildContext context) {
    return ListView(
      padding: const EdgeInsets.all(18),
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.baseline,
          textBaseline: TextBaseline.alphabetic,
          children: [
            const Text('导入素材', style: TextStyle(fontSize: 18, fontWeight: FontWeight.w600)),
            const SizedBox(width: 10),
            const Expanded(
              child: Text('视频或音频，最长四小时；可附带字幕文件。',
                  style: TextStyle(fontSize: 12, color: ShellColors.fg1)),
            ),
          ],
        ),
        const SizedBox(height: 2),
        Text('① 选择文件 → ② 处理设置 → ③ 处理进度 → ④ 审查文稿 → ⑤ 学习',
            style: mono(11)),
        const SizedBox(height: 14),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 720),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _DropZone(onTap: () => _comingSoon(context)),
              const SizedBox(height: 12),
              Panel(
                title: '字幕（可选）',
                trailing: Text('自动识别编码', style: mono(11)),
                child: Row(
                  children: [
                    OutlinedButton(
                      onPressed: null,
                      child: const Text('选择字幕文件'),
                    ),
                    const SizedBox(width: 10),
                    const Expanded(
                      child: Text(
                        '不附字幕时将自动识别语音生成文稿；正式版开放文件选择。',
                        style: TextStyle(fontSize: 12, color: ShellColors.fg2),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 12),
              Row(
                children: [
                  FilledButton.icon(
                    onPressed: () => nav.push(ShellPageId.study),
                    icon: const Icon(Icons.play_arrow, size: 16),
                    label: const Text('打开演示素材 · 免处理直接学习'),
                  ),
                  const SizedBox(width: 10),
                  OutlinedButton(
                    onPressed: () => nav.selectRoot(ShellPageId.progress),
                    child: const Text('查看处理进度'),
                  ),
                ],
              ),
              const SizedBox(height: 18),
              Panel(
                title: '最近素材',
                trailing: Text('演示', style: mono(11)),
                child: _DemoMaterialCard(onOpen: () => nav.push(ShellPageId.study)),
              ),
              const SizedBox(height: 14),
              const NoticeBox(
                '素材与学习记录只保存在这台设备上；视频内容不会被上传。',
              ),
            ],
          ),
        ),
      ],
    );
  }

  void _comingSoon(BuildContext context) {
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text('文件选择将在正式版接入，可先打开演示素材体验')),
    );
  }
}

class _DropZone extends StatelessWidget {
  const _DropZone({required this.onTap});

  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return DashedBorder(
      child: InkWell(
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.symmetric(vertical: 30),
          decoration: BoxDecoration(
            color: ShellColors.bg1,
            borderRadius: BorderRadius.circular(10),
          ),
          child: Column(
            children: [
              const Text('⤓', style: TextStyle(fontSize: 28, color: ShellColors.fg2)),
              const SizedBox(height: 6),
              const Text(
                '拖入或点击选择 视频 / 音频',
                style: TextStyle(fontSize: 14, color: ShellColors.fg),
              ),
              const SizedBox(height: 4),
              Text(
                '常见格式均可 · 最长四小时 · 字幕可选',
                style: mono(11.5),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _DemoMaterialCard extends StatelessWidget {
  const _DemoMaterialCard({required this.onOpen});

  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      decoration: BoxDecoration(
        color: ShellColors.bg2,
        border: Border.all(color: ShellColors.line),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Row(
        children: [
          Container(
            width: 44,
            height: 30,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: ShellColors.bg3,
              borderRadius: BorderRadius.circular(4),
            ),
            child: Text('▶ VID', style: mono(10)),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(demoMaterialName, style: mono(12.5, ShellColors.fg)),
                const SizedBox(height: 2),
                const Text(
                  '01:07 · 英语 → 中文 · 已就绪 · 句 14',
                  style: TextStyle(fontSize: 11, color: ShellColors.fg2),
                ),
              ],
            ),
          ),
          const AppChip('就绪', color: ShellColors.ok),
          const SizedBox(width: 8),
          OutlinedButton(onPressed: onOpen, child: const Text('打开')),
        ],
      ),
    );
  }
}
