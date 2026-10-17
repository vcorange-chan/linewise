import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/main.dart';

void main() {
  // 纯 widget 构建冒烟：RustLib 未 init 时页面仍可渲染（桥接调用失败只降级上屏）。
  testWidgets('geek shell 占位页构建', (tester) async {
    await tester.pumpWidget(const LinewiseApp());
    expect(find.textContaining('geek-shell 占位页'), findsOneWidget);
    expect(find.textContaining('handshake'), findsOneWidget);
  });
}
