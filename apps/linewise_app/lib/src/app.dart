import 'package:flutter/material.dart';

import 'shell/shell_scaffold.dart';
import 'theme.dart';

/// 应用根：唯一 MaterialApp，深色高密度主题（本包中性色，品牌色后续接入）。
class LinewiseApp extends StatelessWidget {
  const LinewiseApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: '逐句 linewise',
      debugShowCheckedModeBanner: false,
      theme: ShellTheme.dark(),
      home: const ShellPage(),
    );
  }
}
