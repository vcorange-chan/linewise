/// Runs inside the real platform runner with its actual plugins and Rust.
/// The loopback grouping route is a fixture, never external-provider evidence.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:uuid/uuid.dart';
import 'package:path_provider/path_provider.dart';

import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

const base = String.fromEnvironment('LINEWISE_SMOKE_ROOT');
const repo = String.fromEnvironment('LINEWISE_REPO');
const mediaPath = String.fromEnvironment('LINEWISE_SMOKE_MEDIA');
const nativeRanges = bool.fromEnvironment('LINEWISE_NATIVE_RANGES');
final report = <String, dynamic>{
  'platform': Platform.operatingSystem,
  'grouping_fixture': true,
  'errors': <String>[],
  'screenshots': <String>[],
  'pause_samples_ms': <int>[],
  'clock_property': 'audio-pts',
  'pause_settle_wait_ms': 480,
  'pause_metric_version': 'legacy_terminal_audio_pts_v1',
  'playback_nfr': {
    'metric_version': 'engine_boundary_v2',
    'status': 'not_measured',
    'reason': 'Independent native-range cold/hot N>=30 probe is required',
  },
};

Future<void> frame() async {
  await Future<void>.delayed(const Duration(milliseconds: 180));
  WidgetsBinding.instance.scheduleFrame();
  await WidgetsBinding.instance.endOfFrame;
}

void require(bool condition, String message) {
  if (!condition) throw StateError(message);
}

Future<void> invokeActualButton(GlobalKey capture, Key key) async {
  Element? findCurrent() {
    Element? result;
    void visit(Element element) {
      if (element.widget is ButtonStyleButton && element.widget.key == key) {
        result = element;
      }
      element.visitChildren(visit);
    }

    final context = capture.currentContext;
    if (context == null || !context.mounted) return null;
    visit(context as Element);
    return result;
  }

  final target = findCurrent();
  require(target != null, 'Actual widget button missing: $key');
  await Scrollable.ensureVisible(target!, duration: Duration.zero);
  await frame();
  // Progress, EOF and navigation may replace the subtree while scrolling or
  // waiting for a frame. Never retain an Element across that async boundary.
  final current = findCurrent();
  require(current != null, 'Actual widget button disappeared: $key');
  final button = current!.widget as ButtonStyleButton;
  require(button.onPressed != null, 'Actual widget button is disabled: $key');
  button.onPressed!();
}

