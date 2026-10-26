import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart'
    show TargetPlatform, defaultTargetPlatform, visibleForTesting;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge.dart'
    show AnyhowException;
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';
import 'package:path_provider/path_provider.dart';
import 'package:uuid/uuid.dart';

import '../rust/api/session.dart' as native;
import '../rust/api/workspace_events.dart' as native_events;
import 'controller.dart';
import 'outbox.dart';
import 'native_commands.dart';
import 'playback_events.dart';
import 'queue_transport.dart';
import 'local_model_import.dart';
import 'native_range_events.dart';
import 'native_end_confirmation.dart';
import 'native_playback_failure.dart';
import 'native_runtime_lifetime.dart';
import 'session_lifetime.dart';
import 'settings_store.dart';
import 'realtime_dictation.dart';
import 'media_configuration_failure.dart';
import 'service_availability.dart';
import 'client_runtime_log.dart';

const _uuid = Uuid();
const _secure = FlutterSecureStorage();
const _mediaChannel = MethodChannel('dev.linewise/media');

Future<dynamic> _readNativeCommand(Map<String, dynamic> command) async {
  try {
    return jsonDecode(
      await native.workspaceCommand(commandJson: jsonEncode(command)),
    );
  } on AnyhowException catch (error) {
    final failure = MediaConfigurationFailure.fromNativeMessage(error.message);
    if (failure != null) {
      throw failure;
    }
    rethrow;
  }
}

Future<void> _prepareNativeRuntime() async {
  final prepared = await _mediaChannel.invokeMethod<bool>(
    'prepareNativeRuntime',
  );
  if (prepared != true) {
    throw PlatformException(
      code: 'native_runtime_unavailable',
      message: '本地处理服务暂时无法启动，请保持应用在前台后重试。',
    );
  }
}

Future<bool> _stopNativeRuntime() async =>
    await _mediaChannel.invokeMethod<bool>('stopNativeRuntime') == true;

Map<String, dynamic> _workspaceEvent(native_events.WorkspaceEvent value) {
  String stage(native_events.ProcessingStage value) => switch (value) {
    native_events.ProcessingStage.asr => 'asr',
    native_events.ProcessingStage.segment => 'segment',
    native_events.ProcessingStage.refill => 'refill',
    native_events.ProcessingStage.resegment => 'resegment',
    native_events.ProcessingStage.rewrite => 'rewrite',
    native_events.ProcessingStage.mute => 'mute',
    native_events.ProcessingStage.translate => 'translate',
    native_events.ProcessingStage.export_ => 'export',
  };
  final event = switch (value.event) {
    native_events.WorkspaceEventKind_ImportStarted() => <String, dynamic>{
      'kind': 'import_started',
    },
    native_events.WorkspaceEventKind_TaskStageChanged(
      stage: final progressStage,
      :final percent,
    ) =>
      <String, dynamic>{
        'kind': 'task_stage_changed',
        'stage': stage(progressStage),
        'percent': percent,
      },
    native_events.WorkspaceEventKind_MaterialReady(:final materialId) =>
      <String, dynamic>{'kind': 'material_ready', 'material_id': materialId},
    native_events.WorkspaceEventKind_TextTailDeferred(
      :final requestFingerprint,
      :final coverage,
    ) =>
      {
        'kind': 'text_tail_deferred',
        'request_fingerprint': requestFingerprint,
        'coverage': {
          'source_binding': coverage.sourceBinding,
          'verified_units': coverage.verifiedUnits.toInt(),
          'total_units': coverage.totalUnits.toInt(),
          'model_pending_tail': switch (coverage.modelPendingTail) {
            final tail? => {
              'start': tail.start.toInt(),
              'end': tail.end.toInt(),
            },
            null => null,
          },
          'source_complete': coverage.sourceComplete,
          'reason': switch (coverage.reason) {
            native_events.TailRecoveryReason.missingTail => 'missing_tail',
            native_events.TailRecoveryReason.shortDeclaredTail =>
              'short_declared_tail',
            native_events.TailRecoveryReason.unfinishedEofSuffix =>
              'unfinished_eof_suffix',
          },
        },
      },
  };
  return {'seq': value.seq.toInt(), 'event': event};
}

