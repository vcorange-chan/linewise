import 'package:flutter/material.dart';

/// 中性深色板（几何对齐极客原型，暂不接品牌色）。
class ShellColors {
  ShellColors._();

  static const Color bg = Color(0xFF0A0D12);
  static const Color bg1 = Color(0xFF0F131A);
  static const Color bg2 = Color(0xFF141A23);
  static const Color bg3 = Color(0xFF1A2230);
  static const Color line = Color(0xFF222B38);
  static const Color line2 = Color(0xFF2E3A4B);
  static const Color fg = Color(0xFFD6DDE6);
  static const Color fg1 = Color(0xFF9AA6B5);
  static const Color fg2 = Color(0xFF5F6B7A);
  static const Color accent = Color(0xFF9FB4C7); // 中性灰蓝，非品牌色
  static const Color ok = Color(0xFF3FD47A);
  static const Color warn = Color(0xFFF0B541);
  static const Color err = Color(0xFFFF6B6B);
}

class ShellTheme {
  ShellTheme._();

  static ThemeData dark() {
    const buttons = ButtonStyle(
      visualDensity: VisualDensity.compact,
      textStyle: WidgetStatePropertyAll(TextStyle(fontSize: 12.5)),
    );
    return ThemeData(
      brightness: Brightness.dark,
      useMaterial3: true,
      visualDensity: VisualDensity.compact,
      scaffoldBackgroundColor: ShellColors.bg,
      dividerColor: ShellColors.line,
      colorScheme: const ColorScheme.dark(
        primary: ShellColors.accent,
        onPrimary: ShellColors.bg,
        secondary: ShellColors.accent,
        surface: ShellColors.bg1,
        error: ShellColors.err,
      ),
      textTheme: const TextTheme(
        bodyLarge: TextStyle(fontSize: 14, color: ShellColors.fg, height: 1.5),
        bodyMedium: TextStyle(fontSize: 13, color: ShellColors.fg, height: 1.5),
        bodySmall: TextStyle(fontSize: 11.5, color: ShellColors.fg1, height: 1.45),
        titleLarge: TextStyle(
          fontSize: 18,
          fontWeight: FontWeight.w600,
          color: ShellColors.fg,
          letterSpacing: -0.2,
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: buttons.copyWith(
          backgroundColor: const WidgetStatePropertyAll(ShellColors.accent),
          foregroundColor: const WidgetStatePropertyAll(ShellColors.bg),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: buttons.copyWith(
          foregroundColor: const WidgetStatePropertyAll(ShellColors.fg),
          side: const WidgetStatePropertyAll(
            BorderSide(color: ShellColors.line2),
          ),
          backgroundColor: const WidgetStatePropertyAll(ShellColors.bg2),
        ),
      ),
      textButtonTheme: const TextButtonThemeData(style: buttons),
      snackBarTheme: const SnackBarThemeData(
        backgroundColor: ShellColors.bg3,
        contentTextStyle: TextStyle(color: ShellColors.fg, fontSize: 12.5),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }
}

/// 等宽字体样式（状态栏 / 序号 / 时间戳）。
TextStyle mono([double size = 11.5, Color color = ShellColors.fg2]) =>
    TextStyle(fontFamily: 'Consolas', fontSize: size, color: color, height: 1.4);
