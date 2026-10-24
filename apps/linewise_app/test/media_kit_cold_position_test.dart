import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:media_kit/media_kit.dart';
import 'package:linewise_app/src/workspace/platform.dart';

/// Opt-in native transport probe. Read-only media, no App/DB/model/provider.
void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final env = Platform.environment;
  final library = env['LINEWISE_COLD_MPV'];
  final source = env['LINEWISE_COLD_SOURCE'];
  final audio = env['LINEWISE_COLD_AUDIO'];
  final proof = env['LINEWISE_COLD_PROOF'];
  final position = int.tryParse(env['LINEWISE_COLD_POSITION_MS'] ?? '');
  final limit = int.tryParse(env['LINEWISE_COLD_LIMIT_MS'] ?? '');
  test(
    'real cold open restores absolute native position before Play',
    () async {
      MediaKit.ensureInitialized(libmpv: library!);
      NativePlayer.test = true;
      final native = NativePlayer(
        configuration: const PlayerConfiguration(
          vo: 'null',
          logLevel: MPVLogLevel.debug,
        ),
      );
      final player = Player(platformPlayer: native);
      final logs = <String>[];
      final subscription = player.stream.log.listen(
        (row) => logs.add(row.toString()),
      );
      final errors = <String>[];
      final errorsSubscription = player.stream.error.listen(errors.add);
      final trace = <String>[];
      final events = <Map<String, dynamic>>[];
      final observations = <Map<String, dynamic>>[];
      final device = MediaKitDevice.withPlayer(
        player,
        observeCompleted: true,
        onTrace: trace.add,
        onNativeLog: logs.add,
        onEvent: (event) async => events.add(event.intent),
      );
      Map<String, dynamic> view(int generation, bool playing) => {
        'material_id': 'private-native-cold-probe',
        'sentence_id': 'last-sentence',
        'sentence_index': 716,
        'generation': generation,
        'audio_path': audio,
        'source_path': source,
        'position_ms': position,
        'seek_ms': null,
        'play_until_ms': limit,
        'start_ms': position! - 6800,
        'end_ms': position,
        'playing': playing,
        'mode': 'intensive',
        'rate': 1.0,
      };
      Future<void> observe(String phase) async {
        for (final delay in [0, 10, 100, 300]) {
          await Future<void>.delayed(Duration(milliseconds: delay));
          observations.add({
            'phase': phase,
            'delay_ms': delay,
            'cached_position_ms': player.state.position.inMilliseconds,
            'cached_completed': player.state.completed,
            for (final key in [
              'time-pos',
              'audio-pts',
              'seeking',
              'idle-active',
              'eof-reached',
              'pause',
              'end',
              'aid',
              'current-tracks/audio/external-filename',
            ])
              key: await native.getProperty(key),
          });
        }
      }

      try {
        await native.setProperty('ao', 'null');
        await native.setProperty('vo', 'null');
        await device.apply(view(1, false));
        await observe('cold-paused');
        await device.apply(view(2, true));
        await observe('explicit-play');
        await device.apply(view(3, false));
        await observe('paused-again');
      } finally {
        await device.dispose();
        await subscription.cancel();
        await errorsSubscription.cancel();
        NativePlayer.test = false;
        await File(proof!).writeAsString(
          const JsonEncoder.withIndent('  ').convert({
            'scope': 'private real media_kit/MediaKitDevice/libmpv cold transport; no GUI/DB/API/model',
            'requested_position_ms': position,
            'requested_limit_ms': limit,
            'observations': observations,
            'adapter_trace': trace,
            'native_events': events,
            'native_errors': errors,
            'native_log': logs,
          }),
        );
      }
      final paused = observations
          .where((row) => row['phase'] == 'cold-paused')
          .last;
      final actual = double.tryParse(paused['time-pos'] as String);
      expect(actual, isNotNull);
      expect(
        (actual! * 1000 - position!).abs(),
        lessThan(200),
        reason: 'The native paused position must match the shared absolute seek, not the file opening position.',
      );
      final pausedAudio = double.tryParse(paused['audio-pts'] as String);
      expect(pausedAudio, isNotNull);
      expect(pausedAudio! * 1000, greaterThanOrEqualTo(position - 200));
      // A correctly restored 235-ms media tail may reach native EOF before the
      // final read; audio-pts may then be unavailable, never a made-up zero.
      for (final row in observations.where(
        (row) => row['phase'] != 'cold-paused',
      )) {
        final nativePosition = double.tryParse(row['time-pos'] as String);
        expect(nativePosition, isNotNull);
        expect(nativePosition! * 1000, greaterThanOrEqualTo(position - 200));
        final audioPts = double.tryParse(row['audio-pts'] as String);
        if (audioPts != null) {
          expect(audioPts * 1000, greaterThanOrEqualTo(position - 200));
        }
      }
    },
    skip:
        library == null ||
        source == null ||
        audio == null ||
        proof == null ||
        position == null ||
        limit == null,
  );
}
