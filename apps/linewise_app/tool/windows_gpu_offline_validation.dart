/// Explicit development shell over a copied, closed GPU proof database.
/// Build this target explicitly; never launch the default workspace.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:uuid/uuid.dart';
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

import 'native_validation.dart' show frame, invokeActualButton, waitIdle;

void _check(bool value, String message) {
  if (!value) throw StateError(message);
}

String _path(String value) {
  final normalized = value.replaceAll('\\', '/');
  return Platform.isWindows ? normalized.toLowerCase() : normalized;
}

/// File validation only: no database, FFI, player or model initialization.
Future<Directory> gpuGuiRoot(String path, String sourceDatabase) async {
  if (path.isEmpty || sourceDatabase.isEmpty) {
    throw ArgumentError(
      'Explicit private root and closed source database required',
    );
  }
  final root = Directory(await Directory(path).resolveSymbolicLinks());
  final target = root.parent;
  final repo = target.parent;
  _check(
    _path(target.path).split('/').last == 'target' &&
        _path(root.path)
            .split('/')
            .last
            .startsWith('windows-gpu-offline-gui-') &&
        await File('${repo.path}/Cargo.toml').exists() &&
        await File('${repo.path}/apps/linewise_app/pubspec.yaml').exists(),
    'Use an explicit repository target/windows-gpu-offline-gui-* root',
  );
  final source = File(await File(sourceDatabase).resolveSymbolicLinks());
  _check(
    _path(source.path)
            .startsWith('${_path(target.path)}/windows-offline-real-course-') &&
        _path(source.path).endsWith('/case/state.sqlite'),
    'Source must be the prior private GPU proof database',
  );
  final copy = File('${root.path}/linewise.sqlite');
  _check(
    await copy.exists(),
    'Stage a copied linewise.sqlite; this entry does not copy or create a database',
  );
  for (final db in [source, copy]) {
    final wal = File('${db.path}-wal');
    _check(
      !await wal.exists() || await wal.length() == 0,
      'Close/checkpoint source and destination before staging',
    );
  }
  _check(
    !await File('${root.path}/settings.json').exists(),
    'Use a fresh GUI root without service settings',
  );
  final outbox = Directory('${root.path}/outbox');
  _check(
    !await outbox.exists() || await outbox.list().isEmpty,
    'Use a fresh GUI root without pending outbox work',
  );
  _check(
    !await File('${root.path}/gpu-offline-gui.json').exists(),
    'Use a new report root for each run',
  );
  return root;
}

Future<File> _artifact(String value, Directory root) async {
  _check(value.isNotEmpty, 'Explicit DLL, worker and model paths required');
  final file = File(await File(value).resolveSymbolicLinks());
  _check(
    _path(file.path).startsWith('${_path(root.parent.path)}/'),
    'Artifacts must stay inside this checkout target directory',
  );
  return file;
}

