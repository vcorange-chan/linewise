/// Independent engine_boundary_v2 probe. Never imported by product main.
/// Native pause/audio-pts evidence is separate from physical loopback evidence.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

const _root = String.fromEnvironment('LINEWISE_BOUNDARY_ROOT');
const _repo = String.fromEnvironment('LINEWISE_REPO');
const _ffmpeg = String.fromEnvironment('LINEWISE_FFMPEG');
const _ffprobe = String.fromEnvironment('LINEWISE_FFPROBE');
const _samplesPerPath = 30;
final _monotonic = Stopwatch()..start();

void _require(bool value, String message) {
  if (!value) throw StateError(message);
}

Future<void> _frame() async {
  WidgetsBinding.instance.scheduleFrame();
  await WidgetsBinding.instance.endOfFrame;
}

/// Rendering is needed for media_kit_video cold initialization. The polling is
/// probe UI only and never issues a native seek/play/pause command.
class _Viewport extends StatefulWidget {
  const _Viewport(this.device, this.label);
  final MediaKitDevice device;
  final String label;
  @override
  State<_Viewport> createState() => _ViewportState();
}

class _ViewportState extends State<_Viewport> {
  Timer? _frames;
  @override
  void initState() {
    super.initState();
    _frames = Timer.periodic(const Duration(milliseconds: 32), (_) {
      if (mounted) setState(() {});
    });
  }