Future<void> waitIdle(WorkspaceController controller) async {
  final waiting = Stopwatch()..start();
  while (controller.busy && waiting.elapsedMilliseconds < 5000) {
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
  require(!controller.busy, 'Client action did not complete');
}

/// Uses the actual Rust HTTP adapter, durable audit and real progress buttons.
/// The UI never decides whether a dispatch is safe to retry.
Future<void> verifyQueueResume({
  required WorkspaceController workspace,
  required ShellNav nav,
  required GlobalKey capture,
  required Directory proofRoot,
  required Map originalConfig,
  required Map<String, dynamic> proof,
}) async {
  HttpServer? server;
  Completer<void>? responseGate;
  Completer<void>? requestEntered;
  var requests = 0;
  var ambiguousResponse = false;
  final transitions = <Map<String, dynamic>>[];
  proof['transitions'] = transitions;
  final received = <Map<String, dynamic>>[];
  proof['received_http_requests'] = received;

  Future<Map> state(String id, String? expected, {String? failureKind}) async {
    final clock = Stopwatch()..start();
    String? last;
    while (clock.elapsedMilliseconds < 10000) {
      final value = await workspace.api.query({
        'queue_get': {'request_id': id},
      }) as Map;
      final observed = '${value['state']}:${value['revision']}';
      if (last != observed) {
        transitions.add({
          'request_id': id,
          'state': value['state'],
          'revision': value['revision'],
          'generation': value['generation'],
          'failure': value['failure'],
          'allowed_actions': value['allowed_actions'],
        });
        last = observed;
      }
      final stopped = const [
        'awaiting_retry',
        'needs_manual',
        'interrupted',
      ].contains(value['state']);
      if ((expected == null ? stopped : value['state'] == expected) &&
          (failureKind == null || value['failure']?['kind'] == failureKind)) {
        return value;
      }
      await Future<void>.delayed(const Duration(milliseconds: 20));
    }
    throw StateError('Original queue task did not reach $expected: $id');
  }

  Future<void> screenshot(String name, String focusId) async {
    nav.selectRoot(ShellPageId.progress);
    await workspace.refreshProcessing();
    await frame();
    Element? target;
    void find(Element element) {
      if (element.widget.key == ValueKey('processing-$focusId')) {
        target = element;
      }
      element.visitChildren(find);
    }

    find(capture.currentContext! as Element);
    require(target != null, 'Progress task card is missing: $focusId');
    await Scrollable.ensureVisible(target!, duration: Duration.zero);
    await frame();
    final image =
        await (capture.currentContext!.findRenderObject()!
                as RenderRepaintBoundary)
            .toImage(pixelRatio: 1);
    try {
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      await File('${proofRoot.path}/$name.png')
          .writeAsBytes(bytes!.buffer.asUint8List(), flush: true);
    } finally {
      image.dispose();
    }
  }

  Future<String> enqueue(String name) async {
    final file = await File('${workspace.root.path}/$name.srt').writeAsString(
      '1\n00:00:00,000 --> 00:00:00,400\n$name first unique local sentence\n\n'
      '2\n00:00:00,400 --> 00:00:00,800\n$name second unique local sentence\n',
    );
    final oldId = workspace.lastSubmittedJobId;
    await workspace.importSubtitle(file.path, 'en');
    final id = workspace.lastSubmittedJobId;
    require(
      id != null && id != oldId,
      'Queue admission did not retain a new ID',
    );
    return id!;
  }

  try {
    final reservation = await ServerSocket.bind(
      InternetAddress.loopbackIPv4,
      0,
    );
    final port = reservation.port;
    await reservation.close();
    final config = Map<String, dynamic>.from(
      jsonDecode(jsonEncode(originalConfig)) as Map,
    );
    for (final profile in config['profiles'] as List) {
      profile['endpoint'] = 'http://127.0.0.1:$port/chat/completions';
      profile['timeout_ms'] = 3000;
    }
    await workspace.api.configure(config, {
      'fixture-key': 'synthetic-fixture-credential',
    });
    final positive = <String, dynamic>{
      'configuration_changes_after_admission': 0,
    };
    proof['not_sent'] = positive;
    final id = await enqueue('resume-before-send');
    positive['request_id'] = id;
    final failed = await state(id, 'awaiting_retry');
    positive['failure'] = failed;
    require(
      failed['failure']['kind'] == 'retryable' &&
          failed['failure']['code'] == 'provider_not_sent' &&
          (failed['allowed_actions'] as List).contains('resume'),
      'Connection refusal was not proven retryable by Rust: $failed',
    );
    positive['http_requests_before_resume'] = requests;
    await screenshot('queue-not-sent', id);

    server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
    server.listen((request) async {
      try {
        final envelope =
            jsonDecode(await utf8.decoder.bind(request).join()) as Map;
        final input = jsonDecode(
          (envelope['messages'] as List).last['content'] as String,
        ) as Map;
        require(
          input['operation'] == 'group_fragments',
          'Unexpected HTTP call',
        );
        requests++;
        received.add({
          'ordinal': requests,
          'received_at': DateTime.now().toUtc().toIso8601String(),
          'operation': input['operation'],
          'fixture_response_status': ambiguousResponse ? 503 : 200,
          'phase': ambiguousResponse ? 'unknown_dispatch' : 'not_sent_recovery',
        });
        if (ambiguousResponse) {
          request.response.statusCode = HttpStatus.serviceUnavailable;
          request.response.write('Explicit received-request gateway fixture');
        } else {
          requestEntered?.complete();
          await responseGate?.future;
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
                        [1],
                      ],
                    }),
                  },
                },
              ],
            }),
          );
        }
        await request.response.close();
      } catch (error, stack) {
        (report['errors'] as List).add('Resume fixture: $error\n$stack');
        await request.response.close();
      }
    });
    responseGate = Completer<void>();
    requestEntered = Completer<void>();
    await invokeActualButton(capture, ValueKey('resume-job-$id'));
    positive['actual_resume_button'] = true;
    await requestEntered.future.timeout(const Duration(seconds: 5));
    positive['running'] = await state(id, 'active');
    await screenshot('queue-resuming', id);
    responseGate.complete();
    responseGate = null;
    requestEntered = null;
    final completed = await state(id, 'completed');
    positive['completed'] = completed;
    positive['http_requests_after_completion'] = requests;
    require(
      completed['request_id'] == id && requests == 1,
      'Original NotSent task did not complete with exactly one received request',
    );
    await screenshot('queue-resumed', id);
    await invokeActualButton(capture, ValueKey('open-job-$id'));
    await waitIdle(workspace);
    require(
      workspace.materialId == completed['result']['material_id'] &&
          workspace.sentences.length == 2,
      'Resumed result button did not open the saved course',
    );
    positive['actual_open_result_button'] = true;
    positive['passed'] = true;
  } catch (error, stack) {
    (report['errors'] as List).add('NotSent resume scenario: $error\n$stack');
    proof['not_sent_passed'] = false;
  } finally {
    if (responseGate != null && !responseGate.isCompleted) {
      responseGate.complete();
    }
    responseGate = null;
    requestEntered = null;
  }

  try {
    require(server != null, 'Ambiguous fixture prerequisites not available');
    ambiguousResponse = true;
    final callsBefore = requests;
    final negative = <String, dynamic>{};
    proof['ambiguous'] = negative;
    final id = await enqueue('resume-unknown-result');
    negative['request_id'] = id;
    final failed = await state(id, null, failureKind: 'ambiguous');
    negative['failure'] = failed;
    require(
      failed['state'] == 'needs_manual' &&
          failed['failure']['kind'] == 'ambiguous' &&
          failed['failure']['code'] == 'dispatch_ambiguous' &&
          requests - callsBefore == 1,
      'Received 503 did not retain the unknown dispatch: $failed',
    );
    await screenshot('queue-ambiguous', id);
    ambiguousResponse = false;
    // A now healthy server does not authorize a second dispatch. The actual
    // button requests reconciliation of the same task; App audit owns retry.
    require(
      (failed['allowed_actions'] as List).contains('resume'),
      'Rust did not expose original-task reconciliation for this fixture',
    );
    await invokeActualButton(capture, ValueKey('resume-job-$id'));
    negative['actual_resume_button'] = true;
    final actionClock = Stopwatch()..start();
    while (workspace.queueActionsInFlight.contains(id) &&
        actionClock.elapsedMilliseconds < 5000) {
      await Future<void>.delayed(const Duration(milliseconds: 10));
    }
    require(
      !workspace.queueActionsInFlight.contains(id),
      'Original ambiguous task reconciliation was not acknowledged',
    );
    final retained = await state(id, null, failureKind: 'ambiguous');
    await Future<void>.delayed(const Duration(milliseconds: 300));
    negative['after_resume'] = retained;
    negative['http_requests_for_original_task'] = requests - callsBefore;
    require(
      retained['request_id'] == id &&
          retained['state'] == 'needs_manual' &&
          retained['revision'] > failed['revision'] &&
          retained['failure']['kind'] == 'ambiguous' &&
          requests - callsBefore == 1,
      'Unknown original dispatch was re-sent or silently replaced: $retained',
    );
    await screenshot('queue-ambiguous-retained', id);
    negative['passed'] = true;
  } catch (error, stack) {
    (report['errors'] as List).add('Ambiguous resume scenario: $error\n$stack');
    proof['ambiguous_passed'] = false;
  } finally {
    await server?.close(force: true);
  }
}

/// Tool-only transport observation. A post-commit error must retain its UUID;
/// observing it never retries, edits, or acknowledges the original request.
Future<T> _observeWrite<T>(
  String phase,
  PendingWrite request,
  Future<T> Function() action,
) async {
  final events =
      report.putIfAbsent('write_transport_events', () => <dynamic>[]) as List;
  final event = <String, dynamic>{
    'phase': phase,
    'request_id': request.id,
    'route': request.route,
    'started_at': DateTime.now().toUtc().toIso8601String(),
  };
  events.add(event);
  try {
    final result = await action();
    event['outcome'] = 'returned';
    if (result is Map && result['material_id'] is String) {
      event['material_id'] = result['material_id'];
    }
    return result;
  } catch (error, stack) {
    event['outcome'] = 'error';
    event['error'] = '$error';
    event['stack'] = '$stack';
    rethrow;
  } finally {
    event['finished_at'] = DateTime.now().toUtc().toIso8601String();
  }
}

class _ObservedApi extends NativeWorkspaceApi {
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    final playback = command['playback'];
    final modeCommand =
        playback is Map &&
        playback['intent'] is Map &&
        (playback['intent'] as Map).containsKey('mode');
    final result = await super.query(command);
    if (modeCommand) {
      final events = report.putIfAbsent(
        'mode_command_responses',
        () => <dynamic>[],
      ) as List;
      events.add({
        'command': command,
        'response': result,
        'received_at': DateTime.now().toUtc().toIso8601String(),
      });
    }
    return result;
  }

  @override
  Future<dynamic> write(PendingWrite request) =>
      _observeWrite('api_write', request, () => super.write(request));
}

