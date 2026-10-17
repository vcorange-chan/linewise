import 'dart:convert';
import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

import '../tool/android_media_fixture.dart';

void main() {
  test('digest parser excludes hash-looking path components and refuses multiple digest lines', () {
    final hash = List.filled(64, 'a').join();
    final pathHash = List.filled(64, 'b').join();
    expect(
      parseMediaSha(
        'SHA256 hash of C:\\assets\\$pathHash\\raw.wav:\n$hash\nCertUtil: completed\n',
        android: false,
      ),
      hash,
    );
    expect(
      parseMediaSha(
        '$hash  /data/user/0/app/files/$pathHash/raw.wav\n',
        android: true,
      ),
      hash,
    );
    expect(
      () =>
          parseMediaSha('SHA256 hash of C:\\$hash\\raw.wav\n', android: false),
      throwsStateError,
    );
    expect(
      () => parseMediaSha('$hash\n$pathHash\n', android: false),
      throwsStateError,
    );
    expect(
      () => parseMediaSha('$hash  /a\n$pathHash  /b\n', android: true),
      throwsStateError,
    );
  });
  final spec = DeclaredMediaSpec(Map.of(DeclaredMediaSpec.expected));
  final contract = <String, dynamic>{
    'source_pcm_samples': 16000,
    'rendered_pcm_samples': 16000,
    'sample_rate_hz': 16000,
    'mute_spans': {
      'spans': [
        {'start_ms': 50, 'end_ms': 250, 'reason': 'filler'},
      ],
    },
  };
  test('sample oracle refuses identical tracks, absent plan and nonzero mute payload', () {
    final raw = spec.wav(long: false);
    expect(() => verifyDeclaredPcm(raw, raw, contract), throwsStateError);
    final clean = Uint8List.fromList(raw);
    for (var i = 320; i < 4480; i++) {
      clean[44 + i * 2] = 0;
      clean[45 + i * 2] = 0;
    }
    expect(verifyDeclaredPcm(raw, clean, contract)['zero_samples'], 3200);
    final bad = Uint8List.fromList(clean)..[44 + 1600 * 2] = 1;
    expect(() => verifyDeclaredPcm(raw, bad, contract), throwsStateError);
    final outside = Uint8List.fromList(clean)..[44 + 8000 * 2] = 1;
    expect(() => verifyDeclaredPcm(raw, outside, contract), throwsStateError);
    expect(
      () => verifyDeclaredPcm(raw, clean, {
        ...contract,
        'mute_spans': {'spans': []},
      }),
      throwsStateError,
    );
    expect(
      () => verifyDeclaredPcm(raw, clean, {
        ...contract,
        'rendered_pcm_samples': 1,
      }),
      throwsStateError,
    );
  });
  test(
    'capture ACK rejects stale nonce/hash/run/identity without granting stop',
    () {
      final request = <String, dynamic>{
        'run_id': 'fresh',
        'run_nonce': 'r',
        'seq': 1,
        'nonce': 'n',
        'phase': 'baseline',
        'identities': {'a': '1', 'b': '2'},
      };
      final ack = <String, dynamic>{
        ...request,
        'schema_version': 1,
        'status': 'captured',
        'request_sha256': 'hash',
        'host_observation_id': '001-baseline',
        'identities': {'b': '2', 'a': '1'},
      };
      verifyMediaAck(ack, request, 'hash');
      for (final change in [
        {'nonce': 'old'},
        {'run_nonce': 'old'},
        {'request_sha256': 'old'},
        {
          'identities': {'a': 'changed', 'b': '2'},
        },
        {'status': 'stopped'},
      ]) {
        expect(
          () => verifyMediaAck({...ack, ...change}, request, 'hash'),
          throwsStateError,
        );
      }
    },
  );
  test('declared fixture exact spec and long duration are explicit', () {
    expect(spec.wav(long: true).length, 44 + 976000 * 2);
    expect((spec.response(long: true)['segments'] as List).length, 13);
    expect(
      () => DeclaredMediaSpec({...DeclaredMediaSpec.expected, 'amplitude': 1}),
      throwsStateError,
    );
  });

  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  test(
    'real FFI declared import guards plan and shared renderer produce distinct PCM',
    () async {
      final proofRoot = Platform.environment['LINEWISE_MEDIA_FIXTURE_PROOF'];
      final root = await Directory(
        proofRoot ??
            '${Directory.systemTemp.path}/omp-media-${DateTime.now().microsecondsSinceEpoch}',
      ).create(recursive: true);
      final server = await DeclaredMediaServer.start();
      var opened = false;
      try {
        await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
        await native.openSession(dbPath: '${root.path}/linewise.sqlite');
        opened = true;
        await native.configureServices(
          configJson: jsonEncode(server.config),
          secretsJson: jsonEncode(server.secrets),
        );
        final seedIds = {
          'short': <String, String>{},
          'long': <String, String>{},
        };
        final id = await prepareDeclaredMedia(
          Directory('${root.path}/short'),
          spec,
          long: false,
          requestIds: seedIds['short'],
        );
        // Video is copied as an opaque source; rendering is the actual PCM path.
        final video = File('tool/fixtures/video-clock-h264.mp4').absolute;
        final sourceHash = await mediaSha(video);
        final assets = await attachDeclaredMedia(
          root,
          id,
          File('${root.path}/short/source.wav'),
          video,
        );
        final sample = verifyDeclaredPcm(
          await File(assets['raw_audio_path'] as String).readAsBytes(),
          await File(assets['clean_audio_path'] as String).readAsBytes(),
          mediaMap(assets['contract']),
        );
        expect(sample['mute_spans'], [
          {'start_ms': 50, 'end_ms': 250, 'reason': 'filler'},
        ]);
        expect(
          await mediaSha(File(assets['raw_audio_path'] as String)),
          isNot(await mediaSha(File(assets['clean_audio_path'] as String))),
        );
        expect(await mediaSha(video), sourceHash);
        expect(
          await mediaSha(File(assets['source_media_path'] as String)),
          sourceHash,
        );
        final longId = await prepareDeclaredMedia(
          Directory('${root.path}/long'),
          spec,
          long: true,
          requestIds: seedIds['long'],
        );
        // No video timeline claim in this host-only long render preflight.
        final longAssets = mediaMap(
          jsonDecode(
            await native.attachAudio(
              requestJson: jsonEncode({
                'request_id': '019a0000-0000-7000-8000-000000009999',
                'material_id': longId,
                'source_path': '${root.path}/long/source.wav',
                'workspace_dir': '${root.path}/media',
                'source_media_path': null,
                'ffmpeg_path': null,
                'ffprobe_path': null,
              }),
              nowMs: PlatformInt64Util.from(1700000000000),
            ),
          ),
        );
        final longSample = verifyDeclaredPcm(
          await File(longAssets['raw_audio_path'] as String).readAsBytes(),
          await File(longAssets['clean_audio_path'] as String).readAsBytes(),
          mediaMap(longAssets['contract']),
        );
        expect(longSample['frames'], 976000);
        final overview = mediaMap(
          jsonDecode(
            await native.workspaceCommand(
              commandJson: jsonEncode({'queue_snapshot': <String, dynamic>{}}),
            ),
          ),
        );
        final jobs = (overview['jobs'] as List).cast<Map>();
        expect(
          jobs.length,
          4,
          reason: 'Legacy direct FFI still uses shared enqueue-and-await',
        );
        final expectedIds = seedIds.values
            .expand((seed) => seed.values)
            .toSet();
        expect(jobs.map((j) => j['request_id']).toSet(), expectedIds);
        for (final seed in seedIds.values) {
          for (final entry in seed.entries) {
            final job = jobs.singleWhere((j) => j['request_id'] == entry.value);
            expect(job['operation'], entry.key);
            expect(job['state'], 'completed');
          }
        }
        expect(server.errors, isEmpty);
        await mediaAtomicJson(File('${root.path}/preflight.json'), {
          'scope': 'Windows actual FFI declared timings/loopback semantic fixture; no model/player/device',
          'dll_sha256': await mediaSha(File(dll)),
          'assets': assets,
          'sample_oracle': sample,
          'long_assets': longAssets,
          'long_sample_oracle': longSample,
          'http': server.calls,
          'seed_request_ids': seedIds,
          'actual_seed_jobs': jobs,
          'source_video_sha256_before_after': sourceHash,
        });
      } finally {
        if (opened) await native.closeSession();
        await server.server.close(force: true);
      }
    },
    skip: dll == null
        ? 'Explicit same-source DLL required; no model involved'
        : false,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
