import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/stage_progress_view.dart';

void main() {
  testWidgets(
    'native stages remain indeterminate until the whole batch settles',
    (tester) async {
      for (final stage in ['alignment', 'acoustic']) {
        final value = <String, dynamic>{
          'stage': stage,
          'status': 'running',
          'basis': 'received_input',
          'unit': 'items',
          'completed': 0,
          'total': null,
          'percent': null,
          'batch': {'index': 1, 'total': 3},
        };
        Future<void> show() => tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StageProgressView(jobId: 'native', value: value),
            ),
          ),
        );
        await show();
        expect(
          find.textContaining(stage == 'alignment' ? 'CTC 对齐' : 'Silero'),
          findsOneWidget,
        );
        expect(find.text('正在处理，完成后显示实际总量。'), findsOneWidget);
        expect(find.textContaining('0%'), findsNothing);
        expect(find.textContaining('100%'), findsNothing);
        expect(
          tester
              .widget<LinearProgressIndicator>(
                find.byType(LinearProgressIndicator),
              )
              .value,
          isNull,
        );
        value['status'] = 'completed';
        value['completed'] = 7;
        value['total'] = 7;
        value['percent'] = 100;
        await show();
        expect(find.textContaining('100%'), findsOneWidget);
        expect(
          tester
              .widget<LinearProgressIndicator>(
                find.byType(LinearProgressIndicator),
              )
              .value,
          1,
        );
        value['status'] = 'failed';
        value['total'] = null;
        value['percent'] = null;
        await show();
        expect(find.textContaining('100%'), findsNothing);
        expect(find.textContaining('未完成'), findsWidgets);
      }
    },
  );
}
