/// Explicit, independent-package Profile diagnostic. No model or vendor calls.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter/foundation.dart' show kProfileMode;
import 'package:flutter/material.dart';
import 'package:path_provider/path_provider.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

import 'android_media_fixture.dart';
import 'android_media_memory.dart' show MediaMilestones;
import 'native_validation.dart' show frame, invokeActualButton, waitIdle;
import 'processing_action_wait.dart';

const cloudMemoryPackage = 'dev.linewise.linewise_app.cloudmemory';
const _entryHash = String.fromEnvironment('LINEWISE_CLOUD_MEMORY_SOURCE_SHA');
const cloudMemoryBytes = 460800044;
const _followerText = 'Controlled follower reading draft.';

class _FinalDigest implements Sink<Digest> {
  Digest? value;
  @override
  void add(Digest digest) => value = digest;
  @override
  void close() {}
}

/// One real multipart request. Gates only schedule this diagnostic's captures;
/// they never authorize queue settlement or native exit.
class CloudMemoryServer {
  CloudMemoryServer._(this.server, this.responseBytes) {
    server.listen(_serve);
  }
  final HttpServer server;
  final List<int> responseBytes;
  final uploadObserved = Completer<void>();
  final allowUpload = Completer<void>();
  final uploadComplete = Completer<void>();
  final allowResponse = Completer<void>();
  final responseClosed = Completer<void>();
  final errors = <String>[];
  int asrRequests = 0, followerRequests = 0, receivedBytes = 0;
  int maximumChunkBytes = 0;
  String? multipartSha256;
  bool responseReturned = false;

  static Future<CloudMemoryServer> start(List<int> response) async =>
      CloudMemoryServer._(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
        response,
      );
  Map<String, dynamic> get facts => {
    'asr_requests': asrRequests,
    'follower_requests': followerRequests,
    'multipart_bytes': receivedBytes,
    'maximum_stream_chunk_bytes': maximumChunkBytes,
    'multipart_sha256': multipartSha256,
    'upload_complete': uploadComplete.isCompleted,
    'response_released': allowResponse.isCompleted,
    'response_returned': responseReturned,
    'errors': errors,
  };
  void release() {
    if (!allowUpload.isCompleted) allowUpload.complete();
    if (!allowResponse.isCompleted) allowResponse.complete();
  }

