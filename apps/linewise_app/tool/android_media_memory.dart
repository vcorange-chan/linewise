/// Explicit Profile diagnostic. Default launches retain the product entrypoint.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/foundation.dart' show kProfileMode;
import 'package:flutter/services.dart';
import 'package:linewise_app/main.dart' as product;
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:path_provider/path_provider.dart';
import 'package:uuid/uuid.dart';

import 'android_media_fixture.dart';
import 'native_validation.dart' show frame, invokeActualButton, waitIdle;
import 'processing_action_wait.dart';

const _entryHash = String.fromEnvironment('LINEWISE_MEDIA_MEMORY_SOURCE_SHA');
const _modelHash =
    '422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898';
const _media = MethodChannel('dev.linewise/media');

String _nonce() => List.generate(
  16,
  (_) => Random.secure().nextInt(256).toRadixString(16).padLeft(2, '0'),
).join();

/// Host capture ACK is not native exit authority and never changes a task.
class MediaMilestones {
  MediaMilestones(this.root, this.run, this.runNonce, this.identities);
  final Directory root;
  final String run, runNonce;
  final Map<String, String> identities;
  var seq = 0;
  final phases = <String>[];
  Future<void> capture(String phase, Map<String, dynamic> facts) async {
    mediaCheck(!phases.contains(phase), 'Milestone phase reused');
    final nonce = _nonce();
    final request = <String, dynamic>{
      'schema_version': 1,
      'run_id': run,
      'run_nonce': runNonce,
      'seq': ++seq,
      'nonce': nonce,
      'phase': phase,
      'identities': identities,
      'facts': facts,
    };
    final immutable = File('${root.path}/milestone-$seq-$nonce.json');
    await immutable.create(exclusive: true);
    await immutable.writeAsString(jsonEncode(request), flush: true);
    final hash = await mediaSha(immutable);
    await mediaAtomicJson(File('${root.path}/milestone-request.json'), request);
    final ack = File('${root.path}/milestone-ack-$seq-$nonce.json');
    final clock = Stopwatch()..start();
    while (clock.elapsed < const Duration(seconds: 60)) {
      if (await ack.exists()) {
        Map<String, dynamic>? decoded;
        try {
          decoded = mediaMap(jsonDecode(await ack.readAsString()));
        } on FormatException {
          /* Host no-replace write may still be in progress. */
        }
        if (decoded != null) {
          final unavailable = decoded['status'] == 'unavailable';
          // Negative capture receipts still require all original bindings;
          // normalization is used only for validation before unconditional fail.
          verifyMediaAck(
            {...decoded, if (unavailable) 'status': 'captured'},
            request,
            hash,
          );
          if (unavailable) {
            throw StateError(
              'Host observation unavailable: ${decoded['reason']}',
            );
          }
          phases.add(phase);
          return;
        }
      }
      await Future<void>.delayed(const Duration(milliseconds: 75));
    }
    throw StateError('Host did not capture $phase');
  }
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final route = Uri.tryParse(
    WidgetsBinding.instance.platformDispatcher.defaultRouteName,
  );
  if (route?.path != '/media-memory') {
    await product.launch();
    return;
  }
  mediaCheck(
    Platform.isAndroid && kProfileMode,
    'Android Profile diagnostic only',
  );
  final q = route!.queryParameters;
  final run = q['run_id'] ?? '';
  final nonce = q['run_nonce'] ?? '';
  mediaCheck(
    RegExp(r'^[a-z0-9][a-z0-9_-]{0,63}$').hasMatch(run) &&
        RegExp(r'^[0-9a-f]{32}$').hasMatch(nonce),
    'Invalid fresh run binding',
  );
  final identities = <String, String>{
    for (final name in [
      'entry',
      'source',
      'video',
      'mpeg4',
      'long_video',
      'model',
      'fixture',
    ])
      '${name}_sha256': q['${name}_sha256'] ?? '',
  };
  mediaCheck(
    identities.values.every((s) => RegExp(r'^[0-9a-f]{64}$').hasMatch(s)) &&
        identities['entry_sha256'] == _entryHash &&
        _entryHash.isNotEmpty &&
        identities['model_sha256'] == _modelHash,
    'Compiled entry/model identity mismatch',
  );
  final support = await getApplicationSupportDirectory();
  final root = Directory('${support.path}/android-media-memory/$run');
  mediaCheck(await root.exists(), 'Host must stage fresh input root');
  for (final name in [
    'linewise.sqlite',
    'android_media_memory.json',
    'milestone-request.json',
    'started.json',
  ]) {
    mediaCheck(
      !await File('${root.path}/$name').exists(),
      'Old diagnostic output exists',
    );
  }
  await File('${root.path}/started.json').create(exclusive: true);
  await mediaAtomicJson(File('${root.path}/started.json'), {
    'run_id': run,
    'run_nonce': nonce,
  });
  final paths = <String, File>{};
  final supportCanonical = await support.resolveSymbolicLinks();
  for (final name in [
    'source',
    'video',
    'mpeg4',
    'long_video',
    'fixture',
    'model',
  ]) {
    final file = File(q['${name}_path'] ?? '');
    final canonical = await file.resolveSymbolicLinks();
    mediaCheck(
      canonical.startsWith('$supportCanonical/'),
      'Input not inside app support',
    );
    if (name != 'model') {
      mediaCheck(
        canonical.startsWith('${await root.resolveSymbolicLinks()}/'),
        'Input outside fresh root',
      );
    }
    mediaCheck(
      await mediaSha(file) == identities['${name}_sha256'],
      'Input hash mismatch: $name',
    );
    paths[name] = file;
  }
  final spec = DeclaredMediaSpec(
    mediaMap(jsonDecode(await paths['fixture']!.readAsString())),
  );
  final report = <String, dynamic>{
    'terminal': false,
    'run_id': run,
    'run_nonce': nonce,
    'identities': identities,
    'entrypoint': 'tool/android_media_memory.dart',
    'build_scope': 'explicit_profile_diagnostic',
    'isolated_workspace': root.path,
    'errors': <String>[],
    'player_errors': <String>[],
    'scope_completed': false,
    'session_closed': false,
    'asr_active_stop_reached': false,
    'declared_timing_fixture': true,
    'fixture_model_inferences': 0,
    'real_asr_source_kind': 'natural_course_excerpt',
    'real_model_sha256': _modelHash,
    'private_user_workspace_modified': false,
    'speaker_stop_accuracy_claimed': false,
    'aac_equals_declared_pcm_claimed': false,
    'native_stop_proof_from_host_ack': false,
    'jobs': <dynamic>[],
    'seed_request_ids': {
      'short': <String, String>{},
      'long': <String, String>{},
    },
    'codec': <String, dynamic>{},
  };
  final proof = File('${root.path}/android_media_memory.json');
  Future<void> save() => mediaAtomicJson(proof, report);
  final milestones = MediaMilestones(root, run, nonce, identities);
  final capture = GlobalKey(), videoKey = GlobalKey();
  final nav = ShellNav();
  WorkspaceController? owner;
  _VideoFrameDevice? playbackOwner;
  final playbackEvents = <Future<void>>{};
  DeclaredMediaServer? fixture;
  var opened = false;
  String? asrId;
  final errors = report['errors'] as List<String>;
  final watch = Stopwatch()..start();
  var expired = false;
  final originalFlutterError = FlutterError.onError;
  FlutterError.onError = (details) {
    errors.add('Flutter: ${details.exceptionAsString()}');
    originalFlutterError?.call(details);
  };
  final watchdog = Timer(const Duration(minutes: 8), () {
    expired = true;
    errors.add('Diagnostic exceeded bounded lifetime');
    // Do not invent an exit proof or change another UUID on timeout.
  });
  try {
    await RustLib.init();
    fixture = await DeclaredMediaServer.start();
    late WorkspaceController c;
    final rawPlayer = MediaKitDevice(
      onEvent: (event) {
        final pending = c.playbackEvent(event);
        playbackEvents.add(pending);
        return pending.whenComplete(() {
          playbackEvents.remove(pending);
        });
      },
      onInvalidate: () => c.invalidateDevicePlayback(),
      onError: (error) =>
          (report['player_errors'] as List).add(error.toString()),
    );
    playbackOwner = _VideoFrameDevice(rawPlayer, videoKey);
    c = WorkspaceController(
      api: NativeWorkspaceApi(),
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
      queueProcessing: true,
      device: playbackOwner,
    );
    owner = c;
    await c.start();
    opened = true;
    mediaCheck(c.ready, 'Shared workspace not ready');
    await c.api.configure(fixture.config, fixture.secrets);
    c.serviceConfig = fixture.config;
    c.preferences = {'android_whisper_model_path': paths['model']!.path};
    runApp(
      MaterialApp(
        initialRoute: '/',
        theme: ShellTheme.dark(),
        home: KeyedSubtree(
          key: capture,
          child: ShellPage(workspace: c, nav: nav),
        ),
      ),
    );
    await frame();
    await milestones.capture('baseline', {
      'workspace_ready': c.ready,
      'elapsed_ms': watch.elapsedMilliseconds,
    });

    final shortRoot = Directory('${root.path}/declared-short');
    final seedIds = report['seed_request_ids'] as Map;
    final shortId = await prepareDeclaredMedia(
      shortRoot,
      spec,
      long: false,
      requestIds: seedIds['short'] as Map<String, String>,
    );
    final longRoot = Directory('${root.path}/declared-long');
    final longId = await prepareDeclaredMedia(
      longRoot,
      spec,
      long: true,
      requestIds: seedIds['long'] as Map<String, String>,
    );
    report['declared_material_ids'] = [shortId, longId];
    final longAssets = await attachDeclaredMedia(
      root,
      longId,
      File('${longRoot.path}/source.wav'),
      paths['long_video']!,
    );
    report['long_assets'] = longAssets;
    report['long_pcm_oracle'] = verifyDeclaredPcm(
      await File(longAssets['raw_audio_path'] as String).readAsBytes(),
      await File(longAssets['clean_audio_path'] as String).readAsBytes(),
      mediaMap(longAssets['contract']),
    );
    final byCodec = <String, Map<String, dynamic>>{};
    for (final codec in ['mpeg4', 'h264']) {
      final source = paths[codec == 'h264' ? 'video' : 'mpeg4']!;
      final assets = await attachDeclaredMedia(
        root,
        shortId,
        File('${shortRoot.path}/source.wav'),
        source,
      );
      byCodec[codec] = assets;
      report[codec == 'h264' ? 'assets' : 'mpeg4_assets'] = assets;
      report['${codec}_pcm_oracle'] = verifyDeclaredPcm(
        await File(assets['raw_audio_path'] as String).readAsBytes(),
        await File(assets['clean_audio_path'] as String).readAsBytes(),
        mediaMap(assets['contract']),
      );
    }
    await save();
    await milestones.capture('assets_ready', {
      'actual_shared_render': true,
      'declared_word_times': true,
      'material_ids': [shortId, longId],
      'long_duration_ms': 61000,
      'raw_clean_same_frames': true,
    });

    Future<Map<String, dynamic>> properties() async => {
      for (final name in [
        'path',
        'vid',
        'video-codec',
        'video-params',
        'current-vo',
        'track-list',
        'current-tracks/audio/external-filename',
        'audio-pts',
        'time-pos',
        'pause',
        'speed',
      ])
        name: await rawPlayer.readPlaybackProperty(name),
      'projection': c.playback,
    };
    Future<void> playButton() async {
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(c);
      await rawPlayer.flushCommands();
    }

    // Attach current asset version before opening its cached playback projection.
    for (final codec in ['mpeg4', 'h264']) {
      final source = paths[codec == 'h264' ? 'video' : 'mpeg4']!;
      final assets = await attachDeclaredMedia(
        root,
        shortId,
        File('${shortRoot.path}/source.wav'),
        source,
      );
      byCodec[codec] = assets;
      report[codec == 'h264' ? 'assets' : 'mpeg4_assets'] = assets;
      await c.openCourse(shortId);
      nav.selectRoot(ShellPageId.study);
      await frame();
      for (final clean in [false, true]) {
        final phase = '${clean ? 'clean' : 'raw'}_video_$codec';
        final result = <String, dynamic>{};
        try {
          await c.playbackIntent({
            'mode': {'mode': clean ? 'intensive' : 'continuous'},
          });
          await c.playbackIntent({
            'select': {'sentence_id': c.sentences.first['sentence_id']},
          });
          await playButton();
          await Future<void>.delayed(const Duration(milliseconds: 150));
          result['playing_properties'] = await properties();
          if (c.playback?['playing'] == true) await playButton();
          final props = await properties();
          result['paused_properties'] = props;
          try {
            final bytes = await rawPlayer.captureVideoFrame().timeout(
              const Duration(seconds: 5),
            );
            if (bytes != null) {
              await File('${root.path}/$phase-native-frame.png')
                  .writeAsBytes(bytes, flush: true);
              result['native_frame_bytes'] = bytes.length;
            }
          } catch (error) {
            // The host independently captures the actual composed display.
            result['native_frame_unavailable'] = error.toString();
          }
          final box = videoKey.currentContext?.findRenderObject() as RenderBox?;
          if (box != null && box.hasSize) {
            final origin = box.localToGlobal(Offset.zero);
            result['video_rect_logical'] = {
              'x': origin.dx,
              'y': origin.dy,
              'width': box.size.width,
              'height': box.size.height,
            };
          }
          mediaCheck(
            props['vid'] != null && props['vid'] != 'no',
            '$codec no visible video track',
          );
          final tracks = jsonDecode(props['track-list'] as String) as List;
          final selected = tracks
              .where((t) => t['type'] == 'audio' && t['selected'] == true)
              .toList();
          mediaCheck(
            selected.length == 1 && selected.single['external'] == true,
            'Original video internal audio was not replaced by one external track',
          );
          final expected =
              assets[clean ? 'clean_audio_path' : 'raw_audio_path'] as String;
          mediaCheck(
            (props['current-tracks/audio/external-filename'] as String?) ==
                    expected ||
                (props['current-tracks/audio/external-filename'] as String?) ==
                    Uri.file(expected).toString(),
            'Selected external audio does not match actual renderer track',
          );
          mediaCheck(
            await mediaSha(source) ==
                identities[codec == 'h264' ? 'video_sha256' : 'mpeg4_sha256'],
            'Original video changed',
          );
          result['route_verified'] = true;
        } catch (error) {
          result['error'] = error.toString();
          errors.add('$phase: $error');
        }
        (report['codec'] as Map)[phase] = result;
        await save();
        await milestones.capture(phase, result);
      }
    }

    await c.openCourse(longId);
    nav.selectRoot(ShellPageId.study);
    await frame();
    await c.playbackIntent({
      'mode': {'mode': 'continuous'},
    });
    // Actual production input owns focus and the real Android IME.
    final fields = <Element>[];
    void findInput(Element element) {
      if (element.widget.key == const ValueKey('dictation-input')) {
        fields.add(element);
      }
      element.visitChildren(findInput);
    }

    findInput(capture.currentContext! as Element);
    mediaCheck(fields.length == 1, 'Actual dictation input missing/ambiguous');
    await Scrollable.ensureVisible(fields.single, duration: Duration.zero);
    await frame();
    // TextField may manage its own FocusNode: EditableTextState owns the actual one.
    void focusEditable(Element element) {
      if (element is StatefulElement && element.state is EditableTextState) {
        (element.state as EditableTextState).requestKeyboard();
      }
      element.visitChildren(focusEditable);
    }

    mediaCheck(fields.single.mounted, 'Dictation input changed before focus');
    focusEditable(fields.single);
    await Future<void>.delayed(const Duration(milliseconds: 500));
    await frame();
    final context = capture.currentContext!;
    if (!context.mounted) throw StateError('Diagnostic page unmounted');
    final mq = MediaQuery.of(context);
    final layout = {
      'logical_width': mq.size.width,
      'logical_height': mq.size.height,
      'device_pixel_ratio': mq.devicePixelRatio,
      'view_insets_bottom': mq.viewInsets.bottom,
      'text_scale_16': mq.textScaler.scale(16),
      'keyboard_requested': true,
      'actual_narrow_hardware_claimed': false,
    };
    report['layout'] = layout;
    await milestones.capture('layout', layout);
    mediaCheck(mq.viewInsets.bottom > 0, 'Actual keyboard did not open');
    FocusManager.instance.primaryFocus?.unfocus();
    await SystemChannels.textInput.invokeMethod<void>('TextInput.hide');
    await frame();
    await c.playbackIntent({
      'select': {'sentence_id': c.sentences.first['sentence_id']},
    });
    await playButton();
    await c.importAudio(paths['source']!.path, 'en');
    asrId = c.lastSubmittedJobId;
    mediaCheck(asrId != null, 'Real ASR ACK missing');
    report['asr_request_id'] = asrId;
    Future<Map<String, dynamic>> job() async => mediaMap(
      await c.api.query({
        'queue_get': {'request_id': asrId},
      }),
    );
    Future<Map<String, dynamic>> waitJob(
      bool Function(Map<String, dynamic>) done,
    ) async {
      final clock = Stopwatch()..start();
      String? old;
      while (clock.elapsed < const Duration(minutes: 3)) {
        mediaCheck(!expired, 'Diagnostic lifetime expired');
        final current = await job();
        final sig =
            '${current['state']}:${current['stage']}:${current['revision']}';
        if (sig != old) {
          old = sig;
          (report['jobs'] as List).add({
            'elapsed_ms': watch.elapsedMilliseconds,
            ...current,
          });
          await save();
        }
        if (done(current)) return current;
        mediaCheck(
          ![
            'completed',
            'needs_manual',
            'awaiting_retry',
            'cancelled',
          ].contains(current['state']),
          'Original ASR ended before active Stop scenario: $sig',
        );
        await Future<void>.delayed(const Duration(milliseconds: 50));
      }
      throw StateError('Original ASR projection timed out');
    }

    final active = await waitJob(
      (j) => j['state'] == 'active' && j['stage'] == 'asr',
    );
    // Active/asr may still mean model load. The host captures the existing
    // numeric next_start trace for this UUID before the actual controls run.
    await milestones.capture('asr_next_observed', {
      'original_request_id': asrId,
      'job': active,
      'observation_only_not_task_permission': true,
    });
    final inference = await job();
    mediaCheck(
      inference['state'] == 'active' && inference['stage'] == 'asr',
      'Original ASR ended before playback overlap controls',
    );
    nav.selectRoot(ShellPageId.study);
    await frame();
    mediaCheck(
      c.playback?['playing'] == true,
      'Preloaded playback not active during ASR',
    );
    // Pause, play and rate are invoked on the actual production controls.
    await playButton();
    final paused = await rawPlayer.readPlaybackProperty('pause');
    mediaCheck(paused == 'yes', 'Active ASR blocked actual pause');
    await playButton();
    final rates = <DropdownButton<double>>[];
    void findRate(Element e) {
      if (e.widget is DropdownButton<double>) {
        rates.add(e.widget as DropdownButton<double>);
      }
      e.visitChildren(findRate);
    }

    findRate(capture.currentContext! as Element);
    mediaCheck(
      rates.length == 1 && rates.single.onChanged != null,
      'Actual rate control missing',
    );
    rates.single.onChanged!(1.25);
    await waitIdle(c);
    await rawPlayer.flushCommands();
    final playing = await properties();
    mediaCheck(
      double.tryParse(playing['speed'] as String? ?? '') == 1.25 &&
          playing['pause'] == 'no',
      'Active ASR blocked actual play/rate',
    );
    final clockBefore = double.tryParse(playing['audio-pts'] as String? ?? '');
    await Future<void>.delayed(const Duration(milliseconds: 100));
    final clockAfter = double.tryParse(
      await rawPlayer.readPlaybackProperty('audio-pts') ?? '',
    );
    mediaCheck(
      clockBefore != null && clockAfter != null && clockAfter > clockBefore,
      'Actual audio clock did not advance during ASR',
    );
    await milestones.capture('asr_active_playing', {
      'job_before': active,
      'job_after': await job(),
      'paused_native_pause': paused,
      'playing_properties': playing,
      'captured_original_request_id': asrId,
      'actual_production_buttons': true,
      'native_audio_pts_before': clockBefore,
      'native_audio_pts_after': clockAfter,
    });
    final beforeStop = await job();
    mediaCheck(
      beforeStop['state'] == 'active' && beforeStop['stage'] == 'asr',
      'ASR completed before Stop',
    );
    await c.refreshProcessing();
    nav.selectRoot(ShellPageId.progress);
    await frame();
    await invokeActualButton(capture, ValueKey('cancel-job-$asrId'));
    report['asr_active_stop_reached'] = true;
    await waitProcessingAction(c, asrId!);
    await milestones.capture('stop_requested', {
      'original_request_id': asrId,
      'before': beforeStop,
      'after_ack': await job(),
    });
    final stopped = await waitJob((j) => j['state'] == 'cancelled');
    // Refresh drives the production runtime's idle ownership release. No explicit stop here.
    await c.refreshProcessing();
    await frame();
    report['cancelled_job'] = stopped;
    await milestones.capture('native_idle_before_cleanup', {
      'original_request_id': asrId,
      'job': stopped,
      'explicit_stop_native_runtime_called': false,
      'native_exit_authority': 'shared queue Cancelled after native stop receipts; host OS independently observes',
    });
    await Future<void>.delayed(const Duration(seconds: 10));
    await c.refreshProcessing();
    await milestones.capture('post_cancel_idle', {
      'original_request_id': asrId,
      'job': await job(),
      'explicit_stop_native_runtime_called': false,
    });
    mediaCheck(fixture.errors.isEmpty, 'Loopback fixture failed');
    report['http_fixture_calls'] = fixture.calls;
    report['scope_completed'] =
        errors.isEmpty && (report['player_errors'] as List).isEmpty;
    await save();
    await milestones.capture('terminal_before_cleanup', {
      'scope_completed': report['scope_completed'],
      'explicit_stop_native_runtime_called': false,
      'phase_count': milestones.phases.length + 1,
    });
  } catch (error, stack) {
    errors.add('$error\n$stack');
  } finally {
    watchdog.cancel();
    // All observations precede this explicit cleanup. Original UUID only.
    if (owner != null && asrId != null) {
      try {
        final value = mediaMap(
          await owner.api.query({
            'queue_get': {'request_id': asrId},
          }),
        );
        if ([
          'queued',
          'active',
          'restoring',
          'cancelling',
        ].contains(value['state'])) {
          await owner.processingAction(value, 'cancel');
        }
      } catch (error) {
        errors.add('Original task cleanup: $error');
      }
    }
    owner?.dispose();
    try {
      await playbackOwner?.dispose();
    } catch (error) {
      errors.add('Player cleanup: $error');
    }
    try {
      // Disposing the player stops new events; already admitted callbacks may
      // still append a bookmark after awaiting device.apply(). Join them before
      // draining the existing write chain and closing the shared session.
      while (playbackEvents.isNotEmpty) {
        await Future.wait(
          playbackEvents.toList().map(
            (pending) => pending.catchError((Object error) {
              errors.add('Playback callback cleanup: $error');
            }),
          ),
        );
      }
      await owner?.flushPlaybackProgress();
    } catch (error) {
      errors.add('Playback progress cleanup: $error');
    }
    if (opened) {
      try {
        await native.closeSession();
        report['session_closed'] = true;
      } catch (error) {
        errors.add('Session cleanup: $error');
      }
    }
    try {
      report['explicit_final_cleanup_idle_stop'] = await _media
          .invokeMethod<bool>('stopNativeRuntime');
    } catch (error) {
      errors.add('Explicit final service cleanup: $error');
    }
    await fixture?.server.close(force: true);
    FlutterError.onError = originalFlutterError;
    report['phases'] = milestones.phases;
    report['elapsed_ms'] = watch.elapsedMilliseconds;
    report['terminal'] = true;
    if ((report['player_errors'] as List).isNotEmpty) {
      errors.add('Unclassified native player errors retained in player_errors');
    }
    if (errors.isNotEmpty) report['scope_completed'] = false;
    await save();
  }
}

class _VideoFrameDevice implements PlaybackDevice {
  _VideoFrameDevice(this.inner, this.videoKey);
  final MediaKitDevice inner;
  final GlobalKey videoKey;
  Future<void>? _disposed;
  @override
  Future<void> apply(Map<String, dynamic> view) => inner.apply(view);
  @override
  Widget buildVideo() =>
      SizedBox.expand(key: videoKey, child: inner.buildVideo());
  @override
  Future<void> dispose() => _disposed ??= inner.dispose();
}
