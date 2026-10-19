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
  bool _submitting = false;

  void _setDefaultName() {
    if (!_nameEdited) _name.text = _mediaName ?? _subtitleName ?? '';
  }

  Future<void> _startCourse() async {
    final workspace = WorkspaceScope.of(context);
    if (_submitting || workspace?.ready != true || workspace!.busy) return;
    final subtitle = _subtitle;
    final media = _media;
    if (subtitle == null && media == null) return;
    setState(() => _submitting = true);
    try {
      await showActionError(context, () async {
        if (subtitle != null) {
          await workspace.importSubtitle(
            subtitle,
            _language,
            audioPath: media,
            displayName: _name.text,
          );
        } else {
          await workspace.importAudio(
            media!,
            _language,
            displayName: _name.text,
          );
        }
        if (mounted) widget.nav.push(ShellPageId.progress);
      });
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final available =
        workspace?.ready == true && workspace?.busy == false && !_submitting;
    final canRename =
        workspace != null && workspace.ready && !workspace.closing;
    return WorkspacePage(
      title: '导入素材',
      children: [
        const Text('素材与学习记录保存在本机。'),
        const SizedBox(height: 18),
        const Text('制作新课程', style: TextStyle(fontSize: 17)),
        const Text('选择字幕或音视频，确认课程名称后，点击“开始制课”。有配套字幕时请一起选择。'),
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
            helperMaxLines: 2,
          ),
          onChanged: (_) => _nameEdited = true,
        ),
        const SizedBox(height: 16),
        Wrap(
          spacing: 10,
          runSpacing: 10,
          children: [
            OutlinedButton.icon(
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
        const SizedBox(height: 12),
        Container(
          key: const ValueKey('new-course-input-summary'),
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(
            border: Border.all(color: Theme.of(context).dividerColor),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                _subtitle == null
                    ? '字幕或文稿：未选择'
                    : '已选择字幕或文稿：${_subtitleName ?? ''}',
              ),
              const SizedBox(height: 6),
              Text(_media == null ? '音视频：未选择' : '已选择音视频：${_mediaName ?? ''}'),
            ],
          ),
        ),
        const SizedBox(height: 12),
        SizedBox(
          width: double.infinity,
          child: FilledButton.icon(
            key: const ValueKey('start-course'),
            onPressed:
                available &&
                    (_subtitle != null ||
                        (_media != null &&
                            (Platform.isWindows || Platform.isAndroid)))
                ? _startCourse
                : null,
            icon: const Icon(Icons.add_task),
            label: Text(_submitting ? '正在提交…' : '开始制课'),
          ),
        ),
        Text(
          _subtitle == null && _media == null
              ? '请先选择字幕、文稿或音视频文件。'
              : _subtitle == null
              ? '将使用设置中的文件识别服务制作课程。提交后到处理进度查看结果。'
              : '将使用所选字幕或文稿；提交后到处理进度查看结果。',
        ),
        if (workspace?.materialId != null) ...[
          const SizedBox(height: 24),
          const Divider(),
          const Text('已有课程的音频', style: TextStyle(fontSize: 17)),
          Text(
            '目标课程：${workspace!.course?['display_name'] ?? workspace.materialId}',
          ),
          const Text('此操作使用上方选择的音视频，不会新建课程。'),
          Align(
            alignment: Alignment.centerLeft,
            child: OutlinedButton(
              key: const ValueKey('attach-current-course-media'),
              onPressed:
                  available && _media != null && workspace.readingOnly != true
                  ? () => workspace.attachMedia(_media!)
                  : null,
              child: const Text('为已打开的课程替换/准备音频'),
            ),
          ),
          if (_media == null) const Text('先在上方选择要使用的音视频。'),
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
        if (workspace?.library.isEmpty != false)
          const Text('还没有课程，先选择素材并点击“开始制课”。'),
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
