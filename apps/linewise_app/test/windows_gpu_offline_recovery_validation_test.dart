import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';

import '../tool/windows_gpu_offline_import_validation.dart'
    show
        gpuOfflineImportRoot,
        gpuOfflineRecoveryControl,
        gpuOfflineRecoveryAdmission;

void main() {
  late Directory checkout;
  late Directory root;
  const id = '019a0000-0000-7000-8000-000000000020';

  setUp(() async {
    checkout = await Directory.systemTemp.createTemp(
      'linewise-gpu-recovery-paths-',
    );
    for (final name in ['Cargo.toml', 'apps/linewise_app/pubspec.yaml']) {
      final file = File('${checkout.path}/$name');
      await file.parent.create(recursive: true);
      await file.writeAsString('private path fixture');
    }
    root = await Directory(
      '${checkout.path}/target/windows-gpu-offline-recovery-private',
    ).create(recursive: true);
  });

  tearDown(() async => checkout.delete(recursive: true));

  Future<Map<String, dynamic>> previous(
    String phase, {
    int version = 20,
  }) async {
    // Metadata/path fixtures only. No FFI/SQLite connection or model runs.
    final header = Uint8List(100);
    header.setAll(0, ascii.encode('SQLite format 3\u0000'));
    ByteData.sublistView(header).setUint32(60, version, Endian.big);
    await File('${root.path}/linewise.sqlite').writeAsBytes(header);
    final model = File('${root.path}/models/model.bin');
    await model.parent.create();
    await model.writeAsString('never loaded');
    final source = File('${root.path}/imports/audio.wav');
    await source.parent.create();
    await source.writeAsString('owned source path fixture');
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
    final first = <String, dynamic>{
      'phase': phase,
      'pid': 0,
      'job_id': id,
      'ready': true,
      'selected_source_path': source.path,
      if (phase == 'cancel-first') ...{
        'status': 'passed',
        'native_close_completed': true,
        'app_exit_response': 'exit',
        'jobs_after': [
          {'request_id': id, 'state': 'cancelled'},
        ],
      } else ...{
        'status': 'awaiting_external_kill',
        'ready_for_external_kill': true,
        'control': {
          'action': 'crash',
          'request_id': id,
          'evidence': {'user_version': 20},
        },
      },
    };
    await File('${root.path}/proof.json').writeAsString(
      jsonEncode({'root': await root.resolveSymbolicLinks(), phase: first}),
    );
    return first;
  }

  Future<void> savePrevious(Map first) async {
    await File('${root.path}/proof.json').writeAsString(
      jsonEncode({
        'root': await root.resolveSymbolicLinks(),
        first['phase']: first,
      }),
    );
  }

  test(
    'recovery phases use only empty dedicated roots, apart from import phases',
    () async {
      for (final phase in ['cancel-first', 'crash-first']) {
        expect(
          (await gpuOfflineImportRoot(root.path, phase)).path,
          await root.resolveSymbolicLinks(),
        );
      }
      await expectLater(
        gpuOfflineImportRoot('', 'cancel-first'),
        throwsArgumentError,
      );
      await expectLater(
        gpuOfflineImportRoot(root.path, 'first'),
        throwsStateError,
      );
      final importRoot = await Directory(
        '${checkout.path}/target/windows-gpu-offline-import-other',
      ).create();
      await expectLater(
        gpuOfflineImportRoot(importRoot.path, 'crash-first'),
        throwsStateError,
      );
      for (final name in ['linewise.sqlite', 'settings.json', 'control.json']) {
        final file = await File('${root.path}/$name').writeAsString('{}');
        await expectLater(
          gpuOfflineImportRoot(root.path, 'cancel-first'),
          throwsStateError,
        );
        await file.delete();
      }
    },
  );

  test('cancel reopen requires settled Cancelled, graceful close and no new import', () async {
    final first = await previous('cancel-first');
    expect(
      (await gpuOfflineImportRoot(root.path, 'cancel-reopen')).path,
      await root.resolveSymbolicLinks(),
    );
    final wal = await File('${root.path}/linewise.sqlite-wal')
        .writeAsString('must not silently checkpoint');
    await expectLater(
      gpuOfflineImportRoot(root.path, 'cancel-reopen'),
      throwsStateError,
    );
    expect(await wal.readAsString(), 'must not silently checkpoint');
    await wal.delete();
    first['jobs_after'] = [
      {'request_id': id, 'state': 'interrupted'},
    ];
    await savePrevious(first);
    await expectLater(
      gpuOfflineImportRoot(root.path, 'cancel-reopen'),
      throwsStateError,
    );
    first['jobs_after'] = [
      {'request_id': id, 'state': 'cancelled'},
    ];
    await savePrevious(first);
    final pending = File('${root.path}/outbox/pending.json');
    await pending.parent.create();
    await pending.writeAsString('{"route":"queue_audio"}');
    await expectLater(
      gpuOfflineImportRoot(root.path, 'cancel-reopen'),
      throwsStateError,
    );
  });

  test('crash resume retains WAL and requires another armed process and local settings', () async {
    final first = await previous('crash-first', version: 0);
    final wal = await File('${root.path}/linewise.sqlite-wal')
        .writeAsBytes([1, 2, 3, 4, 5]);
    expect(
      (await gpuOfflineImportRoot(root.path, 'crash-resume')).path,
      await root.resolveSymbolicLinks(),
    );
    expect(await wal.readAsBytes(), [1, 2, 3, 4, 5]);
    first['pid'] = pid;
    await savePrevious(first);
    await expectLater(
      gpuOfflineImportRoot(root.path, 'crash-resume'),
      throwsStateError,
    );
    first['pid'] = 0;
    first['native_close_completed'] = true;
    await savePrevious(first);
    await expectLater(
      gpuOfflineImportRoot(root.path, 'crash-resume'),
      throwsStateError,
    );
    first.remove('native_close_completed');
    await savePrevious(first);
    final settings = File('${root.path}/settings.json');
    final value = jsonDecode(await settings.readAsString()) as Map;
    (value['services'] as Map)['profiles'] = [
      {'endpoint': 'https://must-not-load.invalid'},
    ];
    await settings.writeAsString(jsonEncode(value));
    await expectLater(
      gpuOfflineImportRoot(root.path, 'crash-resume'),
      throwsStateError,
    );
    expect(await wal.readAsBytes(), [1, 2, 3, 4, 5]);
  });

  test('ordinary recovery admission compares canonical source paths without rewriting payload', () async {
    final source = File('${root.path}/imports/audio.wav');
    await source.parent.create();
    await source.writeAsString('selected source fixture');
    final admittedPath = Platform.isWindows
        ? source.path.replaceAll('\\', '/')
        : '${source.parent.path}/./audio.wav';
    final selectedPath = Platform.isWindows
        ? source.path.replaceAll('/', '\\')
        : source.path;
    final admission = <String, dynamic>{
      'id': id,
      'route': 'queue_audio',
      'payload': {'source_path': admittedPath},
    };
    final admissions = [admission];
    final original = jsonEncode(admissions);
    await gpuOfflineRecoveryAdmission(admissions, id, selectedPath);
    expect(jsonEncode(admissions), original);
    await gpuOfflineRecoveryAdmission(
      admissions,
      id,
      '${source.parent.path}/./audio.wav',
    );
    expect(await source.readAsString(), 'selected source fixture');
  });

  test('canonical admission still rejects another file, UUID, route or duplicate import', () async {
    final source = File('${root.path}/imports/audio.wav');
    await source.parent.create();
    await source.writeAsString('same bytes');
    final other = await File('${source.parent.path}/different.wav')
        .writeAsString('same bytes');
    Map<String, dynamic> admission({
      String request = id,
      String route = 'queue_audio',
      String? path,
    }) => {
      'id': request,
      'route': route,
      'payload': {'source_path': path ?? source.path},
    };
    for (final admissions in [
      <Map<String, dynamic>>[],
      [admission(), admission()],
      [admission(request: 'another-request')],
      [admission(route: 'import_audio')],
      [admission(path: other.path)],
      [admission(path: '${source.parent.path}/missing.wav')],
      [admission(path: '')],
    ]) {
      await expectLater(
        gpuOfflineRecoveryAdmission(admissions, id, source.path),
        throwsStateError,
      );
    }
    expect(await source.readAsString(), 'same bytes');
    expect(await other.readAsString(), 'same bytes');
  });

  test('control binds original request and action without altering readonly evidence', () {
    final evidence = {
      'user_version': 20,
      'plans': [
        {'next_index': 2, 'chain_hash': 'retained external snapshot'},
      ],
    };
    final control = {
      'action': 'cancel',
      'request_id': id,
      'evidence': evidence,
    };
    final received = gpuOfflineRecoveryControl(control, 'cancel-first', id);
    expect(received, control);
    expect(received['evidence'], evidence);
    expect(
      () => gpuOfflineRecoveryControl(control, 'crash-first', id),
      throwsStateError,
    );
    expect(
      () => gpuOfflineRecoveryControl(control, 'cancel-first', 'another-id'),
      throwsStateError,
    );
    expect(
      () => gpuOfflineRecoveryControl(control, 'cancel-reopen', id),
      throwsStateError,
    );
    expect(
      () => gpuOfflineRecoveryControl(
        {'action': 'cancel', 'request_id': id, 'evidence': {}},
        'cancel-first',
        id,
      ),
      throwsStateError,
    );
  });
}
