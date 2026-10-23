/// Explicit development target: new private GPU course, then a second process
/// reopens it. No default workspace, cloud credentials, SQL seed or ASR fixture.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:crypto/crypto.dart';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/client_runtime_log.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

import 'native_validation.dart' show frame, invokeActualButton, waitIdle;

part 'windows_gpu_offline_recovery_validation.dart';
part 'windows_gpu_offline_long_validation.dart';

void _check(bool value, String message) {
  if (!value) throw StateError(message);
}

String _path(String value) {
  final normalized = value.replaceAll('\\', '/');
  return Platform.isWindows ? normalized.toLowerCase() : normalized;
}

void _localOnly(Map config, Map secrets) {
  _check(secrets.isEmpty, 'No credentials may enter this validation');
  _check(
    (config['profiles'] as List? ?? []).isEmpty &&
        (config['routes'] as Map? ?? {}).values.every((v) => v == null),
    'No text service profiles or routes allowed',
  );
  final speech = config['speech'] as Map? ?? {};
  final routes = speech['routes'] as Map? ?? {};
  _check(
    (speech['profiles'] as List? ?? []).isEmpty &&
        routes.entries.every(
          (entry) =>
              entry.value is Map &&
              (entry.key == 'file_asr'
                  ? entry.value['kind'] == 'local_whisper'
                  : entry.key == 'dictation_asr' &&
                        entry.value['kind'] == 'disabled'),
        ),
    'Only local Whisper and disabled dictation are allowed',
  );
}

Future<int> _schemaVersion(File file) async {
  final handle = await file.open();
  try {
    final header = await handle.read(100);
    _check(
      header.length == 100 &&
          ascii.decode(header.take(16).toList()) == 'SQLite format 3\u0000',
      'Closed SQLite header required',
    );
    return ByteData.sublistView(header).getUint32(60, Endian.big);
  } finally {
    await handle.close();
  }
}

/// Read-only preflight, before FFI/player/model initialization. The runner must
/// create an empty target/windows-gpu-offline-import-* directory for first.
Future<Directory> gpuOfflineImportRoot(String value, String phase) async {
  if (_isRecoveryPhase(phase)) return gpuOfflineRecoveryRoot(value, phase);
  if (_isLongPhase(phase)) return gpuOfflineLongRoot(value, phase);
  if (value.isEmpty || !const ['first', 'reopen'].contains(phase)) {
    throw ArgumentError(
      'Explicit private root and first/reopen phase required',
    );
  }
  final root = Directory(await Directory(value).resolveSymbolicLinks());
  final target = root.parent;
  final repo = target.parent;
  _check(
    _path(target.path).split('/').last == 'target' &&
        _path(root.path)
            .split('/')
            .last
            .startsWith('windows-gpu-offline-import-') &&
        await File('${repo.path}/Cargo.toml').exists() &&
        await File('${repo.path}/apps/linewise_app/pubspec.yaml').exists(),
    'Use an explicit repository target/windows-gpu-offline-import-* root',
  );
  if (phase == 'first') {
    _check(
      await root.list().isEmpty,
      'First import requires a completely empty private root',
    );
    return root;
  }
  final proof =
      jsonDecode(await File('${root.path}/proof.json').readAsString()) as Map;
  final first = proof['first'] as Map? ?? {};
  _check(
    _path(proof['root'] as String? ?? '') == _path(root.path) &&
        first['status'] == 'passed' &&
        first['native_close_completed'] == true &&
        first['app_exit_response'] == 'exit' &&
        first['pid'] is int &&
        first['pid'] != pid &&
        proof['reopen'] == null,
    'Reopen requires a successful closed first stage from another process',
  );
  final database = File('${root.path}/linewise.sqlite');
  final wal = File('${database.path}-wal');
  _check(
    !await wal.exists() || await wal.length() == 0,
    'First process must close/checkpoint its WAL',
  );
  _check(
    await _schemaVersion(database) == 20,
    'Only the private schema20 proof database may be reopened',
  );
  await _validateOfflineReopen(root);
  return root;
}

Future<void> _validateOfflineReopen(Directory root) async {
  final settings = jsonDecode(
    await File('${root.path}/settings.json').readAsString(),
  ) as Map;
  final services = Map<String, dynamic>.from(settings['services'] as Map);
  if (settings.containsKey('speech')) services['speech'] = settings['speech'];
  _localOnly(services, {});
  final prefs = settings['preferences'] as Map;
  _check(
    prefs['windows_gpu_offline_v1'] == true &&
        (services['speech'] as Map?)?['routes']?['file_asr']?['kind'] ==
            'local_whisper' &&
        (prefs['local_alignment_model_path'] as String? ?? '').isEmpty &&
        (prefs['local_acoustic_model_path'] as String? ?? '').isEmpty,
    'Reopen only the explicit GPU configuration without alignment',
  );
  final model = File(
    await File(prefs['local_whisper_model_path'] as String)
        .resolveSymbolicLinks(),
  );
  _check(
    _path(model.path).startsWith('${_path(root.path)}/models/'),
    'The selected model must be the private GUI-imported copy',
  );
  final outbox = Directory('${root.path}/outbox');
  if (await outbox.exists()) {
    await for (final file in outbox.list()) {
      if (file is File && file.path.endsWith('.json')) {
        final request = jsonDecode(await file.readAsString()) as Map;
        _check(
          request['route'] == 'save_playback',
          'Reopen must not restore any pending import or processing command',
        );
      }
    }
  }
}

