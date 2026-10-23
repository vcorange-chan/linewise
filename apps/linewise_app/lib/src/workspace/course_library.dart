import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import 'ui.dart';
import 'source_coverage_view.dart';

/// A shared view of the saved library, independent of processing task history.
class CourseLibrary extends StatelessWidget {
  const CourseLibrary({super.key, required this.nav, this.enabled = true});
  final ShellNav nav;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    final available =
        enabled &&
        workspace?.ready == true &&
        workspace?.busy == false &&
        workspace?.closing == false;
    final canRename = workspace?.ready == true && workspace?.closing == false;
    final library = workspace?.library ?? <Map<String, dynamic>>[];
    final courses = library.where((item) => item['reading_only'] != true);
    final readings = library.where((item) => item['reading_only'] == true);

    Widget entry(Map<String, dynamic> item) => ListTile(
      key: ValueKey('course-${item['material_id']}'),
      contentPadding: EdgeInsets.zero,
      leading: Icon(
        item['reading_only'] == true
            ? Icons.description_outlined
            : Icons.library_books,
      ),
      title: Text(item['display_name'] as String? ?? '未命名课程'),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            '${item['language']} · ${item['sentence_count']} 句'
            '${item['reading_only'] == true ? ' · 阅读稿，未提供音频时间轴' : ''}',
          ),
          SourceCoverageView(course: item),
        ],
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
                      await workspace!.renameCourse(
                        item['material_id'] as String,
                        name,
                      );
                    }
                  },
            icon: const Icon(Icons.edit_outlined),
          ),
          IconButton(
            key: ValueKey('delete-course-${item['material_id']}'),
            tooltip: '删除课程',
            onPressed: !available
                ? null
                : () async {
                    final confirmed = await showDialog<bool>(
                      context: context,
                      builder: (context) => AlertDialog(
                        title: const Text('删除课程？'),
                        content: Text(
                          '将删除「${item['display_name'] ?? '未命名课程'}」的课程内容、译文和学习/复习记录，并清理不再使用的应用内音频。原始文件和其他课程保留。',
                        ),
                        actions: [
                          TextButton(
                            onPressed: () => Navigator.pop(context, false),
                            child: const Text('取消'),
                          ),
                          FilledButton(
                            key: const ValueKey('confirm-delete-course'),
                            onPressed: () => Navigator.pop(context, true),
                            child: const Text('删除课程'),
                          ),
                        ],
                      ),
                    );
                    if (confirmed == true && context.mounted) {
                      await workspace!.removeCourse(
                        item['material_id'] as String,
                      );
                    }
                  },
            icon: const Icon(Icons.delete_outline),
          ),
          const Icon(Icons.chevron_right),
        ],
      ),
      onTap: !available
          ? null
          : () async {
              final id = item['material_id'] as String;
              await workspace!.openCourse(id);
              if (context.mounted && workspace.materialId == id) {
                nav.push(ShellPageId.study);
              }
            },
    );

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            const Expanded(child: Text('本地课程', style: TextStyle(fontSize: 17))),
            IconButton(
              key: const ValueKey('refresh-course-library'),
              tooltip: '刷新课程',
              onPressed: available
                  ? () => showActionError(context, workspace!.refresh)
                  : null,
              icon: const Icon(Icons.refresh),
            ),
          ],
        ),
        if (library.isEmpty) const Text('还没有课程，先选择素材并点击“确认并开始制课”。'),
        if (courses.isNotEmpty) ...[
          Text('课程（${courses.length}）', key: const ValueKey('saved-courses')),
          for (final item in courses) entry(item),
        ],
        if (readings.isNotEmpty) ...[
          const SizedBox(height: 12),
          Text(
            '阅读稿（${readings.length}）',
            key: const ValueKey('saved-readings'),
          ),
          for (final item in readings) entry(item),
        ],
      ],
    );
  }
}
