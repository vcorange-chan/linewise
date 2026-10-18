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
  String? _mediaName;
  String? _subtitle;
  String? _subtitleName;
  final _name = TextEditingController();
  bool _nameEdited = false;

  void _setDefaultName() {
    if (!_nameEdited) _name.text = _mediaName ?? _subtitleName ?? '';
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final available = workspace?.ready == true && workspace?.busy == false;
    final canRename =
        workspace != null && workspace.ready && !workspace.closing;
    return WorkspacePage(
      title: '导入素材',
      children: [
        const Text('素材与学习记录保存在本机。'),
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
        TextField(
          key: const ValueKey('import-display-name'),
          controller: _name,
          enabled: available,
          decoration: const InputDecoration(
            labelText: '课程名称',
            helperText: '默认使用原音视频文件名；没有音视频时使用字幕或文稿名。',
          ),
          onChanged: (_) => _nameEdited = true,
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
                      String? selectedName;
                      final path = await pickPrivateFile(
                        workspace!,
                        subtitle: true,
                        onSelectedName: (name) => selectedName = name,
                      );
                      if (path == null || !mounted) return;
                      setState(() {
                        _subtitle = path;
                        _subtitleName = selectedName;
                        _setDefaultName();
                      });
                    }),
              icon: const Icon(Icons.subtitles),
              label: const Text('选择字幕或文稿'),
            ),
            OutlinedButton.icon(
              key: const ValueKey('choose-media'),
              onPressed: !available
                  ? null
                  : () => showActionError(context, () async {
                      String? selectedName;
                      final path = await pickPrivateFile(
                        workspace!,
                        subtitle: false,
                        onSelectedName: (name) => selectedName = name,
                      );
                      if (path != null && mounted) {
                        setState(() {
                          _media = path;
                          _mediaName = selectedName;
                          _setDefaultName();
                        });
                      }
                    }),
              icon: const Icon(Icons.video_file),
              label: const Text('选择音视频'),
            ),
          ],
        ),
        if (_subtitle != null) ...[
          const SizedBox(height: 12),
          Text('已选择字幕或文稿：${_subtitleName ?? ''}'),
          Align(
            alignment: Alignment.centerLeft,
            child: FilledButton(
              key: const ValueKey('submit-subtitle'),
              onPressed: !available
                  ? null
                  : () => showActionError(context, () async {
                      await workspace!.importSubtitle(
                        _subtitle!,
                        _language,
                        audioPath: _media,
                        displayName: _name.text,
                      );
                      if (mounted) widget.nav.push(ShellPageId.progress);
                    }),
              child: const Text('导入字幕或文稿'),
            ),
          ),
        ],
        if (_media != null) ...[
          const SizedBox(height: 12),
          Text('已选择：${_mediaName ?? ''}'),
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
                        await workspace!.importAudio(
                          _media!,
                          _language,
                          displayName: _name.text,
                        );
                        if (mounted) widget.nav.push(ShellPageId.progress);
                      }
                    : null,
                child: const Text('无字幕 · 语音识别'),
              ),
            ],
          ),
          const Text('请先在设置中选择语音识别方式，并配置文稿服务。'),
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
            title: Text(item['display_name'] as String? ?? '未命名课程'),
            subtitle: Text(
              '${item['language']} · ${item['sentence_count']} 句${item['reading_only'] == true ? ' · 阅读稿' : ''}',
            ),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                IconButton(
                  key: ValueKey('rename-course-${item['material_id']}'),
                  tooltip: '修改课程名称',
                  onPressed: !canRename
                      ? null
                      : () async {
                          final name = await editDisplayName(
                            context,
                            title: '修改课程名称',
                            value: item['display_name'] as String? ?? '',
                          );
                          if (name != null) {
                            await workspace.renameCourse(
                              item['material_id'] as String,
                              name,
                            );
                          }
                        },
                  icon: const Icon(Icons.edit_outlined),
                ),
                const Icon(Icons.chevron_right),
              ],
            ),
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