  Future<void> _serve(HttpRequest request) async {
    var closed = false;
    try {
      mediaCheck(
        request.connectionInfo?.remoteAddress.isLoopback == true,
        'Only same-device loopback traffic is allowed',
      );
      if (request.uri.path == '/follower/chat/completions') {
        followerRequests++;
        mediaCheck(followerRequests == 1, 'Unexpected follower redispatch');
        final wire = mediaMap(
          jsonDecode(await utf8.decoder.bind(request).join()),
        );
        final body = mediaMap(
          jsonDecode((wire['messages'] as List).last['content'] as String),
        );
        mediaCheck(
          body['operation'] == 'group_fragments' &&
              body['mode'] == 'untimed_text' &&
              body['text'] == _followerText,
          'Unexpected follower request',
        );
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {
                  'content': jsonEncode({
                    'sentences': [_followerText],
                  }),
                },
              },
            ],
          }),
        );
        return;
      }
      asrRequests++;
      mediaCheck(
        asrRequests == 1 &&
            request.method == 'POST' &&
            request.uri.path == '/v1/speech-to-text' &&
            request.headers.contentType?.mimeType == 'multipart/form-data' &&
            request.contentLength > cloudMemoryBytes,
        'Unexpected multipart upload',
      );
      // Bounded chunked SHA, shared dependency already locked for dev tools.
      // No whole-file list or child checksum process is retained. This hashes
      // multipart wire, not PCM.
      final result = _FinalDigest();
      final checksum = sha256.startChunkedConversion(result);
      var sinceYield = 0;
      await for (final chunk in request) {
        receivedBytes += chunk.length;
        if (chunk.length > maximumChunkBytes) maximumChunkBytes = chunk.length;
        checksum.add(chunk);
        if (!uploadObserved.isCompleted && receivedBytes >= 16 * 1024 * 1024) {
          uploadObserved.complete();
          await allowUpload.future;
        }
        sinceYield += chunk.length;
        if (sinceYield >= 1024 * 1024) {
          sinceYield = 0;
          await Future<void>.delayed(const Duration(milliseconds: 35));
        }
      }
      checksum.close();
      final hash = result.value.toString();
      mediaCheck(
        RegExp(r'^[0-9a-f]{64}$').hasMatch(hash) &&
            receivedBytes == request.contentLength,
        'Incomplete multipart upload',
      );
      multipartSha256 = hash;
      uploadComplete.complete();
      await allowResponse.future;
      request.response.headers.contentType = ContentType.json;
      request.response.add(responseBytes);
      await request.response.close();
      closed = true;
      responseReturned = true;
    } catch (error) {
      errors.add(error.toString());
      request.response.statusCode = 500;
    } finally {
      if (!closed) await request.response.close();
      if (request.uri.path != '/follower/chat/completions') {
        if (!uploadObserved.isCompleted) uploadObserved.complete();
        if (!uploadComplete.isCompleted) uploadComplete.complete();
        if (!responseClosed.isCompleted) responseClosed.complete();
      }
    }
  }
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  mediaCheck(
    Platform.isAndroid && kProfileMode,
    'Explicit Android Profile only',
  );
  final route = Uri.parse(
    WidgetsBinding.instance.platformDispatcher.defaultRouteName,
  );
  mediaCheck(
    route.path == '/cloud-memory',
    'Explicit /cloud-memory route required',
  );
  final q = route.queryParameters;
  final run = q['run_id'] ?? '', nonce = q['run_nonce'] ?? '';
  mediaCheck(
    RegExp(r'^[a-z0-9][a-z0-9_-]{0,63}$').hasMatch(run) &&
        RegExp(r'^[0-9a-f]{32}$').hasMatch(nonce),
    'Fresh run binding required',
  );
  final identities = <String, String>{
    'entry_sha256': q['entry_sha256'] ?? '',
    'source_sha256': q['source_sha256'] ?? '',
    'video_sha256': q['video_sha256'] ?? '',
  };
  mediaCheck(
    _entryHash.isNotEmpty &&
        identities['entry_sha256'] == _entryHash &&
        identities.values.every((s) => RegExp(r'^[0-9a-f]{64}$').hasMatch(s)),
    'Compiled entry and source identities required',
  );
  final support = await getApplicationSupportDirectory();
  final canonicalSupport = await support.resolveSymbolicLinks();
  mediaCheck(
    canonicalSupport.contains('/$cloudMemoryPackage/'),
    'Formal product package is forbidden',
  );
  final root = Directory('${support.path}/android-cloud-memory/$run');
  mediaCheck(
    await root.exists(),
    'Host must stage the fresh private input root',
  );
  final source = File('${root.path}/four-hours.wav');
  mediaCheck(
    await source.length() == cloudMemoryBytes &&
        await mediaSha(source) == identities['source_sha256'],
    'Staged input mismatch',
  );
  final video = File('${root.path}/video.mp4');
  mediaCheck(
    await mediaSha(video) == identities['video_sha256'],
    'Staged video mismatch',
  );
  for (final name in [
    'linewise.sqlite',
    'started.json',
    'report.json',
    'milestone-request.json',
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
  final report = <String, dynamic>{
    'run_id': run,
    'run_nonce': nonce,
    'identities': identities,
    'package': cloudMemoryPackage,
    'terminal': false,
    'scope_completed': false,
    'session_closed': false,
    'worker_exit_confirmed_by_close_session': false,
    'errors': <String>[],
    'player_errors': <String>[],
    'input_bytes': cloudMemoryBytes,
    'input_frames': 230400000,
    'video_audio_sample_identity_claimed': false,
    'video_scope':
        '61s H264 pictures plus independent declared processed PCM track',
    'input_duration_ms': 14400000,
    'input_kind': 'generated_repeated_tone_not_natural_speech',
    'provider_requests_external': 0,
    'model_inferences': 0,
    'process_volume_changed': true,
    'device_system_volume_changed': false,
    'scope': 'Profile full App loopback upload/cancel/playback resource observation; not Release peak or ASR quality',
    'seed_request_ids': <String, String>{},
  };
  final errors = report['errors'] as List<String>;
  final proof = File('${root.path}/report.json');
  Future<void> save() => mediaAtomicJson(proof, report);
  final milestones = MediaMilestones(root, run, nonce, identities);
  final capture = GlobalKey();
  final nav = ShellNav();
  final callbacks = <Future<void>>{};
  WorkspaceController? owner;
  MediaKitDevice? player;
  DeclaredMediaServer? semantics;
  CloudMemoryServer? cloud;
  String? originalId;
  final watch = Stopwatch()..start();
  Future<void> phase(String name, Map<String, dynamic> facts) async {
    await save();
    await milestones.capture(name, {
      ...facts,
      'elapsed_ms': watch.elapsedMilliseconds,
    });
  }

  try {
    await RustLib.init();
    semantics = await DeclaredMediaServer.start();
    final response = File('${root.path}/loopback-asr-response.json');
    await response.writeAsString(
      jsonEncode({
        'language_code': 'en',
        'text': 'Controlled fixture.',
        'words': [
          {'type': 'word', 'text': 'Controlled', 'start': 0.1, 'end': 0.3},
          {'type': 'spacing', 'text': ' ', 'start': 0.3, 'end': 0.3},
          {'type': 'word', 'text': 'fixture.', 'start': 0.3, 'end': 0.5},
        ],
      }),
      flush: true,
    );
    report['asr_response_sha256'] = await mediaSha(response);
    cloud = await CloudMemoryServer.start(await response.readAsBytes());
    late WorkspaceController c;
    final rawPlayer = MediaKitDevice(
      initialMuted: true,
      onEvent: (event) {
        final task = c.playbackEvent(event);
        callbacks.add(task);
        return task.whenComplete(() => callbacks.remove(task));
      },
      onInvalidate: () => c.invalidateDevicePlayback(),
      onError: (error) =>
          (report['player_errors'] as List).add(error.toString()),
    );
    player = rawPlayer;
    final api = NativeWorkspaceApi(
      closeNativeSession: () async {
        await native.closeSession();
        report['worker_exit_confirmed_by_close_session'] = true;
      },
    );
    c = WorkspaceController(
      api: api,
      root: root,
      queueProcessing: true,
      device: rawPlayer,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
    );
    owner = c;
    await c.start();
    mediaCheck(c.ready, 'Workspace not ready');
    final settingsWait = Stopwatch()..start();
    while (!c.serviceSettingsLoaded || c.serviceSettingsLoading) {
      mediaCheck(
        settingsWait.elapsed < const Duration(seconds: 15),
        'Initial settings did not settle',
      );
      await Future<void>.delayed(const Duration(milliseconds: 25));
    }
    await api.configure(semantics.config, semantics.secrets);
    c.serviceConfig = semantics.config;
    runApp(
      MaterialApp(
        theme: ShellTheme.dark(),
        home: KeyedSubtree(
          key: capture,
          child: ShellPage(workspace: c, nav: nav),
        ),
      ),
    );
    await frame();
    final seed = Directory('${root.path}/declared-playback');
    final id = await prepareDeclaredMedia(
      seed,
      DeclaredMediaSpec(DeclaredMediaSpec.expected),
      long: true,
      requestIds: report['seed_request_ids'] as Map<String, String>,
    );
    final pcm = File('${seed.path}/source.wav');
    report['playback_assets'] = await attachDeclaredMedia(root, id, pcm, video);
    await c.openCourse(id);
    nav.selectRoot(ShellPageId.study);
    await frame();
    await c.playbackIntent({
      'mode': {'mode': 'continuous'},
    });
    Future<void> playButton() async {
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(c);
      await rawPlayer.flushCommands();
      await frame();
    }

    Future<Map<String, dynamic>> exercisePlayback() async {
      nav.selectRoot(ShellPageId.study);
      await frame();
      await c.playbackIntent({
        'select': {'sentence_id': c.sentences.first['sentence_id']},
      });
      if (c.playback?['playing'] != true) await playButton();
      await Future<void>.delayed(const Duration(milliseconds: 300));
      mediaCheck(
        double.tryParse(await rawPlayer.readPlaybackProperty('volume') ?? '') ==
            0,
        'The diagnostic player must remain at volume zero',
      );
      await playButton();
      mediaCheck(
        await rawPlayer.readPlaybackProperty('pause') == 'yes',
        'Native pause unconfirmed',
      );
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
        'Actual rate control missing: count=${rates.length}, '
        'ready=${c.ready}, busy=${c.busy}, '
        'enabled=${rates.where((rate) => rate.onChanged != null).length}',
      );
      rates.single.onChanged!(1.25);
      await frame();
      await waitIdle(c);
      await rawPlayer.flushCommands();
      final before = await rawPlayer.readAudioClockMs();
      await Future<void>.delayed(const Duration(milliseconds: 250));
      final after = await rawPlayer.readAudioClockMs();
      mediaCheck(
        before != null &&
            after != null &&
            after > before &&
            await rawPlayer.readPlaybackProperty('pause') == 'no' &&
            double.tryParse(
                  await rawPlayer.readPlaybackProperty('speed') ?? '',
                ) ==
                1.25,
        'Actual playback clock/state did not advance',
      );
      final nativeVideo = await rawPlayer.readPlaybackProperty('vid');
      mediaCheck(
        nativeVideo != null && nativeVideo != 'no',
        'Real video track missing',
      );
      return {
        'native_video_track': nativeVideo,
        'native_video_codec': await rawPlayer.readPlaybackProperty(
          'video-codec',
        ),
        'native_external_audio': await rawPlayer.readPlaybackProperty(
          'current-tracks/audio/external-filename',
        ),
        'native_clock_before_ms': before,
        'native_clock_after_ms': after,
        'native_volume': await rawPlayer.readPlaybackProperty('volume'),
        'native_mute': await rawPlayer.readPlaybackProperty('mute'),
        'shared_playing': c.playback?['playing'],
        'actual_buttons': true,
      };
    }

    await exercisePlayback();
    await playButton();
    await Future<void>.delayed(const Duration(seconds: 2));
    await phase('baseline', {'player_warmed_and_paused': true});
    final config = <String, dynamic>{
      ...semantics.config,
      'profiles': [
        ...semantics.config['profiles'] as List,
        {
          'id': 'memory-follower',
          'endpoint':
              'http://127.0.0.1:${cloud.server.port}/follower/chat/completions',
          'model': 'declared-follower-not-a-model',
          'credential_ref': 'memory-only',
          'timeout_ms': 30000,
        },
      ],
      'routes': {
        ...semantics.config['routes'] as Map,
        'group_fragments': 'memory-follower',
      },
      'speech': {
        'schema_version': 1,
        'profiles': [
          {
            'id': 'memory-file',
            'provider_id': 'elevenlabs',
            'model': 'scribe_v2',
            'endpoint':
                'http://127.0.0.1:${cloud.server.port}/v1/speech-to-text',
            'credential_refs': {'api_key': 'memory-only'},
            'options': <String, dynamic>{},
          },
        ],
        'routes': {
          'file_asr': {'kind': 'cloud', 'profile_id': 'memory-file'},
          'dictation_asr': {'kind': 'disabled'},
        },
      },
    };
    await api.configure(config, {
      ...semantics.secrets,
      'memory-only': 'synthetic-loopback-only',
    });
    c.serviceConfig = config;
    await c.importAudio(
      source.path,
      'en',
      displayName: 'Four-hour declared transport fixture',
    );
    originalId = c.lastSubmittedJobId;
    mediaCheck(originalId != null, 'Original cloud task ACK missing');
    final cloudId = originalId!;
    report['cloud_request_id'] = cloudId;
    Future<Map<String, dynamic>> job(String key) async => mediaMap(
      await api.query({
        'queue_get': {'request_id': key},
      }),
    );
    await cloud.uploadObserved.future.timeout(const Duration(minutes: 6));
    mediaCheck(
      cloud.errors.isEmpty && !cloud.uploadComplete.isCompleted,
      'Upload overlap was not reached',
    );
    await phase('upload_playing', {
      'job': await job(cloudId),
      'transport': cloud.facts,
      'playback': await exercisePlayback(),
    });
    cloud.allowUpload.complete();
    await cloud.uploadComplete.future.timeout(const Duration(minutes: 5));
    mediaCheck(
      cloud.errors.isEmpty && !cloud.allowResponse.isCompleted,
      'Response wait overlap was not reached',
    );
    await phase('waiting_playing', {
      'job': await job(cloudId),
      'transport': cloud.facts,
      'playback': await exercisePlayback(),
    });
    final follower = File('${root.path}/follower.txt');
    await follower.writeAsString(_followerText, flush: true);
    await c.importSubtitle(
      follower.path,
      'en',
      displayName: 'Queued reading follower',
    );
    final followerId = c.lastSubmittedJobId!;
    report['follower_request_id'] = followerId;
    mediaCheck(
      followerId != cloudId && (await job(followerId))['state'] == 'queued',
      'Follower did not remain behind original request',
    );
    nav.selectRoot(ShellPageId.progress);
    await c.refreshProcessing();
    await frame();
    await invokeActualButton(capture, ValueKey('cancel-job-$cloudId'));
    await frame();
    await waitProcessingAction(c, cloudId);
    final cancelling = await job(cloudId);
    mediaCheck(
      cancelling['state'] == 'cancelling' &&
          (await job(followerId))['state'] == 'queued' &&
          cloud.followerRequests == 0,
      'Cancellation released the slot before transport returned',
    );
    await phase('cancelling', {
      'job': cancelling,
      'follower': await job(followerId),
      'transport': cloud.facts,
      'actual_progress_stop': true,
    });
    cloud.allowResponse.complete();
    await cloud.responseClosed.future.timeout(const Duration(seconds: 30));
    final settled = Stopwatch()..start();
    while (true) {
      await c.refreshProcessing();
      if ((await job(cloudId))['state'] == 'cancelled' &&
          (await job(followerId))['state'] == 'completed') {
        break;
      }
      mediaCheck(
        settled.elapsed < const Duration(seconds: 45),
        'Queue did not settle',
      );
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    report['cancelled_job'] = await job(cloudId);
    report['completed_follower'] = await job(followerId);
    // A complete simple TXT sentence can finish deterministically in Rust;
    // the follower need not call the optional grouping model at all.
    mediaCheck(
      cloud.responseReturned &&
          cloud.asrRequests == 1 &&
          (cloud.followerRequests == 0 || cloud.followerRequests == 1) &&
          cloud.errors.isEmpty,
      'Fixture transport failed: ${jsonEncode(cloud.facts)}',
    );
    await phase('idle_0', {
      'transport': cloud.facts,
      'native_cleanup_requested_explicitly': false,
    });
    await Future<void>.delayed(const Duration(seconds: 10));
    await c.refreshProcessing();
    await phase('idle_10', {'transport': cloud.facts});
    await Future<void>.delayed(const Duration(seconds: 20));
    await c.refreshProcessing();
    await phase('idle_30', {'transport': cloud.facts});
    report['post_cancel_playback'] = await exercisePlayback();
    await playButton();
    while (callbacks.isNotEmpty) {
      await Future.wait(callbacks.toList());
    }
    await c.flushPlaybackProgress();
    await c.close();
    report['session_closed'] = true;
    await phase('session_closed', {
      'worker_exit_authority': 'successful Rust closeSession receipt',
      'native_player_destructor_completion_claimed': false,
    });
    report['scope_completed'] = true;
  } catch (error, stack) {
    errors.add('$error\n$stack');
  } finally {
    cloud?.release();
    if (owner != null && !owner.closing && originalId != null) {
      try {
        final job = mediaMap(
          await owner.api.query({
            'queue_get': {'request_id': originalId},
          }),
        );
        if ([
          'queued',
          'active',
          'restoring',
          'cancelling',
        ].contains(job['state'])) {
          report['failure_cleanup_cancel_requested'] = true;
          await owner.processingAction(job, 'cancel');
        }
      } catch (error) {
        errors.add('Task cleanup: $error');
      }
    }
    if (owner != null && report['session_closed'] != true) {
      try {
        await owner.close();
        report['session_closed'] = true;
      } catch (error) {
        errors.add('Session cleanup: $error');
      }
    }
    owner?.dispose();
    if (owner == null) await player?.dispose();
    await cloud?.server.close(force: true);
    await semantics?.server.close(force: true);
    report['transport'] = cloud?.facts;
    report['semantic_fixture_calls'] = semantics?.calls;
    report['phases'] = milestones.phases;
    report['elapsed_ms'] = watch.elapsedMilliseconds;
    if ((report['player_errors'] as List).isNotEmpty) {
      errors.add('Native player errors retained');
    }
    if (errors.isNotEmpty) report['scope_completed'] = false;
    report['terminal'] = true;
    await save();
  }
}
