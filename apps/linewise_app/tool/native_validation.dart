/// Runs inside the real Windows runner with its actual plugins and Rust DLL.
/// The grouping replay is an explicit offline fixture, never provider evidence.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

const base = String.fromEnvironment('LINEWISE_SMOKE_ROOT');
const repo = String.fromEnvironment('LINEWISE_REPO');
final report = <String, dynamic>{
  'platform': Platform.operatingSystem,
  'grouping_fixture': true,
  'errors': <String>[],
  'screenshots': <String>[],
  'pause_samples_ms': <int>[],
};

Future<void> frame() async {
  await Future<void>.delayed(const Duration(milliseconds: 180));
  WidgetsBinding.instance.scheduleFrame();
  await WidgetsBinding.instance.endOfFrame;
}

void require(bool condition, String message) {
  if (!condition) throw StateError(message);
}

/// Flutter's Windows Texture readback can wait indefinitely. Page evidence
/// explicitly masks only the Texture; the actual mpv frame is captured apart.
class _CaptureDevice implements PlaybackDevice {
  _CaptureDevice(this.native);
  final MediaKitDevice native;
  bool maskTexture = false;
  @override
  Future<void> apply(Map<String, dynamic> view) => native.apply(view);
  @override
  Widget buildVideo() => maskTexture
      ? const Center(child: Text('原生视频纹理已遮蔽；视频帧另存 native-video-frame.png'))
      : native.buildVideo();
  @override
  Future<void> dispose() => native.dispose();
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  if (base.isEmpty || repo.isEmpty) throw StateError('Set both smoke paths');
  final root = await Directory(base).create(recursive: true);
  final proof = File('${root.path}/native_validation.json');
  FlutterError.onError = (details) {
    (report['errors'] as List).add(details.exceptionAsString());
    FlutterError.presentError(details);
  };
  final watchdog = Timer(const Duration(minutes: 3), () {
    (report['errors'] as List).add('Native smoke watchdog expired');
    proof.writeAsStringSync(const JsonEncoder.withIndent('  ').convert(report));
    exit(2);
  });
  WorkspaceController? workspace;
  try {
    final script = File('${root.path}/seed.jsonl');
    await script.writeAsString(
      '${jsonEncode({
        'jsonrpc': '2.0',
        'id': 1,
        'method': 'process_subtitle',
        'params': {'idempotency_key': const Uuid().v7(), 'source': utf8.encode('1\n00:00:00,000 --> 00:00:00,400\nhello world\n\n2\n00:00:00,400 --> 00:00:00,800\ngood morning\n'), 'format': 'srt', 'language': 'en', 'media_duration_ms': 1000},
      })}\n',
    );
    final replay = File('${root.path}/groups.json');
    await replay.writeAsString('[{"groups":[[0],[1]]}]');
    final seeded = await Process.run(
      '$repo/target/debug/linewise-headless.exe',
      [
        '--db',
        '${root.path}/linewise.sqlite',
        '--script',
        script.path,
        '--replay',
        replay.path,
      ],
    );
    require(seeded.exitCode == 0, 'Fixture import: ${seeded.stderr}');
    final imported =
        jsonDecode((seeded.stdout as String).trim())['result'] as Map;
    final material = imported['material_id'] as String;
    report['material_id'] = material;
    await RustLib.init();
    final pauses = <int>[];
    late WorkspaceController controller;
    final device = MediaKitDevice(
      onPosition: (position) => controller.playbackIntent({
        'tick': {'position_ms': position},
      }),
      onPause: (clock, view) {
        if (clock != null && view['mode'] == 'intensive') {
          pauses.add(clock - 400);
        }
      },
    );
    final captureDevice = _CaptureDevice(device);
    controller = WorkspaceController(
      api: NativeWorkspaceApi(),
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
      device: captureDevice,
    );
    workspace = controller;
    await controller.start();
    require(controller.ready, 'Native database did not open');
    await controller.openCourse(material);
    require(
      controller.sentences.length == 2,
      'Native course projection missing',
    );
    controller.preferences = {
      'ffmpeg_path': r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffmpeg.exe',
      'ffprobe_path':
          r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffprobe.exe',
    };
    final nav = ShellNav();
    final capture = GlobalKey();
    runApp(
      MaterialApp(
        debugShowCheckedModeBanner: false,
        theme: ShellTheme.dark(),
        home: RepaintBoundary(
          key: capture,
          child: ShellPage(workspace: controller, nav: nav),
        ),
      ),
    );
    await frame();
    await controller.attachMedia(
      '$repo/crates/linewise-media/android/src/androidTest/assets/media-local-video.mp4',
    );
    report['after_attach_playback'] = controller.playback;
    require(
      controller.playback?['audio_path'] != null,
      'Real media attach failed: ${controller.notice}',
    );
    await controller.playbackIntent({
      'mode': {'mode': 'intensive'},
    });
    nav.selectRoot(ShellPageId.study);
    await frame();
    final first = controller.sentences.first['sentence_id'] as String;
    for (var trial = 0; trial < 8; trial++) {
      await controller.playbackIntent({
        'select': {'sentence_id': first},
      });
      await controller.playbackIntent({'play': <String, dynamic>{}});
      final timer = Stopwatch()..start();
      while (controller.playback?['playing'] == true &&
          timer.elapsedMilliseconds < 4000) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      require(
        controller.playback?['playing'] != true,
        'Player never paused at sentence end',
      );
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    report['pause_samples_ms'] = List<int>.of(pauses);
    require(pauses.length >= 8, 'Missing actual frozen audio-clock samples');
    require(
      pauses.every((delta) => delta <= 80 && delta >= -50),
      'Sentence pause exceeded 80ms: $pauses',
    );
    await controller.submit('a different answer', false);
    require(
      controller.score?['outcome'] == 'scored',
      'Native dictation did not score',
    );
    require(
      controller.reviews.isNotEmpty,
      'Native review queue was not persisted',
    );
    report['native_dictation_and_review'] = true;
    final decodedFrame = await device.captureVideoFrame().timeout(
      const Duration(seconds: 5),
    );
    require(
      decodedFrame != null && decodedFrame.length > 32,
      'Native decoded video frame unavailable',
    );
    await File('${root.path}/native-video-frame.png')
        .writeAsBytes(decodedFrame!, flush: true);
    report['native_video_frame'] = '${root.path}/native-video-frame.png';
    captureDevice.maskTexture = true;
    report['study_texture_masked'] = true;
    for (final page in ShellPageId.values) {
      nav.selectRoot(page);
      await frame();
      final boundary =
          capture.currentContext!.findRenderObject()! as RenderRepaintBoundary;
      final image = await boundary
          .toImage(pixelRatio: 1)
          .timeout(const Duration(seconds: 5));
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      final file = File('${root.path}/${page.name}.png');
      await file.writeAsBytes(bytes!.buffer.asUint8List(), flush: true);
      image.dispose();
      (report['screenshots'] as List).add(file.path);
    }
    for (final rating in ['again', 'hard', 'good', 'easy']) {
      await controller.rate(rating);
      require(controller.notice == '复习记录已保存。', 'Native rating failed: $rating');
    }
    report['native_rating_choices'] = ['again', 'hard', 'good', 'easy'];
    require(controller.pending.isEmpty, 'Completed requests remain in outbox');
    const secure = FlutterSecureStorage();
    final key = 'linewise_smoke_${const Uuid().v7()}';
    try {
      await secure.write(key: key, value: 'native-roundtrip');
      require(
        await secure.read(key: key) == 'native-roundtrip',
        'Secure storage roundtrip',
      );
      report['secure_storage_roundtrip'] = true;
      Future<Map<String, String>> loadSmokeSecrets() async {
        final value = await secure.read(key: key);
        return value == null
            ? {}
            : Map<String, String>.from(jsonDecode(value) as Map);
      }

      WorkspaceController settingsClient() => WorkspaceController(
        api: NativeWorkspaceApi(),
        root: root,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: const Uuid().v7,
        ),
        loadSecrets: loadSmokeSecrets,
        saveSecrets: (values) =>
            secure.write(key: key, value: jsonEncode(values)),
      );
      await secure.delete(key: key);
      final settings = settingsClient();
      try {
        await settings.start();
        await settings.saveSettings(
          {'profiles': <dynamic>[], 'routes': <String, dynamic>{}},
          {'smoke-credential': 'smoke-secret-value'},
          {...controller.preferences, 'smoke_setting': true},
        );
        require(
          settings.notice == '设置已保存在这台设备。',
          'Native settings save failed',
        );
        final persisted = await File('${root.path}/settings.json')
            .readAsString();
        require(
          !persisted.contains('smoke-secret-value'),
          'Credential leaked into ordinary settings',
        );
        require(
          (await loadSmokeSecrets())['smoke-credential'] ==
              'smoke-secret-value',
          'Settings secret missing',
        );
        final reopened = settingsClient();
        try {
          await reopened.start();
          require(
            reopened.ready && reopened.preferences['smoke_setting'] == true,
            'Settings restart failed',
          );
        } finally {
          reopened.dispose();
        }
        report['settings_restart_and_secret_separation'] = true;
      } finally {
        settings.dispose();
      }
    } finally {
      await secure.delete(key: key);
    }
    // Measure null-track invalidation while playing, not an already paused view.
    await controller.playbackIntent({
      'select': {'sentence_id': first},
    });
    await controller.playbackIntent({'play': <String, dynamic>{}});
    await Future<void>.delayed(const Duration(milliseconds: 100));
    await device.apply({'audio_path': null, 'playing': false});
    final frozen = await device.readAudioClockMs();
    await Future<void>.delayed(const Duration(milliseconds: 180));
    final later = await device.readAudioClockMs();
    require(
      frozen != null && later != null && (later - frozen).abs() <= 1,
      'Invalidated media kept playing: $frozen -> $later',
    );
    report['invalidated_audio_clock_delta_ms'] = later! - frozen!;
    await controller.reviewSentence(first, 'restore');
    final revision = controller.materialId;
    require(
      revision != null && revision != material,
      'Practiced review did not create a revision',
    );
    final oldCourse = await controller.api.query({
      'course': {'material_id': material},
    }) as Map;
    require(
      (oldCourse['sentences'] as List).length == 2,
      'Original practiced course was lost',
    );
    require(
      controller.library.any((entry) => entry['material_id'] == revision) &&
          controller.library.any((entry) => entry['material_id'] == material),
      'Revision library refresh missing',
    );
    await controller.attachMedia(null);
    require(
      controller.playback?['material_id'] == revision &&
          controller.playback?['audio_path'] != null,
      'Revision did not reuse raw media under its new ID',
    );
    report['practiced_revision'] = {
      'original_id': material,
      'revision_id': revision,
      'original_retained': true,
    };
    // The TXT entry must use the real Rust reading fallback, without a provider.
    final text = File('${root.path}/reading.txt');
    await text.writeAsString(
      'A local reading manuscript. No invented timeline.',
    );
    await controller.importSubtitle(text.path, 'en');
    require(
      controller.readingOnly,
      'TXT without alignment is not reading-only',
    );
    nav.selectRoot(ShellPageId.study);
    await frame();
    final readingImage =
        await (capture.currentContext!.findRenderObject()!
                as RenderRepaintBoundary)
            .toImage(pixelRatio: 1);
    final readingBytes = await readingImage.toByteData(
      format: ui.ImageByteFormat.png,
    );
    await File('${root.path}/reading.png')
        .writeAsBytes(readingBytes!.buffer.asUint8List());
    readingImage.dispose();
    report['reading_only_native'] = true;
    report['completed_at'] = DateTime.now().toUtc().toIso8601String();
  } catch (error, stack) {
    (report['errors'] as List).add('$error\n$stack');
  } finally {
    workspace?.dispose();
    watchdog.cancel();
    await proof.writeAsString(
      const JsonEncoder.withIndent('  ').convert(report),
      flush: true,
    );
    // Allow native handles to close before the real runner exits.
    await Future<void>.delayed(const Duration(milliseconds: 400));
    exit((report['errors'] as List).isEmpty ? 0 : 1);
  }
}
