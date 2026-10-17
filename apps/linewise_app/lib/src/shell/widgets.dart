import 'package:flutter/material.dart';

import '../theme.dart';

/// 骨架共用小部件：面板 / 标签 / 统计卡 / 提示条。
///
/// TODO(R3)：六页语义元素当前为内联字符串字面量拼装，无稳定锚点；
/// 接线时每页语义元素建稳定标识（元素常量或 ValueKey），契约/golden
/// 测试按 (page, element, canonical 枚举) 断言（06 §4.1 ViewContract）。
class Panel extends StatelessWidget {
  const Panel({super.key, required this.title, this.trailing, this.child});

  final String title;
  final Widget? trailing;
  final Widget? child;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: ShellColors.bg1,
        border: Border.all(color: ShellColors.line),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text(
                title,
                style: const TextStyle(
                  fontSize: 13,
                  fontWeight: FontWeight.w600,
                  color: ShellColors.fg,
                ),
              ),
              const Spacer(),
              ?trailing,
            ],
          ),
          if (child != null) ...[const SizedBox(height: 10), child!],
        ],
      ),
    );
  }
}

class AppChip extends StatelessWidget {
  const AppChip(this.label, {super.key, this.color, this.onTap});

  final String label;
  final Color? color;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = color ?? ShellColors.fg1;
    final inner = Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
      decoration: BoxDecoration(
        color: ShellColors.bg2,
        border: Border.all(color: ShellColors.line2),
        borderRadius: BorderRadius.circular(999),
      ),
      child: Text(
        label,
        style: TextStyle(
          fontFamily: 'Consolas',
          fontSize: 11,
          color: c,
        ),
      ),
    );
    return onTap == null
        ? inner
        : InkWell(onTap: onTap, borderRadius: BorderRadius.circular(999), child: inner);
  }
}

class StatCard extends StatelessWidget {
  const StatCard(this.value, this.label, {super.key, this.color});

  final String value;
  final String label;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      decoration: BoxDecoration(
        color: ShellColors.bg1,
        border: Border.all(color: ShellColors.line),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            value,
            style: TextStyle(
              fontFamily: 'Consolas',
              fontSize: 22,
              fontWeight: FontWeight.w700,
              color: color ?? ShellColors.fg,
            ),
          ),
          const SizedBox(height: 2),
          Text(label, style: mono(11)),
        ],
      ),
    );
  }
}

/// 键位提示角件。
class Kbd extends StatelessWidget {
  const Kbd(this.label, {super.key});

  final String label;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 5),
      decoration: BoxDecoration(
        color: ShellColors.bg2,
        border: Border.all(color: ShellColors.line2),
        borderRadius: BorderRadius.circular(4),
      ),
      child: Text(label, style: mono(10.5, ShellColors.fg1)),
    );
  }
}

/// 语义提示条：info / ok / warn 三档。
class NoticeBox extends StatelessWidget {
  const NoticeBox(this.text, {super.key, this.kind = NoticeKind.info});

  final String text;
  final NoticeKind kind;

  @override
  Widget build(BuildContext context) {
    final (border, bg, fg) = switch (kind) {
      NoticeKind.info => (
          ShellColors.line2,
          ShellColors.bg2,
          ShellColors.fg1,
        ),
      NoticeKind.ok => (
          const Color(0xFF1F5A38),
          const Color(0xFF0F2A1A),
          ShellColors.ok,
        ),
      NoticeKind.warn => (
          const Color(0xFF5A4A1F),
          const Color(0xFF2A230F),
          ShellColors.warn,
        ),
    };
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
      decoration: BoxDecoration(
        color: bg,
        border: Border.all(color: border),
        borderRadius: BorderRadius.circular(6),
      ),
      child: Text(text, style: TextStyle(fontSize: 12, color: fg, height: 1.5)),
    );
  }
}

enum NoticeKind { info, ok, warn }

/// 设置分组行：标签（左，弱化）+ 取值（右）。
class SettingRow extends StatelessWidget {
  const SettingRow(this.label, this.value, {super.key, this.trailing});

  final String label;
  final String value;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 5),
      child: Row(
        children: [
          Text(label, style: const TextStyle(fontSize: 12.5, color: ShellColors.fg1)),
          const Spacer(),
          if (trailing != null) trailing! else Text(value, style: const TextStyle(fontSize: 12.5, color: ShellColors.fg)),
        ],
      ),
    );
  }
}

/// 虚线拖放区边框。
class DashedBorder extends StatelessWidget {
  const DashedBorder({super.key, required this.child, this.color = ShellColors.line2});

  final Widget child;
  final Color color;

  @override
  Widget build(BuildContext context) => CustomPaint(
        foregroundPainter: _DashedPainter(color),
        child: child,
      );
}

class _DashedPainter extends CustomPainter {
  _DashedPainter(this.color);

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    const dash = 6.0, gap = 5.0, w = 1.5;
    final paint = Paint()
      ..color = color
      ..strokeWidth = w
      ..style = PaintingStyle.stroke;
    double draw(double x, double y, double dx, double dy, double len) {
      var drawn = 0.0;
      while (drawn < len) {
        final step = dash + gap;
        final end = (drawn + dash).clamp(0.0, len);
        canvas.drawLine(
          Offset(x + dx * drawn, y + dy * drawn),
          Offset(x + dx * end, y + dy * end),
          paint,
        );
        drawn += step;
      }
      return drawn;
    }

    var d = 0.0;
    d = draw(0, 0, 1, 0, size.width); // 上
    draw(d - dash, 0, 0, 1, size.height); // 右（从上边线末段起）
    draw(0, size.height, 1, 0, size.width); // 下
    draw(0, 0, 0, 1, size.height); // 左
  }

  @override
  bool shouldRepaint(covariant _DashedPainter old) => old.color != color;
}
