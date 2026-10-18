import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

final class _SelectedFile extends PlatformFile {
  _SelectedFile(this.name, List<int> bytes) : bytes = Uint8List.fromList(bytes);

  @override
  final String name;
  final Uint8List bytes;
  var reads = 0;

  @override
  Uri get uri => Uri.parse('content://picker-fixture/$name');
  @override
  Never get xFile => throw UnsupportedError('Stream-only selection');
  @override
  int lengthSync() => bytes.length;
  @override
  Future<int> length() async => bytes.length;
  @override
  Future<Uint8List> readAsBytes() async => bytes;
  @override
  Stream<Uint8List> readAsByteStream() {
    reads++;
    return Stream.value(bytes);
  }
}

class _Picker extends FilePickerPlatform {
  PlatformFile? selected;
  FileType? requestedType;
  List<String>? requestedExtensions;

  @override
  Future<PlatformFile?> pickFile({
    String? dialogTitle,
    String? initialDirectory,
    FileType type = FileType.any,
    List<String>? allowedExtensions,
    Function(FilePickerStatus)? onFileLoading,
    int compressionQuality = 0,
    AndroidOptions androidOptions = const AndroidOptions(),
    DarwinOptions darwinOptions = const DarwinOptions(),
    WindowsOptions windowsOptions = const WindowsOptions(),
    LinuxOptions linuxOptions = const LinuxOptions(),
    WebOptions webOptions = const WebOptions(),
  }) async {
    requestedType = type;
    requestedExtensions = allowedExtensions;
    return selected;
  }
}

class _UnusedApi implements WorkspaceApi {
  @override
  dynamic noSuchMethod(Invocation invocation) => throw StateError(
    'File selection must not dispatch a workspace operation',
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('dev.linewise/media');
  late Directory root;
  late WorkspaceController workspace;
  late FilePickerPlatform previousPicker;
  late _Picker picker;

  setUp(() async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    previousPicker = FilePickerPlatform.instance;
    picker = _Picker();
    FilePickerPlatform.instance = picker;
    root = await Directory('build/test-private-file-picker')
        .create(recursive: true);
    root = await root.createTemp('case-');
    workspace = WorkspaceController(
      api: _UnusedApi(),
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'unused',
      ),
    );
  });

  tearDown(() async {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
    FilePickerPlatform.instance = previousPicker;
    debugDefaultTargetPlatformOverride = null;
    workspace.dispose();
    await root.delete(recursive: true);
  });

  test('Android subtitle selection avoids MIME filtering and copies supported files', () async {
    for (final extension in ['vtt', 'SRT', 'txt', 'ass', 'lrc']) {
      final selected = _SelectedFile('course.$extension', [1, 2, 3]);
      picker.selected = selected;
      final path = await pickPrivateFile(workspace, subtitle: true);
      expect(picker.requestedType, FileType.any);
      expect(picker.requestedExtensions, isNull);
      expect(path, endsWith('-course.$extension'));
      expect(await File(path!).readAsBytes(), selected.bytes);
      expect(selected.reads, 1);
    }
  });

  test(
    'unsupported subtitle selection is rejected before reading or copying',
    () async {
      final selected = _SelectedFile('course.wav', [1, 2, 3]);
      picker.selected = selected;
      await expectLater(
        pickPrivateFile(workspace, subtitle: true),
        throwsFormatException,
      );
      expect(selected.reads, 0);
      expect(await root.list().toList(), isEmpty);
    },
  );

  test('cancelled Android selection creates no private files', () async {
    expect(await pickPrivateFile(workspace, subtitle: true), isNull);
    expect(await pickPrivateModel(workspace), isNull);
    expect(await pickPrivateAlignmentModel(workspace), isNull);
    expect(await root.list().toList(), isEmpty);
  });

  test(
    'Android bin picker still checks the Whisper header before publication',
    () async {
      final models = await Directory('${root.path}/models').create();
      final previous = await File('${models.path}/previous.bin')
          .writeAsBytes([9]);
      picker.selected = _SelectedFile('wrong.bin', List.filled(56, 0));
      await expectLater(pickPrivateModel(workspace), throwsFormatException);
      expect(picker.requestedType, FileType.any);
      expect(picker.requestedExtensions, isNull);
      expect(await models.list().length, 1);
      expect(await previous.readAsBytes(), [9]);

      // Header-only transport fixture, not real model weights or inference.
      final header = Uint8List(56);
      final fields = ByteData.sublistView(header);
      fields.setUint32(0, 0x67676d6c, Endian.little);
      for (var i = 0; i < 10; i++) {
        fields.setInt32(4 + i * 4, 1, Endian.little);
      }
      picker.selected = _SelectedFile('valid.BIN', header);
      final path = await pickPrivateModel(workspace);
      expect(await File(path!).readAsBytes(), header);
    },
  );

  test(
    'model extensions are checked before either model importer reads bytes',
    () async {
      final whisper = _SelectedFile('weights.onnx', [1, 2, 3]);
      picker.selected = whisper;
      await expectLater(pickPrivateModel(workspace), throwsFormatException);
      final alignment = _SelectedFile('weights.bin', [1, 2, 3]);
      picker.selected = alignment;
      await expectLater(
        pickPrivateAlignmentModel(workspace),
        throwsFormatException,
      );
      expect(whisper.reads, 0);
      expect(alignment.reads, 0);
      expect(await root.list().toList(), isEmpty);
    },
  );

  test('Android ONNX selection still waits for native inspection of the complete partial', () async {
    var valid = false;
    var inspections = 0;
    final selected = _SelectedFile('alignment.ONNX', [8, 9, 10, 11]);
    picker.selected = selected;
    // This mocks the inspection transport only; real ONNX validity remains native.
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
          expect(call.method, 'validateAlignmentModel');
          final path = (call.arguments as Map)['path'] as String;
          expect(path, endsWith('.part'));
          expect(await File(path).readAsBytes(), selected.bytes);
          inspections++;
          return valid;
        });
    await expectLater(
      pickPrivateAlignmentModel(workspace),
      throwsFormatException,
    );
    expect(await Directory('${root.path}/models').list().toList(), isEmpty);
    valid = true;
    final path = await pickPrivateAlignmentModel(workspace);
    expect(picker.requestedType, FileType.any);
    expect(picker.requestedExtensions, isNull);
    expect(inspections, 2);
    expect(await File(path!).readAsBytes(), selected.bytes);
  });

  test(
    'Windows retains custom extension filters for subtitle and both models',
    () async {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      await pickPrivateFile(workspace, subtitle: true);
      expect(picker.requestedType, FileType.custom);
      expect(picker.requestedExtensions, ['srt', 'vtt', 'ass', 'lrc', 'txt']);
      await pickPrivateModel(workspace);
      expect(picker.requestedType, FileType.custom);
      expect(picker.requestedExtensions, ['bin']);
      await pickPrivateAlignmentModel(workspace);
      expect(picker.requestedType, FileType.custom);
      expect(picker.requestedExtensions, ['onnx']);
    },
  );
}
