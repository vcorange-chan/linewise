import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../theme.dart';
import 'nav_model.dart';

/// 命令面板（导航专用，纯转发）：⌘K / Ctrl+K 唤起。
class CommandPalette extends StatefulWidget {
  const CommandPalette({super.key, required this.nav, required this.onClose});

  final ShellNav nav;
  final VoidCallback onClose;

  @override
  State<CommandPalette> createState() => _CommandPaletteState();
}

class _CommandPaletteState extends State<CommandPalette> {
  final TextEditingController _input = TextEditingController();
  final FocusNode _focus = FocusNode();
  String _query = '';
  int _sel = 0;

  List<ShellPageId> get _matches {
    final q = _query.trim();
    final all = ShellPageId.values;
    return q.isEmpty ? all : all.where((p) => p.label.contains(q)).toList();
  }

  @override
  void initState() {
    super.initState();
    _input.addListener(() {
      setState(() {
        _query = _input.text;
        _sel = 0;
      });
    });
  }

  @override
  void dispose() {
    _input.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _run(ShellPageId page) {
    widget.nav.selectRoot(page);
    widget.onClose();
  }

  @override
  Widget build(BuildContext context) {
    final matches = _matches;
    return Positioned.fill(
      child: Stack(
        children: [
          GestureDetector(
            onTap: widget.onClose,
            child: Container(color: const Color(0xB8030508)),
          ),
          Center(
            child: Container(
              width: 420,
              padding: const EdgeInsets.only(top: 12),
              child: Container(
                decoration: BoxDecoration(
                  color: ShellColors.bg1,
                  border: Border.all(color: ShellColors.line2),
                  borderRadius: BorderRadius.circular(12),
                  boxShadow: const [
                    BoxShadow(color: Colors.black45, blurRadius: 40),
                  ],
                ),
                child: CallbackShortcuts(
                  bindings: {
                    const SingleActivator(LogicalKeyboardKey.escape):
                        widget.onClose,
                    const SingleActivator(LogicalKeyboardKey.arrowDown): () {
                      final currentMatches = _matches;
                      if (currentMatches.isEmpty) return;
                      setState(() => _sel = (_sel + 1) % currentMatches.length);
                    },
                    const SingleActivator(LogicalKeyboardKey.arrowUp): () {
                      final currentMatches = _matches;
                      if (currentMatches.isEmpty) return;
                      setState(
                        () => _sel =
                            (_sel - 1 + currentMatches.length) %
                            currentMatches.length,
                      );
                    },
                  },
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      TextField(
                        controller: _input,
                        focusNode: _focus,
                        autofocus: true,
                        style: const TextStyle(
                          fontSize: 14,
                          color: ShellColors.fg,
                        ),
                        decoration: const InputDecoration(
                          isDense: true,
                          contentPadding: EdgeInsets.symmetric(
                            horizontal: 14,
                            vertical: 12,
                          ),
                          hintText: '跳转页面…（↑↓ 选择，回车前往）',
                          hintStyle: TextStyle(
                            fontSize: 13,
                            color: ShellColors.fg2,
                          ),
                          border: InputBorder.none,
                          fillColor: ShellColors.bg1,
                          filled: true,
                        ),
                        onSubmitted: (_) {
                          final currentMatches = _matches;
                          if (currentMatches.isNotEmpty) {
                            _run(
                              currentMatches[_sel.clamp(
                                0,
                                currentMatches.length - 1,
                              )],
                            );
                          }
                        },
                      ),
                      Divider(height: 1, color: ShellColors.line),
                      ...matches.asMap().entries.map(
                        (e) => _PaletteItem(
                          page: e.value,
                          selected: e.key == _sel,
                          onTap: () => _run(e.value),
                        ),
                      ),
                      if (matches.isEmpty)
                        Padding(
                          padding: const EdgeInsets.all(12),
                          child: Text(
                            '没有匹配的页面',
                            style: const TextStyle(
                              fontSize: 12.5,
                              color: ShellColors.fg2,
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _PaletteItem extends StatelessWidget {
  const _PaletteItem({required this.page, required this.selected, this.onTap});

  final ShellPageId page;
  final bool selected;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      child: Container(
        color: selected ? ShellColors.bg2 : Colors.transparent,
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
        child: Row(
          children: [
            Text(
              page.glyph,
              style: mono(14, selected ? ShellColors.accent : ShellColors.fg2),
            ),
            const SizedBox(width: 10),
            Text(
              '去：${page.label}',
              style: TextStyle(
                fontSize: 12.5,
                color: selected ? ShellColors.fg : ShellColors.fg1,
              ),
            ),
            const Spacer(),
            Text(page.hint, style: mono(11)),
          ],
        ),
      ),
    );
  }
}
