import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';
import 'package:linewise_app/src/workspace/queue_transport.dart';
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

/// Transport-only fake. Real widgets/controller and the production typed queue
/// builder run; this stub grants no evidence of Rust execution or cancellation.
class _QueueCommandCapture extends _UnusedApi {
  _QueueCommandCapture({this.outboxDirectory});
  final Directory? outboxDirectory;
  Map<String, dynamic>? durableIntentAtSubmit;
  final commands = <Map<String, dynamic>>[];
  final jobs = <Map<String, dynamic>>[];
  @override
  Future<dynamic> write(PendingWrite request) =>
      submitProcessing(request, query);
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    commands.add(command);
    if (command.containsKey('queue_get')) return null;
    if (command['queue_submit'] case final Map submit) {
      final command = submit['command'] as Map;
      final operation = command.keys.single as String;
      final id = command[operation]['request']['idempotency_key'];
      if (outboxDirectory != null) {
        durableIntentAtSubmit = jsonDecode(
          await File('${outboxDirectory!.path}/$id.json').readAsString(),
        ) as Map<String, dynamic>;
      }
      final job = <String, dynamic>{
        'request_id': id,
        'operation': operation,
        'enqueue_seq': 1,
        'state': 'queued',
        'stage': null,
        'revision': 7,
        'generation': 0,
        'cancel_requested': false,
        'created_at_ms': submit['now_ms'],
        'failure': null,
        'allowed_actions': ['cancel'],
        'result': null,
      };
      jobs.add(job);
      return job;
    }
    if (command.containsKey('queue_snapshot')) {
      return {'jobs': jobs, 'queue_depth': jobs.length};
    }
    if (command['queue_cancel'] case final Map request) {
      return {'request_id': request['request_id']};
    }
    return <dynamic>[];
  }
}

class _ImportSubmissionWorkspace extends WorkspaceController {
  _ImportSubmissionWorkspace(
    Directory directory, {
    super.queueProcessing = false,
  }) : super(
         api: _UnusedApi(),
         root: directory,
         outbox: RequestOutbox(
           Directory('${directory.path}/outbox'),
           newId: () => 'unused',
         ),
       ) {
    ready = true;
  }
  final submissions = <Map<String, dynamic>>[];
  Completer<void>? pendingSubmission;

  @override
  Future<void> importSubtitle(
    String path,
    String language, {
    String? audioPath,
    String? displayName,
    String? defaultDisplayName,
    String? textProcessing,
  }) async {
    submissions.add({
      'route': 'subtitle',
      'path': path,
      'language': language,
      'audio_path': audioPath,
      'display_name': displayName,
      'default_display_name': ?defaultDisplayName,
      'text_processing': ?textProcessing,
    });
    await pendingSubmission?.future;
  }

  @override
  Future<void> importAudio(
    String path,
    String language, {
    String? displayName,
    String? defaultDisplayName,
    String? preparationTargetLanguage,
  }) async {
    submissions.add({
      'route': 'audio',
      'path': path,
      'language': language,
      'preparation_target_language': ?preparationTargetLanguage,
      'display_name': displayName,
      'default_display_name': ?defaultDisplayName,
    });
    await pendingSubmission?.future;
  }

  void selectOfflineMode(bool pureOffline) {
    preferences = {
      'windows_gpu_offline_v1': true,
      'windows_local_text_services_v1': !pureOffline,
    };
    serviceConfig = {
      'profiles': <dynamic>[],
      'routes': <String, dynamic>{},
      'speech': {
        'routes': {
          'file_asr': {'kind': 'local_whisper'},
        },
      },
    };
    notifyListeners();
  }

  @override
  Future<void> attachMedia(String? path) async {
    submissions.add({
      'route': 'attach',
      'path': path,
      'material_id': materialId,
    });
  }
}

Future<void> _reveal(WidgetTester tester, Finder target) async {
  if (target.evaluate().isEmpty) {
    final scrollable = find
        .descendant(
          of: find.byKey(const ValueKey('workspace-scroll')),
          matching: find.byType(Scrollable),
        )
        .first;
    final position = tester.state<ScrollableState>(scrollable).position;
    position.jumpTo(position.minScrollExtent);
    await tester.pump();
    if (target.evaluate().isEmpty) {
      await tester.scrollUntilVisible(target, 160, scrollable: scrollable);
    }
  }
  await tester.ensureVisible(target);
  await tester.pump();
}

