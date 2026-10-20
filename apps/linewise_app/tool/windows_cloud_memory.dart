// Explicit complete-shell Windows diagnostic, never a product entry.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitType;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:uuid/uuid.dart';

import 'android_media_fixture.dart';
import 'native_validation.dart' show frame, invokeActualButton, waitIdle;
import 'processing_action_wait.dart';
import 'queue_acceptance_paths.dart';
import 'windows_cloud_memory_peer.dart'
    show cloudMemoryCredential, cloudMemoryFileBytes, cloudMemoryFollowerText;

const _root = String.fromEnvironment('LINEWISE_CLOUD_MEMORY_ROOT');
const _dll = String.fromEnvironment(
  'LINEWISE_CLOUD_MEMORY_DLL',
  defaultValue: 'D:/Projects/Linewise/target/cloud-spacing-patch-20261020-01/windows-frozen/linewise_ffi.dll',
);
const _input = String.fromEnvironment(
  'LINEWISE_CLOUD_MEMORY_INPUT',
  defaultValue: 'D:/Projects/Linewise/target/cloud-client-memory-20261020-01/four-hours-tone-pcm16.wav',
);
const _inputSha =
    '30c3adb61636da11cb317b7f4708f4212f6b40b6e5d522ca65c03ff59d3f8a19';
const _video =
    'D:/Projects/Linewise/target/cloud-client-memory-20261020-01/video-clock-h264-repeated-61s.mp4';
