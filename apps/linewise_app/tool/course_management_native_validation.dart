/// Explicit private platform-runner proof, not a unit test or human acceptance.
/// Install at tool/course_management_native_validation.dart only after release.
/// Runtime/--dart-define LINEWISE_COURSE_{ROOT,PHASE,VIDEO,DLL,FFMPEG,FFPROBE}.
/// PHASE=first|reopen; Android may use from_file and explicit root/run-phase.txt
/// to run two OS processes with one APK. Only local synthetic HTTP is allowed.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:crypto/crypto.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:path_provider/path_provider.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

import 'native_validation.dart' show frame, invokeActualButton, waitIdle;

const _defines = {
  'ROOT': String.fromEnvironment('LINEWISE_COURSE_ROOT'),
  'PHASE': String.fromEnvironment('LINEWISE_COURSE_PHASE'),
  'VIDEO': String.fromEnvironment('LINEWISE_COURSE_VIDEO'),
  'DLL': String.fromEnvironment('LINEWISE_COURSE_DLL'),
  'FFMPEG': String.fromEnvironment('LINEWISE_COURSE_FFMPEG'),
  'FFPROBE': String.fromEnvironment('LINEWISE_COURSE_FFPROBE'),
};
String _option(String name) =>
    Platform.environment['LINEWISE_COURSE_$name'] ?? _defines[name] ?? '';
String _path(String path) {
  final result = path.replaceAll('\\', '/').replaceAll(RegExp(r'/+$'), '');
  return Platform.isWindows ? result.toLowerCase() : result;
}

bool _inside(String path, Directory root) =>
    _path(path).startsWith('${_path(root.path)}/');
void _check(bool condition, String reason) {
  if (!condition) throw StateError(reason);
}

Future<String> _sha(File file) async =>
    (await sha256.bind(file.openRead()).single).toString();
Future<File> _explicitFile(String key) async {
  final value = _option(key);
  _check(
    value.isNotEmpty && File(value).isAbsolute,
    'Explicit absolute $key required',
  );
  _check(
    await FileSystemEntity.type(value, followLinks: false) ==
        FileSystemEntityType.file,
    '$key must be a real file, not a symlink',
  );
  return File(await File(value).resolveSymbolicLinks());
}

Future<void> _until(
  Future<bool> Function() predicate,
  String reason, {
  Duration timeout = const Duration(seconds: 30),
}) async {
  final watch = Stopwatch()..start();
  while (watch.elapsed < timeout) {
    if (await predicate()) return;
    await Future<void>.delayed(const Duration(milliseconds: 40));
  }
  throw StateError(reason);
}

Element? _element(GlobalKey root, Key key) {
  Element? result;
  void visit(Element node) {
    if (node.widget.key == key) result = node;
    node.visitChildren(visit);
  }

  final context = root.currentContext;
  if (context is Element && context.mounted) visit(context);
  return result;
}

/// Re-read after scrolling/frame: these are actual rendered callbacks, not
/// controller substitutes. Dialog buttons use the existing shared helper.
Future<void> _invoke(GlobalKey root, Key key) async {
  var element = _element(root, key);
  _check(element != null, 'Actual control missing: $key');
  await Scrollable.ensureVisible(element!, duration: Duration.zero);
  await frame();
  element = _element(root, key);
  _check(element != null, 'Actual control disappeared: $key');
  final widget = element!.widget;
  if (widget is IconButton) {
    _check(widget.onPressed != null, 'Actual icon disabled: $key');
    widget.onPressed!();
  } else if (widget is ListTile) {
    _check(widget.onTap != null, 'Actual course entry disabled: $key');
    widget.onTap!();
  } else {
    throw StateError('Unsupported actual control: ${widget.runtimeType}');
  }
  await frame();
}

class _Fixture {
  _Fixture(this.server, this.reopen);
  final HttpServer server;
  final bool reopen;
  final requests = <Map<String, dynamic>>[];
  final errors = <String>[];
  String get endpoint => 'http://127.0.0.1:${server.port}/chat/completions';