class NativeWorkspaceApi
    implements
        WorkspaceApi,
        WorkspaceEventSource,
        WorkspaceSessionOwner,
        ServiceModelDiscovery,
        SpeechServiceCatalog,
        ServiceAvailabilityCheck,
        RealtimeDictationApi {
  NativeWorkspaceApi({
    this.readCommand = _readNativeCommand,
    this.prepareNativeRuntime = _prepareNativeRuntime,
    this.stopNativeRuntime = _stopNativeRuntime,
    this.platformIsAndroid,
    this.openNativeSession = native.openSession,
    this.closeNativeSession = native.closeSession,
    this.beginNativeOperation = native.beginOperation,
    this.environmentSecrets = const {},
    this.configureNativeServices = native.configureServices,
  });

  final Map<String, String> environmentSecrets;
  final Future<void> Function({
    required String configJson,
    required String secretsJson,
  })
  configureNativeServices;
  final Future<dynamic> Function(Map<String, dynamic>) readCommand;
  final Future<void> Function() prepareNativeRuntime;
  final Future<bool> Function() stopNativeRuntime;
  final bool? platformIsAndroid;
  final Future<void> Function({required String dbPath}) openNativeSession;
  final Future<void> Function() closeNativeSession;
  final Future<void> Function({required String requestId}) beginNativeOperation;
  final _session = SessionDispatchGate();
  Future<void>? _opening;
  Future<void>? _closing;
  bool _ownsSession = false;
  bool get _androidRuntime => platformIsAndroid ?? Platform.isAndroid;
  late final _runtime = NativeRuntimeLifetime(
    start: prepareNativeRuntime,
    stop: stopNativeRuntime,
  );
  String? _activeJob;
  bool _cancelRequested = false;

  @override
  Stream<List<Map<String, dynamic>>> subscribeEvents(int afterSequence) {
    _session.check();
    return native_events
        .subscribeWorkspaceEvents(afterSeq: BigInt.from(afterSequence))
        .map((batch) => batch.map(_workspaceEvent).toList());
  }

  void _continueOperation() {
    _session.check();
    if (_cancelRequested) throw const WorkspaceCancelled();
  }

  Future<void> cancel() async {
    _session.check();
    // A prior cancel reply can arrive after this operation has finished and a
    // different native job has started. Never retarget that request after await.
    final job = _activeJob;
    _cancelRequested = true;
    await _session.run(native.cancelCurrent);
    if (job != null) {
      await _session.run(
        () => _mediaChannel.invokeMethod<bool>('cancel', {'jobId': job}),
      );
    }
  }

  Future<String> _decodePcm(
    PendingWrite request,
    String source,
    String folder,
  ) async {
    final directory = await Directory(folder).create(recursive: true);
    final output = File('${directory.path}/${request.id}.wav');
    if (await output.exists()) return output.path;
    final partial = File('${directory.path}/${request.id}.part.wav');
    if (await partial.exists()) await partial.delete();
    final job = '${request.id}-decode';
    _activeJob = job;
    try {
      _continueOperation();
      await _session.run(_runtime.prepare);
      _continueOperation();
      await _session.run(
        () => _mediaChannel.invokeMapMethod<String, dynamic>('decode', {
          'jobId': job,
          'sourcePath': source,
          'targetPath': partial.path,
        }),
      );
      await partial.rename(output.path);
      _continueOperation();
      return output.path;
    } finally {
      _activeJob = null;
    }
  }

  @override
  Future<void> open(String path) {
    _session.check();
    if (_opening != null) throw StateError('Session owner has already opened');
    return _opening = _session.run(() async {
      await openNativeSession(dbPath: path);
      _ownsSession = true;
    });
  }

  @override
  Future<void> closeSession() {
    _session.seal();
    return _closing ??= _closeSession();
  }

  Future<void> _closeSession() async {
    try {
      if (_opening == null) {
        // Creation can finish after an exit request without ever opening this
        // owner. It must not close another owner's global native session.
        await _session.drain();
        return;
      }
      // Do not wait for configure/ASR here. Only a genuinely in-flight open can
      // create a late global session after close; consume its actual reply first.
      try {
        await _opening;
      } catch (_) {
        // Native open publishes atomically or releases its own failed runtime.
        // A failed claimant must never close another owner's global session.
      }
      if (!_ownsSession) {
        await _session.drain();
        return;
      }
      final stopped = Future<void>.sync(closeNativeSession);
      await Future.wait([stopped, _session.drain()]);
    } catch (_) {
      _closing =
          null; // A later close request may retry; admission stays sealed.
      rethrow;
    }
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) =>
      _session.run(() => _query(command));

  @override
  Future<List<Map<String, dynamic>>> checkServices(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    final result = await query({
      'check_services': {'config': config, 'secrets': secrets},
    }) as Map;
    return (result['results'] as List)
        .map((value) => Map<String, dynamic>.from(value as Map))
        .toList();
  }

  Future<dynamic> _query(Map<String, dynamic> command) async {
    final resolution = command['queue_resolve_text_failure'];
    final resume = command['queue_resume'] ?? resolution;
    if (_androidRuntime && resume is Map) {
      return _runtime.protectSubmission(() async {
        final job = await _session.run(
          () => readCommand({
            'queue_get': {'request_id': resume['request_id']},
          }),
        );
        if (job is Map &&
            (job['requires_native_runtime'] == true ||
                (job['requires_native_runtime'] == null &&
                    job['operation'] == 'audio_source')) &&
            ((job['allowed_actions'] as List? ?? []).contains('resume') ||
                (resolution is Map && job['text_failure_decision'] is Map))) {
          await _session.run(_runtime.prepare);
        }
        return _session.run(() => readCommand(command));
      });
    }
    final observedEpoch = _androidRuntime ? _runtime.epoch : 0;
    final value = await _session.run(() => readCommand(command));
    if (!_session.sealed &&
        _androidRuntime &&
        command.containsKey('queue_snapshot') &&
        _activeJob == null &&
        value is Map) {
      // Only a complete, idle Rust projection can request service cleanup.
      // Unknown/future states remain conservative; native gate is also checked.
      final jobs = value['jobs'];
      final idle =
          value['queue_depth'] == 0 &&
          jobs is List &&
          jobs.every(
            (dynamic job) =>
                job is Map &&
                const {
                  'completed',
                  'cancelled',
                  'awaiting_retry',
                  'needs_manual',
                }.contains(job['state']),
          );
      try {
        await _runtime.stopIfIdle(
          queueIdle: idle,
          observedEpoch: observedEpoch,
        );
      } catch (_) {
        // Cleanup cannot erase a successful queue read or its completed work.
        // Retained ownership allows the next idle observation to try cleanup.
        debugPrint('Local processing service cleanup is still pending.');
      }
    }
    return value;
  }

  @override
  Future<List<Map<String, dynamic>>> servicePresets() => _session.run(() async {
    final values = jsonDecode(await native.servicePresets()) as List;
    return values
        .map((value) => Map<String, dynamic>.from(value as Map))
        .toList();
  });

  @override
  Future<List<Map<String, dynamic>>> speechServicePresets() =>
      _session.run(() async {
        final values = jsonDecode(await native.speechServicePresets()) as List;
        return values
            .map((value) => Map<String, dynamic>.from(value as Map))
            .toList();
      });

  @override
  Future<String> startDictation() => _session.run(() async {
    try {
      return await native.startDictation();
    } on AnyhowException catch (error) {
      final code = error.message.split('\n').first.trim();
      throw RealtimeDictationFailure(
        code,
        code == 'speech.dictation_not_configured' ||
                code == 'speech.not_configured'
            ? '请先在设置中选择实时听写服务。'
            : '语音输入暂时无法启动（$code）。',
      );
    }
  });

  @override
  Future<void> appendDictationAudio(String id, Uint8List pcm) =>
      _session.run(() => native.appendDictationAudio(sessionId: id, pcm: pcm));

  @override
  Future<void> finishDictation(String id) =>
      _session.run(() => native.finishDictation(sessionId: id));

  @override
  Future<void> cancelDictation(String id) =>
      _session.run(() => native.cancelDictation(sessionId: id));

  @override
  Future<List<Map<String, dynamic>>> dictationEvents(String id) =>
      _session.run(() async {
        final values =
            jsonDecode(await native.dictationEvents(sessionId: id)) as List;
        return values
            .map((value) => Map<String, dynamic>.from(value as Map))
            .toList();
      });

  @override
  Future<Map<String, dynamic>> discoverServiceModels({
    required String chatEndpoint,
    required String apiKey,
  }) => _session.run(() async {
    try {
      return Map<String, dynamic>.from(
        jsonDecode(
          await native.discoverServiceModels(
            chatEndpoint: chatEndpoint,
            apiKey: apiKey,
          ),
        ) as Map,
      );
    } on AnyhowException catch (error) {
      throw ServiceModelDiscoveryFailure.fromNativeMessage(error.message);
    }
  });

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) => _session.run(() async {
    try {
      await configureNativeServices(
        configJson: jsonEncode(config),
        secretsJson: jsonEncode(
          resolveRuntimeServiceSecrets(config, secrets, environmentSecrets),
        ),
      );
    } on AnyhowException catch (error) {
      final failure = SettingsValidationFailure.fromNativeMessage(
        error.message,
      );
      if (failure != null) throw failure;
      rethrow;
    }
  });

  @override
  Future<dynamic> write(PendingWrite request) {
    return _session.run(() => _admittedWrite(request));
  }

  Future<dynamic> _admittedWrite(PendingWrite request) {
    if (_androidRuntime &&
        const {'import_audio', 'attach'}.contains(request.route)) {
      // Old persisted imports and audio attachment still use direct native IO.
      // Own that service too, through the whole operation rather than only the
      // decode call; an idle processing queue cannot stop it between stages.
      return _runtime.protectSubmission(() => _write(request));
    }
    return _write(request);
  }

  Future<dynamic> _write(PendingWrite request) async {
    if (request.route == 'queue_resolve_text_failure') {
      return query({
        'queue_resolve_text_failure': {
          ...request.payload,
          'control_request_id': request.id,
          'now_ms': request.createdAt,
        },
      });
    }
    if (request.route == 'sentence_structure_save') {
      return query({
        'sentence_structure_save': {
          'request_id': request.id,
          'draft': request.payload['draft'],
          'translations': request.payload['translations'],
          'confirmed': request.payload['confirmed'],
          'now_ms': request.createdAt,
        },
      });
    }
    if (request.route == 'sentence_boundary_save') {
      return query({
        'sentence_boundary_save': {
          'request_id': request.id,
          'draft': request.payload['draft'],
          'now_ms': request.createdAt,
        },
      });
    }
    if (request.route == 'remove_course') {
      return query({
        'remove_course': {...request.payload, 'request_id': request.id},
      });
    }
    if (request.route == 'create_alignment_course') {
      return query({
        'queue_create_alignment_course': {
          'request': {...request.payload, 'request_id': request.id},
        },
      });
    }
    if (request.route == 'confirm_sentence_timing') {
      return query({
        'queue_confirm_alignment_timing': {
          'request': {...request.payload, 'request_id': request.id},
        },
      });
    }
    if (isQueueSubmission(request.route)) {
      // Unknown ACK recovery queries the original ID before reading a source
      // that may already have been sealed or removed. It never starts a new job.
      final needsRuntime =
          _androidRuntime &&
          (request.payload['native_config'] is Map ||
              request.payload['native_alignment_config'] is Map ||
              request.payload['native_subtitle_media'] == true);
      Future<dynamic> submit() => submitProcessing(
        request,
        query,
        beforeSubmit: needsRuntime
            ? () => _session.run(_runtime.prepare)
            : null,
      );
      return needsRuntime ? _runtime.protectSubmission(submit) : submit();
    }
    if (request.route != 'save_playback') {
      _cancelRequested = false;
      await _session.run(() => beginNativeOperation(requestId: request.id));
      _continueOperation();
    }
    final payload = request.payload;
    switch (request.route) {
      case 'import_audio':
        if (Platform.isAndroid) {
          final config = payload['whisper_config'] as Map;
          final source = payload['source_path'] as String;
          final pcm = await _decodePcm(
            request,
            source,
            '${config['job_root']}/decoded',
          );
          final rawDirectory = await Directory('${config['job_root']}/raw')
              .create(recursive: true);
          final raw = File('${rawDirectory.path}/${request.id}.json');
          if (!await raw.exists()) {
            _continueOperation();
            _activeJob = '${request.id}-speech';
            try {
              await _session.run(_runtime.prepare);
              _continueOperation();
              await _session.run(
                () => _mediaChannel.invokeMapMethod<String, dynamic>(
                  'transcribe',
                  {
                    'jobId': _activeJob,
                    'modelPath': payload['android_model_path'],
                    'audioPath': pcm,
                    'language': payload['language'],
                    'rawResponsePath': raw.path,
                  },
                ),
              );
            } finally {
              _activeJob = null;
            }
          }
          _continueOperation();
          final result = await _session.run(
            () => native.importLocalTranscript(
              requestJson: jsonEncode({
                'idempotency_key': request.id,
                'pcm_path': pcm,
                'source_path': source,
                'language': payload['language'],
                'raw_response_path': raw.path,
                'model_path': payload['android_model_path'],
              }),
              nowMs: request.createdAt,
            ),
          );
          return {
            'material_id': result.materialId,
            'sentence_count': result.sentenceCount.toInt(),
          };
        }
        final response = await _session.run(
          () => native.processAudio(
            requestJson: jsonEncode({
              'idempotency_key': request.id,
              'source_path': payload['source_path'],
              'language': payload['language'],
            }),
            whisperConfigJson: jsonEncode(payload['whisper_config']),
            nowMs: request.createdAt,
          ),
        );
        return {
          'material_id': response.materialId,
          'sentence_count': response.sentenceCount.toInt(),
        };
      case 'import':
        if (payload['format'] == 'txt') {
          final result = await _session.run(
            () => native.processText(
              requestJson: jsonEncode({
                'idempotency_key': request.id,
                'source_path': payload['source_path'],
                'language': payload['language'],
                'audio_path': payload['audio_path'],
              }),
              alignmentConfigJson: payload['alignment_config'] == null
                  ? null
                  : jsonEncode(payload['alignment_config']),
              nowMs: request.createdAt,
            ),
          );
          return {'material_id': result.materialId};
        }
        final format = native.SubtitleFormat.values.byName(
          payload['format'] as String,
        );
        final source = await File(payload['source_path'] as String)
            .readAsBytes();
        final response = await _session.run(
          () => native.processSubtitle(
            request: native.ProcessSubtitleRequest(
              idempotencyKey: request.id,
              source: source,
              format: format,
              language: payload['language'] as String,
            ),
            nowMs: request.createdAt,
          ),
        );
        return {
          'material_id': response.materialId,
          'sentence_count': response.sentenceCount.toInt(),
        };
      case 'prepare':
        return jsonDecode(
          await _session.run(
            () => native.prepareCourse(
              requestJson: jsonEncode({...payload, 'request_id': request.id}),
              nowMs: request.createdAt,
            ),
          ),
        );
      case 'attach':
        var source = payload['source_path'] as String?;
        final original = source;
        if (Platform.isAndroid && source != null) {
          source = await _decodePcm(
            request,
            original!,
            '${payload['workspace_dir']}/decoded',
          );
        }
        _continueOperation();
        return jsonDecode(
          await _session.run(
            () => native.attachAudio(
              requestJson: jsonEncode({
                ...payload,
                'request_id': request.id,
                'source_path': source,
                'source_media_path': original,
                'ffmpeg_path': Platform.isAndroid
                    ? null
                    : payload['ffmpeg_path'],
                'ffprobe_path': Platform.isAndroid
                    ? null
                    : payload['ffprobe_path'],
              }),
              nowMs: request.createdAt,
            ),
          ),
        );
      case 'dictation':
      case 'rate':
      case 'review':
      case 'set_learning_settings':
      case 'set_study_limits':
      case 'save_playback':
        return query({
          request.route: {
            ...payload,
            'request_id': request.id,
            'now_ms': request.createdAt,
          },
        });
      default:
        throw UnsupportedError('Unknown persisted command');
    }
  }
}

