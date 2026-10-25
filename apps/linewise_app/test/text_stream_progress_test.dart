import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/stage_progress_view.dart';

void main() {
  testWidgets(
    'nonstream review names the actual service and cumulative request time',
    (tester) async {
      final value = <String, dynamic>{
        'stage': 'verification',
        'status': 'waiting_for_provider',
        'basis': 'received_input',
        'unit': 'items',
        'completed': 0,
        'total': 80,
        'text_stream': {
          'stage': 'verification',
          'model': 'DeepSeek reviewer',
          'phase': 'waiting',
          'elapsed_ms': 130000,
          'received_sentences': 0,
        },
      };
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StageProgressView(jobId: 'review', value: value),
          ),
        ),
      );
      expect(find.textContaining('DeepSeek reviewer'), findsOneWidget);
      expect(find.textContaining('本次请求累计 2分10秒'), findsOneWidget);
      expect(find.textContaining('服务正在思考'), findsNothing);
      expect(find.textContaining('本次已返回'), findsNothing);
      value['status'] = 'completed';
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StageProgressView(jobId: 'review', value: value),
          ),
        ),
      );
      expect(find.textContaining('等待服务响应'), findsNothing);
      await tester.pumpWidget(const SizedBox());
      expect(tester.takeException(), isNull);
    },
  );
  testWidgets(
    'streamed sentence count is separate from reviewed course progress on narrow screens',
    (tester) async {
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(320, 640);
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final progress = <String, dynamic>{
        'stage': 'text',
        'status': 'running',
        'basis': 'received_input',
        'unit': 'items',
        'completed': 0,
        'total': 100,
        'percent': 0,
        'text_stream': {
          'model': 'Kimi account model',
          'phase': 'thinking',
          'elapsed_ms': 65000,
          'received_sentences': 7,
        },
      };
      Future<void> show() => tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: StageProgressView(jobId: 'job', value: progress),
            ),
          ),
        ),
      );
      await show();
      expect(find.textContaining('服务正在思考'), findsOneWidget);
      expect(find.textContaining('7 个句子候选'), findsOneWidget);
      expect(find.textContaining('本次请求累计 1分5秒'), findsOneWidget);
      expect(find.text('文本处理 · 0%'), findsOneWidget);
      expect(tester.takeException(), isNull);
      progress['text_stream'] = {
        'model': 'New service',
        'phase': 'failed',
        'elapsed_ms': 120000,
        'received_sentences': 2,
        'error': '流式等待超时',
      };
      await show();
      expect(find.textContaining('Kimi account model'), findsNothing);
      expect(find.textContaining('2 个句子候选'), findsOneWidget);
      expect(find.text('流式等待超时'), findsOneWidget);
      expect(tester.takeException(), isNull);
      progress['status'] = 'completed';
      progress['completed'] = 100;
      progress['percent'] = 100;
      await show();
      expect(find.text('流式等待超时'), findsNothing);
      expect(find.textContaining('尚未核对'), findsNothing);
    },
  );
}
