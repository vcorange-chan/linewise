import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:media_kit/media_kit.dart';
import 'package:linewise_app/src/workspace/platform.dart';

/// Real media_kit methods and real libmpv. Overrides record calls only; they
/// neither substitute native responses nor wait for seek/track readiness.
class _TracedNative extends NativePlayer {
  _TracedNative(this.calls)
    : super(
        configuration: const PlayerConfiguration(
          vo: 'null',
          logLevel: MPVLogLevel.error,
        ),
      );
  final List<Map<String, dynamic>> calls;

  @override
  Future<void> open(
    Playable playable, {
    bool play = true,
    bool synchronized = true,
  }) {
    calls.add({'call': 'open', 'play': play});
    return super.open(playable, play: play, synchronized: synchronized);
  }

  @override
  Future<void> setAudioTrack(AudioTrack track, {bool synchronized = true}) {
    calls.add({'call': 'audio-track', 'id': track.id});
    return super.setAudioTrack(track, synchronized: synchronized);
  }

  @override
  Future<void> seek(Duration duration, {bool synchronized = true}) {
    calls.add({'call': 'seek', 'position_ms': duration.inMilliseconds});
    return super.seek(duration, synchronized: synchronized);
  }

  @override
  Future<void> pause({bool synchronized = true}) {
    calls.add({'call': 'pause'});
    return super.pause(synchronized: synchronized);
  }