/// Runtime fallback is explicit DI only. Vault values win; only published refs
/// cross the native boundary. SettingsStore still sees Vault-only loadSecrets,
/// so an environment-only value cannot be mistaken for a persisted version.
Map<String, String> resolveRuntimeServiceSecrets(
  Map<String, dynamic> config,
  Map<String, String> stored,
  Map<String, String> environment, {
  bool? windowsEnvironment,
}) {
  final exactEnvironment = Map<String, String>.from(environment);
  final environmentLookup = (windowsEnvironment ?? Platform.isWindows)
      ? (SplayTreeMap<String, String>(
          (left, right) => left.toUpperCase().compareTo(right.toUpperCase()),
        )..addAll(exactEnvironment))
      : exactEnvironment;
  final fallback = referencedServiceSecrets(config, environmentLookup);
  // Immutable Vault version names must never gain a case-folded ENV alias.
  fallback.removeWhere(
    (reference, _) =>
        reference.toLowerCase().startsWith('local-v1-') &&
        !exactEnvironment.containsKey(reference),
  );
  return {
    ...fallback,
    ...referencedServiceSecrets(config, Map<String, String>.from(stored)),
  };
}

Future<WorkspaceController> createLocalWorkspace({
  bool technicalDetails = true,
  Directory? rootOverride,
  Map<String, String> environmentSecrets = const {},
}) async {
  final root =
      await (rootOverride ??
              Directory(
                '${(await getApplicationSupportDirectory()).path}/workspace',
              ))
          .create(recursive: true);
  late WorkspaceController controller;
  final api = NativeWorkspaceApi(environmentSecrets: environmentSecrets);
  final output = MediaKitDevice(
    onEvent: (event) => controller.playbackEvent(event),
    onError: (message) => controller.playbackFailure(message),
    onDiagnostic: () => controller.playbackDiagnostic(),
    onInvalidate: () => controller.invalidateDevicePlayback(),
  );
  controller = WorkspaceController(
    api: api,
    queueProcessing: Platform.isWindows || Platform.isAndroid,
    cancelCurrent: api.cancel,
    runtimeLog: FileClientRuntimeLog(Directory('${root.path}/logs')),
    technicalDetails: technicalDetails,
    root: root,
    device: output,
    createAuditionDevice: (onEvent, onError) => MediaKitDevice(
      onEvent: onEvent,
      onError: onError,
      onDiagnostic: () => controller.playbackDiagnostic(),
    ),
    outbox: RequestOutbox(Directory('${root.path}/outbox'), newId: _uuid.v7),
    loadSecrets: () async {
      final value = await _secure.read(key: 'linewise_provider_keys');
      return value == null
          ? {}
          : Map<String, String>.from(jsonDecode(value) as Map);
    },
    saveSecrets: (values) =>
        _secure.write(key: 'linewise_provider_keys', value: jsonEncode(values)),
  );
  return controller;
}

