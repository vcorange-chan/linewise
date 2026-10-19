import 'package:flutter/services.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/app.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/bridge/bridge.dart';

void main() {
  for (final size in [const Size(320, 700), const Size(844, 320)]) {
    testWidgets('six pages fit viewport $size', (tester) async {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final nav = ShellNav();
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(nav: nav, bridge: bridge),
        ),
      );
      for (final page in ShellPageId.values) {
        nav.selectRoot(page);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      }
      await tester.pumpWidget(const SizedBox());
      nav.dispose();
      bridge.dispose();
    });
  }
  test('ShellNav retains at most one nested page', () {
    final nav = ShellNav();
    nav.push(ShellPageId.study);
    expect(nav.depth, 2);
    nav.pop();
    expect(nav.current, ShellPageId.import);
    nav.selectRoot(ShellPageId.settings);
    expect(nav.depth, 1);
    nav.dispose();
  });
  testWidgets('six actual pages remain browsable without native services', (
    tester,
  ) async {
    await tester.pumpWidget(const LinewiseApp());
    await tester.pumpAndSettle();
    expect(find.text('导入素材'), findsOneWidget);
    expect(find.textContaining('演示素材'), findsNothing);
    await tester.scrollUntilVisible(
      find.text('还没有课程，先选择素材并点击“确认并开始制课”。'),
      300,
      scrollable: find
          .descendant(
            of: find.byKey(const ValueKey('workspace-scroll')),
            matching: find.byType(Scrollable),
          )
          .first,
    );
    expect(find.text('还没有课程，先选择素材并点击“确认并开始制课”。'), findsOneWidget);
    for (final (key, marker) in [
      (LogicalKeyboardKey.digit2, '工序阶段'),
      (LogicalKeyboardKey.digit3, '文稿审查'),
      (LogicalKeyboardKey.digit4, '连续播放'),
      (LogicalKeyboardKey.digit5, '复习队列'),
      (LogicalKeyboardKey.digit6, '文字服务配置'),
    ]) {
      await tester.sendKeyEvent(key);
      await tester.pumpAndSettle();
      expect(find.text(marker), findsOneWidget);
      expect(tester.takeException(), isNull);
    }
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(find.text('文字服务配置'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });
}
