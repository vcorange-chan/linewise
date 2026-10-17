import 'dart:io';

import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import '../workspace/platform.dart';
import '../workspace/ui.dart';

class ImportPage extends StatefulWidget {
  const ImportPage({super.key, required this.nav});
  final ShellNav nav;
  @override
  State<ImportPage> createState() => _ImportPageState();
}

class _ImportPageState extends State<ImportPage> {
  String _language = 'en';
  String? _media;
  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final available = workspace?.ready == true && workspace?.busy == false;
    return WorkspacePage(
      title: '导入素材',
      children: [
        const Text('素材与学习记录保存在本机。视频不会上传；联网整理只发送文稿。'),
        const SizedBox(height: 18),
        DropdownButtonFormField<String>(
          initialValue: _language,
          decoration: const InputDecoration(labelText: '原文语言'),
          items: const [
            DropdownMenuItem(value: 'en', child: Text('英语')),
            DropdownMenuItem(value: 'zh', child: Text('中文')),
          ],
          onChanged: available
              ? (value) => setState(() => _language = value!)
              : null,
        ),
        const SizedBox(height: 16),
        Wrap(
          spacing: 10,
          runSpacing: 10,
          children: [
            FilledButton.icon(
              key: const ValueKey('choose-subtitle'),
              onPressed: !available
                  ? null
                  : () => showActionError(context, () async {
                      final path = await pickPrivateFile(
                        workspace!,
                        subtitle: true,
                      );
                      if (path == null) return;
                      await workspace.importSubtitle(
                        path,
                        _language,
                        audioPath: _media,
                      );
                      if (mounted) widget.nav.push(ShellPageId.progress);
                    }),
              icon: const Icon(Icons.subtitles),
              label: const Text('选择字幕或文稿并导入'),
            ),
            OutlinedButton.icon(
              key: const ValueKey('choose-media'),
              onPressed: !available
                  ? null
                  : () => showActionError(context, () async {
                      final path = await pickPrivateFile(
                        workspace!,
                        subtitle: false,
                      );
                      if (path != null && mounted) {
                        setState(() => _media = path);
                      }
                    }),
              icon: const Icon(Icons.video_file),
              label: const Text('选择音视频'),
            ),
          ],
        ),
        if (_media != null) ...[
          const SizedBox(height: 12),
          Text('已选择：${File(_media!).uri.pathSegments.last}'),
          const SizedBox(height: 8),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              OutlinedButton(
                onPressed:
                    available &&
                        workspace?.materialId != null &&
                        workspace?.readingOnly != true
                    ? () async {
                        await workspace!.attachMedia(_media!);
                      }
                    : null,
                child: const Text('为当前课程准备音频'),
              ),
              OutlinedButton(
                onPressed:
                    available && (Platform.isWindows || Platform.isAndroid)
                    ? () async {
                        await workspace!.importAudio(_media!, _language);
                        if (mounted) widget.nav.push(ShellPageId.progress);
                      }
                    : null,
                child: const Text('无字幕 · 本地识别'),
              ),
            ],
          ),
          Text(
            Platform.isAndroid
                ? '请先在设置中导入本地识别模型，并配置分句服务。'
                : '请先在设置中指定识别程序和模型，并配置分句服务。',
          ),
          const Text('本地模型负责语音识别；整理为课程句子还需要所配置的服务。请先保存设置，再开始长素材识别。'),
        ],
        const SizedBox(height: 24),
        Row(
          children: [
            const Expanded(child: Text('本地课程', style: TextStyle(fontSize: 17))),
            IconButton(
              tooltip: '刷新课程',
              onPressed: available ? workspace!.refresh : null,
              icon: const Icon(Icons.refresh),
            ),
          ],
        ),
        if (workspace?.library.isEmpty != false) const Text('还没有课程，选择字幕开始。'),
        for (final item in workspace?.library ?? <Map<String, dynamic>>[])
          ListTile(
            key: ValueKey('course-${item['material_id']}'),
            contentPadding: EdgeInsets.zero,
            leading: const Icon(Icons.library_books),
            title: Text(
              '${item['language']} · ${item['sentence_count']} 句${item['reading_only'] == true ? ' · 阅读稿' : ''}',
            ),
            subtitle: Text((item['material_id'] as String).substring(0, 12)),
            trailing: const Icon(Icons.chevron_right),
            onTap: !available
                ? null
                : () async {
                    await workspace!.openCourse(item['material_id'] as String);
                    if (mounted) widget.nav.push(ShellPageId.study);
                  },
          ),
      ],
    );
  }
}
