import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:media_kit/media_kit.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/native_end_confirmation.dart';
import 'package:linewise_app/src/workspace/playback_events.dart';

/// Controlled native IO only. The adapter, broker and EOF delivery are real.
/// The replay-on-completed behavior is media_kit 1.2.6 NativePlayer.play's
/// documented-in-source behavior, not an OMP playback decision.
Future<NativeEndConfirmation> _fixtureEnd(
  NativePlayer native,
  int? endMs,
) async {
  await native.setProperty('end', endMs == null ? 'none' : '${endMs / 1000}');
  return NativeEndConfirmation(endMs, await native.getProperty('end'));
}

class _Native extends Fake implements NativePlayer {
  @override
  PlayerState state = PlayerState();
  final calls = <String>[];
  final propertyWrites = <String>[];
  String? selectedAudioUri;
  String? openedUri;
  final properties = <String, String>{
    'pause': 'yes',
    'eof-reached': 'no',
    'seeking': 'no',
    'end': 'none',
    'time-pos': '0',
  };

  void reachEof() {
    properties['pause'] = 'yes';
    properties['eof-reached'] = 'yes';
    state = state.copyWith(playing: false, completed: true);
  }

  @override
  Future<String> getProperty(
    String property, {
    bool waitForInitialization = true,
  }) async => properties[property] ?? '';

  @override
  Future<void> setProperty(
    String property,
    String value, {
    bool waitForInitialization = true,
  }) async {
    propertyWrites.add('$property:$value');
    properties[property] = property == 'end' && value == '4607.675'
        ? '4607.68'
        : value;
  }

  @override
  Future<void> open(
    Playable playable, {
    bool play = true,
    bool synchronized = true,
  }) async {
    calls.add('open');
    openedUri = (playable as Media).uri;
    state = PlayerState();
    properties['eof-reached'] = 'no';
  }

  @override
  Future<void> pause({bool synchronized = true}) async {
    calls.add('pause');
    properties['pause'] = 'yes';
    state = state.copyWith(playing: false);
  }

  @override
  Future<void> seek(Duration duration, {bool synchronized = true}) async {
    calls.add('seek:${duration.inMilliseconds}');
    properties['eof-reached'] = 'no';
    properties['time-pos'] = '${duration.inMilliseconds / 1000}';
    state = state.copyWith(position: duration, completed: false);
  }

  @override
  Future<void> play({bool synchronized = true}) async {
    calls.add('play');
    if (state.completed) {
      calls.add('implicit-rewind');
      await seek(Duration.zero);
    }
    properties['pause'] = 'no';
    state = state.copyWith(playing: true);
  }

  @override
  Future<void> setRate(double rate, {bool synchronized = true}) async {}

  @override
  Future<void> setAudioTrack(
    AudioTrack track, {
    bool synchronized = true,
  }) async {
    calls.add('audio-track');
    selectedAudioUri = track.id;
    properties['current-tracks/audio/external-filename'] = track.id;
  }

  @override
  Future<void> dispose({bool synchronized = true}) async {}
}

class _PendingNative extends _Native {
  _PendingNative({this.holdOpen = false, this.holdSeek = false});
  bool holdOpen;
  bool holdSeek;
  final opened = Completer<void>();
  final seekIssued = Completer<void>();
  Duration? pendingSeek;

  @override
  Future<void> open(
    Playable playable, {
    bool play = true,
    bool synchronized = true,
  }) async {
    await super.open(playable, play: play, synchronized: synchronized);
    if (!opened.isCompleted) opened.complete();
  }

  @override
  Future<String> getProperty(
    String property, {
    bool waitForInitialization = true,
  }) async {
    if (holdOpen && property == 'time-pos') return '';
    return super.getProperty(
      property,
      waitForInitialization: waitForInitialization,
    );
  }

  @override
  Future<void> seek(Duration duration, {bool synchronized = true}) async {
    if (holdSeek) {
      calls.add('seek:${duration.inMilliseconds}');
      pendingSeek = duration;
      properties['seeking'] = 'yes';
      if (!seekIssued.isCompleted) seekIssued.complete();
      return; // Accepted native command, not an observed completed seek.
    }
    return super.seek(duration, synchronized: synchronized);
  }

