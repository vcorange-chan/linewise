import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:linewise_app/src/app.dart';
import 'package:linewise_app/src/shell/nav_model.dart';

void main() {
  // 纯 Dart：栈深不变量（红线 2——每页至多一次返回到上级）。
  test('ShellNav 栈深恒 ≤ 2，跳转一次返回即达上级', () {
    final nav = ShellNav();
    expect(nav.current, ShellPageId.import);
    expect(nav.depth, 1);

    nav.push(ShellPageId.study); // 导入页「演示素材」→ 学习页
    expect(nav.current, ShellPageId.study);
    expect(nav.depth, 2);

    nav.pop(); // 一次返回 → 上级（导入页）
    expect(nav.current, ShellPageId.import);
    expect(nav.depth, 1);

    nav.pop(); // 根层再返回 = 无操作（交还系统退出）
    expect(nav.depth, 1);
    expect(nav.current, ShellPageId.import);

    nav.selectRoot(ShellPageId.settings); // 左轨切页回根层
    expect(nav.depth, 1);
    expect(nav.current, ShellPageId.settings);
  });

  // 纯 widget 构建冒烟：桥不可用时（无 RustLib）壳仍渲染并降级（Q9：可浏览）。
  testWidgets('左轨六页 + 演示路径进入学习页 + Esc 一次返回', (tester) async {
    await tester.pumpWidget(const LinewiseApp());
    await tester.pumpAndSettle();

    // 六个一级页均在左轨（状态栏左侧同显当前页名，文本非唯一）。
    for (final label in ['导入', '进度', '审查', '学习', '复习', '设置']) {
      expect(find.text(label), findsWidgets);
    }

    // 默认导入页：拖放区与演示入口可见。
    expect(find.text('导入素材'), findsOneWidget);
    expect(find.textContaining('打开演示素材'), findsOneWidget);

    // 演示路径：导入页 → 学习页（一次跳转）。
    await tester.tap(find.textContaining('打开演示素材'));
    await tester.pumpAndSettle();
    expect(find.text('连续播放'), findsOneWidget);
    expect(find.textContaining('来自导入'), findsOneWidget); // 面包屑示跳转层

    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(find.text('导入素材'), findsOneWidget);
    expect(find.textContaining('来自导入'), findsNothing);

    // 快捷键切页（数字 1–6）。进度页有演示驱动的周期事件，用 pump 而非
    // pumpAndSettle，避免周期帧导致 settle 超时。
    for (final (key, marker) in [
      (LogicalKeyboardKey.digit2, '工序阶段'),
      (LogicalKeyboardKey.digit3, '文稿审查'),
      (LogicalKeyboardKey.digit4, '连续播放'),
      (LogicalKeyboardKey.digit5, '复习队列'),
      (LogicalKeyboardKey.digit6, '数据与隐私'),
    ]) {
      await tester.sendKeyDownEvent(key);
      await tester.pump(const Duration(milliseconds: 200));
      expect(find.textContaining(marker), findsOneWidget);
    }

    // 根层 Esc 不弹栈、不崩溃。
    await tester.sendKeyDownEvent(LogicalKeyboardKey.escape);
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.textContaining('数据与隐私'), findsOneWidget);
  });
}