Future<File> _artifact(String value, Directory root) async {
  _check(value.isNotEmpty, 'Explicit DLL, worker, model and audio required');
  final file = File(await File(value).resolveSymbolicLinks());
  _check(
    _path(file.path).startsWith('${_path(root.parent.path)}/'),
    'All explicit artifacts must be inside this checkout target directory',
  );
  return file;
}

/// Development evidence hashing, including empty lock files. Stream bytes so
/// model/media hashing does not load the whole file or launch a native process.
/// Read failures propagate to the caller instead of producing a false digest.
Future<String> gpuOfflineFileSha256(File file) async =>
    (await sha256.bind(file.openRead()).single).toString();

Future<String> _sha(File file) => gpuOfflineFileSha256(file);

Future<List<Map<String, dynamic>>> _speechFiles(Directory root) async {
  final folder = Directory('${root.path}/speech');
  if (!await folder.exists()) return [];
  final files = await folder
      .list(recursive: true, followLinks: false)
      .where((file) => file is File)
      .cast<File>()
      .toList();
  files.sort((a, b) => a.path.compareTo(b.path));
  return [
    for (final file in files)
      {
        'path': file.path,
        'bytes': await file.length(),
        'sha256': await _sha(file),
      },
  ];
}

/// A real NativeWorkspaceApi with a fail-closed audit at public entry points.
/// No provider responses, progress, courses or playback are synthesized.
class _ProofApi extends NativeWorkspaceApi {
  _ProofApi(this.phase, this.proof, this.save)
    : super(
        platformIsAndroid: false,
        readCommand: _isLongPhase(phase)
            ? _longReadCommand(phase, proof, save)
            : _recoveryReadCommand(phase, proof, save),
      );
  final void Function() save;
  final String phase;
  final Map<String, dynamic> proof;
  final imports = <Map<String, dynamic>>[];
  var nativeClosed = false;

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) {
    _localOnly(config, secrets);
    proof['configure_count'] = (proof['configure_count'] as int? ?? 0) + 1;
    return super.configure(config, secrets);
  }

  @override
  Future<List<Map<String, dynamic>>> checkServices(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) {
    _localOnly(config, secrets);
    return super.checkServices(config, secrets);
  }

  @override
  Future<Map<String, dynamic>> discoverServiceModels({
    required String chatEndpoint,
    required String apiKey,
  }) async {
    throw StateError('Remote model discovery forbidden in this proof');
  }

  @override
  Future<dynamic> write(PendingWrite request) {
    if (request.route != 'save_playback') {
      _check(
        (_isNewImportPhase(phase) || _isInitialLongPhase(phase)) &&
            request.route == 'queue_audio' &&
            imports.isEmpty,
        'Only one ordinary first-stage audio admission allowed',
      );
      final config = request.payload['whisper_config'] as Map? ?? {};
      _check(
        config['runtime'] == 'whisper_cpp_cuda_offline_v1' &&
            !config.containsKey('offline_alignment'),
        'Ordinary import must explicitly select GPU, without CTC',
      );
      imports.add(request.toJson());
      proof['import_admissions'] = imports;
    }
    if (_isLongClosePhase(phase) && request.route == 'save_playback') {
      return _observedWrite(request);
    }
    if (!_isRecoveryPhase(phase)) return super.write(request);
    if (request.route == 'queue_audio') proof['job_id'] = request.id;
    return _observedWrite(request);
  }

  Future<dynamic> _observedWrite(PendingWrite request) async {
    final entry = <String, dynamic>{
      'at_utc': DateTime.now().toUtc().toIso8601String(),
      'request': request.toJson(),
    };
    (proof.putIfAbsent('writes', () => <dynamic>[]) as List).add(entry);
    save();
    try {
      final result = await super.write(request);
      entry['response'] = jsonDecode(jsonEncode(result));
      entry['settled_at_utc'] = DateTime.now().toUtc().toIso8601String();
      _recoveryObservation(proof, result);
      save();
      return result;
    } catch (error) {
      entry['error'] = error.toString();
      entry['settled_at_utc'] = DateTime.now().toUtc().toIso8601String();
      save();
      rethrow;
    }
  }

  @override
  Future<void> closeSession() async {
    await super.closeSession();
    nativeClosed = true;
    proof['native_close_completed'] = true;
    proof['native_closed_utc'] = DateTime.now().toUtc().toIso8601String();
    save();
  }
}

