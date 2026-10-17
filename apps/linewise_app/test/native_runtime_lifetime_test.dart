import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/native_runtime_lifetime.dart';

void main() {
  test(
    'a later direct media operation owns cleanup through post-decode work',
    () async {
      var starts = 0;
      var stops = 0;
      final lifetime = NativeRuntimeLifetime(
        start: () async {
          starts++;
        },
        stop: () async {
          stops++;
          return true;
        },
      );
      await lifetime.protectSubmission(lifetime.prepare);
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isTrue,
      );
      expect(lifetime.owned, isFalse);

      final decoded = Completer<void>();
      final attached = Completer<void>();
      final operation = lifetime.protectSubmission(() async {
        await lifetime.prepare();
        decoded.complete();
        // Native decode has returned; the shared attachment has not finished.
        await attached.future;
      });
      await decoded.future;
      final beforeAttachmentAck = lifetime.epoch;
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: beforeAttachmentAck,
        ),
        isFalse,
      );
      expect(starts, 2);
      expect(stops, 1);
      attached.complete();
      await operation;
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: beforeAttachmentAck,
        ),
        isFalse,
      );
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isTrue,
      );
      expect(stops, 2);
      expect(lifetime.owned, isFalse);
    },
  );

  test(
    'new submission waits for actual stop ACK before starting again',
    () async {
      final enteredStop = Completer<void>();
      final stopAck = Completer<bool>();
      final events = <String>[];
      final lifetime = NativeRuntimeLifetime(
        start: () async => events.add('start'),
        stop: () {
          events.add('stop');
          enteredStop.complete();
          return stopAck.future;
        },
      );
      await lifetime.prepare();
      final stopping = lifetime.stopIfIdle(
        queueIdle: true,
        observedEpoch: lifetime.epoch,
      );
      await enteredStop.future;
      final submission = lifetime.protectSubmission(() async {
        await lifetime.prepare();
        events.add('submit');
      });
      await Future<void>.delayed(Duration.zero);
      expect(events, ['start', 'stop']);
      expect(lifetime.owned, isTrue);
      stopAck.complete(true);
      expect(await stopping, isTrue);
      await submission;
      expect(events, ['start', 'stop', 'start', 'submit']);
      expect(lifetime.owned, isTrue);
    },
  );

  test(
    'admission is protected before prepare and through final submit ACK',
    () async {
      final beforePrepare = Completer<void>();
      final submitEntered = Completer<void>();
      final submitAck = Completer<void>();
      var stops = 0;
      var starts = 0;
      final lifetime = NativeRuntimeLifetime(
        start: () async {
          starts++;
        },
        stop: () async {
          stops++;
          return true;
        },
      );
      await lifetime.prepare();
      final beforeSubmission = lifetime.epoch;
      final send = lifetime.protectSubmission(() async {
        await beforePrepare.future;
        await lifetime.prepare();
        submitEntered.complete();
        await submitAck.future;
      });
      expect(lifetime.epoch, greaterThan(beforeSubmission));
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isFalse,
      );
      beforePrepare.complete();
      await submitEntered.future;
      final duringSubmission = lifetime.epoch;
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: duringSubmission,
        ),
        isFalse,
      );
      submitAck.complete();
      await send;
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: beforeSubmission,
        ),
        isFalse,
      );
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: duringSubmission,
        ),
        isFalse,
      );
      expect(starts, 2);
      expect(stops, 0);
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isTrue,
      );
      expect(stops, 1);
    },
  );

  test(
    'active queue prevents stop even with no platform calls in flight',
    () async {
      var stops = 0;
      final lifetime = NativeRuntimeLifetime(
        start: () async {},
        stop: () async {
          stops++;
          return true;
        },
      );
      await lifetime.prepare();
      expect(
        await lifetime.stopIfIdle(
          queueIdle: false,
          observedEpoch: lifetime.epoch,
        ),
        isFalse,
      );
      expect(lifetime.owned, isTrue);
      expect(stops, 0);
    },
  );

  test(
    'false and throwing stop keep ownership and permit later idle retry',
    () async {
      var calls = 0;
      var starts = 0;
      final lifetime = NativeRuntimeLifetime(
        start: () async {
          starts++;
        },
        stop: () async {
          calls++;
          if (calls == 1) return false;
          if (calls == 2) throw StateError('stop ACK unavailable');
          return true;
        },
      );
      await lifetime.prepare();
      final ticket = lifetime.epoch;
      expect(
        await lifetime.stopIfIdle(queueIdle: true, observedEpoch: ticket),
        isFalse,
      );
      expect(lifetime.owned, isTrue);
      await expectLater(
        lifetime.stopIfIdle(queueIdle: true, observedEpoch: ticket),
        throwsStateError,
      );
      expect(lifetime.owned, isTrue);
      await lifetime.prepare();
      expect(starts, 2);
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isTrue,
      );
      expect(lifetime.owned, isFalse);
    },
  );

  test(
    'owned cleanup responsibility cannot cache revoked OS admission',
    () async {
      var starts = 0;
      var submitted = false;
      final lifetime = NativeRuntimeLifetime(
        start: () async {
          starts++;
          if (starts == 2) throw StateError('OS admission revoked');
        },
        stop: () async => true,
      );
      await lifetime.prepare();
      expect(lifetime.owned, isTrue);
      await expectLater(
        lifetime.protectSubmission(() async {
          await lifetime.prepare();
          submitted = true;
        }),
        throwsStateError,
      );
      expect(starts, 2);
      expect(submitted, isFalse);
      expect(lifetime.owned, isTrue);
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isTrue,
      );
    },
  );

  test(
    'rejected start retains cleanup responsibility until idle stop ACK',
    () async {
      var attempts = 0;
      var stops = 0;
      final lifetime = NativeRuntimeLifetime(
        start: () async {
          attempts++;
          if (attempts == 1) throw StateError('start rejected');
        },
        stop: () async {
          stops++;
          return true;
        },
      );
      await expectLater(
        lifetime.protectSubmission(lifetime.prepare),
        throwsStateError,
      );
      expect(lifetime.owned, isTrue);
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isTrue,
      );
      expect(lifetime.owned, isFalse);
      expect(stops, 1);
      await lifetime.protectSubmission(lifetime.prepare);
      expect(lifetime.owned, isTrue);
      expect(
        await lifetime.stopIfIdle(
          queueIdle: true,
          observedEpoch: lifetime.epoch,
        ),
        isTrue,
      );
      expect(stops, 2);
    },
  );

  test('service started before registration failure is stopped before a later admission', () async {
    var serviceActive = false;
    var registrationFails = true;
    var businessSends = 0;
    final events = <String>[];
    final stopEntered = Completer<void>();
    final stopAck = Completer<bool>();
    final lifetime = NativeRuntimeLifetime(
      start: () async {
        serviceActive = true;
        events.add('service_started');
        if (registrationFails) throw StateError('JNI registration failed');
        events.add('registered');
      },
      stop: () async {
        expect(serviceActive, isTrue);
        events.add('stop_requested');
        stopEntered.complete();
        final stopped = await stopAck.future;
        if (stopped) serviceActive = false;
        return stopped;
      },
    );
    Future<void> submit() => lifetime.protectSubmission(() async {
      await lifetime.prepare();
      businessSends++;
    });
    final oldIdleTicket = lifetime.epoch;
    await expectLater(submit(), throwsStateError);
    expect(serviceActive, isTrue);
    expect(lifetime.owned, isTrue);
    expect(businessSends, 0);
    expect(
      await lifetime.stopIfIdle(queueIdle: true, observedEpoch: oldIdleTicket),
      isFalse,
    );
    final cleanup = lifetime.stopIfIdle(
      queueIdle: true,
      observedEpoch: lifetime.epoch,
    );
    await stopEntered.future;
    registrationFails = false;
    final later = submit();
    await Future<void>.delayed(Duration.zero);
    expect(events, ['service_started', 'stop_requested']);
    expect(businessSends, 0);
    stopAck.complete(true);
    expect(await cleanup, isTrue);
    await later;
    expect(events, [
      'service_started',
      'stop_requested',
      'service_started',
      'registered',
    ]);
    expect(serviceActive, isTrue);
    expect(lifetime.owned, isTrue);
    expect(businessSends, 1);
  });

  test(
    'business submissions overlap rather than queue behind another ACK',
    () async {
      final firstAck = Completer<void>();
      final events = <String>[];
      final lifetime = NativeRuntimeLifetime(
        start: () async {},
        stop: () async => true,
      );
      final first = lifetime.protectSubmission(() async {
        events.add('first');
        await firstAck.future;
      });
      await lifetime.protectSubmission(() async {
        events.add('second');
      });
      expect(events, ['first', 'second']);
      firstAck.complete();
      await first;
    },
  );
}
