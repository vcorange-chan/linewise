/// Private real Windows Shell/FFI/MediaKit acceptance; no course creation.
/// Runtime environment (or --dart-define): LINEWISE_NATURAL_TXT_
/// {ROOT,DATABASE,DLL,PHASE}. PHASE is first, reopen, or the separate listen UI.
/// The caller prepares a consistent database copy in ROOT before the first run.
/// Media can remain at the explicit, read-only fixture paths saved in that copy.
/// This tool checks software transport/state, not audible boundaries or word timing.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitResponse, ImageByteFormat;

import 'package:crypto/crypto.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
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

const _courseId =
    'fcb628fd7f20e115b6eec2088752130714fd012cac1d1917da23e2ee3d3ac348';
const _readingId =
    '02a3933d5a0a61e23d8faf2bd83d5c100679eb2368ea6572027756b429535730';
const _defines = {
  'ROOT': String.fromEnvironment('LINEWISE_NATURAL_TXT_ROOT'),
  'DATABASE': String.fromEnvironment('LINEWISE_NATURAL_TXT_DATABASE'),
  'DLL': String.fromEnvironment('LINEWISE_NATURAL_TXT_DLL'),
  'PHASE': String.fromEnvironment('LINEWISE_NATURAL_TXT_PHASE'),
};

String _option(String key) =>
    Platform.environment['LINEWISE_NATURAL_TXT_$key'] ?? _defines[key] ?? '';

void _check(bool valid, String reason) {
  if (!valid) throw StateError(reason);
}

String _path(String value) =>
    value.replaceAll('\\', '/').replaceAll(RegExp(r'/+$'), '').toLowerCase();

String _digest(Object? value) =>
    sha256.convert(utf8.encode(jsonEncode(value))).toString();

Future<File> _explicitFile(String key) async {
  final file = File(_option(key));
  _check(file.isAbsolute, '$key must be an explicit absolute path');
  _check(
    await FileSystemEntity.type(file.path, followLinks: false) ==
        FileSystemEntityType.file,
    '$key is not an existing regular file',
  );
  return File(await file.resolveSymbolicLinks());
}

Future<void> _until(
  Future<bool> Function() predicate,
  String reason, {
  Duration timeout = const Duration(seconds: 20),
}) async {
  final elapsed = Stopwatch()..start();
  while (elapsed.elapsed < timeout) {
    if (await predicate()) return;
    await Future<void>.delayed(const Duration(milliseconds: 35));
  }
  throw StateError(reason);
}

Element? _find(GlobalKey root, bool Function(Widget) matches) {
  Element? found;
  void visit(Element element) {
    if (matches(element.widget)) found ??= element;
    element.visitChildren(visit);
  }

  final context = root.currentContext;
  if (context != null && context.mounted) visit(context as Element);
  return found;
}

Future<void> _invokeTile(
  GlobalKey root,
  WorkspaceController controller,
  ShellNav nav,
  String materialId,
  Map<String, dynamic> report,
) async {
  final key = ValueKey('course-$materialId');
  var element = _find(
    root,
    (widget) => widget is ListTile && widget.key == key,
  );
  _check(element != null, 'Actual saved course tile is missing: $materialId');
  await Scrollable.ensureVisible(element!, duration: Duration.zero);
  await frame();
  element = _find(root, (widget) => widget is ListTile && widget.key == key);
  final tile = element?.widget as ListTile?;
  _check(tile?.onTap != null, 'Actual saved course tile is disabled');
  tile!.onTap!();
  // ListTile exposes a void callback, while CourseLibrary awaits media setup
  // before pushing Study. A loaded controller/course is not navigation proof.
  await _until(
    () async {
      final play = _find(
        root,
        (widget) =>
            widget is ButtonStyleButton &&
            widget.key == const ValueKey('play-pause'),
      );
      final source = _find(
        root,
        (widget) =>
            widget is ButtonStyleButton &&
            widget.key == const ValueKey('open-source-reading'),
      );
      final playEnabled =
          (play?.widget as ButtonStyleButton?)?.onPressed != null;
      final sourceEnabled =
          (source?.widget as ButtonStyleButton?)?.onPressed != null;
      report['course_open_wait'] = {
        'observed_utc': DateTime.now().toUtc().toIso8601String(),
        'nav_current': nav.current.name,
        'nav_matched': nav.current == ShellPageId.study,
        'expected_material_id': materialId,
        'actual_material_id': controller.materialId,
        'material_matched': controller.materialId == materialId,
        'ready': controller.ready,
        'busy': controller.busy,
        'play_found': play != null,
        'play_enabled': playEnabled,
        'source_found': source != null,
        'source_enabled': sourceEnabled,
      };
      return nav.current == ShellPageId.study &&
          controller.materialId == materialId &&
          !controller.busy &&
          playEnabled &&
          sourceEnabled;
    },
    'Actual course tile did not finish navigating to the rendered Study controls',
  );
}

