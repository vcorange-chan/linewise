import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import '../theme.dart';
import 'controller.dart';

class WorkspaceScope extends InheritedNotifier<WorkspaceController> {
  const WorkspaceScope({
    super.key,
    required super.notifier,
    required super.child,
  });
  static WorkspaceController? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<WorkspaceScope>()?.notifier;
}

Future<String?> editDisplayName(
  BuildContext context, {
  required String title,
  required String value,
}) => showDialog<String>(
  context: context,
  builder: (context) => _DisplayNameDialog(title: title, value: value),
);

class _DisplayNameDialog extends StatefulWidget {
  const _DisplayNameDialog({required this.title, required this.value});
  final String title, value;
  @override
  State<_DisplayNameDialog> createState() => _DisplayNameDialogState();
}

class _DisplayNameDialogState extends State<_DisplayNameDialog> {
  late final name = TextEditingController(text: widget.value);
  @override
  void dispose() {
    name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.title),
    content: TextField(
      key: const ValueKey('edit-display-name'),
      controller: name,
      autofocus: true,
      decoration: const InputDecoration(labelText: '名称'),
      onSubmitted: (value) => Navigator.pop(context, value),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('取消'),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context, name.text),
        child: const Text('保存名称'),
      ),
    ],
  );
}

class WorkspacePage extends StatelessWidget {
  const WorkspacePage({super.key, required this.title, required this.children});
  final String title;
  final List<Widget> children;
  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    return ListView(
      key: const ValueKey('workspace-scroll'),
      padding: const EdgeInsets.all(18),
      children: [
        Text(title, style: Theme.of(context).textTheme.titleLarge),
        const SizedBox(height: 16),
        if (workspace?.busy == true) const LinearProgressIndicator(),
        if (workspace?.notice case final notice?)
          Padding(
            padding: const EdgeInsets.only(bottom: 14),
            child: Text(notice),
          ),
        if (workspace?.completedWrites.isNotEmpty == true)
          const Padding(
            padding: EdgeInsets.only(bottom: 14),
            child: Text('操作结果已收到，确认记录尚待整理。请到处理进度页查看；不会重新执行已确认的操作。'),
          ),
        ...children,
      ],
    );
  }
}

class NoCourse extends StatelessWidget {
  const NoCourse({super.key, this.nav});
  final ShellNav? nav;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 30),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Text('先从导入页选择本地课程。'),
        if (nav != null)
          TextButton(
            onPressed: () => nav!.selectRoot(ShellPageId.import),
            child: const Text('去导入'),
          ),
      ],
    ),
  );
}

class SentenceText extends StatelessWidget {
  const SentenceText({
    super.key,
    required this.sentence,
    this.showRaw = false,
    this.displayText,
    this.showTranslation = true,
    this.playbackSpans,
  });
  final Map<String, dynamic> sentence;
  final bool showRaw;
  final String? displayText;
  final bool showTranslation;
  final List<dynamic>? playbackSpans;
  @override
  Widget build(BuildContext context) => Padding(
    key: ValueKey('sentence-${sentence['sentence_id']}'),
    padding: const EdgeInsets.symmetric(vertical: 12),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (showRaw) ...[
          const Text('原文', style: TextStyle(color: ShellColors.fg1)),
          SelectableText(sentence['raw_text'] as String),
          const SizedBox(height: 8),
          const Text('学习文稿', style: TextStyle(color: ShellColors.fg1)),
        ],
        if (playbackSpans case final spans? when spans.isNotEmpty)
          SelectableText.rich(
            TextSpan(
              style: const TextStyle(fontSize: 17),
              children: [
                for (final span in spans)
                  TextSpan(
                    text: span['text'] as String,
                    style: span['active'] == true
                        ? TextStyle(
                            backgroundColor: Theme.of(context)
                                .colorScheme
                                .primaryContainer,
                            fontWeight: FontWeight.w700,
                          )
                        : null,
                  ),
              ],
            ),
          )
        else
          SelectableText(
            displayText ?? sentence['clean_text'] as String,
            style: const TextStyle(fontSize: 17),
          ),
        if (showTranslation && sentence['translation'] is String)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: SelectableText(
              sentence['translation'] as String,
              style: const TextStyle(color: ShellColors.fg1),
            ),
          ),
      ],
    ),
  );
}

Future<void> showActionError(
  BuildContext context,
  Future<void> Function() action, {
  String failureMessage = '文件无法读取或保存，请重新选择。',
}) async {
  try {
    await action();
  } catch (_) {
    if (context.mounted) {
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text(failureMessage)));
    }
  }
}