const _sourceSha = String.fromEnvironment('LINEWISE_CLOUD_MEMORY_SOURCE_SHA');

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  mediaCheck(Platform.isWindows, 'Windows diagnostic only');
  mediaCheck(
    RegExp(r'^[0-9a-f]{64}$').hasMatch(_sourceSha),
    'Explicit diagnostic source SHA required',
  );
  final root = await acceptanceDirectory(_root);
  final dll = await acceptanceLibrary(_dll, root);
  final ready = File('${root.path}/ready-to-reopen.json');
  final reopening = await ready.exists();
  final receipts = File('${root.path}/gui-receipts.jsonl');
  final peer = mediaMap(
    jsonDecode(await File('${root.path}/peer-ready.json').readAsString()),
  );
  mediaCheck(
    peer['expected_file_bytes'] == cloudMemoryFileBytes &&
        (peer['port'] as int) >= 1024,
    'Unexpected loopback peer',
  );
  final endpoint = 'http://127.0.0.1:${peer['port']}/eleven/file';
  mediaCheck(peer['endpoint'] == endpoint, 'Unexpected peer endpoint');
  if (!reopening) {
    mediaCheck(
      !await File('${root.path}/started.json').exists() &&
          !await File('${root.path}/linewise.sqlite').exists(),
      'Fresh private workspace required; unfinished run is not reseeded',
    );
    await mediaAtomicJson(File('${root.path}/started.json'), {
      'source_sha256': _sourceSha,
      'pid': pid,
      'dll_sha256': await mediaSha(dll),
      'input_sha256': _inputSha,
    });
  }
  await RustLib.init(externalLibrary: ExternalLibrary.open(dll.path));
  DeclaredMediaServer? semantics;
  if (!reopening) {
    semantics = await DeclaredMediaServer.start();
    final config = {
      ...semantics.config,
      'profiles': [
        ...(semantics.config['profiles'] as List),
        {
          'id': 'loopback-grouping',
          'endpoint':
              'http://127.0.0.1:${peer['port']}/follower/chat/completions',
          'model': 'declared-grouping-only',
          'credential_ref': 'declared-only',
          'timeout_ms': 10000,
        },
      ],
      'routes': {
        ...(semantics.config['routes'] as Map),
        'group_fragments': 'loopback-grouping',
      },
      'speech': {
        'schema_version': 1,
        'profiles': [
          {
            'id': 'loopback-file',
            'provider_id': 'elevenlabs',
            'model': 'scribe_v2',
            'endpoint': endpoint,
            'credential_refs': {'api_key': 'declared-only'},
            'options': {},
          },
        ],
        'routes': {
          'file_asr': {'kind': 'cloud', 'profile_id': 'loopback-file'},
          'dictation_asr': {'kind': 'disabled'},
        },
      },
    };
    await File('${root.path}/settings.json').writeAsString(
      jsonEncode({'services': config, 'preferences': <String, dynamic>{}}),
      flush: true,
    );
  }
  final nav = ShellNav()..selectRoot(ShellPageId.study);
  final capture = GlobalKey();
  late WorkspaceController controller;
  final device = MediaKitDevice(
    initialMuted: true,
    onEvent: (event) => controller.playbackEvent(event),
    onError: (error) => unawaited(
      appendReceipt(receipts, {'event': 'player_error', 'error': error}),
    ),
    onInvalidate: () => controller.invalidateDevicePlayback(),
  );
  final api = NativeWorkspaceApi(
    platformIsAndroid: false,
    closeNativeSession: () async {
      await appendReceipt(receipts, {
        'event': 'native_session_close_begin',
        'pid': pid,
      });
      await native.closeSession();
      await appendReceipt(receipts, {
        'event': 'native_session_closed',
        'pid': pid,
        'authority': 'successful Rust closeSession receipt',
      });
    },
  );
  controller = WorkspaceController(
    api: api,
    root: root,
    queueProcessing: true,
    device: device,
    cancelCurrent: api.cancel,
    loadSecrets: () async => {'declared-only': cloudMemoryCredential},
    outbox: RequestOutbox(
      Directory('${root.path}/outbox'),
      newId: const Uuid().v7,
    ),
  );
  String? previous;
  controller.addListener(() {
    final snapshot = {
      'queue_depth': controller.queueDepth,
      'jobs': controller.processingJobs,
      'queue_notice': controller.queueNotice,
      'notice': controller.notice,
      'playback': controller.playback,
    };
    final encoded = jsonEncode(snapshot);
    if (previous == encoded) return;
    previous = encoded;
    unawaited(
      appendReceipt(receipts, {'event': 'projection', 'pid': pid, ...snapshot}),
    );
  });
  runApp(
    MaterialApp(
      title: 'OMP Windows cloud memory - isolated fixture',
      debugShowCheckedModeBanner: false,
      theme: ShellTheme.dark(),
      home: KeyedSubtree(
        key: capture,
        child: ShellPage(workspace: controller, nav: nav),
      ),
    ),
  );
  unawaited(() async {
    try {
      await controller.start();
      mediaCheck(
        controller.ready && controller.serviceSettingsLoaded,
        'Private complete workspace did not start',
      );
      await frame();
      final run = _MemoryRun(root, controller, device, nav, capture, receipts);
      if (reopening) {
        await run.reopen(mediaMap(jsonDecode(await ready.readAsString())));
      } else {
        await run.firstPass();
      }
      await appendReceipt(receipts, {
        'event': 'normal_exit_requested',
        'pid': pid,
        'scope': 'Host must independently confirm actual process exit',
      });
      final response = await ServicesBinding.instance.exitApplication(
        AppExitType.cancelable,
      );
      await appendReceipt(receipts, {
        'event': 'exit_application_response',
        'pid': pid,
        'response': response.name,
        'scope': 'Diagnostic platform response only; host confirms bound PID exit and exit code',
      });
    } catch (error, stack) {
      await mediaAtomicJson(File('${root.path}/gui-error.json'), {
        'error': '$error',
        'stack': '$stack',
        'pid': pid,
        'reopening': reopening,
        'passed': false,
      });
      // This only releases the synthetic peer; it is not task-exit evidence.
      await File('${root.path}/release-first-response')
          .writeAsString('failure cleanup', flush: true);
      try {
        await controller.close();
      } catch (closeError) {
        await appendReceipt(receipts, {
          'event': 'cleanup_close_failed',
          'error': '$closeError',
        });
      }
    } finally {
      await semantics?.server.close(force: true);
    }
  }());
}

class _MemoryRun {
  _MemoryRun(
    this.root,
    this.c,
    this.player,
    this.nav,
    this.capture,
    this.receipts,
  );
  final Directory root;
  final WorkspaceController c;
  final MediaKitDevice player;
  final ShellNav nav;
  final GlobalKey capture;
  final File receipts;
  final clock = Stopwatch()..start();