Future<void> _mode(GlobalKey root, String value) async {
  bool matches(Widget widget) =>
      widget is DropdownButton<String> &&
      widget.items?.map((item) => item.value).join(',') ==
          'continuous,intensive';
  var element = _find(root, matches);
  _check(element != null, 'Actual playback-mode dropdown is missing');
  await Scrollable.ensureVisible(element!, duration: Duration.zero);
  await frame();
  element = _find(root, matches);
  final dropdown = element?.widget as DropdownButton<String>?;
  _check(dropdown?.onChanged != null, 'Actual playback-mode dropdown disabled');
  dropdown!.onChanged!(value);
  await frame();
}

Future<void> _select(
  GlobalKey root,
  WorkspaceController controller,
  String sentenceId,
) async {
  bool matches(Widget widget) =>
      widget is DropdownButtonFormField<String> &&
      widget.key ==
          ValueKey('selected-${controller.currentSentence?['sentence_id']}');
  var element = _find(root, matches);
  _check(element != null, 'Actual sentence selector is missing');
  await Scrollable.ensureVisible(element!, duration: Duration.zero);
  await frame();
  element = _find(root, matches);
  final dropdown = element?.widget as DropdownButtonFormField<String>?;
  _check(dropdown?.onChanged != null, 'Actual sentence selector is disabled');
  dropdown!.onChanged!(sentenceId);
  await waitIdle(controller);
  await frame();
  _check(
    controller.playback?['sentence_id'] == sentenceId,
    'Actual sentence selection did not select the requested unit',
  );
}

List<String> _renderedTexts(GlobalKey root, {Element? subtree}) {
  final values = <String>[];
  void visit(Element element) {
    final widget = element.widget;
    if (widget is Text) {
      values.add(widget.data ?? widget.textSpan?.toPlainText() ?? '');
    } else if (widget is SelectableText) {
      values.add(widget.data ?? widget.textSpan?.toPlainText() ?? '');
    }
    element.visitChildren(visit);
  }

  final context = subtree ?? root.currentContext;
  if (context != null && context.mounted) visit(context as Element);
  return values;
}

List<Map<String, dynamic>> _renderedControls(GlobalKey root) {
  final values = <Map<String, dynamic>>[];
  void visit(Element element) {
    final widget = element.widget;
    final enabled = switch (widget) {
      ButtonStyleButton() => widget.onPressed != null,
      IconButton() => widget.onPressed != null,
      ListTile() => widget.onTap != null,
      DropdownButton<String>() => widget.onChanged != null,
      DropdownButtonFormField<String>() => widget.onChanged != null,
      _ => null,
    };
    if (enabled != null) {
      values.add({
        'type': widget.runtimeType.toString(),
        'key': widget.key?.toString(),
        'enabled': enabled,
        'texts': _renderedTexts(root, subtree: element),
      });
    }
    element.visitChildren(visit);
  }

  final context = root.currentContext;
  if (context != null && context.mounted) visit(context as Element);
  return values;
}

Future<void> _picture(GlobalKey root, File file) async {
  await frame();
  final boundary =
      root.currentContext!.findRenderObject() as RenderRepaintBoundary;
  final image = await boundary.toImage(pixelRatio: 1);
  try {
    final bytes = await image.toByteData(format: ImageByteFormat.png);
    _check(bytes != null, 'Rendered Shell screenshot is unavailable');
    await file.writeAsBytes(bytes!.buffer.asUint8List(), flush: true);
  } finally {
    image.dispose();
  }
}

/// Audits the actual shared requests; rejects all import/inference/service checks.
class _PlaybackApi extends NativeWorkspaceApi {
  _PlaybackApi(
    this.database,
    this.audit,
    this.report, {
    this.listening = false,
  });
  final File database;
  final File audit;
  final Map<String, dynamic> report;
  final bool listening;
  bool nativeClosed = false;
  int _sequence = 0;
  Future<void> _auditIo = Future.value();
  Object? _auditFailure;

  void record(Map<String, dynamic> event) {
    final body = jsonEncode({
      'sequence': ++_sequence,
      'observed_utc': DateTime.now().toUtc().toIso8601String(),
      ...event,
    });
    _auditIo = _auditIo
        .then((_) => audit.writeAsString('$body\n', mode: FileMode.append))
        .then<void>((_) {})
        .catchError((Object error) {
          _auditFailure ??= error;
        });
  }

  Future<void> flushAudit() async {
    await _auditIo;
    if (_auditFailure != null) {
      throw StateError('Request audit: $_auditFailure');
    }
    report['audit_event_count'] = _sequence;
  }