  void listen() => server.listen((request) async {
    try {
      _check(
        request.connectionInfo?.remoteAddress.isLoopback == true,
        'Non-loopback fixture peer rejected',
      );
      final envelope =
          jsonDecode(await utf8.decoder.bind(request).join()) as Map;
      final input = jsonDecode(
        (envelope['messages'] as List).last['content'] as String,
      ) as Map;
      final operation = input['operation'];
      requests.add({
        'operation': operation,
        'at_utc': DateTime.now().toUtc().toIso8601String(),
      });
      _check(!reopen, 'Cold reopen unexpectedly dispatched a text request');
      final dynamic content;
      switch (operation) {
        case 'group_fragments':
          final cues = input['cues'] as List;
          content = {
            'groups': [
              for (final cue in cues) [cue['id']],
            ],
          };
        case 'rewrite_sentence':
          final text = input['sentence']['raw_text'] as String;
          content = {
            'schema_version': 2,
            'ops': [
              {
                'op': 'keep',
                'src_span': {'start': 0, 'end': text.runes.length},
                'new_text': null,
                'ts': null,
                'grounded': null,
                'reason': null,
              },
            ],
          };
        case 'verify_equivalence':
          content = {'verdict': 'pass'};
        case 'translate':
          content = {'translation': '仅本机合成夹具译文，不代表真实模型质量。'};
        default:
          throw StateError('Unexpected fixture operation $operation');
      }
      request.response.headers.contentType = ContentType.json;
      request.response.write(
        jsonEncode({
          'choices': [
            {
              'finish_reason': 'stop',
              'message': {'content': jsonEncode(content)},
            },
          ],
        }),
      );
    } catch (error) {
      errors.add('$error');
      request.response.statusCode = 500;
      request.response.write('Private fixture rejected this request');
    } finally {
      await request.response.close();
    }
  });

  Map<String, dynamic> get config => {
    'profiles': [
      for (final name in ['fixture-text', 'fixture-verify'])
        {
          'id': name,
          'endpoint': endpoint,
          'model': name == 'fixture-text'
              ? 'synthetic-only'
              : 'synthetic-check-only',
          'credential_ref': 'fixture-key',
          'timeout_ms': 5000,
        },
    ],
    'routes': {
      'group_fragments': 'fixture-text',
      'rewrite_sentence': 'fixture-text',
      'translate': 'fixture-text',
      'verify_equivalence': 'fixture-verify',
    },
  };
}

class _ProofApi extends NativeWorkspaceApi {
  _ProofApi(this.root, this.fixture, this.phase, this.report, this.save);
  final Directory root;
  final _Fixture fixture;
  final String phase;
  final Map<String, dynamic> report;
  final Future<void> Function() save;
  bool nativeClosed = false;
  final writes = <Map<String, dynamic>>[];
  final removals = <Map<String, dynamic>>[];

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    _check(
      secrets.length == 1 &&
          secrets['fixture-key'] == 'synthetic-fixture-credential',
      'Only the explicit synthetic fixture credential is permitted',
    );
    _check(
      jsonEncode(config) == jsonEncode(fixture.config),
      'Only this process loopback text fixture configuration is permitted',
    );
    await super.configure(config, secrets);
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    _check(
      phase == 'first',
      'Cold reopen must not dispatch any business write',
    );
    _check(
      const {
        'queue_import',
        'save_playback',
        'dictation',
        'rate',
        'remove_course',
      }.contains(request.route),
      'Unexpected proof write route',
    );
    if (request.route == 'queue_import') {
      _check(
        _inside(request.payload['source_path'] as String, root),
        'Subtitle import must use this private fixture root',
      );
      if (request.payload['subtitle_media_config'] case final Map media) {
        _check(
          _path(media['job_root'] as String) ==
              _path('${root.path}/subtitle-media'),
          'Paired media job_root changed',
        );
        final decode = media['decode'];
        _check(
          !Platform.isWindows ||
              decode is Map &&
                  _path(decode['job_root'] as String) ==
                      _path('${root.path}/subtitle-decode'),
          'Decode root escaped proof',
        );
      }
    }
    final event = <String, dynamic>{'request': request.toJson()};
    writes.add(event);
    report['writes'] = writes;
    await save();
    try {
      final result = await super.write(request);
      event['response'] = jsonDecode(jsonEncode(result));
      if (request.route == 'remove_course') {
        removals.add(Map<String, dynamic>.from(result as Map));
      }
      await save();
      return result;
    } catch (error) {
      event['error'] = '$error';
      await save();
      rethrow;
    }
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) {
    _check(
      phase != 'reopen' ||
          !const {
            'queue_submit',
            'queue_resume',
            'queue_cancel',
            'remove_course',
          }.contains(command.keys.single),
      'Cold reopen may read only; no processing or deletion command',
    );
    return super.query(command);
  }

  @override
  Future<void> closeSession() async {
    await super.closeSession();
    nativeClosed = true;
    report['native_close_completed'] = true;
    await save();
  }
}

