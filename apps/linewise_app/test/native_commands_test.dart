import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/native_commands.dart';

class Port implements NativePausePort {
  final calls = <String>[];
  final paused = Completer<void>();
  Completer<String?>? acknowledgment;
  Completer<void>? pauseGate;
  bool playing = false;
  bool refusePause = false;
  @override
  Future<void> pause() async {
    calls.add('pause');
    if (!paused.isCompleted) paused.complete();
    await pauseGate?.future;
    if (!refusePause) playing = false;
  }

  @override
  Future<String?> readPause() async {
    final value = acknowledgment == null
        ? (playing ? 'no' : 'yes')
        : await acknowledgment!.future;
    calls.add('pause=$value');
    return value;
  }
}

void main() {
  test('timeout never releases a native handle while its pause read is still in flight', () async {
    final port = Port()..acknowledgment = Completer<String?>();
    final broker = NativePlaybackCommandBroker(
      port,
      pauseTimeout: const Duration(milliseconds: 20),
    );
    await expectLater(
      broker.pause(broker.invalidate()),
      throwsA(isA<NativePauseUnconfirmed>()),
    );
    var drained = false;
    final closing = broker.drain().then((_) {
      drained = true;
    });
    await Future<void>.delayed(Duration.zero);
    expect(drained, false);
    port.acknowledgment!.complete('yes');
    await closing;
    expect(drained, true);
  });
  test('cold command initialization has a separate bound from pause-state confirmation', () async {
    final port = Port()..pauseGate = Completer<void>();
    final broker = NativePlaybackCommandBroker(
      port,
      pauseTimeout: const Duration(milliseconds: 10),
      commandTimeout: const Duration(milliseconds: 250),
    );
    final result = broker.pause(broker.invalidate());
    await port.paused.future;
    await Future<void>.delayed(const Duration(milliseconds: 35));
    port.pauseGate!.complete();
    await result;
    expect(port.calls, ['pause', 'pause=yes']);
  });

  test('a native pause command without a reply is bounded and cannot release a later play', () async {
    final port = Port()..pauseGate = Completer<void>();
    final broker = NativePlaybackCommandBroker(
      port,
      commandTimeout: const Duration(milliseconds: 20),
    );
    NativePauseUnconfirmed? original;
    try {
      await broker.pause(broker.invalidate());
    } on NativePauseUnconfirmed catch (error) {
      original = error;
    }
    expect(original?.phase, 'command');
    expect(original?.failureKind, 'timeout');
    await expectLater(
      broker.run(broker.invalidate(), () async {
        port.calls.add('unsafe-play');
      }),
      throwsA(same(original)),
    );
    port.pauseGate!.complete();
    expect(port.calls, isNot(contains('unsafe-play')));
  });

  test(
    'a newer confirmed pause recovers without reviving an old queued play',
    () async {
      final port = Port()
        ..playing = true
        ..refusePause = true;
      final broker = NativePlaybackCommandBroker(
        port,
        pauseTimeout: const Duration(milliseconds: 20),
      );
      final failedEpoch = broker.invalidate();
      await expectLater(
        broker.pause(failedEpoch),
        throwsA(isA<NativePauseUnconfirmed>()),
      );
      final oldPlay = broker.run(failedEpoch, () async {
        port.calls.add('old-play');
        port.playing = true;
      });
      final oldRejected = expectLater(
        oldPlay,
        throwsA(isA<NativeCommandSuperseded>()),
      );
      final current = broker.invalidate();
      port.refusePause = false;
      port.acknowledgment = Completer<String?>();
      final recovered = broker.pause(current);
      final newPlay = broker.run(current, () async {
        port.calls.add('new-play');
        port.playing = true;
      });
      await Future<void>.delayed(Duration.zero);
      expect(port.calls, isNot(contains('new-play')));
      port.acknowledgment!.complete('yes');
      await oldRejected;
      await recovered;
      await newPlay;
      expect(port.calls, isNot(contains('old-play')));
      expect(port.calls.sublist(port.calls.length - 3), [
        'pause',
        'pause=yes',
        'new-play',
      ]);
      expect(port.playing, isTrue);
    },
  );

  test(
    'invalidate and another failed recovery cannot authorize playback',
    () async {
      final port = Port()
        ..playing = true
        ..refusePause = true;
      final broker = NativePlaybackCommandBroker(
        port,
        pauseTimeout: const Duration(milliseconds: 20),
      );
      final failedEpoch = broker.invalidate();
      await expectLater(
        broker.pause(failedEpoch),
        throwsA(isA<NativePauseUnconfirmed>()),
      );
      final originalPauseCalls = port.calls
          .where((value) => value == 'pause')
          .length;
      await expectLater(
        broker.pause(failedEpoch),
        throwsA(isA<NativePauseUnconfirmed>()),
      );
      expect(
        port.calls.where((value) => value == 'pause').length,
        originalPauseCalls,
      );
      await expectLater(
        broker.pause(broker.invalidate()),
        throwsA(isA<NativePauseUnconfirmed>()),
      );
      port.refusePause = false;
      await expectLater(
        broker.run(
          broker.invalidate(),
          () async => port.calls.add('unsafe-play'),
        ),
        throwsA(isA<NativePauseUnconfirmed>()),
      );
      expect(port.calls, isNot(contains('unsafe-play')));
      await broker.pause(broker.epoch);
      await broker.run(
        broker.epoch,
        () async => port.calls.add('safe-command'),
      );
      expect(port.calls.last, 'safe-command');
      expect(port.playing, isFalse);
    },
  );

  test('recovery does not overlap timed-out native IO and works after its actual return', () async {
    final port = Port()..pauseGate = Completer<void>();
    final broker = NativePlaybackCommandBroker(
      port,
      commandTimeout: const Duration(milliseconds: 20),
    );
    await expectLater(
      broker.pause(broker.invalidate()),
      throwsA(isA<NativePauseUnconfirmed>()),
    );
    final next = broker.invalidate();
    await expectLater(
      broker.pause(next),
      throwsA(isA<NativePauseUnconfirmed>()),
    );
    expect(
      port.calls,
      ['pause'],
      reason:
          'No second native command while the first Future is still in flight',
    );
    port.pauseGate!.complete();
    await broker.drain();
    await broker.pause(next);
    expect(port.calls, ['pause', 'pause', 'pause=yes']);
    await broker.run(next, () async => port.calls.add('recovered-command'));
    expect(port.calls.last, 'recovered-command');
  });
  test('late native Play is compensated and confirmed before the next generation plays', () async {
    final port = Port();
    final broker = NativePlaybackCommandBroker(port);
    final issued = Completer<void>();
    final native = Completer<void>();
    final old = broker.run(broker.invalidate(), () async {
      issued.complete();
      await native.future;
      port.playing = true;
      port.calls.add('old-play');
    });
    final rejected = expectLater(old, throwsA(isA<NativeCommandSuperseded>()));
    await issued.future;
    final current = broker.invalidate();
    final next = broker.run(current, () async {
      port.calls.add('new-play');
      port.playing = true;
    });
    native.complete();
    await rejected;
    await next;
    expect(port.calls, ['old-play', 'pause', 'pause=yes', 'new-play']);
    expect(port.playing, true);
  });

  test(
    'Pause acknowledgment holds a queued Play until native pause=yes',
    () async {
      final port = Port()..playing = true;
      port.acknowledgment = Completer<String?>();
      final broker = NativePlaybackCommandBroker(port);
      final epoch = broker.invalidate();
      final stopping = broker.pause(epoch);
      await port.paused.future;
      final play = broker.run(epoch, () async {
        port.calls.add('play');
      });
      await Future<void>.delayed(Duration.zero);
      expect(port.calls, ['pause']);
      port.acknowledgment!.complete('yes');
      await stopping;
      await play;
      expect(port.calls, ['pause', 'pause=yes', 'play']);
    },
  );

  test(
    'a queued track switch never enters native after a newer Pause',
    () async {
      final port = Port();
      final broker = NativePlaybackCommandBroker(port);
      final gate = Completer<void>();
      final issued = Completer<void>();
      final oldEpoch = broker.invalidate();
      final old = broker.run(oldEpoch, () async {
        issued.complete();
        await gate.future;
      });
      final rejectedOld = expectLater(
        old,
        throwsA(isA<NativeCommandSuperseded>()),
      );
      await issued.future;
      final track = broker.run(oldEpoch, () async {
        port.calls.add('audio-add');
      });
      final rejectedTrack = expectLater(
        track,
        throwsA(isA<NativeCommandSuperseded>()),
      );
      final stop = broker.pause(broker.invalidate());
      gate.complete();
      await rejectedOld;
      await rejectedTrack;
      await stop;
      expect(port.calls.where((value) => value == 'audio-add'), isEmpty);
      expect(port.playing, false);
    },
  );

  test('in-flight audio-add cannot issue its following seek or play after invalidation', () async {
    final port = Port();
    final broker = NativePlaybackCommandBroker(port);
    final gate = Completer<void>();
    final issued = Completer<void>();
    final epoch = broker.invalidate();
    Future<void> sequence() async {
      await broker.run(epoch, () async {
        issued.complete();
        await gate.future;
        port.calls.add('audio-add');
      });
      await broker.run(epoch, () async {
        port.calls.add('old-seek');
      });
      await broker.run(epoch, () async {
        port.calls.add('old-play');
      });
    }

    final failure = expectLater(
      sequence(),
      throwsA(isA<NativeCommandSuperseded>()),
    );
    await issued.future;
    final stop = broker.pause(broker.invalidate());
    gate.complete();
    await failure;
    await stop;
    expect(port.calls.first, 'audio-add');
    expect(port.calls.where((value) => value.startsWith('old-')), isEmpty);
    expect(port.calls, contains('pause=yes'));
  });

  test('course change waits for old open compensation before opening the new source', () async {
    final port = Port();
    final broker = NativePlaybackCommandBroker(port);
    final gate = Completer<void>();
    final issued = Completer<void>();
    final old = broker.run(broker.invalidate(), () async {
      issued.complete();
      await gate.future;
      port.calls.add('open-a');
    });
    final failure = expectLater(old, throwsA(isA<NativeCommandSuperseded>()));
    await issued.future;
    final next = broker.run(broker.invalidate(), () async {
      port.calls.add('open-b');
    });
    gate.complete();
    await failure;
    await next;
    expect(port.calls, ['open-a', 'pause', 'pause=yes', 'open-b']);
  });

  test(
    'an EOF observation completing after Select cannot emit a completion',
    () async {
      final port = Port();
      final broker = NativePlaybackCommandBroker(port);
      final gate = Completer<bool>();
      final epoch = broker.invalidate();
      Future<void> completion() async {
        if (await broker.observe(epoch, () => gate.future)) {
          port.calls.add('ended');
        }
      }

      final failure = expectLater(
        completion(),
        throwsA(isA<NativeCommandSuperseded>()),
      );
      broker.invalidate();
      gate.complete(true);
      await failure;
      expect(port.calls, isEmpty);
    },
  );

  test('a failed late native Play still requires compensating pause', () async {
    final port = Port();
    final broker = NativePlaybackCommandBroker(port);
    final gate = Completer<void>();
    final issued = Completer<void>();
    final old = broker.run(broker.invalidate(), () async {
      issued.complete();
      await gate.future;
      port.playing = true;
      throw StateError('native reply lost after play');
    });
    final failure = expectLater(old, throwsA(isA<NativeCommandSuperseded>()));
    await issued.future;
    broker.invalidate();
    gate.complete();
    await failure;
    expect(port.calls, ['pause', 'pause=yes']);
    expect(port.playing, false);
  });

  test(
    'missing pause confirmation fails within a bound and blocks later Play',
    () async {
      final port = Port()
        ..playing = true
        ..refusePause = true;
      final broker = NativePlaybackCommandBroker(
        port,
        pauseTimeout: const Duration(milliseconds: 25),
      );
      final epoch = broker.invalidate();
      await expectLater(
        broker.pause(epoch),
        throwsA(
          isA<NativePauseUnconfirmed>().having(
            (error) => error.phase,
            'phase',
            'confirmation',
          ),
        ),
      );
      await expectLater(
        broker.run(broker.invalidate(), () async {
          port.calls.add('unsafe-play');
        }),
        throwsA(isA<NativePauseUnconfirmed>()),
      );
      await broker.drain();
      expect(port.calls, isNot(contains('unsafe-play')));
      expect(
        port.playing,
        true,
      ); // It must never claim the failed pause succeeded.
    },
  );
}
