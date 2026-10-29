import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/stage_progress_view.dart';

void main() {
  testWidgets('empty batch has no phantom counts percentage or provider wait', (
    tester,
  ) async {
    for (final stage in [
      'verification',
      'cleanup',
      'translation',
      'alignment',
      'acoustic',
    ]) {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StageProgressView(
              jobId: 'empty',
              value: {
                'stage': stage,
                'status': 'skipped',
                'completed': 0,
                'total': 0,
                'percent': null,
                'basis': 'received_input',
                'unit': 'items',
                'batch': null,
                'text_stream': {
                  'model': 'old provider',
                  'phase': 'waiting',
                  'stage': stage,
                },
              },
            ),
          ),
        ),
      );
      expect(find.textContaining('无需处理'), findsWidgets);
      expect(find.text('本批没有新增处理项，无需重复执行。'), findsOneWidget);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.textContaining('待确认'), findsNothing);
      expect(find.textContaining('old provider'), findsNothing);
      expect(find.textContaining('第 '), findsNothing);
      expect(find.textContaining('下一批'), findsNothing);
    }
  });
  testWidgets(
    'legacy last observation does not pretend to be whole-course progress',
    (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: StageProgressView(
              jobId: 'old',
              value: {
                'stage': 'translation',
                'status': 'completed',
                'completed': 149,
                'total': 149,
                'percent': null,
                'basis': 'received_input',
                'unit': 'items',
                'batch': null,
                'observation_scope': 'last_measured_work',
                'text_stream': {'model': 'old provider', 'phase': 'waiting'},
              },
            ),
          ),
        ),
      );
      expect(find.textContaining('最近一次实际处理：已处理 149 / 已收到 149'), findsOneWidget);
      expect(find.text('这里只显示最近一次阶段记录，不代表整课处理总量。'), findsOneWidget);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.textContaining('下一批'), findsNothing);
      expect(find.textContaining('old provider'), findsNothing);
      expect(find.textContaining('100%'), findsNothing);
    },
  );
  testWidgets(
    'finished CTC failure retains counts without implying pending work or an empty batch',
    (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: StageProgressView(
              jobId: '0924',
              value: {
                'stage': 'alignment',
                'status': 'failed',
                'completed': 2,
                'total': null,
                'percent': null,
                'basis': 'received_input',
                'unit': 'items',
                'batch': null,
                'observation_scope': 'last_measured_work',
              },
            ),
          ),
        ),
      );
      expect(find.textContaining('已处理 2项；本次总量未记录。'), findsOneWidget);
      expect(find.text('本次阶段未全部完成'), findsOneWidget);
      expect(find.textContaining('课程已保存，可继续学习'), findsOneWidget);
      expect(find.textContaining('待确认'), findsNothing);
      expect(find.textContaining('未产生处理项'), findsNothing);
      expect(find.byType(LinearProgressIndicator), findsNothing);
    },
  );

  testWidgets(
    'finished global text keeps true totals without expecting another batch',
    (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: StageProgressView(
              jobId: 'finished',
              value: {
                'stage': 'text',
                'status': 'completed',
                'completed': 475,
                'total': 475,
                'percent': 100,
                'basis': 'received_input',
                'unit': 'items',
                'batch': null,
                'observation_scope': 'finished_task',
              },
            ),
          ),
        ),
      );
      expect(find.text('文本处理 · 100%'), findsOneWidget);
      expect(find.textContaining('475 / 已收到 475'), findsOneWidget);
      expect(find.textContaining('下一批'), findsNothing);
    },
  );
}