Future<void> _choose(WidgetTester tester, String button, String label) async {
  final target = find.byKey(ValueKey(button));
  await _reveal(tester, target);
  await tester.tap(target);
  final deadline = DateTime.now().add(const Duration(seconds: 2));
  while (find.text(label).evaluate().isEmpty) {
    if (DateTime.now().isAfter(deadline)) fail('Private copy did not complete');
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 5)),
    );
    await tester.pump();
  }
  await tester.pumpAndSettle();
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
    final parentPath = await Directory('build/test-private-file-picker')
        .resolveSymbolicLinks();
    final targetPath = await root.resolveSymbolicLinks();
    if (!targetPath.startsWith('$parentPath${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped its own parent');
    }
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
    'confirmation and stop buttons forward one saved UUID through shared typed queue transport',
    (tester) async {
      workspace.dispose();
      const id = '019a0000-0000-7000-8000-000000000901';
      final capture = _QueueCommandCapture();
      final controller = WorkspaceController(
        api: capture,
        root: root,
        queueProcessing: true,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: () => id,
        ),
      )..ready = true;
      workspace = controller;
      final nav = ShellNav();
      const body = '1\n00:00:00,000 --> 00:00:01,000\nOriginal fixture 😀.\n';
      try {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: WorkspaceScope(
                notifier: controller,
                child: ImportPage(nav: nav),
              ),
            ),
          ),
        );
        await _reveal(
          tester,
          find.byKey(const ValueKey('document-only-import')),
        );
        await tester.tap(find.text('仅导入字幕或文稿'));
        await tester.pumpAndSettle();
        picker.selected = _SelectedFile('lesson.srt', utf8.encode(body));
        await _choose(tester, 'choose-document-only', '仅文稿已选择：lesson.srt');
        expect(
          capture.commands.where((c) => c.containsKey('queue_submit')),
          isEmpty,
        );
        final confirm = find.byKey(const ValueKey('submit-document-only'));
        await _reveal(tester, confirm);
        await tester.runAsync(() async {
          await tester.tap(confirm);
          final deadline = DateTime.now().add(const Duration(seconds: 3));
          while (controller.busy || controller.lastSubmittedJobId == null) {
            if (DateTime.now().isAfter(deadline)) {
              fail('Confirmation command did not settle');
            }
            await Future<void>.delayed(const Duration(milliseconds: 5));
          }
        });
        await tester.pump();
        final submit =
            capture.commands
                    .where((c) => c.containsKey('queue_submit'))
                    .single['queue_submit']
                as Map;
        expect(submit['command'], {
          'subtitle': {
            'request': {
              'idempotency_key': id,
              'source': utf8.encode(body),
              'format': 'srt',
              'language': 'en',
              'media_duration_ms': null,
            },
          },
        });
        expect(submit['default_display_name'], 'lesson.srt');
        expect(controller.lastSubmittedJobId, id);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: ProcessingJobsPanel(workspace: controller)),
          ),
        );
        final stop = find.byKey(const ValueKey('cancel-job-$id'));
        expect(stop, findsOneWidget);
        await tester.runAsync(() async {
          await tester.tap(stop);
        });
        await tester.pump();
        expect(
          capture.commands.where((c) => c.containsKey('queue_cancel')).single,
          {
            'queue_cancel': {'request_id': id, 'expected_revision': 7},
          },
        );
        expect(
          capture.commands.where((c) => c.containsKey('queue_submit')),
          hasLength(1),
        );
        // The fake does not transition the job: only button command mapping is proved.
        expect(capture.jobs.single['state'], 'queued');
      } finally {
        await tester.pumpWidget(const SizedBox());
        nav.dispose();
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );

  testWidgets(
    'MP4 confirmation and stop forward audio source config and saved UUID through typed queue transport',
    (tester) async {
      workspace.dispose();
      const id = '019a0000-0000-7000-8000-000000000902';
      final outboxDirectory = Directory('${root.path}/outbox');
      final capture = _QueueCommandCapture(outboxDirectory: outboxDirectory);
      final controller =
          WorkspaceController(
              api: capture,
              root: root,
              queueProcessing: true,
              outbox: RequestOutbox(outboxDirectory, newId: () => id),
            )
            ..ready = true
            ..preferences = {
              'windows_gpu_offline_v1': true,
              'windows_local_text_services_v1': true,
              'local_whisper_model_path': '${root.path}/models/fixture.bin',
              'local_alignment_model_path':
                  '${root.path}/models/fixture-ctc.onnx',
            }
            ..serviceConfig = {
              'profiles': [
                {
                  'id': 'text-fixture',
                  'endpoint': 'https://example.invalid/v1/chat/completions',
                  'model': 'fixture-model',
                  'credential_ref': 'fixture-ref',
                  'timeout_ms': 30000,
                },
              ],
              'routes': {'text_processing': 'text-fixture'},
              'speech': {
                'routes': {
                  'file_asr': {'kind': 'local_whisper'},
                },
              },
            }
            ..runtimePaths = {
              'whisper_executable': '${root.path}/runtime/whisper.exe',
              'ffmpeg_path': '${root.path}/runtime/ffmpeg.exe',
              'ffprobe_path': '${root.path}/runtime/ffprobe.exe',
            };
      workspace = controller;
      final nav = ShellNav();
      try {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: WorkspaceScope(
                notifier: controller,
                child: ImportPage(nav: nav),
              ),
            ),
          ),
        );
        expect(controller.windowsLocalTextServicesSelected, isTrue);
        expect(find.text('本地 GPU Whisper · 使用已配置的文字服务'), findsOneWidget);
        picker.selected = _SelectedFile('lesson-video.mp4', [4, 5, 6]);
        await _choose(tester, 'choose-media', '已选择音视频：lesson-video.mp4');
        final target = find.byKey(const ValueKey('import-preparation-target'));
        await _reveal(tester, target);
        await tester.tap(target);
        await tester.pumpAndSettle();
        await tester.tap(find.text('中文').last);
        await tester.pumpAndSettle();
        expect(
          capture.commands.where((c) => c.containsKey('queue_submit')),
          isEmpty,
        );
        final confirm = find.byKey(const ValueKey('start-course'));
        await _reveal(tester, confirm);
        await tester.runAsync(() async {
          await tester.tap(confirm);
          final deadline = DateTime.now().add(const Duration(seconds: 3));
          while (controller.busy || controller.lastSubmittedJobId == null) {
            if (DateTime.now().isAfter(deadline)) {
              fail('Audio confirmation command did not settle');
            }
            await Future<void>.delayed(const Duration(milliseconds: 5));
          }
        });
        await tester.pump();
        final submit =
            capture.commands
                    .where((c) => c.containsKey('queue_submit'))
                    .single['queue_submit']
                as Map;
        final command = submit['command'] as Map;
        expect(command.keys, ['audio_source']);
        final audio = command['audio_source'] as Map;
        final request = audio['request'] as Map;
        final copiedPath = request['source_path'] as String;
        expect(copiedPath, startsWith('${root.path}/imports'));
        expect(copiedPath, endsWith('-lesson-video.mp4'));
        expect(await tester.runAsync(() => File(copiedPath).readAsBytes()), [
          4,
          5,
          6,
        ]);
        expect(request, {
          'idempotency_key': id,
          'source_path': copiedPath,
          'language': 'en',
          'sentence_policy': 'sentence_first_v1',
          'preparation': {
            'target_language': 'zh',
            'translation_recipe': 'neighbor_context_v1',
            'batch_review': {'mode': 'disabled'},
          },
        });
        expect(audio['config'], {
          'runtime': 'whisper_cpp_cuda_v1',
          'offline_alignment': {
            'model_path': '${root.path}/models/fixture-ctc.onnx',
            'job_root': '${root.path}/offline-alignment',
          },
          'executable': '${root.path}/runtime/whisper.exe',
          'ffmpeg': '${root.path}/runtime/ffmpeg.exe',
          'model_dir': File('${root.path}/models/fixture.bin').parent.path,
          'model': 'fixture.bin',
          'job_root': '${root.path}/speech',
          'ffprobe_path': '${root.path}/runtime/ffprobe.exe',
        });
        expect(capture.durableIntentAtSubmit!['id'], id);
        expect(capture.durableIntentAtSubmit!['route'], 'queue_audio');
        expect(
          capture.durableIntentAtSubmit!['receipt_kind'],
          'queueAdmission',
        );
        expect(
          capture.durableIntentAtSubmit!['payload']['source_path'],
          copiedPath,
        );
        expect(submit['default_display_name'], 'lesson-video.mp4');
        expect(controller.lastSubmittedJobId, id);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: ProcessingJobsPanel(workspace: controller)),
          ),
        );
        final stop = find.byKey(const ValueKey('cancel-job-$id'));
        expect(stop, findsOneWidget);
        await tester.runAsync(() async {
          await tester.tap(stop);
        });
        await tester.pump();
        expect(
          capture.commands.where((c) => c.containsKey('queue_cancel')).single,
          {
            'queue_cancel': {'request_id': id, 'expected_revision': 7},
          },
        );
        expect(
          capture.commands.where((c) => c.containsKey('queue_submit')),
          hasLength(1),
        );
        // Deliberately unchanged fake state proves transport only, not execution.
        expect(capture.jobs.single['state'], 'queued');
        expect(tester.takeException(), isNull);
      } finally {
        await tester.pumpWidget(const SizedBox());
        nav.dispose();
        debugDefaultTargetPlatformOverride = null;
      }
    },
    skip: !Platform.isWindows,
  );

  testWidgets(
    'import name defaults to original selection and remains editable before submission',
    (tester) async {
      workspace.dispose();
      final controller = _ImportSubmissionWorkspace(root);
      workspace = controller;
      final nav = ShellNav();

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
        expect(find.byKey(const ValueKey('choose-subtitle')), findsNothing);
        picker.selected = _SelectedFile('原视频 中文.mp4', [4, 5, 6]);
        await _choose(tester, 'choose-media', '已选择音视频：原视频 中文.mp4');
        final field = find.byKey(const ValueKey('import-display-name'));
        expect(tester.widget<TextField>(field).controller!.text, '原视频 中文.mp4');
        expect(find.byKey(const ValueKey('start-course')), findsOneWidget);
        expect(nav.current, ShellPageId.import);
        picker.selected = _SelectedFile('原字幕 e\u0301.srt', [1, 2, 3]);
        await _choose(tester, 'choose-subtitle', '已选择字幕或文稿：原字幕 e\u0301.srt');
        expect(tester.widget<TextField>(field).controller!.text, '原视频 中文.mp4');
        await tester.enterText(field, '我修改的课程名');
        picker.selected = _SelectedFile('另一个视频.mp4', [7]);
        await _choose(tester, 'choose-media', '已选择音视频：另一个视频.mp4');
        expect(tester.widget<TextField>(field).controller!.text, '我修改的课程名');
        expect(nav.current, ShellPageId.import);
        final start = find.byKey(const ValueKey('start-course'));
        await _reveal(tester, start);
        await tester.tap(start);
        await tester.pumpAndSettle();
        expect(controller.submissions.single['display_name'], '我修改的课程名');
        expect(
          controller.submissions.single.containsKey('default_display_name'),
          false,
        );
      } finally {
        await tester.pumpWidget(const SizedBox.shrink());
        nav.dispose();
        // testWidgets verifies global platform overrides before tearDown runs.
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );

  for (final target in <String?>[null, 'zh', 'en']) {
    testWidgets(
      'audio preparation target ${target ?? "unselected"} is explicit before submission',
      (tester) async {
        workspace.dispose();
        final controller = _ImportSubmissionWorkspace(root);
        workspace = controller;
        final nav = ShellNav();
        try {
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: WorkspaceScope(
                  notifier: controller,
                  child: ImportPage(nav: nav),
                ),
              ),
            ),
          );
          picker.selected = _SelectedFile('lesson.wav', [4, 5, 6]);
          await _choose(tester, 'choose-media', '已选择音视频：lesson.wav');
          final field = find.byKey(const ValueKey('import-preparation-target'));
          await _reveal(tester, field);
          expect(
            tester.widget<DropdownButtonFormField<String>>(field).initialValue,
            '',
          );
          expect(find.textContaining('未选语言时不生成译文'), findsOneWidget);
          if (target != null) {
            await tester.tap(field);
            await tester.pumpAndSettle();
            await tester.tap(find.text(target == 'zh' ? '中文' : '英语').last);
            await tester.pumpAndSettle();
          }
          final start = find.byKey(const ValueKey('start-course'));
          await _reveal(tester, start);
          await tester.tap(start);
          await tester.pumpAndSettle();
          expect(controller.submissions.single['route'], 'audio');
          expect(
            controller.submissions.single['preparation_target_language'],
            target,
          );
          if (target == null) {
            expect(
              controller.submissions.single.containsKey(
                'preparation_target_language',
              ),
              false,
            );
          }
          expect(tester.takeException(), isNull);
        } finally {
          await tester.pumpWidget(const SizedBox());
          nav.dispose();
          debugDefaultTargetPlatformOverride = null;
        }
      },
    );
  }
  testWidgets(
    'adding subtitles clears hidden automatic preparation rather than sending it elsewhere',
    (tester) async {
      workspace.dispose();
      final controller = _ImportSubmissionWorkspace(root);
      workspace = controller;
      final nav = ShellNav();
      try {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: WorkspaceScope(
                notifier: controller,
                child: ImportPage(nav: nav),
              ),
            ),
          ),
        );
        picker.selected = _SelectedFile('lesson.wav', [4, 5, 6]);
        await _choose(tester, 'choose-media', '已选择音视频：lesson.wav');
        final field = find.byKey(const ValueKey('import-preparation-target'));
        await _reveal(tester, field);
        await tester.tap(field);
        await tester.pumpAndSettle();
        await tester.tap(find.text('中文').last);
        await tester.pumpAndSettle();
        picker.selected = _SelectedFile('lesson.vtt', [7, 8]);
        await _choose(tester, 'choose-subtitle', '已选择字幕或文稿：lesson.vtt');
        expect(field, findsNothing);
        expect(find.textContaining('整理和翻译可在审查页明确发起'), findsOneWidget);
        final start = find.byKey(const ValueKey('start-course'));
        await _reveal(tester, start);
        await tester.tap(start);
        await tester.pumpAndSettle();
        expect(controller.submissions.single['route'], 'subtitle');
        expect(
          controller.submissions.single.containsKey(
            'preparation_target_language',
          ),
          false,
        );
        final remove = find.byKey(const ValueKey('remove-optional-subtitle'));
        await _reveal(tester, remove);
        await tester.tap(remove);
        await tester.pumpAndSettle();
        await _reveal(tester, field);
        expect(
          tester.widget<DropdownButtonFormField<String>>(field).initialValue,
          '',
        );
      } finally {
        await tester.pumpWidget(const SizedBox());
        nav.dispose();
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );
  testWidgets(
    'pure offline hides and clears a previously selected translation target',
    (tester) async {
      workspace.dispose();
      final controller = _ImportSubmissionWorkspace(root);
      workspace = controller;
      final nav = ShellNav();
      try {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: WorkspaceScope(
                notifier: controller,
                child: ImportPage(nav: nav),
              ),
            ),
          ),
        );
        picker.selected = _SelectedFile('lesson.wav', [4, 5, 6]);
        await _choose(tester, 'choose-media', '已选择音视频：lesson.wav');
        final field = find.byKey(const ValueKey('import-preparation-target'));
        await _reveal(tester, field);
        await tester.tap(field);
        await tester.pumpAndSettle();
        await tester.tap(find.text('中文').last);
        await tester.pumpAndSettle();
        controller.selectOfflineMode(true);
        await tester.pumpAndSettle();
        expect(field, findsNothing);
        controller.selectOfflineMode(false);
        await tester.pumpAndSettle();
        await _reveal(tester, field);
        expect(
          tester.widget<DropdownButtonFormField<String>>(field).initialValue,
          '',
        );
        controller.selectOfflineMode(true);
        await tester.pumpAndSettle();
        final start = find.byKey(const ValueKey('start-course'));
        await _reveal(tester, start);
        await tester.tap(start);
        await tester.pumpAndSettle();
        expect(controller.submissions.single['route'], 'audio');
        expect(
          controller.submissions.single.containsKey(
            'preparation_target_language',
          ),
          false,
        );
      } finally {
        await tester.pumpWidget(const SizedBox());
        nav.dispose();
        debugDefaultTargetPlatformOverride = null;
      }
    },
    skip: !Platform.isWindows,
  );

  for (final withSubtitle in [true, false]) {
    testWidgets(
      'one visible start action submits ${withSubtitle ? 'subtitle plus media' : 'media only'} once at compact width',
      (tester) async {
        workspace.dispose();
        final controller = _ImportSubmissionWorkspace(root);
        workspace = controller;
        final nav = ShellNav();
        tester.view.physicalSize = const Size(320, 640);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);
        try {
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: WorkspaceScope(
                  notifier: controller,
                  child: ImportPage(nav: nav),
                ),
              ),
            ),
          );
          final start = find.byKey(const ValueKey('start-course'));
          await _reveal(tester, start);
          expect(tester.widget<FilledButton>(start).onPressed, isNull);
          expect(find.text('请先选择音频或视频文件。'), findsOneWidget);
          expect(find.byKey(const ValueKey('choose-subtitle')), findsNothing);
          expect(find.text('确认并开始制课'), findsOneWidget);
          picker.selected = _SelectedFile('lesson.wav', [4, 5, 6]);
          await _choose(tester, 'choose-media', '已选择音视频：lesson.wav');
          if (withSubtitle) {
            picker.selected = _SelectedFile('unrelated-transcript.vtt', [
              1,
              2,
              3,
            ]);
            await _choose(
              tester,
              'choose-subtitle',
              '已选择字幕或文稿：unrelated-transcript.vtt',
            );
          } else {
            expect(find.text('字幕或文稿：未添加，将使用语音识别'), findsOneWidget);
          }
          expect(controller.submissions, isEmpty);
          await _reveal(tester, start);
          expect(start.hitTestable(), findsOneWidget);
          final bounds = tester.getRect(start);
          expect(bounds.left, greaterThanOrEqualTo(0));
          expect(bounds.right, lessThanOrEqualTo(320));
          expect(bounds.bottom, lessThanOrEqualTo(640));
          expect(
            find.byWidgetPredicate((widget) => widget is FilledButton),
            findsOneWidget,
            reason: 'Selecting files must not compete with the single primary confirmation',
          );
          controller.pendingSubmission = Completer<void>();
          await tester.tap(start);
          await tester.tap(start);
          expect(controller.submissions, hasLength(1));
          final submitted = controller.submissions.single;
          expect(submitted['route'], withSubtitle ? 'subtitle' : 'audio');
          expect(submitted['display_name'], isNull);
          expect(submitted['default_display_name'], 'lesson.wav');
          expect(submitted['language'], 'en');
          if (withSubtitle) {
            expect(submitted['path'], endsWith('-unrelated-transcript.vtt'));
            expect(submitted['audio_path'], endsWith('-lesson.wav'));
          } else {
            expect(submitted['path'], endsWith('-lesson.wav'));
          }
          controller.pendingSubmission!.complete();
          await tester.pumpAndSettle();
          expect(nav.current, ShellPageId.progress);
          expect(tester.takeException(), isNull);
        } finally {
          await tester.pumpWidget(const SizedBox());
          nav.dispose();
          debugDefaultTargetPlatformOverride = null;
        }
      },
    );
  }

  for (final filename in ['notes.txt', 'captions.srt']) {
    testWidgets(
      'secondary document-only entry preserves $filename without enabling playable-course confirmation',
      (tester) async {
        workspace.dispose();
        final controller = _ImportSubmissionWorkspace(root);
        workspace = controller;
        final nav = ShellNav();
        try {
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: WorkspaceScope(
                  notifier: controller,
                  child: ImportPage(nav: nav),
                ),
              ),
            ),
          );
          final secondary = find.byKey(const ValueKey('document-only-import'));
          await _reveal(tester, secondary);
          expect(
            find.byKey(const ValueKey('choose-document-only')),
            findsNothing,
            reason: 'Document-only workflow starts collapsed',
          );
          await tester.tap(find.text('仅导入字幕或文稿'));
          await tester.pumpAndSettle();
          picker.selected = _SelectedFile(filename, [1, 2, 3]);
          await _choose(tester, 'choose-document-only', '仅文稿已选择：$filename');
          expect(
            controller.submissions,
            isEmpty,
            reason: 'Selecting a file does not start model work',
          );
          final submit = find.byKey(const ValueKey('submit-document-only'));
          await _reveal(tester, submit);
          await tester.tap(submit);
          await tester.pumpAndSettle();
          expect(controller.submissions, hasLength(1));
          final captured = controller.submissions.single;
          expect(captured['route'], 'subtitle');
          expect(captured['path'], endsWith('-$filename'));
          expect(captured['audio_path'], isNull);
          expect(captured['display_name'], isNull);
          expect(captured['default_display_name'], filename);
          expect(nav.current, ShellPageId.progress);
          final primary = find.byKey(const ValueKey('start-course'));
          await _reveal(tester, primary);
          expect(
            tester.widget<FilledButton>(primary).onPressed,
            isNull,
            reason: 'Document-only selection is not a selected audio/video',
          );
          expect(tester.takeException(), isNull);
        } finally {
          await tester.pumpWidget(const SizedBox());
          nav.dispose();
          debugDefaultTargetPlatformOverride = null;
        }
      },
    );
  }

  testWidgets(
    'document custom name survives reselecting an original file and stays explicit',
    (tester) async {
      workspace.dispose();
      final controller = _ImportSubmissionWorkspace(root);
      workspace = controller;
      final nav = ShellNav();
      try {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: WorkspaceScope(
                notifier: controller,
                child: ImportPage(nav: nav),
              ),
            ),
          ),
        );
        await _reveal(
          tester,
          find.byKey(const ValueKey('document-only-import')),
        );
        await tester.tap(find.text('仅导入字幕或文稿'));
        await tester.pumpAndSettle();
        picker.selected = _SelectedFile('原始文稿.txt', [72, 105]);
        await _choose(tester, 'choose-document-only', '仅文稿已选择：原始文稿.txt');
        final field = find.byKey(const ValueKey('document-only-display-name'));
        await _reveal(tester, field);
        await tester.enterText(field, '用户命名文稿');
        picker.selected = _SelectedFile('另一份原始文稿.txt', [65, 66]);
        await _choose(tester, 'choose-document-only', '仅文稿已选择：另一份原始文稿.txt');
        expect(tester.widget<TextField>(field).controller!.text, '用户命名文稿');
        final submit = find.byKey(const ValueKey('submit-document-only'));
        await _reveal(tester, submit);
        await tester.tap(submit);
        await tester.pumpAndSettle();
        expect(controller.submissions.single['display_name'], '用户命名文稿');
        expect(
          controller.submissions.single.containsKey('default_display_name'),
          false,
        );
      } finally {
        await tester.pumpWidget(const SizedBox());
        nav.dispose();
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );

  for (final (documentOnly, processingMode) in [
    (false, offlineEnglishTextProcessing),
    (true, offlineEnglishTextProcessing),
    (false, offlineEnglishSentenceBoundariesV2),
    (true, offlineEnglishSentenceBoundariesV2),
  ]) {
    testWidgets(
      'Windows TXT $processingMode ${documentOnly ? 'document-only' : 'paired-media'} choice is explicit and stays local when changing language',
      (tester) async {
        debugDefaultTargetPlatformOverride = TargetPlatform.windows;
        workspace.dispose();
        final controller = _ImportSubmissionWorkspace(
          root,
          queueProcessing: true,
        );
        controller.preferences['windows_gpu_offline_v1'] = true;
        workspace = controller;
        final nav = ShellNav();
        tester.view.physicalSize = const Size(320, 640);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);
        try {
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: WorkspaceScope(
                  notifier: controller,
                  child: ImportPage(nav: nav),
                ),
              ),
            ),
          );
          if (documentOnly) {
            await _reveal(
              tester,
              find.byKey(const ValueKey('document-only-import')),
            );
            await tester.tap(find.text('仅导入字幕或文稿'));
            await tester.pumpAndSettle();
          } else {
            picker.selected = _SelectedFile('lesson.wav', [1, 2, 3]);
            await _choose(tester, 'choose-media', '已选择音视频：lesson.wav');
          }
          picker.selected = _SelectedFile('lesson.txt', [72, 105, 46]);
          await _choose(
            tester,
            documentOnly ? 'choose-document-only' : 'choose-subtitle',
            documentOnly ? '仅文稿已选择：lesson.txt' : '已选择字幕或文稿：lesson.txt',
          );
          final mode = find.byKey(
            ValueKey(
              documentOnly
                  ? 'document-text-processing'
                  : 'course-text-processing',
            ),
          );
          await _reveal(tester, mode);
          expect(
            tester.widget<DropdownButtonFormField<String>>(mode).initialValue,
            'configured',
          );
          expect(controller.submissions, isEmpty);
          tester.widget<DropdownButtonFormField<String>>(mode).onChanged!(
            processingMode,
          );
          await tester.pumpAndSettle();
          expect(
            find.textContaining(
              processingMode == offlineEnglishTextProcessing
                  ? '否则保存为阅读稿'
                  : '缺少音频或模型时保存为阅读稿',
            ),
            findsOneWidget,
          );
          expect(controller.submissions, isEmpty);

          final language = find.byKey(const ValueKey('import-language'));
          await _reveal(tester, language);
          tester.widget<DropdownButtonFormField<String>>(language).onChanged!(
            'zh',
          );
          await tester.pumpAndSettle();
          final submit = find.byKey(
            ValueKey(documentOnly ? 'submit-document-only' : 'start-course'),
          );
          await _reveal(tester, submit);
          expect(tester.widget<ButtonStyleButton>(submit).onPressed, isNull);
          expect(find.text('本地文稿划句仅支持英语，请切换原文语言或处理方式。'), findsOneWidget);
          expect(controller.submissions, isEmpty);

          await _reveal(tester, language);
          tester.widget<DropdownButtonFormField<String>>(language).onChanged!(
            'en',
          );
          await tester.pumpAndSettle();
          await _reveal(tester, submit);
          await tester.tap(submit);
          await tester.pumpAndSettle();
          final sent = controller.submissions.single;
          expect(sent['text_processing'], processingMode);
          expect(sent['language'], 'en');
          expect(sent['path'], endsWith('-lesson.txt'));
          expect(
            sent['audio_path'],
            documentOnly ? isNull : endsWith('-lesson.wav'),
          );
          expect(nav.current, ShellPageId.progress);
          expect(tester.takeException(), isNull);
        } finally {
          await tester.pumpWidget(const SizedBox());
          nav.dispose();
          debugDefaultTargetPlatformOverride = null;
        }
      },
      skip: !Platform.isWindows,
    );
  }

  testWidgets(
    'existing course media is a separate secondary action and never changes the new-course submission',
    (tester) async {
      workspace.dispose();
      final controller = _ImportSubmissionWorkspace(root)
        ..course = {
          'material_id': 'existing-course',
          'display_name': '之前打开的课程',
          'reading_only': false,
          'sentences': [],
        };
      workspace = controller;
      final nav = ShellNav();
      try {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: WorkspaceScope(
                notifier: controller,
                child: ImportPage(nav: nav),
              ),
            ),
          ),
        );
        picker.selected = _SelectedFile('replacement.wav', [7, 8]);
        await _choose(tester, 'choose-media', '已选择音视频：replacement.wav');
        final attach = find.byKey(
          const ValueKey('attach-current-course-media'),
        );
        await _reveal(tester, attach);
        expect(tester.widget<OutlinedButton>(attach).onPressed, isNotNull);
        expect(find.text('目标课程：之前打开的课程'), findsOneWidget);
        expect(find.text('此操作使用上方选择的音视频，不会新建课程。'), findsOneWidget);
        await tester.tap(attach);
        await tester.pump();
        expect(controller.submissions.single['route'], 'attach');
        expect(controller.submissions.single['material_id'], 'existing-course');
        expect(nav.current, ShellPageId.import);
        final start = find.byKey(const ValueKey('start-course'));
        await _reveal(tester, start);
        await tester.tap(start);
        await tester.pumpAndSettle();
        expect(controller.submissions.map((value) => value['route']), [
          'attach',
          'audio',
        ]);
        expect(nav.current, ShellPageId.progress);
        expect(tester.takeException(), isNull);
      } finally {
        await tester.pumpWidget(const SizedBox());
        nav.dispose();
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
