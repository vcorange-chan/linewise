/// Real Windows ASR/SQLite/player/UI flow. Semantic replies are explicit local
/// HTTP fixtures. This target does not measure pause timing or claim listening.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

import 'native_validation.dart'
    show frame, invokeActualButton, require, waitIdle;
import 'processing_action_wait.dart';
import 'native_range_functional_validation.dart';

const base = String.fromEnvironment('LINEWISE_SMOKE_ROOT');
const repo = String.fromEnvironment('LINEWISE_REPO');
const source = String.fromEnvironment('LINEWISE_SPEECH_SOURCE');
const nativeRanges = bool.fromEnvironment(
  'LINEWISE_NATIVE_RANGES',
  defaultValue: false,
);

/// Audio-only screenshot presentation: real player stays active, no Texture is
/// submitted to RepaintBoundary. This cannot prove visible-video rendering.
class AudioDiagnosticDevice implements PlaybackDevice {
  AudioDiagnosticDevice(this.player);
  final PlaybackDevice player;
  Future<void>? _disposal;
  @override
  Future<void> apply(Map<String, dynamic> view) => player.apply(view);
  @override
  Future<void> dispose() => _disposal ??= player.dispose();
  @override
  Widget buildVideo() => const Center(child: Icon(Icons.headphones, size: 48));
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  require(
    Platform.isWindows && base.isNotEmpty && repo.isNotEmpty,
    'Windows and dedicated proof/repository paths are required',
  );
  final root = await Directory(base).create(recursive: true);
  require(
    !await File('${root.path}/linewise.sqlite').exists(),
    'Proof workspace already has a database; use a fresh directory',
  );
  final report = <String, dynamic>{
    'scope': 'real_windows_short_local_asr_with_explicit_semantic_http_fixture',
    'playback_acceptance': {
      'metric_version': 'functional_v3',
      'status': 'not_accepted',
      'reason': nativeRanges
          ? 'Opt-in range diagnostic; five-material human listening absent'
          : 'nativeRanges remains off; five-material human listening absent',
    },
    'native_ranges': nativeRanges,
    'phase': 'startup',
    'external_semantic_service': false,
    'import_trigger':
        'public WorkspaceController.importAudio, no file-picker proof',
    'screenshots': <String>[],
    'job_observations': <dynamic>[],
    'received_http': <dynamic>[],
    'errors': <String>[],
  };
  final output = File('${root.path}/short_flow.json');
  void save() => output.writeAsStringSync(
    const JsonEncoder.withIndent('  ').convert(report),
    flush: true,
  );
  FlutterError.onError = (details) {
    (report['errors'] as List).add(
      '${details.exceptionAsString()}\n${details.stack}',
    );
    save();
    FlutterError.presentError(details);
  };
  final watchdog = Timer(const Duration(minutes: 8), () {
    (report['errors'] as List).add('Short-flow watchdog expired');
    save();
    exit(2);
  });
  WorkspaceController? workspace;
  HttpServer? server;
  var nativeOpen = false;
  final capture = GlobalKey();
  final nav = ShellNav();
  final groupGate = Completer<void>();
  final groupEntered = Completer<void>();
  final histories = <String, String>{};
  final flowClock = Stopwatch()..start();
  try {
    final speech = File(
      source.isEmpty ? '$repo/target/media-proof/hello.fixture.wav' : source,
    );
    require(await speech.exists(), 'Real spoken WAV is missing');
    report['source_path'] = speech.absolute.path;
    report['source_bytes'] = await speech.length();
    final sourceBefore = await speech.readAsBytes();

    void serve(HttpServer host) {
      host.listen((request) async {
        try {
          final wire =
              jsonDecode(await utf8.decoder.bind(request).join()) as Map;
          final input = jsonDecode(
            (wire['messages'] as List).last['content'] as String,
          ) as Map;
          final operation = input['operation'] as String;
          (report['received_http'] as List).add({
            'operation': operation,
            'observed_elapsed_ms': flowClock.elapsedMilliseconds,
            'ordinal': (report['received_http'] as List).length + 1,
            'fixture_input': input,
          });
          dynamic content;
          switch (operation) {
            case 'group_fragments':
              if (!groupEntered.isCompleted) groupEntered.complete();
              await groupGate.future;
              final cues = input['cues'] as List;
              content = {
                'groups': [
                  for (var i = 0; i < cues.length; i++) [i],
                ],
              };
            case 'rewrite_sentence':
              final raw = input['sentence']['raw_text'] as String;
              content = {
                'schema_version': 2,
                'ops': [
                  {
                    'op': 'keep',
                    'src_span': {'start': 0, 'end': raw.runes.length},
                    'new_text': null,
                    'ts': null,
                    'grounded': null,
                    'reason': null,
                  },
                ],
              };
            case 'verify_equivalence':
              content = {'verdict': 'pass'};
            case 'translate':
              content = {'translation': '明确本机 HTTP 夹具译文，不代表外部翻译质量'};
            default:
              throw StateError('Unexpected fixture operation: $operation');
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
        } catch (error, stack) {
          (report['errors'] as List).add('Fixture: $error\n$stack');
          await request.response.close();
        }
      });
    }

    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    final port = server.port;
    serve(server);
    await RustLib.init();
    late WorkspaceController controller;
    final rangeValidation = nativeRanges
        ? NativeRangeFunctionalValidation(report: report, save: save)
        : null;
    final rawPlayer = MediaKitDevice(
      nativeRanges: nativeRanges,
      onEvent: (event) => controller.playbackEvent(event),
      onInvalidate: () => controller.invalidateDevicePlayback(),
      onError: (error) {
        if (rangeValidation?.recordExpectedError(error) != true) {
          (report['errors'] as List).add(
            'Player during ${report['phase']}: $error',
          );
        }
        save();
      },
    );
    controller = WorkspaceController(
      api: rangeValidation?.createApi(rawPlayer) ?? NativeWorkspaceApi(),
      root: root,
      queueProcessing: true,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
      device: AudioDiagnosticDevice(rawPlayer),
    );
    workspace = controller;
    await controller.start();
    nativeOpen = true;
    require(controller.ready, 'Native workspace did not become ready');
    final config = {
      'profiles': [
        for (final id in ['short-group', 'short-verify'])
          {
            'id': id,
            'endpoint': 'http://127.0.0.1:$port/chat/completions',
            'model': '$id-explicit-fixture',
            'credential_ref': 'fixture-key',
            'timeout_ms': 10000,
          },
      ],
      'routes': {
        'group_fragments': 'short-group',
        'rewrite_sentence': 'short-group',
        'verify_equivalence': 'short-verify',
        'translate': 'short-group',
      },
    };
    await controller.api.configure(config, {
      'fixture-key': 'synthetic-fixture-credential',
    });
    controller.serviceConfig = config;
    controller.preferences = {
      'ffmpeg_path': r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffmpeg.exe',
      'ffprobe_path':
          r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffprobe.exe',
      'whisper_executable': r'C:\Users\1\AppData\Local\Programs\Python\Python312\Scripts\whisper.exe',
      'whisper_model_dir': r'C:\Users\1\.cache\whisper',
      'whisper_model': 'small',
    };
    runApp(
      MaterialApp(
        theme: ShellTheme.dark(),
        home: RepaintBoundary(
          key: capture,
          child: ShellPage(workspace: controller, nav: nav),
        ),
      ),
    );
    await frame();

    Future<void> screenshot(String name) async {
      await frame();
      final image =
          await (capture.currentContext!.findRenderObject()!
                  as RenderRepaintBoundary)
              .toImage(pixelRatio: 1);
      try {
        final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
        await File('${root.path}/$name.png')
            .writeAsBytes(bytes!.buffer.asUint8List(), flush: true);
        (report['screenshots'] as List).add('$name.png');
      } finally {
        image.dispose();
      }
    }

    Future<Map<String, dynamic>> waitJob(
      String id,
      bool Function(Map job) done, {
      Duration timeout = const Duration(minutes: 3),
    }) async {
      final clock = Stopwatch()..start();
      while (clock.elapsed < timeout) {
        final job = Map<String, dynamic>.from(
          await controller.api.query({
            'queue_get': {'request_id': id},
          }) as Map,
        );
        final signature = '${job['revision']}:${job['state']}:${job['stage']}';
        if (histories[id] != signature) {
          histories[id] = signature;
          (report['job_observations'] as List).add(job);
          (report['job_observations'] as List).last['observed_elapsed_ms'] =
              flowClock.elapsedMilliseconds;
          save();
        }
        if (done(job)) {
          await controller.refreshProcessing();
          return job;
        }
        if ([
          'needs_manual',
          'awaiting_retry',
          'cancelled',
        ].contains(job['state'])) {
          throw StateError(
            'Task stopped before expected projection: ${jsonEncode(job)}',
          );
        }
        await Future<void>.delayed(const Duration(milliseconds: 60));
      }
      throw StateError('Task projection timed out: $id');
    }

    nav.selectRoot(ShellPageId.progress);
    final admissionClock = Stopwatch()..start();
    report['phase'] = 'asr';
    report['audio_submit_observed_ms'] = flowClock.elapsedMilliseconds;
    await controller.importAudio(speech.path, 'en');
    report['audio_admission_ack_elapsed_ms'] =
        admissionClock.elapsedMilliseconds;
    require(
      !controller.busy && controller.lastSubmittedJobId != null,
      'ASR admission did not free UI',
    );
    final audioId = controller.lastSubmittedJobId!;
    report['audio_request_id'] = audioId;
    await waitJob(audioId, (job) => job['stage'] == 'asr');
    report['asr_stage_observed_ms'] = flowClock.elapsedMilliseconds;
    await screenshot('01-real-asr-stage');
    await controller.importAudio(speech.path, 'en');
    final cancelledId = controller.lastSubmittedJobId!;
    final queued = await controller.api.query({
      'queue_get': {'request_id': cancelledId},
    }) as Map;
    require(queued['state'] == 'queued', 'Cancellation sample is not queued');
    await controller.refreshProcessing();
    await frame();
    await invokeActualButton(capture, ValueKey('cancel-job-$cancelledId'));
    report['queued_cancel'] = await waitJob(
      cancelledId,
      (job) => job['state'] == 'cancelled',
    );
    await screenshot('02-queued-cancelled');
    await groupEntered.future.timeout(const Duration(minutes: 3));
    report['asr_group_request_observed_ms'] = flowClock.elapsedMilliseconds;
    groupGate.complete();
    report['audio_completed'] = await waitJob(
      audioId,
      (job) => job['state'] == 'completed',
    );
    await frame();
    await invokeActualButton(capture, ValueKey('open-job-$audioId'));
    await waitIdle(controller);
    require(
      controller.materialId != null && controller.sentences.isNotEmpty,
      'Real ASR course missing',
    );
    require(
      controller.sentences.any(
        (sentence) =>
            (sentence['raw_text'] as String).toLowerCase().contains('hello'),
      ),
      'Spoken-fixture recognition did not contain its expected hello word',
    );
    report['asr_course'] = controller.course;
    await screenshot('03-real-asr-review');

    // Same profile/port throughout. A closed listener proves NotSent; reopening
    // it supplies no new dispatch permission: only Rust handles the same UUID.
    await server.close(force: true);
    server = null;
    report['phase'] = 'prepare';
    nav.selectRoot(ShellPageId.review);
    await frame();
    await invokeActualButton(capture, const ValueKey('prepare-course'));
    await waitIdle(controller);
    final prepareId = controller.lastSubmittedJobId!;
    final notSent = await waitJob(
      prepareId,
      (job) =>
          job['state'] == 'awaiting_retry' &&
          job['failure']?['kind'] == 'retryable' &&
          job['failure']?['code'] == 'provider_not_sent',
    );
    report['prepare_not_sent'] = notSent;
    final beforeResume = (report['received_http'] as List).length;
    nav.selectRoot(ShellPageId.progress);
    await screenshot('04-prepare-not-sent');
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
    serve(server);
    await invokeActualButton(capture, ValueKey('resume-job-$prepareId'));
    await waitProcessingAction(controller, prepareId);
    report['prepare_completed'] = await waitJob(
      prepareId,
      (job) => job['state'] == 'completed',
    );
    report['same_uuid_resume'] = prepareId;
    report['prepare_received_requests'] =
        (report['received_http'] as List).length - beforeResume;
    final receivedOnce = <String, int>{};
    for (final request in (report['received_http'] as List).skip(
      beforeResume,
    )) {
      final signature = jsonEncode(request['fixture_input']);
      receivedOnce.update(signature, (count) => count + 1, ifAbsent: () => 1);
    }
    require(
      receivedOnce.isNotEmpty &&
          receivedOnce.values.every((count) => count == 1),
      'Known-NotSent resume duplicated an actual received operation',
    );
    report['resumed_received_each_input_once'] = true;
    await frame();
    await invokeActualButton(capture, ValueKey('open-job-$prepareId'));
    await waitIdle(controller);
    require(
      controller.sentences.first['translation'] != null,
      'Fixture translation not projected',
    );
    await screenshot('05-prepared-review');
    await controller.attachMedia(speech.path);
    require(
      controller.playback?['audio_path'] != null,
      'Shared audio asset missing',
    );
    nav.selectRoot(ShellPageId.study);
    report['phase'] = 'playback';
    await frame();
    if (nativeRanges) {
      await rangeValidation!.run(
        controller: controller,
        rawPlayer: rawPlayer,
        capture: capture,
      );
    } else {
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      await Future<void>.delayed(const Duration(milliseconds: 700));
      require(
        (controller.playback?['position_ms'] as num? ?? 0) > 0,
        'Actual playback clock did not advance',
      );
      if (controller.playback?['playing'] == true) {
        await invokeActualButton(capture, const ValueKey('play-pause'));
        await waitIdle(controller);
      }
    }
    report['playback_after_pause'] = controller.playback;
    report['phase'] = 'dictation';
    await frame();
    TextField? input;
    void findInput(Element element) {
      if (element.widget.key == const ValueKey('dictation-input')) {
        input = element.widget as TextField;
      }
      element.visitChildren(findInput);
    }

    findInput(capture.currentContext! as Element);
    require(input?.controller != null, 'Actual dictation field missing');
    input!.controller!.text = 'deliberately incorrect answer';
    await frame();
    await invokeActualButton(capture, const ValueKey('submit-dictation'));
    await waitIdle(controller);
    require(
      controller.score?['outcome'] == 'scored' && controller.reviews.isNotEmpty,
      'Actual dictation result or review entry missing',
    );
    report['dictation'] = controller.score;
    nav.selectRoot(ShellPageId.recall);
    report['phase'] = 'review';
    await screenshot('06-review-queue');
    await invokeActualButton(capture, const ValueKey('rate-good'));
    await waitIdle(controller);
    report['rating_notice'] = controller.notice;
    require(
      controller.notice == '复习记录已保存。',
      'Actual FSRS button did not persist',
    );
    report['source_unchanged'] =
        base64Encode(sourceBefore) == base64Encode(await speech.readAsBytes());
    require(report['source_unchanged'] == true, 'Source file changed');
    await controller.flushPlaybackProgress();
    report['pending_outbox'] = (await controller.outbox.pending())
        .map((p) => p.toJson())
        .toList();
    require(
      (report['pending_outbox'] as List).isEmpty,
      'Unresolved outbox intents remain',
    );
    final materialId = controller.materialId;
    report['phase'] = 'dispose_before_reopen';
    controller.dispose();
    await controller.device!.dispose();
    workspace = null;
    await native.closeSession();
    nativeOpen = false;
    final reopened = NativeWorkspaceApi();
    report['phase'] = 'reopen';
    await reopened.open('${root.path}/linewise.sqlite');
    nativeOpen = true;
    await reopened.configure(config, {
      'fixture-key': 'synthetic-fixture-credential',
    });
    final persisted = await reopened.query({
      'course': {'material_id': materialId},
    }) as Map;
    final original = await reopened.query({
      'queue_get': {'request_id': audioId},
    }) as Map;
    require(
      persisted['material_id'] == materialId &&
          original['state'] == 'completed',
      'Fresh native session lost the course or original completed task',
    );
    report['fresh_session_course'] = persisted;
    report['fresh_session_original_job'] = original;
    report['scope_completed'] = true;
    report['phase'] = 'complete';
  } catch (error, stack) {
    (report['errors'] as List).add('$error\n$stack');
  } finally {
    if (!groupGate.isCompleted) groupGate.complete();
    watchdog.cancel();
    workspace?.dispose();
    try {
      await workspace?.device?.dispose();
    } catch (error) {
      (report['errors'] as List).add('Device cleanup: $error');
    }
    if (nativeOpen) {
      try {
        await native.closeSession();
      } catch (error) {
        (report['errors'] as List).add('Session cleanup: $error');
      }
    }
    await server?.close(force: true);
    save();
    exit((report['errors'] as List).isEmpty ? 0 : 1);
  }
}