  @override
  Future<void> play({bool synchronized = true}) {
    calls.add({
      'call': 'play',
      'cached_completed': state.completed,
      'cached_position_ms': state.position.inMilliseconds,
    });
    return super.play(synchronized: synchronized);
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final library = Platform.environment['LINEWISE_PLAYBACK_MPV'];
  final source = Platform.environment['LINEWISE_PLAYBACK_WAV'];
  final video = Platform.environment['LINEWISE_PLAYBACK_VIDEO'];
  final proofRoot = Platform.environment['LINEWISE_PLAYBACK_PROOF'];
  for (final variant in [
    'external_wav',
    'source_equals_raw',
    'video_source',
    'same_clean_stream',
  ]) {
    final sourceEqualsRaw = variant == 'source_equals_raw';
    final videoSource = variant == 'video_source';
    final sameCleanStream = variant == 'same_clean_stream';
    test(
      'real media_kit mode switches preserve requested audio and shared position ($variant)',
      () async {
        final output = await Directory(proofRoot!).create(recursive: true);
        final run = await output.createTemp('actual-');
        final raw = sourceEqualsRaw
            ? File(source!)
            : await File(source!).copy('${run.path}/raw.wav');
        final clean = await File(source).copy('${run.path}/clean.wav');
        final mediaSource = sameCleanStream
            ? clean.path
            : videoSource
            ? video!
            : source;
        final calls = <Map<String, dynamic>>[];
        final snapshots = <Map<String, dynamic>>[];
        final errors = <String>[];
        final projections = <Map<String, dynamic>>[];
        final nativeEvents = <Map<String, dynamic>>[];
        final adapterTrace = <String>[];
        final firstEnded = Completer<void>();
        MediaKit.ensureInitialized(libmpv: library!);
        // The dependency's existing test switch sets only null audio/video sinks.
        NativePlayer.test = true;
        final native = _TracedNative(calls);
        final player = Player(platformPlayer: native);
        final subscription = player.stream.error.listen(errors.add);
        final device = MediaKitDevice.withPlayer(
          player,
          observeCompleted: true,
          onTrace: adapterTrace.add,
          onEvent: (event) async {
            nativeEvents.add(event.intent);
            if (event.ended && !firstEnded.isCompleted) firstEnded.complete();
          },
        );
        Map<String, dynamic> view(
          int generation,
          String mode,
          bool playing,
          int position, {
          int? seek,
        }) => {
          'material_id': 'native-mode-diagnostic',
          'sentence_id': 'sentence-2',
          'sentence_index': 1,
          'start_ms': 4851,
          'end_ms': 12421,
          'generation': generation,
          'mode': mode,
          'pending_mode': null,
          'audio_track': sameCleanStream || mode == 'intensive'
              ? 'clean'
              : 'raw',
          'audio_path': sameCleanStream || mode == 'intensive'
              ? clean.path
              : raw.path,
          'source_path': sameCleanStream ? null : mediaSource,
          'play_until_ms': mode == 'intensive' ? 12421 : 20160,
          'position_ms': position,
          'seek_ms': seek,
          'playing': playing,
          'rate': 1.0,
        };
        Future<void> apply(
          String label,
          Map<String, dynamic> projection,
        ) async {
          projections.add({'label': label, 'view': projection});
          await device.apply(projection);
        }

        Future<void> observe(
          String phase,
          String requestedAudio, {
          double lower = 4.851,
          double upper = 12.421,
        }) async {
          for (final wait in [0, 10, 50, 200]) {
            await Future<void>.delayed(Duration(milliseconds: wait));
            snapshots.add({
              'phase': phase,
              'observation_delay_ms': wait,
              'cached_completed': player.state.completed,
              'cached_position_ms': player.state.position.inMilliseconds,
              for (final property in [
                'time-pos',
                'audio-pts',
                'pause',
                'eof-reached',
                'seeking',
                'aid',
                'end',
                'current-tracks/audio/external-filename',
              ])
                property: await native.getProperty(property),
            });
          }
          final last = snapshots.last;
          final position = double.parse(last['time-pos'] as String);
          expect(last['seeking'], 'no');
          // Coarse material membership only; never a precision or hearing claim.
          expect(position, allOf(greaterThanOrEqualTo(lower), lessThan(upper)));
          expect(
            last['current-tracks/audio/external-filename'],
            Uri.file(requestedAudio).toString(),
            reason: 'Correct position alone cannot prove the requested file owns playback.',
          );
        }

        try {
          await native.setProperty('ao', 'null');
          await native.setProperty('vo', 'null');
          if (sourceEqualsRaw) {
            await apply(
              'initial source/raw before clean',
              view(0, 'continuous', false, 0, seek: 0),
            );
          }
          final firstCompleted = player.stream.completed.firstWhere(
            (value) => value,
          );
          final firstSentence = {
            ...view(1, 'intensive', true, 0, seek: 0),
            'sentence_id': 'sentence-1',
            'sentence_index': 0,
            'start_ms': 0,
            'end_ms': 4761,
            'play_until_ms': 4761,
          };
          await apply(
            'sentence 1 from zero to natural native EOF',
            firstSentence,
          );
          await firstCompleted.timeout(const Duration(seconds: 15));
          snapshots.add({
            'phase': 'sentence 1 natural EOF before Select',
            'cached_completed': player.state.completed,
            for (final property in [
              'time-pos',
              'audio-pts',
              'pause',
              'eof-reached',
              'seeking',
              'aid',
              'end',
            ])
              property: await native.getProperty(property),
          });
          expect(player.state.completed, isTrue);
          expect(await native.getProperty('eof-reached'), 'yes');
          // The actual completed stream invokes the same observer as the app.
          await firstEnded.future.timeout(const Duration(seconds: 5));
          expect(nativeEvents, hasLength(1));
          await apply('shared intensive Ended acknowledgment', {
            ...firstSentence,
            'generation': 2,
            'position_ms': 4761,
            'seek_ms': null,
            'playing': false,
          });
          await apply(
            'Select sentence 2 after natural EOF',
            view(3, 'intensive', false, 4851, seek: 4851),
          );
          await apply(
            'Play sentence 2 after natural EOF',
            view(4, 'intensive', true, 4851),
          );
          await observe('first Select sentence 2 after EOF', clean.path);
          final paused =
              (double.parse(await native.getProperty('time-pos')) * 1000)
                  .round();
          await apply('pause sentence 2', view(5, 'intensive', false, paused));
          await apply(
            'mode continuous keeps shared position',
            view(6, 'continuous', false, paused),
          );
          await apply(
            'explicit Play continuous',
            view(7, 'continuous', true, paused),
          );
          await observe(
            'switch continuous',
            sameCleanStream ? clean.path : raw.path,
          );
          final secondPause =
              (double.parse(await native.getProperty('time-pos')) * 1000)
                  .round();
          await apply(
            'pause continuous',
            view(8, 'continuous', false, secondPause),
          );
          await apply(
            'mode intensive keeps position',
            view(9, 'intensive', false, secondPause),
          );
          if (!sameCleanStream) {
            await apply(
              'explicit Select sentence 2',
              view(10, 'intensive', false, 4851, seek: 4851),
            );
          }
          await apply(
            sameCleanStream
                ? 'explicit Play intensive without another Select'
                : 'explicit Play selected sentence 2',
            view(11, 'intensive', true, sameCleanStream ? secondPause : 4851),
          );
          await observe('select intensive sentence 2', clean.path);
          if (sameCleanStream) {
            final position =
                (double.parse(await native.getProperty('time-pos')) * 1000)
                    .round();
            await apply(
              'shared current Clock',
              view(11, 'intensive', true, position),
            );
            final transportCalls = calls.length;
            await apply(
              'playing Mode continuous, same stream',
              view(12, 'continuous', true, position),
            );
            await apply(
              'playing Mode intensive, same stream',
              view(13, 'intensive', true, position),
            );
            expect(
              calls.sublist(transportCalls),
              isEmpty,
              reason: 'Only the native end option changes; transport is uninterrupted.',
            );
            expect(await native.getProperty('pause'), 'no');
            final completed = player.stream.completed.firstWhere(
              (value) => value,
            );
            await completed.timeout(const Duration(seconds: 15));
            await apply(
              'intensive Ended at B',
              view(14, 'intensive', false, 12421),
            );
            await apply(
              'paused Mode continuous preserves B',
              view(15, 'continuous', false, 12421),
            );
            expect(await native.getProperty('pause'), 'yes');
            await apply(
              'explicit continuous Play resumes B, not A',
              view(16, 'continuous', true, 12421, seek: 12421),
            );
            await observe(
              'continuous resumes after intensive EOF',
              clean.path,
              lower: 12.421,
              upper: 20.160,
            );
            expect(calls.where((row) => row['call'] == 'open'), hasLength(1));
            expect(
              calls.where((row) => row['call'] == 'audio-track'),
              hasLength(1),
            );
          }
          expect(errors, isEmpty);
        } finally {
          try {
            await device.dispose();
          } finally {
            await subscription.cancel();
            NativePlayer.test = false;
            await File('${run.path}/probe.json').writeAsString(
              const JsonEncoder.withIndent('  ').convert({
                'scope':
                    'real media_kit plus OMP adapter with silent native sinks',
                'library': library,
                'source': mediaSource,
                'audio_fixture': source,
                'variant': variant,
                'actual_app_or_device': false,
                'source_equals_raw': sourceEqualsRaw,
                'same_clean_stream': sameCleanStream,
                'shared_projections':
                    'Explicit transport fixtures, not a Rust policy run',
                'audio_output': 'null',
                'video_controller_attached': false,
                'projections': projections,
                'calls': calls,
                'snapshots': snapshots,
                'native_events': nativeEvents,
                'adapter_trace': adapterTrace,
                'native_errors': errors,
              }),
            );
            // ignore: avoid_print
            print('NATIVE_MODE_PROOF|${run.path}');
          }
        }
      },
      skip:
          library == null ||
              source == null ||
              proofRoot == null ||
              videoSource && video == null
          ? 'Set explicit libmpv, natural WAV and proof directory for native mode diagnosis'
          : false,
      timeout: const Timeout(Duration(seconds: 60)),
    );
  }
}