  Future<void> phase(String name, Map<String, dynamic> facts) async {
    await appendReceipt(receipts, {
      'event': 'phase',
      'phase': name,
      'elapsed_ms': clock.elapsedMilliseconds,
      'pid': pid,
      'rss_bytes': ProcessInfo.currentRss,
      'max_rss_bytes': ProcessInfo.maxRss,
      ...facts,
    });
    await mediaAtomicJson(File('${root.path}/phase.json'), {
      'phase': name,
      'pid': pid,
      'elapsed_ms': clock.elapsedMilliseconds,
    });
  }

  Future<Map<String, dynamic>> job(String id) async => mediaMap(
    await c.api.query({
      'queue_get': {'request_id': id},
    }),
  );

  Future<Map<String, dynamic>> waitJob(
    String id,
    bool Function(Map<String, dynamic>) predicate,
  ) async {
    final wait = Stopwatch()..start();
    while (wait.elapsed < const Duration(minutes: 4)) {
      final current = await job(id);
      if (predicate(current)) return current;
      mediaCheck(
        ![
          'needs_manual',
          'awaiting_retry',
          'interrupted',
        ].contains(current['state']),
        'Unexpected task failure: $current',
      );
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    throw StateError('Original task did not reach expected state: $id');
  }

  Future<void> waitUploadComplete() async {
    final file = File('${root.path}/upload-complete.json');
    final waiting = Stopwatch()..start();
    while (waiting.elapsed < const Duration(minutes: 5)) {
      if (await file.exists()) {
        try {
          final value = mediaMap(jsonDecode(await file.readAsString()));
          mediaCheck(
            value['file_bytes'] == cloudMemoryFileBytes &&
                value['file_sha256'] == _inputSha,
            'Peer did not receive the complete four-hour file',
          );
          return;
        } on FormatException {
          /* Observe complete JSON on the next tick. */
        }
      }
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    throw StateError('Complete streaming upload was not observed');
  }

  Future<Map<String, dynamic>> properties() async => {
    for (final key in [
      'path',
      'current-tracks/audio/external-filename',
      'vid',
      'video-codec',
      'audio-pts',
      'time-pos',
      'pause',
      'speed',
      'volume',
      'mute',
    ])
      key: await player.readPlaybackProperty(key),
  };

  Future<void> playButton() async {
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(c);
    await player.flushCommands();
    await frame();
  }

  Future<void> verifyClock() async {
    final first = await properties();
    final before = double.tryParse(first['audio-pts'] as String? ?? '');
    mediaCheck(
      first['pause'] == 'no' &&
          double.tryParse(first['volume'] as String? ?? '') == 0,
      'Native playback is not playing at explicit zero player volume',
    );
    await Future<void>.delayed(const Duration(milliseconds: 400));
    final second = await properties();
    final after = double.tryParse(second['audio-pts'] as String? ?? '');
    mediaCheck(
      before != null && after != null && after > before,
      'Actual native audio clock did not advance',
    );
    await phase('clock_${clock.elapsedMilliseconds}', {
      'native_before': first,
      'native_after': second,
    });
  }

  Future<void> verifyCleanTrack(Map<String, dynamic> assets) async {
    final native = await properties();
    String normal(String value) {
      final uri = Uri.tryParse(value);
      final path = uri?.scheme == 'file'
          ? uri!.toFilePath(windows: true)
          : value;
      return path.replaceAll('\\', '/').toLowerCase();
    }

    final expected = normal(assets['clean_audio_path'] as String);
    final selected = [
      native['path'],
      native['current-tracks/audio/external-filename'],
    ].whereType<String>().map(normal);
    mediaCheck(
      selected.contains(expected),
      'Player did not actually select the declared clean audio: '
      'expected=${assets['clean_audio_path']}, '
      'path=${native['path']}, '
      'external=${native['current-tracks/audio/external-filename']}',
    );
    mediaCheck(
      native['vid'] != null &&
          native['vid'] != 'no' &&
          native['video-codec'] != null,
      'Declared video was not loaded',
    );
    await phase('clean_track_verified', {
      'native': native,
      'expected_clean_audio_path': assets['clean_audio_path'],
      'video_scope': 'Repeated color frames; PCM is a separate declared track',
    });
  }

  Future<Map<String, int>> peerCounts() async {
    final events =
        (await File('${root.path}/peer-receipts.jsonl').readAsLines())
            .where((line) => line.isNotEmpty)
            .map((line) => mediaMap(jsonDecode(line)))
            .toList();
    mediaCheck(
      !events.any((e) => e['event'] == 'peer_error'),
      'Loopback peer reported a failure',
    );
    return {
      'asr': events.where((e) => e['event'] == 'request_entered').length,
      'semantic': events
          .where((e) => e['event'] == 'semantic_request_entered')
          .length,
    };
  }

  Future<void> firstPass() async {
    final input = File(_input);
    mediaCheck(
      await input.length() == cloudMemoryFileBytes &&
          await mediaSha(input) == _inputSha,
      'Four-hour source identity differs',
    );
    await phase('baseline', {
      'source_bytes': cloudMemoryFileBytes,
      'source_sha256': _inputSha,
      'declared_tone_not_speech': true,
    });
    final spec = DeclaredMediaSpec(DeclaredMediaSpec.expected);
    final assetsRoot = Directory('${root.path}/declared-playback');
    final seedIds = <String, String>{};
    final material = await prepareDeclaredMedia(
      assetsRoot,
      spec,
      long: true,
      requestIds: seedIds,
    );
    final wav = File('${assetsRoot.path}/source.wav');
    final video = File(_video);
    mediaCheck(
      await mediaSha(video) ==
          'ecc98b08b940ddb78832c332e29f600d868f051495560a5af84bd4ed3757eb19',
      'Video fixture identity differs',
    );
    final assets = await attachDeclaredMedia(assetsRoot, material, wav, video);
    final oracle = verifyDeclaredPcm(
      await File(assets['raw_audio_path'] as String).readAsBytes(),
      await File(assets['clean_audio_path'] as String).readAsBytes(),
      mediaMap(assets['contract']),
    );
    mediaCheck(
      await mediaSha(File(assets['raw_audio_path'] as String)) !=
          await mediaSha(File(assets['clean_audio_path'] as String)),
      'Declared raw and clean audio must differ',
    );
    await c.openCourse(material);
    await c.playbackIntent({
      'mode': {'mode': 'continuous'},
    });
    nav.selectRoot(ShellPageId.study);
    await frame();
    await phase('assets_ready', {
      'material_id': material,
      'seed_request_ids': seedIds,
      'assets': assets,
      'pcm_oracle': oracle,
    });
    await playButton();
    await verifyClock();
    await verifyCleanTrack(assets);
    await c.importAudio(
      input.path,
      'en',
      displayName: 'Four-hour tone - streaming resource fixture',
    );
    final asrId = c.lastSubmittedJobId;
    mediaCheck(asrId != null, 'Long ASR admission missing');
    final followerFile = File('${root.path}/reading-follower.txt');
    await followerFile.writeAsString(cloudMemoryFollowerText, flush: true);
    await c.importSubtitle(
      followerFile.path,
      'en',
      displayName: 'Reading-only FIFO follower',
    );
    final follower = c.lastSubmittedJobId;
    mediaCheck(
      follower != null && follower != asrId,
      'FIFO follower admission missing',
    );
    final active = await waitJob(
      asrId!,
      (j) => j['state'] == 'active' && j['stage'] == 'asr',
    );
    mediaCheck(
      (await job(follower!))['state'] == 'queued',
      'Follower ran before original ASR exited',
    );
    nav.selectRoot(ShellPageId.study);
    await frame();
    if (c.playback?['playing'] != true) await playButton();
    await playButton();
    mediaCheck(
      await player.readPlaybackProperty('pause') == 'yes',
      'Actual pause was blocked by cloud ASR',
    );
    await playButton();
    final rates = <DropdownButton<double>>[];
    void visit(Element e) {
      if (e.widget is DropdownButton<double>) {
        rates.add(e.widget as DropdownButton<double>);
      }
      e.visitChildren(visit);
    }

    visit(capture.currentContext! as Element);
    mediaCheck(
      rates.length == 1 && rates.single.onChanged != null,
      'Actual study rate control missing: '
      'count=${rates.length}, ready=${c.ready}, busy=${c.busy}, '
      'enabled=${rates.length == 1 && rates.single.onChanged != null}',
    );
    rates.single.onChanged!(1.25);
    await frame();
    await waitIdle(c);
    await player.flushCommands();
    mediaCheck(
      double.tryParse(await player.readPlaybackProperty('speed') ?? '') == 1.25,
      'Native rate did not change',
    );
    await verifyClock();
    await phase('upload_playback_overlap', {
      'asr': active,
      'follower': await job(follower),
      'native': await properties(),
      'body_complete_at_observation': await File(
        '${root.path}/upload-complete.json',
      ).exists(),
      'actual_production_buttons': true,
    });
    await Future<void>.delayed(const Duration(seconds: 3));
    await waitUploadComplete();
    await c.refreshProcessing();
    nav.selectRoot(ShellPageId.progress);
    await frame();
    await invokeActualButton(capture, ValueKey('cancel-job-$asrId'));
    await waitProcessingAction(c, asrId);
    final cancelling = await waitJob(asrId, (j) => j['state'] == 'cancelling');
    mediaCheck(
      (await job(follower))['state'] == 'queued',
      'Follower ran before held response returned',
    );
    await phase('cancelling_response_held', {
      'asr': cancelling,
      'follower': await job(follower),
    });
    await Future<void>.delayed(const Duration(seconds: 3));
    mediaCheck(
      (await job(asrId))['state'] == 'cancelling' &&
          (await job(follower))['state'] == 'queued',
      'Cancel acknowledgement incorrectly released active slot',
    );
    await File('${root.path}/release-first-response')
        .writeAsString('cancel acknowledgement observed', flush: true);
    final stopped = await waitJob(asrId, (j) => j['state'] == 'cancelled');
    final completed = await waitJob(follower, (j) => j['state'] == 'completed');
    await c.refreshProcessing();
    mediaCheck(
      c.queueDepth == 0 && c.queueNotice == null,
      'Queue did not settle cleanly',
    );
    if (c.playback?['playing'] == true) {
      nav.selectRoot(ShellPageId.study);
      await frame();
      await playButton();
    }
    await c.openCourse(material);
    await c.playbackIntent({'pause': <String, dynamic>{}});
    await c.playbackIntent({
      'select': {'sentence_id': c.sentences.first['sentence_id']},
    });
    await phase('terminal_before_normal_close', {
      'asr': stopped,
      'follower': completed,
      'raw_persistence': 'Requires independent post-close SQLite audit',
    });
    await Future<void>.delayed(const Duration(seconds: 5));
    await phase('post_cancel_idle_before_close', {
      'asr': await job(asrId),
      'follower': await job(follower),
      'native': await properties(),
    });
    final counts = await peerCounts();
    mediaCheck(counts['asr'] == 1, 'Unexpected ASR redispatch');
    await mediaAtomicJson(File('${root.path}/ready-to-reopen.json'), {
      'material_id': material,
      'asr_request_id': asrId,
      'follower_request_id': follower,
      'seed_request_ids': seedIds,
      'expected_file_asr_requests': 1,
      'expected_tiny_semantic_requests': counts['semantic'],
      'source_sha256': _inputSha,
      'assets': assets,
    });
  }

  Future<void> reopen(Map<String, dynamic> original) async {
    final asr = await job(original['asr_request_id'] as String);
    final follower = await job(original['follower_request_id'] as String);
    mediaCheck(
      asr['state'] == 'cancelled' && follower['state'] == 'completed',
      'Cold reopen changed terminal jobs',
    );
    await c.openCourse(original['material_id'] as String);
    nav.selectRoot(ShellPageId.study);
    await frame();
    mediaCheck(
      c.playback?['playing'] != true,
      'Cold reopen unexpectedly started audio',
    );
    await playButton();
    await verifyClock();
    await playButton();
    await verifyCleanTrack(mediaMap(original['assets']));
    final counts = await peerCounts();
    final requests = counts['asr'];
    mediaCheck(
      requests == original['expected_file_asr_requests'] &&
          counts['semantic'] == original['expected_tiny_semantic_requests'],
      'Cold reopen dispatched an extra ASR or tiny semantic request',
    );
    await phase('cold_reopen_verified', {
      'asr': asr,
      'follower': follower,
      'file_asr_requests': requests,
      'native': await properties(),
    });
    await mediaAtomicJson(File('${root.path}/reopen-verified.json'), {
      'pid': pid,
      'asr_request_id': original['asr_request_id'],
      'follower_request_id': original['follower_request_id'],
      'file_asr_requests': requests,
      'normal_exit': 'Host must verify subsequent actual process exit',
      'passed': true,
    });
  }
}
