import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:media_kit/media_kit.dart';
import 'package:linewise_app/src/workspace/platform.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final library = Platform.environment['LINEWISE_FAILURE_MPV'];
  final proof = Platform.environment['LINEWISE_FAILURE_PROOF'];
  for (final variant in ['missing', 'corrupt']) {
    test(
      'real native $variant input still reports terminal playback failure',
      () async {
        MediaKit.ensureInitialized(libmpv: library!);
        NativePlayer.test =
            true; // Dependency's null audio/video sinks: no GUI/audio.
        final root = await Directory(proof!).create(recursive: true);
        final run = await root.createTemp('$variant-');
        final file = File('${run.path}/input.wav');
        if (variant == 'corrupt') {
          await file.writeAsBytes(
            utf8.encode('declared corrupt synthetic input'),
          );
        }
        final errors = <String>[];
        final logs = <String>[];
        final failed = Completer<void>();
        var diagnostics = 0;
        final native = NativePlayer(
          configuration: const PlayerConfiguration(
            vo: 'null',
            logLevel: MPVLogLevel.debug,
          ),
        );
        final player = Player(platformPlayer: native);
        final device = MediaKitDevice.withPlayer(
          player,
          observeNativeErrors: true,
          onEvent: (_) async {},
          onNativeLog: logs.add,
          onDiagnostic: () => diagnostics++,
          onError: (error) {
            errors.add('$error');
            if (!failed.isCompleted) failed.complete();
          },
        );
        final rawLog = player.stream.log.listen((log) => logs.add('$log'));
        final evidence = <String, Object?>{
          'variant': variant,
          'file': file.path,
        };
        try {
          await device.apply({
            'material_id': 'native-negative',
            'sentence_id': 'one',
            'generation': 1,
            'source_path': file.path,
            'audio_path': file.path,
            'playing': false,
            'position_ms': 0,
            'seek_ms': null,
            'play_until_ms': 1000,
            'rate': 1.0,
          });
          await failed.future.timeout(const Duration(seconds: 5));
          expect(errors, isNotEmpty);
          evidence['test_assertions_passed'] = true;
        } finally {
          evidence.addAll({
            'errors': errors,
            'diagnostic_notifications': diagnostics,
            'idle': await native.getProperty('idle-active'),
            'eof': await native.getProperty('eof-reached'),
            'path': await native.getProperty('path'),
            'logs': logs,
          });
          await rawLog.cancel();
          await device.dispose();
          evidence['actual_native_dispose_completed'] = true;
          await File('${run.path}/result.json').writeAsString(
            const JsonEncoder.withIndent('  ').convert(evidence),
            flush: true,
          );
        }
      },
      skip: library == null || proof == null,
      timeout: const Timeout(Duration(seconds: 30)),
    );
  }
}