/// Observe existing production close events; never initiate or replace close.
class _ProofCloseLog extends NoopClientRuntimeLog {
  _ProofCloseLog(this.report, this.save);
  final Map<String, dynamic> report;
  final void Function() save;
  @override
  void record(
    ClientLogEvent event, {
    String? code,
    String? requestId,
    int? httpStatus,
    String? vendorRequestId,
    String? vendorCode,
    int? wsCloseCode,
    String? wsMessageType,
  }) {
    if (!const [
      ClientLogEvent.closeRequested,
      ClientLogEvent.sessionClosed,
      ClientLogEvent.closeFailed,
    ].contains(event)) {
      return;
    }
    final at = DateTime.now().toUtc().toIso8601String();
    (report.putIfAbsent('close_events', () => <dynamic>[]) as List).add({
      'event': event.name,
      'at_utc': at,
      'code': ?code,
    });
    if (event == ClientLogEvent.closeRequested) {
      report['close_requested_utc'] = at;
    }
    if (event == ClientLogEvent.sessionClosed) {
      report['workspace_close'] = 'completed';
      report['workspace_closed_utc'] = at;
    }
    if (event == ClientLogEvent.closeFailed) {
      report['workspace_close'] = 'failed';
      report['status'] = 'failed';
    }
    save();
  }
}

final class _RealSelection extends PlatformFile {
  _RealSelection(this.file);
  final File file;
  @override
  String get name => file.uri.pathSegments.last;
  @override
  Uri get uri => file.uri;
  @override
  Never get xFile => throw UnsupportedError('Use the real streamed file');
  @override
  int lengthSync() => file.lengthSync();
  @override
  Future<int> length() => file.length();
  @override
  Future<Uint8List> readAsBytes() => file.readAsBytes();
  @override
  Stream<Uint8List> readAsByteStream() =>
      file.openRead().map(Uint8List.fromList);
}

class _ProofPicker extends FilePickerPlatform {
  _ProofPicker(this.files, this.proof);
  final List<File> files;
  final Map<String, dynamic> proof;
  var selections = 0;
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
    _check(selections < files.length, 'Unexpected file selection');
    final selected = _RealSelection(files[selections++]);
    _check(
      allowedExtensions?.contains(selected.extension) == true,
      'Actual production picker requested another file kind',
    );
    (proof['picker_selections'] as List).add({
      'path': selected.file.path,
      'bytes': selected.lengthSync(),
      'allowed_extensions': allowedExtensions,
    });
    return selected;
  }
}

Element? _mountedElement(GlobalKey capture, bool Function(Widget) match) {
  final found = <Element>[];
  void visit(Element element) {
    if (match(element.widget)) found.add(element);
    element.visitChildren(visit);
  }

  final context = capture.currentContext;
  _check(context != null && context.mounted, 'ShellPage is not mounted');
  visit(context! as Element);
  _check(found.length <= 1, 'Actual widget selector is ambiguous');
  return found.firstOrNull;
}

Element _element(GlobalKey capture, bool Function(Widget) match) =>
    _mountedElement(capture, match) ??
    (throw StateError('Actual widget is not mounted'));

/// WorkspacePage is a lazy ListView: scroll its real viewport to build controls
/// before invoking the existing button helper. No synthetic page is substituted.
Future<Element> _showElement(
  GlobalKey capture,
  bool Function(Widget) match,
) async {
  final list = _element(
    capture,
    (widget) =>
        widget is ListView && widget.key == const ValueKey('workspace-scroll'),
  );
  ScrollableState? scroll;
  void visit(Element element) {
    if (scroll == null &&
        element is StatefulElement &&
        element.state is ScrollableState) {
      scroll = element.state as ScrollableState;
    }
    element.visitChildren(visit);
  }

  visit(list);
  _check(scroll != null, 'Actual page viewport missing');
  final position = scroll!.position;
  position.jumpTo(0);
  await frame();
  for (var step = 0; step < 40; step++) {
    final found = _mountedElement(capture, match);
    if (found != null) {
      await Scrollable.ensureVisible(found, duration: Duration.zero);
      await frame();
      return _element(capture, match);
    }
    _check(
      position.pixels < position.maxScrollExtent,
      'Actual control was not found in the page',
    );
    position.jumpTo(
      (position.pixels + position.viewportDimension * 0.65)
          .clamp(position.minScrollExtent, position.maxScrollExtent)
          .toDouble(),
    );
    await frame();
  }
  throw StateError('Actual page control search timed out');
}

Future<void> _press(GlobalKey capture, Key key) async {
  await _showElement(
    capture,
    (widget) => widget is ButtonStyleButton && widget.key == key,
  );
  await invokeActualButton(capture, key);
}