  @override
  void dispose() {
    _frames?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    body: Column(
      children: [
        Text(widget.label),
        Expanded(child: widget.device.buildVideo()),
      ],
    ),
  );
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  _require(Platform.isWindows, 'This first probe targets actual Windows');
  _require(
    [_root, _repo, _ffmpeg, _ffprobe].every((value) => value.isNotEmpty),
    'Explicit workspace/repository/FFmpeg/FFprobe paths required',
  );
  final directory = Directory(_root);
  await directory.create(recursive: true);
  _require(
    !await File('${directory.path}/linewise.sqlite').exists(),
    'Use a fresh probe workspace; old evidence must not be overwritten',
  );
  final report = <String, dynamic>{
    'schema_version': 1,
    'metric_version': 'engine_boundary_v2',
    'clock_property': 'audio-pts',
    'native_ranges': true,
    'threshold_absolute_ms': 30,
    'required_measurable_samples_per_path': _samplesPerPath,
    'confirmation_source': 'tool_native_pause_read_after_broker_confirmation',
    'cold_definition': 'fresh player handle; first play after first media load',
    'hot_definition': 'same player handle and media; repeated shared rearm',
    'probe_viewport_refresh_ms': 32,
    'cold': <dynamic>[],
    'hot': <dynamic>[],
    'errors': <String>[],
    'physical_loopback': {'status': 'not_measured', 'hard_gate': false},
  };
  final proof = File('${directory.path}/engine_boundary_v2.json');
  Future<void> save() => proof.writeAsString(
    const JsonEncoder.withIndent('  ').convert(report),
    flush: true,
  );
  FlutterError.onError = (details) {
    (report['errors'] as List).add({
      'flutter_error': details.exceptionAsString(),
      'stack': '${details.stack}',
    });
    FlutterError.presentError(details);
  };
  final watchdog = Timer(const Duration(minutes: 10), () async {
    (report['errors'] as List).add('Probe watchdog expired');
    await save();
    exit(2);
  });
  HttpServer? fixture;
  WorkspaceController? prep;
  try {
    fixture = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    fixture.listen((request) async {
      await request.drain<void>();
      request.response.headers.contentType = ContentType.json;
      request.response.write(
        jsonEncode({
          'choices': [
            {
              'finish_reason': 'stop',
              'message': {
                'content': jsonEncode({
                  'groups': [
                    [0],
                  ],
                }),
              },
            },
          ],
        }),
      );
      await request.response.close();
    });
    await RustLib.init();
    prep = WorkspaceController(
      api: NativeWorkspaceApi(),
      root: directory,
      outbox: RequestOutbox(
        Directory('${directory.path}/outbox'),
        newId: const Uuid().v7,
      ),
    );
    await prep.start();
    _require(prep.ready, 'Probe workspace did not open');
    await prep.api.configure(
      {
        'profiles': [
          {
            'id': 'boundary-fixture',
            'endpoint': 'http://127.0.0.1:${fixture.port}/chat/completions',
            'model': 'explicit-boundary-fixture',
            'credential_ref': 'fixture-key',
            'timeout_ms': 5000,
          },
        ],
        'routes': {'group_fragments': 'boundary-fixture'},
      },
      {'fixture-key': 'synthetic-fixture-credential'},
    );
    final subtitle = await File('${directory.path}/boundary.srt').writeAsString(
      '1\n00:00:00,000 --> 00:00:00,400\nEngine boundary local fixture sentence.\n',
    );
    await prep.importSubtitle(subtitle.path, 'en');
    final materialId = prep.materialId;
    _require(
      materialId != null,
      'Boundary fixture import failed: ${prep.notice}',
    );
    prep.preferences = {'ffmpeg_path': _ffmpeg, 'ffprobe_path': _ffprobe};
    await prep.attachMedia(
      '$_repo/apps/linewise_app/tool/fixtures/video-clock.mp4',
    );
    _require(
      prep.playback?['audio_path'] != null,
      'Probe media was not attached',
    );
    await prep.flushPlaybackProgress();
    prep.dispose();
    prep = null;

    Future<void> path(String temperature, int count) async {
      late WorkspaceController controller;
      late MediaKitDevice device;
      Map<String, dynamic>? active;
      device = MediaKitDevice(
        nativeRanges: true,
        onEvent: (event) async {
          if (active != null) {
            active['causal_device_event'] = {
              'material_id': event.binding.materialId,
              'issued_generation': event.binding.generation,
              ...event.intent,
            };
          }
          await controller.playbackEvent(event);
        },
        onInvalidate: () => controller.invalidateDevicePlayback(),
        onError: (error) {
          if (active != null) {
            active['native_error'] = '$error';
          }
        },
        onPause: (ignoredPreReadClock, pausedView) async {
          final sample = active;
          if (sample == null || sample.containsKey('snapshot')) return;
          final confirmationStarted = _monotonic.elapsedMicroseconds;
          final pause = await device.readPlaybackProperty('pause');
          final confirmedAt = DateTime.now().toUtc();
          final confirmedMonotonic = _monotonic.elapsedMicroseconds;
          final readStarted = _monotonic.elapsedMicroseconds;
          final rawPts = await device.readPlaybackProperty('audio-pts');
          final readCompleted = _monotonic.elapsedMicroseconds;
          final seconds = double.tryParse(rawPts ?? '');
          final pts = seconds != null && seconds.isFinite && seconds >= 0
              ? seconds * 1000
              : null;
          final target = sample['target_ms'] as int?;
          sample['snapshot'] = {
            'pause': pause,
            'pause_confirmed_at_utc': confirmedAt.toIso8601String(),
            'confirmation_read_started_monotonic_us': confirmationStarted,
            'confirmation_returned_monotonic_us': confirmedMonotonic,
            'audio_pts_read_started_monotonic_us': readStarted,
            'audio_pts_read_completed_monotonic_us': readCompleted,
            'confirmation_to_read_delay_us': readStarted - confirmedMonotonic,
            'audio_pts_read_elapsed_us': readCompleted - readStarted,
            'clock_property': 'audio-pts',
            'raw_audio_pts_seconds': rawPts,
            'audio_pts_ms': pts,
            'target_ms': target,
            'absolute_error_ms': pts == null || target == null
                ? null
                : (pts - target).abs(),
            'paused_generation': pausedView['generation'],
            'material_id': pausedView['material_id'],
          };
          final diagnostics = <Map<String, dynamic>>[];
          for (final delay in [300, 180]) {
            await Future<void>.delayed(Duration(milliseconds: delay));
            diagnostics.add({
              'elapsed_since_confirmation_us':
                  _monotonic.elapsedMicroseconds - confirmedMonotonic,
              'raw_audio_pts_seconds': await device.readPlaybackProperty(
                'audio-pts',
              ),
            });
          }
          sample['later_clock_diagnostics'] = diagnostics;
        },
      );
      controller = WorkspaceController(
        api: NativeWorkspaceApi(),
        root: directory,
        outbox: RequestOutbox(
          Directory('${directory.path}/outbox'),
          newId: const Uuid().v7,
        ),
        onPlayback: device.apply,
      );
      runApp(MaterialApp(home: _Viewport(device, '$temperature probe')));
      await _frame();
      try {
        await controller.start();
        _require(controller.ready, 'Measurement controller did not open');
        await controller.openCourse(materialId!);
        await controller.playbackIntent({
          'mode': {'mode': 'intensive'},
        });
        final first = controller.sentences.first['sentence_id'];
        for (var trial = 0; trial < count; trial++) {
          final sample = <String, dynamic>{
            'temperature': temperature,
            'trial': (report[temperature] as List).length + 1,
          };
          (report[temperature] as List).add(sample);
          try {
            await controller.playbackIntent({
              'select': {'sentence_id': first},
            });
            active = sample;
            await controller.playbackIntent({'play': <String, dynamic>{}});
            sample['target_ms'] = controller.playback?['play_until_ms'];
            sample['issued_generation'] = controller.playback?['generation'];
            sample['material_id'] = controller.materialId;
            final waiting = Stopwatch()..start();
            while (controller.playback?['playing'] == true &&
                waiting.elapsedMilliseconds < 6000) {
              await Future<void>.delayed(const Duration(milliseconds: 5));
            }
            _require(
              controller.playback?['playing'] == false,
              'Shared native-range playback did not pause',
            );
            await device.flushCommands();
            final snapshot = sample['snapshot'] as Map?;
            final causal = sample['causal_device_event'] as Map?;
            final error = snapshot?['absolute_error_ms'] as num?;
            final sameOrigin =
                causal?['material_id'] == sample['material_id'] &&
                causal?['issued_generation'] == sample['issued_generation'];
            sample['measurable'] =
                snapshot?['pause'] == 'yes' &&
                error != null &&
                sameOrigin &&
                snapshot?['target_ms'] == sample['target_ms'];
            sample['passed'] = sample['measurable'] == true && error! <= 30;
            if (sample['measurable'] != true) {
              sample['unmeasurable_reason'] =
                  'Missing pause/audio-pts or same-generation target evidence';
            }
          } catch (error, stack) {
            sample['measurable'] = false;
            sample['passed'] = false;
            sample['error'] = '$error';
            sample['stack'] = '$stack';
          } finally {
            active = null;
            await save();
          }
          stdout.writeln(
            'BOUNDARY_SAMPLE|$temperature|${sample['trial']}|'
            'measurable=${sample['measurable']}|passed=${sample['passed']}',
          );
        }
      } finally {
        active = null;
        await controller.flushPlaybackProgress();
        controller.dispose();
        runApp(const SizedBox.shrink());
        await _frame();
        await device.dispose();
      }
    }

    for (var sample = 0; sample < _samplesPerPath; sample++) {
      await path('cold', 1);
    }
    await path('hot', _samplesPerPath);
    final summaries = <String, dynamic>{};
    for (final name in ['cold', 'hot']) {
      final attempts = report[name] as List;
      final measured = attempts.where((value) => value['measurable'] == true);
      final errors = measured
          .map(
            (value) =>
                (value['snapshot']['absolute_error_ms'] as num).toDouble(),
          )
          .toList();
      summaries[name] = {
        'attempted': attempts.length,
        'measurable': errors.length,
        'unmeasurable': attempts.length - errors.length,
        'maximum_absolute_error_ms': errors.isEmpty
            ? null
            : errors.reduce((a, b) => a > b ? a : b),
        'passed':
            errors.length >= _samplesPerPath &&
            errors.every((value) => value <= 30) &&
            attempts.every((value) => value['passed'] == true),
      };
    }
    report['summary'] = summaries;
    report['engine_boundary_passed'] = summaries.values.every(
      (value) => value['passed'] == true,
    );
    report['completed_at'] = DateTime.now().toUtc().toIso8601String();
  } catch (error, stack) {
    (report['errors'] as List).add({'error': '$error', 'stack': '$stack'});
  } finally {
    prep?.dispose();
    await fixture?.close(force: true);
    try {
      await native.closeSession();
    } catch (error) {
      (report['errors'] as List).add({'close_session_error': '$error'});
    }
    watchdog.cancel();
    await save();
  }
  exit(
    report['engine_boundary_passed'] == true &&
            (report['errors'] as List).isEmpty
        ? 0
        : 1,
  );
}
