import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/native_range_events.dart';
import 'package:linewise_app/src/workspace/playback_events.dart';

void main() {
  test(
    'final boundary clocks are suppressed, earlier and unlimited clocks pass',
    () {
      final gate = NativeRangeEventGate();
      const range = PlaybackBinding('course', 7, 400);
      gate.arm(range);
      expect(gate.canEmitClock(range, 399), isTrue);
      expect(gate.canEmitClock(range, 400), isFalse);
      expect(gate.canEmitClock(range, 401), isFalse);
      expect(
        gate.canEmitClock(PlaybackBinding('course', 7, 400), 399),
        isFalse,
      );
      const unlimited = PlaybackBinding('course', 8, null);
      gate.arm(unlimited);
      expect(gate.canEmitClock(unlimited, 100000), isTrue);
      expect(gate.canEmitClock(range, 399), isFalse);
      gate.disarm();
      expect(gate.armed, isNull);
      expect(gate.canEmitClock(unlimited, 0), isFalse);
    },
  );

  test(
    'stream and poll EOF share one delivery while the ACK is delayed',
    () async {
      final gate = NativeRangeEventGate();
      const range = PlaybackBinding('course', 7, 400);
      final ack = Completer<void>();
      var sends = 0;
      gate.arm(range);
      final first = gate.deliver(range, () {
        sends++;
        return ack.future;
      });
      expect(identical(gate.armed, range), isTrue);
      expect(gate.canEmitClock(range, 399), isFalse);
      expect(await gate.deliver(range, () async => sends++), isFalse);
      expect(sends, 1);
      ack.complete();
      expect(await first, isTrue);
      expect(gate.armed, isNull);
      expect(await gate.deliver(range, () async => sends++), isFalse);
      expect(sends, 1);
    },
  );

  test(
    'failed ACK retains the same range and permits one later retry',
    () async {
      final gate = NativeRangeEventGate();
      const range = PlaybackBinding('course', 7, 400);
      gate.arm(range);
      final failure = StateError('reply lost');
      await expectLater(
        gate.deliver(range, () async => throw failure),
        throwsA(same(failure)),
      );
      expect(identical(gate.armed, range), isTrue);
      expect(gate.canEmitClock(range, 399), isTrue);
      expect(await gate.deliver(range, () async {}), isTrue);
      expect(gate.armed, isNull);
    },
  );

  test('old ACK cannot clear a new generation armed during delivery', () async {
    final gate = NativeRangeEventGate();
    const oldRange = PlaybackBinding('course', 7, 400);
    const newRange = PlaybackBinding('course', 8, 800);
    final ack = Completer<void>();
    gate.arm(oldRange);
    final old = gate.deliver(oldRange, () => ack.future);
    gate.arm(newRange);
    expect(await gate.deliver(newRange, () async {}), isFalse);
    ack.complete();
    await old;
    expect(identical(gate.armed, newRange), isTrue);
    expect(await gate.deliver(newRange, () async {}), isTrue);
  });

  test(
    'disarm and rearm of the same object still invalidate an old ACK',
    () async {
      final gate = NativeRangeEventGate();
      const range = PlaybackBinding('course', 7, 400);
      final ack = Completer<void>();
      gate.arm(range);
      final old = gate.deliver(range, () => ack.future);
      gate.disarm();
      gate.arm(range);
      ack.complete();
      await old;
      expect(identical(gate.armed, range), isTrue);
      expect(await gate.deliver(range, () async {}), isTrue);
    },
  );

  test(
    'an old failed delivery does not replace or disarm a new range',
    () async {
      final gate = NativeRangeEventGate();
      const oldRange = PlaybackBinding('course', 7, 400);
      const newRange = PlaybackBinding('other-course', 1, 200);
      final ack = Completer<void>();
      gate.arm(oldRange);
      final old = gate.deliver(oldRange, () => ack.future);
      final failed = expectLater(old, throwsStateError);
      gate.arm(newRange);
      ack.completeError(StateError('old reply lost'));
      await failed;
      expect(identical(gate.armed, newRange), isTrue);
      expect(await gate.deliver(newRange, () async {}), isTrue);
    },
  );
}