Future<void> _until(
  bool Function() ready,
  String message, {
  int seconds = 30,
}) async {
  final timer = Stopwatch()..start();
  while (!ready() && timer.elapsed.inSeconds < seconds) {
    await Future<void>.delayed(const Duration(milliseconds: 50));
  }
  _check(ready(), message);
}

Future<void> _chooseModel(GlobalKey capture) async {
  Element modelField() => _element(
    capture,
    (widget) =>
        widget is TextField &&
        widget.decoration?.labelText == '本地语音识别模型（GGML .bin）',
  );
  await _showElement(
    capture,
    (widget) =>
        widget is TextField &&
        widget.decoration?.labelText == '本地语音识别模型（GGML .bin）',
  );
  await Scrollable.ensureVisible(modelField(), duration: Duration.zero);
  await frame();
  Element? row;
  modelField().visitAncestorElements((element) {
    if (element.widget is Row) {
      row = element;
      return false;
    }
    return true;
  });
  _check(row != null, 'Actual Whisper model control missing');
  final buttons = <IconButton>[];
  void visit(Element element) {
    if (element.widget case final IconButton button
        when button.tooltip == '导入本地模型') {
      buttons.add(button);
    }
    element.visitChildren(visit);
  }

  visit(row!);
  _check(
    buttons.length == 1 && buttons.single.onPressed != null,
    'Actual Whisper model import button unavailable',
  );
  buttons.single.onPressed!();
  await _until(
    () => (modelField().widget as TextField).controller!.text.isNotEmpty,
    'GUI model stream import did not finish',
  );
}

Future<void> _mode(
  GlobalKey capture,
  WorkspaceController controller,
  String mode,
) async {
  final widget =
      (await _showElement(
            capture,
            (widget) =>
                widget is DropdownButton<String> &&
                widget.items?.any((item) => item.value == 'intensive') == true,
          )).widget
          as DropdownButton<String>;
  _check(widget.onChanged != null, 'Actual mode dropdown unavailable');
  widget.onChanged!(mode);
  await waitIdle(controller);
  _check(
    controller.playback?['mode'] == mode &&
        controller.playback?['pending_mode'] == null &&
        controller.playback?['playing'] == false,
    'Paused mode switch failed',
  );
  await frame();
}

