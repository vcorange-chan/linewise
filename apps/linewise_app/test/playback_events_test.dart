import 'dart:async';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/native_commands.dart';
import 'package:linewise_app/src/workspace/playback_events.dart';

Map<String, dynamic> view(int generation, {bool playing = true}) => {
  'material_id': 'a',
  'generation': generation,
  'play_until_ms': 400,
  'sentence_id': 's$generation',
  'playing': playing,
  'progress_dirty': false,
  'mode': 'intensive',
  'rate': 1.0,
  'audio_path': '/audio.wav',
};

class Api implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  final started = Completer<void>();
  final delayed = Completer<Map<String, dynamic>>();
  String? delay;
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    final intent = command['playback']['intent'] as Map;
    if (intent.containsKey(delay)) {
      if (!started.isCompleted) started.complete();
      return delayed.future;
    }
    return view(
      8,
      playing: !intent.containsKey('pause') && !intent.containsKey('ended'),
    );
  }

  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> write(PendingWrite request) async => <String, dynamic>{};
}

class Device implements PlaybackDevice {
  final applied = <Map<String, dynamic>>[];
  @override
  Future<void> apply(Map<String, dynamic> value) async {
    applied.add(value);
  }

  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() async {}
}

void main() {
  late Directory root;
  late Api api;
  late Device device;
  late WorkspaceController controller;
  setUp(() async {
    root = await Directory('build/test-playback-events')
        .create(recursive: true);
    root = await root.createTemp('race-');
    api = Api();
    device = Device();
    controller = WorkspaceController(
      api: api,
      device: device,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'unused',
      ),
    );
    controller.course = {'material_id': 'a'};
    controller.playback = view(7);
  });
  tearDown(() async {
    controller.dispose();
    await root.delete(recursive: true);
  });

  test('a pause failure remains an explicit blocked-playback notice through the page action gate', () async {
    await controller.run(() async {
      throw const NativePauseUnconfirmed();
    });
    expect(controller.notice, nativePauseUnconfirmedNotice);
    expect(controller.notice, contains('稍后重试播放'));
    expect(controller.notice, contains('仍失败时再重启'));
    expect(controller.busy, false);
  });

  test(
    'device and page action pause failures offer the same recovery guidance',
    () {
      controller.playbackFailure(const NativePauseUnconfirmed());
      expect(controller.notice, nativePauseUnconfirmedNotice);
      expect(controller.playback!['playing'], isTrue);
    },
  );

  test('late AB completion cannot restart playback after an explicit pause', () async {
    api.delay = 'ended';
    final old = controller.playbackEvent(
      const PlaybackDeviceEvent.ended(PlaybackBinding('a', 7, 400)),
    );
    await api.started.future;
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    // Rust may already have committed the AB restart before its reply arrives.
    api.delayed.complete(view(9, playing: true));
    await old;
    expect(controller.playback!['playing'], isFalse);
    expect(controller.playback!['generation'], 8);
    expect(device.applied.single['playing'], isFalse);
    expect(
      api.queries.map(
        (query) => (query['playback']['intent'] as Map).keys.single,
      ),
      ['ended', 'pause'],
    );
  });

  test(
    'old audio clock completing after Select cannot pause the new generation',
    () async {
      api.delay = 'clock';
      final old = controller.playbackEvent(
        const PlaybackDeviceEvent.clock(PlaybackBinding('a', 7, 400), 401),
      );
      await api.started.future;
      await controller.playbackIntent({
        'select': {'sentence_id': 's8'},
      });
      api.delayed.complete(view(7, playing: false));
      await old;
      expect(controller.playback!['generation'], 8);
      expect(controller.playback!['playing'], true);
      expect(device.applied.length, 1);
      expect(api.queries.first['playback']['intent'], {
        'clock': {'generation': 7, 'position_ms': 401},
      });
    },
  );

  test(
    'device event keeps captured course and rejects a different active course',
    () async {
      controller.course = {'material_id': 'b'};
      await controller.playbackEvent(
        const PlaybackDeviceEvent.clock(PlaybackBinding('a', 7, 400), 399),
      );
      expect(api.queries, isEmpty);
      expect(device.applied, isEmpty);
    },
  );

  test(
    'course switch during an awaited native clock drops its response',
    () async {
      api.delay = 'clock';
      final old = controller.playbackEvent(
        const PlaybackDeviceEvent.clock(PlaybackBinding('a', 7, 400), 399),
      );
      await api.started.future;
      controller.course = {'material_id': 'b'};
      controller.playback = {...view(9), 'material_id': 'b'};
      api.delayed.complete(view(7, playing: false));
      await old;
      expect(controller.playback!['material_id'], 'b');
      expect(device.applied, isEmpty);
    },
  );

  test('device invalidation drops a pending clock even when Rust advanced generation', () async {
    api.delay = 'clock';
    final old = controller.playbackEvent(
      const PlaybackDeviceEvent.clock(PlaybackBinding('a', 7, 400), 401),
    );
    await api.started.future;
    controller.invalidateDevicePlayback();
    api.delayed.complete(view(8, playing: true));
    await old;
    expect(device.applied, isEmpty);
    expect(controller.playback!['generation'], 7);
  });

  test('late Play response cannot overwrite a later explicit Pause', () async {
    api.delay = 'play';
    final old = controller.playbackIntent({'play': <String, dynamic>{}});
    await api.started.future;
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    api.delayed.complete(view(7));
    await old;
    expect(controller.playback!['playing'], false);
    expect(device.applied.single['generation'], 8);
  });

  test('EOF reports the issued range without claiming an audio timestamp; duplicate is stale', () async {
    const event = PlaybackDeviceEvent.ended(PlaybackBinding('a', 7, 400));
    await controller.playbackEvent(event);
    await controller.playbackEvent(event);
    expect(api.queries.length, 1);
    expect(api.queries.single['playback']['intent'], {
      'ended': {'generation': 7, 'play_until_ms': 400},
    });
    expect(controller.playback!['playing'], false);
    expect(device.applied.length, 1);
  });
}
