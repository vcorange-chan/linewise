import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';

import '../tool/windows_gpu_offline_import_validation.dart'
    show gpuOfflineImportRoot;

void main() {
  late Directory checkout;
  late Directory root;

  setUp(() async {
    checkout = await Directory.systemTemp.createTemp(
      'linewise-gpu-import-paths-',
    );
    for (final name in ['Cargo.toml', 'apps/linewise_app/pubspec.yaml']) {
      final file = File('${checkout.path}/$name');
      await file.parent.create(recursive: true);
      await file.writeAsString('private path fixture');
    }
    root = await Directory(
      '${checkout.path}/target/windows-gpu-offline-import-private',
    ).create(recursive: true);
  });

  tearDown(() async => checkout.delete(recursive: true));

  test(
    'first stage requires explicit target root and no previous workspace',
    () async {
      expect(
        (await gpuOfflineImportRoot(root.path, 'first')).path,
        await root.resolveSymbolicLinks(),
      );
      await expectLater(gpuOfflineImportRoot('', 'first'), throwsArgumentError);
      await expectLater(
        gpuOfflineImportRoot(root.path, ''),
        throwsArgumentError,
      );
      final ordinary = await Directory('${checkout.path}/workspace').create();
      await expectLater(
        gpuOfflineImportRoot(ordinary.path, 'first'),
        throwsStateError,
      );
      for (final name in [
        'linewise.sqlite',
        'settings.json',
        'outbox/pending.json',
      ]) {
        final file = File('${root.path}/$name');
        await file.parent.create(recursive: true);
        await file.writeAsString('{}');
        await expectLater(
          gpuOfflineImportRoot(root.path, 'first'),
          throwsStateError,
        );
        await file.delete();
        if (name.startsWith('outbox/')) await file.parent.delete();
      }
    },
  );

  test(
    'cold stage rejects unsafe settings, WAL, pending import and same process',
    () async {
      // Header metadata fixture only. This test never opens FFI or seeds a course.
      final header = Uint8List(100);
      header.setAll(0, ascii.encode('SQLite format 3\u0000'));
      ByteData.sublistView(header).setUint32(60, 20, Endian.big);
      await File('${root.path}/linewise.sqlite').writeAsBytes(header);
      final model = File('${root.path}/models/private.bin');
      await model.parent.create();
      await model.writeAsString('not loaded');
      final services = {
        'profiles': <dynamic>[],
        'routes': <String, dynamic>{},
        'speech': {
          'profiles': <dynamic>[],
          'routes': {
            'file_asr': {'kind': 'local_whisper'},
            'dictation_asr': {'kind': 'disabled'},
          },
        },
      };
      final settings = {
        'services': services,
        'preferences': {
          'windows_gpu_offline_v1': true,
          'local_whisper_model_path': model.path,
        },
      };
      final first = <String, dynamic>{
        'status': 'passed',
        'native_close_completed': true,
        'app_exit_response': 'exit',
        'pid': 0,
      };
      final proof = {'root': await root.resolveSymbolicLinks(), 'first': first};
      final proofFile = File('${root.path}/proof.json');
      final settingsFile = File('${root.path}/settings.json');
      await proofFile.writeAsString(jsonEncode(proof));
      await settingsFile.writeAsString(jsonEncode(settings));
      expect(
        (await gpuOfflineImportRoot(root.path, 'reopen')).path,
        await root.resolveSymbolicLinks(),
      );
      final wal = await File('${root.path}/linewise.sqlite-wal')
          .writeAsString('not checkpointed');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'reopen'),
        throwsStateError,
      );
      await wal.delete();
      services['profiles'] = [
        {'endpoint': 'https://must-not-load.invalid'},
      ];
      await settingsFile.writeAsString(jsonEncode(settings));
      await expectLater(
        gpuOfflineImportRoot(root.path, 'reopen'),
        throwsStateError,
      );
      services['profiles'] = <dynamic>[];
      await settingsFile.writeAsString(jsonEncode(settings));
      final pending = File('${root.path}/outbox/pending.json');
      await pending.parent.create();
      await pending.writeAsString('{"route":"queue_audio"}');
      await expectLater(
        gpuOfflineImportRoot(root.path, 'reopen'),
        throwsStateError,
      );
      await pending.writeAsString('{"route":"save_playback"}');
      expect(
        (await gpuOfflineImportRoot(root.path, 'reopen')).path,
        await root.resolveSymbolicLinks(),
      );
      first['pid'] = pid;
      await proofFile.writeAsString(jsonEncode(proof));
      await expectLater(
        gpuOfflineImportRoot(root.path, 'reopen'),
        throwsStateError,
      );
    },
  );
}