Future<Map> _reviewProjection(WorkspaceController controller) async =>
    await controller.api.query({
      'review_queue_summary': {
        'now_ms': DateTime.now()
            .add(const Duration(days: 3650))
            .millisecondsSinceEpoch,
        'utc_offset_minutes': 0,
      },
    }) as Map;

Future<String> _createCourse(
  WorkspaceController controller,
  File subtitle, {
  File? video,
}) async {
  final old = controller.lastSubmittedJobId;
  await controller.importSubtitle(
    subtitle.path,
    'en',
    audioPath: video?.path,
    defaultDisplayName: subtitle.uri.pathSegments.last,
  );
  final id = controller.lastSubmittedJobId;
  _check(
    id != null && id != old,
    'Actual queue admission did not return new UUID',
  );
  Map? last;
  await _until(() async {
    last = await controller.api.query({
      'queue_get': {'request_id': id},
    }) as Map?;
    _check(last != null, 'New private queue job disappeared');
    final state = last!['state'];
    _check(
      !const {
        'needs_manual',
        'interrupted',
        'awaiting_retry',
        'cancelled',
      }.contains(state),
      'Private queue job stopped: $last',
    );
    return state == 'completed';
  }, 'Paired subtitle/media queue did not complete');
  final result = last!['result'];
  _check(
    result is Map && result['material_id'] is String,
    'Completed queue job has no actual material result',
  );
  return result['material_id'] as String;
}

Future<void> _assertDeleted(
  WorkspaceController controller,
  String deletedId,
  Map<String, dynamic> otherCourse,
) async {
  await controller.refresh();
  _check(
    !controller.library.any((item) => item['material_id'] == deletedId),
    'Deleted course remains in the shared library',
  );
  final other = await controller.api.query({
    'course': {'material_id': otherCourse['material_id']},
  });
  _check(
    jsonEncode(other) == jsonEncode(otherCourse),
    'Independent retained course changed',
  );
  Object? missing;
  try {
    await controller.api.query({
      'course': {'material_id': deletedId},
    });
  } catch (error) {
    missing = error;
  }
  _check(missing != null, 'Deleted course is still queryable');
  final reviews = await _reviewProjection(controller);
  _check(
    !(reviews['entries'] as List).any(
      (entry) => entry['material_id'] == deletedId,
    ),
    'Deleted course still has review projection',
  );
}

