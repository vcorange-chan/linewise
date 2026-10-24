import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:media_kit/media_kit.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/native_end_confirmation.dart';

class _Streams extends Fake implements PlayerStream {
  final errors = StreamController<String>.broadcast(sync: true);
  @override
  Stream<String> get error => errors.stream;
}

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
  final events = _Streams();
  @override
  PlayerStream get stream => events;
  final properties = <String, String>{
    'pause': 'yes',
    'idle-active': 'no',
    'eof-reached': 'no',
    'seeking': 'no',
    'end': 'none',
    'time-pos': '0',
    'path': '',
  };
  final observers = <String, Future<void> Function(String)>{};
  bool failedOpen = false;
  bool emitDuringOpen = false;
  bool throwOpen = false;
  bool emitDuringStop = false;
  Completer<String>? delayedIdle;

  @override
  Future<void> observeProperty(
    String name,
    Future<void> Function(String) fn, {
    bool waitForInitialization = true,
  }) async => observers[name] = fn;
  @override
  Future<void> unobserveProperty(
    String name, {
    bool waitForInitialization = true,
  }) async {
    observers.remove(name);
  }

  @override
  Future<String> getProperty(
    String name, {
    bool waitForInitialization = true,
  }) async {
    if (name == 'idle-active' && delayedIdle != null) {
      final held = delayedIdle!;
      delayedIdle = null;
      return held.future;
    }
    return properties[name] ?? '';
  }

  @override
  Future<void> setProperty(
    String name,
    String value, {
    bool waitForInitialization = true,
  }) async {
    properties[name] = value;
  }

  @override
  Future<void> open(
    Playable media, {
    bool play = true,
    bool synchronized = true,
  }) async {
    if (throwOpen) throw StateError('actual command failed');
    state = PlayerState();
    properties['idle-active'] = failedOpen ? 'yes' : 'no';
    properties['path'] = failedOpen ? '' : (media as Media).uri;
    properties['eof-reached'] = 'no';
    if (emitDuringOpen) events.errors.add('decoder reported an error');
  }

  @override
  Future<void> pause({bool synchronized = true}) async {
    properties['pause'] = 'yes';
    state = state.copyWith(playing: false);
  }

  @override
  Future<void> seek(Duration value, {bool synchronized = true}) async {}
  @override
  Future<void> setRate(double value, {bool synchronized = true}) async {}
  @override
  Future<void> setAudioTrack(
    AudioTrack value, {
    bool synchronized = true,
  }) async {
    properties['current-tracks/audio/external-filename'] = value.id;
  }

  @override
  Future<void> stop({
    bool open = false,
    bool notify = true,
    bool synchronized = true,
  }) async {
    properties['idle-active'] = 'yes';
    properties['path'] = '';
    if (emitDuringStop) events.errors.add('stop diagnostic');
    await observers['idle-active']?.call('yes');
  }

  @override
  Future<void> dispose({bool synchronized = true}) async {
    await events.errors.close();
  }
}

Map<String, dynamic> _view({
  String source = '/fixture.mp4',
  int generation = 1,
}) => {
  'material_id': 'synthetic',
  'sentence_id': 'one',
  'generation': generation,
  'audio_path': '/clean.wav',
  'source_path': source,
  'play_until_ms': 1200,
  'position_ms': 0,
  'seek_ms': null,
  'playing': false,
  'rate': 1.0,
};
Future<void> _settle() async {
  for (var i = 0; i < 5; i++) {
    await Future<void>.delayed(Duration.zero);
  }
}

