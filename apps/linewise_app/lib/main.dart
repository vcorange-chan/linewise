/// linewise 极客壳 · 骨架入口。
///
/// 壳零业务（06 §4.1）：只渲染与转发，业务规则一律在 Rust 侧。
/// 本批为静态骨架 + FFI 三通道对接面（握手 / 事件流 / 命令探针）；
/// 页面数据为演示 mock，正式数据经查询通道下发。
library;

import 'package:flutter/material.dart';

import 'src/app.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  try {
    await RustLib.init();
  } catch (e) {
    // 动态库不可用：不 rethrow，壳以未握手状态启动，
    // BridgeController.start() 握手再败 → degraded 横幅（仅浏览承诺成立）。
    debugPrint('SMOKE|rustlib|init|fail|$e');
  }
  runApp(const LinewiseApp());
}