  @override
  Future<void> open(String path) async {
    report['controller_requested_database'] = path;
    report['actual_database'] = database.path;
    record({'operation': 'open_private_database', 'path': database.path});
    await super.open(database.path);
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    _check(
      jsonEncode(config) == jsonEncode({'profiles': [], 'routes': {}}) &&
          secrets.isEmpty,
      'Playback proof requires empty service configuration and credentials',
    );
    record({'operation': 'configure', 'config': config, 'credential_count': 0});
    await super.configure(config, secrets);
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    _check(
      command.length == 1 &&
          const {
            'runtime_paths',
            'learning_settings',
            'library',
            'review_queue_summary',
            'course',
            'playback',
            'queue_snapshot',
            'queue_get',
            'events_since',
            'save_playback',
          }.contains(command.keys.single),
      'Unexpected shared command in playback proof: ${command.keys}',
    );
    if (command['playback'] case final Map playback) {
      final intent = playback['intent'];
      _check(
        playback['material_id'] == _courseId &&
            intent is Map &&
            intent.length == 1 &&
            (const {
                  'snapshot',
                  'select',
                  'play',
                  'pause',
                  'mode',
                  'clock',
                  'ended',
                }.contains(intent.keys.single) ||
                listening &&
                    const {
                      'previous_sentence',
                      'next_sentence',
                      'rate',
                      'loop',
                    }.contains(intent.keys.single)),
        'Only this derived course and existing playback intents are permitted',
      );
    }
    if (command['course'] case final Map course when listening) {
      _check(
        {_courseId, _readingId}.contains(course['material_id']),
        'Listening may open only this saved course and its full original',
      );
    }
    record({'operation': 'query', 'command': command});
    try {
      final result = await super.query(command);
      record({'operation': 'query_returned', 'result_sha256': _digest(result)});
      return result;
    } catch (error) {
      record({'operation': 'query_failed', 'error': '$error'});
      rethrow;
    }
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    _check(
      request.route == 'save_playback' &&
          request.payload['material_id'] == _courseId,
      'Only playback bookmarks for this derived course may be written',
    );
    record({'operation': 'write', 'request': request.toJson()});
    return super.write(request);
  }

  @override
  Future<void> closeSession() async {
    await super.closeSession();
    nativeClosed = true;
    report['native_close_completed'] = true;
    record({'operation': 'native_close_completed'});
    await flushAudit();
  }
}

Future<Map<String, dynamic>> _sample(
  MediaKitDevice device,
  WorkspaceController controller,
) async => {
  'observed_utc': DateTime.now().toUtc().toIso8601String(),
  'shared': Map<String, dynamic>.from(controller.playback ?? {}),
  'audio_clock_ms': await device.readAudioClockMs(),
  'time_pos': await device.readPlaybackProperty('time-pos'),
  'pause': await device.readPlaybackProperty('pause'),
  'eof_reached': await device.readPlaybackProperty('eof-reached'),
  'native_end': await device.readPlaybackProperty('end'),
  'native_path': await device.readPlaybackProperty('path'),
};

Future<Map<String, dynamic>> _failureNative(
  MediaKitDevice device,
  WorkspaceController controller,
) async {
  Future<MapEntry<String, dynamic>> read(
    String name,
    Future<Object?> Function() inspect,
  ) async {
    try {
      return MapEntry(name, {
        'value': await inspect().timeout(const Duration(seconds: 2)),
      });
    } catch (error) {
      return MapEntry(name, {'diagnostic_error': '$error'});
    }
  }

  return Map.fromEntries(
    await Future.wait([
      read('sample', () => _sample(device, controller)),
      for (final name in const [
        'path',
        'track-list',
        'time-pos',
        'pause',
        'audio-codec',
      ])
        read(name, () => device.readPlaybackProperty(name)),
    ]),
  );
}

Map<String, dynamic> _audioPathDiagnostic(Map<String, dynamic>? playback) {
  final audio = playback?['audio_path'];
  if (audio is! String) return {'audio_path': audio};
  final extendedPrefix = String.fromCharCodes([92, 92, 63, 92]);
  final withoutPrefix = audio.startsWith(extendedPrefix)
      ? audio.substring(extendedPrefix.length)
      : audio;
  // A comparison only: neither path nor the actual player request is changed.
  return {
    'audio_path': audio,
    'uri_file': Uri.file(audio).toString(),
    'without_extended_prefix': withoutPrefix,
    'without_prefix_uri_file': Uri.file(withoutPrefix).toString(),
  };
}

Future<List<Map<String, dynamic>>> _advancing(
  MediaKitDevice device,
  WorkspaceController controller,
  String sentenceId, {
  int? atLeastMs,
}) async {
  final samples = <Map<String, dynamic>>[];
  int? first;
  await _until(
    () async {
      final sample = await _sample(device, controller);
      samples.add(sample);
      final clock = sample['audio_clock_ms'] as int?;
      _check(
        controller.playback?['sentence_id'] == sentenceId,
        'Playback jumped to a different source unit',
      );
      if (clock == null || sample['pause'] == 'yes') return false;
      if (atLeastMs != null && clock < atLeastMs) return false;
      first ??= clock;
      return clock > first! && controller.playback?['playing'] == true;
    },
    'Actual unmodified native audio clock did not advance in the selected unit',
  );
  return samples;
}

