import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/local_model_import.dart';

// Structurally valid header, not model weights or inference evidence.
Uint8List headerFixture({int ftype = 1}) {
  final result = Uint8List(56);
  final data = ByteData.sublistView(result);
  data.setUint32(0, 0x67676d6c, Endian.little);
  final fields = [51865, 1500, 384, 6, 4, 448, 384, 6, 4, 80, ftype];
  for (var i = 0; i < fields.length; i++) {
    data.setInt32(4 + i * 4, fields[i], Endian.little);
  }
  return result;
}

void main() {
  late Directory folder;
  setUp(() async {
    folder = await Directory('build/test-model-import').create(recursive: true);
    folder = await folder.createTemp('case-');
  });
  tearDown(() async => folder.delete(recursive: true));

  test(
    'alignment model is checked as a complete private partial before publish',
    () async {
      // Declared bytes exercise copy/publication only, not a real ONNX model.
      final bytes = Uint8List.fromList([8, 9, 10, 11]);
      var validations = 0;
      final path = await importLocalAlignmentModel(
        bytes: Stream.fromIterable([bytes.sublist(0, 1), bytes.sublist(1)]),
        folder: folder,
        filename: 'alignment.onnx',
        version: 'alignment-version',
        expectedBytes: bytes.length,
        validate: (partial) async {
          validations++;
          expect(partial.path, endsWith('.part'));
          expect(await partial.readAsBytes(), bytes);
          expect(await folder.list().length, 1);
          expect(
            await File('${folder.path}/alignment-version-alignment.onnx')
                .exists(),
            isFalse,
          );
        },
      );
      expect(validations, 1);
      expect(await File(path).readAsBytes(), bytes);
      expect(await folder.list().length, 1);
    },
  );

  test('alignment validation failure retains the previous model and removes only the partial', () async {
    final previous = File('${folder.path}/previous.onnx');
    await previous.writeAsBytes([1, 2, 3]);
    await expectLater(
      importLocalAlignmentModel(
        bytes: Stream.value([8, 9, 10]),
        folder: folder,
        filename: 'unsupported.onnx',
        version: 'new-version',
        validate: (_) async =>
            throw const FormatException('Unsupported model recipe'),
      ),
      throwsFormatException,
    );
    expect(await previous.readAsBytes(), [1, 2, 3]);
    expect(await folder.list().length, 1);
  });

  test('incomplete alignment copy never reaches native validation', () async {
    await expectLater(
      importLocalAlignmentModel(
        bytes: Stream.value([8, 9, 10]),
        folder: folder,
        filename: 'truncated.onnx',
        version: 'truncated',
        expectedBytes: 10,
        validate: (_) async => fail('Incomplete copy must not be validated'),
      ),
      throwsFormatException,
    );
    expect(await folder.list().length, 0);
  });

  test(
    'complete quantized stream publishes identical bytes in a private version',
    () async {
      final bytes = headerFixture(ftype: 1002);
      final path = await importLocalWhisperModel(
        bytes: Stream.fromIterable([bytes.sublist(0, 9), bytes.sublist(9)]),
        folder: folder,
        filename: 'downloaded.bin',
        version: 'new-version',
        expectedBytes: bytes.length,
      );
      expect(await File(path).readAsBytes(), bytes);
      expect(await folder.list().length, 1);
      expect(path, endsWith('new-version-downloaded.bin'));
    },
  );

  test(
    'wrong format, incomplete header and short copy never publish a path',
    () async {
      for (final bytes in [
        Uint8List(0),
        Uint8List(56),
        headerFixture().sublist(0, 48),
      ]) {
        await expectLater(
          importLocalWhisperModel(
            bytes: Stream.value(bytes),
            folder: folder,
            filename: 'bad.bin',
            version: 'bad',
          ),
          throwsFormatException,
        );
        expect(await folder.list().length, 0);
      }
      await expectLater(
        importLocalWhisperModel(
          bytes: Stream.value(headerFixture()),
          folder: folder,
          filename: 'short.bin',
          version: 'short',
          expectedBytes: 100,
        ),
        throwsFormatException,
      );
      expect(await folder.list().length, 0);
    },
  );

  test(
    'interrupted import keeps the previous model and removes the partial copy',
    () async {
      final old = File('${folder.path}/previous.bin');
      await old.writeAsBytes([1, 2, 3]);
      Stream<List<int>> interrupted() async* {
        yield headerFixture();
        throw const FileSystemException('Read grant lost');
      }

      await expectLater(
        importLocalWhisperModel(
          bytes: interrupted(),
          folder: folder,
          filename: 'new.bin',
          version: 'interrupted',
        ),
        throwsA(isA<FileSystemException>()),
      );
      expect(await old.readAsBytes(), [1, 2, 3]);
      expect(await folder.list().length, 1);
    },
  );
}
