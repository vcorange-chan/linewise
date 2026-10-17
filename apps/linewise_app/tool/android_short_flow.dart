/// A merged diagnostic entrypoint. Ordinary launches use the production app.
/// /short-flow explicitly opts into an isolated, real Android queue/UI run.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/main.dart' as product;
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
import 'windows_short_flow.dart' show AudioDiagnosticDevice;
import 'processing_action_wait.dart';

const media = MethodChannel('dev.linewise/media');

class _EndedReplyLost implements Exception {
  const _EndedReplyLost();
  @override
  String toString() => 'diagnostic_ended_reply_lost_after_shared_commit';
}

/// Only the opt-in range diagnostic loses a reply, after the real Rust call.
class _RangeProofApi extends NativeWorkspaceApi {
  _RangeProofApi(this.observeEnded);
  final Future<void> Function(Map request, Map response, bool dropped)
  observeEnded;
  bool loseNextEnded = false;
  int droppedReplies = 0;

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    final response = await super.query(command);
    final playback = command['playback'];
    if (playback is Map &&
        playback['intent'] is Map &&
        (playback['intent'] as Map)['ended'] is Map) {
      final dropped = loseNextEnded;
      if (dropped) {
        loseNextEnded = false;
        droppedReplies++;
      }
      await observeEnded(playback, response as Map, dropped);
      if (dropped) throw const _EndedReplyLost();
    }
    return response;
  }
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final route = Uri.tryParse(
    WidgetsBinding.instance.platformDispatcher.defaultRouteName,
  );
  if (route?.path != '/short-flow') {
    await product.launch();
    return;
  }
  require(Platform.isAndroid, 'This explicit route is Android-only');
  final id = route!.queryParameters['run_id'] ?? 'android-short-01';
  require(
    RegExp(r'^[a-z0-9][a-z0-9_-]{0,63}$').hasMatch(id),
    'Invalid proof ID',
  );
  final filename =
      route.queryParameters['filename'] ?? 'OMP-short-synthetic-speech.wav';
  require(
    RegExp(r'^[A-Za-z0-9_-]+\.wav$').hasMatch(filename),
    'Invalid test-copy name',
  );
  final sourceKind = route.queryParameters['source_kind'] ?? 'synthetic_tts';
  require(
    ['synthetic_tts', 'natural_course_excerpt'].contains(sourceKind),
    'Unknown source kind',
  );
  final rangeOption = route.queryParameters['native_ranges'];
  require(
    rangeOption == null || rangeOption == 'true' || rangeOption == 'false',
    'Invalid native_ranges option',
  );
  final nativeRanges = rangeOption == 'true';
  final support = await getApplicationSupportDirectory();
  final root = await Directory('${support.path}/android-short-proofs/$id')
      .create(recursive: true);
  require(
    !await File('${root.path}/linewise.sqlite').exists(),
    'Use a fresh proof ID',
  );
  final report = <String, dynamic>{
    'run_id': id,
    'diagnostic_entrypoint': 'tool/android_short_flow.dart',
    'default_entrypoint_delegates_to_product_launch': true,
    'source_kind': sourceKind,
    'saf_test_copy': filename,
    'external_semantic_service': false,
    'semantic_replies': 'explicit_on_device_http_fixture',
    'native_ranges': nativeRanges,
    'functional_v3_accepted': false,
    'scope_limits': [
      'No five-material human listening',
      'No active ASR cancel or kill recovery',
      'No external model semantic quality',
      'Audio-only screenshot presentation; no video proof',
    ],
    'screenshots': <String>[],
    'jobs': <dynamic>[],
    'http': <dynamic>[],
    'errors': <String>[],
    'phase': 'startup',
  };
  final proof = File('${root.path}/android_short_flow.json');
  void save() => proof.writeAsStringSync(
    const JsonEncoder.withIndent('  ').convert(report),
    flush: true,
  );
  final clock = Stopwatch()..start();
  final gate = Completer<void>();
  final entered = Completer<void>();
  WorkspaceController? workspace;
  HttpServer? server;
  var opened = false;
  var terminal = false;
  final capture = GlobalKey();
  final nav = ShellNav();
  final watchdog = Timer(const Duration(minutes: 10), () {
    (report['errors'] as List).add('Android diagnostic watchdog expired');
    save();
    exit(2);
  });
  FlutterError.onError = (error) {
    (report['errors'] as List).add(
      '${error.exceptionAsString()}\n${error.stack}',
    );
    save();
    FlutterError.presentError(error);
  };

  ButtonStyleButton? buttonWithLabel(String text) {
    ButtonStyleButton? result;
    void visit(Element element) {
      final widget = element.widget;
      if (widget is ButtonStyleButton &&
          widget.child is Text &&
          (widget.child as Text).data == text) {
        result = widget;
      }
      element.visitChildren(visit);
    }

    if (capture.currentContext != null) {
      visit(capture.currentContext! as Element);
    }
    return result;
  }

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
      save();
    } finally {
      image.dispose();
    }
  }

  try {
    final model = File('${support.path}/media-proof/ggml-model.bin');
    final synthetic = File('${support.path}/media-proof/hello-🌍.wav');
    require(
      await model.exists() && await synthetic.exists(),
      'Pre-staged private model/fixture missing',
    );
    report['private_model_path'] = model.path;
    report['private_model_bytes'] = await model.length();
    report['queued_cancel_source_kind'] = 'synthetic_tts_private_fixture';
    void listen(HttpServer host) {
      host.listen((request) async {
        try {
          final envelope =
              jsonDecode(await utf8.decoder.bind(request).join()) as Map;
          final input = jsonDecode(
            (envelope['messages'] as List).last['content'] as String,
          ) as Map;
          final operation = input['operation'];
          (report['http'] as List).add({
            'elapsed_ms': clock.elapsedMilliseconds,
            'input': input,
          });
          dynamic reply;
          if (operation == 'group_fragments') {
            if (!entered.isCompleted) {
              entered.complete();
            }
            await gate.future;
            reply = {
              'groups': [
                for (var i = 0; i < (input['cues'] as List).length; i++) [i],
              ],
            };
          } else if (operation == 'rewrite_sentence') {
            final raw = input['sentence']['raw_text'] as String;
            reply = {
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
          } else if (operation == 'verify_equivalence') {
            reply = {'verdict': 'pass'};
          } else if (operation == 'translate') {
            reply = {'translation': '明确本机 HTTP 夹具译文'};
          } else {
            throw StateError('Unexpected fixture operation');
          }
          request.response.headers.contentType = ContentType.json;
          request.response.write(
            jsonEncode({
              'choices': [
                {
                  'finish_reason': 'stop',
                  'message': {'content': jsonEncode(reply)},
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
    listen(server);
    await RustLib.init();
    late WorkspaceController controller;
    final rangeProof = <String, dynamic>{
      'ended_deliveries': <dynamic>[],
      'restarts': <dynamic>[],
      'expected_faults': <String>[],
      'mode_rate_trigger': 'shared_playback_intent',
      'loop_play_pause_trigger': 'actual_study_page_buttons',
      'human_listening': false,
    };
    if (nativeRanges) report['native_range_functional'] = rangeProof;
    final rawPlayer = MediaKitDevice(
      nativeRanges: nativeRanges,
      onEvent: (event) => controller.playbackEvent(event),
      onInvalidate: () => controller.invalidateDevicePlayback(),
      onError: (error) {
        if (nativeRanges && error is _EndedReplyLost) {
          (rangeProof['expected_faults'] as List).add(error.toString());
        } else {
          (report['errors'] as List).add(
            'Player during ${report['phase']}: $error',
          );
        }
        save();
      },
    );
    final device = AudioDiagnosticDevice(rawPlayer);
    final api = nativeRanges
        ? _RangeProofApi((request, response, dropped) async {
            (rangeProof['ended_deliveries'] as List).add({
              'issued': request,
              'shared_result': response,
              'reply_deliberately_lost': dropped,
              'native_eof': await rawPlayer.readPlaybackProperty('eof-reached'),
              'native_position': await rawPlayer.readPlaybackProperty(
                'time-pos',
              ),
            });
            save();
          })
        : NativeWorkspaceApi();
    controller = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
      queueProcessing: true,
      device: device,
    );
    workspace = controller;
    await controller.start();
    opened = true;
    require(controller.ready, 'Rust workspace failed to open');
    final services = {
      'profiles': [
        for (final name in ['android-fixture', 'android-verifier'])
          {
            'id': name,
            'endpoint': 'http://127.0.0.1:$port/chat/completions',
            'model': '$name-explicit-test',
            'credential_ref': 'fixture-key',
            'timeout_ms': 60000,
          },
      ],
      'routes': {
        'group_fragments': 'android-fixture',
        'rewrite_sentence': 'android-fixture',
        'verify_equivalence': 'android-verifier',
        'translate': 'android-fixture',
      },
    };
    await controller.api.configure(services, {
      'fixture-key': 'synthetic-fixture-credential',
    });
    controller.serviceConfig = services;
    controller.preferences = {'android_whisper_model_path': model.path};
    runApp(
      MaterialApp(
        initialRoute: '/',
        theme: ShellTheme.dark(),
        home: RepaintBoundary(
          key: capture,
          child: ShellPage(workspace: controller, nav: nav),
        ),
      ),
    );
    await frame();
    nav.selectRoot(ShellPageId.import);
    await frame();
    report['phase'] = 'saf';
    await File('${root.path}/host-request.json').writeAsString(
      jsonEncode({
        'action': 'select_saf_media',
        'filename': filename,
        'run_id': id,
      }),
      flush: true,
    );
    save();
    await invokeActualButton(capture, const ValueKey('choose-media'));
    final picker = Stopwatch()..start();
    while (buttonWithLabel('无字幕 · 本地识别')?.onPressed == null &&
        picker.elapsed < const Duration(minutes: 2)) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      WidgetsBinding.instance.scheduleFrame();
    }
    final importButton = buttonWithLabel('无字幕 · 本地识别');
    require(
      importButton?.onPressed != null,
      'Real SAF result did not reveal the import button',
    );
    report['actual_saf_selection_and_import_button'] = true;
    final ack = Stopwatch()..start();
    report['phase'] = 'asr';
    importButton!.onPressed!();
    await waitIdle(controller);
    final audioId = controller.lastSubmittedJobId;
    require(
      audioId != null,
      'Actual import button did not receive an original job ACK',
    );
    report['audio_request_id'] = audioId;
    report['admission_ack_elapsed_ms'] = ack.elapsedMilliseconds;
    final ownedInputs = await Directory('${root.path}/imports')
        .list()
        .where((item) => item is File)
        .cast<File>()
        .toList();
    require(
      ownedInputs.length == 1,
      'SAF did not produce exactly one owned input',
    );
    final ownedSource = ownedInputs.single;
    report['saf_owned_source_path'] = ownedSource.path;
    report['saf_owned_source_bytes'] = await ownedSource.length();

    final observed = <String, String>{};
    Future<Map<String, dynamic>> waitJob(
      String jobId,
      bool Function(Map job) done,
    ) async {
      final elapsed = Stopwatch()..start();
      while (elapsed.elapsed < const Duration(minutes: 4)) {
        final job = Map<String, dynamic>.from(
          await controller.api.query({
            'queue_get': {'request_id': jobId},
          }) as Map,
        );
        final signature = '${job['revision']}:${job['stage']}';
        if (observed[jobId] != signature) {
          observed[jobId] = signature;
          (report['jobs'] as List).add({
            'observed_elapsed_ms': clock.elapsedMilliseconds,
            ...job,
          });
          save();
        }
        if (done(job)) {
          await controller.refreshProcessing();
          return job;
        }
        if ([
          'awaiting_retry',
          'needs_manual',
          'cancelled',
        ].contains(job['state'])) {
          throw StateError('Original task stopped: ${jsonEncode(job)}');
        }
        await Future<void>.delayed(const Duration(milliseconds: 60));
      }
      throw StateError('Original task projection timed out: $jobId');
    }

    await waitJob(audioId!, (job) => job['stage'] == 'asr');
    await screenshot('01-native-asr-stage');
    await controller.importAudio(synthetic.path, 'en');
    final cancelledId = controller.lastSubmittedJobId!;
    final queued = await controller.api.query({
      'queue_get': {'request_id': cancelledId},
    }) as Map;
    require(queued['state'] == 'queued', 'Second task is not queued');
    await controller.refreshProcessing();
    await frame();
    await invokeActualButton(capture, ValueKey('cancel-job-$cancelledId'));
    report['queued_cancel'] = await waitJob(
      cancelledId,
      (job) => job['state'] == 'cancelled',
    );
    await screenshot('02-queued-cancelled');
    await entered.future.timeout(const Duration(minutes: 4));
    gate.complete();
    report['audio_completed'] = await waitJob(
      audioId,
      (job) => job['state'] == 'completed',
    );
    await frame();
    await invokeActualButton(capture, ValueKey('open-job-$audioId'));
    await waitIdle(controller);
    require(
      controller.sentences.isNotEmpty,
      'Native ASR result has no sentences',
    );
    report['asr_course'] = controller.course;
    await screenshot('03-native-asr-result');
    await server.close(force: true);
    server = null;
    report['phase'] = 'prepare';
    nav.selectRoot(ShellPageId.review);
    await frame();
    await invokeActualButton(capture, const ValueKey('prepare-course'));
    await waitIdle(controller);
    final prepareId = controller.lastSubmittedJobId!;
    report['prepare_not_sent'] = await waitJob(
      prepareId,
      (job) =>
          job['state'] == 'awaiting_retry' &&
          job['failure']?['code'] == 'provider_not_sent',
    );
    nav.selectRoot(ShellPageId.progress);
    await screenshot('04-prepare-not-sent');
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
    listen(server);
    await invokeActualButton(capture, ValueKey('resume-job-$prepareId'));
    await waitProcessingAction(controller, prepareId);
    report['prepare_completed'] = await waitJob(
      prepareId,
      (job) => job['state'] == 'completed',
    );
    await frame();
    await invokeActualButton(capture, ValueKey('open-job-$prepareId'));
    await waitIdle(controller);
    await screenshot('05-prepared-review');
    report['phase'] = 'audio_attachment';
    await controller.attachMedia(ownedSource.path);
    require(
      controller.playback?['audio_path'] != null,
      'Shared learning audio was not prepared',
    );
    report['phase'] = 'playback';
    nav.selectRoot(ShellPageId.study);
    await frame();
    if (nativeRanges) {
      report['phase'] = 'native_range_functional';
      await controller.playbackIntent({
        'mode': {'mode': 'intensive'},
      });
      await frame();
      final sentence = controller.currentSentence!;
      final start = sentence['start_ms'] as int;
      final end = sentence['end_ms'] as int;
      require(end > start, 'Current sentence has no nonempty native range');
      final rangeDuration = Duration(milliseconds: end - start);
      final loop = buttonWithLabel('循环本句');
      require(loop?.onPressed != null, 'Actual loop button is unavailable');
      loop!.onPressed!();
      await waitIdle(controller);
      require(
        controller.playback?['play_until_ms'] == end,
        'Shared state did not issue the whole current sentence',
      );
      final rangeApi = api as _RangeProofApi;
      rangeApi.loseNextEnded = true;
      final initialGeneration = controller.playback!['generation'] as int;
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      final observedGenerations = <int>{};
      final loopDeadline = Stopwatch()..start();
      while (observedGenerations.length < 3 &&
          loopDeadline.elapsed <
              rangeDuration * 6 + const Duration(seconds: 30)) {
        final view = Map<String, dynamic>.from(controller.playback!);
        final generation = view['generation'] as int;
        final position = double.tryParse(
          await rawPlayer.readPlaybackProperty('time-pos') ?? '',
        );
        final eof = await rawPlayer.readPlaybackProperty('eof-reached');
        final pause = await rawPlayer.readPlaybackProperty('pause');
        // A real EOF must have reached Rust for this generation to count as a
        // completed loop. Select/mode/play generations do not prove a rewind.
        final deliveries = rangeProof['ended_deliveries'] as List;
        final fromEnd = deliveries.any(
          (dynamic item) =>
              item['shared_result']['generation'] == generation &&
              item['shared_result']['playing'] == true &&
              item['native_eof'] == 'yes' &&
              position != null &&
              position <
                  (double.tryParse(item['native_position'] as String? ?? '') ??
                      -1),
        );
        if (generation > initialGeneration &&
            fromEnd &&
            view['playing'] == true &&
            eof == 'no' &&
            pause == 'no' &&
            position != null &&
            position * 1000 >= start &&
            position * 1000 < end &&
            observedGenerations.add(generation)) {
          (rangeProof['restarts'] as List).add({
            'generation': generation,
            'shared_position_ms': view['position_ms'],
            'native_position_seconds': position,
            'native_eof': eof,
            'native_pause': pause,
            'issued_start_ms': start,
            'issued_end_ms': end,
          });
          save();
        }
        await Future<void>.delayed(const Duration(milliseconds: 40));
      }
      require(
        observedGenerations.length >= 3,
        'Three real native EOF/restart generations were not observed',
      );
      require(
        rangeApi.droppedReplies == 1 &&
            (rangeProof['expected_faults'] as List).length == 1,
        'Exactly one committed Ended reply was not lost/recovered as intended',
      );
      require(
        controller.playback?['playing'] == true,
        'Loop stopped before the actual pause action',
      );
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      await rawPlayer.flushCommands();
      final paused = Map<String, dynamic>.from(controller.playback!);
      final pausedPosition = await rawPlayer.readPlaybackProperty('time-pos');
      final pausedGeneration = paused['generation'];
      final pauseDeadline = Stopwatch()..start();
      while (pauseDeadline.elapsed <
          rangeDuration + const Duration(milliseconds: 100)) {
        require(
          controller.playback?['playing'] == false &&
              controller.playback?['generation'] == pausedGeneration &&
              await rawPlayer.readPlaybackProperty('pause') == 'yes',
          'Paused native loop restarted or changed generation',
        );
        await Future<void>.delayed(const Duration(milliseconds: 80));
      }
      rangeProof['pause_holds_for_whole_issued_range'] = true;
      rangeProof['paused_projection'] = paused;
      rangeProof['paused_native_position_before'] = pausedPosition;
      rangeProof['paused_native_position_after'] = await rawPlayer
          .readPlaybackProperty('time-pos');
      await frame();
      final cancelLoop = buttonWithLabel('取消循环');
      require(
        cancelLoop?.onPressed != null,
        'Actual cancel-loop button unavailable',
      );
      cancelLoop!.onPressed!();
      await waitIdle(controller);
      await controller.playbackIntent({
        'mode': {'mode': 'continuous'},
      });
      await controller.playbackIntent({
        'rate': {'rate': 1.25},
      });
      require(
        controller.playback?['mode'] == 'continuous' &&
            controller.playback?['play_until_ms'] ==
                controller.sentences.last['end_ms'] &&
            controller.playback?['rate'] == 1.25,
        'Shared cancel-loop/continuous/rate state was not applied',
      );
      await frame();
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      final nativeEnd = double.tryParse(
        await rawPlayer.readPlaybackProperty('end') ?? '',
      );
      require(
        nativeEnd != null &&
            (nativeEnd * 1000).round() == controller.playback?['play_until_ms'],
        'Native full-course range was not restored after cancelling loop',
      );
      require(
        await rawPlayer.readPlaybackProperty('speed') == '1.250000' ||
            double.tryParse(
                  await rawPlayer.readPlaybackProperty('speed') ?? '',
                ) ==
                1.25,
        'Native speed was not changed to the issued rate',
      );
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      require(
        controller.playback?['playing'] == false &&
            await rawPlayer.readPlaybackProperty('pause') == 'yes',
        'Continuous playback did not remain paused',
      );
      rangeProof['continuous_after_cancel_loop'] = controller.playback;
      rangeProof['scope_completed'] = true;
      save();
    } else {
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      await Future<void>.delayed(const Duration(milliseconds: 700));
      require(
        (controller.playback?['position_ms'] as num? ?? 0) > 0,
        'Actual audio clock did not advance',
      );
      if (controller.playback?['playing'] == true) {
        await invokeActualButton(capture, const ValueKey('play-pause'));
        await waitIdle(controller);
      }
    }
    report['playback_after_pause'] = controller.playback;
    report['phase'] = 'dictation';
    await frame();
    TextField? field;
    void findField(Element element) {
      if (element.widget.key == const ValueKey('dictation-input')) {
        field = element.widget as TextField;
      }
      element.visitChildren(findField);
    }

    findField(capture.currentContext! as Element);
    require(field?.controller != null, 'Actual dictation input is missing');
    field!.controller!.text = 'deliberately incorrect answer';
    await frame();
    await invokeActualButton(capture, const ValueKey('submit-dictation'));
    await waitIdle(controller);
    require(
      controller.score?['outcome'] == 'scored' && controller.reviews.isNotEmpty,
      'Dictation/review was not saved',
    );
    report['dictation'] = controller.score;
    report['phase'] = 'review';
    nav.selectRoot(ShellPageId.recall);
    await screenshot('06-review-queue');
    await invokeActualButton(capture, const ValueKey('rate-good'));
    await waitIdle(controller);
    require(
      controller.notice == '复习记录已保存。',
      'Actual good-rating button did not save',
    );
    report['rating_notice'] = controller.notice;
    await controller.flushPlaybackProgress();
    final exported = await controller.exportCourse();
    report['course_export_path'] = exported.path;
    final materialId = controller.materialId;
    report['phase'] = 'closing';
    controller.dispose();
    await device.dispose();
    workspace = null;
    await native.closeSession();
    opened = false;
    final reopened = NativeWorkspaceApi();
    await reopened.open('${root.path}/linewise.sqlite');
    opened = true;
    await reopened.configure(services, {
      'fixture-key': 'synthetic-fixture-credential',
    });
    report['reopened_course'] = await reopened.query({
      'course': {'material_id': materialId},
    });
    report['reopened_original_job'] = await reopened.query({
      'queue_get': {'request_id': audioId},
    });
    report['scope_completed'] = true;
    report['phase'] = 'complete';
  } catch (error, stack) {
    (report['errors'] as List).add('$error\n$stack');
  } finally {
    if (!gate.isCompleted) {
      gate.complete();
    }
    watchdog.cancel();
    workspace?.dispose();
    try {
      await workspace?.device?.dispose();
    } catch (error) {
      (report['errors'] as List).add('Device cleanup: $error');
    }
    if (opened) {
      try {
        await native.closeSession();
      } catch (error) {
        (report['errors'] as List).add('Rust close: $error');
      }
    }
    try {
      report['idle_native_runtime_stopped'] = await media.invokeMethod<bool>(
        'stopNativeRuntime',
      );
    } catch (error) {
      (report['errors'] as List).add('Native service cleanup: $error');
    }
    await server?.close(force: true);
    terminal = true;
    report['terminal'] = terminal;
    save();
    exit((report['errors'] as List).isEmpty ? 0 : 1);
  }
}