  void finishSeek() {
    final duration = pendingSeek!;
    properties['time-pos'] = '${duration.inMilliseconds / 1000}';
    properties['seeking'] = 'no';
    state = state.copyWith(position: duration, completed: false);
    holdSeek = false;
  }
}

Map<String, dynamic> _view({
  int generation = 7,
  bool playing = true,
  int position = 1500,
  int? seek,
}) => {
  'material_id': 'course',
  'sentence_id': 'sentence-2',
  'generation': generation,
  'audio_path': 'course.wav',
  'source_path': 'course.wav',
  'play_until_ms': 2000,
  'position_ms': position,
  'seek_ms': seek,
  'playing': playing,
  'rate': 1.0,
};

void main() {
  test(
    'Windows native references preserve local names and extended prefixes',
    () {
      for (final path in [r'C:\audio #1\课 %20.wav', 'C:/audio #1/课 %20.wav']) {
        expect(
          mediaKitNativeReference(path, windows: true),
          r'\\?\C:\audio #1\课 %20.wav',
        );
        expect(
          mediaKitAudioReference(path, windows: true),
          r'\\?\C:\audio #1\课 %20.wav',
        );
      }
      expect(
        mediaKitNativeReference(
          'file:///C:/audio%20%231/%E8%AF%BE%20%2520.wav',
          windows: true,
        ),
        r'\\?\C:\audio #1\课 %20.wav',
      );
      expect(
        mediaKitNativeReference(r'C:\a\..\b.wav', windows: true),
        r'\\?\C:\b.wav',
      );
      expect(
        mediaKitNativeReference(r'\\?\C:\Long\File.wav', windows: true),
        r'\\?\C:\Long\File.wav',
      );
      expect(
        mediaKitNativeReference(r'\\server\share\file.wav', windows: true),
        r'\\?\UNC\server\share\file.wav',
      );
      expect(
        mediaKitNativeReference(
          r'\\?\UNC\server\share\file.wav',
          windows: true,
        ),
        r'\\?\UNC\server\share\file.wav',
      );
    },
  );

  test('network URIs and non-Windows transport retain their references', () {
    for (final uri in [
      'https://example.invalid/a%20b.wav?x=1',
      'rtsp://example.invalid/live',
    ]) {
      expect(mediaKitNativeReference(uri, windows: true), uri);
      expect(mediaKitAudioReference(uri, windows: true), uri);
    }
    for (final path in ['/data/user/0/linewise/audio.wav', r'C:\source.wav']) {
      expect(mediaKitNativeReference(path, windows: false), path);
    }
    expect(
      mediaKitAudioReference('/data/user/0/linewise/audio.wav', windows: false),
      Uri.file('/data/user/0/linewise/audio.wav').toString(),
    );
    expect(mediaKitNativeReference('course.wav', windows: true), 'course.wav');
    expect(
      mediaKitAudioReference('course.wav', windows: true),
      Uri.file('course.wav').toString(),
    );
  });

  test(
    'long source and external clean references survive Media and AudioTrack',
    () async {
      final audio = 'C:\\${List.filled(45, 'folder').join('\\')}\\clean #课.wav';
      expect(audio.length, greaterThan(260));
      final source = audio.replaceFirst('clean #课.wav', 'source #课.mp4');
      final native = _Native();
      final device = MediaKitDevice.withPlayer(
        Player(platformPlayer: native),
        endWriter: _fixtureEnd,
        onEvent: (_) async {},
      );
      addTearDown(device.dispose);
      await device.apply({
        ..._view(playing: false),
        'audio_path': audio,
        'source_path': source,
      });
      expect(native.openedUri, Media(mediaKitNativeReference(source)).uri);
      expect(
        native.openedUri!.replaceAll('/', r'\'),
        mediaKitNativeReference(source),
      );
      expect(native.selectedAudioUri, mediaKitAudioReference(audio));
      expect(
        native.properties['current-tracks/audio/external-filename'],
        mediaKitAudioReference(audio),
      );
      expect(native.selectedAudioUri, isNot(startsWith('file:')));
      expect(native.calls, ['pause', 'open', 'audio-track', 'seek:1500']);
      // Source-less projections (including alignment audition) use the same
      // transport and confirmed native track reference.
      await device.apply({
        ..._view(generation: 8, playing: false),
        'audio_path': audio,
        'source_path': null,
      });
      expect(
        native.openedUri!.replaceAll('/', r'\'),
        mediaKitNativeReference(audio),
      );
      expect(native.selectedAudioUri, mediaKitAudioReference(audio));
    },
  );

  test(
    'a superseded end-write acknowledgment cannot start an obsolete range',
    () async {
      final native = _Native();
      final started = Completer<void>();
      final pending = Completer<NativeEndConfirmation>();
      var writes = 0;
      final device = MediaKitDevice.withPlayer(
        Player(platformPlayer: native),
        onEvent: (_) async {},
        endWriter: (player, endMs) {
          if (writes++ == 0) {
            started.complete();
            return pending.future;
          }
          return _fixtureEnd(player, endMs);
        },
      );
      addTearDown(device.dispose);
      final old = device.apply(_view(position: 1500));
      await started.future;
      final fresh = device.apply(_view(generation: 8, position: 1675));
      pending.complete(const NativeEndConfirmation(2000, '2'));
      await old;
      await fresh;
      expect(writes, 2);
      expect(native.calls, isNot(contains('seek:1500')));
      expect(native.calls.where((call) => call == 'play'), hasLength(1));
      expect(native.state.position.inMilliseconds, 1675);
    },
  );

  test('long native EOF confirms display rounding and acknowledges the exact issued boundary', () async {
    final native = _Native();
    final events = <PlaybackDeviceEvent>[];
    final device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (event) async => events.add(event),
    );
    addTearDown(device.dispose);
    final longView = {..._view(position: 4607440), 'play_until_ms': 4607675};
    await device.apply(longView);
    native.reachEof();
    native.properties['end'] = '4607.69';
    await device.apply(longView);
    for (var i = 0; i < 5; i++) {
      await Future<void>.delayed(Duration.zero);
    }
    expect(
      events,
      isEmpty,
      reason: 'A different native range must not acknowledge this boundary.',
    );
    native.properties['end'] = '4607.68';
    await device.apply(longView);
    for (var i = 0; i < 5; i++) {
      await Future<void>.delayed(Duration.zero);
    }
    expect(events, hasLength(1));
    expect(events.single.intent, {
      'ended': {'generation': 7, 'play_until_ms': 4607675},
    });
    expect(native.calls, isNot(contains('implicit-rewind')));
  });

  test(
    'a superseded cold open never seeks or plays the old projection',
    () async {
      final native = _PendingNative(holdOpen: true);
      final device = MediaKitDevice.withPlayer(
        Player(platformPlayer: native),
        endWriter: _fixtureEnd,
        onEvent: (_) async {},
      );
      addTearDown(device.dispose);
      final old = device.apply(_view(position: 1500));
      await native.opened.future;
      expect(native.calls, isNot(contains('audio-track')));
      expect(native.calls, isNot(contains('seek:1500')));
      final fresh = device.apply(_view(generation: 8, position: 1675));
      native.holdOpen = false;
      await old;
      await fresh;
      expect(native.calls, isNot(contains('seek:1500')));
      expect(native.calls.where((call) => call == 'play'), hasLength(1));
      expect(native.state.position.inMilliseconds, 1675);
    },
  );
  test(
    'a superseded seek completion never arms or plays the old generation',
    () async {
      final native = _PendingNative(holdSeek: true);
      final events = <PlaybackDeviceEvent>[];
      final device = MediaKitDevice.withPlayer(
        Player(platformPlayer: native),
        endWriter: _fixtureEnd,
        onEvent: (event) async => events.add(event),
      );
      addTearDown(device.dispose);
      final old = device.apply(_view(position: 1500));
      await native.seekIssued.future;
      expect(native.calls, isNot(contains('play')));
      final fresh = device.apply(_view(generation: 8, position: 1675));
      native.finishSeek();
      await old;
      await fresh;
      expect(native.calls.where((call) => call == 'play'), hasLength(1));
      expect(native.state.position.inMilliseconds, 1675);
      expect(events.where((event) => event.binding.generation == 7), isEmpty);
    },
  );

  test(
    'a playing mode change only changes the end of the same clean stream',
    () async {
      final native = _Native();
      final device = MediaKitDevice.withPlayer(
        Player(platformPlayer: native),
        endWriter: _fixtureEnd,
        onEvent: (_) async {},
      );
      addTearDown(device.dispose);
      Map<String, dynamic> mode(int generation, String mode, int end) => {
        ..._view(generation: generation, position: 1675),
        'mode': mode,
        'pending_mode': null,
        'audio_track': 'clean',
        'audio_path': 'clean.wav',
        'source_path': null,
        'play_until_ms': end,
      };
      await device.apply(mode(7, 'intensive', 2000));
      await Future<void>.delayed(Duration.zero);
      final initialCalls = native.calls.length;
      final initialWrites = native.propertyWrites.length;
      await device.apply(mode(8, 'continuous', 4000));
      expect(
        native.calls.sublist(initialCalls),
        isEmpty,
        reason:
            'A same-stream mode change must not pause, reopen, seek or replay.',
      );
      expect(native.propertyWrites.sublist(initialWrites), contains('end:4.0'));
      expect(native.state.playing, isTrue);
      expect(native.state.position.inMilliseconds, 1675);
      await device.apply(mode(9, 'intensive', 2000));
      expect(native.calls.sublist(initialCalls), isEmpty);
      expect(native.properties['end'], '2.0');
      expect(native.selectedAudioUri, Uri.file('clean.wav').toString());
    },
  );

  test('paused mode roundtrip needs no Select and explicit Play retains the current position', () async {
    final native = _Native();
    final device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (_) async {},
    );
    addTearDown(device.dispose);
    Map<String, dynamic> mode(int generation, String mode, bool playing) => {
      ..._view(generation: generation, position: 1675, playing: playing),
      'mode': mode,
      'pending_mode': null,
      'audio_track': 'clean',
      'audio_path': 'clean.wav',
      'source_path': null,
      'play_until_ms': mode == 'intensive' ? 2000 : 4000,
    };
    await device.apply(mode(7, 'continuous', true));
    await device.apply(mode(8, 'continuous', false));
    final before = native.calls.length;
    await device.apply(mode(9, 'intensive', false));
    expect(native.state.playing, isFalse);
    expect(native.calls.sublist(before), ['pause']);
    await device.apply(mode(10, 'intensive', true));
    expect(native.state.playing, isTrue);
    expect(native.state.position.inMilliseconds, 1675);
    expect(native.calls.sublist(before), ['pause', 'pause', 'play']);
    expect(native.calls.where((call) => call == 'open'), hasLength(1));
    expect(native.calls.where((call) => call == 'audio-track'), hasLength(1));
    expect(native.calls.where((call) => call.startsWith('seek:')), [
      'seek:1675',
    ]);
    expect(native.calls, isNot(contains('implicit-rewind')));
  });

  test(
    'a mode change at native EOF still reconciles B before resuming the stream',
    () async {
      final native = _Native();
      final device = MediaKitDevice.withPlayer(
        Player(platformPlayer: native),
        endWriter: _fixtureEnd,
        onEvent: (_) async {},
      );
      addTearDown(device.dispose);
      final boundary = {
        ..._view(position: 2000),
        'mode': 'intensive',
        'pending_mode': null,
        'audio_track': 'clean',
        'audio_path': 'clean.wav',
        'source_path': null,
      };
      await device.apply(boundary);
      await Future<void>.delayed(Duration.zero);
      native.reachEof();
      final before = native.calls.length;
      await device.apply({
        ...boundary,
        'generation': 8,
        'mode': 'continuous',
        'play_until_ms': 4000,
      });
      expect(native.calls.sublist(before), ['pause', 'seek:2000', 'play']);
      expect(native.state.position.inMilliseconds, 2000);
      expect(native.state.playing, isTrue);
      expect(native.calls, isNot(contains('implicit-rewind')));
    },
  );

  test('returning from clean to source/raw selects the requested file before restoring shared position', () async {
    final native = _Native();
    final device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (_) async {},
    );
    addTearDown(device.dispose);
    await device.apply(_view(playing: false));
    await device.apply({
      ..._view(generation: 8, playing: false),
      'audio_path': 'clean.wav',
    });
    expect(native.selectedAudioUri, Uri.file('clean.wav').toString());
    final beforeReturn = native.calls.length;
    // Mode carries the shared position without an explicit seek. The actual
    // track change must select raw/source and restore that position in order.
    await device.apply(_view(generation: 9, position: 1675));
    expect(native.selectedAudioUri, Uri.file('course.wav').toString());
    expect(native.calls.sublist(beforeReturn), [
      'pause',
      'audio-track',
      'seek:1675',
      'play',
    ]);
    expect(native.state.position.inMilliseconds, 1675);
    expect(native.state.playing, isTrue);
  });

  for (final playing in [true, false]) {
    test(
      'committed raw-to-clean media replacement preserves position and ${playing ? "playing" : "paused"} state',
      () async {
        final native = _Native();
        final device = MediaKitDevice.withPlayer(
          Player(platformPlayer: native),
          endWriter: _fixtureEnd,
          onEvent: (_) async {},
        );
        addTearDown(device.dispose);
        await device.apply(_view(playing: playing, position: 1675));
        final before = native.calls.length;
        await device.apply({
          ..._view(generation: 8, playing: playing, position: 1675, seek: 1675),
          'audio_path': 'processed.wav',
        });
        expect(native.selectedAudioUri, Uri.file('processed.wav').toString());
        expect(native.calls.sublist(before), [
          'pause',
          'audio-track',
          'seek:1675',
          if (playing) 'play',
        ]);
        expect(native.state.position.inMilliseconds, 1675);
        expect(native.state.playing, playing);
        expect(native.calls, isNot(contains('implicit-rewind')));
      },
    );
  }

  test(
    'playback trace accepts only finite numbers, booleans and fixed enums',
    () {
      final line = formatPlaybackTrace({
        'phase': 'seek',
        'generation': 7,
        'epoch': 9,
        'seek_ms': 4851,
        'completed': false,
        'mode': 'intensive',
        'position_ms': 'DO_NOT_LOG',
        'clock_ms': double.nan,
        'source_path': 'DO_NOT_LOG/private.wav',
        'text': 'DO_NOT_LOG text',
        'material_id': 'DO_NOT_LOG id',
        'api_key': 'DO_NOT_LOG key',
        'audio_base64': 'DO_NOT_LOG PCM',
      });
      expect(line.startsWith('OMP_PLAYBACK '), isTrue);
      expect(line, isNot(contains('DO_NOT_LOG')));
      expect(jsonDecode(line.substring('OMP_PLAYBACK '.length)), {
        'phase': 'seek',
        'generation': 7,
        'epoch': 9,
        'seek_ms': 4851,
        'completed': false,
        'mode': 'intensive',
      });
      expect(
        formatPlaybackTrace({'phase': 'DO_NOT_LOG', 'mode': 'DO_NOT_LOG'}),
        'OMP_PLAYBACK {}',
      );
    },
  );

  test('playback traces are bounded per generation and never serialize projection text or paths', () async {
    final native = _Native();
    final traces = <String>[];
    final device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (_) async {},
      onTrace: traces.add,
    );
    addTearDown(device.dispose);
    final projection = {
      ..._view(),
      'text': 'DO_NOT_LOG',
      'material_id': 'DO_NOT_LOG',
    };
    await device.apply(projection);
    for (var i = 0; i < 50; i++) {
      await device.apply(projection);
    }
    await Future<void>.delayed(Duration.zero);
    final decoded = traces
        .map(
          (line) => jsonDecode(line.substring('OMP_PLAYBACK '.length)) as Map,
        )
        .toList();
    expect(traces.length, lessThanOrEqualTo(40));
    expect(
      decoded.where((row) => row['phase'] == 'apply').length,
      lessThanOrEqualTo(3),
    );
    expect(
      decoded.any((row) => row['phase'] == 'seek' && row['seek_ms'] == 1500),
      isTrue,
    );
    expect(
      decoded.any((row) => row['phase'] == 'play' && row['completed'] == false),
      isTrue,
    );
    expect(traces.join(), isNot(contains('DO_NOT_LOG')));
    expect(traces.join(), isNot(contains('course.wav')));
    await device.apply(_view(generation: 8, playing: false));
    expect(traces.last, contains('"generation":8'));
  });

  test('a clock reply after native EOF cannot replay completed audio and EOF is delivered once', () async {
    final native = _Native();
    final ended = <PlaybackDeviceEvent>[];
    final delivered = Completer<void>();
    final device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (event) async {
        ended.add(event);
        if (!delivered.isCompleted) delivered.complete();
      },
    );
    addTearDown(device.dispose);
    await device.apply(_view());
    // Complete the initial EOF=no observation before the controlled race.
    await Future<void>.delayed(Duration.zero);
    final initialPlays = native.calls.where((call) => call == 'play').length;
    final clockReply = Completer<Map<String, dynamic>>();
    final pendingClock = clockReply.future.then(device.apply);
    // A pre-boundary clock is already in flight when native reaches B.
    native.reachEof();
    clockReply.complete(_view(position: 1980));
    await pendingClock;
    expect(
      native.calls.where((call) => call == 'play').length,
      initialPlays,
      reason: 'An unchanged shared generation is an observation, not Play.',
    );
    expect(native.calls, isNot(contains('implicit-rewind')));
    await delivered.future.timeout(const Duration(seconds: 2));
    await Future<void>.delayed(Duration.zero);
    expect(ended, hasLength(1));
    expect(ended.single.ended, isTrue);
    expect(ended.single.binding.generation, 7);
    expect(ended.single.binding.playUntilMs, 2000);

    // Rust acknowledges this EOF as paused, then explicitly replays sentence 2.
    await device.apply(_view(generation: 8, playing: false, position: 2000));
    await device.apply(_view(generation: 9, seek: 1500));
    expect(native.state.position.inMilliseconds, 1500);
    expect(native.state.playing, isTrue);
    expect(native.calls, isNot(contains('implicit-rewind')));
    expect(
      native.calls.where((call) => call == 'play').length,
      initialPlays + 1,
    );
  });

  test('a new AB snapshot after a lost EOF reply still seeks Rust position before Play', () async {
    final native = _Native();
    final device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (_) async {},
    );
    addTearDown(device.dispose);
    await device.apply(_view());
    await Future<void>.delayed(Duration.zero);
    native.reachEof();
    final oldCalls = native.calls.length;
    // Rust handled the AB Ended, but its seek-bearing reply was lost. The fresh
    // generation's snapshot carries position, not another seek command.
    await device.apply(_view(generation: 8));
    expect(native.calls.sublist(oldCalls), ['pause', 'seek:1500', 'play']);
    expect(native.state.position.inMilliseconds, 1500);
    expect(native.state.playing, isTrue);
    expect(native.calls, isNot(contains('implicit-rewind')));
  });

  test('a new shared Play resumes the paused position without seeking the sentence start', () async {
    final native = _Native();
    final device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (_) async {},
    );
    addTearDown(device.dispose);
    await device.apply(_view());
    native.state = native.state.copyWith(
      position: const Duration(milliseconds: 1675),
    );
    await device.apply(_view(generation: 8, playing: false, position: 1675));
    final pausedCalls = native.calls.length;
    await device.apply(_view(generation: 9, position: 1675));
    expect(native.state.position.inMilliseconds, 1675);
    expect(native.state.playing, isTrue);
    expect(native.calls.sublist(pausedCalls), ['pause', 'play']);
  });
}