Future<Map<String, dynamic>> _stillOwnedFileDiagnostic(File file) async {
  if (!await file.exists()) return {'path': file.path, 'exists': false};
  final result = <String, dynamic>{'path': file.path, 'exists': true};
  if (Platform.isWindows) {
    final quoted = file.path.replaceAll("'", "''");
    final observed = await Process.run('powershell.exe', [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      "\$f=[System.IO.File]::Open('$quoted',[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::None);\$f.Dispose()",
    ]);
    result['exclusive_open_diagnostic_exit'] = observed.exitCode;
    result['diagnostic_stderr'] = '${observed.stderr}';
  }
  return result;
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  _check(
    Platform.isWindows || Platform.isAndroid,
    'Windows/Android proof only',
  );
  final rootValue = _option('ROOT');
  _check(
    rootValue.isNotEmpty && Directory(rootValue).isAbsolute,
    'Explicit absolute private ROOT required',
  );
  final requested = Directory(rootValue);
  _check(
    RegExp(r'^course-management-native-[a-zA-Z0-9_-]+$').hasMatch(
      requested.uri.pathSegments.where((part) => part.isNotEmpty).last,
    ),
    'Use only target/course-management-native-* proof roots',
  );
  _check(
    _path(requested.parent.path).endsWith('/target') &&
        await requested.parent.exists(),
    'Explicit existing target parent required',
  );
  _check(
    await FileSystemEntity.type(requested.path, followLinks: false) !=
        FileSystemEntityType.link,
    'Proof root must not be a symlink',
  );
  if (Platform.isAndroid) {
    final support = await getApplicationSupportDirectory();
    final expectedParent = await Directory('${support.path}/target')
        .resolveSymbolicLinks();
    final actualParent = await requested.parent.resolveSymbolicLinks();
    _check(
      _path(actualParent) == _path(expectedParent),
      'Android proof parent must be the existing app support/target directory: '
      '$actualParent != $expectedParent',
    );
  }
  final root = Directory(
    '${await requested.parent.resolveSymbolicLinks()}/'
    '${requested.uri.pathSegments.where((part) => part.isNotEmpty).last}',
  );
  var phase = _option('PHASE');
  final fromFile = phase == 'from_file';
  if (fromFile) {
    phase = (await File('${root.path}/run-phase.txt').readAsString()).trim();
  }
  _check(
    const ['first', 'reopen'].contains(phase),
    'Explicit first/reopen phase required',
  );
  if (phase == 'first') {
    if (await root.exists()) {
      final existing = await root.list(followLinks: false).toList();
      _check(
        existing.every(
          (entry) =>
              fromFile &&
              entry is File &&
              entry.uri.pathSegments.last == 'run-phase.txt',
        ),
        'First phase requires an empty root (only explicit run-phase.txt allowed)',
      );
    } else {
      await root.create();
    }
  }
  final video = await _explicitFile('VIDEO');
  _check(
    video.path.toLowerCase().endsWith('.mp4'),
    'Explicit short MP4 video fixture required',
  );
  final files = <String, File>{'video': video};
  if (Platform.isWindows) {
    for (final key in ['DLL', 'FFMPEG', 'FFPROBE']) {
      files[key.toLowerCase()] = await _explicitFile(key);
    }
  }
  final proofFile = File('${root.path}/proof.json');
  final proof = phase == 'first'
      ? <String, dynamic>{'schema_version': 1, 'root': root.path}
      : Map<String, dynamic>.from(
          jsonDecode(await proofFile.readAsString()) as Map,
        );
  if (phase == 'reopen') {
    final previous = proof['first'] as Map;
    _check(
      _path(proof['root'] as String) == _path(root.path) &&
          previous['status'] == 'passed' &&
          previous['native_close_completed'] == true &&
          previous['workspace_close'] == 'completed' &&
          previous['pid'] != pid &&
          proof['reopen'] == null,
      'Reopen requires successful normal close in another OS process',
    );
  }
  final report = <String, dynamic>{
    'pid': pid,
    'phase': phase,
    'platform': Platform.operatingSystem,
    'status': 'started',
    'gui_executable': Platform.resolvedExecutable,
    'started_utc': DateTime.now().toUtc().toIso8601String(),
    'scope': 'actual paired subtitle/media queue, FFI, MediaKit, course-list deletion and Shell close',
    'synthetic_loopback_text_fixture': true,
    'external_credentials': 0,
    'external_requests': 0,
    'external_request_basis': 'only exact process-owned loopback endpoint configured; not a system network capture',
    'human_listening_performed': false,
    'model_inference_performed': false,
    'errors': <String>[],
  };
  final diagnostics = <Map<String, dynamic>>[];
  report['player_diagnostics'] = diagnostics;
  var diagnosticStage = 'initialization';
  var diagnosticBytes = 0;
  WorkspaceController? diagnosticWorkspace;
  void recordDiagnostic(String kind, Object? value) {
    final text = '$value';
    if (diagnostics.length >= 2000 || diagnosticBytes + text.length > 1048576) {
      report['player_diagnostics_dropped'] =
          (report['player_diagnostics_dropped'] as int? ?? 0) + 1;
      return;
    }
    diagnosticBytes += text.length;
    final playback = diagnosticWorkspace?.playback;
    diagnostics.add({
      'utc': DateTime.now().toUtc().toIso8601String(),
      'stage': diagnosticStage,
      'kind': kind,
      'value': text.length > 8192 ? text.substring(0, 8192) : text,
      'playback': {
        for (final key in const [
          'material_id',
          'generation',
          'sentence_id',
          'position_ms',
          'playing',
          'source_path',
          'audio_path',
          'audio_track',
          'seek_ms',
        ])
          if (playback?.containsKey(key) ?? false) key: playback![key],
      },
    });
  }

  void stage(String value) {
    diagnosticStage = value;
    recordDiagnostic('stage', value);
  }

  Future<void> samplePlayer(MediaKitDevice player) async {
    for (final property in const [
      'path',
      'video-codec',
      'audio-codec',
      'hwdec-current',
      'track-list',
      'aid',
      'vid',
      'video-dec-params',
    ]) {
      recordDiagnostic(
        'property:$property',
        await player.readPlaybackProperty(property),
      );
    }
  }

  proof[phase] = report;
  Future<void> io = Future.value();
  Future<void> save() {
    final body = const JsonEncoder.withIndent('  ').convert(proof);
    final next = io.then((_) async {
      final staged = File('${proofFile.path}.part');
      await staged.writeAsString(body, flush: true);
      await staged.rename(proofFile.path);
    });
    io = next.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return next;
  }

  await save();
  HttpServer? server;
  _Fixture? fixture;
  WorkspaceController? workspace;
  _ProofApi? api;
  var initialized = false, mounted = false;
  var code = 2;
  final oldError = FlutterError.onError;
  FlutterError.onError = (details) {
    (report['errors'] as List).add(details.exceptionAsString());
    unawaited(save());
    FlutterError.presentError(details);
  };
  final watchdog = Timer(const Duration(minutes: 3), () {
    (report['errors'] as List).add(
      'Private native course proof watchdog expired',
    );
    report['status'] = 'failed';
    unawaited(save().whenComplete(() => exit(2)));
  });
  try {
    report['inputs'] = {
      for (final entry in files.entries)
        entry.key: {
          'path': entry.value.path,
          'sha256': await _sha(entry.value),
        },
    };
    if (phase == 'reopen') {
      _check(
        jsonEncode(report['inputs']) ==
            jsonEncode((proof['first'] as Map)['inputs']),
        'Cold reopen requires the exact original video/runtime inputs',
      );
    }
    final port = phase == 'first'
        ? 0
        : (proof['first'] as Map)['fixture_port'] as int;
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
    final localFixture = _Fixture(server, phase == 'reopen')..listen();
    fixture = localFixture;
    report['fixture_port'] = server.port;
    report['fixture_requests'] = localFixture.requests;
    if (phase == 'first') {
      await File('${root.path}/settings.json').writeAsString(
        jsonEncode({
          'services': localFixture.config,
          'preferences': {
            if (Platform.isWindows) ...{
              'ffmpeg_path': files['ffmpeg']!.path,
              'ffprobe_path': files['ffprobe']!.path,
            },
          },
        }),
        flush: true,
      );
    }
    if (Platform.isWindows) {
      await RustLib.init(
        externalLibrary: ExternalLibrary.open(files['dll']!.path),
      );
    } else {
      await RustLib.init();
    }
    initialized = true;
    late WorkspaceController controller;
    final player = MediaKitDevice(
      onNativeLog: (message) => recordDiagnostic('native', message),
      onDiagnostic: () => recordDiagnostic('diagnostic', 'native observation'),
      onEvent: (event) => controller.playbackEvent(event),
      onInvalidate: () => controller.invalidateDevicePlayback(),
      onError: (error) {
        recordDiagnostic('onError', error);
        (report['errors'] as List).add('Actual MediaKit: $error');
        unawaited(save());
        controller.playbackFailure(error);
      },
    );
    final nativeApi = _ProofApi(root, localFixture, phase, report, save);
    api = nativeApi;
    controller = WorkspaceController(
      api: nativeApi,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: const Uuid().v7,
      ),
      device: player,
      queueProcessing: true,
      cancelCurrent: nativeApi.cancel,
      loadSecrets: () async => {'fixture-key': 'synthetic-fixture-credential'},
      saveSecrets: (_) async =>
          throw StateError('No credential publication in this proof'),
    );
    workspace = controller;
    diagnosticWorkspace = controller;
    final nav = ShellNav()..selectRoot(ShellPageId.courses);
    final capture = GlobalKey();
    runApp(
      RepaintBoundary(
        key: capture,
        child: MaterialApp(
          title: 'Linewise private native course management proof',
          theme: ShellTheme.dark(),
          home: ShellPage(workspace: controller, nav: nav),
        ),
      ),
    );
    mounted = true;
    stage('controller.start');
    await controller.start();
    await controller.refresh();
    _check(
      controller.ready &&
          controller.serviceSettingsLoaded &&
          !controller.serviceSettingsLoading,
      'Private native workspace did not become ready',
    );
    if (Platform.isWindows) {
      _check(
        _path(controller.runtimePaths['ffmpeg_path'] as String? ?? '') ==
                _path(files['ffmpeg']!.path) &&
            _path(controller.runtimePaths['ffprobe_path'] as String? ?? '') ==
                _path(files['ffprobe']!.path),
        'Native decoder did not bind the explicit runtime inputs',
      );
    }
    await frame();
    if (phase == 'first') {
      final sources = await Directory('${root.path}/sources').create();
      final other = await File('${sources.path}/retained.srt').writeAsString(
        '1\n00:00:00,000 --> 00:00:01,200\nRetain this independent fixture course.\n',
      );
      final subtitle = await File('${sources.path}/delete-target.srt')
          .writeAsString(
            '1\n00:00:00,000 --> 00:00:01,200\nThis is the first synthetic sentence.\n\n'
            '2\n00:00:01,200 --> 00:00:02,400\nThis is the second synthetic sentence.\n',
          );
      final sourceHashes = {
        for (final file in [video, other, subtitle])
          file.path: await _sha(file),
      };
      report['source_hashes_before'] = sourceHashes;
      stage('create retained subtitle course');
      final otherId = await _createCourse(controller, other);
      final otherCourse = Map<String, dynamic>.from(
        await nativeApi.query({
          'course': {'material_id': otherId},
        }) as Map,
      );
      report['retained_course'] = otherCourse;
      stage('create paired subtitle and video course');
      final targetId = await _createCourse(controller, subtitle, video: video);
      report['deleted_material_id'] = targetId;
      report['paired_job_request_id'] = controller.lastSubmittedJobId;
      await controller.refresh();
      await frame();
      stage('open course from library');
      await _invoke(capture, ValueKey('course-$targetId'));
      await _until(
        () async => !controller.busy && controller.materialId == targetId,
        'Actual library course opening did not complete',
      );
      await samplePlayer(player);
      stage('persist learning');
      final audio = File(
        await File(controller.playback!['audio_path'] as String)
            .resolveSymbolicLinks(),
      );
      final raw = File('${audio.parent.path}/raw.wav');
      final clean = File('${audio.parent.path}/clean.wav');
      _check(
        _inside(raw.path, root) &&
            _inside(clean.path, root) &&
            await raw.exists() &&
            await clean.exists(),
        'Paired queue must create real owned raw/clean WAVs',
      );
      final sourceCopy = File(controller.playback!['source_path'] as String);
      _check(_inside(sourceCopy.path, root), 'Source copy is not app-owned');
      final owned = [raw, clean, sourceCopy];
      report['owned_media_before'] = [
        for (final file in owned)
          {
            'path': file.path,
            'sha256': await _sha(file),
            'bytes': await file.length(),
          },
      ];
      await controller.submit(
        controller.currentSentence!['clean_text'] as String,
        false,
      );
      _check(
        controller.score != null,
        'Actual dictation did not persist learning',
      );
      await controller.rate('good');
      final reviewsBefore = await _reviewProjection(controller);
      _check(
        (reviewsBefore['entries'] as List).any(
          (entry) => entry['material_id'] == targetId,
        ),
        'Target learning/review projection was never present',
      );
      report['target_learning_existed'] = true;
      nav.selectRoot(ShellPageId.study);
      await frame();
      stage('actual play button');
      await invokeActualButton(capture, const ValueKey('play-pause'));
      await frame();
      int? firstClock, laterClock;
      await _until(
        () async {
          final clock = await player.readAudioClockMs();
          if (clock != null) {
            firstClock ??= clock;
            laterClock = clock;
          }
          return firstClock != null && laterClock! > firstClock!;
        },
        'Actual MediaKit audio clock did not advance',
        timeout: const Duration(seconds: 15),
      );
      final width = int.tryParse(
        await player.readPlaybackProperty('video-params/w') ?? '',
      );
      final height = int.tryParse(
        await player.readPlaybackProperty('video-params/h') ?? '',
      );
      _check(
        width != null && width > 0 && height != null && height > 0,
        'Actual source video stream was not initialized',
      );
      await samplePlayer(player);
      report['actual_playback'] = {
        'audio_clock_ms': [firstClock, laterClock],
        'video_width': width,
        'video_height': height,
        'source_path': controller.playback!['source_path'],
      };
      stage('delete course from library');
      nav.selectRoot(ShellPageId.courses);
      await frame();
      await _invoke(capture, ValueKey('delete-course-$targetId'));
      await frame();
      await invokeActualButton(
        capture,
        const ValueKey('confirm-delete-course'),
      );
      await _until(
        () async => nativeApi.removals.length == 1 && !controller.busy,
        'Actual course-list deletion did not return its shared receipt',
      );
      await waitIdle(controller);
      await player.flushCommands();
      report['remove_receipt'] = nativeApi.removals.single;
      _check(
        controller.course == null &&
            controller.playback == null &&
            controller.score == null,
        'Deleted current course projections remain',
      );
      await _assertDeleted(controller, targetId, otherCourse);
      report['remaining_local_requests_for_deleted_course'] = [
        for (final request in controller.pending)
          if (request.payload['material_id'] == targetId)
            {'request_id': request.id, 'route': request.route},
        for (final completion in controller.completedWrites)
          if (completion.request.payload['material_id'] == targetId)
            {
              'request_id': completion.request.id,
              'route': completion.request.route,
              'completed': true,
            },
      ];
      _check(
        (report['remaining_local_requests_for_deleted_course'] as List).isEmpty,
        'Deleted course still has local pending/completed requests',
      );
      report['owned_media_after'] = [
        for (final file in owned) await _stillOwnedFileDiagnostic(file),
      ];
      _check(
        (report['owned_media_after'] as List).every(
          (entry) => entry['exists'] == false,
        ),
        'Unshared owned raw/clean files were retained; exclusive-open is diagnostic only',
      );
      for (final entry in sourceHashes.entries) {
        _check(
          await _sha(File(entry.key)) == entry.value,
          'An original source file changed',
        );
      }
      report['source_hashes_unchanged'] = true;
      _check(
        localFixture.requests.isNotEmpty,
        'No actual loopback grouping request was used',
      );
    } else {
      final previous = proof['first'] as Map;
      final deletedId = previous['deleted_material_id'] as String;
      await _assertDeleted(
        controller,
        deletedId,
        Map<String, dynamic>.from(previous['retained_course'] as Map),
      );
      for (final entry in (previous['source_hashes_before'] as Map).entries) {
        _check(
          await _sha(File(entry.key as String)) == entry.value,
          'Original source identity changed after cold reopen',
        );
      }
      for (final entry in previous['owned_media_before'] as List) {
        _check(
          !await File(entry['path'] as String).exists(),
          'Deleted owned media revived',
        );
      }
      nav.selectRoot(ShellPageId.courses);
      await frame();
      _check(
        _element(capture, ValueKey('course-$deletedId')) == null,
        'Deleted course revived in the rendered course list',
      );
      _check(
        _element(
              capture,
              ValueKey('course-${previous['retained_course']['material_id']}'),
            ) !=
            null,
        'Independent retained course is missing from the actual list',
      );
      _check(
        nativeApi.writes.isEmpty && localFixture.requests.isEmpty,
        'Cold reopen submitted work or sent a fixture request',
      );
      report['cold_reopen_no_resurrection'] = true;
      report['additional_fixture_requests'] = 0;
    }
    _check(localFixture.errors.isEmpty, 'Local fixture protocol failed');
    _check(
      (report['errors'] as List).isEmpty,
      'Actual Flutter/player errors were observed',
    );
    code = 0;
  } catch (error, stack) {
    (report['errors'] as List).add('$error\n$stack');
  } finally {
    stage('finally close');
    try {
      if (workspace != null) {
        if (mounted && Platform.isWindows) {
          report['close_origin'] =
              'framework_handleRequestAppExit_to_normal_Shell';
          final response = await WidgetsBinding.instance.handleRequestAppExit();
          report['app_exit_response'] = response.name;
          _check(
            response == AppExitResponse.exit && workspace.closing,
            'Normal Windows Shell exit was not acknowledged',
          );
        } else {
          await workspace.close();
          report['app_exit_response'] = 'explicit_workspace_close_android';
        }
        _check(
          api?.nativeClosed == true,
          'Native session close did not return',
        );
        report['workspace_close'] = 'completed';
      }
    } catch (error) {
      (report['errors'] as List).add('Close: $error');
      code = 2;
    }
    report['fixture_request_count'] = fixture?.requests.length ?? 0;
    if (phase == 'reopen' && (fixture?.requests.isNotEmpty ?? false)) {
      (report['errors'] as List).add(
        'Fixture request occurred during cold close',
      );
    }
    await server?.close(force: true);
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
    await save();
  }
  debugPrint(
    'LINEWISE_COURSE_NATIVE|$phase|${report['status']}|${proofFile.path}',
  );
  exit(code);
}
