import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/pages/import_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/ui.dart';

final class _SelectedFile extends PlatformFile {
  _SelectedFile(this.name, List<int> bytes, {this.failRead = false})
    : bytes = Uint8List.fromList(bytes);

  @override
  final String name;
  final Uint8List bytes;
  final bool failRead;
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
    if (failRead) return Stream.error(StateError('fixture read failure'));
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
  Future<dynamic> Function(Map<String, dynamic>)? inspect;
  @override
  Future<dynamic> query(Map<String, dynamic> command) {
    if (inspect != null) return inspect!(command);
    throw StateError('File selection must not dispatch a workspace operation');
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => throw StateError(
    'File selection must not dispatch a workspace operation',
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late Directory root;
  late WorkspaceController workspace;
  late FilePickerPlatform previousPicker;
  late _Picker picker;
  late _UnusedApi api;

  setUp(() async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    previousPicker = FilePickerPlatform.instance;
    picker = _Picker();
    api = _UnusedApi();
    FilePickerPlatform.instance = picker;
    root = await Directory('build/test-private-file-picker')
        .create(recursive: true);
    root = await root.createTemp('case-');
    workspace = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'unused',
      ),
    );
  });

  tearDown(() async {
    FilePickerPlatform.instance = previousPicker;
    debugDefaultTargetPlatformOverride = null;
    workspace.dispose();
    await root.delete(recursive: true);
  });

  test('Android subtitle selection avoids MIME filtering and copies supported files', () async {
    for (final extension in ['vtt', 'SRT', 'txt', 'ass', 'lrc']) {
      final selected = _SelectedFile('course.$extension', [1, 2, 3]);
      picker.selected = selected;
      String? originalName;
      final path = await pickPrivateFile(
        workspace,
        subtitle: true,
        onSelectedName: (name) {
          originalName = name;
          expect(selected.reads, 1);
        },
      );
      expect(picker.requestedType, FileType.any);
      expect(picker.requestedExtensions, isNull);
      expect(path, endsWith('-course.$extension'));
      expect(await File(path!).readAsBytes(), selected.bytes);
      expect(selected.reads, 1);
      expect(originalName, selected.name);
    }
  });

  test(
    'unsupported subtitle selection is rejected before reading or copying',
    () async {
      final selected = _SelectedFile('course.wav', [1, 2, 3]);
      picker.selected = selected;
      var announced = false;
      await expectLater(
        pickPrivateFile(
          workspace,
          subtitle: true,
          onSelectedName: (_) => announced = true,
        ),
        throwsFormatException,
      );
      expect(announced, isFalse);
      expect(selected.reads, 0);
      expect(await root.list().toList(), isEmpty);
    },
  );

  test('cancelled Android selection creates no private files', () async {
    var announced = false;
    expect(
      await pickPrivateFile(
        workspace,
        subtitle: true,
        onSelectedName: (_) => announced = true,
      ),
      isNull,
    );
    expect(announced, isFalse);
    expect(await pickPrivateModel(workspace), isNull);
    expect(await pickPrivateAlignmentModel(workspace), isNull);
    expect(await root.list().toList(), isEmpty);
  });

  test(
    'failed private copy never publishes the original-name callback',
    () async {
      picker.selected = _SelectedFile('unreadable.srt', [1], failRead: true);
      var announced = false;
      await expectLater(
        pickPrivateFile(
          workspace,
          subtitle: true,
          onSelectedName: (_) => announced = true,
        ),
        // IOSink may report its close failure after the injected read error.
        throwsA(anyOf(isA<StateError>(), isA<FileSystemException>())),
      );
      expect(announced, isFalse);
    },
  );

  testWidgets(
    'import name defaults to original selection and remains editable before submission',
    (tester) async {
      final nav = ShellNav();
      Future<void> choose(String button, String label) async {
        await tester.tap(find.byKey(ValueKey(button)));
        final deadline = DateTime.now().add(const Duration(seconds: 2));
        while (find.text(label).evaluate().isEmpty) {
          if (DateTime.now().isAfter(deadline)) {
            fail('Private copy did not complete');
          }
          await tester.runAsync(
            () => Future<void>.delayed(const Duration(milliseconds: 5)),
          );
          await tester.pump();
        }
        await tester.pumpAndSettle();
      }

      try {
        workspace.ready = true;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: WorkspaceScope(
                notifier: workspace,
                child: ImportPage(nav: nav),
              ),
            ),
          ),
        );
        picker.selected = _SelectedFile('原字幕 e\u0301.srt', [1, 2, 3]);
        await choose('choose-subtitle', '已选择字幕或文稿：原字幕 e\u0301.srt');
        final field = find.byKey(const ValueKey('import-display-name'));
        expect(
          tester.widget<TextField>(field).controller!.text,
          '原字幕 e\u0301.srt',
        );
        expect(find.byKey(const ValueKey('submit-subtitle')), findsOneWidget);
        expect(nav.current, ShellPageId.import);
        picker.selected = _SelectedFile('原视频 中文.mp4', [4, 5, 6]);
        await choose('choose-media', '已选择：原视频 中文.mp4');
        expect(tester.widget<TextField>(field).controller!.text, '原视频 中文.mp4');
        await tester.enterText(field, '我修改的课程名');
        picker.selected = _SelectedFile('另一个视频.mp4', [7]);
        await choose('choose-media', '已选择：另一个视频.mp4');
        expect(tester.widget<TextField>(field).controller!.text, '我修改的课程名');
        expect(nav.current, ShellPageId.import);
      } finally {
        await tester.pumpWidget(const SizedBox.shrink());
        nav.dispose();
        // testWidgets verifies global platform overrides before tearDown runs.
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );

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

  test(
    'ONNX selection waits for shared inspection of the complete partial',
    () async {
      var valid = false;
      var inspections = 0;
      final selected = _SelectedFile('alignment.ONNX', [8, 9, 10, 11]);
      picker.selected = selected;
      // Inspection transport only; actual ONNX validity stays in shared Rust.
      api.inspect = (command) async {
        expect(command.keys, ['inspect_alignment_model']);
        final path =
            (command['inspect_alignment_model'] as Map)['path'] as String;
        expect(path, endsWith('.part'));
        expect(await File(path).readAsBytes(), selected.bytes);
        inspections++;
        if (!valid) throw const FormatException('ctc.invalid_model');
        return {'format': 'linewise-ctc-onnx-ls960-v1'};
      };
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
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      final windowsPath = await pickPrivateAlignmentModel(workspace);
      expect(picker.requestedType, FileType.custom);
      expect(inspections, 3);
      expect(await File(windowsPath!).readAsBytes(), selected.bytes);
    },
  );

  test('optional VAD selection uses the shared inspector and keeps failed imports private', () async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    var valid = false;
    var inspections = 0;
    final selected = _SelectedFile('silero.onnx', [8, 9, 10, 11]);
    picker.selected = selected;
    api.inspect = (command) async {
      expect(command.keys, ['inspect_silero_model']);
      final path = (command['inspect_silero_model'] as Map)['path'] as String;
      expect(path, endsWith('.part'));
      expect(await File(path).readAsBytes(), selected.bytes);
      inspections++;
      if (!valid) throw const FormatException('silero_incompatible_io');
      return {'format': 'silero-onnx-16k-recurrent-v1'};
    };
    await expectLater(
      pickPrivateAcousticModel(workspace),
      throwsFormatException,
    );
    expect(await Directory('${root.path}/models').list().toList(), isEmpty);
    valid = true;
    final path = await pickPrivateAcousticModel(workspace);
    expect(inspections, 2);
    expect(picker.requestedType, FileType.custom);
    expect(await File(path!).readAsBytes(), selected.bytes);
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    final androidPath = await pickPrivateAcousticModel(workspace);
    expect(picker.requestedType, FileType.any);
    expect(picker.requestedExtensions, isNull);
    expect(inspections, 3);
    expect(androidPath, isNot(path));
    expect(await File(androidPath!).readAsBytes(), selected.bytes);
    expect(await File(path).readAsBytes(), selected.bytes);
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
