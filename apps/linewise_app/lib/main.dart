/// 极客壳入口；六页共用 Rust 状态与本机数据，平台层只执行 IO。
library;

import 'package:flutter/material.dart';

import 'src/app.dart';
import 'src/rust/frb_generated.dart';
import 'src/shell/nav_model.dart';
import 'src/workspace/local_agent_control.dart';

Future<void> main(List<String> arguments) async {
  final options = LocalAgentOptions.parse(arguments);
  if (options == null) return launch();
  final nav = ShellNav();
  await launch(
    app: LinewiseApp(
      nav: nav,
      workspaceFactory: () => createAgentWorkspace(options, nav),
    ),
  );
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
