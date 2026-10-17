import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../tool/native_validation.dart' show invokeActualButton;

void main() {
  for (final enabled in [true, false]) {
    testWidgets(
      'refreshes a replaced button before invoking it (enabled=$enabled)',
      (tester) async {
        final root = GlobalKey();
        final replacement = ValueNotifier(false);
        var oldCalls = 0;
        var currentCalls = 0;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: RepaintBoundary(
                key: root,
                child: ValueListenableBuilder<bool>(
                  valueListenable: replacement,
                  builder: (context, changed, _) => KeyedSubtree(
                    key: ValueKey(changed),
                    child: FilledButton(
                      key: const ValueKey('action'),
                      onPressed: changed
                          ? (enabled ? () => currentCalls++ : null)
                          : () => oldCalls++,
                      child: const Text('Action'),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
        final invocation = invokeActualButton(root, const ValueKey('action'));
        final expectation = enabled
            ? expectLater(invocation, completes)
            : expectLater(invocation, throwsA(isA<StateError>()));
        await tester.pump();
        replacement.value = true;
        await tester.pump(const Duration(milliseconds: 200));
        await tester.pump();
        await expectation;
        expect(oldCalls, 0);
        expect(currentCalls, enabled ? 1 : 0);
        await tester.pumpWidget(const SizedBox());
        replacement.dispose();
      },
    );
  }
}