class _ObservedOutbox extends RequestOutbox {
  _ObservedOutbox(super.directory, {required super.newId});

  @override
  Future<void> finish(PendingWrite request, {dynamic result}) => _observeWrite(
    'outbox_finish',
    request,
    () => super.finish(request, result: result),
  );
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
  if (Platform.isWindows && (base.isEmpty || repo.isEmpty)) {
    throw StateError('Set both smoke paths');
  }
  final root = await Directory(
    base.isNotEmpty
        ? base
        : '${(await getApplicationSupportDirectory()).path}/native-proof-${DateTime.now().millisecondsSinceEpoch}',
  ).create(recursive: true);
  final proof = File('${root.path}/native_validation.json');
  FlutterError.onError = (details) {
    (report['errors'] as List).add(details.exceptionAsString());
    final errors =
        report.putIfAbsent('flutter_errors', () => <dynamic>[]) as List;
    errors.add({
      'exception': details.exceptionAsString(),
      'stack': '${details.stack}',
      'library': details.library,
      'context': details.context?.toDescription(),
    });
    FlutterError.presentError(details);
  };
  final watchdog = Timer(const Duration(minutes: 3), () {
    (report['errors'] as List).add('Native smoke watchdog expired');
    proof.writeAsStringSync(const JsonEncoder.withIndent('  ').convert(report));
    exit(2);
  });
  WorkspaceController? workspace;
  HttpServer? fixture;
  try {
    fixture = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    var fixtureCalls = 0;
    Completer<void>? queueGroupGate;
    Completer<void>? queueGroupEntered;
    final fixtureOperations = <String, int>{};
    fixture.listen((request) async {
      final envelope =
          jsonDecode(await utf8.decoder.bind(request).join()) as Map;
      final input = jsonDecode(
        (envelope['messages'] as List).last['content'] as String,
      ) as Map;
      final operation = input['operation'] as String;
      fixtureOperations.update(
        operation,
        (value) => value + 1,
        ifAbsent: () => 1,
      );
      fixtureCalls++;
      final gate = queueGroupGate;
      if (operation == 'group_fragments' && gate != null) {
        if (!queueGroupEntered!.isCompleted) queueGroupEntered.complete();
        await gate.future;
      }
      final dynamic content;
      if (operation == 'rewrite_sentence') {
        final raw = input['sentence']['raw_text'] as String;
        final trimmed = raw.startsWith('um ');
        content = {
          'schema_version': 2,
          'ops': [
            if (trimmed)
              {
                'op': 'delete',
                'src_span': {'start': 0, 'end': 3},
                'new_text': null,
                'ts': null,
                'grounded': raw.startsWith('um hello world welcome')
                    ? false
                    : null,
                'reason': 'filler',
              },
            {
              'op': 'keep',
              'src_span': {'start': trimmed ? 3 : 0, 'end': raw.runes.length},
              'new_text': null,
              'ts': null,
              'grounded': null,
              'reason': null,
            },
          ],
        };
      } else if (operation == 'verify_equivalence') {
        content = {'verdict': 'pass'};
      } else if (operation == 'translate') {
        content = {'translation': '明确夹具译文'};
      } else if (input['mode'] == 'untimed_text') {
        content = {
          'sentences': [input['text']],
        };
      } else {
        content = {
          'groups': [
            [0],
            [1],
          ],
        };
      }
      request.response.headers.contentType = ContentType.json;
      request.response.write(
        jsonEncode({
          'choices': [
            {
              'finish_reason': 'stop',
              'message': {'content': jsonEncode(content)},
            },
          ],
        }),
      );
      await request.response.close();
    });
    await RustLib.init();
    final pauses = <int>[];
    final immediatePauses = <int>[];
    final stabilityDeltas = <int>[];
    final nativeLogs = <String>[];
    final eofEvents = <Map<String, dynamic>>[];
    report['native_eof_events'] = eofEvents;
    report['native_player_log'] = nativeLogs;
    report['experimental_native_ranges'] = nativeRanges;
    late WorkspaceController controller;
    late final MediaKitDevice device;
    device = MediaKitDevice(
      nativeRanges: nativeRanges,
      onNativeLog: (entry) {
        if (nativeLogs.length < 3000) nativeLogs.add(entry);
      },
      onEvent: (event) async {
        if (event.ended) {
          eofEvents.add({
            'material_id': event.binding.materialId,
            ...event.intent,
          });
        }
        await controller.playbackEvent(event);
      },
      onInvalidate: () => controller.invalidateDevicePlayback(),
      onPause: (clock, view) async {
        if (clock != null && view['mode'] == 'intensive') {
          immediatePauses.add(clock - 400);
          // Keep seek behind this acceptance hook so it cannot disguise queued
          // output draining. Production does not install a pause hook.
          await Future<void>.delayed(const Duration(milliseconds: 300));
          final beforeStable = await device.readAudioClockMs();
          await Future<void>.delayed(const Duration(milliseconds: 180));
          final settled = await device.readAudioClockMs();
          if (settled != null && beforeStable != null) {
            pauses.add(settled - 400);
            stabilityDeltas.add(settled - beforeStable);
          }
        }
      },
    );
    final captureDevice = _CaptureDevice(device);
    controller = WorkspaceController(
      api: _ObservedApi(),
      root: root,
      outbox: _ObservedOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
      device: captureDevice,
    );
    workspace = controller;
    await controller.start();
    require(controller.ready, 'Native database did not open');
    final fixtureConfig = {
      'profiles': [
        {
          'id': 'fixture-group',
          'endpoint': 'http://127.0.0.1:${fixture.port}/chat/completions',
          'model': 'offline-fixture-only',
          'credential_ref': 'fixture-key',
          'timeout_ms': 10000,
        },
        {
          'id': 'fixture-verify',
          'endpoint': 'http://127.0.0.1:${fixture.port}/chat/completions',
          'model': 'independent-verifier-fixture',
          'credential_ref': 'fixture-key',
          'timeout_ms': 10000,
        },
      ],
      'routes': {
        'group_fragments': 'fixture-group',
        'rewrite_sentence': 'fixture-group',
        'verify_equivalence': 'fixture-verify',
        'translate': 'fixture-group',
      },
    };
    await controller.api.configure(fixtureConfig, {
      'fixture-key': 'synthetic-fixture-credential',
    });
    controller.serviceConfig = fixtureConfig;
    final subtitle = File('${root.path}/selected.srt');
    await subtitle.writeAsString(
      '1\n00:00:00,000 --> 00:00:00,400\nhello world\n\n2\n00:00:00,400 --> 00:00:00,800\ngood morning\n',
    );
    await controller.importSubtitle(subtitle.path, 'en');
    final material = controller.materialId;
    report['local_fixture_requests'] = fixtureCalls;
    report['import_notice'] = controller.notice;
    require(
      material != null && fixtureCalls > 0,
      'Actual subtitle import did not use the explicit local fixture route',
    );
    report['material_id'] = material;
    require(
      controller.sentences.length == 2,
      'Native course projection missing',
    );
    controller.preferences = Platform.isWindows
        ? {
            'ffmpeg_path':
                r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffmpeg.exe',
            'ffprobe_path':
                r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffprobe.exe',
          }
        : {};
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
    final chosenMedia = mediaPath.isNotEmpty
        ? mediaPath
        : '$repo/apps/linewise_app/tool/fixtures/video-clock.mp4';
    final sourceBytes = await File(chosenMedia).readAsBytes();
    await controller.attachMedia(chosenMedia);
    require(
      base64Encode(sourceBytes) ==
          base64Encode(await File(chosenMedia).readAsBytes()),
      'Source video was changed during audio preparation',
    );
    report['source_video_unchanged'] = true;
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
      await device.flushCommands();
    }
    report['pause_samples_ms'] = List<int>.of(pauses);
    report['pause_immediate_samples_ms'] = List<int>.of(immediatePauses);
    report['pause_driver_stability_delta_ms'] = List<int>.of(stabilityDeltas);
    final legacyIssues = <String>[];
    if (pauses.length < 8) {
      legacyIssues.add(
        'Native range EOF has no readable final audio-pts; audio stop precision remains unverified (${pauses.length}/8 samples)',
      );
    }
    if (stabilityDeltas.any((delta) => delta.abs() > 1)) {
      legacyIssues.add('Audio clock did not settle: $stabilityDeltas');
    }
    report['sentence_pause_within_80_ms'] =
        pauses.length >= 8 &&
        pauses.every((delta) => delta <= 80 && delta >= -50);
    if (pauses.length >= 8 && report['sentence_pause_within_80_ms'] != true) {
      legacyIssues.add('Sentence pause exceeded legacy 80ms: $pauses');
    }
    report['legacy_pause_diagnostics'] = {
      'metric_version': 'legacy_terminal_audio_pts_v1',
      'hard_gate_active': false,
      'issues': legacyIssues,
    };
    await controller.playbackIntent({
      'mode': {'mode': 'continuous'},
    });
    await controller.playbackIntent({
      'select': {'sentence_id': first},
    });
    await controller.playbackIntent({
      'rate': {'rate': 1.25},
    });
    final nativeRate = double.tryParse(
      await device.readPlaybackProperty('speed') ?? '',
    );
    require(nativeRate == 1.25, 'Native playback speed did not change');
    report['native_rate'] = nativeRate;
    await controller.playbackIntent({
      'loop': {'start_ms': 0, 'end_ms': 200},
    });
    await controller.playbackIntent({'play': <String, dynamic>{}});
    final loopClock = Stopwatch()..start();
    int? priorPosition;
    var wraps = 0;
    var maxLoopPosition = 0;
    while (loopClock.elapsedMilliseconds < 700) {
      final position = await device.readAudioClockMs();
      if (position != null) {
        if (priorPosition != null && position < priorPosition - 60) wraps++;
        if (position > maxLoopPosition) maxLoopPosition = position;
        priorPosition = position;
      }
      await Future<void>.delayed(const Duration(milliseconds: 10));
    }
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    final loopPassed = wraps >= 2 && maxLoopPosition <= 280;
    if (!loopPassed) {
      (report['errors'] as List).add(
        'Native AB loop failed: $wraps wraps, max=$maxLoopPosition',
      );
    }
    report['native_ab_loop'] = {
      'wraps': wraps,
      'maximum_position_ms': maxLoopPosition,
      'passed': loopPassed,
    };
    await controller.playbackIntent({
      'loop': {'start_ms': null, 'end_ms': null},
    });
    await controller.playbackIntent({
      'rate': {'rate': 1.0},
    });
    var boundaryPassed = false;
    try {
      await controller.playbackIntent({
        'select': {'sentence_id': first},
      });
      await controller.playbackIntent({'play': <String, dynamic>{}});
      await Future<void>.delayed(const Duration(milliseconds: 100));
      final beforeProjection = Map<String, dynamic>.from(controller.playback!);
      final beforeClock = await device.readAudioClockMs();
      final requestedAt = DateTime.now().toUtc().toIso8601String();
      final sentence = controller.sentences.first;
      final start = sentence['start_ms'] as int;
      final end = sentence['end_ms'] as int;
      final observation = <String, dynamic>{
        'requested_at': requestedAt,
        'before_audio_pts_ms': beforeClock,
        'before_projection': beforeProjection,
        'request_observed_inside_sentence':
            beforeClock != null &&
            beforeClock >= start &&
            beforeClock < end &&
            beforeProjection['sentence_id'] == first &&
            beforeProjection['playing'] == true,
      };
      report['boundary_mode_observation'] = observation;
      require(
        observation['request_observed_inside_sentence'] == true,
        'Boundary sample not measurable: request was not observed inside the first sentence',
      );
      await controller.playbackIntent({
        'mode': {'mode': 'intensive'},
      });
      observation.addAll({
        'after_audio_pts_ms': await device.readAudioClockMs(),
        'after_projection': Map<String, dynamic>.from(controller.playback!),
        'native_mode_response': (report['mode_command_responses'] as List).last,
      });
      require(
        controller.playback?['pending_mode'] == 'intensive',
        'Mode switch did not defer to sentence boundary',
      );
      final switchClock = Stopwatch()..start();
      while (controller.playback?['playing'] == true &&
          switchClock.elapsedMilliseconds < 3000) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      await device.flushCommands();
      report['boundary_projection'] = Map<String, dynamic>.from(
        controller.playback!,
      );
      var externalTrack = await device.readPlaybackProperty(
        'current-tracks/audio/external-filename',
      );
      final trackSettle = Stopwatch()..start();
      while (externalTrack != null &&
          !Uri.decodeFull(externalTrack)
              .replaceAll('\\', '/')
              .endsWith('/clean.wav') &&
          trackSettle.elapsedMilliseconds < 1000) {
        await Future<void>.delayed(const Duration(milliseconds: 20));
        externalTrack = await device.readPlaybackProperty(
          'current-tracks/audio/external-filename',
        );
      }
      require(
        controller.playback?['mode'] == 'intensive' &&
            controller.playback?['audio_track'] == 'clean' &&
            externalTrack != null &&
            Uri.decodeFull(externalTrack)
                .replaceAll('\\', '/')
                .endsWith('/clean.wav'),
        'Sentence-boundary switch did not select the real clean audio track: $externalTrack',
      );
      report['native_boundary_audio_track'] = externalTrack;
      boundaryPassed = true;
    } catch (error, stack) {
      (report['errors'] as List).add('Boundary scenario: $error\n$stack');
    }
    report['boundary_scenario_passed'] = boundaryPassed;
    // Isolate the bookmark/dictation/review scenarios from a strict boundary
    // failure. Explicit Core pause remains required before continuing.
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    await device.flushCommands();
    require(
      await device.readPlaybackProperty('pause') == 'yes',
      'Shared pause was not confirmed after the boundary scenario',
    );
    if (!boundaryPassed) {
      report['bookmark_setup'] =
          'Explicit paused intensive state after failed boundary scenario';
      await controller.playbackIntent({
        'mode': {'mode': 'intensive'},
      });
      await controller.playbackIntent({
        'select': {'sentence_id': first},
      });
    }
    await controller.flushPlaybackProgress();
    final bookmarkPosition = controller.playback?['position_ms'];
    await native.closeSession();
    await controller.api.open('${root.path}/linewise.sqlite');
    await controller.openCourse(material!);
    require(
      controller.playback?['position_ms'] == bookmarkPosition &&
          controller.playback?['playing'] == false &&
          controller.playback?['mode'] == 'intensive',
      'Fresh Rust session did not restore the paused bookmark',
    );
    report['playback_bookmark_restart'] = true;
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
    final videoProperties = <String, dynamic>{};
    for (final property in [
      'vid',
      'video-codec',
      'video-params',
      'current-vo',
      'vo-configured',
      'hwdec-current',
      'track-list',
      'path',
      'pause',
    ]) {
      try {
        videoProperties[property] = await device.readPlaybackProperty(property);
      } catch (error) {
        videoProperties[property] = 'unavailable: $error';
      }
    }
    report['native_video_properties'] = videoProperties;
    if (videoProperties['vid'] == 'no') {
      (report['errors'] as List).add(
        'Native video track is disabled for the color video fixture',
      );
    }
    final decodedFrame = await device.captureVideoFrame().timeout(
      const Duration(seconds: 5),
    );
    if (Platform.isAndroid) {
      nav.selectRoot(ShellPageId.study);
      await frame();
      await File('${root.path}/capture-request.json')
          .writeAsString(jsonEncode({'name': 'study-video'}), flush: true);
      final captureAck = File('${root.path}/capture-study-video.done');
      final captureWait = Stopwatch()..start();
      while (!await captureAck.exists() &&
          captureWait.elapsedMilliseconds < 5000) {
        await Future<void>.delayed(const Duration(milliseconds: 30));
      }
      report['android_screencap_acknowledged'] = await captureAck.exists();
      report['native_frame_api_available'] = decodedFrame != null;
      if (!await captureAck.exists()) {
        (report['errors'] as List).add(
          'Actual Android video screencap was not collected',
        );
      }
    } else {
      require(
        decodedFrame != null && decodedFrame.length > 32,
        'Native decoded video frame unavailable',
      );
    }
    if (decodedFrame != null && decodedFrame.length > 32) {
      await File('${root.path}/native-video-frame.png')
          .writeAsBytes(decodedFrame, flush: true);
      report['native_video_frame'] = '${root.path}/native-video-frame.png';
      final codec = await ui.instantiateImageCodec(decodedFrame);
      final videoFrame = (await codec.getNextFrame()).image;
      final pixels = (await videoFrame.toByteData(
        format: ui.ImageByteFormat.rawRgba,
      ))!.buffer.asUint8List();
      final colors = <int>{};
      for (var pixel = 0; pixel + 3 < pixels.length; pixel += 16) {
        colors.add(
          (pixels[pixel] << 16) | (pixels[pixel + 1] << 8) | pixels[pixel + 2],
        );
      }
      require(
        colors.length > 8,
        'Video frame has no recognizable color pattern',
      );
      report['video_frame_pixels'] = {
        'width': videoFrame.width,
        'height': videoFrame.height,
        'sample_colors': colors.length,
      };
      videoFrame.dispose();
      codec.dispose();
    }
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
        await settings.saveLearningTarget('93');
        require(
          (settings.desiredRetention * 100).round() == 93,
          'Native retention target did not save',
        );
        await settings.saveStudyLimits('0', '0');
        require(
          settings.studyLimits['new_per_day'] == 0 &&
              settings.studyLimits['review_per_day'] == 0 &&
              (settings.desiredRetention * 100).round() == 93,
          'Daily limits changed the retention target',
        );
        await settings.saveSettings(
          {
            'profiles': [
              {
                'id': 'settings-fixture',
                'endpoint': 'http://127.0.0.1:${fixture.port}/chat/completions',
                'model': 'settings-fixture-model',
                'credential_ref': 'smoke-credential',
                'timeout_ms': 10000,
              },
            ],
            'routes': {'group_fragments': 'settings-fixture'},
          },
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
        final activeCredentialRef =
            (settings.serviceConfig['profiles'] as List).first['credential_ref']
                as String;
        require(
          (await loadSmokeSecrets())[activeCredentialRef] ==
              'smoke-secret-value',
          'Settings secret missing',
        );
        final reopened = settingsClient();
        try {
          await reopened.start();
          require(
            reopened.ready &&
                reopened.preferences['smoke_setting'] == true &&
                (reopened.desiredRetention * 100).round() == 93 &&
                reopened.studyLimits['new_per_day'] == 0 &&
                reopened.studyLimits['review_per_day'] == 0,
            'Settings restart failed',
          );
          report['daily_limits_restart'] = Map<String, dynamic>.from(
            reopened.studyLimits,
          );
        } finally {
          reopened.dispose();
        }
        report['settings_restart_and_secret_separation'] = true;
        report['retention_target_restart_percent'] = 93;
      } finally {
        settings.dispose();
      }
    } finally {
      await secure.delete(key: key);
    }
    final second = controller.sentences[1]['sentence_id'] as String;
    await controller.playbackIntent({
      'select': {'sentence_id': second},
    });
    await controller.submit('another wrong answer', false);
    require(
      controller.reviews.isEmpty &&
          (controller.reviewSummary['deferred_new'] as int) >= 1,
      'Zero daily limit did not defer the new automatic card',
    );
    await controller.rate('again');
    require(
      controller.notice == '复习记录已保存。',
      'Daily limit incorrectly blocked explicit practice',
    );
    report['daily_limits_manual_practice_allowed'] = true;
    // Measure null-track invalidation while playing, not an already paused view.
    await controller.playbackIntent({
      'select': {'sentence_id': first},
    });
    await controller.playbackIntent({'play': <String, dynamic>{}});
    await Future<void>.delayed(const Duration(milliseconds: 100));
    await device.apply({'audio_path': null, 'playing': false});
    await device.flushCommands();
    final paused = await device.readPlaybackProperty('pause');
    final atPause = await device.readAudioClockMs();
    // audio-pts includes device output delay: already queued samples can drain
    // after pause. Test both the native pause flag and a settled audio clock,
    // recording that drain instead of treating time-pos as the audio clock.
    await Future<void>.delayed(const Duration(milliseconds: 300));
    final frozen = await device.readAudioClockMs();
    await Future<void>.delayed(const Duration(milliseconds: 180));
    final later = await device.readAudioClockMs();
    report['invalidated_audio_pause'] = {
      'native_pause': paused,
      'at_pause_ms': atPause,
      'after_300_ms': frozen,
      'after_480_ms': later,
    };
    final invalidationStopped =
        paused == 'yes' &&
        frozen != null &&
        later != null &&
        (later - frozen).abs() <= 1;
    report['invalidated_audio_stopped'] = invalidationStopped;
    if (!invalidationStopped) {
      (report['errors'] as List).add(
        'Invalidated media pause=$paused, clock $frozen -> $later',
      );
    }
    report['invalidated_audio_clock_delta_ms'] = later == null || frozen == null
        ? null
        : later - frozen;
    // Keep an independent known failure in the report and finish the remaining
    // review/export checks under an explicit shared pause.
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    nav.selectRoot(ShellPageId.review);
    await frame();
    await invokeActualButton(capture, ValueKey('restore-$first'));
    report['actual_review_restore_button'] = true;
    await waitIdle(controller);
    final revision = controller.materialId;
    report['practiced_review_response'] = {
      'original_id': material,
      'current_id': revision,
      'notice': controller.notice,
      'pending_request_ids': (await controller.outbox.pending())
          .map((entry) => entry.id)
          .toList(),
    };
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
    try {
      // Separate codec comparison: preserve the MPEG-4 failure and original file.
      // Success here must not be reported as MPEG-4 support.
      if (Platform.isAndroid) {
        final h264Path =
            '${File(mediaPath).parent.path}/workspace-video-clock-h264.mp4';
        require(
          await File(h264Path).exists(),
          'H.264 comparison fixture missing',
        );
        final comparison = File('${root.path}/h264-comparison.srt');
        await comparison.writeAsString(
          '1\n00:00:00,000 --> 00:00:00,400\nh264 comparison first\n\n2\n00:00:00,400 --> 00:00:00,800\nh264 comparison second\n',
        );
        await controller.importSubtitle(comparison.path, 'en');
        await controller.attachMedia(h264Path);
        await controller.playbackIntent({
          'mode': {'mode': 'continuous'},
        });
        captureDevice.maskTexture = false;
        nav.selectRoot(ShellPageId.study);
        await frame();
        await controller.playbackIntent({'play': <String, dynamic>{}});
        await Future<void>.delayed(const Duration(milliseconds: 150));
        await controller.playbackIntent({'pause': <String, dynamic>{}});
        await frame();
        final comparisonProperties = <String, dynamic>{};
        for (final property in [
          'vid',
          'video-codec',
          'video-params',
          'current-vo',
          'vo-configured',
          'hwdec-current',
          'track-list',
          'path',
          'pause',
        ]) {
          comparisonProperties[property] = await device.readPlaybackProperty(
            property,
          );
        }
        report['h264_comparison_properties'] = comparisonProperties;
        await File(
          '${root.path}/capture-request-h264.json',
        ).writeAsString(jsonEncode({'name': 'study-video-h264'}), flush: true);
        final ack = File('${root.path}/capture-study-video-h264.done');
        final waiting = Stopwatch()..start();
        while (!await ack.exists() && waiting.elapsedMilliseconds < 5000) {
          await Future<void>.delayed(const Duration(milliseconds: 30));
        }
        report['h264_screencap_acknowledged'] = await ack.exists();
        if (!await ack.exists()) {
          (report['errors'] as List).add('H.264 comparison screencap missing');
        }
        if (comparisonProperties['vid'] == 'no') {
          (report['errors'] as List).add(
            'H.264 comparison video track disabled',
          );
        }
        captureDevice.maskTexture = true;
        report['h264_comparison_completed'] = true;
      }
    } catch (error, stack) {
      (report['errors'] as List).add('H.264 comparison failed: $error\n$stack');
      report['h264_comparison_completed'] = false;
    }
    try {
      // Explicit synthetic provider replies exercise all preparation dispatches
      // and the real review button; they are not semantic-quality evidence.
      // The settings test publishes a separate profile. Restore this isolated
      // grouping fixture before making any new provider requests.
      await controller.api.configure(fixtureConfig, {
        'fixture-key': 'synthetic-fixture-credential',
      });
      final reviewSubtitle = File('${root.path}/review-fixture.srt');
      await reviewSubtitle.writeAsString(
        '1\n00:00:00,000 --> 00:00:00,400\num hello world welcome to this local practice\n\n2\n00:00:00,400 --> 00:00:00,800\num good morning welcome to this local practice\n',
      );
      await controller.importSubtitle(reviewSubtitle.path, 'en');
      report['review_fixture_import_notice'] = controller.notice;
      require(
        controller.sentences.first['raw_text'] ==
            'um hello world welcome to this local practice',
        'Review fixture import failed: ${controller.notice}',
      );
      await controller.prepare('zh');
      report['review_fixture_prepare_notice'] = controller.notice;
      final suggestion = controller.sentences.first;
      require(
        suggestion['has_ungrounded'] == true &&
            suggestion['translation'] == '明确夹具译文' &&
            (suggestion['diff'] as List).isNotEmpty &&
            (fixtureOperations['verify_equivalence'] ?? 0) > 0,
        'Prepared review lost ungrounded diff or translation: $suggestion',
      );
      nav.selectRoot(ShellPageId.review);
      await frame();
      OutlinedButton? adoptButton;
      void findAdopt(Element element) {
        final widget = element.widget;
        if (widget is OutlinedButton &&
            widget.child is Text &&
            (widget.child as Text).data == '采纳文字建议') {
          adoptButton = widget;
        }
        element.visitChildren(findAdopt);
      }

      findAdopt(capture.currentContext! as Element);
      require(
        adoptButton?.onPressed != null,
        'Actual review adoption button missing',
      );
      adoptButton!.onPressed!();
      final adoption = Stopwatch()..start();
      while (controller.busy && adoption.elapsedMilliseconds < 3000) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      require(
        controller.sentences.first['adopted_ungrounded'] == true &&
            controller.sentences.first['raw_text'] ==
                'um hello world welcome to this local practice' &&
            controller.sentences.first['clean_text'] ==
                'hello world welcome to this local practice',
        'Review adoption did not preserve raw evidence and select suggested text',
      );
      await frame();
      final reviewImage =
          await (capture.currentContext!.findRenderObject()!
                  as RenderRepaintBoundary)
              .toImage(pixelRatio: 1);
      final reviewBytes = await reviewImage.toByteData(
        format: ui.ImageByteFormat.png,
      );
      await File('${root.path}/review-diff.png')
          .writeAsBytes(reviewBytes!.buffer.asUint8List());
      reviewImage.dispose();
      report['review_fixture_operations'] = fixtureOperations;
      report['actual_review_adoption_button'] = true;
      final exported = await controller.exportCourse();
      final exportedCourse = jsonDecode(await exported.readAsString()) as Map;
      require(
        exportedCourse['material_id'] == controller.materialId &&
            (exportedCourse['sentences'] as List).first['raw_text'] ==
                'um hello world welcome to this local practice',
        'Shared export lost selected course or original text',
      );
      report['actual_course_json_file'] = exported.path;
      report['review_export_completed'] = true;
    } catch (error, stack) {
      (report['errors'] as List).add(
        'Review/export scenario failed: $error\n$stack',
      );
      report['review_export_completed'] = false;
    }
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
    final shortRanges = <Map<String, dynamic>>[];
    report['short_native_ranges'] = shortRanges;
    // Functional startup/EOF proof only. These cases do not claim audible
    // output duration or physical stopping precision for sub-frame media.
    report['short_native_ranges_skip_reason'] = nativeRanges
        ? null
        : 'Native range experiment disabled; no EOF/ultrashort claim';
    for (final milliseconds in nativeRanges ? [1, 5, 20] : <int>[]) {
      final result = <String, dynamic>{'range_ms': milliseconds};
      shortRanges.add(result);
      try {
        String stamp(int value) =>
            '00:00:00,${value.toString().padLeft(3, '0')}';
        final caption = File('${root.path}/short-$milliseconds.srt');
        await caption.writeAsString(
          '1\n${stamp(0)} --> ${stamp(milliseconds)}\nshort native range\n\n2\n${stamp(milliseconds)} --> ${stamp(milliseconds * 2)}\nnext native range\n',
        );
        await controller.importSubtitle(caption.path, 'en');
        await controller.attachMedia(chosenMedia);
        await controller.playbackIntent({
          'mode': {'mode': 'intensive'},
        });
        await controller.playbackIntent({
          'select': {'sentence_id': controller.sentences.first['sentence_id']},
        });
        final before = eofEvents.length;
        await controller.playbackIntent({'play': <String, dynamic>{}});
        final generationAfterPlay = controller.playback!['generation'];
        final watch = Stopwatch()..start();
        while (controller.playback?['playing'] == true &&
            watch.elapsedMilliseconds < 1000) {
          await Future<void>.delayed(const Duration(milliseconds: 5));
        }
        await device.flushCommands();
        result.addAll({
          'generation_after_play_return': generationAfterPlay,
          'playing': controller.playback?['playing'],
          'native_pause': await device.readPlaybackProperty('pause'),
          'native_eof': await device.readPlaybackProperty('eof-reached'),
          'events': eofEvents.skip(before).toList(),
          'audio_clock_ms': await device.readAudioClockMs(),
          'physical_audio_precision_verified': false,
        });
        require(
          controller.playback?['playing'] == false &&
              result['native_pause'] == 'yes' &&
              (result['events'] as List).any(
                (event) => event['ended']['play_until_ms'] == milliseconds,
              ),
          'Short native range did not complete through its issued EOF: $result',
        );
        result['completed'] = true;
      } catch (error, stack) {
        result['completed'] = false;
        (report['errors'] as List).add(
          'Short native $milliseconds ms failed: $error\n$stack',
        );
      }
    }
    if (Platform.isWindows) {
      final queueProof = <String, dynamic>{
        'scope': 'explicit_loopback_fixture',
      };
      report['native_queue'] = queueProof;
      WorkspaceController? queued;
      final queueNav = ShellNav();
      final queueCapture = GlobalKey();
      try {
        await controller.flushPlaybackProgress();
        runApp(const SizedBox.shrink());
        await frame();
        await native.closeSession();
        final queueRoot = await Directory('${root.path}/queue-workspace')
            .create(recursive: true);
        queued = WorkspaceController(
          api: _ObservedApi(),
          root: queueRoot,
          queueProcessing: true,
          outbox: _ObservedOutbox(
            Directory('${queueRoot.path}/outbox'),
            newId: const Uuid().v7,
          ),
        );
        await queued.start();
        queueProof['startup'] = {
          'ready': queued.ready,
          'notice': queued.notice,
          'database_exists': await File('${queueRoot.path}/linewise.sqlite')
              .exists(),
        };
        require(
          queued.ready && queueProof['startup']['database_exists'] == true,
          'Fresh queue workspace did not open: ${queued.notice}',
        );
        await queued.api.configure(fixtureConfig, {
          'fixture-key': 'synthetic-fixture-credential',
        });
        final firstFile = await File('${queueRoot.path}/first.srt')
            .writeAsString(
              '1\n00:00:00,000 --> 00:00:00,400\nqueue alpha first local sentence\n\n2\n00:00:00,400 --> 00:00:00,800\nqueue alpha second local sentence\n',
            );
        final secondFile = await File('${queueRoot.path}/second.srt')
            .writeAsString(
              '1\n00:00:00,000 --> 00:00:00,400\nqueue beta first cancelled sentence\n\n2\n00:00:00,400 --> 00:00:00,800\nqueue beta second cancelled sentence\n',
            );
        queueGroupGate = Completer<void>();
        queueGroupEntered = Completer<void>();
        final callsBeforeQueue = fixtureOperations['group_fragments'] ?? 0;
        final admissionClock = Stopwatch()..start();
        await queued.importSubtitle(firstFile.path, 'en');
        final firstId = queued.lastSubmittedJobId;
        require(
          firstId != null && !queued.busy && queued.materialId == null,
          'Queue ACK blocked or opened an unfinished result',
        );
        queueProof['first_ack_ms'] = admissionClock.elapsedMilliseconds;
        queueProof['first_request_id'] = firstId;
        await queueGroupEntered.future.timeout(const Duration(seconds: 5));
        await queued.importSubtitle(secondFile.path, 'en');
        final secondId = queued.lastSubmittedJobId;
        require(
          secondId != null && secondId != firstId && !queued.busy,
          'Second user command did not receive its own queue ACK',
        );
        await queued.refreshProcessing();
        final active = queued.processingJobs.firstWhere(
          (value) => value['request_id'] == firstId,
        );
        final waiting = queued.processingJobs.firstWhere(
          (value) => value['request_id'] == secondId,
        );
        queueProof['before_cancel'] = {'first': active, 'second': waiting};
        require(
          active['state'] == 'active' && waiting['state'] == 'queued',
          'Held first provider did not leave second command queued',
        );
        require(
          (waiting['allowed_actions'] as List).contains('cancel'),
          'Shared queue did not grant cancellation of the waiting command',
        );
        queueNav.selectRoot(ShellPageId.progress);
        runApp(
          MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: ShellTheme.dark(),
            home: RepaintBoundary(
              key: queueCapture,
              child: ShellPage(
                key: const ValueKey('queue-native-proof'),
                workspace: queued,
                nav: queueNav,
              ),
            ),
          ),
        );
        await frame();
        await invokeActualButton(
          queueCapture,
          ValueKey('cancel-job-$secondId'),
        );
        final cancelWait = Stopwatch()..start();
        while (queued.queueActionsInFlight.contains(secondId) &&
            cancelWait.elapsedMilliseconds < 5000) {
          await Future<void>.delayed(const Duration(milliseconds: 10));
        }
        final cancelled = await queued.api.query({
          'queue_get': {'request_id': secondId},
        }) as Map;
        queueProof['cancelled_second'] = cancelled;
        queueProof['actual_cancel_button'] = true;
        final groupCallsWhileHeld =
            (fixtureOperations['group_fragments'] ?? 0) - callsBeforeQueue;
        queueProof['group_dispatches_while_first_held'] = groupCallsWhileHeld;
        require(
          cancelled['state'] == 'cancelled' && groupCallsWhileHeld == 1,
          'Queued cancellation dispatched the second provider operation',
        );
        await frame();
        final queueImage =
            await (queueCapture.currentContext!.findRenderObject()!
                    as RenderRepaintBoundary)
                .toImage(pixelRatio: 1);
        final queueBytes = await queueImage.toByteData(
          format: ui.ImageByteFormat.png,
        );
        await File('${root.path}/queue.png')
            .writeAsBytes(queueBytes!.buffer.asUint8List(), flush: true);
        queueImage.dispose();
        queueGroupGate.complete();
        queueGroupGate = null;

        Future<Map> awaitCompleted(String id) async {
          final clock = Stopwatch()..start();
          while (clock.elapsedMilliseconds < 10000) {
            final value = await queued!.api.query({
              'queue_get': {'request_id': id},
            }) as Map;
            if (value['state'] == 'completed') return value;
            require(
              ![
                'needs_manual',
                'awaiting_retry',
                'cancelled',
                'interrupted',
              ].contains(value['state']),
              'Original queued command requires attention: $value',
            );
            await Future<void>.delayed(const Duration(milliseconds: 20));
          }
          throw StateError('Original queued command did not finish: $id');
        }

        queueProof['completed_first'] = await awaitCompleted(firstId!);
        final cancelledAfterFirst = await queued.api.query({
          'queue_get': {'request_id': secondId},
        }) as Map;
        final groupCallsAfterFirst =
            (fixtureOperations['group_fragments'] ?? 0) - callsBeforeQueue;
        queueProof['second_after_first_completed'] = cancelledAfterFirst;
        queueProof['group_dispatches_after_first_completed'] =
            groupCallsAfterFirst;
        require(
          cancelledAfterFirst['state'] == 'cancelled' &&
              groupCallsAfterFirst == 1,
          'The cancelled second command ran after the first task completed',
        );
        require(
          queued.materialId == null,
          'Background completion replaced the selected course',
        );
        await queued.refreshProcessing();
        await frame();
        await invokeActualButton(queueCapture, ValueKey('open-job-$firstId'));
        await waitIdle(queued);
        require(
          queued.materialId != null && queued.sentences.length == 2,
          'Explicit queue result did not open the saved course',
        );
        queueProof['actual_open_result_button'] = true;
        await frame();
        await invokeActualButton(
          queueCapture,
          const ValueKey('prepare-course'),
        );
        await waitIdle(queued);
        final prepareId = queued.lastSubmittedJobId;
        require(
          prepareId != null && prepareId != firstId && prepareId != secondId,
          'Prepare did not use a separate queued request',
        );
        queueProof['completed_prepare'] = await awaitCompleted(prepareId!);
        queueNav.selectRoot(ShellPageId.progress);
        await queued.refreshProcessing();
        await frame();
        await invokeActualButton(queueCapture, ValueKey('open-job-$prepareId'));
        await waitIdle(queued);
        require(
          queued.sentences.every((value) => value['translation'] == '明确夹具译文'),
          'Queued prepare result lost its actual translations',
        );
        final selectedBeforeText = queued.materialId;
        final readingFile = await File('${queueRoot.path}/queued.txt')
            .writeAsString('A queued local reading manuscript.');
        await queued.importSubtitle(readingFile.path, 'en');
        final textId = queued.lastSubmittedJobId;
        require(
          textId != null && queued.materialId == selectedBeforeText,
          'TXT admission changed selected course before explicit open',
        );
        queueProof['completed_text'] = await awaitCompleted(textId!);
        queueNav.selectRoot(ShellPageId.progress);
        await queued.refreshProcessing();
        await frame();
        await invokeActualButton(queueCapture, ValueKey('open-job-$textId'));
        await waitIdle(queued);
        require(
          queued.readingOnly,
          'Queued TXT did not open its saved reading fallback',
        );
        queueProof['subtitle_prepare_text_and_cancel_passed'] = true;
        final resumeProof = <String, dynamic>{};
        queueProof['resume_verification'] = resumeProof;
        await verifyQueueResume(
          workspace: queued,
          nav: queueNav,
          capture: queueCapture,
          proofRoot: root,
          originalConfig: fixtureConfig,
          proof: resumeProof,
        );
        queueProof['active_resume_native_verified'] =
            (resumeProof['not_sent'] as Map?)?['passed'] == true &&
            (resumeProof['ambiguous'] as Map?)?['passed'] == true;
      } catch (error, stack) {
        (report['errors'] as List).add('Queue scenario: $error\n$stack');
        queueProof['subtitle_prepare_text_and_cancel_passed'] = false;
      } finally {
        if (queueGroupGate != null && !queueGroupGate.isCompleted) {
          queueGroupGate.complete();
        }
        queueGroupGate = null;
        runApp(const SizedBox.shrink());
        await frame();
        queued?.dispose();
        queueNav.dispose();
      }
    }
    report['completed_at'] = DateTime.now().toUtc().toIso8601String();
  } catch (error, stack) {
    (report['errors'] as List).add('$error\n$stack');
  } finally {
    await fixture?.close(force: true);
    await workspace?.flushPlaybackProgress();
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