/// SAF/desktop picker grants are consumed once. The app owns a streamed private
/// copy and never depends on keeping a content URI alive after import.
Future<String?> pickPrivateFile(
  WorkspaceController workspace, {
  required bool subtitle,
  void Function(String name)? onSelectedName,
}) async {
  final selected = await _pickSupportedFile(
    subtitle
        ? ['srt', 'vtt', 'ass', 'lrc', 'txt']
        : [
            'mp4',
            'mkv',
            'mov',
            'webm',
            'avi',
            'mp3',
            'wav',
            'm4a',
            'aac',
            'flac',
            'ogg',
          ],
    androidAny: subtitle,
  );
  if (selected == null) return null;
  final path = await _copyPicked(workspace, selected, 'imports');
  onSelectedName?.call(selected.name);
  return path;
}

Future<String?> pickPrivateModel(WorkspaceController workspace) async {
  final selected = await _pickSupportedFile(['bin'], androidAny: true);
  if (selected == null) return null;
  return importLocalWhisperModel(
    bytes: selected.readAsByteStream(),
    folder: Directory('${workspace.root.path}/models'),
    filename: selected.name,
    version: _uuid.v7(),
    expectedBytes: selected.lengthSync(),
  );
}

Future<String?> pickPrivateAlignmentModel(WorkspaceController workspace) async {
  final selected = await _pickSupportedFile(['onnx'], androidAny: true);
  if (selected == null) return null;
  return importLocalAlignmentModel(
    bytes: selected.readAsByteStream(),
    folder: Directory('${workspace.root.path}/models'),
    filename: selected.name,
    version: _uuid.v7(),
    expectedBytes: selected.lengthSync(),
    validate: (file) async {
      await workspace.api.query({
        'inspect_alignment_model': {'path': file.path},
      });
    },
  );
}

Future<String?> pickPrivateAcousticModel(WorkspaceController workspace) async {
  final selected = await _pickSupportedFile(['onnx'], androidAny: true);
  if (selected == null) return null;
  return importLocalAlignmentModel(
    bytes: selected.readAsByteStream(),
    folder: Directory('${workspace.root.path}/models'),
    filename: selected.name,
    version: _uuid.v7(),
    expectedBytes: selected.lengthSync(),
    validate: (file) async {
      await workspace.api.query({
        'inspect_silero_model': {'path': file.path},
      });
    },
  );
}

Future<PlatformFile?> _pickSupportedFile(
  List<String> extensions, {
  required bool androidAny,
}) async {
  // Android maps custom extensions to MIME types and drops unknown ones.
  // Let SAF select subtitle/model files even when their provider MIME differs;
  // validate the filename before reading/copying, then retain content checks.
  final any = androidAny && defaultTargetPlatform == TargetPlatform.android;
  final selected = await FilePicker.pickFile(
    type: any ? FileType.any : FileType.custom,
    allowedExtensions: any ? null : extensions,
  );
  if (selected != null &&
      !extensions.contains(selected.extension?.toLowerCase())) {
    throw FormatException('请选择 ${extensions.join("、")} 格式的文件');
  }
  return selected;
}

Future<String> _copyPicked(
  WorkspaceController workspace,
  PlatformFile selected,
  String folderName,
) async {
  final folder = await Directory('${workspace.root.path}/$folderName')
      .create(recursive: true);
  final name = selected.name.replaceAll(RegExp(r'[\\/]'), '_');
  final target = File('${folder.path}/${_uuid.v7()}-$name');
  final sink = target.openWrite();
  try {
    final source = selected.readAsByteStream();
    await sink.addStream(source);
    await sink.flush();
  } finally {
    await sink.close();
  }
  return target.path;
}

Future<String?> pickExecutable() async {
  final result = await FilePicker.pickFile();
  return result?.path;
}

Future<Uri?> saveCourseToUser(WorkspaceController workspace) async {
  final exported = await workspace.exportCourse();
  return FilePicker.saveFile(
    fileName: 'linewise-course-${workspace.materialId}.json',
    bytes: await exported.readAsBytes(),
    mimeType: 'application/json',
    dialogTitle: '保存课程',
  );
}

/// The user explicitly chooses the destination; no log is uploaded.
Future<Uri?> saveRuntimeLogToUser(String contents) => FilePicker.saveFile(
  fileName: 'linewise-runtime-log.jsonl',
  bytes: Uint8List.fromList(utf8.encode(contents)),
  mimeType: 'text/plain',
  dialogTitle: '导出运行日志',
);

