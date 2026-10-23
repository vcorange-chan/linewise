import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

import '../tool/windows_gpu_offline_import_validation.dart'
    show
        gpuOfflineImportRoot,
        gpuOfflineLongInput,
        gpuOfflineLongControl,
        gpuOfflineLongResourceAck,
        gpuOfflineLongControlError,
        gpuOfflineLongResumePrefix,
        gpuOfflineLongPlaybackAdvanced,
        gpuOfflineLongPendingPlayback,
        gpuOfflineLongOutboxFiles,
        gpuOfflineLongCloseReopenEvidence;

void main() {
  const id = '019a0000-0000-7000-8000-000000000062';
  const originalTime = '2026-10-23T19:21:33.548742+10:00';
  final sha = 'a' * 64;
  const source = r'D:\private\natural.mp4';

  Map<String, dynamic> input() => {
    'schema_version': 1,
    'kind': 'natural_speech',
    'source': {
      'path': source,
      'sha256': sha,
      'bytes': 33577915,
      'duration_ms': 3598200,
    },
  };
  Map<String, dynamic> control(String action) {
    final active = action == 'cancel' || action == 'close';
    return {
      'schema_version': 1,
      'action': action,
      'request_id': id,
      'gui_pid': 123,
      'evidence': {
        'observed_at': originalTime,
        'user_version': 20,
        'prefix_observed_for': id,
        'plans': [
          {
            'request_id': id,
            'plan': {
              'request_id': id,
              'source_pcm_hash': sha,
              'sample_rate': 16000,
              'channels': 1,
              'total_frames': 57571200,
            },
            'next_index': action == 'close' ? 4 : (active ? 3 : 120),
            'next_frame': active
                ? (action == 'close' ? 1920000 : 1440000)
                : 57571200,
            'manifest': active ? null : {'schema_version': 1, 'complete': true},
            'manifest_hash': active ? null : sha,
          },
        ],
        if (action == 'close')
          'jobs': [
            {
              'request_id': id,
              'state': 'active',
              'stage': 'asr',
              'cancel_requested': 0,
            },
          ],
        if (action == 'close')
          'decoded_pcm': {
            'request_id': id,
            'sha256': sha,
            'frames': 57571200,
            'sample_rate_hz': 16000,
            'channels': 1,
            'bits_per_sample': 16,
          },
      },
    };
  }

  Map<String, dynamic> copy(Map value) =>
      Map<String, dynamic>.from(jsonDecode(jsonEncode(value)) as Map);

  Map<String, dynamic> resumeInput() {
    final prefix = control('cancel');
    final evidence = prefix['evidence'] as Map;
    evidence['jobs'] = [
      {'request_id': id, 'state': 'needs_manual', 'cancel_requested': 0},
    ];
    evidence['plans'][0]['chunks'] = [
      for (var i = 0; i < 3; i++) {'chunk_index': i, 'accepted': 1},
    ];
    return {
      'schema_version': 1,
      'request_id': id,
      'prior_proof_sha256': sha,
      'evidence': evidence,
    };
  }

  test('AB transient pauses require a fresh progressing native sample rather than failing immediately', () {
    final view = {'generation': 7};
    final next = {'generation': 8};
    final before = {'pause': 'no', 'audio_pts': '12.48'};
    final transition = {'pause': 'yes', 'audio_pts': '4.88'};
    expect(
      gpuOfflineLongPlaybackAdvanced(before, transition, view, next),
      isFalse,
    );
    expect(
      gpuOfflineLongPlaybackAdvanced(
        {'pause': 'no', 'audio_pts': '4.88'},
        {'pause': 'no', 'audio_pts': '5.38'},
        next,
        next,
      ),
      isTrue,
    );
    expect(
      gpuOfflineLongPlaybackAdvanced(
        before,
        {'pause': 'no', 'audio_pts': '4.88'},
        view,
        next,
      ),
      isTrue,
    );
    for (final value in ['12.48', 'NaN', 'Infinity', '']) {
      expect(
        gpuOfflineLongPlaybackAdvanced(
          before,
          {'pause': 'no', 'audio_pts': value},
          view,
          view,
        ),
        isFalse,
      );
    }
  });

  test(
    'observer errors bind current GUI and preserve raw cause and evidence',
    () {
      final value = {
        'schema_version': 1,
        'gui_pid': 123,
        'request_id': id,
        'failure': {'code': 'asr_stopped', 'message': 'original failure'},
        'evidence': {'observed_at': originalTime},
      };
      expect(gpuOfflineLongControlError(value, id, 123), value);
      expect(
        () => gpuOfflineLongControlError(value, id, 456),
        throwsStateError,
      );
      expect(
        () => gpuOfflineLongControlError(value, 'other-job', 123),
        throwsStateError,
      );
      expect(
        () => gpuOfflineLongControlError({...value, 'failure': null}, id, 123),
        throwsStateError,
      );
    },
  );

  test('Resume preserves an incomplete accepted original prefix and rejects cancelled or changed evidence', () {
    final value = resumeInput();
    final original = copy(value);
    expect(
      gpuOfflineLongResumePrefix(value, id),
      value['evidence']['plans'][0],
    );
    expect(value, original);
    expect(value['evidence']['observed_at'], originalTime);
    for (final changed in [
      copy(value)..['request_id'] = 'another',
      copy(value)..['prior_proof_sha256'] = '',
      copy(value)..['evidence']['jobs'][0]['cancel_requested'] = 1,
      copy(value)..['evidence']['jobs'][0]['state'] = 'cancelled',
      copy(value)..['evidence']['plans'][0]['chunks'][1]['accepted'] = 0,
      copy(value)..['evidence']['plans'][0]['next_index'] = 4,
      copy(value)..['evidence']['plans'][0]['next_frame'] = 57571200,
    ]) {
      expect(() => gpuOfflineLongResumePrefix(changed, id), throwsStateError);
    }
  });

  test('natural original MP4 metadata binds exact selected path hash and full duration', () {
    final actual = input();
    expect(gpuOfflineLongInput(actual, source, sha), actual);
    expect(actual['source']['duration_ms'], 3598200);
    final synthetic = input()..['kind'] = 'generated_tone';
    expect(() => gpuOfflineLongInput(synthetic, source, sha), throwsStateError);
    expect(
      () => gpuOfflineLongInput(input(), r'D:\other\natural.mp4', sha),
      throwsStateError,
    );
    expect(
      () => gpuOfflineLongInput(input(), source, 'b' * 64),
      throwsStateError,
    );
    for (final duration in [0, -1, 14400001]) {
      final wrong = input();
      wrong['source']['duration_ms'] = duration;
      expect(() => gpuOfflineLongInput(wrong, source, sha), throwsStateError);
    }
  });

  test('cancel control retains raw timestamp and binds GUI job plus an unfinished actual prefix', () {
    final original = control('cancel');
    final decoded = gpuOfflineLongControl(original, 'long-cancel', id, 123);
    expect(decoded, original);
    expect(decoded['evidence']['observed_at'], originalTime);
    for (final changed in [
      copy(original)..['gui_pid'] = 456,
      copy(original)..['request_id'] = 'another-job',
      copy(original)..['action'] = 'verify_complete',
    ]) {
      expect(
        () => gpuOfflineLongControl(changed, 'long-cancel', id, 123),
        throwsStateError,
      );
    }
    final duplicate = copy(original);
    (duplicate['evidence']['plans'] as List).add(
      copy((duplicate['evidence']['plans'] as List).single as Map),
    );
    expect(
      () => gpuOfflineLongControl(duplicate, 'long-cancel', id, 123),
      throwsStateError,
    );
    final noPrefix = copy(original);
    noPrefix['evidence']['plans'][0]['next_index'] = 0;
    noPrefix['evidence']['plans'][0]['next_frame'] = 0;
    expect(
      () => gpuOfflineLongControl(noPrefix, 'long-cancel', id, 123),
      throwsStateError,
    );
    expect(
      () => gpuOfflineLongControl(original, 'first', id, 123),
      throwsStateError,
    );
  });

  test('complete control requires full frame coverage and manifest independently of course outcome', () {
    final original = control('verify_complete');
    expect(gpuOfflineLongControl(original, 'long-complete', id, 123), original);
    expect(
      () => gpuOfflineLongControl(control('cancel'), 'long-complete', id, 123),
      throwsStateError,
    );
    for (final field in ['manifest', 'manifest_hash']) {
      final missing = copy(original);
      missing['evidence']['plans'][0][field] = null;
      expect(
        () => gpuOfflineLongControl(missing, 'long-complete', id, 123),
        throwsStateError,
      );
    }
    final withDecode = copy(original);
    withDecode['evidence']['decoded_pcm'] = {
      'request_id': id,
      'sha256': sha,
      'frames': 57571200,
      'sample_rate_hz': 16000,
      'channels': 1,
      'bits_per_sample': 16,
    };
    expect(
      gpuOfflineLongControl(withDecode, 'long-complete', id, 123),
      withDecode,
    );
    for (final replacement in [
      {'frames': 1200000},
      {'sample_rate_hz': 48000},
      {'channels': 2},
      {'sha256': 'b' * 64},
    ]) {
      final wrong = copy(withDecode);
      (wrong['evidence']['decoded_pcm'] as Map).addAll(replacement);
      expect(
        () => gpuOfflineLongControl(wrong, 'long-complete', id, 123),
        throwsStateError,
      );
    }
    expect(
      () => gpuOfflineLongControl(original, 'long-cancel', id, 123),
      throwsStateError,
    );
  });

  test('close observes four accepted chunks, actual ASR and PCM without cancellation', () {
    final value = control('close');
    expect(gpuOfflineLongControl(value, 'long-close', id, 123), value);
    expect(value['evidence']['observed_at'], originalTime);
    for (final wrong in [
      copy(value)..['action'] = 'cancel',
      copy(value)..['evidence']['plans'][0]['next_index'] = 3,
      copy(value)..['evidence']['plans'][0]['next_frame'] = 57571200,
      copy(value)..['evidence']['jobs'][0]['cancel_requested'] = 1,
      copy(value)..['evidence']['jobs'][0]['state'] = 'needs_manual',
      copy(value)..['evidence']['decoded_pcm'] = null,
    ]) {
      expect(
        () => gpuOfflineLongControl(wrong, 'long-close', id, 123),
        throwsStateError,
      );
    }
    expect(
      () => gpuOfflineLongControl(value, 'long-close-reopen', id, 123),
      throwsStateError,
    );
  });

  test('pending playback requires a real published outbox intent and unsettled original call', () async {
    final root = await Directory.systemTemp.createTemp(
      'linewise-close-outbox-',
    );
    addTearDown(() => root.delete(recursive: true));
    final outbox = RequestOutbox(root, newId: () => id);
    final pending = await outbox.begin('save_playback', {
      'material_id': 'actual-old-course',
      'sentence_id': '2',
      'position_ms': 1234,
    });
    final disk = await outbox.pending();
    final entered = DateTime.parse(originalTime);
    final entry = {'at_utc': originalTime, 'request': pending.toJson()};
    expect(
      gpuOfflineLongPendingPlayback(
        [entry],
        disk,
        'actual-old-course',
        entered,
      ),
      [entry],
    );
    for (final writes in [
      <dynamic>[],
      [
        {'pending': true},
      ],
      [
        {...entry, 'settled_at_utc': originalTime},
      ],
      [
        {
          ...entry,
          'at_utc': entered
              .subtract(const Duration(seconds: 1))
              .toIso8601String(),
        },
      ],
      [copy(entry)..['request']['payload']['position_ms'] = 9999],
    ]) {
      expect(
        () => gpuOfflineLongPendingPlayback(
          writes,
          disk,
          'actual-old-course',
          entered,
        ),
        throwsStateError,
      );
    }
    expect(
      () => gpuOfflineLongPendingPlayback(
        [entry],
        [],
        'actual-old-course',
        entered,
      ),
      throwsStateError,
    );
    expect(
      (await File('${root.path}/$id.json').readAsString()),
      jsonEncode(pending.toJson()),
    );
  });

  Map<String, dynamic> closedPrior(String executable) => {
    'phase': 'long-close',
    'status': 'armed',
    'job_id': id,
    'pid': 123,
    'gui_executable': executable,
    'close_scenario_armed': true,
    'native_close_completed': true,
    'workspace_close': 'completed',
  };
  Map<String, dynamic> closedInput(String executable) {
    final evidence = copy(control('close')['evidence'] as Map);
    evidence['jobs'][0]['state'] = 'needs_manual';
    return {
      'schema_version': 1,
      'request_id': id,
      'prior_proof_sha256': sha,
      'armed_sha256': 'b' * 64,
      'closed_gui': {
        'pid': 123,
        'start_token': 'original-real-process-incarnation',
        'path': executable,
        'actual_exit': 0,
        'close_main_window_sent': true,
        'cleanup_terminated': false,
      },
      'bound_worker_exited': true,
      'evidence': evidence,
      'outbox_files': <dynamic>[],
    };
  }

  test('cold close proof requires real normal exit and completed workspace without replacing the original job', () {
    const executable = r'D:\private\Linewise.exe';
    final prior = closedPrior(executable);
    final value = closedInput(executable);
    expect(
      gpuOfflineLongCloseReopenEvidence(
        value,
        prior,
        sha,
        'b' * 64,
        executable,
        456,
      ),
      value,
    );
    for (final wrong in [
      copy(value)..['request_id'] = 'other',
      copy(value)..['prior_proof_sha256'] = 'c' * 64,
      copy(value)..['armed_sha256'] = 'c' * 64,
      copy(value)..['closed_gui']['pid'] = 456,
      copy(value)..['closed_gui']['actual_exit'] = 2,
      copy(value)..['closed_gui']['cleanup_terminated'] = true,
      copy(value)..['bound_worker_exited'] = false,
      copy(value)..['evidence']['jobs'][0]['cancel_requested'] = 1,
      copy(value)..['evidence']['plans'][0]['manifest'] = {},
    ]) {
      expect(
        () => gpuOfflineLongCloseReopenEvidence(
          wrong,
          prior,
          sha,
          'b' * 64,
          executable,
          456,
        ),
        throwsStateError,
      );
    }
    for (final wrong in [
      copy(prior)..['native_close_completed'] = false,
      copy(prior)..['workspace_close'] = 'failed',
      copy(prior)..['close_scenario_armed'] = false,
    ]) {
      expect(
        () => gpuOfflineLongCloseReopenEvidence(
          value,
          wrong,
          sha,
          'b' * 64,
          executable,
          456,
        ),
        throwsStateError,
      );
    }
  });

  test('resource ACK binds each checkpoint and actual GUI before claiming an observation', () {
    final valid = {
      'schema_version': 1,
      'gui_pid': 123,
      'signal': 'post_cancel_30s',
    };
    expect(gpuOfflineLongResourceAck(valid, 123, 'post_cancel_30s'), isTrue);
    expect(gpuOfflineLongResourceAck(valid, 456, 'post_cancel_30s'), isFalse);
    expect(gpuOfflineLongResourceAck(valid, 123, 'post_cancel_15s'), isFalse);
    expect(
      gpuOfflineLongResourceAck(
        {...valid, 'schema_version': 2},
        123,
        'post_cancel_30s',
      ),
      isFalse,
    );
    expect(
      gpuOfflineLongResourceAck(
        {...valid, 'signal': 'baseline'},
        123,
        'baseline',
      ),
      isFalse,
    );
  });

  group('closed private seed staging (metadata only, no FFI or model)', () {
    late Directory checkout;
    late Directory root;
    late Directory seed;
    late Uint8List header;

    Future<String> fileSha(File file) async {
      final result = await Process.run(r'C:\Windows\System32\certutil.exe', [
        '-hashfile',
        file.path,
        'SHA256',
      ]);
      expect(result.exitCode, 0);
      return const LineSplitter()
          .convert(result.stdout.toString())
          .map((line) => line.trim())
          .where((line) => RegExp(r'^[a-fA-F0-9]{64}$').hasMatch(line))
          .single
          .toLowerCase();
    }

    setUp(() async {
      checkout = await Directory.systemTemp.createTemp(
        'linewise-gpu-long-paths-',
      );
      for (final name in ['Cargo.toml', 'apps/linewise_app/pubspec.yaml']) {
        final file = File('${checkout.path}/$name');
        await file.parent.create(recursive: true);
        await file.writeAsString('private path fixture');
      }
      root = await Directory(
        '${checkout.path}/target/windows-gpu-offline-long-fixture',
      ).create(recursive: true);
      seed = await Directory(
        '${checkout.path}/target/windows-gpu-offline-import-fixture',
      ).create();
      header = Uint8List(100)..setAll(0, ascii.encode('SQLite format 3\u0000'));
      ByteData.sublistView(header).setUint32(60, 20, Endian.big);
      final original = await File('${seed.path}/linewise.sqlite')
          .writeAsBytes(header);
      await File('${root.path}/linewise.sqlite').writeAsBytes(header);
      final proof = await File('${seed.path}/proof.json').writeAsString(
        jsonEncode({
          'root': await seed.resolveSymbolicLinks(),
          'first': {
            'status': 'passed',
            'native_close_completed': true,
            'app_exit_response': 'exit',
            'pid': 0,
            'material_id': 'real-seed-id',
          },
        }),
      );
      await File('${root.path}/seed.json').writeAsString(
        jsonEncode({
          'source_root': await seed.resolveSymbolicLinks(),
          'material_id': 'real-seed-id',
          'source_database_sha256': await fileSha(original),
          'source_proof_sha256': await fileSha(proof),
        }),
      );
      final model = File('${root.path}/models/model.bin');
      await model.parent.create();
      await model.writeAsString('path fixture, never loaded');
      await File('${root.path}/settings.json').writeAsString(
        jsonEncode({
          'services': {
            'profiles': [],
            'routes': {},
            'speech': {
              'profiles': [],
              'routes': {
                'file_asr': {'kind': 'local_whisper'},
                'dictation_asr': {'kind': 'disabled'},
              },
            },
          },
          'preferences': {
            'windows_gpu_offline_v1': true,
            'local_whisper_model_path': model.path,
          },
        }),
      );
      await File('${root.path}/long-input.json')
          .writeAsString(jsonEncode(input()));
    });
    tearDown(() async => checkout.delete(recursive: true));

    test(
      'both long phases accept only their exact closed private snapshot',
      () async {
        for (final phase in ['long-complete', 'long-cancel', 'long-close']) {
          expect(
            (await gpuOfflineImportRoot(root.path, phase)).path,
            await root.resolveSymbolicLinks(),
          );
        }
        header[99] = 1;
        await File('${root.path}/linewise.sqlite').writeAsBytes(header);
        await expectLater(
          gpuOfflineImportRoot(root.path, 'long-complete'),
          throwsStateError,
        );
        expect(
          (await File('${seed.path}/linewise.sqlite').readAsBytes())[99],
          0,
        );
      },
    );

    test('nonempty WAL, reused proof and processing outbox are retained and rejected', () async {
      final wal = await File('${root.path}/linewise.sqlite-wal')
          .writeAsString('retain');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'long-cancel'),
        throwsStateError,
      );
      expect(await wal.readAsString(), 'retain');
      await wal.delete();
      final proof = await File('${root.path}/proof.json').writeAsString('{}');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'long-cancel'),
        throwsStateError,
      );
      await proof.delete();
      final pending = File('${root.path}/outbox/pending.json');
      await pending.parent.create();
      await pending.writeAsString('{"route":"queue_audio"}');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'long-complete'),
        throwsStateError,
      );
    });

    test('Resume verifies old proof before writing, retaining WAL and modified private DB only', () async {
      final proofFile = File('${root.path}/proof.json');
      final prior = {
        'root': await root.resolveSymbolicLinks(),
        'long-complete': {
          'phase': 'long-complete',
          'pid': 0,
          'job_id': id,
          'status': 'started',
          'errors': <dynamic>[],
        },
      };
      await proofFile.writeAsString(jsonEncode(prior));
      final request = resumeInput();
      request['prior_proof_sha256'] = await fileSha(proofFile);
      await File('${root.path}/long-resume-input.json')
          .writeAsString(jsonEncode(request));
      header[99] = 1;
      await File('${root.path}/linewise.sqlite').writeAsBytes(header);
      final wal = await File('${root.path}/linewise.sqlite-wal')
          .writeAsString('retain original WAL');
      expect(
        (await gpuOfflineImportRoot(root.path, 'long-resume')).path,
        await root.resolveSymbolicLinks(),
      );
      expect(await wal.readAsString(), 'retain original WAL');
      expect(jsonDecode(await proofFile.readAsString()), prior);
      await proofFile.writeAsString('${jsonEncode(prior)} ');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'long-resume'),
        throwsStateError,
      );
      await proofFile.writeAsString(jsonEncode(prior));
      final original = File('${seed.path}/linewise.sqlite');
      await original.writeAsBytes(header);
      await expectLater(
        gpuOfflineImportRoot(root.path, 'long-resume'),
        throwsStateError,
      );
    });

    test('WM_CLOSE cold preflight retains proof and changed copy, rejects changed outbox or unclosed WAL', () async {
      final prior = closedPrior(Platform.resolvedExecutable)..['pid'] = 0;
      final proofFile = File('${root.path}/proof.json');
      final proof = {
        'root': await root.resolveSymbolicLinks(),
        'long-close': prior,
      };
      await proofFile.writeAsString(jsonEncode(proof));
      final armed = await File('${root.path}/long-close-armed.json')
          .writeAsString('{"fixture":"metadata only"}');
      final outbox = RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => id,
      );
      final pending = await outbox.begin('save_playback', {
        'material_id': 'real-seed-id',
        'position_ms': 1234,
      });
      final input = closedInput(Platform.resolvedExecutable);
      input['closed_gui']['pid'] = 0;
      input['prior_proof_sha256'] = await fileSha(proofFile);
      input['armed_sha256'] = await fileSha(armed);
      input['outbox_files'] = await gpuOfflineLongOutboxFiles(root);
      await File('${root.path}/long-close-reopen-input.json')
          .writeAsString(jsonEncode(input));
      header[99] = 1;
      await File('${root.path}/linewise.sqlite').writeAsBytes(header);
      expect(
        (await gpuOfflineImportRoot(root.path, 'long-close-reopen')).path,
        await root.resolveSymbolicLinks(),
      );
      expect(jsonDecode(await proofFile.readAsString()), proof);
      final intent = File('${root.path}/outbox/${pending.id}.json');
      final original = await intent.readAsString();
      await intent.writeAsString('$original ');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'long-close-reopen'),
        throwsStateError,
      );
      expect(await intent.readAsString(), '$original ');
      await intent.writeAsString(original);
      final wal = await File('${root.path}/linewise.sqlite-wal')
          .writeAsString('retain unclosed WAL');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'long-close-reopen'),
        throwsStateError,
      );
      expect(await wal.readAsString(), 'retain unclosed WAL');
    });

    test(
      'long entry does not relax old import root or ordinary workspace guards',
      () async {
        await expectLater(
          gpuOfflineImportRoot(root.path, 'first'),
          throwsStateError,
        );
        await expectLater(
          gpuOfflineImportRoot('', 'long-complete'),
          throwsArgumentError,
        );
        final ordinary = await Directory('${checkout.path}/workspace').create();
        await expectLater(
          gpuOfflineImportRoot(ordinary.path, 'long-complete'),
          throwsStateError,
        );
      },
    );
  });
}
