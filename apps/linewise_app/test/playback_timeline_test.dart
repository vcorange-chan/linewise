import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/widgets/playback_timeline.dart';

void main() {
  testWidgets(
    'tap commits once; drag previews without dispatching until release',
    (tester) async {
      final seeks = <int>[];
      final pending = Completer<void>();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: PlaybackTimeline(
              materialId: 'course',
              generation: 3,
              positionMs: 1000,
              durationMs: 8000,
              enabled: true,
              onSeek: (value) {
                seeks.add(value);
                return pending.future;
              },
            ),
          ),
        ),
      );
      final slider = find.byKey(const ValueKey('playback-timeline-slider'));
      final rect = tester.getRect(slider);
      final gesture = await tester.startGesture(rect.center);
      await tester.pump();
      await gesture.moveTo(
        Offset(rect.left + rect.width * .75, rect.center.dy),
      );
      await tester.pump();
      expect(seeks, isEmpty);
      expect(
        tester
            .widget<Text>(
              find.byKey(const ValueKey('playback-timeline-position')),
            )
            .data,
        isNot('0:01'),
      );
      await gesture.up();
      await tester.pump();
      expect(seeks, hasLength(1));
      expect(seeks.single, inInclusiveRange(5900, 6500));
      pending.complete();
      await tester.pumpAndSettle();
      await tester.tapAt(rect.center);
      await tester.pumpAndSettle();
      expect(seeks, hasLength(2));
      expect(seeks.last, closeTo(4000, 2));
    },
  );

  testWidgets(
    'device clock updates cannot replace the drag preview; a new generation cancels old drag',
    (tester) async {
      var position = 1000;
      var generation = 3;
      late StateSetter update;
      final seeks = <int>[];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) {
                update = setState;
                return PlaybackTimeline(
                  materialId: 'course',
                  generation: generation,
                  positionMs: position,
                  durationMs: 8000,
                  enabled: true,
                  onSeek: (value) async {
                    seeks.add(value);
                  },
                );
              },
            ),
          ),
        ),
      );
      final slider = find.byKey(const ValueKey('playback-timeline-slider'));
      final rect = tester.getRect(slider);
      final gesture = await tester.startGesture(rect.center);
      await tester.pump();
      final before = tester.widget<Slider>(slider).value;
      update(() => position = 1500);
      await tester.pump();
      expect(tester.widget<Slider>(slider).value, before);
      update(() => generation++);
      await tester.pump();
      await gesture.moveBy(const Offset(30, 0));
      await gesture.up();
      await tester.pumpAndSettle();
      expect(seeks, isEmpty);
    },
  );

  testWidgets('unknown duration disables seeking and 320px large text fits', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(320, 700);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    await tester.pumpWidget(
      MaterialApp(
        home: MediaQuery(
          data: const MediaQueryData(textScaler: TextScaler.linear(2)),
          child: Scaffold(
            body: PlaybackTimeline(
              materialId: 'c',
              generation: 0,
              positionMs: 0,
              durationMs: 0,
              enabled: true,
              onSeek: (_) async {
                fail('unknown duration must not dispatch');
              },
            ),
          ),
        ),
      ),
    );
    final slider = tester.widget<Slider>(find.byType(Slider));
    expect(slider.onChanged, isNull);
    expect(find.text('时长读取中'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}