const _playbackTraceEnabled = bool.fromEnvironment('OMP_PLAYBACK_TRACE');

/// Diagnostic boundary: never serialize media paths, text, IDs or raw errors.
String formatPlaybackTrace(Map<String, dynamic> values) {
  const numbers = {
    'seq',
    'generation',
    'epoch',
    'sentence_index',
    'start_ms',
    'end_ms',
    'position_ms',
    'seek_ms',
    'play_until_ms',
    'clock_ms',
    'native_end_ms',
  };
  const flags = {
    'playing',
    'rearm',
    'track_changed',
    'source_changed',
    'completed',
    'eof',
    'seeking',
  };
  const phases = {
    'apply',
    'apply_current',
    'blocked',
    'superseded',
    'native_error',
    'pause',
    'pause_confirmed',
    'open',
    'range',
    'track',
    'seek',
    'play',
    'completed_event',
    'eof_observed',
    'ended_delivery',
    'clock',
    'clock_superseded',
  };
  final clean = <String, dynamic>{};
  for (final entry in values.entries) {
    final key = entry.key;
    final value = entry.value;
    if ((numbers.contains(key) &&
            (value == null || value is num && value.isFinite)) ||
        (flags.contains(key) && (value == null || value is bool)) ||
        (key == 'phase' && phases.contains(value)) ||
        (key == 'mode' && const {'continuous', 'intensive'}.contains(value))) {
      clean[key] = value;
    }
  }
  return 'OMP_PLAYBACK ${jsonEncode(clean)}';
}

