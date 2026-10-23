import 'dart:io';

import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import '../workspace/platform.dart';
import '../workspace/queue_transport.dart';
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
  String? _document;
  String? _documentFileName;
  String? _textProcessing;
  String? _documentTextProcessing;
  final _documentName = TextEditingController();
  bool _nameEdited = false;
  bool _documentNameEdited = false;
  bool _submitting = false;

  void _setDefaultName() {
    if (!_nameEdited) _name.text = _mediaName ?? '';
  }

  Future<void> _chooseSubtitle({bool documentOnly = false}) async {
    final workspace = WorkspaceScope.of(context);
    if (workspace == null) return;
    await showActionError(context, () async {
      String? selectedName;
      final path = await pickPrivateFile(
        workspace,
        subtitle: true,
        onSelectedName: (name) => selectedName = name,
      );
      if (path == null || !mounted) return;
      setState(() {
        if (documentOnly) {
          _document = path;
          _documentFileName = selectedName;
          if (!_documentNameEdited) _documentName.text = selectedName ?? '';
        } else {
          _subtitle = path;
          _subtitleName = selectedName;
        }
      });
    });
  }

  Future<void> _startCourse({bool documentOnly = false}) async {
    final workspace = WorkspaceScope.of(context);
    if (_submitting || workspace?.ready != true || workspace!.busy) return;
    final subtitle = documentOnly ? _document : _subtitle;
    final media = documentOnly ? null : _media;
    final name = documentOnly ? _documentName.text : _name.text;
    final nameEdited = documentOnly ? _documentNameEdited : _nameEdited;
    final defaultName = documentOnly ? _documentFileName : _mediaName;
    if (documentOnly ? subtitle == null : media == null) return;
    setState(() => _submitting = true);
    try {
      await showActionError(context, () async {
        if (subtitle != null) {
          await workspace.importSubtitle(
            subtitle,
            _language,
            audioPath: media,
            displayName: nameEdited ? name : null,
            defaultDisplayName: nameEdited ? null : defaultName,
            textProcessing: subtitle.toLowerCase().endsWith('.txt')
                ? documentOnly
                      ? _documentTextProcessing
                      : _textProcessing
                : null,
          );
        } else {
          await workspace.importAudio(
            media!,
            _language,
            displayName: nameEdited ? name : null,
            defaultDisplayName: nameEdited ? null : defaultName,
          );
        }
        if (mounted) widget.nav.push(ShellPageId.progress);
      });
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  Widget _textProcessingChoice({
    required bool documentOnly,
    required bool enabled,
  }) {
    final selected = documentOnly ? _documentTextProcessing : _textProcessing;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const SizedBox(height: 12),
        DropdownButtonFormField<String>(
          key: ValueKey(
            documentOnly
                ? 'document-text-processing'
                : 'course-text-processing',
          ),
          initialValue: selected ?? 'configured',
          isExpanded: true,
          decoration: const InputDecoration(labelText: 'TXT 文稿处理方式'),
          items: [
            const DropdownMenuItem(
              value: 'configured',
              child: Text('使用已配置的文字服务'),
            ),
            DropdownMenuItem(
              value: offlineEnglishTextProcessing,
              enabled: _language == 'en',
              child: const Text('本地英文划句，不翻译'),
            ),
          ],
          onChanged: !enabled
              ? null
              : (value) => setState(() {
                  final choice = value == 'configured' ? null : value;
                  if (documentOnly) {
                    _documentTextProcessing = choice;
                  } else {
                    _textProcessing = choice;
                  }
                }),
        ),
        if (selected == offlineEnglishTextProcessing) ...[
          const SizedBox(height: 6),
          Text(
            _language == 'en'
                ? '使用本地规则划句，保留原文，不清洗、不翻译。有音频和对齐模型时尝试对齐，否则保存为阅读稿。可用的完整对齐报告会保留供后续核对，不会自动采纳候选。'
                : '本地文稿划句仅支持英语，请切换原文语言或处理方式。',
          ),
        ],
      ],
    );
  }

  @override
  void dispose() {
    _name.dispose();
    _documentName.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final available =
        workspace?.ready == true && workspace?.busy == false && !_submitting;
    final canRename =
        workspace != null && workspace.ready && !workspace.closing;
    final offlineCourseText =
        _subtitle?.toLowerCase().endsWith('.txt') == true &&
        _textProcessing == offlineEnglishTextProcessing;
    final offlineDocumentText =
        _document?.toLowerCase().endsWith('.txt') == true &&
        _documentTextProcessing == offlineEnglishTextProcessing;
    return WorkspacePage(
      title: '导入素材',
      children: [
        const Text('素材与学习记录保存在本机。'),
        const SizedBox(height: 18),
        const Text('制作新课程', style: TextStyle(fontSize: 17)),
        const Text('先选择音频或视频，再按需添加字幕，最后确认开始制课。'),
        const SizedBox(height: 18),
        DropdownButtonFormField<String>(
          key: const ValueKey('import-language'),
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
        if (Platform.isWindows && _subtitle == null) ...[
          Text(
            workspace?.windowsLocalTextServicesSelected == true
                ? '本地 GPU Whisper · 使用已配置的文字服务'
                : workspace?.windowsGpuOfflineSelected == true
                ? 'GPU 英文离线 · 不翻译 · 保留原文原声'
                : '语音识别使用已保存的文件制课设置。',
            key: const ValueKey('audio-import-mode'),
          ),
          if (workspace?.windowsGpuWhisperSelected == true &&
              workspace!.localWhisperModelPath.isEmpty)
            const Text('尚未导入本地语音识别模型，请先到设置导入并保存。'),
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton(
              key: const ValueKey('audio-import-settings'),
              onPressed: available
                  ? () => widget.nav.push(ShellPageId.settings)
                  : null,
              child: const Text('选择识别方式或导入模型'),
            ),
          ),
          const SizedBox(height: 12),
        ],
        const Text('1. 选择音频或视频', style: TextStyle(fontSize: 16)),
        Align(
          alignment: Alignment.centerLeft,
          child: OutlinedButton.icon(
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
        ),
        const SizedBox(height: 16),
        const Text('2. 添加字幕或文稿（可选）', style: TextStyle(fontSize: 16)),
        if (_media == null)
          const Text('选择音视频后，可以添加配套字幕；不添加则使用语音识别。')
        else ...[
          Align(
            alignment: Alignment.centerLeft,
            child: OutlinedButton.icon(
              key: const ValueKey('choose-subtitle'),
              onPressed: available ? _chooseSubtitle : null,
              icon: const Icon(Icons.subtitles),
              label: const Text('添加字幕或文稿（可选）'),
            ),
          ),
          if (_subtitle != null)
            Align(
              alignment: Alignment.centerLeft,
              child: TextButton(
                key: const ValueKey('remove-optional-subtitle'),
                onPressed: available
                    ? () => setState(() {
                        _subtitle = null;
                        _subtitleName = null;
                      })
                    : null,
                child: const Text('移除字幕，使用语音识别'),
              ),
            ),
        ],
        if (Platform.isWindows &&
            workspace?.queueProcessing == true &&
            _subtitle?.toLowerCase().endsWith('.txt') == true)
          _textProcessingChoice(documentOnly: false, enabled: available),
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
              const Text('3. 确认制课素材', style: TextStyle(fontSize: 16)),
              const SizedBox(height: 10),
              Text(_media == null ? '音视频：未选择' : '已选择音视频：${_mediaName ?? ''}'),
              const SizedBox(height: 6),
              Text(
                _subtitle == null
                    ? '字幕或文稿：未添加，将使用语音识别'
                    : '已选择字幕或文稿：${_subtitleName ?? ''}',
              ),
              const SizedBox(height: 12),
              TextField(
                key: const ValueKey('import-display-name'),
                controller: _name,
                enabled: available,
                decoration: const InputDecoration(
                  labelText: '课程名称',
                  helperText: '默认使用原音视频文件名。',
                ),
                onChanged: (_) => _nameEdited = true,
              ),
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
                    _media != null &&
                    (!offlineCourseText || _language == 'en') &&
                    (Platform.isWindows || Platform.isAndroid)
                ? () => _startCourse()
                : null,
            icon: const Icon(Icons.add_task),
            label: Text(_submitting ? '正在提交…' : '确认并开始制课'),
          ),
        ),
        Text(
          _media == null
              ? '请先选择音频或视频文件。'
              : _subtitle == null
              ? '将使用设置中的文件识别服务制作课程。提交后到处理进度查看结果。'
              : '将使用所选字幕或文稿；提交后到处理进度查看结果。',
        ),
        const SizedBox(height: 24),
        ExpansionTile(
          key: const ValueKey('document-only-import'),
          tilePadding: EdgeInsets.zero,
          title: const Text('仅导入字幕或文稿'),
          subtitle: const Text('没有音视频时使用；保留纯字幕和TXT阅读稿导入。'),
          children: [
            const Text('此入口只导入所选字幕或文稿，不使用上方音视频。'),
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton.icon(
                key: const ValueKey('choose-document-only'),
                onPressed: available
                    ? () => _chooseSubtitle(documentOnly: true)
                    : null,
                icon: const Icon(Icons.description_outlined),
                label: const Text('选择字幕或文稿'),
              ),
            ),
            if (_document != null) Text('仅文稿已选择：$_documentFileName'),
            if (Platform.isWindows &&
                workspace?.queueProcessing == true &&
                _document?.toLowerCase().endsWith('.txt') == true)
              _textProcessingChoice(documentOnly: true, enabled: available),
            TextField(
              key: const ValueKey('document-only-display-name'),
              controller: _documentName,
              enabled: available,
              decoration: const InputDecoration(labelText: '文稿课程名称'),
              onChanged: (_) => _documentNameEdited = true,
            ),
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton(
                key: const ValueKey('submit-document-only'),
                onPressed:
                    available &&
                        _document != null &&
                        (!offlineDocumentText || _language == 'en')
                    ? () => _startCourse(documentOnly: true)
                    : null,
                child: const Text('确认导入字幕/文稿'),
              ),
            ),
          ],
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
          const Text('还没有课程，先选择素材并点击“确认并开始制课”。'),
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