Future<void> _naturalPause(
  MediaKitDevice device,
  WorkspaceController controller,
  String sentenceId,
  int endMs, {
  required Map<String, dynamic> evidence,
  required Future<void> Function() persist,
}) async {
  evidence['scope'] = 'Functional shared/native pause and EOF observations, not audio-output precision';
  Map<String, dynamic>? terminal;
  await _until(() async {
    final sample = await _sample(device, controller);
    evidence['end_wait_last_sample'] = sample;
    if ((sample['shared'] as Map)['playing'] == false &&
        sample['pause'] == 'yes' &&
        sample['eof_reached'] == 'yes') {
      terminal = sample;
      return true;
    }
    return false;
  }, 'Selected unit did not reach native EOF and shared/native paused state');
  evidence['terminal'] = terminal;
  evidence['terminal_clock_measured'] = terminal!['audio_clock_ms'] != null;
  await persist();

  void checkPausedRange(Map<String, dynamic> sample) {
    final shared = sample['shared'] as Map;
    _check(
      shared['sentence_id'] == sentenceId &&
          shared['play_until_ms'] == endMs &&
          shared['playing'] == false &&
          sample['pause'] == 'yes' &&
          sample['eof_reached'] == 'yes',
      'Native/shared pause or EOF reversed, or the selected range changed',
    );
    final configured = double.tryParse(sample['native_end'] as String? ?? '');
    _check(
      configured != null && (configured * 1000).round() == endMs,
      'Native end property does not contain the selected unit boundary',
    );
  }

  checkPausedRange(terminal!);
  // Reuse the original 450ms observation window. Observe state repeatedly so a
  // real restart fails, while a final frame/time-pos update alone is diagnostic.
  // Neither time-pos equality nor a new clock-error threshold is an acceptance.
  final observations = <Map<String, dynamic>>[];
  evidence['settling_observations'] = observations;
  final elapsed = Stopwatch()..start();
  while (true) {
    final settled = await _sample(device, controller);
    observations.add(settled);
    evidence['settled'] = settled;
    evidence['observation_elapsed_ms'] = elapsed.elapsedMilliseconds;
    await persist();
    checkPausedRange(settled);
    if (elapsed.elapsedMilliseconds >= 450) break;
    await Future<void>.delayed(const Duration(milliseconds: 35));
  }
  evidence['status'] = 'passed';
  await persist();
}

Map<String, dynamic> _courseProjection(WorkspaceController controller) => {
  'material_id': controller.materialId,
  'language': controller.course!['language'],
  'reading_only': controller.readingOnly,
  'source_coverage': controller.course!['source_coverage'],
  'reading_notice': controller.course!['reading_notice'],
  'sentences': [
    for (final sentence in controller.sentences)
      {
        for (final key in const [
          'sentence_id',
          'raw_text',
          'clean_text',
          'start_ms',
          'end_ms',
        ])
          key: sentence[key],
      },
  ],
};

class _ListeningExitObserver extends WidgetsBindingObserver {
  _ListeningExitObserver(this.onExit);
  final Future<AppExitResponse> Function() onExit;

  @override
  Future<AppExitResponse> didRequestAppExit() => onExit();
}