/// Keep local Windows references usable by both mpv loadfile and audio-add.
/// Media's native open restores this prefix after URI normalization; external
/// AudioTrack.uri IDs go straight to audio-add and must not become file URIs.
@visibleForTesting
String mediaKitNativeReference(String resource, {bool? windows}) {
  if (!(windows ?? Platform.isWindows)) return resource;
  final slashed = resource.replaceAll(r'\', '/');
  if (slashed.startsWith('//?/')) return resource.replaceAll('/', r'\');
  var local = resource;
  if (!RegExp(r'^[a-zA-Z]:[\\/]').hasMatch(local) &&
      !slashed.startsWith('//')) {
    final uri = Uri.tryParse(resource);
    if (uri?.scheme.toLowerCase() != 'file') return resource;
    try {
      local = uri!.toFilePath(windows: true);
    } on UnsupportedError {
      return resource;
    } on ArgumentError {
      return resource;
    }
  }
  // Resolve dot segments before adding the extended-path prefix, whose Windows
  // semantics deliberately do not resolve them during file opening.
  final normalized = Uri.file(
    local,
    windows: true,
  ).normalizePath().toFilePath(windows: true);
  if (RegExp(r'^[a-zA-Z]:[\\/]').hasMatch(normalized)) {
    return r'\\?\' + normalized;
  }
  if (normalized.startsWith(r'\\')) {
    return r'\\?\UNC\' + normalized.substring(2);
  }
  return resource;
}

@visibleForTesting
String mediaKitAudioReference(String resource, {bool? windows}) {
  final useWindows = windows ?? Platform.isWindows;
  final reference = mediaKitNativeReference(resource, windows: useWindows);
  if (useWindows && reference.startsWith(r'\\?\')) return reference;
  // Leave transport URIs intact; ordinary non-Windows and relative file paths
  // retain the existing file-URI audio-track contract.
  if (Uri.tryParse(resource)?.hasScheme ?? false) return resource;
  return Uri.file(resource).toString();
}

class MediaKitDevice implements PlaybackDevice {
  MediaKitDevice({
    required this.onEvent,
    this.onPause,
    this.onNativeLog,
    this.onError,
    this.onDiagnostic,
    this.onInvalidate,
    this.nativeRanges = true,
    this.onTrace,
  }) : _writeEnd = writeNativeEnd;

  /// Exercise native command ordering without initializing platform plugins.
  @visibleForTesting
  MediaKitDevice.withPlayer(
    this._player, {
    required this.onEvent,
    this.onPause,
    this.onNativeLog,
    this.onError,
    this.onDiagnostic,
    this.onInvalidate,
    this.nativeRanges = true,
    this.onTrace,
    NativeEndWriter endWriter = writeNativeEnd,
    bool observeCompleted = false,
    bool observeNativeErrors = false,
  }) : _writeEnd = endWriter {
    if (observeNativeErrors) {
      _failureObservation = _observeNativeFailureEvents();
    }
    if (observeCompleted) {
      _completed = _player!.stream.completed.listen(_completedEvent);
    }
  }
  final Future<void> Function(PlaybackDeviceEvent) onEvent;
  final void Function(Object)? onError;
  final void Function()? onDiagnostic;
  final void Function()? onInvalidate;
  final void Function(String)? onTrace;
  int? _traceGeneration;
  int _traceProjections = 0;
  int _traceClocks = 0;
  int _traceEvents = 0;
  int _traceSequence = 0;
  bool get _tracing => _playbackTraceEnabled || onTrace != null;

  void _completedEvent(bool completed) {
    if (_tracing) {
      _trace(
        'completed_event',
        _requestedEpoch,
        _last,
        facts: {'completed': completed},
      );
    }
    if (completed) unawaited(_checkEnded(_requestedEpoch));
  }

  void _trace(
    String phase,
    int epoch,
    Map<String, dynamic> view, {
    Map<String, dynamic>? facts,
  }) {
    if (!_tracing || _traceEvents++ >= 40) return;
    final line = formatPlaybackTrace({
      'phase': phase,
      'seq': ++_traceSequence,
      'epoch': epoch,
      for (final field in const [
        'generation',
        'sentence_index',
        'start_ms',
        'end_ms',
        'position_ms',
        'seek_ms',
        'play_until_ms',
        'playing',
        'mode',
      ])
        field: view[field],
      ...?facts,
    });
    try {
      if (onTrace case final receive?) {
        receive(line);
      } else {
        debugPrint(line);
      }
    } catch (_) {
      // Diagnostic output must not change command execution or recovery.
    }
  }

  /// Native range/AB state paths have run on Windows and Android. Listening
  /// acceptance remains separate; the flag also permits historical diagnostics.
  final bool nativeRanges;
  final FutureOr<void> Function(int? audioClockMs, Map<String, dynamic> view)?
  onPause;
  final void Function(String message)? onNativeLog;
  StreamSubscription<PlayerLog>? _nativeLog;
  StreamSubscription<bool>? _completed;
  StreamSubscription<String>? _errors;
  Future<void>? _failureObservation;
  bool _idleObserved = false;
  final _failures = NativePlaybackFailureGuard();
  Player? _player;
  VideoController? _video;
  Timer? _clock;
  bool _ticking = false;
  bool _disposed = false;
  Future<void>? _disposeFuture;
  Future<void>? _playerDisposal;
  final _callbacks = SessionDispatchGate();
  bool _applying = false;
  late final _commands = NativePlaybackCommandBroker(
    _MediaKitPausePort(() => _player),
  );
  int get _requestedEpoch => _commands.epoch;
  double? _nativeRate;
  int? _rangeEnd;
  NativeEndConfirmation? _endConfirmation;
  final NativeEndWriter _writeEnd;
  final _ranges = NativeRangeEventGate();
  PlaybackBinding? _blocked;
  bool _ending = false;
  String? _source;
  String? _audio;
  Map<String, dynamic> _last = {};
  Future<void> _serial = Future.value();

  @override
  Future<void> apply(Map<String, dynamic> view) {
    if (_disposed) return Future.value();
    final epoch = _commands.invalidate();
    _ranges.disarm();
    if (_tracing) {
      final value = view['generation'];
      final generation = value is int ? value : null;
      if (generation != _traceGeneration) {
        _traceGeneration = generation;
        _traceProjections = 0;
        _traceClocks = 0;
        _traceEvents = 0;
      }
      if (_traceProjections++ < 3 || view['seek_ms'] != null) {
        _trace('apply', epoch, view);
      }
    }
    if (view['audio_path'] == null) {
      onInvalidate?.call();
      _blocked = PlaybackBinding.fromView(_last);
    }
    final projection = Map<String, dynamic>.unmodifiable(view);
    _serial = _serial
        .catchError((Object _) {})
        .then((_) => _apply(projection, epoch));
    return _serial;
  }

  Future<void> _apply(Map<String, dynamic> view, int epoch) async {
    try {
      await _applyCurrent(view, epoch);
    } on NativeCommandSuperseded {
      _trace('superseded', epoch, view);
      _source = null;
      _audio = null;
      _rangeEnd = null;
      _endConfirmation = null;
      _nativeRate = null;
    } on NativePauseUnconfirmed catch (error) {
      _failures.stop();
      _trace('native_error', epoch, view);
      _source = null;
      _audio = null;
      _rangeEnd = null;
      _endConfirmation = null;
      _nativeRate = null;
      onError?.call(error);
      rethrow;
    } catch (error) {
      _failures.stop();
      _trace('native_error', epoch, view);
      _source = null;
      _audio = null;
      _rangeEnd = null;
      _endConfirmation = null;
      _nativeRate = null;
      onError?.call(error);
      rethrow;
    }
  }

  Future<void> _applyCurrent(Map<String, dynamic> view, int epoch) async {
    if (_disposed || epoch != _requestedEpoch) return;
    final binding = PlaybackBinding.fromView(view);
    // A null projection closes this device generation. A response dispatched
    // before invalidation cannot reopen it; an explicit shared action issues
    // the next generation.
    if (view['audio_path'] != null &&
        binding?.sameGeneration(_blocked) == true) {
      _trace('blocked', epoch, view);
      return;
    }
    if (binding?.sameGeneration(_blocked) != true) _blocked = null;
    final previousView = _last;
    final previousBinding = PlaybackBinding.fromView(previousView);
    final wasPlaying = previousView['playing'] == true;
    _last = view;
    final audio = view['audio_path'] as String?;
    if (audio == null) {
      _failures.stop();
      await _commands.pause(epoch);
      // Release the actual native file, in the same serial/epoch boundary as
      // pause. An older open/prepare cannot resume after this projection.
      await _commands.run(epoch, () async => _player?.stop());
      _source = null;
      _audio = null;
      return;
    }
    if (binding == null) throw StateError('Shared playback identity missing');
    final requestedSource = view['source_path'] as String? ?? audio;
    _failures.begin(epoch, (
      binding.materialId,
      binding.generation,
      requestedSource,
    ), _nativeSource(requestedSource));
    _applying = true;
    try {
      if (_player == null) {
        final emulator =
            Platform.isAndroid &&
            await _commands.observe(
                  epoch,
                  () => _mediaChannel.invokeMethod<bool>('isEmulator'),
                ) ==
                true;
        MediaKit.ensureInitialized();
        _player = Player(
          configuration: PlayerConfiguration(
            logLevel: onNativeLog == null
                ? MPVLogLevel.error
                : MPVLogLevel.debug,
          ),
        );
        if (onNativeLog != null) {
          _nativeLog = _player!.stream.log.listen(
            (entry) => onNativeLog!(entry.toString()),
          );
        }
        _completed = _player!.stream.completed.listen(_completedEvent);
        _failureObservation = _observeNativeFailureEvents();
        await _failureObservation;
        _video = VideoController(
          _player!,
          // API 36 emulator guest EGL can reject mpv's GPU context even with
          // software decoding. Render MediaCodec directly into its Surface;
          // physical devices retain the normal backend.
          // https://github.com/media-kit/media-kit/issues/1343
          configuration: emulator
              ? const VideoControllerConfiguration(
                  vo: 'mediacodec_embed',
                  hwdec: 'mediacodec',
                )
              : const VideoControllerConfiguration(),
        );
        _clock = Timer.periodic(
          const Duration(milliseconds: 20),
          (_) => _tick(),
        );
      }
      await _failureObservation;
      final player = _player!;
      final source = view['source_path'] as String? ?? audio;
      final changed = _source != source;
      final trackChanged = _audio != audio;
      final rearm =
          !binding.sameGeneration(previousBinding) || view['seek_ms'] != null;
      final native = player.platform;
      // Preserve EOF before changing `end`. A lost Ended reply may carry only
      // the new shared position, without another explicit seek command.
      final resumeAtEof =
          nativeRanges &&
          native is NativePlayer &&
          rearm &&
          !changed &&
          !trackChanged &&
          view['playing'] == true &&
          view['seek_ms'] == null &&
          await _commands.observe(
                epoch,
                () => native.getProperty('eof-reached'),
              ) ==
              'yes';
      // Mode changes keep the same clean stream and position. A new policy
      // generation changes its end boundary, not a running player's transport.
      // Native EOF still needs the existing explicit reconciliation below.
      final modeBoundaryOnly =
          wasPlaying &&
          view['playing'] == true &&
          previousBinding?.materialId == binding.materialId &&
          previousView['sentence_id'] == view['sentence_id'] &&
          previousView['mode'] != view['mode'] &&
          previousView['position_ms'] == view['position_ms'] &&
          previousView['rate'] == view['rate'] &&
          view['seek_ms'] == null &&
          !changed &&
          !trackChanged &&
          !resumeAtEof;
      if (_tracing && (rearm || changed || trackChanged)) {
        _trace(
          'apply_current',
          epoch,
          view,
          facts: {
            'rearm': rearm,
            'source_changed': changed,
            'track_changed': trackChanged,
          },
        );
      }
      // Pause before seek/track IO so a late boundary cannot keep playing while
      // a new track opens. Timing probes read the frozen clock before any seek.
      if (view['playing'] != true ||
          changed ||
          trackChanged ||
          (rearm && !modeBoundaryOnly)) {
        _trace('pause', epoch, view);
        await _commands.pause(epoch);
        _trace('pause_confirmed', epoch, view);
        if (wasPlaying && view['playing'] != true && onPause != null) {
          final clock = await _commands.observe(epoch, readAudioClockMs);
          await _commands.observe(epoch, () async {
            await onPause!(clock, view);
          });
        }
      }
      if (changed) {
        await _commands.run(epoch, () {
          _trace('open', epoch, view);
          return player.open(
            Media(mediaKitNativeReference(source)),
            play: false,
          );
        });
        if (native is NativePlayer) {
          await _waitForNativePosition(epoch, native);
        }
        _source = source;
        _audio = null;
        _nativeRate = null;
      }
      if (_disposed || epoch != _requestedEpoch) return;
      if (nativeRanges &&
          native is NativePlayer &&
          (changed || _rangeEnd != binding.playUntilMs)) {
        await _commands.run(
          epoch,
          () => native.setProperty('keep-open', 'yes'),
        );
        final confirmation = await _commands.run(epoch, () {
          _trace('range', epoch, view);
          return _writeEnd(native, binding.playUntilMs);
        });
        // run checks the epoch again after the native write/read; an obsolete
        // command cannot update this range's acknowledgment cache.
        _endConfirmation = confirmation;
        _rangeEnd = binding.playUntilMs;
      }
      if (_audio != audio) {
        final audioReference = mediaKitAudioReference(audio);
        await _commands.run(epoch, () {
          _trace('track', epoch, view);
          return player.setAudioTrack(AudioTrack.uri(audioReference));
        });
        if (native is NativePlayer) {
          await _waitForNativePosition(epoch, native, audioUri: audioReference);
        }
        _audio = audio;
      }
      final seek = view['seek_ms'] as int?;
      if (seek != null || changed || trackChanged || resumeAtEof) {
        await _commands.run(epoch, () {
          if (_tracing) {
            _trace(
              'seek',
              epoch,
              view,
              facts: {'seek_ms': seek ?? view['position_ms']},
            );
          }
          return player.seek(
            Duration(milliseconds: seek ?? view['position_ms'] as int),
          );
        });
        if (native is NativePlayer) {
          await _waitForNativePosition(
            epoch,
            native,
            targetMs: seek ?? view['position_ms'] as int,
          );
        }
      }
      final rate = (view['rate'] as num).toDouble();
      if (_nativeRate != rate) {
        await _commands.run(epoch, () => player.setRate(rate));
        _nativeRate = rate;
      }
      if (_disposed || epoch != _requestedEpoch) return;
      if (view['playing'] == true) {
        _ranges.arm(binding);
        // A clock reply can arrive after native EOF with this same generation.
        // media_kit.play() rewinds completed media to zero; an observation must
        // never become a fresh Play. Rust issues a new generation for explicit
        // Play/AB restart, while reopened media still needs its initial Play.
        if ((rearm && !modeBoundaryOnly) || changed || trackChanged) {
          if (onNativeLog != null) {
            final eof = await _commands.observe(
              epoch,
              () => readPlaybackProperty('eof-reached'),
            );
            onNativeLog!(
              'adapter arm generation=${binding.generation}, end=${binding.playUntilMs}, eof=$eof',
            );
          }
          await _commands.run(epoch, () {
            if (_tracing) {
              _trace(
                'play',
                epoch,
                view,
                facts: {'completed': player.state.completed},
              );
            }
            return player.play();
          });
        }
      } else if (player.state.playing) {
        await _commands.pause(epoch);
      }
    } finally {
      _applying = false;
    }
    _failures.prepared(epoch);
    unawaited(_checkNativeFailure(epoch));
    // A very short range can finish while open/play is awaiting. The observer
    // is installed before open and this read covers that startup window.
    unawaited(_checkEnded(epoch));
  }

  /// media_kit open/audio-add/seek acknowledge commands before mpv has loaded
  /// the source or completed its seek. Do not let that command receipt become
  /// Play or a clock handoff until the actual native timeline is ready.
  Future<void> _waitForNativePosition(
    int epoch,
    NativePlayer native, {
    String? audioUri,
    int? targetMs,
  }) async {
    final elapsed = Stopwatch()..start();
    while (elapsed.elapsed < const Duration(seconds: 8)) {
      final position = double.tryParse(
        await _commands.observe(epoch, () => native.getProperty('time-pos')),
      );
      final seeking = await _commands.observe(
        epoch,
        () => native.getProperty('seeking'),
      );
      final selected = audioUri == null
          ? null
          : await _commands.observe(
              epoch,
              () =>
                  native.getProperty('current-tracks/audio/external-filename'),
            );
      if (position != null &&
          position.isFinite &&
          position >= 0 &&
          seeking == 'no' &&
          (audioUri == null || selected == audioUri) &&
          (targetMs == null || (position * 1000 - targetMs).abs() < 100)) {
        return;
      }
      await Future<void>.delayed(const Duration(milliseconds: 10));
      _commands.check(epoch);
    }
    throw StateError(
      'Native media loading or absolute positioning did not finish',
    );
  }

  static String _nativeSource(String source) {
    final uri = Uri.tryParse(source);
    final path = uri?.scheme == 'file' ? uri!.toFilePath() : source;
    final normalized = path.replaceAll('\\', '/');
    if (!Platform.isWindows) return normalized;
    final windows = normalized.toLowerCase();
    if (windows.startsWith('//?/unc/')) return '//${windows.substring(8)}';
    return windows.startsWith('//?/') ? windows.substring(4) : windows;
  }

  Future<void> _observeNativeFailureEvents() async {
    final player = _player!;
    _errors = player.stream.error.listen((message) {
      if (_disposed) return;
      final epoch = _requestedEpoch;
      _failures.diagnostic(epoch, message);
      onDiagnostic?.call();
      unawaited(_checkNativeFailure(epoch));
    });
    final native = player.platform;
    if (native is NativePlayer) {
      await native.observeProperty('idle-active', (_) async {
        // Re-read current state rather than attributing a queued old value to
        // a newer source. The callback never holds up mpv's event handler.
        if (!_disposed) unawaited(_checkNativeFailure(_requestedEpoch));
      });
      _idleObserved = true;
    }
  }

  Future<void> _checkNativeFailure(int epoch) {
    if (_disposed) return Future.value();
    return _callbacks.run(() async {
      if (_applying ||
          epoch != _requestedEpoch ||
          _last['audio_path'] == null) {
        return;
      }
      final native = _player?.platform;
      if (native is! NativePlayer) return;
      try {
        final idle = await _commands.observe(
          epoch,
          () => native.getProperty('idle-active'),
        );
        final eof = await _commands.observe(
          epoch,
          () => native.getProperty('eof-reached'),
        );
        final source = await _commands.observe(
          epoch,
          () => native.getProperty('path'),
        );
        if (_disposed || _applying || epoch != _requestedEpoch) return;
        final failure = _failures.terminalFailure(
          epoch: epoch,
          idle: idle == 'yes'
              ? true
              : idle == 'no'
              ? false
              : null,
          eof: eof == 'yes'
              ? true
              : eof == 'no'
              ? false
              : null,
          completed: _player!.state.completed,
          nativeSource: _nativeSource(source),
        );
        if (failure != null) onError?.call(failure);
      } on NativeCommandSuperseded {
        // An old native observation cannot overwrite the next projection.
      } catch (_) {
        // An unreadable observation is diagnostic, not a guessed file failure.
        onDiagnostic?.call();
      }
    });
  }

  Future<void> _tick() {
    if (_disposed) return Future.value();
    return _callbacks.run(_tickWhileOpen);
  }

  Future<void> _tickWhileOpen() async {
    if (_ticking || _disposed || _applying || _last['playing'] != true) return;
    final platform = _player?.platform;
    if (platform is! NativePlayer) return;
    _ticking = true;
    final epoch = _requestedEpoch;
    final binding = _ranges.armed;
    final issuedView = _last;
    try {
      await _checkEnded(epoch);
      if (_disposed || epoch != _requestedEpoch || _ranges.armed == null) {
        return;
      }
      final position = await readAudioClockMs();
      if (_tracing) {
        if (epoch != _requestedEpoch) {
          _trace(
            'clock_superseded',
            epoch,
            issuedView,
            facts: {'clock_ms': position},
          );
        } else if (_traceClocks++ < 3) {
          _trace('clock', epoch, issuedView, facts: {'clock_ms': position});
        }
      }
      if (position != null &&
          binding != null &&
          !_disposed &&
          epoch == _requestedEpoch &&
          binding.sameGeneration(_ranges.armed) &&
          (!nativeRanges || _ranges.canEmitClock(binding, position))) {
        await onEvent(PlaybackDeviceEvent.clock(binding, position));
      }
    } catch (_) {
      // Native load/play errors surface on the originating command. No guessed
      // wall-clock position is ever substituted for the player's audio clock.
    } finally {
      _ticking = false;
    }
  }

  Future<void> _checkEnded(int epoch) {
    if (_disposed) return Future.value();
    return _callbacks.run(() => _checkEndedWhileOpen(epoch));
  }

  Future<void> _checkEndedWhileOpen(int epoch) async {
    final binding = _ranges.armed;
    final platform = _player?.platform;
    final issuedView = _last;
    if (!nativeRanges ||
        _ending ||
        _disposed ||
        _applying ||
        epoch != _requestedEpoch ||
        binding?.playUntilMs == null ||
        platform is! NativePlayer) {
      return;
    }
    _ending = true;
    try {
      final eof = await _commands.observe(
        epoch,
        () => platform.getProperty('eof-reached'),
      );
      final seeking = await _commands.observe(
        epoch,
        () => platform.getProperty('seeking'),
      );
      final endText = await _commands.observe(
        epoch,
        () => platform.getProperty('end'),
      );
      final end = double.tryParse(endText);
      if (_tracing && (eof == 'yes' || _traceClocks < 3)) {
        _trace(
          'eof_observed',
          epoch,
          issuedView,
          facts: {
            'eof': eof == 'yes',
            'seeking': seeking == 'yes',
            if (end != null && end.isFinite)
              'native_end_ms': (end * 1000).round(),
          },
        );
      }
      if (_disposed ||
          epoch != _requestedEpoch ||
          !identical(binding, _ranges.armed) ||
          eof != 'yes' ||
          seeking != 'no' ||
          _rangeEnd != binding!.playUntilMs ||
          _endConfirmation?.matches(binding.playUntilMs!, endText) != true) {
        return;
      }
      await _ranges.deliver(binding, () {
        _trace('ended_delivery', epoch, issuedView);
        return _commands.observe(
          epoch,
          () => onEvent(PlaybackDeviceEvent.ended(binding)),
        );
      });
    } on NativeCommandSuperseded {
      // A new projection owns the device; this observation cannot advance it.
    } catch (error) {
      onError?.call(error);
    } finally {
      _ending = false;
    }
  }

  /// Read-only native audio clock, also used by platform timing acceptance.
  Future<int?> readAudioClockMs() async {
    final platform = _player?.platform;
    if (platform is! NativePlayer) return null;
    // mpv time-pos updates once per video frame; audio-pts updates at audio
    // cadence and includes the output driver's delay. A negative preroll is
    // deliberately not sent to the unsigned shared timeline.
    // https://mpv.io/manual/stable/#property-list
    final seconds = double.tryParse(await platform.getProperty('audio-pts'));
    return seconds != null && seconds.isFinite && seconds >= 0
        ? (seconds * 1000).round()
        : null;
  }

  /// Native decoded frame; unlike Flutter readback this does not sample a GPU
  /// Texture through RepaintBoundary. Used for explicit platform acceptance.
  Future<Uint8List?> captureVideoFrame() async =>
      _player?.screenshot(format: 'image/png');

  Future<String?> readPlaybackProperty(String name) async {
    final platform = _player?.platform;
    return platform is NativePlayer ? platform.getProperty(name) : null;
  }

  Future<void> flushCommands() => _serial;

  @override
  Widget buildVideo() {
    final player = _player;
    if (player == null) {
      return const Center(child: Icon(Icons.headphones, size: 44));
    }
    _video ??= VideoController(player);
    return Video(controller: _video!, controls: NoVideoControls);
  }

  @override
  Future<void> dispose() => _disposeFuture ??= _disposeAttempt();

  Future<void> _disposeAttempt() async {
    try {
      await _dispose();
    } catch (_) {
      _disposeFuture = null;
      rethrow;
    }
  }

  Future<void> _dispose() async {
    if (_playerDisposal != null) {
      // A native free is never issued twice, including an uncertain failure.
      // Retry only re-observes that same release fact, not a guessed success.
      await _playerDisposal;
      return;
    }
    _disposed = true;
    _failures.stop();
    _callbacks.seal();
    final epoch = _commands.invalidate();
    _clock?.cancel();
    await _nativeLog?.cancel();
    await _completed?.cancel();
    await _errors?.cancel();
    await _failureObservation?.catchError((Object _) {});
    final native = _player?.platform;
    if (_idleObserved && native is NativePlayer) {
      await native.unobserveProperty('idle-active');
      _idleObserved = false;
    }
    await _serial.catchError((Object _) {});
    await _callbacks.drain();
    try {
      await _commands.pause(epoch);
    } on NativePauseUnconfirmed catch (error) {
      onError?.call(error);
    }
    await _commands.drain();
    _playerDisposal = Future<void>.sync(() => _player?.dispose());
    await _playerDisposal;
  }
}

class _MediaKitPausePort implements NativePausePort {
  _MediaKitPausePort(this.player);
  final Player? Function() player;
  @override
  Future<void> pause() async {
    await player()?.pause();
  }

  @override
  Future<String?> readPause() async {
    final current = player();
    if (current == null) return 'yes';
    final platform = current.platform;
    if (platform is NativePlayer) return platform.getProperty('pause');
    throw UnsupportedError('Native pause confirmation unavailable');
  }
}
