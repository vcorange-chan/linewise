import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/main.dart' as entry;
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/rust/api/events.dart';
import 'package:linewise_app/src/rust/api/handshake.dart';
import 'package:linewise_app/src/shell/command_palette.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';

void main() {
  testWidgets(
    'empty palette tolerates arrows and enter, then search recovers',
    (tester) async {
      final nav = ShellNav();
      var closed = false;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Stack(
              children: [
                CommandPalette(nav: nav, onClose: () => closed = true),
              ],
            ),
          ),
        ),
      );
      await tester.enterText(find.byType(TextField), 'no such page');
      await tester.pump();
      for (final key in [
        LogicalKeyboardKey.arrowUp,
        LogicalKeyboardKey.arrowDown,
        LogicalKeyboardKey.enter,
      ]) {
        await tester.sendKeyEvent(key);
        await tester.pump();
        expect(tester.takeException(), isNull);
      }
      await tester.tap(find.byType(TextField));
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pump();
      expect(closed, isFalse);
      expect(nav.current, ShellPageId.import);
      await tester.enterText(find.byType(TextField), '复习');
      await tester.pump();
      await tester.tap(find.byType(TextField));
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pump();
      expect(nav.current, ShellPageId.recall);
      expect(closed, isTrue);
      await tester.pumpWidget(const SizedBox());
      nav.dispose();
    },
  );

  for (final fail in [false, true]) {
    testWidgets(
      'disposing during delayed handshake ignores late ${fail ? 'failure' : 'success'}',
      (tester) async {
        final result = Completer<InitResponse>();
        var subscribed = 0;
        var probed = 0;
        var notified = 0;
        final bridge = BridgeController(
          handshake: () => result.future,
          subscribe: () {
            subscribed++;
            return const Stream<AppEvent>.empty();
          },
          probe: () async {
            probed++;
          },
        );
        bridge.addListener(() => notified++);
        final started = bridge.start();
        bridge.dispose();
        if (fail) {
          result.completeError(StateError('delayed'));
        } else {
          result.complete(
            InitResponse(
              serverVersion: 'test',
              apiVersion: kClientApiVersion,
              capabilities: [],
            ),
          );
        }
        await started;
        await tester.pump(const Duration(seconds: 6));
        expect(subscribed, 0);
        expect(probed, 0);
        expect(notified, 0);
        await bridge.start();
        expect(subscribed, 0);
      },
    );
  }

  testWidgets('actual startup displays shell after native loader throws', (
    tester,
  ) async {
    var attempts = 0;
    await entry.launch(
      loadRust: () async {
        attempts++;
        throw StateError('unavailable');
      },
    );
    await tester.pumpAndSettle();
    expect(attempts, 1);
    expect(find.text('导入素材'), findsOneWidget);
    expect(find.textContaining('部分处理功能暂不可用'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  for (final nested in [false, true]) {
    testWidgets(
      'system back closes palette before navigation (${nested ? 'nested' : 'root'})',
      (tester) async {
        final nav = ShellNav();
        if (nested) nav.push(ShellPageId.study);
        final bridge = BridgeController(
          handshake: () async => throw StateError('offline'),
        );
        await tester.pumpWidget(
          MaterialApp(
            home: ShellPage(bridge: bridge, nav: nav),
          ),
        );
        await tester.pumpAndSettle();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();
        expect(find.byType(CommandPalette), findsOneWidget);
        expect(
          tester
              .widget<PopScope>(find.byWidgetPredicate((w) => w is PopScope))
              .canPop,
          isFalse,
        );
        await tester.binding.handlePopRoute();
        await tester.pumpAndSettle();
        expect(find.byType(CommandPalette), findsNothing);
        expect(nav.depth, nested ? 2 : 1);
        if (nested) {
          await tester.binding.handlePopRoute();
          await tester.pumpAndSettle();
          expect(nav.current, ShellPageId.import);
          expect(nav.depth, 1);
        }
        expect(
          tester
              .widget<PopScope>(find.byWidgetPredicate((w) => w is PopScope))
              .canPop,
          isTrue,
        );
        await tester.pumpWidget(const SizedBox());
        bridge.dispose();
        nav.dispose();
      },
    );
  }
}
