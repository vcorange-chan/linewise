import 'package:flutter/material.dart';

import 'shell/shell_scaffold.dart';
import 'theme.dart';
import 'shell/nav_model.dart';
import 'workspace/controller.dart';

/// 应用根：唯一 MaterialApp，深色高密度主题（本包中性色，品牌色后续接入）。
class LinewiseApp extends StatelessWidget {
  const LinewiseApp({super.key, this.workspaceFactory, this.nav});
  final Future<WorkspaceController> Function()? workspaceFactory;
  final ShellNav? nav;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Linewise',
      debugShowCheckedModeBanner: false,
      theme: ShellTheme.dark(),
      home: ShellPage(workspaceFactory: workspaceFactory, nav: nav),
    );
  }
}
