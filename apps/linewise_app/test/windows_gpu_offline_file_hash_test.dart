import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import '../tool/windows_gpu_offline_import_validation.dart'
    show gpuOfflineFileSha256;

// Fixed standard SHA-256 vectors; expected values are not derived with the
// implementation under test or another invocation of its crypto dependency.
const _emptySha256 =
    'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855';
const _abcSha256 =
    'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad';

void main() {
  late Directory root;

  setUp(() async {
    root = await Directory.systemTemp.createTemp('linewise-gpu-file-hash-');
  });

  tearDown(() async => root.delete(recursive: true));

  test(
    'empty decode lock has the standard SHA-256 without a native process',
    () async {
      final lock = File('${root.path}/speech/imports/private/decode.lock');
      await lock.parent.create(recursive: true);
      await lock.create();
      expect(await lock.length(), 0);
      expect(await gpuOfflineFileSha256(lock), _emptySha256);
    },
  );

  test('abc file has the standard SHA-256', () async {
    final file = await File('${root.path}/abc')
        .writeAsBytes([0x61, 0x62, 0x63]);
    expect(await gpuOfflineFileSha256(file), _abcSha256);
  });

  test('Unicode and spaces in the path do not change byte hashing', () async {
    final file = File('${root.path}/课程 résumé/输入 音频.txt');
    await file.parent.create();
    await file.writeAsBytes([0x61, 0x62, 0x63]);
    expect(await gpuOfflineFileSha256(file), _abcSha256);
  });

  test(
    'file read failure remains an error instead of a successful digest',
    () async {
      await expectLater(
        gpuOfflineFileSha256(File('${root.path}/missing-file')),
        throwsA(isA<FileSystemException>()),
      );
    },
  );
}