Future<String> _admitGpuImport({
  required WorkspaceController controller,
  required ShellNav nav,
  required GlobalKey capture,
  required Map<String, File> files,
  required Map<String, dynamic> report,
  String phase = 'first',
}) async {
  _check(
    controller.library.isEmpty &&
        controller.processingJobs.isEmpty &&
        controller.pending.isEmpty &&
        controller.queueDepth == 0,
    'First-stage workspace must have no courses or queued requests',
  );
  FilePickerPlatform.instance = _ProofPicker([
    files['model']!,
    files['audio']!,
  ], report);
  await _press(capture, const ValueKey('audio-import-settings'));
  await _until(
    () => nav.current == ShellPageId.settings,
    'Settings did not open',
  );
  await frame();
  final route =
      (await _showElement(
            capture,
            (widget) =>
                widget is DropdownButtonFormField<String> &&
                widget.key == const ValueKey('speech-route-file_asr'),
          )).widget
          as DropdownButtonFormField<String>;
  _check(route.onChanged != null, 'File ASR route control unavailable');
  route.onChanged!('__local__');
  await frame();
  final consent =
      (await _showElement(
            capture,
            (widget) =>
                widget is CheckboxListTile &&
                widget.key == const ValueKey('windows-gpu-offline-confirm'),
          )).widget
          as CheckboxListTile;
  _check(consent.onChanged != null, 'GPU confirmation control unavailable');
  consent.onChanged!(true);
  await frame();
  await _chooseModel(capture);
  await _showElement(
    capture,
    (widget) =>
        widget is ButtonStyleButton &&
        widget.key == const ValueKey('save-settings'),
  );
  await _until(
    () =>
        (_element(
                  capture,
                  (widget) =>
                      widget is ButtonStyleButton &&
                      widget.key == const ValueKey('save-settings'),
                ).widget
                as ButtonStyleButton)
            .onPressed !=
        null,
    'Settings save unavailable',
  );
  await _press(capture, const ValueKey('save-settings'));
  await waitIdle(controller);
  _check(
    controller.windowsGpuOfflineSelected &&
        controller.localAlignmentModelPath.isEmpty &&
        controller.localAcousticModelPath.isEmpty,
    'GUI did not save explicit GPU mode without CTC',
  );
  _localOnly(controller.serviceConfig, {});
  report['saved_services'] = controller.serviceConfig;
  report['saved_preferences'] = controller.preferences;
  _check(
    await _sha(File(controller.localWhisperModelPath)) ==
        (report['inputs'] as Map)['model']['sha256'],
    'GUI model copy changed bytes',
  );
  nav.selectRoot(ShellPageId.import);
  await frame();
  await _press(capture, const ValueKey('choose-media'));
  await _showElement(
    capture,
    (widget) =>
        widget is ButtonStyleButton &&
        widget.key == const ValueKey('start-course'),
  );
  await _until(
    () =>
        (_element(
                  capture,
                  (widget) =>
                      widget is ButtonStyleButton &&
                      widget.key == const ValueKey('start-course'),
                ).widget
                as ButtonStyleButton)
            .onPressed !=
        null,
    'Media selection did not finish',
  );
  final title =
      (await _showElement(
            capture,
            (widget) =>
                widget is TextField &&
                widget.key == const ValueKey('import-display-name'),
          )).widget
          as TextField;
  title.controller!.text = phase == 'first'
      ? 'GPU offline GUI import - 20.16s'
      : 'GPU offline recovery - >30s';
  if (_isRecoveryPhase(phase)) {
    await _captureRecoverySelection(controller.root, files, report);
  }
  await _press(capture, const ValueKey('start-course'));
  await _until(
    () => controller.lastSubmittedJobId != null,
    'Actual confirmation did not admit a task',
  );
  final id = controller.lastSubmittedJobId!;
  report['job_id'] = id;
  await _until(
    () => nav.current == ShellPageId.progress,
    'Actual confirmation did not navigate to progress',
  );
  return id;
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  _check(Platform.isWindows, 'Windows-only explicit proof target');
  // Runtime variables let the same built GUI run first/reopen in two processes.
  String env(String name) =>
      Platform.environment['LINEWISE_GPU_IMPORT_$name'] ?? '';
  final phase = env('PHASE');
  final root = await gpuOfflineImportRoot(env('ROOT'), phase);
  final files = <String, File>{
    for (final key in ['DLL', 'WORKER', 'MODEL', 'AUDIO'])
      key.toLowerCase(): await _artifact(env(key), root),
  };
  _check(
    _path(files['dll']!.path).endsWith('/linewise_ffi.dll') &&
        _path(files['worker']!.path).endsWith('/linewise-whisper-worker.exe') &&
        (_path(files['audio']!.path).endsWith('.wav') ||
            (_isLongPhase(phase) &&
                _path(files['audio']!.path).endsWith('.mp4'))),
    'Explicit packaged FFI/Whisper worker and source required (MP4 only in the long scenario)',
  );
  final output = File('${root.path}/proof.json');
  final proof = (_isNewImportPhase(phase) || _isInitialLongPhase(phase))
      ? <String, dynamic>{'schema_version': 1, 'root': root.path}
      : Map<String, dynamic>.from(
          jsonDecode(await output.readAsString()) as Map,
        );
  final report = <String, dynamic>{
    'pid': pid,
    'phase': phase,
    'gui_executable': Platform.resolvedExecutable,
    'status': 'started',
    'started_utc': DateTime.now().toUtc().toIso8601String(),
    'scope':
        'actual ShellPage, settings/import controls, FFI queue and MediaKit',
    'picker_boundary': 'injected file selection; production stream-copy, settings save, confirmation and queue are real',
    'credentials_loaded': false,
    'credential_values': 0,
    'external_requests': 0,
    'external_request_basis': 'no cloud profiles/routes/credentials; no remote discovery; native local GPU admission (not a process network capture)',
    'ctc_configured': false,
    'ctc_success_claimed': false,
    'human_listening': 'not_performed',
    'import_admissions': <dynamic>[],
    'picker_selections': <dynamic>[],
    'errors': <String>[],
    'player_trace': <String>[],
    'job_transitions': <dynamic>[],
  };
  if (_priorLongPhase(phase) case final prior?) {
    report['job_id'] = (proof[prior] as Map)['job_id'];
  }
  proof[phase] = report;
  void save() {
    final body = const JsonEncoder.withIndent('  ').convert(proof);
    if (!_isRecoveryPhase(phase) && !_isLongPhase(phase)) {
      output.writeAsStringSync(body, flush: true);
      return;
    }
    // A process-tree kill must leave the last complete proof readable.
    final staged = File('${output.path}.part');
    staged.writeAsStringSync(body, flush: true);
    for (var attempt = 0; ; attempt++) {
      try {
        staged.renameSync(output.path);
        return;
      } on FileSystemException {
        if (attempt == 20) rethrow;
        sleep(const Duration(milliseconds: 2));
      }
    }
  }

  save();
  final oldPicker = FilePickerPlatform.instance;
  final oldError = FlutterError.onError;
  FlutterError.onError = (details) {
    (report['errors'] as List).add(details.exceptionAsString());
    save();
    FlutterError.presentError(details);
  };
  WorkspaceController? workspace;
  _ProofApi? api;
  var initialized = false;
  var mounted = false;
  var code = 2;
  final watchdog = Timer(
    Duration(
      minutes: _isLongPhase(phase) ? 120 : (_isRecoveryPhase(phase) ? 10 : 4),
    ),
    () {
      (report['errors'] as List).add('GUI import proof watchdog expired');
      report['status'] = 'failed';
      save();
      exit(2);
    },
  );
  try {
    report['inputs'] = {
      for (final entry in files.entries)
        entry.key: {
          'path': entry.value.path,
          'sha256': await _sha(entry.value),
        },
    };
    if (_priorLongPhase(phase) case final prior?) {
      _check(
        jsonEncode(report['inputs']) ==
            jsonEncode((proof[prior] as Map)['inputs']),
        'Cold long phase must retain original native worker/model/source identities',
      );
    }
    if (phase == 'long-close-reopen') {
      report['speech_files_before'] = await _speechFiles(root);
      report['outbox_files_before_open'] = await gpuOfflineLongOutboxFiles(
        root,
      );
    }
    if (phase == 'reopen') {
      _check(
        jsonEncode(report['inputs']) ==
            jsonEncode((proof['first'] as Map)['inputs']),
        'Cold reopen must retain all original artifact identities',
      );
      report['speech_files_before'] = await _speechFiles(root);
      _check(
        jsonEncode(report['speech_files_before']) ==
            jsonEncode((proof['first'] as Map)['speech_files_after']),
        'Processing evidence changed between processes',
      );
    }
    if (_isRecoveryPhase(phase) && !_isInitialRecoveryPhase(phase)) {
      final first = proof[_recoveryFirst(phase)] as Map;
      _check(
        jsonEncode(report['inputs']) == jsonEncode(first['inputs']),
        'Recovery must retain the original explicit artifact identities',
      );
      report['speech_files_before'] = await _speechFiles(root);
      if (phase == 'cancel-reopen') {
        _check(
          jsonEncode(report['speech_files_before']) ==
              jsonEncode(first['speech_files_after']),
          'Cancelled processing artifacts changed between processes',
        );
      }
      save();
    }
    await RustLib.init(
      externalLibrary: ExternalLibrary.open(files['dll']!.path),
    );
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
        if (_isLongPhase(phase)) {
          _longJsonl(root, 'long-native-trace.jsonl', {
            'at_utc': DateTime.now().toUtc().toIso8601String(),
            'line': line,
          });
          report['player_trace_count'] =
              (report['player_trace_count'] as int? ?? 0) + 1;
        } else {
          (report['player_trace'] as List).add(line);
        }
      },
    );
    final nativeApi = _ProofApi(phase, report, save);
    api = nativeApi;
    controller = WorkspaceController(
      api: nativeApi,
      root: root,
      device: player,
      queueProcessing: true,
      cancelCurrent: nativeApi.cancel,
      runtimeLog: _isLongClosePhase(phase)
          ? _ProofCloseLog(report, save)
          : const NoopClientRuntimeLog(),
      loadSecrets: () async {
        report['empty_secret_loader_calls'] =
            (report['empty_secret_loader_calls'] as int? ?? 0) + 1;
        return <String, String>{};
      },
      saveSecrets: (values) async {
        _check(values.isEmpty, 'Secure credentials must never be written');
      },
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
    );
    workspace = controller;
    final capture = GlobalKey();
    final nav = ShellNav()..selectRoot(ShellPageId.import);
    runApp(
      MaterialApp(
        title: 'OMP GPU offline - private new import proof',
        theme: ShellTheme.dark(),
        home: RepaintBoundary(
          key: capture,
          child: ShellPage(workspace: controller, nav: nav),
        ),
      ),
    );
    mounted = true;
    await controller.start();
    await controller.refresh();
    await frame();
    _check(
      controller.ready &&
          controller.serviceSettingsLoaded &&
          !controller.serviceSettingsLoading,
      'Private workspace did not become Ready',
    );
    _localOnly(controller.serviceConfig, {});
    report['ready'] = true;
    if (_isRecoveryPhase(phase)) save();
    report['jobs_before'] = List.of(controller.processingJobs);
    report['runtime_paths'] = Map.of(controller.runtimePaths);
    final runtimeWorker = File(
      controller.runtimePaths['whisper_executable'] as String? ?? '',
    );
    _check(
      await runtimeWorker.exists() &&
          await _sha(runtimeWorker) ==
              (report['inputs'] as Map)['worker']['sha256'],
      'Install the specified packaged worker beside the development GUI EXE',
    );
    for (final key in ['ffmpeg_path', 'ffprobe_path']) {
      _check(
        await File(controller.runtimePaths[key] as String? ?? '').exists(),
        'Packaged runtime component missing: $key',
      );
    }
    if (_isLongPhase(phase)) {
      await _runLongScenario(
        phase: phase,
        root: root,
        files: files,
        controller: controller,
        player: player,
        api: nativeApi,
        nav: nav,
        capture: capture,
        report: report,
        save: save,
      );
    } else if (_isRecoveryPhase(phase)) {
      final id = _isInitialRecoveryPhase(phase)
          ? await _admitGpuImport(
              controller: controller,
              nav: nav,
              capture: capture,
              files: files,
              report: report,
              phase: phase,
            )
          : (proof[_recoveryFirst(phase)] as Map)['job_id'] as String;
      report['job_id'] = id;
      save();
      await _runRecoveryScenario(
        phase: phase,
        root: root,
        id: id,
        proof: proof,
        report: report,
        controller: controller,
        api: nativeApi,
        nav: nav,
        capture: capture,
        save: save,
      );
    } else {
      if (phase == 'first') {
        final id = await _admitGpuImport(
          controller: controller,
          nav: nav,
          capture: capture,
          files: files,
          report: report,
        );
        String? last;
        final waiting = Stopwatch()..start();
        while (waiting.elapsed.inSeconds < 150) {
          await controller.refreshProcessing();
          final job = controller.processingJobs.singleWhere(
            (j) => j['request_id'] == id,
          );
          final current = jsonEncode(job);
          if (last != current) {
            (report['job_transitions'] as List).add(jsonDecode(current));
            last = current;
            save();
          }
          _check(
            !const [
              'awaiting_retry',
              'needs_manual',
              'interrupted',
              'cancelled',
            ].contains(job['state']),
            'Real processing failed: $current',
          );
          if (job['state'] == 'completed') break;
          await Future<void>.delayed(const Duration(milliseconds: 150));
        }
        _check(
          controller.processingJobs.single['state'] == 'completed' &&
              controller.queueDepth == 0 &&
              nativeApi.imports.length == 1,
          'The real single import did not complete',
        );
        await frame();
        await _press(capture, ValueKey('open-job-$id'));
        await _until(
          () => controller.course != null && nav.current == ShellPageId.review,
          'Actual task result did not open',
        );
        nav.selectRoot(ShellPageId.study);
      } else {
        final first = proof['first'] as Map;
        _check(
          controller.windowsGpuOfflineSelected &&
              controller.library.length == 1 &&
              controller.library.single['material_id'] ==
                  first['material_id'] &&
              jsonEncode(controller.processingJobs) ==
                  jsonEncode(first['jobs_after']),
          'Cold reopen did not retain exactly the completed course/task',
        );
        final tile =
            (await _showElement(
                  capture,
                  (widget) =>
                      widget is ListTile &&
                      widget.key == ValueKey('course-${first['material_id']}'),
                )).widget
                as ListTile;
        _check(tile.onTap != null, 'Actual persisted course row unavailable');
        tile.onTap!();
        await _until(
          () =>
              nav.current == ShellPageId.study &&
              controller.materialId == first['material_id'],
          'Actual persisted course row did not open',
        );
        _check(
          jsonEncode(controller.course) == jsonEncode(first['course']),
          'Cold reopen changed the persisted sentence track',
        );
      }
      await frame();
      _check(
        controller.sentences.length == 3 &&
            !controller.readingOnly &&
            controller.sentences.every(
              (s) =>
                  s['raw_text'] == s['clean_text'] &&
                  s['translation'] == null &&
                  (s['start_ms'] as num) >= 0 &&
                  (s['end_ms'] as num) > (s['start_ms'] as num),
            ),
        'Expected three original untranslated sentences with valid real timings',
      );
      report['material_id'] = controller.materialId;
      report['course'] = controller.course;
      final second = controller.sentences[1];
      final sentence =
          (await _showElement(
                capture,
                (widget) =>
                    widget is DropdownButtonFormField<String> &&
                    widget.key.toString().contains('selected-'),
              )).widget
              as DropdownButtonFormField<String>;
      _check(
        sentence.onChanged != null,
        'Actual sentence selector unavailable',
      );
      sentence.onChanged!(second['sentence_id'] as String);
      await waitIdle(controller);
      await frame();
      await _mode(capture, controller, 'intensive');
      await _press(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      int? entered;
      final clockWait = Stopwatch()..start();
      while (clockWait.elapsedMilliseconds < 8000) {
        final clock = await player.readAudioClockMs();
        if (clock != null && clock > (second['start_ms'] as int) + 40) {
          entered = clock;
          break;
        }
        await Future<void>.delayed(const Duration(milliseconds: 50));
      }
      _check(entered != null, 'Native audio clock did not enter sentence two');
      await Future<void>.delayed(const Duration(milliseconds: 220));
      final advanced = await player.readAudioClockMs();
      _check(
        advanced != null &&
            advanced > entered! &&
            advanced < (second['end_ms'] as int),
        'Native sentence-two clock did not advance',
      );
      report['second_sentence_clock_ms'] = [entered, advanced];
      await _press(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      await player.flushCommands();
      final pause = await player.readPlaybackProperty('pause');
      _check(
        controller.playback?['playing'] == false &&
            const ['yes', 'true'].contains(pause),
        'Shared/native pause did not settle',
      );
      report['native_pause_property'] = pause;
      // source_path is optional video, not the original audio. Keep the selected
      // private source copy distinct from the decoded raw and playable clean WAV.
      final selectedSource = phase == 'first'
          ? (nativeApi.imports.single['payload'] as Map)['source_path']
                as String
          : (proof['first'] as Map)['selected_source_path'] as String;
      report['selected_source_path'] = selectedSource;
      final audio = File(
        await File(controller.playback!['audio_path'] as String)
            .resolveSymbolicLinks(),
      );
      _check(
        _path(audio.path).startsWith('${_path(root.path)}/'),
        'Playback must use owned media inside this private workspace',
      );
      final raw = File('${audio.parent.path}/raw.wav');
      report['source_video_path'] = controller.playback!['source_path'];
      report['media'] = {
        for (final entry in {
          'selected_source': File(selectedSource),
          'raw_audio': raw,
          'playback_audio': audio,
        }.entries)
          entry.key: {
            'path': entry.value.path,
            'sha256': await _sha(entry.value),
            'bytes': await entry.value.length(),
          },
      };
      _check(
        (report['media'] as Map)['selected_source']['sha256'] ==
            (report['inputs'] as Map)['audio']['sha256'],
        'The GUI-owned original source copy changed bytes',
      );
      if (phase == 'reopen') {
        _check(
          jsonEncode(report['media']) ==
              jsonEncode((proof['first'] as Map)['media']),
          'Cold reopen changed media',
        );
      }
      for (final mode in ['continuous', 'intensive']) {
        await _mode(capture, controller, mode);
      }
      report['paused_playback'] = controller.playback;
      await controller.flushPlaybackProgress();
      await controller.refreshProcessing();
      report['jobs_after'] = List.of(controller.processingJobs);
      _check(
        controller.processingJobs.length == 1 &&
            controller.processingJobs.single['state'] == 'completed' &&
            controller.queueDepth == 0 &&
            (phase == 'first'
                ? nativeApi.imports.length == 1
                : nativeApi.imports.isEmpty),
        'Playback/reopen must not admit processing work',
      );
      report['inference_requested'] = phase == 'first';
      report['events'] = List.of(controller.events);
      _check(
        !await Directory('${root.path}/offline-alignment').exists(),
        'This sample must not request CTC',
      );
      _check(
        (report['errors'] as List).isEmpty,
        'Flutter/player reported errors',
      );
    }
    code = 0;
  } catch (error, stack) {
    (report['errors'] as List).add('$error\n$stack');
    report['status'] = 'failed';
    report['failure_utc'] = DateTime.now().toUtc().toIso8601String();
    save();
  } finally {
    try {
      if (mounted && workspace != null) {
        if (phase == 'long-close') {
          report['close_request_origin'] = 'validation_finally_after_failure';
        }
        final response = await WidgetsBinding.instance.handleRequestAppExit();
        report['app_exit_response'] = response.name;
        _check(
          response == AppExitResponse.exit &&
              workspace.closing &&
              api?.nativeClosed == true,
          'Normal ShellPage exit did not close native owner',
        );
      } else {
        await workspace?.close();
      }
      report['workspace_close'] = 'completed';
      if (initialized) {
        _check(
          await _schemaVersion(File('${root.path}/linewise.sqlite')) == 20,
          'The created closed database is not schema20',
        );
        report['sqlite_user_version'] = 20;
        report['speech_files_after'] = await _speechFiles(root);
        if (phase == 'crash-resume') _retainedRecoveryChunks(report);
        if (phase == 'reopen' ||
            phase == 'cancel-reopen' ||
            phase == 'long-close-reopen') {
          _check(
            jsonEncode(report['speech_files_before']) ==
                jsonEncode(report['speech_files_after']),
            'Cold reopen altered processing artifacts',
          );
        }
      }
    } catch (error) {
      (report['errors'] as List).add('Close: $error');
      code = 2;
      try {
        await workspace?.close();
      } catch (_) {}
    }
    FilePickerPlatform.instance = oldPicker;
    if (mounted) {
      runApp(const SizedBox.shrink());
      await frame();
    }
    workspace?.dispose();
    if (initialized) RustLib.dispose();
    watchdog.cancel();
    FlutterError.onError = oldError;
    report['finished_utc'] = DateTime.now().toUtc().toIso8601String();
    report['status'] = code == 0 && (report['errors'] as List).isEmpty
        ? 'passed'
        : 'failed';
    if (report['status'] != 'passed') code = 2;
    save();
  }
  debugPrint('LINEWISE_GPU_IMPORT|$phase|${report['status']}|${output.path}');
  exit(code);
}