void main() {
  late _Native native;
  late MediaKitDevice device;
  late List<Object> failures;
  late List<void> diagnostics;
  setUp(() {
    native = _Native();
    failures = [];
    diagnostics = [];
    device = MediaKitDevice.withPlayer(
      Player(platformPlayer: native),
      endWriter: _fixtureEnd,
      onEvent: (_) async {},
      onError: failures.add,
      onDiagnostic: () => diagnostics.add(null),
      observeNativeErrors: true,
    );
  });
  tearDown(() async {
    await device.dispose();
  });

  test(
    'hardware decoder log with a loaded software fallback is diagnostic',
    () async {
      native.emitDuringOpen = true;
      await device.apply(_view());
      await _settle();
      expect(diagnostics, hasLength(1));
      expect(failures, isEmpty);
    },
  );
  test(
    'failed file open reported only through logs still becomes failure',
    () async {
      native.failedOpen = true;
      native.emitDuringOpen = true;
      await device.apply(_view());
      await _settle();
      expect(failures, ['decoder reported an error']);
      await native.observers['idle-active']!('yes');
      await _settle();
      expect(failures, hasLength(1));
    },
  );
  test(
    'corrupt input becoming idle is failure even without a log string',
    () async {
      native.failedOpen = true;
      await device.apply(_view());
      await _settle();
      expect(failures, ['Native playback exited without reaching EOF']);
    },
  );
  test(
    'failure after prepare is observed by the native idle transition',
    () async {
      await device.apply(_view());
      await _settle();
      native.events.errors.add('late decode failure');
      native.properties['idle-active'] = 'yes';
      native.properties['path'] = '';
      await native.observers['idle-active']!('yes');
      await _settle();
      expect(failures, ['late decode failure']);
    },
  );
  test('legal EOF does not promote decoder diagnostic to failure', () async {
    await device.apply(_view());
    await _settle();
    native.state = native.state.copyWith(completed: true);
    native.properties['idle-active'] = 'yes';
    native.properties['eof-reached'] = 'yes';
    native.events.errors.add('end diagnostic');
    await native.observers['idle-active']!('yes');
    await _settle();
    expect(failures, isEmpty);
  });
  test(
    'an explicit null projection stops without a terminal failure',
    () async {
      await device.apply(_view());
      await _settle();
      native.emitDuringStop = true;
      await device.apply({});
      await _settle();
      expect(failures, isEmpty);
    },
  );
  test(
    'old async idle result cannot fail the newer source/generation',
    () async {
      await device.apply(_view());
      await _settle();
      final oldIdle = Completer<String>();
      native.delayedIdle = oldIdle;
      native.events.errors.add('old source diagnostic');
      await _settle();
      await device.apply(_view(source: '/new.mp4', generation: 2));
      oldIdle.complete('yes');
      await _settle();
      expect(failures, isEmpty);
    },
  );
  test(
    'a native path for a different source is not a current-file failure',
    () async {
      await device.apply(_view());
      await _settle();
      native.properties['idle-active'] = 'yes';
      native.properties['path'] = '/old.mp4';
      native.events.errors.add('unrelated file');
      await _settle();
      expect(failures, isEmpty);
    },
  );
  test(
    'an existing Windows file extended alias retains late-failure reporting',
    () async {
      final directory = await Directory.systemTemp.createTemp(
        'native-path-alias-',
      );
      addTearDown(() => directory.delete(recursive: true));
      final file = await File('${directory.path}/fixture.mp4')
          .writeAsString('synthetic');
      final extended = r'\\?\' + file.absolute.path;
      expect(await File(extended).readAsString(), 'synthetic');
      await device.apply(_view(source: file.absolute.path));
      await _settle();
      native.properties['idle-active'] = 'yes';
      native.properties['path'] = extended;
      native.events.errors.add('late file failure');
      await _settle();
      expect(failures, ['late file failure']);
    },
    skip: !Platform.isWindows,
  );
  test('Windows extended UNC spelling preserves the same-source boundary', () async {
    // Native IO is controlled: this is a path-shape check, no network share IO.
    await device.apply(_view(source: r'\\server\share\fixture.mp4'));
    await _settle();
    native.properties['idle-active'] = 'yes';
    native.properties['path'] = r'\\?\UNC\server\share\fixture.mp4';
    native.events.errors.add('late UNC failure');
    await _settle();
    expect(failures, ['late UNC failure']);
  }, skip: !Platform.isWindows);

  test('real native command exceptions retain the error channel', () async {
    native.throwOpen = true;
    await expectLater(device.apply(_view()), throwsStateError);
    expect(failures.single, isA<StateError>());
  });
}