Future<String> _sha(File file) async {
  // Identity IO only; this child never starts the GPU worker or loads a model.
  final reply = await Process.run(r'C:\Windows\System32\certutil.exe', [
    '-hashfile',
    file.path,
    'SHA256',
  ]);
  _check(reply.exitCode == 0, 'File identity read failed');
  return const LineSplitter()
      .convert(reply.stdout.toString())
      .map((line) => line.trim())
      .where((line) => RegExp(r'^[a-fA-F0-9]{64}$').hasMatch(line))
      .single
      .toLowerCase();
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  _check(Platform.isWindows, 'Windows proof target only');
  final root = await gpuGuiRoot(
    const String.fromEnvironment('LINEWISE_GPU_GUI_ROOT'),
    const String.fromEnvironment('LINEWISE_GPU_GUI_SOURCE_DB'),
  );
  final source = File(
    const String.fromEnvironment('LINEWISE_GPU_GUI_SOURCE_DB'),
  );
  final dll = await _artifact(
    const String.fromEnvironment('LINEWISE_GPU_GUI_DLL'),
    root,
  );
  final worker = await _artifact(
    const String.fromEnvironment('LINEWISE_GPU_GUI_WORKER'),
    root,
  );
  final model = await _artifact(
    const String.fromEnvironment('LINEWISE_GPU_GUI_MODEL'),
    root,
  );
  _check(
    _path(dll.path).endsWith('/linewise_ffi.dll'),
    'Explicit linewise_ffi.dll required',
  );
  final report = <String, dynamic>{
    'schema_version': 1,
    'scope': 'complete Windows shell, real FFI and MediaKit over an existing GPU offline course',
    'status': 'started',
    'root': root.path,
    'source_database': source.path,
    'inference_requested': false,
    'import_requested': false,
    'credentials_loaded': false,
    'human_listening': 'not_performed',
    'video_texture_acceptance': false,
    'errors': <String>[],
    'states': <dynamic>[],
    'player_trace': <String>[],
  };
  final output = File('${root.path}/gpu-offline-gui.json');
  void save() => output.writeAsStringSync(
    const JsonEncoder.withIndent('  ').convert(report),
    flush: true,
  );
  final oldError = FlutterError.onError;
  FlutterError.onError = (details) {
    (report['errors'] as List).add(details.exceptionAsString());
    save();
    FlutterError.presentError(details);
  };
  WorkspaceController? workspace;
  var initialized = false;
  var code = 2;
  final watchdog = Timer(const Duration(seconds: 75), () {
    (report['errors'] as List).add('GUI proof watchdog expired');
    save();
    exit(2);
  });
  try {
    report['source_database_sha256_before'] = await _sha(source);
    report['copied_database_sha256_before'] = await _sha(
      File('${root.path}/linewise.sqlite'),
    );
    _check(
      report['source_database_sha256_before'] ==
          report['copied_database_sha256_before'],
      'Stage a byte-identical closed database copy',
    );
    report['artifacts'] = {
      for (final entry in {
        'dll': dll,
        'worker': worker,
        'model': model,
      }.entries)
        entry.key: {
          'path': entry.value.path,
          'sha256': await _sha(entry.value),
        },
    };
    save();
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll.path));
    initialized = true;
    late WorkspaceController controller;
    final player = MediaKitDevice(
      onEvent: (event) => controller.playbackEvent(event),
      onInvalidate: () => controller.invalidateDevicePlayback(),
      onError: (error) {
        (report['errors'] as List).add('Player: $error');
        controller.playbackFailure(error);
        save();
      },
      onTrace: (line) {
        (report['player_trace'] as List).add(line);
      },
    );
    final api = NativeWorkspaceApi(platformIsAndroid: false);
    controller = WorkspaceController(
      api: api,
      root: root,
      device: player,
      queueProcessing: true,
      cancelCurrent: api.cancel,
      loadSecrets: () async => <String, String>{},
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
    );
    workspace = controller;
    final capture = GlobalKey();
    final nav = ShellNav()..selectRoot(ShellPageId.study);
    runApp(
      MaterialApp(
        title: 'OMP GPU offline - private GUI proof',
        theme: ShellTheme.dark(),
        home: RepaintBoundary(
          key: capture,
          child: ShellPage(workspace: controller, nav: nav),
        ),
      ),
    );
    await controller.start();
    await controller.refresh();
    _check(
      controller.ready && controller.serviceSettingsLoaded,
      'Private workspace did not become Ready',
    );
    _check(
      controller.serviceConfig['profiles'] is List &&
          (controller.serviceConfig['profiles'] as List).isEmpty,
      'No cloud profile is allowed',
    );
    await controller.refreshProcessing();
    _check(
      controller.queueDepth == 0 &&
          controller.processingJobs.every(
            (job) => const ['completed', 'cancelled'].contains(job['state']),
          ),
      'Queue must be idle and terminal',
    );
    final beforeJobs = controller.processingJobs
        .map((job) => job['request_id'])
        .toList();
    report['ready'] = controller.ready;
    report['jobs_before'] = controller.processingJobs;
    const requested = String.fromEnvironment('LINEWISE_GPU_GUI_MATERIAL_ID');
    _check(
      requested.isNotEmpty || controller.library.length == 1,
      'Specify one material ID when library is not singular',
    );
    final material = requested.isEmpty
        ? controller.library.single['material_id'] as String
        : requested;
    await controller.openCourse(material);
    _check(
      controller.sentences.length == 3 && !controller.readingOnly,
      'Expected existing three-sentence playable course',
    );
    _check(
      controller.sentences.every(
        (sentence) =>
            sentence['raw_text'] == sentence['clean_text'] &&
            sentence['translation'] == null,
      ),
      'Keep original text without translation',
    );
    report['course'] = controller.course;
    await frame();
    _check(capture.currentContext != null, 'Complete ShellPage did not mount');
    final second = controller.sentences[1];
    await controller.playbackIntent({
      'select': {'sentence_id': second['sentence_id']},
    });
    await controller.playbackIntent({
      'mode': {'mode': 'intensive'},
    });
    await frame();
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    final deadline = Stopwatch()..start();
    int? first;
    while (deadline.elapsedMilliseconds < 8000) {
      final clock = await player.readAudioClockMs();
      if (clock != null && clock > (second['start_ms'] as int) + 40) {
        first = clock;
        break;
      }
      await Future<void>.delayed(const Duration(milliseconds: 50));
    }
    _check(first != null, 'Real player audio clock did not enter sentence two');
    await Future<void>.delayed(const Duration(milliseconds: 220));
    final advanced = await player.readAudioClockMs();
    _check(
      advanced != null &&
          advanced > first! &&
          advanced < (second['end_ms'] as int),
      'Real player clock did not advance within sentence two',
    );
    report['second_sentence_audio_clock_ms'] = [first, advanced];
    report['second_sentence_playing'] = Map<String, dynamic>.from(
      controller.playback!,
    );
    await frame();
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    await player.flushCommands();
    _check(
      controller.playback?['playing'] == false,
      'Pause did not reach shared state',
    );
    report['native_pause_property'] = await player.readPlaybackProperty(
      'pause',
    );
    for (final mode in ['continuous', 'intensive']) {
      await controller.playbackIntent({
        'mode': {'mode': mode},
      });
      _check(
        controller.playback?['mode'] == mode &&
            controller.playback?['playing'] == false &&
            controller.playback?['pending_mode'] == null,
        'Paused mode switch did not reach shared state',
      );
      (report['states'] as List).add(
        Map<String, dynamic>.from(controller.playback!),
      );
    }
    await controller.flushPlaybackProgress();
    await controller.refreshProcessing();
    _check(
      jsonEncode(
            controller.processingJobs.map((job) => job['request_id']).toList(),
          ) ==
          jsonEncode(beforeJobs),
      'Playback proof must not enqueue processing work',
    );
    report['jobs_after'] = controller.processingJobs;
    _check(
      (report['errors'] as List).isEmpty,
      'Flutter/player reported errors',
    );
    report['status'] = 'passed';
    code = 0;
  } catch (error, stack) {
    (report['errors'] as List).add('$error\n$stack');
    report['status'] = 'failed';
  } finally {
    try {
      await workspace?.close();
      report['workspace_close'] = 'completed';
    } catch (error) {
      (report['errors'] as List).add('Close: $error');
      report['status'] = 'failed';
      code = 2;
    }
    runApp(const SizedBox.shrink());
    await frame();
    workspace?.dispose();
    if (initialized) RustLib.dispose();
    report['source_database_sha256_after'] = await _sha(source);
    if (report['source_database_sha256_before'] !=
        report['source_database_sha256_after']) {
      (report['errors'] as List).add('Original proof database changed');
      report['status'] = 'failed';
      code = 2;
    }
    watchdog.cancel();
    FlutterError.onError = oldError;
    save();
  }
  debugPrint('LINEWISE_GPU_GUI|${report['status']}|${output.path}');
  exit(code);
}