/// Interactive inspection of the saved result. There is no test loop or timer.
Future<void> _runListening(Directory root, File database, File dll) async {
  _check(
    _path(root.path).split('/').last.startsWith('natural-txt-listen-'),
    'Listen uses its own natural-txt-listen-* private root',
  );
  final sessionFile = File('${root.path}/listening-session.json');
  _check(!await sessionFile.exists(), 'Use a fresh private listening root');
  final outboxDirectory = Directory('${root.path}/outbox');
  _check(
    !await outboxDirectory.exists() || await outboxDirectory.list().isEmpty,
    'Listening must not replay another session outbox',
  );
  final errors = <String>[];
  final report = <String, dynamic>{
    'schema_version': 1,
    'mode': 'listen',
    'state': 'opening',
    'pid': pid,
    'started_utc': DateTime.now().toUtc().toIso8601String(),
    'root': root.path,
    'database': database.path,
    'dll': dll.path,
    'dll_sha256': (await sha256.bind(dll.openRead()).first).toString(),
    'course_id': _courseId,
    'reading_id': _readingId,
    'human_listening_performed': false,
    'human_listening_outcome': 'not_recorded',
    'word_timing_acceptance_performed': false,
    'model_inference_performed': false,
    'external_requests': 0,
    'external_request_basis': 'Empty credentials/routes and playback/query allowlist; not network capture',
    'allowed_private_writes': 'save_playback only',
    'automatic_play_requested': false,
    'automatic_acceptance': false,
    'os_exit_must_be_observed_by_parent': true,
    'errors': errors,
  };
  Future<void> io = Future.value();
  Future<void> save() {
    final body = jsonEncode(report);
    final next = io.then((_) async {
      final temporary = File('${sessionFile.path}.part');
      await temporary.writeAsString(body, flush: true);
      await temporary.rename(sessionFile.path);
    });
    io = next.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return next;
  }

  await save();
  final oldError = FlutterError.onError;
  void liveError(String origin, Object error) {
    errors.add('$origin: $error');
    report['last_error_utc'] = DateTime.now().toUtc().toIso8601String();
    unawaited(save().catchError((Object error) => debugPrint('$error')));
  }

  FlutterError.onError = (details) {
    liveError('Flutter', details.exceptionAsString());
    FlutterError.presentError(details);
  };
  WorkspaceController? workspace;
  var mounted = false;
  try {
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll.path));
    late WorkspaceController controller;
    final api = _PlaybackApi(
      database,
      File('${root.path}/listening-requests.jsonl'),
      report,
      listening: true,
    );
    final device = MediaKitDevice(
      onEvent: (event) => controller.playbackEvent(event),
      onInvalidate: () => controller.invalidateDevicePlayback(),
      onError: (error) {
        liveError('MediaKit', error);
        controller.playbackFailure(error);
      },
      onTrace: (line) =>
          api.record({'operation': 'native_trace', 'line': line}),
    );
    controller = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(outboxDirectory, newId: const Uuid().v7),
      device: device,
      queueProcessing: true,
      loadSecrets: () async => <String, String>{},
      saveSecrets: (_) async => throw StateError('No credential changes'),
    );
    workspace = controller;
    final nav = ShellNav()..selectRoot(ShellPageId.courses);
    final capture = GlobalKey();
    runApp(
      RepaintBoundary(
        key: capture,
        child: MaterialApp(
          title: 'Linewise 私有试听',
          theme: ShellTheme.dark(),
          home: ShellPage(workspaceFactory: () async => controller, nav: nav),
        ),
      ),
    );
    mounted = true;
    await frame();
    final observer = _ListeningExitObserver(() async {
      try {
        // This awaits the complete, idempotent workspace close, after the
        // Shell's existing observer participates in the actual close request.
        await controller.close();
        await api.flushAudit();
        report['workspace_close'] = 'completed';
        report['native_close_completed'] = api.nativeClosed;
        report['state'] = 'closed';
        report['closed_utc'] = DateTime.now().toUtc().toIso8601String();
        report['close_origin'] = 'actual_framework_app_exit_request';
        await save();
        FlutterError.onError = oldError;
        return AppExitResponse.exit;
      } catch (error, stack) {
        errors.add('Close: $error\n$stack');
        report['state'] = 'close_failed';
        await save();
        return AppExitResponse.cancel;
      }
    });
    WidgetsBinding.instance.addObserver(observer);
    await controller.start();
    await controller.refresh();
    if (controller.closing) return;
    _check(
      controller.ready && controller.serviceSettingsLoaded,
      'Private listening Shell did not become ready',
    );
    _check(
      controller.queueDepth == 0 &&
          controller.processingJobs.every((job) => job['state'] == 'completed'),
      'Listening copy must contain no unfinished processing',
    );
    await controller.openCourse(_courseId);
    _check(
      controller.materialId == _courseId &&
          !controller.readingOnly &&
          controller.sentences.length == 4,
      'Listening course must be the saved four-unit result',
    );
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    await controller.playbackIntent({
      'mode': {'mode': 'intensive'},
    });
    await controller.playbackIntent({
      'select': {'sentence_id': controller.sentences.first['sentence_id']},
    });
    _check(
      controller.playback?['playing'] == false &&
          controller.playback?['mode'] == 'intensive',
      'Listening preparation must remain paused',
    );
    nav.selectRoot(ShellPageId.study);
    await frame();
    // These are existing UI presentation callbacks, never a Play action.
    final hide = _find(
      capture,
      (widget) =>
          widget is TextButton &&
          widget.child is Text &&
          (widget.child as Text).data == '隐藏文稿',
    );
    final hideButton = hide?.widget as TextButton?;
    if (hideButton?.onPressed != null) {
      hideButton!.onPressed!();
      await frame();
    }
    report['transcript_hidden'] = hideButton?.onPressed != null;
    report['transcript_hint'] = hideButton?.onPressed != null
        ? 'Hidden through the existing Study text toggle'
        : 'The local Study toggle is not built in this viewport; use 隐藏文稿 before listening';
    report['sentence_menu_text'] = 'Existing Study default off; unchanged';
    report['course_projection'] = _courseProjection(controller);
    report['initial_playback'] = await _sample(device, controller);
    if (controller.closing) return;
    report['state'] = 'ready';
    report['ready_utc'] = DateTime.now().toUtc().toIso8601String();
    await api.flushAudit();
    await save();
    // Return to Flutter's ordinary event loop. No watchdog, automatic actions,
    // programmatic app-exit request or human-success assertion follows.
  } catch (error, stack) {
    if (workspace?.closing == true) return;
    errors.add('Opening: $error\n$stack');
    report['state'] = 'opening_failed';
    await save();
    if (mounted) {
      workspace?.playbackFailure(error);
    } else {
      FlutterError.onError = oldError;
      exit(2);
    }
  }
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  _check(Platform.isWindows, 'This is the Windows natural TXT V2 proof only');
  final root = Directory(_option('ROOT'));
  _check(root.isAbsolute && await root.exists(), 'ROOT must already exist');
  _check(
    _path(root.path).contains('/target/natural-txt-') &&
        _path(await root.resolveSymbolicLinks()) == _path(root.absolute.path),
    'ROOT must be an explicit non-linked natural-txt target proof directory',
  );
  final database = await _explicitFile('DATABASE');
  final dll = await _explicitFile('DLL');
  _check(
    _path(database.path).startsWith('${_path(root.path)}/'),
    'Only the caller-prepared private database copy may be opened',
  );
  _check(
    !await File('${root.path}/settings.json').exists(),
    'No copied settings',
  );
  final phase = _option('PHASE');
  _check(
    {'first', 'reopen', 'listen'}.contains(phase),
    'PHASE must be first, reopen or listen',
  );
  if (phase == 'listen') {
    await _runListening(root, database, dll);
    return;
  }
  final proofFile = File('${root.path}/proof.json');
  final proof = await proofFile.exists()
      ? Map<String, dynamic>.from(
          jsonDecode(await proofFile.readAsString()) as Map,
        )
      : <String, dynamic>{'schema_version': 1, 'root': root.path};
  _check(!proof.containsKey(phase), 'Do not overwrite an earlier phase proof');
  final previous = proof['first'] as Map?;
  if (phase == 'first') {
    final outbox = Directory('${root.path}/outbox');
    _check(
      !await outbox.exists() || await outbox.list().isEmpty,
      'First phase must not replay another run outbox',
    );
  } else {
    _check(
      previous?['status'] == 'passed' &&
          previous?['native_close_completed'] == true &&
          previous?['workspace_close'] == 'completed' &&
          previous?['pid'] != pid,
      'Cold reopen requires a passed normally closed first OS process',
    );
  }
  final report = <String, dynamic>{
    'phase': phase,
    'pid': pid,
    'started_utc': DateTime.now().toUtc().toIso8601String(),
    'status': 'started',
    'gui_executable': Platform.resolvedExecutable,
    'course_id': _courseId,
    'reading_id': _readingId,
    'database': database.path,
    'dll': dll.path,
    'dll_sha256': (await sha256.bind(dll.openRead()).first).toString(),
    'model_inference_performed': false,
    'human_listening_performed': false,
    'word_timing_acceptance_performed': false,
    'external_requests': 0,
    'external_request_basis': 'Empty credentials/routes and shared command allowlist; not network capture',
    'errors': <String>[],
    'ranges': <Map<String, dynamic>>[],
  };
  if (phase == 'reopen') {
    _check(previous!['dll_sha256'] == report['dll_sha256'], 'Cold DLL changed');
    _check(
      _path(previous['database'] as String) == _path(database.path),
      'Cold database path changed',
    );
  }
  proof[phase] = report;
  Future<void> save() async {
    final temporary = File('${proofFile.path}.part');
    await temporary.writeAsString(jsonEncode(proof), flush: true);
    await temporary.rename(proofFile.path);
  }

  await save();
  final errors = report['errors'] as List<String>;
  final oldError = FlutterError.onError;
  FlutterError.onError = (details) {
    errors.add('Flutter: ${details.exceptionAsString()}');
    FlutterError.presentError(details);
  };
  final watchdog = Timer(const Duration(minutes: 4), () async {
    errors.add('Watchdog: real GUI did not finish within four minutes');
    report['status'] = 'failed';
    await save();
    exit(2);
  });
  WorkspaceController? workspace;
  _PlaybackApi? api;
  MediaKitDevice? playbackDevice;
  var initialized = false;
  var mounted = false;
  var code = 2;
  final nav = ShellNav()..selectRoot(ShellPageId.courses);
  final capture = GlobalKey();
  try {
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll.path));
    initialized = true;
    late WorkspaceController controller;
    final device = MediaKitDevice(
      onEvent: (event) => controller.playbackEvent(event),
      onInvalidate: () => controller.invalidateDevicePlayback(),
      onError: (error) {
        errors.add('MediaKit: $error');
        controller.playbackFailure(error);
      },
      onTrace: (line) =>
          api?.record({'operation': 'native_trace', 'line': line}),
    );
    playbackDevice = device;
    final nativeApi = _PlaybackApi(
      database,
      File('${root.path}/$phase-requests.jsonl'),
      report,
    );
    api = nativeApi;
    controller = WorkspaceController(
      api: nativeApi,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
      device: device,
      queueProcessing: true,
      loadSecrets: () async => <String, String>{},
      saveSecrets: (_) async => throw StateError('No credential changes'),
    );
    workspace = controller;
    runApp(
      RepaintBoundary(
        key: capture,
        child: MaterialApp(
          title: 'Linewise private natural TXT V2 playback proof',
          theme: ShellTheme.dark(),
          home: ShellPage(workspace: controller, nav: nav),
        ),
      ),
    );
    mounted = true;
    await controller.start();
    await controller.refresh();
    _check(
      controller.ready && controller.serviceSettingsLoaded,
      'Private Shell did not become ready',
    );
    _check(
      controller.queueDepth == 0 &&
          controller.processingJobs.every((job) => job['state'] == 'completed'),
      'Fixture contains unfinished processing; no automatic resume is allowed',
    );
    report['queue_before'] = controller.processingJobs;
    await frame();
    await _invokeTile(capture, controller, nav, _courseId, report);
    await waitIdle(controller);
    _check(
      controller.materialId == _courseId &&
          !controller.readingOnly &&
          controller.sentences.length == 4,
      'Expected saved four-unit V2 course was not opened',
    );
    final coverage = controller.course!['source_coverage'] as Map;
    _check(
      coverage['source_reading_id'] == _readingId &&
          coverage['source_sentence_count'] == 5 &&
          coverage['playable_source_sentence_count'] == 5 &&
          coverage['playable_unit_count'] == 4 &&
          coverage['coarse_unit_count'] == 1 &&
          coverage['complete_source_coverage'] == true &&
          coverage['word_timing_verified'] == false,
      'Saved V2 coverage does not match the five-source/four-unit/one-coarse fixture',
    );
    final summary = _find(
      capture,
      (widget) => widget.key == const ValueKey('source-coverage-summary'),
    );
    final summaryTexts = _renderedTexts(capture, subtree: summary);
    _check(
      summary != null &&
          summaryTexts.join().contains('5/5') &&
          summaryTexts.join().contains('粗块') &&
          summaryTexts.join().contains('逐词时间未核定'),
      'Actual coverage/coarse/unverified notice is not rendered',
    );
    final courseProjection = _courseProjection(controller);
    report['course_projection'] = courseProjection;
    report['course_projection_sha256'] = _digest(courseProjection);
    report['rendered_coverage_notice'] = summaryTexts;
    await _picture(capture, File('${root.path}/$phase-course.png'));
    await invokeActualButton(capture, const ValueKey('open-source-reading'));
    await _until(
      () async {
        if (nav.current != ShellPageId.study ||
            controller.busy ||
            controller.materialId != _readingId ||
            !controller.readingOnly ||
            controller.playback != null ||
            controller.sentences.isEmpty) {
          return false;
        }
        return controller.sentences.every(
          (sentence) =>
              _find(
                capture,
                (widget) =>
                    widget.key ==
                    ValueKey('sentence-${sentence['sentence_id']}'),
              ) !=
              null,
        );
      },
      'Full-source action did not finish rendering the reading-only Study view',
    );
    _check(
      controller.materialId == _readingId &&
          controller.readingOnly &&
          controller.playback == null,
      'Full-source button did not open the real reading-only view',
    );
    final fullText = controller.sentences
        .map((item) => item['raw_text'] as String)
        .join();
    _check(
      fullText.length == 316,
      'Full source is not the original 316 characters',
    );
    for (final sentence in controller.sentences) {
      final element = _find(
        capture,
        (widget) =>
            widget.key == ValueKey('sentence-${sentence['sentence_id']}'),
      );
      _check(
        element != null &&
            _renderedTexts(
              capture,
              subtree: element,
            ).contains(sentence['raw_text']),
        'Full original text is absent from the rendered reading view',
      );
    }
    report['full_original'] = {
      'text': fullText,
      'characters': fullText.length,
      'sha256': sha256.convert(utf8.encode(fullText)).toString(),
      'rendered': true,
      'reading_only': true,
    };
    await _picture(capture, File('${root.path}/$phase-source.png'));
    nav.selectRoot(ShellPageId.courses);
    await frame();
    await _invokeTile(capture, controller, nav, _courseId, report);
    await waitIdle(controller);
    await _mode(capture, 'intensive');
    await waitIdle(controller);
    _check(
      controller.playback?['mode'] == 'intensive',
      'Actual mode control did not select intensive',
    );
    final units = List<Map<String, dynamic>>.from(controller.sentences);
    for (final (index, unit) in units.indexed) {
      await _select(capture, controller, unit['sentence_id'] as String);
      await device.flushCommands();
      _check(
        controller.playback?['playing'] == false,
        'Selection should prepare a paused unit',
      );
      final entry = <String, dynamic>{
        'index': index,
        'sentence': unit,
        'before': await _sample(device, controller),
      };
      (report['ranges'] as List).add(entry);
      await save();
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await waitIdle(controller);
      entry['advancing'] = await _advancing(
        device,
        controller,
        unit['sentence_id'] as String,
        atLeastMs: unit['start_ms'] as int,
      );
      final pauseEvidence = <String, dynamic>{};
      entry['natural_pause'] = pauseEvidence;
      await _naturalPause(
        device,
        controller,
        unit['sentence_id'] as String,
        unit['end_ms'] as int,
        evidence: pauseEvidence,
        persist: save,
      );
      await save();
    }
    final second = units[1];
    final secondId = second['sentence_id'] as String;
    await _select(capture, controller, secondId);
    await _mode(capture, 'continuous');
    await waitIdle(controller);
    final target =
        (second['start_ms'] as int) +
        ((second['end_ms'] as int) - (second['start_ms'] as int)) ~/ 3;
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    final continuous = await _advancing(
      device,
      controller,
      secondId,
      atLeastMs: target,
    );
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    await device.flushCommands();
    final paused = await _sample(device, controller);
    final preservedPosition = controller.playback!['position_ms'] as int;
    _check(
      paused['pause'] == 'yes' &&
          controller.playback?['playing'] == false &&
          preservedPosition > (second['start_ms'] as int) &&
          preservedPosition < (second['end_ms'] as int),
      'Continuous pause did not stop inside the second unit',
    );
    await _mode(capture, 'intensive');
    await waitIdle(controller);
    final switched = await _sample(device, controller);
    _check(
      controller.playback?['sentence_id'] == secondId &&
          controller.playback?['position_ms'] == preservedPosition &&
          controller.playback?['playing'] == false &&
          switched['pause'] == 'yes',
      'Switching to intensive lost the current position, sentence or pause state',
    );
    // Deliberately no selection or next/previous action between mode and Play.
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    final resumed = await _advancing(
      device,
      controller,
      secondId,
      atLeastMs: preservedPosition,
    );
    final end = <String, dynamic>{};
    report['mode_round_trip'] = {
      'continuous': continuous,
      'paused': paused,
      'switched': switched,
      'resumed': resumed,
      'natural_pause': end,
      'intervening_sentence_selection': false,
    };
    await _naturalPause(
      device,
      controller,
      secondId,
      second['end_ms'] as int,
      evidence: end,
      persist: save,
    );
    await _picture(capture, File('${root.path}/$phase-mode-round-trip.png'));
    if (phase == 'reopen') {
      _check(
        previous!['course_projection_sha256'] ==
                report['course_projection_sha256'] &&
            (previous['full_original'] as Map)['sha256'] ==
                (report['full_original'] as Map)['sha256'],
        'Cold reopen changed the saved course or full source',
      );
      report['cold_reopen_course_and_source_unchanged'] = true;
    }
    await controller.flushPlaybackProgress();
    await nativeApi.flushAudit();
    _check(errors.isEmpty, 'Real Flutter/player errors were observed');
    report['functional_checks_completed'] = true;
    code = 0;
  } catch (error, stack) {
    errors.add('$error\n$stack');
    report['status'] = 'failed';
    report['failed_utc'] = DateTime.now().toUtc().toIso8601String();
    report['failure_scene'] = {
      'observed_utc': DateTime.now().toUtc().toIso8601String(),
      'nav_current': nav.current.name,
      'ready': workspace?.ready,
      'busy': workspace?.busy,
      'notice': workspace?.notice,
      'material_id': workspace?.materialId,
      'reading_only': workspace?.readingOnly,
      'playback': workspace?.playback == null
          ? null
          : Map<String, dynamic>.from(workspace!.playback!),
      'rendered_texts': _renderedTexts(capture),
      'rendered_controls': _renderedControls(capture),
    };
    await save();
    if (playbackDevice != null && workspace != null) {
      report['failure_native'] = await _failureNative(
        playbackDevice,
        workspace,
      );
      try {
        report['failure_audio_path'] = _audioPathDiagnostic(workspace.playback);
      } catch (pathError) {
        report['failure_audio_path'] = {'diagnostic_error': '$pathError'};
      }
      await save();
    }
    try {
      if (mounted && capture.currentContext != null) {
        final screenshot = File('${root.path}/$phase-failure.png');
        await _picture(capture, screenshot);
        report['failure_screenshot'] = screenshot.path;
        report['failure_screenshot_utc'] = DateTime.now()
            .toUtc()
            .toIso8601String();
        report['nav_after_failure_screenshot'] = nav.current.name;
      }
    } catch (captureError) {
      // Preserve the original failure even if rendering its evidence also fails.
      report['failure_capture_error'] = '$captureError';
    }
    await save();
  } finally {
    try {
      if (workspace != null && mounted) {
        report['close_origin'] =
            'framework_handleRequestAppExit_to_existing_Shell';
        final response = await WidgetsBinding.instance.handleRequestAppExit();
        report['app_exit_response'] = response.name;
        _check(
          response == AppExitResponse.exit && workspace.closing,
          'Normal Shell close was not acknowledged',
        );
        _check(
          api?.nativeClosed == true,
          'Native session close did not return',
        );
        report['workspace_close'] = 'completed';
      }
      await api?.flushAudit();
    } catch (error, stack) {
      errors.add('Close: $error\n$stack');
      code = 2;
    }
    if (mounted) {
      runApp(const SizedBox.shrink());
      await frame();
    }
    workspace?.dispose();
    nav.dispose();
    if (initialized) RustLib.dispose();
    watchdog.cancel();
    FlutterError.onError = oldError;
    report['finished_utc'] = DateTime.now().toUtc().toIso8601String();
    report['status'] = code == 0 && errors.isEmpty ? 'passed' : 'failed';
    report['os_exit_must_be_observed_by_parent'] = true;
    if (report['status'] != 'passed') code = 2;
    await save();
  }
  debugPrint(
    'LINEWISE_NATURAL_TXT|$phase|${report['status']}|${proofFile.path}',
  );
  exit(code);
}
