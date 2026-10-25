/// 极客壳入口；六页共用 Rust 状态与本机数据，平台层只执行 IO。
library;

import 'dart:io';

import 'package:flutter/material.dart';

import 'src/app.dart';
import 'src/rust/frb_generated.dart';
import 'src/shell/nav_model.dart';
import 'src/workspace/local_agent_control.dart';
import 'src/workspace/platform.dart';

Future<void> main(List<String> arguments) async {
  final options = LocalAgentOptions.parse(arguments);
  final workspaceRoot = workspaceRootFromArguments(arguments);
  if (options != null && workspaceRoot != null) {
    throw const FormatException('workspace.conflicting_launch');
  }
  if (options == null) {
    return launch(
      app: workspaceRoot == null
          ? null
          : LinewiseApp(
              workspaceFactory: () =>
                  createLocalWorkspace(rootOverride: workspaceRoot),
            ),
    );
  }
  final nav = ShellNav();
  await launch(
    app: LinewiseApp(
      nav: nav,
      workspaceFactory: () => createAgentWorkspace(options, nav),
    ),
  );
}

/// Select only the data directory; this path never enables agent control or
/// environment credentials. No workspace registry or product switcher.
Directory? workspaceRootFromArguments(List<String> arguments) {
  final roots = arguments
      .where((a) => a.startsWith('--workspace-root='))
      .toList();
  if (roots.isEmpty) return null;
  if (!Platform.isWindows || roots.length != 1) {
    throw const FormatException('workspace.invalid_launch');
  }
  final value = roots.single.substring('--workspace-root='.length);
  if (!RegExp(r'^[a-zA-Z]:[\\/]').hasMatch(value)) {
    throw const FormatException('workspace.absolute_local_path_required');
  }
  return Directory(value).absolute;
}

/// 真实启动路径；加载器可注入，验证动态库失败仍进入界面。
Future<void> launch({Future<void> Function()? loadRust, Widget? app}) async {
  WidgetsFlutterBinding.ensureInitialized();
  try {
    await (loadRust ?? (() => RustLib.init()))();
  } catch (e) {
    // 动态库不可用：不 rethrow，壳以未握手状态启动，
    // BridgeController.start() 握手再败 → degraded 横幅（仅浏览承诺成立）。
    debugPrint('SMOKE|rustlib|init|fail|$e');
  }
  runApp(app ?? const LinewiseApp());
}
